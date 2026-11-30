//! `close_guarantee(id, reason)` (spec §5.2; ADR 0020). Not coverage-gated
//! and not paused: it only releases liability, and `reinstate_guarantee` (a
//! later upgrade) can reverse it.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::GuaranteeClosed,
    state::{AgencyBook, Guarantee, VaultConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32], reason: u8)]
pub struct CloseGuarantee<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [CONFIG_SEED, config.reserve_mint.as_ref()],
        bump = config.bump,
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
        mut,
        seeds = [GUARANTEE_SEED, config.key().as_ref(), id.as_ref()],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// SPIKE: bound to the guarantee's stored agency, so another agency's
    /// book fails the seeds check.
    #[account(
        mut,
        seeds = [AGENCY_BOOK_SEED, config.key().as_ref(), &guarantee.agency_id[..16]],
        bump = book.bump,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,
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
        ctx.accounts.config.coverage_ratio_bps,
        state.provisions,
        ctx.accounts.config.caps.stress_buffer,
    );
    state.active_guarantees = state
        .active_guarantees
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;

    let b = &mut ctx.accounts.book;
    b.remaining_cover_sum = b
        .remaining_cover_sum
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    b.guarantee_count = b
        .guarantee_count
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;

    let now = Clock::get()?.unix_timestamp;
    g.status = GUARANTEE_CLOSED;
    g.closed_at = now;
    g.close_reason = reason;
    // A pending cover adjustment dies with the guarantee (ADR 0032).
    crate::instructions::operator::adjust_cover::clear_pending(g);

    emit_event!(
        ctx,
        GuaranteeClosed {
            config: ctx.accounts.config.key(),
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
