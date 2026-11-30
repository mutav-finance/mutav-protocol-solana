//! The yearly cover adjustment (spec §5.2; ADR 0032), in two steps:
//!
//! - `adjust_cover(id, args)`, operator: **proposes** new covers after the
//!   lease's yearly rent readjustment. Increase only, each leg within
//!   `caps.max_cover_adjust_bps` while that cap is dated, once per 30-day
//!   window after each anniversary of the first adjustment, coverage-gated
//!   like `register_guarantee`. Nothing moves yet.
//! - `finalize_cover_adjustment(id)`, permissionless: after
//!   `COVER_ADJUST_DELAY_SECS`, re-checks every rule against the state then
//!   and applies the covers.
//! - `cancel_cover_adjustment(id)`, operator, pauser or a guardian: drops the
//!   pending adjustment (a veto, or a correction proposed again in the same
//!   window). Never paused.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::{CoverAdjusted, CoverAdjustmentCancelled, CoverAdjustmentProposed},
    instructions::operator::coverage_snapshot,
    state::{Guarantee, VaultConfig, VaultState},
};

/// The new absolute covers and the new salted commitment to the lease, the
/// guarantee contract and the adjustment notice (ADR 0032 decision 7).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct AdjustCoverArgs {
    pub default_cover: u64,
    pub exit_cover: u64,
    pub refs_hash: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct AdjustCover<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [CONFIG_SEED, config.reserve_mint.as_ref()],
        bump = config.bump,
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub config: Box<Account<'info, VaultConfig>>,

    /// Read for the coverage gate; written only by the finalize.
    #[account(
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

    /// Read for its freeze state, as in `register_guarantee` (ADR 0020).
    #[account(seeds = [RESERVE_SEED, config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

/// Permissionless: no signer account; the fee payer only pays fees.
#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct FinalizeCoverAdjustment<'info> {
    #[account(
        seeds = [CONFIG_SEED, config.reserve_mint.as_ref()],
        bump = config.bump,
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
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

    #[account(seeds = [RESERVE_SEED, config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct CancelCoverAdjustment<'info> {
    pub authority: Signer<'info>,

    #[account(
        seeds = [CONFIG_SEED, config.reserve_mint.as_ref()],
        bump = config.bump,
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = config.can_cancel_cover_adjustment(&authority.key()) @ MutavError::Unauthorized,
    )]
    pub config: Box<Account<'info, VaultConfig>>,

    #[account(
        mut,
        seeds = [GUARANTEE_SEED, config.key().as_ref(), id.as_ref()],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,
}

/// `⌊cover × (10,000 + cap_bps) / 10,000⌋`: the most one adjustment may set a
/// leg to, rounded down (the reserve's favour).
pub fn max_adjusted_cover(cover: u64, cap_bps: u16) -> Result<u64> {
    let v = (cover as u128)
        .checked_mul(BPS_DENOMINATOR as u128 + cap_bps as u128)
        .ok_or(MutavError::MathOverflow)?
        / BPS_DENOMINATOR as u128;
    u64::try_from(v).map_err(|_| error!(MutavError::MathOverflow))
}

/// `true` when `now` lies inside the window of an anniversary `k ≥ 1` of
/// `anchor`, `[anchor + k·interval, anchor + k·interval + window)`, and `k` is
/// later than the anniversary of `last` (spec §5.2; ADR 0032). A missed window
/// is lost; the clock stepping back never reopens one.
pub fn in_new_window(anchor: i64, last: i64, now: i64) -> bool {
    let (Some(since), Some(last_since)) = (now.checked_sub(anchor), last.checked_sub(anchor))
    else {
        return false;
    };
    if since < COVER_ADJUST_INTERVAL_SECS {
        return false;
    }
    let k = since / COVER_ADJUST_INTERVAL_SECS;
    since % COVER_ADJUST_INTERVAL_SECS < COVER_ADJUST_WINDOW_SECS
        && k > last_since.max(0) / COVER_ADJUST_INTERVAL_SECS
}

/// What an accepted step adds: the increase and the totals after it.
pub struct Step {
    pub cover_total_after: u64,
    pub coverage_after: u64,
}

/// Every rule an adjustment must meet at the moment it is checked, except the
/// window and the pending slot (ADR 0032 rules 1–3 and 5–7, decision C).
/// `adjust_cover` checks it when it proposes, `finalize_cover_adjustment`
/// again against the state at finalize.
pub fn check_step(
    config: &VaultConfig,
    state: &VaultState,
    reserve_frozen: bool,
    g: &Guarantee,
    new_default: u64,
    new_exit: u64,
    now: i64,
) -> Result<Step> {
    // Rule 1: the entry checks of `register_guarantee`; this adds liability.
    require!(!config.paused, MutavError::Paused);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    require!(!reserve_frozen, MutavError::ReserveFrozen);
    let before = coverage_snapshot(config, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // Rule 2: in good standing. A claim filed during the delay blocks the
    // finalize (the front-running guard, ADR 0032 decision A).
    require!(g.status == GUARANTEE_ACTIVE, MutavError::GuaranteeNotActive);
    require!(g.open_claims == 0, MutavError::OpenClaims);
    require!(
        g.default_paid == 0 && g.exit_paid == 0,
        MutavError::GuaranteeHasPayments
    );

    // Rule 3 and decision C: a posted, dated, unexpired index.
    let cap = config.caps.max_cover_adjust_bps;
    require!(cap > 0, MutavError::CoverAdjustmentOff);
    require!(
        now <= config.max_cover_adjust_until,
        MutavError::CoverAdjustmentCapExpired
    );

    // Rule 5: per leg, increase only, within the cap; the total goes up.
    for (old, new) in [(g.default_cover, new_default), (g.exit_cover, new_exit)] {
        require!(
            old <= new && new <= max_adjusted_cover(old, cap)?,
            MutavError::CoverAdjustmentOutOfBounds
        );
    }
    let old_total = g
        .default_cover
        .checked_add(g.exit_cover)
        .ok_or(MutavError::MathOverflow)?;
    let new_total = new_default
        .checked_add(new_exit)
        .ok_or(MutavError::MathOverflow)?;
    require!(
        new_total > old_total,
        MutavError::CoverAdjustmentOutOfBounds
    );
    let delta = new_total - old_total;

    // Rule 6: the per-guarantee cap.
    require!(
        new_total <= config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 7: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(delta)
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
    Ok(Step {
        cover_total_after,
        coverage_after,
    })
}

pub fn handle_adjust_cover(
    ctx: Context<AdjustCover>,
    id: [u8; 32],
    args: AdjustCoverArgs,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let g = &mut ctx.accounts.guarantee;
    // One pending adjustment at a time (ADR 0032 decision A).
    require!(g.pending_at == 0, MutavError::AdjustmentPending);
    // Rule 4: the anniversary window. The first adjustment may come any time
    // and anchors the anniversaries; each later one only inside a window
    // after one, once per window. `cover_adjusted_at` moves only at finalize,
    // so a cancelled proposal can be proposed again in the same window.
    if g.cover_anniversary_at != 0 {
        require!(
            in_new_window(g.cover_anniversary_at, g.cover_adjusted_at, now),
            MutavError::CoverAdjustTooSoon
        );
    }
    check_step(
        &ctx.accounts.config,
        &ctx.accounts.state,
        ctx.accounts.reserve.is_frozen(),
        g,
        args.default_cover,
        args.exit_cover,
        now,
    )?;

    g.pending_default_cover = args.default_cover;
    g.pending_exit_cover = args.exit_cover;
    g.pending_refs_hash = args.refs_hash;
    g.pending_at = now;

    emit_event!(
        ctx,
        CoverAdjustmentProposed {
            config: ctx.accounts.config.key(),
            ts: now,
            id,
            refs_hash: args.refs_hash,
            old_default_cover: g.default_cover,
            old_exit_cover: g.exit_cover,
            default_cover: args.default_cover,
            exit_cover: args.exit_cover,
            ready_at: now
                .checked_add(COVER_ADJUST_DELAY_SECS)
                .ok_or(MutavError::MathOverflow)?,
        }
    );
    Ok(())
}

pub fn handle_finalize_cover_adjustment(
    ctx: Context<FinalizeCoverAdjustment>,
    id: [u8; 32],
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let config = &ctx.accounts.config;
    let state = &mut ctx.accounts.state;
    let g = &mut ctx.accounts.guarantee;
    require!(g.pending_at != 0, MutavError::AdjustmentNotReady);
    let ready_at = g
        .pending_at
        .checked_add(COVER_ADJUST_DELAY_SECS)
        .ok_or(MutavError::MathOverflow)?;
    require!(now >= ready_at, MutavError::AdjustmentNotReady);
    // A proposal lives 30 days: its finalize can never reach the next window,
    // so a missed window stays lost (ADR 0032). An expired one only blocks a
    // new proposal until it is cancelled.
    let expires_at = g
        .pending_at
        .checked_add(COVER_ADJUST_WINDOW_SECS)
        .ok_or(MutavError::MathOverflow)?;
    require!(now < expires_at, MutavError::AdjustmentExpired);
    let step = check_step(
        config,
        state,
        ctx.accounts.reserve.is_frozen(),
        g,
        g.pending_default_cover,
        g.pending_exit_cover,
        now,
    )?;

    // Effects, in place (spec §14.2 R6).
    let (old_default_cover, old_exit_cover, old_refs_hash) =
        (g.default_cover, g.exit_cover, g.refs_hash);
    g.default_cover = g.pending_default_cover;
    g.exit_cover = g.pending_exit_cover;
    g.refs_hash = g.pending_refs_hash;
    // The window is the proposal's, so the delay never pushes it.
    g.cover_adjusted_at = g.pending_at;
    if g.cover_anniversary_at == 0 {
        g.cover_anniversary_at = g.pending_at;
    }
    clear_pending(g);
    state.remaining_cover_total = step.cover_total_after;
    state.coverage_required = step.coverage_after;

    emit_event!(
        ctx,
        CoverAdjusted {
            config: config.key(),
            ts: now,
            id,
            old_refs_hash,
            refs_hash: g.refs_hash,
            old_default_cover,
            old_exit_cover,
            default_cover: g.default_cover,
            exit_cover: g.exit_cover,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
        }
    );
    Ok(())
}

pub fn handle_cancel_cover_adjustment(
    ctx: Context<CancelCoverAdjustment>,
    id: [u8; 32],
) -> Result<()> {
    let g = &mut ctx.accounts.guarantee;
    require!(g.pending_at != 0, MutavError::AdjustmentNotReady);
    clear_pending(g);
    emit_event!(
        ctx,
        CoverAdjustmentCancelled {
            config: ctx.accounts.config.key(),
            ts: Clock::get()?.unix_timestamp,
            id,
            by: ctx.accounts.authority.key(),
        }
    );
    Ok(())
}

/// Drops a pending adjustment (cancel, finalize, and `close_guarantee`).
pub(crate) fn clear_pending(g: &mut Guarantee) {
    g.pending_default_cover = 0;
    g.pending_exit_cover = 0;
    g.pending_refs_hash = [0; 32];
    g.pending_at = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_adjusted_cover_rounds_down() {
        assert_eq!(max_adjusted_cover(10_000, 450).unwrap(), 10_450);
        // 999 × 1.0001 = 999.0999 → 999.
        assert_eq!(max_adjusted_cover(999, 1).unwrap(), 999);
        assert_eq!(max_adjusted_cover(0, 5_000).unwrap(), 0);
        assert!(max_adjusted_cover(u64::MAX, 1).is_err());
    }

    #[test]
    fn windows_follow_the_anchor() {
        const Y: i64 = COVER_ADJUST_INTERVAL_SECS;
        const W: i64 = COVER_ADJUST_WINDOW_SECS;
        let a = 1_700_000_000;
        // Last = the anchor (the first adjustment).
        assert!(!in_new_window(a, a, a + Y - 1));
        assert!(in_new_window(a, a, a + Y));
        assert!(in_new_window(a, a, a + Y + W - 1));
        assert!(!in_new_window(a, a, a + Y + W));
        assert!(in_new_window(a, a, a + 2 * Y));
        // Once per window.
        assert!(!in_new_window(a, a + Y + 5, a + Y + 6));
        assert!(in_new_window(a, a + Y + 5, a + 2 * Y + 5));
        // Clock before the anchor or the last adjustment.
        assert!(!in_new_window(a, a, a - 1));
        assert!(!in_new_window(a, a + 2 * Y, a + Y + 1));
        // No overflow.
        assert!(!in_new_window(i64::MIN, 0, i64::MAX));
        assert!(!in_new_window(i64::MAX, i64::MAX, i64::MIN));
    }
}
