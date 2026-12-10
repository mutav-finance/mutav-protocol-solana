//! `file_claim` (spec §5.4; ADR 0036, plan §3.4): books the provision of a
//! claim on one leg of a guarantee. AgencyBook writer 3 (plan §4). Never
//! paused, never coverage-gated.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::ClaimFiled,
    instructions::operator::guarantee_state,
    state::{
        AgencyBook, ClaimFiling, Guarantee, Product, ProtocolConfig, ReserveConfig, VaultState,
    },
};

/// Arguments of `file_claim` (plan §3.4).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct FileClaimArgs {
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    /// Leg id, `1..=MAX_LEGS`.
    pub leg: u8,
    /// A category bit of the leg's `category_mask`.
    pub category: u8,
    pub amount: u64,
    pub notice_ref_hash: [u8; 32],
    /// The last day the claimed debt accrues to.
    pub accrued_until_ts: u32,
    /// Event only.
    pub request_complete_ts: u32,
    /// Event only; non-zero.
    pub debt_calc_hash: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: FileClaimArgs)]
pub struct FileClaim<'info> {
    pub operator: Signer<'info>,

    /// Pays the filing's rent; never the operator key (plan D28).
    #[account(
        mut,
        constraint = payer.key() != operator.key() @ MutavError::InvalidParameter,
    )]
    pub payer: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        has_one = protocol,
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
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), args.agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == args.agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(
        mut,
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            args.agency_key.as_ref(),
            &args.agency_seq.to_le_bytes(),
        ],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    #[account(
        seeds = [
            PRODUCT_SEED,
            &guarantee.product_id.to_le_bytes(),
            &guarantee.product_version.to_le_bytes(),
        ],
        bump = product.bump,
        constraint = product.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub product: Box<Account<'info, Product>>,

    #[account(
        init,
        payer = payer,
        space = CLAIM_FILING_SIZE,
        seeds = [
            FILING_SEED,
            reserve_config.key().as_ref(),
            args.agency_key.as_ref(),
            &args.agency_seq.to_le_bytes(),
            args.notice_ref_hash.as_ref(),
        ],
        bump,
    )]
    pub claim_filing: Box<Account<'info, ClaimFiling>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_file_claim(ctx: Context<FileClaim>, args: FileClaimArgs) -> Result<()> {
    // Never paused, never coverage-gated.
    // TODO(spec: §5.4, PC-2 — an on-chain check of the 15-day filing window
    // is TBD). The window is enforced in the platform.
    let now = Clock::get()?.unix_timestamp;
    let product = &ctx.accounts.product;
    let g = &mut ctx.accounts.guarantee;

    // Rule 3: a guarantee that can still take claims.
    require!(
        matches!(
            g.status,
            GUARANTEE_ACTIVE | GUARANTEE_ENDING | GUARANTEE_ENDED
        ),
        MutavError::GuaranteeNotActive
    );
    // Rule 4: a known leg (`InvalidParameter` otherwise).
    let leg = *g.leg(args.leg)?;
    // Rule 5: a category this leg of the product takes.
    let rules = &product.legs[args.leg as usize - 1];
    let bit = 1u32.checked_shl(u32::from(args.category)).unwrap_or(0);
    require!(
        args.category != 0 && rules.category_mask & bit != 0,
        MutavError::CategoryNotAllowed
    );
    // Rule 6.
    require!(
        args.amount > 0 && args.debt_calc_hash != [0; 32] && args.accrued_until_ts > 0,
        MutavError::InvalidParameter
    );
    // Rule 7: after the liability end, only within the claims tail.
    g.can_file(product, now)?;
    let category_rules = product.category_rules[args.category as usize];
    // Rule 8: a debt that accrues within the liability only.
    if category_rules & RULE_ACCRUAL_WITHIN_LIABILITY != 0 && g.liability_end_ts != 0 {
        require!(
            args.accrued_until_ts <= g.liability_end_ts,
            MutavError::AccruedAfterLiabilityEnd
        );
    }
    // Rule 9: some categories need the asset back first.
    if category_rules & RULE_REQUIRES_RETURN != 0 {
        require!(g.flags & G_FLAG_RETURNED != 0, MutavError::AssetNotReturned);
    }
    // Rule 10: within the leg's unprovisioned cover.
    let unprovisioned = leg
        .cover
        .checked_sub(leg.paid)
        .and_then(|x| x.checked_sub(leg.provision))
        .ok_or(MutavError::MathOverflow)?;
    require!(
        args.amount <= unprovisioned,
        MutavError::ExceedsRemainingCover
    );

    // Rule 11 (ADR 0038 d5): the open-provisions cap, when set. Never read
    // by `pay_claim`.
    let cap = ctx.accounts.reserve_config.caps.max_open_provisions;
    if cap != 0 {
        let after = ctx
            .accounts
            .state
            .provisions
            .checked_add(args.amount)
            .ok_or(MutavError::MathOverflow)?;
        require!(after <= cap, MutavError::OpenProvisionsCapExceeded);
    }

    // Effects, in place (spec §14.2 R6). The book moves with `state` by the
    // same amount (plan §4), checked.
    let l = g.leg_mut(args.leg)?;
    l.provision = l
        .provision
        .checked_add(args.amount)
        .ok_or(MutavError::MathOverflow)?;
    g.open_claims = g
        .open_claims
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    g.live_filings = g
        .live_filings
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let book = &mut ctx.accounts.book;
    book.provisions_sum = book
        .provisions_sum
        .checked_add(args.amount)
        .ok_or(MutavError::MathOverflow)?;
    book.claims_filed_count = book
        .claims_filed_count
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let state = &mut ctx.accounts.state;
    state.provisions = state
        .provisions
        .checked_add(args.amount)
        .ok_or(MutavError::MathOverflow)?;
    // Below c = 1 the provisions and the stress buffer can bind
    // `coverage_required` (ADR 0016, ADR 0022). A cached value: it saturates
    // rather than fail a filing.
    state.coverage_required = coverage_required_saturating(
        state.remaining_cover_total,
        ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        ctx.accounts.reserve_config.caps.stress_buffer,
    );
    state.mutation_seq = state
        .mutation_seq
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let x = &mut ctx.accounts.claim_filing;
    x.version = PROGRAM_LAYOUT_VERSION;
    x.bump = ctx.bumps.claim_filing;
    x.leg = args.leg;
    x.category = args.category;
    x.status = CLAIM_FILED;
    // The first version of the filing (ADR 0021 decision 8): `0` is a real
    // revision, not "unset". No instruction in this binary amends a filing,
    // so it stays 0; the planned amend (Wave 2) increments it (audit #5 E-P1-2).
    x.revision = 0;
    x.provision = args.amount;
    x.filed_at = u32::try_from(now).map_err(|_| MutavError::MathOverflow)?;
    x.accrued_until_ts = args.accrued_until_ts;
    x.guarantee = ctx.accounts.guarantee.key();
    x.notice_ref_hash = args.notice_ref_hash;

    let reserve = ctx.accounts.reserve_config.key();
    let state = &ctx.accounts.state;
    emit_event!(
        ctx,
        ClaimFiled {
            reserve,
            ts: now,
            agency_key: args.agency_key,
            agency_seq: args.agency_seq,
            leg: args.leg,
            category: args.category,
            amount: args.amount,
            notice_ref_hash: args.notice_ref_hash,
            accrued_until_ts: args.accrued_until_ts,
            request_complete_ts: args.request_complete_ts,
            debt_calc_hash: args.debt_calc_hash,
            provisions_after: state.provisions,
            coverage_required_after: state.coverage_required,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            args.agency_key,
            args.agency_seq,
            &ctx.accounts.guarantee,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}
