//! `pay_claim(notice_ref_hash, expected_amount)` (spec §5.4; ADR 0021): pays
//! a filed claim's provision, exactly, to the whitelisted payments account.
//! **Never coverage-gated, no mode check, not paused** (spec §1 principle 4).
//!
//! Above `max_claim_per_call` the filing needs the reserve admin's approval
//! of that exact amount (`ClaimFiling.approved_amount`, written by the admin's
//! `approve_claim`). So does any filing made within
//! `COVER_ADJUST_CLAIM_COOLDOWN_SECS` of a cover adjustment's proposal
//! (ADR 0032). MUTAV may still pay such a claim bank-first while the
//! approval waits for the admin time lock; the reserve then reimburses
//! `payments_account` (ADR 0021).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::instructions::vault_transfer;
use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::ClaimPaid,
    state::{ClaimFiling, LegacyGuarantee as Guarantee, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(notice_ref_hash: [u8; 32])]
pub struct PayClaim<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        mut,
        seeds = [GUARANTEE_SEED, reserve_config.key().as_ref(), guarantee.id.as_ref()],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// CHECK: the `ClaimFiling` at `["claim", guarantee, notice_ref_hash]`.
    /// Decoded in the handler, so a missing filing fails with
    /// `ClaimNotFiled` (spec §5.4 rule 1) rather than a framework error.
    #[account(
        mut,
        seeds = [CLAIM_SEED, guarantee.key().as_ref(), notice_ref_hash.as_ref()],
        bump,
    )]
    pub claim_filing: UncheckedAccount<'info>,

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    /// Must be `reserve_config.payments_account` (spec §5.4 rule 5).
    #[account(
        mut,
        constraint = payments_account.key() == reserve_config.payments_account
            @ MutavError::InvalidPaymentsAccount,
    )]
    pub payments_account: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA that owns `reserve`; signs the transfer.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,
}

pub fn handle_pay_claim(
    ctx: Context<PayClaim>,
    notice_ref_hash: [u8; 32],
    expected_amount: u64,
) -> Result<()> {
    // Rule 1: a filed claim.
    let filing_info = ctx.accounts.claim_filing.to_account_info();
    require!(
        *filing_info.owner == crate::ID && !filing_info.data_is_empty(),
        MutavError::ClaimNotFiled
    );
    let mut filing = ClaimFiling::try_deserialize(&mut &filing_info.try_borrow_data()?[..])?;
    require!(filing.is_supported(), MutavError::UnsupportedVersion);
    require!(filing.status == CLAIM_FILED, MutavError::ClaimNotFiled);
    let leg = filing.leg;

    // Rule 2 (ADR 0021): the payment is exactly the provision, and the
    // caller states it, so a filing changed after the caller read it is
    // never paid at an amount the caller did not see.
    require!(
        expected_amount == filing.provision,
        MutavError::ExpectedAmountMismatch
    );
    let amount = filing.provision;
    require!(amount > 0, MutavError::InvalidParameter);

    // Rule 3 (ADR 0014): `amount ≤ filing.provision + (leg_cover − leg_paid −
    // leg_provision)`, so the other open filings' provisions still fit in the
    // cover left after this payment (invariant 2). An exact payment always
    // meets it; checked throughout: an underflow means invariant 2 is already
    // broken, and must surface.
    let g = &ctx.accounts.guarantee;
    let (cover, paid, leg_provision) = g.leg(leg)?;
    let remaining = cover.checked_sub(paid).ok_or(MutavError::MathOverflow)?;
    let others = leg_provision
        .checked_sub(filing.provision)
        .ok_or(MutavError::MathOverflow)?;
    let bound = remaining
        .checked_sub(others)
        .ok_or(MutavError::MathOverflow)?;
    require!(amount <= bound, MutavError::ExceedsRemainingCover);

    // Rule 4: per-call cap. Above it, only the exact amount the reserve
    // admin approved (ADR 0021).
    let caps = &ctx.accounts.reserve_config.caps;
    if amount > caps.max_claim_per_call {
        require!(
            filing.approved_amount == amount,
            MutavError::ClaimCallCapExceeded
        );
    }
    // Rule 4b (ADR 0032, audit #3 NEW-R1-1): a claim filed within the
    // cooldown after a cover adjustment's proposal needs the same approval at
    // any amount, so a raised cover is never claimed in the finalize's own
    // transaction without the protocol admin. An approval, not a coverage
    // check: rule 8 stands. `cover_adjusted_at` cannot move while a filing is
    // open (finalize needs `open_claims == 0`).
    if g.cover_adjusted_at != 0
        && filing.filed_at
            < g.cover_adjusted_at
                .saturating_add(COVER_ADJUST_CLAIM_COOLDOWN_SECS)
    {
        require!(
            filing.approved_amount == amount,
            MutavError::ClaimNeedsApproval
        );
    }

    // Rule 5: the sliding window (ADR 0019). The payments of the last
    // `CLAIM_WINDOW_DAYS` UTC days, this one included, stay within the cap.
    let now = Clock::get()?.unix_timestamp;
    let state = &mut ctx.accounts.state;
    // The effective day: a clock step back keeps the anchor's day, and the
    // payment is booked there.
    let day = state.roll_claim_window(now.div_euclid(SECONDS_PER_DAY));
    require!(
        state.claim_window_paid() + amount as u128 <= caps.max_claim_per_period as u128,
        MutavError::ClaimPeriodCapExceeded
    );

    // Rule 6 (destination) is an account constraint. Rule 7: liquid BRS;
    // nothing else is sold to pay a claim.
    require!(
        state.brs_balance >= amount,
        MutavError::InsufficientLiquidBalance
    );
    require!(!ctx.accounts.reserve.is_frozen(), MutavError::ReserveFrozen);
    // Rule 8: no coverage check, no mode check, no pause check.

    let config_key = ctx.accounts.reserve_config.key();
    vault_transfer(
        ctx.accounts.token_program.key(),
        ctx.accounts.reserve.to_account_info(),
        ctx.accounts.reserve_mint.to_account_info(),
        ctx.accounts.payments_account.to_account_info(),
        ctx.accounts.vault_authority.to_account_info(),
        &config_key,
        ctx.accounts.reserve_config.authority_bump,
        amount,
        ctx.accounts.reserve_mint.decimals,
    )?;

    // Effects, in place.
    let released = filing.provision;
    let g = &mut ctx.accounts.guarantee;
    let (leg_paid, leg_prov) = g.leg_mut(leg)?;
    *leg_paid = leg_paid
        .checked_add(amount)
        .ok_or(MutavError::MathOverflow)?;
    *leg_prov = leg_prov
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    g.open_claims = g
        .open_claims
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;
    // The payment, recorded on the filing in place (R6): the padding is
    // re-written from the decoded value. A paid filing is never paid again.
    filing.status = CLAIM_PAID;
    filing.paid_amount = amount;
    filing.paid_at = now;
    filing.payments_account = ctx.accounts.payments_account.key();
    filing.try_serialize(&mut &mut filing_info.try_borrow_mut_data()?[..])?;

    state.provisions = state
        .provisions
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    state.brs_balance -= amount; // checked by rule 7
    state.remaining_cover_total = state
        .remaining_cover_total
        .checked_sub(amount)
        .ok_or(MutavError::MathOverflow)?;
    // The cached value saturates: a claim payment is never refused for it
    // (ADR 0022 decision 3).
    state.coverage_required = coverage_required_saturating(
        state.remaining_cover_total,
        ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        ctx.accounts.reserve_config.caps.stress_buffer,
    );
    let bucket = state.claim_bucket_mut(day);
    *bucket = bucket.checked_add(amount).ok_or(MutavError::MathOverflow)?;
    state.claims_paid_total = state
        .claims_paid_total
        .checked_add(amount)
        .ok_or(MutavError::MathOverflow)?;

    let window_paid = u64::try_from(state.claim_window_paid()).unwrap_or(u64::MAX);
    let (provisions_after, coverage_required_after, brs_balance_after, claims_paid_total) = (
        state.provisions,
        state.coverage_required,
        state.brs_balance,
        state.claims_paid_total,
    );
    let payments_account = ctx.accounts.payments_account.key();
    emit_event!(
        ctx,
        ClaimPaid {
            config: config_key,
            ts: now,
            guarantee_id: ctx.accounts.guarantee.id,
            leg,
            amount,
            notice_ref_hash,
            payments_account,
            provisions_after,
            coverage_required_after,
            window_paid,
            brs_balance_after,
            claims_paid_total,
        }
    );
    Ok(())
}
