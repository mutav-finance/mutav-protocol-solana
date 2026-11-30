//! `register_guarantee` (spec §5.2): coverage-gated and capped.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::GuaranteeRegistered,
    instructions::operator::coverage_snapshot,
    state::{AgencyBook, Guarantee, VaultConfig, VaultState},
};

/// Arguments of `register_guarantee`, in the spec's order (the wire format is
/// the same as positional arguments).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct RegisterGuaranteeArgs {
    pub id: [u8; 32],
    pub agency_id: [u8; 32],
    pub refs_hash: [u8; 32],
    pub default_cover: u64,
    pub exit_cover: u64,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: RegisterGuaranteeArgs, agency_seq: u64)]
pub struct RegisterGuarantee<'info> {
    pub operator: Signer<'info>,

    #[account(
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub config: Box<Account<'info, VaultConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        init,
        payer = payer,
        space = GUARANTEE_SIZE,
        seeds = [GUARANTEE_SEED, config.key().as_ref(), args.id.as_ref()],
        bump,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// SPIKE: the agency's book, bound by the agency in the args (the
    /// guarantee stores the same `agency_id`; the book key is its first 16 B).
    #[account(
        mut,
        seeds = [AGENCY_BOOK_SEED, config.key().as_ref(), &args.agency_id[..16]],
        bump = book.bump,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    /// Read for its freeze state (ADR 0020): a frozen reserve counts as 0
    /// BRS, so no new cover is accepted against it.
    #[account(seeds = [RESERVE_SEED, config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,
}

pub fn handle_register_guarantee(
    ctx: Context<RegisterGuarantee>,
    args: RegisterGuaranteeArgs,
    agency_seq: u64,
) -> Result<()> {
    let config = &ctx.accounts.config;
    let state = &mut ctx.accounts.state;

    // Rule 1: not paused, normal mode (stored, and checked inline, spec §6).
    require!(!config.paused, MutavError::Paused);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    // A frozen reserve counts as 0 BRS: refused before any coverage figure.
    require!(!ctx.accounts.reserve.is_frozen(), MutavError::ReserveFrozen);
    let before = coverage_snapshot(config, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // SPIKE: the guarantee takes the book's next seq, so addresses are
    // predictable per agency and a skipped or replayed seq is refused.
    require!(
        agency_seq == ctx.accounts.book.next_agency_seq,
        MutavError::AgencySeqMismatch
    );

    // Rule 2: parameters.
    let new_cover = args
        .default_cover
        .checked_add(args.exit_cover)
        .ok_or(MutavError::MathOverflow)?;
    require!(new_cover > 0, MutavError::InvalidParameter);

    // Rule 3: the per-guarantee cap. There is no per-agency cap (ADR 0019).
    require!(
        new_cover <= config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 4: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(new_cover)
        .ok_or(MutavError::MathOverflow)?;
    let coverage_after = coverage_required(
        cover_total_after,
        config.coverage_ratio_bps,
        state.provisions,
        config.caps.stress_buffer,
    )?;
    require!(
        coverage_after <= before.stable_assets,
        MutavError::InsufficientFreeCapital
    );

    // Effects, in place (spec §14.2 R6).
    let now = Clock::get()?.unix_timestamp;
    let g = &mut ctx.accounts.guarantee;
    g.version = PROGRAM_LAYOUT_VERSION;
    g.bump = ctx.bumps.guarantee;
    g.id = args.id;
    g.agency_id = args.agency_id;
    g.refs_hash = args.refs_hash;
    g.default_cover = args.default_cover;
    g.exit_cover = args.exit_cover;
    g.status = GUARANTEE_ACTIVE;
    g.registered_at = now;

    state.remaining_cover_total = cover_total_after;
    state.coverage_required = coverage_after;
    state.active_guarantees = state
        .active_guarantees
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let b = &mut ctx.accounts.book;
    b.next_agency_seq = b
        .next_agency_seq
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    b.guarantee_count = b
        .guarantee_count
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    b.remaining_cover_sum = b
        .remaining_cover_sum
        .checked_add(new_cover)
        .ok_or(MutavError::MathOverflow)?;

    emit_event!(
        ctx,
        GuaranteeRegistered {
            config: config.key(),
            ts: now,
            id: args.id,
            agency_id: args.agency_id,
            refs_hash: args.refs_hash,
            default_cover: args.default_cover,
            exit_cover: args.exit_cover,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            active_guarantees: state.active_guarantees,
            agency_seq,
        }
    );
    Ok(())
}
