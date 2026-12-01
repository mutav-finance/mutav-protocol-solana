//! `register_guarantee` (spec §5.2): coverage-gated and capped.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::GuaranteeRegistered,
    instructions::operator::coverage_snapshot,
    state::{Guarantee, ProtocolConfig, ReserveConfig, VaultState},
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
#[instruction(args: RegisterGuaranteeArgs)]
pub struct RegisterGuarantee<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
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
        init,
        payer = payer,
        space = LEGACY_GUARANTEE_SIZE,
        seeds = [GUARANTEE_SEED, reserve_config.key().as_ref(), args.id.as_ref()],
        bump,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// Read for its freeze state (ADR 0020): a frozen reserve counts as 0
    /// BRS, so no new cover is accepted against it.
    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,
}

pub fn handle_register_guarantee(
    ctx: Context<RegisterGuarantee>,
    args: RegisterGuaranteeArgs,
) -> Result<()> {
    let reserve_config = &ctx.accounts.reserve_config;
    let state = &mut ctx.accounts.state;

    // Rule 1: not paused, normal mode (stored, and checked inline, spec §6).
    require!(!ctx.accounts.protocol.is_paused(), MutavError::Paused);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    // A frozen reserve counts as 0 BRS: refused before any coverage figure.
    require!(!ctx.accounts.reserve.is_frozen(), MutavError::ReserveFrozen);
    let before = coverage_snapshot(reserve_config, &ctx.accounts.protocol, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // Rule 2: parameters.
    let new_cover = args
        .default_cover
        .checked_add(args.exit_cover)
        .ok_or(MutavError::MathOverflow)?;
    require!(new_cover > 0, MutavError::InvalidParameter);

    // Rule 3: the per-guarantee cap. There is no per-agency cap (ADR 0019).
    require!(
        new_cover <= reserve_config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 4: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(new_cover)
        .ok_or(MutavError::MathOverflow)?;
    let coverage_after = coverage_required(
        cover_total_after,
        reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        reserve_config.caps.stress_buffer,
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

    emit_event!(
        ctx,
        GuaranteeRegistered {
            config: reserve_config.key(),
            ts: now,
            id: args.id,
            agency_id: args.agency_id,
            refs_hash: args.refs_hash,
            default_cover: args.default_cover,
            exit_cover: args.exit_cover,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            active_guarantees: state.active_guarantees,
        }
    );
    Ok(())
}
