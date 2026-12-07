//! `close_guarantee(id, reason)` (spec §5.2; ADR 0020). Not coverage-gated
//! and not paused: it only releases liability, and `reinstate_guarantee` (a
//! later upgrade) can reverse it.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::{CoverAdjustmentCancelled, GuaranteeClosed},
    state::{LegacyGuarantee as Guarantee, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32], reason: u8)]
pub struct CloseGuarantee<'info> {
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
        seeds = [GUARANTEE_SEED, reserve_config.key().as_ref(), id.as_ref()],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,
}

/// - `CLOSE_RELEASED`: the guarantee ended; no claim is open. In the pilot
///   it must be `ACTIVE` (the ADR 0012 claims tail comes later).
/// - `CLOSE_VOID`: the reversal of a registration: `ACTIVE`, nothing paid on
///   either leg (`GuaranteeHasPayments`), no claim open.
///
/// Any other reason is `InvalidParameter`.
pub fn handle_close_guarantee(
    ctx: Context<CloseGuarantee>,
    id: [u8; 32],
    reason: u8,
) -> Result<()> {
    require!(
        reason == CLOSE_RELEASED || reason == CLOSE_VOID,
        MutavError::InvalidParameter
    );
    let g = &mut ctx.accounts.guarantee;
    require!(g.status == GUARANTEE_ACTIVE, MutavError::GuaranteeNotActive);
    require!(g.open_claims == 0, MutavError::OpenClaims);
    if reason == CLOSE_VOID {
        require!(
            g.default_paid == 0 && g.exit_paid == 0,
            MutavError::GuaranteeHasPayments
        );
    }

    let released = g.remaining_cover()?;
    let state = &mut ctx.accounts.state;
    state.remaining_cover_total = state
        .remaining_cover_total
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    state.coverage_required = coverage_required_saturating(
        state.remaining_cover_total,
        ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        ctx.accounts.reserve_config.caps.stress_buffer,
    );
    state.active_guarantees = state
        .active_guarantees
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;

    let now = Clock::get()?.unix_timestamp;
    g.status = GUARANTEE_CLOSED;
    g.closed_at = now;
    g.close_reason = reason;
    // A pending cover adjustment dies with the guarantee (ADR 0032), and
    // says so (audit #3 E-R1-2).
    let dropped = (g.pending_at != 0).then_some(g.pending_refs_hash);
    crate::instructions::operator::adjust_cover::clear_pending(g);
    if let Some(refs_hash) = dropped {
        emit_event!(
            ctx,
            CoverAdjustmentCancelled {
                config: ctx.accounts.reserve_config.key(),
                ts: now,
                id,
                by: ctx.accounts.operator.key(),
                refs_hash,
            }
        );
    }

    emit_event!(
        ctx,
        GuaranteeClosed {
            config: ctx.accounts.reserve_config.key(),
            ts: now,
            id,
            reason,
            released_cover: released,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            active_guarantees: state.active_guarantees,
        }
    );
    Ok(())
}
