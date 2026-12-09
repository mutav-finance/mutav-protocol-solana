//! `withdraw_filing(agency_key, agency_seq, notice_ref_hash, amount,
//! expected_revision)` (ADR 0038 d5, #106): the protocol admin's reverse
//! gear for a fake or mistaken filing. It releases **exactly** the
//! filing's provision from the leg, the book and the reserve and marks the
//! filing `CLAIM_WITHDRAWN`, so NAV and coverage return to their pre-filing
//! values. Moves no tokens; not pause-gated (it only reduces risk).
//! AgencyBook writer 7.

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::ClaimWithdrawn,
    instructions::operator::{bump_mutation_seq, guarantee_state},
    state::{AgencyBook, ClaimFiling, Guarantee, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32, notice_ref_hash: [u8; 32])]
pub struct WithdrawFiling<'info> {
    /// The protocol admin (the Squads vault, through its time lock).
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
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
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(
        mut,
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
        ],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    #[account(
        mut,
        seeds = [
            FILING_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
            notice_ref_hash.as_ref(),
        ],
        bump = claim_filing.bump,
        has_one = guarantee,
        constraint = claim_filing.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub claim_filing: Box<Account<'info, ClaimFiling>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_withdraw_filing(
    ctx: Context<WithdrawFiling>,
    agency_key: [u8; 16],
    agency_seq: u32,
    notice_ref_hash: [u8; 32],
    amount: u64,
    expected_revision: u16,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let x = &mut ctx.accounts.claim_filing;
    // The checks of `approve_claim`: a filed claim with nothing paid, the
    // exact provision, the revision the proposal was composed against.
    require!(x.status == CLAIM_FILED, MutavError::ClaimNotFiled);
    require!(amount > 0, MutavError::InvalidParameter);
    require!(amount == x.provision, MutavError::ExpectedAmountMismatch);
    require!(
        expected_revision == x.revision,
        MutavError::ClaimRevisionMismatch
    );
    x.status = CLAIM_WITHDRAWN;
    let leg = x.leg;

    // Release exactly the provision, everywhere `file_claim` booked it.
    let g = &mut ctx.accounts.guarantee;
    let l = g.leg_mut(leg)?;
    l.provision = l
        .provision
        .checked_sub(amount)
        .ok_or(MutavError::MathOverflow)?;
    g.open_claims = g
        .open_claims
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;
    let book = &mut ctx.accounts.book;
    book.provisions_sum = book
        .provisions_sum
        .checked_sub(amount)
        .ok_or(MutavError::MathOverflow)?;
    let state = &mut ctx.accounts.state;
    state.provisions = state
        .provisions
        .checked_sub(amount)
        .ok_or(MutavError::MathOverflow)?;
    state.coverage_required = coverage_required_saturating(
        state.remaining_cover_total,
        ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        ctx.accounts.reserve_config.caps.stress_buffer,
    );
    bump_mutation_seq(state)?;

    let reserve = ctx.accounts.reserve_config.key();
    emit_event!(
        ctx,
        ClaimWithdrawn {
            reserve,
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            agency_seq,
            leg,
            notice_ref_hash,
            amount,
            revision: expected_revision,
            by: ctx.accounts.admin.key(),
            provisions_after: ctx.accounts.state.provisions,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            agency_key,
            agency_seq,
            &ctx.accounts.guarantee,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}
