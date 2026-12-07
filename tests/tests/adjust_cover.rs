//! `adjust_cover`, `finalize_cover_adjustment` and `cancel_cover_adjustment`
//! (spec §5.2; ADR 0032): the yearly rent adjustment raises a guarantee's
//! covers after a 48 h delay. Happy path, every error, the cap, its date, the
//! window, the delay, the veto and the gate edges, and the
//! `remaining_cover_total` invariant.

use anchor_lang::prelude::Pubkey;
use litesvm::types::TransactionResult;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{CoverAdjusted, CoverAdjustmentCancelled, CoverAdjustmentProposed},
    AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const T0: i64 = 1_700_000_000;
const YEAR: i64 = COVER_ADJUST_INTERVAL_SECS;
/// The admin's posted index: 4.5% (the higher of IGP-M and IPCA).
const CAP_BPS: u16 = 450;
const D: u64 = 6_000 * BRL;
const E: u64 = 12_000 * BRL;

/// A funded reserve, the cap posted, one guarantee registered at `T0`, the
/// clock one year later.
fn setup() -> (Fixture, LegacyGuaranteeArgs) {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)])
        .expect("post the cap");
    set_time(&mut f.svm, T0);
    let args = guarantee_args(unique_hash(), D, E);
    f.register(args.clone()).expect("register");
    set_time(&mut f.svm, T0 + YEAR);
    (f, args)
}

const DELAY: i64 = COVER_ADJUST_DELAY_SECS;

fn now(f: &Fixture) -> i64 {
    clock(&f.svm).unix_timestamp
}

/// Dates the posted cap 45 days from now (ADR 0032 decision C).
fn date_cap(f: &mut Fixture) {
    let until = now(f) + MAX_COVER_ADJUST_VALIDITY_SECS;
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(until)])
        .expect("date the cap");
}

/// The whole flow: date the cap, propose now, wait out the delay, finalize.
/// Returns the finalize; a refused proposal returns its error with the clock
/// unmoved.
fn adjust(f: &mut Fixture, id: [u8; 32], args: AdjustCoverArgs) -> TransactionResult {
    date_cap(f);
    f.adjust_cover(id, args)?;
    let t = now(f);
    set_time(&mut f.svm, t + DELAY);
    f.finalize_cover_adjustment(id)
}

/// `adjust` by one unit on the default leg.
fn adjust_bump(f: &mut Fixture, id: [u8; 32]) -> TransactionResult {
    let a = bump(f, &id);
    adjust(f, id, a)
}

fn up(default_cover: u64, exit_cover: u64) -> AdjustCoverArgs {
    AdjustCoverArgs {
        default_cover,
        exit_cover,
        refs_hash: unique_hash(),
    }
}

/// Both legs raised by exactly the cap.
fn full() -> AdjustCoverArgs {
    up(D * 10_450 / 10_000, E * 10_450 / 10_000)
}

#[test]
fn adjust_raises_the_covers_and_books_the_increase() {
    let (mut f, g) = setup();
    let before = f.state();
    let a = full();
    let meta = adjust(&mut f, g.id, a.clone()).expect("adjust");

    let x = f.guarantee(&g.id);
    assert_eq!((x.default_cover, x.exit_cover), (6_270 * BRL, 12_540 * BRL));
    assert_eq!(x.refs_hash, a.refs_hash);
    assert_eq!(x.cover_adjusted_at, T0 + YEAR);
    assert_eq!((x.default_paid, x.exit_paid, x.open_claims), (0, 0, 0));
    assert_eq!((x.registered_at, x.status), (T0, GUARANTEE_ACTIVE));

    let delta = 810 * BRL;
    let s = f.state();
    assert_eq!(
        s.remaining_cover_total,
        before.remaining_cover_total + delta
    );
    assert_eq!(s.coverage_required, s.remaining_cover_total, "c = 1.0");
    assert_eq!(s.active_guarantees, before.active_guarantees);

    let ev = events::<CoverAdjusted>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.config, e.ts, e.id),
        (f.pdas.config, T0 + YEAR + DELAY, g.id)
    );
    assert_eq!((e.old_refs_hash, e.refs_hash), (g.refs_hash, a.refs_hash));
    assert_eq!((e.old_default_cover, e.old_exit_cover), (D, E));
    assert_eq!(
        (e.default_cover, e.exit_cover),
        (a.default_cover, a.exit_cover)
    );
    assert_eq!(
        (e.remaining_cover_total, e.coverage_required),
        (s.remaining_cover_total, s.coverage_required)
    );
    // The proposal time and the anchor (audit #3 E-R1-2).
    assert_eq!(
        (e.cover_adjusted_at, e.cover_anniversary_at),
        (T0 + YEAR, T0 + YEAR)
    );
}

#[test]
fn one_leg_alone_may_rise() {
    let (mut f, g) = setup();
    adjust(&mut f, g.id, up(D + BRL, E)).expect("default leg only");
    assert_eq!(f.guarantee(&g.id).exit_cover, E);
}

#[test]
fn a_zero_leg_stays_zero() {
    let (mut f, _) = setup();
    set_time(&mut f.svm, T0);
    let g = guarantee_args(unique_hash(), D, 0);
    f.register(g.clone()).unwrap();
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.id, up(D, 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.id, up(D + BRL, 0)).expect("default leg");
}

// ---------------------------------------------------------------------------
// The cap (rule 5)
// ---------------------------------------------------------------------------

#[test]
fn a_leg_above_the_cap_is_refused() {
    let (mut f, g) = setup();
    let a = full();
    assert_mutav_err(
        adjust(&mut f, g.id, up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        adjust(&mut f, g.id, up(a.default_cover, a.exit_cover + 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.id, a).expect("at the cap");
}

#[test]
fn the_cap_rounds_down() {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(1)])
        .unwrap();
    set_time(&mut f.svm, T0);
    // 9_999 × 1.0001 = 9_999.9999 → 9_999: no room on this leg.
    let g = guarantee_args(unique_hash(), 9_999, 0);
    f.register(g.clone()).unwrap();
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.id, up(10_000, 0)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn a_decrease_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        adjust(&mut f, g.id, up(D - 1, E + BRL)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        adjust(&mut f, g.id, up(D + BRL, E - 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn an_unchanged_cover_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        adjust(&mut f, g.id, up(D, E)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn adjustments_are_off_until_the_admin_posts_a_cap() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(0)])
        .unwrap();
    assert_mutav_err(adjust(&mut f, g.id, full()), MutavError::CoverAdjustmentOff);
}

#[test]
fn a_fresh_config_has_adjustments_off() {
    let f = Fixture::new();
    assert_eq!(f.config().caps.max_cover_adjust_bps, 0);
}

#[test]
fn the_cap_is_bounded_by_the_program() {
    let mut f = Fixture::new();
    assert_mutav_err(
        f.set_config(vec![ReserveParam::MaxCoverAdjustBps(
            MAX_COVER_ADJUST_BPS + 1,
        )]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(MAX_COVER_ADJUST_BPS)])
        .expect("at the bound");
}

#[test]
fn only_the_admin_sets_the_cap() {
    let mut f = Fixture::new();
    let op = f.operator.insecure_clone();
    let ix = f.set_config_ix(&op.pubkey(), vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)]);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
}

#[test]
fn a_per_guarantee_cap_lowered_after_registration_blocks_the_increase() {
    // The guarantee stays valid above the new cap; it just cannot grow.
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverPerGuarantee(D + E - BRL)])
        .unwrap();
    assert_mutav_err(
        adjust(&mut f, g.id, full()),
        MutavError::GuaranteeCapExceeded,
    );
    assert_eq!(f.guarantee(&g.id).default_cover, D);
    let c = Claim::on(&g, BRL);
    f.file_claim(c).expect("claims still run");
}

#[test]
fn the_per_guarantee_cap_still_binds() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverPerGuarantee(D + E)])
        .unwrap();
    assert_mutav_err(
        adjust(&mut f, g.id, up(D + 1, E)),
        MutavError::GuaranteeCapExceeded,
    );
}

// ---------------------------------------------------------------------------
// The anniversary window (rule 4)
// ---------------------------------------------------------------------------

const WINDOW: i64 = COVER_ADJUST_WINDOW_SECS;

/// `setup`, with the first adjustment made at `T0 + YEAR`: the anchor.
fn anchored() -> (Fixture, LegacyGuaranteeArgs, i64) {
    let (mut f, g) = setup();
    adjust(&mut f, g.id, up(D + BRL, E)).expect("first adjustment");
    (f, g, T0 + YEAR)
}

/// One unit more on the default leg: always within the cap.
fn bump(f: &Fixture, id: &[u8; 32]) -> AdjustCoverArgs {
    let x = f.guarantee(id);
    up(x.default_cover + 1, x.exit_cover)
}

#[test]
fn the_first_adjustment_may_come_any_time_and_anchors_the_anniversary() {
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + 1);
    adjust(&mut f, g.id, full()).expect("the day after registration");
    let x = f.guarantee(&g.id);
    assert_eq!(
        (x.cover_adjusted_at, x.cover_anniversary_at),
        (T0 + 1, T0 + 1)
    );
}

#[test]
fn a_later_adjustment_waits_for_the_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR - 1);
    let next = bump(&f, &g.id);
    assert_mutav_err(
        adjust(&mut f, g.id, next.clone()),
        MutavError::CoverAdjustTooSoon,
    );
    set_time(&mut f.svm, a + YEAR);
    adjust(&mut f, g.id, next).expect("on the anniversary");
    let x = f.guarantee(&g.id);
    assert_eq!((x.cover_adjusted_at, x.cover_anniversary_at), (a + YEAR, a));
}

#[test]
fn the_window_closes_thirty_days_after_the_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW - 1);
    adjust_bump(&mut f, g.id).expect("the window's last second");

    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW);
    assert_mutav_err(adjust_bump(&mut f, g.id), MutavError::CoverAdjustTooSoon);
}

#[test]
fn one_adjustment_per_window() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + 10);
    adjust_bump(&mut f, g.id).unwrap();
    set_time(&mut f.svm, a + YEAR + 20);
    assert_mutav_err(adjust_bump(&mut f, g.id), MutavError::CoverAdjustTooSoon);
    set_time(&mut f.svm, a + 2 * YEAR);
    adjust_bump(&mut f, g.id).expect("the next window");
}

#[test]
fn a_late_adjustment_does_not_move_the_next_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW - 1);
    adjust_bump(&mut f, g.id).unwrap();
    // Less than a year after the last adjustment, but in the next window.
    set_time(&mut f.svm, a + 2 * YEAR);
    adjust_bump(&mut f, g.id).expect("anchored, no drift");
    assert_eq!(f.guarantee(&g.id).cover_anniversary_at, a);
}

#[test]
fn a_missed_window_is_lost_and_not_caught_up() {
    let (mut f, g, a) = anchored();
    // The first window passed with no adjustment.
    set_time(&mut f.svm, a + YEAR + WINDOW + 86_400);
    assert_mutav_err(adjust_bump(&mut f, g.id), MutavError::CoverAdjustTooSoon);
    // The next window takes one capped step, not two.
    set_time(&mut f.svm, a + 2 * YEAR + 86_400);
    let x = f.guarantee(&g.id);
    let max = x.default_cover * 10_450 / 10_000;
    assert_mutav_err(
        adjust(&mut f, g.id, up(max + 1, x.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.id, up(max, x.exit_cover)).expect("one step");
    assert_eq!(f.guarantee(&g.id).cover_anniversary_at, a);
}

#[test]
fn calendar_anniversaries_stay_in_the_window_across_leap_years() {
    // The lease's anniversary moves one day later per leap year against the
    // 365-day period. 28 years drift 7 days, well inside 30.
    let (mut f, g, a) = anchored();
    for year in 1..=28i64 {
        let calendar = a + year * YEAR + (year / 4) * 86_400;
        set_time(&mut f.svm, calendar);
        adjust_bump(&mut f, g.id).unwrap_or_else(|e| panic!("year {year}: {e:?}"));
    }
}

#[test]
fn the_clock_stepping_back_never_reopens_a_window() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + 5);
    adjust_bump(&mut f, g.id).unwrap();
    for t in [a + YEAR + 1, a + 5, a - 1, T0] {
        set_time(&mut f.svm, t);
        assert_mutav_err(adjust_bump(&mut f, g.id), MutavError::CoverAdjustTooSoon);
    }
}

// ---------------------------------------------------------------------------
// Good standing (rule 2)
// ---------------------------------------------------------------------------

#[test]
fn an_open_claim_blocks_the_adjustment() {
    let (mut f, g) = setup();
    f.file_claim(Claim::on(&g, BRL)).unwrap();
    assert_mutav_err(adjust(&mut f, g.id, full()), MutavError::OpenClaims);
}

#[test]
fn a_paid_claim_blocks_every_later_adjustment() {
    // A paid claim proves a delinquency: no more cover on that lease, on
    // either leg, even once no claim is open.
    for leg in [LEG_DEFAULT, LEG_EXIT] {
        let (mut f, g) = setup();
        let c = Claim::on(&g, BRL).leg(leg);
        f.file_claim(c).unwrap();
        f.pay_claim(c).unwrap();
        assert_eq!(f.guarantee(&g.id).open_claims, 0);
        assert_mutav_err(
            adjust(&mut f, g.id, full()),
            MutavError::GuaranteeHasPayments,
        );
    }
}

#[test]
fn claims_after_an_adjustment_use_the_new_cover() {
    let (mut f, g) = setup();
    adjust(&mut f, g.id, full()).unwrap();
    // The default leg is claimable up to 6,270 now, above the old 6,000.
    let c = Claim::on(&g, D + 100 * BRL);
    f.file_claim(c).expect("file above the old cover");
    // Inside the post-adjustment cooldown: the protocol admin approves.
    f.approve_claim(c).expect("approve");
    f.pay_claim(c).expect("pay above the old cover");
    let x = f.guarantee(&g.id);
    assert_eq!(x.default_paid, D + 100 * BRL);
    assert_eq!(
        remaining_cover(&x),
        6_270 * BRL + 12_540 * BRL - (D + 100 * BRL)
    );
}

const COOLDOWN: i64 = COVER_ADJUST_CLAIM_COOLDOWN_SECS;

/// `[finalize, file, pay]` in one transaction, signed by the operator.
fn finalize_file_pay(f: &mut Fixture, id: [u8; 32], c: Claim) -> TransactionResult {
    let op = f.operator.insecure_clone();
    let payer = f.payer.insecure_clone();
    let payments = f.config().payments_account;
    let ixs = [
        f.finalize_cover_adjustment_ix(id),
        f.file_claim_ix(&op.pubkey(), c),
        f.pay_claim_ix(&op.pubkey(), c, &payments),
    ];
    send_ixs(&mut f.svm, &ixs, &[&payer, &op])
}

#[test]
#[ignore = "layout pass 2.6: the bridge cannot run the legacy finalize and a layout claim in one transaction"]
fn finalize_file_and_pay_in_one_transaction_need_the_admin_approval() {
    // Audit #3 NEW-R1-1: the raised cover is not claimable in the finalize's
    // own transaction without the protocol admin, even below the per-call
    // cap.
    let (mut f, g, a) = proposed();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    let c = Claim::on(&g, a.default_cover);
    assert!(c.amount <= test_caps().max_claim_per_call);
    let before = f.state();
    assert_mutav_err(
        finalize_file_pay(&mut f, g.id, c),
        MutavError::ClaimNeedsApproval,
    );
    let x = f.guarantee(&g.id);
    assert_eq!((x.default_cover, x.open_claims), (D, 0), "all rolled back");
    assert_eq!(
        f.state().remaining_cover_total,
        before.remaining_cover_total
    );

    // With the approval it pays (the approval needs the filing first).
    let op = f.operator.insecure_clone();
    let payer = f.payer.insecure_clone();
    let ixs = [
        f.finalize_cover_adjustment_ix(g.id),
        f.file_claim_ix(&op.pubkey(), c),
    ];
    send_ixs(&mut f.svm, &ixs, &[&payer, &op]).expect("finalize + file");
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    f.approve_claim(c).expect("approve");
    f.pay_claim(c).expect("pay with the approval");
    assert_eq!(f.guarantee(&g.id).default_paid, a.default_cover);
}

#[test]
fn the_cooldown_runs_from_the_proposal_and_then_the_per_call_cap_applies() {
    let (mut f, g) = setup();
    adjust(&mut f, g.id, full()).unwrap();
    let adjusted_at = f.guarantee(&g.id).cover_adjusted_at;
    assert_eq!(adjusted_at, T0 + YEAR);

    // Filed one second before the cooldown ends: approval needed.
    set_time(&mut f.svm, adjusted_at + COOLDOWN - 1);
    let c = Claim::on(&g, BRL);
    f.file_claim(c).unwrap();

    // Filed at the cooldown's end: the normal rules.
    set_time(&mut f.svm, adjusted_at + COOLDOWN);
    let small = Claim::on(&g, BRL);
    let big = Claim::on(&g, 11_000 * BRL).leg(LEG_EXIT);
    assert!(big.amount > test_caps().max_claim_per_call);
    f.file_claim(small).unwrap();
    f.file_claim(big).unwrap();

    // The earlier filing, paid after the cooldown: the filing time decides.
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    // Within the per-call cap no approval; above it, still the approval of
    // the exact amount.
    f.pay_claim(small).expect("no approval after the cooldown");
    assert_mutav_err(f.pay_claim(big), MutavError::ClaimCallCapExceeded);
    f.approve_claim(big).unwrap();
    f.pay_claim(big).expect("approved above the per-call cap");
}

#[test]
fn a_guarantee_never_adjusted_pays_without_approval() {
    let (mut f, g) = setup();
    assert_eq!(f.guarantee(&g.id).cover_adjusted_at, 0);
    let c = Claim::on(&g, D);
    f.file_claim(c).unwrap();
    f.pay_claim(c).expect("no cooldown without an adjustment");
}

#[test]
fn close_after_an_adjustment_releases_the_adjusted_cover() {
    for reason in [CLOSE_RELEASED, CLOSE_VOID] {
        let (mut f, g) = setup();
        adjust(&mut f, g.id, full()).unwrap();
        let meta = f.close_guarantee_reason(g.id, reason).unwrap();
        assert!(
            events::<CoverAdjustmentCancelled>(&meta).is_empty(),
            "nothing pending"
        );
        let s = f.state();
        assert_eq!((s.remaining_cover_total, s.coverage_required), (0, 0));
    }
}

#[test]
fn the_cap_in_force_at_each_adjustment_applies() {
    let (mut f, g) = setup();
    adjust(&mut f, g.id, full()).unwrap();
    let (d1, e1) = (6_270 * BRL, 12_540 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(100)])
        .unwrap();
    // The next anniversary of the first adjustment (`T0 + YEAR`).
    set_time(&mut f.svm, T0 + 2 * YEAR);
    // 1% of the adjusted cover, not 4.5%.
    assert_mutav_err(
        adjust(&mut f, g.id, up(d1 * 10_101 / 10_000, e1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.id, up(d1 * 10_100 / 10_000, e1 * 10_100 / 10_000))
        .expect("compounds on the adjusted cover");
}

#[test]
fn a_closed_guarantee_is_refused() {
    let (mut f, g) = setup();
    f.close_guarantee(g.id).unwrap();
    assert_mutav_err(adjust(&mut f, g.id, full()), MutavError::GuaranteeNotActive);
}

#[test]
fn an_unknown_guarantee_fails() {
    let (mut f, _) = setup();
    assert!(adjust(&mut f, unique_hash(), full()).is_err());
}

#[test]
fn a_non_operator_is_refused() {
    let (mut f, g) = setup();
    let others = [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ];
    for k in &others {
        let ix = f.adjust_cover_ix(&k.pubkey(), g.id, full());
        assert_mutav_err(f.send(ix, k), MutavError::Unauthorized);
    }
    assert_eq!(f.guarantee(&g.id).default_cover, D);
}

// ---------------------------------------------------------------------------
// The gate (rules 1 and 7)
// ---------------------------------------------------------------------------

#[test]
fn adjust_is_refused_while_paused() {
    let (mut f, g) = setup();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    assert_mutav_err(adjust(&mut f, g.id, full()), MutavError::Paused);
}

#[test]
fn adjust_is_refused_in_under_coverage() {
    // The cap is dated first: the fixture's `set_config` runs a `refresh`,
    // which would recompute the mode.
    let (mut f, g) = setup();
    date_cap(&mut f);
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    f.write_state(&s);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::UnderCovered);

    // Checked inline with the stored mode `Normal`.
    let (mut f, g) = setup();
    date_cap(&mut f);
    let mut s = f.state();
    s.remaining_cover_total = s.brs_balance + 1;
    f.write_state(&s);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::UnderCovered);
}

#[test]
fn adjust_is_refused_on_a_frozen_reserve() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::ReserveFrozen);
}

#[test]
fn the_increase_must_fit_in_free_capital() {
    // Funded with exactly the cover at c = 1.0: no room for the increase.
    let mut f = Fixture::new();
    f.fund_reserve(D + E);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)])
        .unwrap();
    set_time(&mut f.svm, T0);
    let g = guarantee_args(unique_hash(), D, E);
    f.register(g.clone()).unwrap();
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.id, up(D + 1, E)),
        MutavError::InsufficientFreeCapital,
    );
    f.fund_reserve(1);
    adjust(&mut f, g.id, up(D + 1, E)).expect("one unit of room");
}

#[test]
fn adjustments_until_free_capital_runs_out_then_a_redemption_fill_is_refused() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    let inv = f.investor(20_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 20_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(MAX_COVER_ADJUST_BPS)])
        .unwrap();
    // 18,000 of cover at c = 1.0: free capital 2,000.
    let ids: Vec<[u8; 32]> = (0..10)
        .map(|_| {
            let g = guarantee_args(unique_hash(), 1_800 * BRL, 0);
            f.register(g.clone()).unwrap();
            g.id
        })
        .collect();
    // +50% each: two fit (900 + 900), the third does not.
    for id in &ids[..2] {
        adjust(&mut f, *id, up(2_700 * BRL, 0)).unwrap();
    }
    assert_mutav_err(
        adjust(&mut f, ids[2], up(2_700 * BRL, 0)),
        MutavError::InsufficientFreeCapital,
    );
    let s = f.state();
    assert_eq!(s.remaining_cover_total, 19_800 * BRL);

    // 200 of free capital left: a 1,000-share redemption cannot fill.
    let (r, seq) = f.request_redeem(&inv, &list, 1_000 * BRL);
    r.expect("request_redeem");
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[seq]),
        MutavError::InsufficientFreeCapital,
    );
    // Closing one adjusted guarantee frees its cover; the fill goes through.
    f.close_guarantee(ids[0]).unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq])
        .expect("fills once freed");
}

// ---------------------------------------------------------------------------
// The delay, finalize and cancel (ADR 0032 decisions A and D)
// ---------------------------------------------------------------------------

/// `setup`, the cap dated, and `full()` proposed at `T0 + YEAR`.
fn proposed() -> (Fixture, LegacyGuaranteeArgs, AdjustCoverArgs) {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let a = full();
    f.adjust_cover(g.id, a.clone()).expect("propose");
    (f, g, a)
}

#[test]
fn a_proposal_moves_nothing_until_finalized() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let before = f.state();
    let a = full();
    let meta = f.adjust_cover(g.id, a.clone()).expect("propose");
    let x = f.guarantee(&g.id);
    assert_eq!(
        (x.default_cover, x.exit_cover, x.refs_hash),
        (D, E, g.refs_hash)
    );
    assert_eq!(
        (
            x.pending_default_cover,
            x.pending_exit_cover,
            x.pending_refs_hash,
            x.pending_at
        ),
        (a.default_cover, a.exit_cover, a.refs_hash, T0 + YEAR)
    );
    assert_eq!((x.cover_adjusted_at, x.cover_anniversary_at), (0, 0));
    let s = f.state();
    assert_eq!(
        (s.remaining_cover_total, s.coverage_required),
        (before.remaining_cover_total, before.coverage_required)
    );
    let e = &events::<CoverAdjustmentProposed>(&meta)[0];
    assert_eq!(
        (e.config, e.ts, e.id, e.refs_hash),
        (f.pdas.config, T0 + YEAR, g.id, a.refs_hash)
    );
    assert_eq!(
        (
            e.old_default_cover,
            e.old_exit_cover,
            e.default_cover,
            e.exit_cover
        ),
        (D, E, a.default_cover, a.exit_cover)
    );
    assert_eq!(e.ready_at, T0 + YEAR + DELAY);
}

#[test]
fn finalize_waits_for_the_delay_and_applies_the_proposal() {
    let (mut f, g, a) = proposed();
    set_time(&mut f.svm, T0 + YEAR + DELAY - 1);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentNotReady,
    );
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    f.finalize_cover_adjustment(g.id)
        .expect("exactly at the delay");
    let x = f.guarantee(&g.id);
    assert_eq!(
        (x.default_cover, x.exit_cover, x.refs_hash),
        (a.default_cover, a.exit_cover, a.refs_hash)
    );
    // The window is the proposal's.
    assert_eq!(
        (x.cover_adjusted_at, x.cover_anniversary_at),
        (T0 + YEAR, T0 + YEAR)
    );
    assert_eq!(
        (
            x.pending_default_cover,
            x.pending_exit_cover,
            x.pending_refs_hash,
            x.pending_at
        ),
        (0, 0, [0; 32], 0)
    );
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentNotReady,
    );
}

#[test]
fn finalize_without_a_proposal_fails() {
    let (mut f, g) = setup();
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentNotReady,
    );
}

#[test]
fn one_pending_adjustment_at_a_time() {
    let (mut f, g, _) = proposed();
    assert_mutav_err(
        f.adjust_cover(g.id, up(D + 1, E)),
        MutavError::AdjustmentPending,
    );
}

#[test]
fn a_claim_filed_during_the_delay_blocks_the_finalize() {
    // The front-running guard: an adjustment and a claim cannot land together.
    let (mut f, g, _) = proposed();
    let c = Claim::on(&g, BRL);
    f.file_claim(c).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::OpenClaims);
    // Paid and closed out, the lease is proven delinquent: still refused.
    f.pay_claim(c).unwrap();
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::GuaranteeHasPayments,
    );
    assert_eq!(f.guarantee(&g.id).default_cover, D);
}

#[test]
fn closing_a_guarantee_drops_its_pending_adjustment() {
    for reason in [CLOSE_RELEASED, CLOSE_VOID] {
        let (mut f, g, a) = proposed();
        let meta = f.close_guarantee_reason(g.id, reason).unwrap();
        // The drop is reported, by the operator (audit #3 E-R1-2).
        let ev = events::<CoverAdjustmentCancelled>(&meta);
        assert_eq!(ev.len(), 1);
        assert_eq!(
            (ev[0].config, ev[0].ts, ev[0].id, ev[0].by, ev[0].refs_hash),
            (
                f.pdas.config,
                T0 + YEAR,
                g.id,
                f.operator.pubkey(),
                a.refs_hash
            )
        );
        let x = f.guarantee(&g.id);
        assert_eq!(
            (
                x.pending_default_cover,
                x.pending_exit_cover,
                x.pending_refs_hash,
                x.pending_at
            ),
            (0, 0, [0; 32], 0)
        );
        set_time(&mut f.svm, T0 + YEAR + DELAY);
        assert_mutav_err(
            f.finalize_cover_adjustment(g.id),
            MutavError::AdjustmentNotReady,
        );
        assert_eq!(f.state().remaining_cover_total, 0);
    }
}

#[test]
fn finalize_rechecks_the_gate() {
    // Paused.
    let (mut f, g, _) = proposed();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::Paused);

    // Under-covered.
    let (mut f, g, _) = proposed();
    let mut s = f.state();
    s.remaining_cover_total = s.brs_balance + 1;
    f.write_state(&s);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::UnderCovered);

    // The reserve frozen since the proposal.
    let (mut f, g, _) = proposed();
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::ReserveFrozen);

    // Free capital gone since the proposal.
    let (mut f, g, _) = proposed();
    f.register(guarantee_args(unique_hash(), 40_000 * BRL - D - E, 0))
        .unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::InsufficientFreeCapital,
    );
}

/// T1d: the stored `mode == UNDER_COVERED` alone refuses the finalize. The
/// mode comes from a real `refresh` (while the reserve was frozen, so it
/// counted as 0 BRS); after the thaw the book, `coverage_required` and the
/// balance are consistent and the live snapshot is healthy.
#[test]
fn finalize_refused_in_stored_under_covered_mode() {
    let (mut f, g, a) = proposed();
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    f.refresh().expect("refresh");
    f.set_frozen(&reserve, false);
    set_time(&mut f.svm, T0 + YEAR + DELAY);

    let s = f.state();
    assert_eq!(s.mode, MODE_UNDER_COVERED);
    assert_eq!(s.remaining_cover_total, D + E, "the book");
    assert_eq!(s.brs_balance, f.balance(&reserve));
    assert!(
        s.coverage_required <= s.brs_balance,
        "snapshot healthy: {} > {}",
        s.coverage_required,
        s.brs_balance
    );
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::UnderCovered);

    // Only the mode blocked it: a refresh restores Normal and it passes.
    f.refresh().expect("refresh");
    assert_eq!(f.state().mode, MODE_NORMAL);
    f.finalize_cover_adjustment(g.id).expect("finalize");
    let after = f.guarantee(&g.id);
    assert_eq!(
        (after.default_cover, after.exit_cover),
        (a.default_cover, a.exit_cover)
    );
}

#[test]
fn finalize_uses_the_cap_in_force_then() {
    // Lowered below the proposed step.
    let (mut f, g, _) = proposed();
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(100)])
        .unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    // Turned off.
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(0)])
        .unwrap();
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::CoverAdjustmentOff,
    );

    // The per-guarantee cap lowered.
    let (mut f, g, _) = proposed();
    f.set_config(vec![ReserveParam::MaxCoverPerGuarantee(D + E)])
        .unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::GuaranteeCapExceeded,
    );
}

#[test]
fn an_expired_cap_blocks_the_finalize() {
    let (mut f, g) = setup();
    // Dated to expire one second before the delay ends.
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
        T0 + YEAR + DELAY - 1,
    )])
    .unwrap();
    f.adjust_cover(g.id, full()).expect("propose before expiry");
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::CoverAdjustmentCapExpired,
    );
    // Re-dated while the proposal is still inside its 30-day lifetime.
    date_cap(&mut f);
    f.finalize_cover_adjustment(g.id).expect("dated again");
}

// ---------------------------------------------------------------------------
// A proposal's 30-day lifetime (review M1)
// ---------------------------------------------------------------------------

#[test]
fn a_proposal_can_be_finalized_until_30_days_after_it() {
    let p = T0 + YEAR;
    let (mut f, g, _) = proposed();
    set_time(&mut f.svm, p + WINDOW - 1);
    date_cap(&mut f);
    f.finalize_cover_adjustment(g.id)
        .expect("the lifetime's last second");

    let (mut f, g, _) = proposed();
    set_time(&mut f.svm, p + WINDOW);
    date_cap(&mut f);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentExpired,
    );
}

#[test]
fn a_stuck_proposal_never_carries_into_the_next_window() {
    // Proposed in window 1, its finalize blocked by an expired cap date and
    // nobody cancels. In window 2 it cannot be finalized; cancelling it lets
    // the operator take window 2's one capped step, and no second one.
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + 5);
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(a + YEAR + 5)])
        .unwrap();
    f.adjust_cover(g.id, bump(&f, &g.id)).unwrap();
    set_time(&mut f.svm, a + YEAR + 5 + DELAY);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::CoverAdjustmentCapExpired,
    );

    set_time(&mut f.svm, a + 2 * YEAR + 1);
    date_cap(&mut f);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentExpired,
    );
    assert_mutav_err(
        f.adjust_cover(g.id, bump(&f, &g.id)),
        MutavError::AdjustmentPending,
    );
    let op = f.operator.insecure_clone();
    f.cancel_cover_adjustment(&op, g.id).expect("the way out");

    let x = f.guarantee(&g.id);
    let max = x.default_cover * 10_450 / 10_000;
    assert_mutav_err(
        f.adjust_cover(g.id, up(max + 1, x.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.adjust_cover(g.id, up(max, x.exit_cover)).unwrap();
    set_time(&mut f.svm, a + 2 * YEAR + 1 + DELAY);
    f.finalize_cover_adjustment(g.id).unwrap();
    assert_eq!(f.guarantee(&g.id).cover_adjusted_at, a + 2 * YEAR + 1);
    assert_mutav_err(
        f.adjust_cover(g.id, bump(&f, &g.id)),
        MutavError::CoverAdjustTooSoon,
    );
}

#[test]
fn a_stuck_first_proposal_expires_too() {
    // Proposed the day after registration, finalized 370 days later, it would
    // already sit inside window 1 of its own anchor.
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + 1);
    date_cap(&mut f);
    f.adjust_cover(g.id, full()).unwrap();
    set_time(&mut f.svm, T0 + 1 + 370 * 86_400);
    date_cap(&mut f);
    assert_mutav_err(
        f.finalize_cover_adjustment(g.id),
        MutavError::AdjustmentExpired,
    );
    let x = f.guarantee(&g.id);
    assert_eq!((x.default_cover, x.cover_anniversary_at), (D, 0));
}

#[test]
fn after_an_operator_compromise_the_pauser_or_a_guardian_cancels() {
    // Runbook (spec §5.2): revoke and pause, cancel each pending proposal,
    // then unpause.
    let guardian = Keypair::new();
    let (mut f, g, _) = proposed();
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();
    let (pauser, op) = (f.pauser.insecure_clone(), f.operator.insecure_clone());
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize_cover_adjustment(g.id), MutavError::Paused);
    // The revoked operator can no longer cancel; a guardian can.
    assert_mutav_err(
        f.cancel_cover_adjustment(&op, g.id),
        MutavError::Unauthorized,
    );
    f.cancel_cover_adjustment(&guardian, g.id)
        .expect("guardian");
    assert_eq!(f.guarantee(&g.id).pending_at, 0);

    // The pauser can too.
    let (mut f, g, _) = proposed();
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.cancel_cover_adjustment(&pauser, g.id).expect("pauser");
    assert_eq!(f.guarantee(&g.id).pending_at, 0);
}

#[test]
fn the_pauser_the_operator_or_a_guardian_cancels() {
    let guardian = Keypair::new();
    let (mut f, g, _) = proposed();
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();
    let op = f.operator.insecure_clone();
    let pauser = f.pauser.insecure_clone();
    for k in [&guardian, &pauser, &op] {
        f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
        if f.guarantee(&g.id).pending_at == 0 {
            date_cap(&mut f);
            f.adjust_cover(g.id, full()).unwrap();
        }
        let refs = f.guarantee(&g.id).pending_refs_hash;
        let meta = f.cancel_cover_adjustment(k, g.id).expect("cancel");
        let e = &events::<CoverAdjustmentCancelled>(&meta)[0];
        assert_eq!(
            (e.config, e.id, e.by, e.refs_hash),
            (f.pdas.config, g.id, k.pubkey(), refs)
        );
        let x = f.guarantee(&g.id);
        assert_eq!(
            (x.pending_at, x.pending_default_cover, x.default_cover),
            (0, 0, D)
        );
        set_time(&mut f.svm, T0 + YEAR + DELAY);
        assert_mutav_err(
            f.finalize_cover_adjustment(g.id),
            MutavError::AdjustmentNotReady,
        );
        set_time(&mut f.svm, T0 + YEAR);
    }
}

#[test]
fn a_stranger_or_the_admin_cannot_cancel() {
    let (mut f, g, _) = proposed();
    let admin = f.admin.insecure_clone();
    let stranger = Keypair::new();
    f.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    for k in [&admin, &stranger] {
        assert_mutav_err(f.cancel_cover_adjustment(k, g.id), MutavError::Unauthorized);
    }
    assert_ne!(f.guarantee(&g.id).pending_at, 0);
}

#[test]
fn cancel_works_while_paused_and_needs_a_pending_adjustment() {
    let (mut f, g, _) = proposed();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.cancel_cover_adjustment(&pauser, g.id)
        .expect("never paused");
    assert_mutav_err(
        f.cancel_cover_adjustment(&pauser, g.id),
        MutavError::AdjustmentNotReady,
    );
}

#[test]
fn a_correction_is_cancel_and_propose_again_in_the_window() {
    let (mut f, g, _) = anchored();
    let a = T0 + YEAR;
    set_time(&mut f.svm, a + YEAR + 10);
    date_cap(&mut f);
    let wrong = bump(&f, &g.id);
    f.adjust_cover(g.id, up(wrong.default_cover + 50, wrong.exit_cover))
        .unwrap();
    let op = f.operator.insecure_clone();
    f.cancel_cover_adjustment(&op, g.id).unwrap();
    // Same window: `cover_adjusted_at` moves only at finalize.
    set_time(&mut f.svm, a + YEAR + 20);
    f.adjust_cover(g.id, wrong.clone()).expect("proposed again");
    set_time(&mut f.svm, a + YEAR + 20 + DELAY);
    f.finalize_cover_adjustment(g.id).unwrap();
    let x = f.guarantee(&g.id);
    assert_eq!(
        (x.default_cover, x.cover_adjusted_at, x.cover_anniversary_at),
        (wrong.default_cover, a + YEAR + 20, a)
    );
    // Finalized: no second adjustment in that window.
    set_time(&mut f.svm, a + YEAR + 25 * 86_400);
    date_cap(&mut f);
    assert_mutav_err(
        f.adjust_cover(g.id, bump(&f, &g.id)),
        MutavError::CoverAdjustTooSoon,
    );
}

// ---------------------------------------------------------------------------
// The cap's date (ADR 0032 decision C)
// ---------------------------------------------------------------------------

#[test]
fn an_undated_cap_means_adjustments_are_off() {
    let (mut f, g) = setup();
    assert_eq!(f.config().max_cover_adjust_until, 0);
    assert_mutav_err(
        f.adjust_cover(g.id, full()),
        MutavError::CoverAdjustmentCapExpired,
    );
}

#[test]
fn a_cap_past_its_date_is_refused() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(T0 + YEAR)])
        .unwrap();
    f.adjust_cover(g.id, up(D + 1, E))
        .expect("on the date itself");
    let op = f.operator.insecure_clone();
    f.cancel_cover_adjustment(&op, g.id).unwrap();
    set_time(&mut f.svm, T0 + YEAR + 1);
    assert_mutav_err(
        f.adjust_cover(g.id, up(D + 1, E)),
        MutavError::CoverAdjustmentCapExpired,
    );
}

#[test]
fn the_cap_is_dated_at_most_45_days_ahead() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    assert_mutav_err(
        f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
            T0 + MAX_COVER_ADJUST_VALIDITY_SECS + 1,
        )]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(-1)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
        T0 + MAX_COVER_ADJUST_VALIDITY_SECS,
    )])
    .expect("at the bound");
    // A later, unrelated change still validates: a past date is allowed.
    set_time(&mut f.svm, T0 + 10 * YEAR);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)])
        .expect("an old date never blocks set_config");
}

// Invariant 3 with adjustments in any sequence (T1f) is checked after every
// step, every outcome predicted exactly, by the model in `adjust_cover_props.rs`
// (A1, A2); the old xorshift test here ignored its refusals.

#[test]
fn a_proposal_at_time_zero_is_refused() {
    // Audit #3 NEW-R1-4: 0 is the "none" sentinel of `pending_at`.
    let (mut f, g) = setup();
    date_cap(&mut f);
    set_time(&mut f.svm, 0);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::InvalidParameter);
    assert_eq!(f.guarantee(&g.id).pending_at, 0);
}
