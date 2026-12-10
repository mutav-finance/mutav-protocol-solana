//! The yearly cover adjustment (spec §5.2; ADR 0032, ADR 0035, ADR 0036;
//! plan §3.3), in two steps, with the proposal in a transient
//! `PendingAdjustment` account:
//!
//! - `adjust_cover(args)`, operator: **proposes** new covers after the
//!   lease's yearly rent readjustment. Increase only, each leg within
//!   `cap_eff` while that cap is dated, once per product window after each
//!   anniversary of the first adjustment, coverage-gated like
//!   `register_guarantee`. Creates the `PendingAdjustment` (a separate payer
//!   pays its rent); the covers do not move yet.
//! - `finalize_cover_adjustment(k, s)`, permissionless: after the product's
//!   `adjust_delay_secs`, re-checks every rule against the state then and
//!   applies the covers. AgencyBook writer 2 (plan §4).
//! - `cancel_cover_adjustment(k, s)`, operator, pauser or a guardian: drops
//!   the pending adjustment (a veto, or a correction proposed again in the
//!   same window). Never paused.
//!
//! Finalize and cancel close the `PendingAdjustment` to the payer that paid
//! its rent.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::{CoverAdjusted, CoverAdjustmentCancelled, CoverAdjustmentProposed},
    instructions::operator::{coverage_snapshot, guarantee_state},
    state::{
        AgencyBook, Guarantee, PendingAdjustment, Product, ProtocolConfig, ReserveConfig,
        VaultState,
    },
};

/// The new absolute covers, by leg, and the new salted commitment to the
/// lease, the guarantee contract and the adjustment notice (ADR 0032
/// decision 7).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct AdjustCoverArgs {
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    /// Leg id `n` is `covers[n − 1]`.
    pub covers: [u64; MAX_LEGS],
    pub refs_root: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: AdjustCoverArgs)]
pub struct AdjustCover<'info> {
    pub operator: Signer<'info>,

    /// Pays the pending adjustment's rent and gets it back; never the
    /// operator key (plan D28).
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

    /// Read for the coverage gate; written for `mutation_seq` only.
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// Read for its totals, carried by `GuaranteeState` (ADR 0036 decision 14c).
    #[account(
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

    /// Anchor creates it before any constraint is checked, so a second
    /// proposal fails "already in use" here (the `PENDING_ADJ` check in the
    /// handler stays as the stated rule).
    #[account(
        init,
        payer = payer,
        space = PENDING_ADJUSTMENT_SIZE,
        seeds = [ADJUSTMENT_SEED, guarantee.key().as_ref()],
        bump,
    )]
    pub pending: Box<Account<'info, PendingAdjustment>>,

    /// Read for its freeze state, as in `register_guarantee` (ADR 0020).
    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    pub system_program: Program<'info, System>,
}

/// Permissionless: no signer account; the fee payer only pays fees.
#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct FinalizeCoverAdjustment<'info> {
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
        mut,
        close = payer,
        seeds = [ADJUSTMENT_SEED, guarantee.key().as_ref()],
        bump = pending.bump,
        has_one = guarantee,
        has_one = payer,
        constraint = pending.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub pending: Box<Account<'info, PendingAdjustment>>,

    /// CHECK: receives the pending adjustment's rent; must be the payer it
    /// stored (`has_one` above).
    #[account(mut)]
    pub payer: UncheckedAccount<'info>,

    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct CancelCoverAdjustment<'info> {
    pub authority: Signer<'info>,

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
        constraint = (reserve_config.is_operator(&authority.key()) || protocol.can_veto(&authority.key())) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    /// Written for `mutation_seq` only.
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// Read for its totals, carried by `GuaranteeState` (ADR 0036 decision 14c).
    #[account(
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
        close = payer,
        seeds = [ADJUSTMENT_SEED, guarantee.key().as_ref()],
        bump = pending.bump,
        has_one = guarantee,
        has_one = payer,
        constraint = pending.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub pending: Box<Account<'info, PendingAdjustment>>,

    /// CHECK: receives the pending adjustment's rent; must be the payer it
    /// stored (`has_one` above).
    #[account(mut)]
    pub payer: UncheckedAccount<'info>,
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
/// `anchor`, `[anchor + k·interval, anchor + k·interval + window)`, and `k`
/// is later than the anniversary of `last` (spec §5.2; ADR 0032). A missed
/// window is lost; the clock stepping back never reopens one. A non-positive
/// `interval` (adjustments off) is never in a window.
pub fn in_new_window(anchor: i64, last: i64, now: i64, interval: i64, window: i64) -> bool {
    let (Some(since), Some(last_since)) = (now.checked_sub(anchor), last.checked_sub(anchor))
    else {
        return false;
    };
    if interval <= 0 || since < interval {
        return false;
    }
    let k = since / interval;
    since % interval < window && k > last_since.max(0) / interval
}

/// What an accepted step adds: the increase and the totals after it.
pub struct Step {
    pub delta: u64,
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
    covers: &[u64; MAX_LEGS],
    now: i64,
) -> Result<Step> {
    // Rule 1: the entry checks of `register_guarantee`; this adds liability.
    require!(!protocol.is_paused(), MutavError::Paused);
    require!(!reserve_config.is_sandboxed(), MutavError::ReserveSandboxed);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    require!(!reserve_frozen, MutavError::ReserveFrozen);
    let before = coverage_snapshot(reserve_config, protocol, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // Rule 2: in good standing. A claim filed during the delay blocks the
    // finalize (the front-running guard, ADR 0032 decision A).
    require!(g.status == GUARANTEE_ACTIVE, MutavError::GuaranteeNotActive);
    require!(g.open_claims == 0, MutavError::OpenClaims);
    require!(
        g.legs.iter().all(|l| l.paid == 0),
        MutavError::GuaranteeHasPayments
    );

    // Rule 3 and decision C: a posted, dated, unexpired index.
    let cap = reserve_config.cap_eff(protocol);
    require!(cap > 0, MutavError::CoverAdjustmentOff);
    require!(
        now <= reserve_config.max_cover_adjust_until,
        MutavError::CoverAdjustmentCapExpired
    );

    // Rule 5: per leg, increase only, within the cap (a zero leg stays
    // zero); the total goes up.
    for (l, new) in g.legs.iter().zip(covers) {
        require!(
            l.cover <= *new && *new <= max_adjusted_cover(l.cover, cap)?,
            MutavError::CoverAdjustmentOutOfBounds
        );
    }
    let old_total = g.total_cover()?;
    let new_total = covers.iter().try_fold(0u64, |t, c| {
        t.checked_add(*c).ok_or(MutavError::MathOverflow)
    })?;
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
        delta,
        cover_total_after,
        coverage_after,
    })
}

pub(crate) fn bump_mutation_seq(state: &mut VaultState) -> Result<()> {
    state.mutation_seq = state
        .mutation_seq
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    Ok(())
}

pub fn handle_adjust_cover(ctx: Context<AdjustCover>, args: AdjustCoverArgs) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    // 0 means "none" in the anniversary fields, so a proposal at time 0 would
    // record nothing (audit #3 NEW-R1-4).
    require!(now > 0, MutavError::InvalidParameter);
    let pending_at = u32::try_from(now).map_err(|_| MutavError::MathOverflow)?;
    let product = &ctx.accounts.product;
    let g = &mut ctx.accounts.guarantee;
    // One pending adjustment at a time (ADR 0032 decision A).
    require!(
        g.flags & G_FLAG_PENDING_ADJ == 0,
        MutavError::AdjustmentPending
    );
    require!(product.adjust_enabled != 0, MutavError::CoverAdjustmentOff);
    // Rule 4: the anniversary window. The first adjustment may come any time
    // and anchors the anniversaries; each later one only inside a window
    // after one, once per window. `cover_adjusted_at` moves only at finalize,
    // so a cancelled proposal can be proposed again in the same window.
    if g.cover_anniversary_at != 0 {
        require!(
            in_new_window(
                g.cover_anniversary_at.into(),
                g.cover_adjusted_at.into(),
                now,
                product.adjust_interval_secs,
                product.adjust_window_secs,
            ),
            MutavError::CoverAdjustTooSoon
        );
    }
    check_step(
        &ctx.accounts.reserve_config,
        &ctx.accounts.protocol,
        &ctx.accounts.state,
        ctx.accounts.reserve.is_frozen(),
        g,
        &args.covers,
        now,
    )?;
    let ready_at = now
        .checked_add(product.adjust_delay_secs)
        .ok_or(MutavError::MathOverflow)?;

    g.flags |= G_FLAG_PENDING_ADJ;
    let p = &mut ctx.accounts.pending;
    p.version = PROGRAM_LAYOUT_VERSION;
    p.bump = ctx.bumps.pending;
    p.guarantee = g.key();
    p.covers = args.covers;
    p.refs_root = args.refs_root;
    p.pending_at = pending_at;
    p.payer = ctx.accounts.payer.key();
    bump_mutation_seq(&mut ctx.accounts.state)?;

    let reserve = ctx.accounts.reserve_config.key();
    let g = &ctx.accounts.guarantee;
    emit_event!(
        ctx,
        CoverAdjustmentProposed {
            reserve,
            ts: now,
            agency_key: args.agency_key,
            agency_seq: args.agency_seq,
            refs_root: args.refs_root,
            old_covers: g.legs.map(|l| l.cover),
            covers: args.covers,
            ready_at,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            args.agency_key,
            args.agency_seq,
            g,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}

pub fn handle_finalize_cover_adjustment(
    ctx: Context<FinalizeCoverAdjustment>,
    agency_key: [u8; 16],
    agency_seq: u32,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let product = &ctx.accounts.product;
    let p = &ctx.accounts.pending;
    let g = &mut ctx.accounts.guarantee;
    require!(
        g.flags & G_FLAG_PENDING_ADJ != 0,
        MutavError::AdjustmentNotReady
    );
    let pending_at = i64::from(p.pending_at);
    let ready_at = pending_at
        .checked_add(product.adjust_delay_secs)
        .ok_or(MutavError::MathOverflow)?;
    require!(now >= ready_at, MutavError::AdjustmentNotReady);
    // A proposal lives `adjust_proposal_lifetime_secs` (at most the window):
    // its finalize can never reach the next window, so a missed window stays
    // lost (ADR 0032). An expired one only blocks a new proposal until it is
    // cancelled.
    let expires_at = pending_at
        .checked_add(product.adjust_proposal_lifetime_secs)
        .ok_or(MutavError::MathOverflow)?;
    require!(now < expires_at, MutavError::AdjustmentExpired);
    let step = check_step(
        &ctx.accounts.reserve_config,
        &ctx.accounts.protocol,
        &ctx.accounts.state,
        ctx.accounts.reserve.is_frozen(),
        g,
        &p.covers,
        now,
    )?;

    // ADR 0038 d3 and d2: the agency's exposure limit and the new-cover
    // budget count the increase. A refused finalize may be retried until the
    // proposal expires.
    crate::instructions::operator::register_guarantee::require_within_exposure(
        &ctx.accounts.book,
        step.delta,
    )?;
    ctx.accounts.state.charge_new_cover(
        now.div_euclid(SECONDS_PER_DAY),
        step.delta,
        ctx.accounts.reserve_config.caps.max_new_cover_per_period,
    )?;

    // Effects, in place (spec §14.2 R6). The book moves with `state` by the
    // same amount (plan §4), checked.
    let book = &mut ctx.accounts.book;
    book.remaining_cover_sum = book
        .remaining_cover_sum
        .checked_add(step.delta)
        .ok_or(MutavError::MathOverflow)?;
    let (old_covers, old_refs_root) = (g.legs.map(|l| l.cover), g.refs_root);
    for (l, c) in g.legs.iter_mut().zip(p.covers) {
        l.cover = c;
    }
    g.refs_root = p.refs_root;
    // The window is the proposal's, so the delay never pushes it.
    g.cover_adjusted_at = p.pending_at;
    if g.cover_anniversary_at == 0 {
        g.cover_anniversary_at = p.pending_at;
    }
    g.flags &= !G_FLAG_PENDING_ADJ;
    let state = &mut ctx.accounts.state;
    state.remaining_cover_total = step.cover_total_after;
    state.coverage_required = step.coverage_after;
    bump_mutation_seq(state)?;

    let reserve = ctx.accounts.reserve_config.key();
    let (g, state) = (&ctx.accounts.guarantee, &ctx.accounts.state);
    emit_event!(
        ctx,
        CoverAdjusted {
            reserve,
            ts: now,
            agency_key,
            agency_seq,
            old_refs_root,
            refs_root: g.refs_root,
            old_covers,
            covers: g.legs.map(|l| l.cover),
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            cover_adjusted_at: g.cover_adjusted_at.into(),
            cover_anniversary_at: g.cover_anniversary_at.into(),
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

pub fn handle_cancel_cover_adjustment(
    ctx: Context<CancelCoverAdjustment>,
    agency_key: [u8; 16],
    agency_seq: u32,
) -> Result<()> {
    let g = &mut ctx.accounts.guarantee;
    require!(
        g.flags & G_FLAG_PENDING_ADJ != 0,
        MutavError::AdjustmentNotReady
    );
    g.flags &= !G_FLAG_PENDING_ADJ;
    bump_mutation_seq(&mut ctx.accounts.state)?;

    let reserve = ctx.accounts.reserve_config.key();
    emit_event!(
        ctx,
        CoverAdjustmentCancelled {
            reserve,
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            agency_seq,
            by: ctx.accounts.authority.key(),
            refs_root: ctx.accounts.pending.refs_root,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The rental product's timings (plan D10).
    const YEAR: i64 = 365 * 86_400;
    const WINDOW: i64 = 30 * 86_400;

    fn win(anchor: i64, last: i64, now: i64) -> bool {
        in_new_window(anchor, last, now, YEAR, WINDOW)
    }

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
        const Y: i64 = YEAR;
        const W: i64 = WINDOW;
        let a = 1_700_000_000;
        // Last = the anchor (the first adjustment).
        assert!(!win(a, a, a + Y - 1));
        assert!(win(a, a, a + Y));
        assert!(win(a, a, a + Y + W - 1));
        assert!(!win(a, a, a + Y + W));
        assert!(win(a, a, a + 2 * Y));
        // Once per window.
        assert!(!win(a, a + Y + 5, a + Y + 6));
        assert!(win(a, a + Y + 5, a + 2 * Y + 5));
        // Clock before the anchor or the last adjustment.
        assert!(!win(a, a, a - 1));
        assert!(!win(a, a + 2 * Y, a + Y + 1));
        // No overflow.
        assert!(!win(i64::MIN, 0, i64::MAX));
        assert!(!win(i64::MAX, i64::MAX, i64::MIN));
        // Adjustments off: never a window, never a division by zero.
        assert!(!in_new_window(a, a, a + Y, 0, 0));
        assert!(!in_new_window(a, a, a + Y, -1, W));
        // Other product timings.
        assert!(in_new_window(a, a, a + 100, 100, 10));
        assert!(!in_new_window(a, a, a + 110, 100, 10));
    }

    use proptest::prelude::*;

    const Y: i64 = YEAR;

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
            WINDOW as i128,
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
            prop_assert_eq!(win(anchor, last, now), naive_window(anchor, last, now));
        }

        /// The same, with `last` and `now` drawn near anniversaries.
        #[test]
        fn in_new_window_at_the_edges(
            anchor in -40 * Y..=40 * Y,
            kl in 0i64..=3, ol in -2i64..=2,
            kn in -1i64..=4, on in prop::sample::select(vec![
                -1, 0, 1, WINDOW - 1, WINDOW,
            ]),
        ) {
            let anchor = 1_700_000_000 + anchor;
            let last = anchor + kl * Y + ol;
            let now = anchor + kn * Y + on;
            prop_assert_eq!(win(anchor, last, now), naive_window(anchor, last, now));
        }
    }
}
