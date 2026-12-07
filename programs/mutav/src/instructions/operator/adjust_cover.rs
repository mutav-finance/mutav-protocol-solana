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
    state::{LegacyGuarantee as Guarantee, ProtocolConfig, ReserveConfig, VaultState},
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

    /// Read for the coverage gate; written only by the finalize.
    #[account(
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

    /// Read for its freeze state, as in `register_guarantee` (ADR 0020).
    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

/// Permissionless: no signer account; the fee payer only pays fees.
#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct FinalizeCoverAdjustment<'info> {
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

    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct CancelCoverAdjustment<'info> {
    pub authority: Signer<'info>,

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
        constraint = (reserve_config.is_operator(&authority.key()) || protocol.can_veto(&authority.key())) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [GUARANTEE_SEED, reserve_config.key().as_ref(), id.as_ref()],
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
    reserve_config: &ReserveConfig,
    protocol: &ProtocolConfig,
    state: &VaultState,
    reserve_frozen: bool,
    g: &Guarantee,
    new_default: u64,
    new_exit: u64,
    now: i64,
) -> Result<Step> {
    // Rule 1: the entry checks of `register_guarantee`; this adds liability.
    require!(!protocol.is_paused(), MutavError::Paused);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    require!(!reserve_frozen, MutavError::ReserveFrozen);
    let before = coverage_snapshot(reserve_config, protocol, state)?;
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
    let cap = reserve_config.cap_eff(protocol);
    require!(cap > 0, MutavError::CoverAdjustmentOff);
    require!(
        now <= reserve_config.max_cover_adjust_until,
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
        new_total <= reserve_config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 7: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(delta)
        .ok_or(MutavError::MathOverflow)?;
    let coverage_after = coverage_required(
        cover_total_after,
        reserve_config.c_eff(protocol),
        state.provisions,
        reserve_config.caps.stress_buffer,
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
    // 0 means "none" in `pending_at` and the anniversary fields, so a
    // proposal at time 0 would record nothing (audit #3 NEW-R1-4).
    require!(now > 0, MutavError::InvalidParameter);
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
        &ctx.accounts.reserve_config,
        &ctx.accounts.protocol,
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
            config: ctx.accounts.reserve_config.key(),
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
    let reserve_config = &ctx.accounts.reserve_config;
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
        reserve_config,
        &ctx.accounts.protocol,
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
            config: reserve_config.key(),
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
            cover_adjusted_at: g.cover_adjusted_at,
            cover_anniversary_at: g.cover_anniversary_at,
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
    let refs_hash = g.pending_refs_hash;
    clear_pending(g);
    emit_event!(
        ctx,
        CoverAdjustmentCancelled {
            config: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            id,
            by: ctx.accounts.authority.key(),
            refs_hash,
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

    use proptest::prelude::*;

    const Y: i64 = COVER_ADJUST_INTERVAL_SECS;

    /// Window membership by enumerating anniversaries: some `k ≥ 1` with
    /// `anchor + k·Y ≤ now < anchor + k·Y + W`, later than the last
    /// anniversary at or before `max(last, anchor)`. Fails closed where the
    /// program's i64 subtraction overflows.
    fn naive_window(anchor: i64, last: i64, now: i64) -> bool {
        if now.checked_sub(anchor).is_none() || last.checked_sub(anchor).is_none() {
            return false;
        }
        let (a, l, n, y, w) = (
            anchor as i128,
            last as i128,
            now as i128,
            Y as i128,
            COVER_ADJUST_WINDOW_SECS as i128,
        );
        // Enumerate around the quotient: 1..=200 near each other, else ±2.
        let ks = |x: i128| -> Vec<i128> {
            let q = (x - a).div_euclid(y);
            if q.abs() <= 200 {
                (0..=200).collect()
            } else {
                (q - 2..=q + 2).collect()
            }
        };
        let last_k = ks(l.max(a))
            .into_iter()
            .filter(|k| *k >= 0 && a + k * y <= l.max(a))
            .max()
            .unwrap_or(0);
        ks(n)
            .into_iter()
            .any(|k| k >= 1 && a + k * y <= n && n < a + k * y + w && k > last_k)
    }

    fn time() -> impl Strategy<Value = i64> {
        prop_oneof![
            8 => (-40 * Y..=40 * Y).prop_map(|d| 1_700_000_000 + d),
            1 => Just(i64::MIN),
            1 => Just(i64::MAX),
            1 => Just(0i64),
        ]
    }

    fn cover() -> impl Strategy<Value = u64> {
        prop_oneof![
            any::<u64>(),
            Just(0u64),
            Just(1u64),
            Just(u64::MAX),
            0u64..=1 << 40
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 4096, failure_persistence: None, ..ProptestConfig::default() })]

        /// T1a: the floor oracle in u128; an error iff the result leaves u64.
        #[test]
        fn max_adjusted_cover_is_the_floor(old in cover(), cap in 0u16..=MAX_COVER_ADJUST_BPS) {
            let want = (old as u128) * (10_000 + cap as u128) / 10_000;
            match max_adjusted_cover(old, cap) {
                Ok(v) => prop_assert_eq!(v as u128, want),
                Err(_) => prop_assert!(want > u64::MAX as u128),
            }
            prop_assert_eq!(max_adjusted_cover(0, cap).unwrap(), 0);
        }

        /// T1a: monotone in the cover and in the cap.
        #[test]
        fn max_adjusted_cover_is_monotone(
            a in cover(), b in cover(),
            c1 in 0u16..=MAX_COVER_ADJUST_BPS, c2 in 0u16..=MAX_COVER_ADJUST_BPS,
        ) {
            let (lo, hi) = (a.min(b), a.max(b));
            let (cl, ch) = (c1.min(c2), c1.max(c2));
            if let Ok(h) = max_adjusted_cover(hi, cl) {
                prop_assert!(max_adjusted_cover(lo, cl).unwrap() <= h);
            }
            if let Ok(h) = max_adjusted_cover(lo, ch) {
                prop_assert!(max_adjusted_cover(lo, cl).unwrap() <= h);
            }
        }

        /// T1b, T3b: the window check equals the enumeration oracle.
        #[test]
        fn in_new_window_matches_enumeration(anchor in time(), last in time(), now in time()) {
            prop_assert_eq!(in_new_window(anchor, last, now), naive_window(anchor, last, now));
        }

        /// The same, with `last` and `now` drawn near anniversaries.
        #[test]
        fn in_new_window_at_the_edges(
            anchor in -40 * Y..=40 * Y,
            kl in 0i64..=3, ol in -2i64..=2,
            kn in -1i64..=4, on in prop::sample::select(vec![
                -1, 0, 1, COVER_ADJUST_WINDOW_SECS - 1, COVER_ADJUST_WINDOW_SECS,
            ]),
        ) {
            let anchor = 1_700_000_000 + anchor;
            let last = anchor + kl * Y + ol;
            let now = anchor + kn * Y + on;
            prop_assert_eq!(in_new_window(anchor, last, now), naive_window(anchor, last, now));
        }
    }
}
