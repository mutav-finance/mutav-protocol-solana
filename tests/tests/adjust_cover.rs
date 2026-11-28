//! `adjust_cover` (spec §5.2; ADR 0032): the yearly rent adjustment raises a
//! guarantee's covers. Happy path, every error, the cap, interval and gate
//! edges, and the `remaining_cover_total` invariant.

use mutav::{
    constants::*, errors::MutavError, events::CoverAdjusted, AdjustCoverArgs, ConfigParam,
    RegisterGuaranteeArgs,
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
fn setup() -> (Fixture, RegisterGuaranteeArgs) {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(CAP_BPS)])
        .expect("post the cap");
    set_time(&mut f.svm, T0);
    let args = guarantee_args(unique_hash(), D, E);
    f.register(args.clone()).expect("register");
    set_time(&mut f.svm, T0 + YEAR);
    (f, args)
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
    let meta = f.adjust_cover(g.id, a.clone()).expect("adjust");

    let x = f.guarantee(&g.id);
    assert_eq!((x.default_cover, x.exit_cover), (6_270 * BRL, 12_540 * BRL));
    assert_eq!(x.refs_hash, a.refs_hash);
    assert_eq!(x.cover_adjusted_at, T0 + YEAR);
    assert_eq!((x.default_paid, x.exit_paid, x.open_claims), (0, 0, 0));
    assert_eq!((x.registered_at, x.status), (T0, GUARANTEE_ACTIVE));

    let delta = 810 * BRL;
    let s = f.state();
    assert_eq!(s.remaining_cover_total, before.remaining_cover_total + delta);
    assert_eq!(s.coverage_required, s.remaining_cover_total, "c = 1.0");
    assert_eq!(s.active_guarantees, before.active_guarantees);

    let ev = events::<CoverAdjusted>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!((e.config, e.ts, e.id), (f.pdas.config, T0 + YEAR, g.id));
    assert_eq!((e.old_refs_hash, e.refs_hash), (g.refs_hash, a.refs_hash));
    assert_eq!((e.old_default_cover, e.old_exit_cover), (D, E));
    assert_eq!((e.default_cover, e.exit_cover), (a.default_cover, a.exit_cover));
    assert_eq!(
        (e.remaining_cover_total, e.coverage_required),
        (s.remaining_cover_total, s.coverage_required)
    );
}

#[test]
fn one_leg_alone_may_rise() {
    let (mut f, g) = setup();
    f.adjust_cover(g.id, up(D + BRL, E)).expect("default leg only");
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
        f.adjust_cover(g.id, up(D, 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.adjust_cover(g.id, up(D + BRL, 0)).expect("default leg");
}

// ---------------------------------------------------------------------------
// The cap (rule 5)
// ---------------------------------------------------------------------------

#[test]
fn a_leg_above_the_cap_is_refused() {
    let (mut f, g) = setup();
    let a = full();
    assert_mutav_err(
        f.adjust_cover(g.id, up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        f.adjust_cover(g.id, up(a.default_cover, a.exit_cover + 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.adjust_cover(g.id, a).expect("at the cap");
}

#[test]
fn the_cap_rounds_down() {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(1)]).unwrap();
    set_time(&mut f.svm, T0);
    // 9_999 × 1.0001 = 9_999.9999 → 9_999: no room on this leg.
    let g = guarantee_args(unique_hash(), 9_999, 0);
    f.register(g.clone()).unwrap();
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        f.adjust_cover(g.id, up(10_000, 0)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn a_decrease_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        f.adjust_cover(g.id, up(D - 1, E + BRL)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        f.adjust_cover(g.id, up(D + BRL, E - 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn an_unchanged_cover_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        f.adjust_cover(g.id, up(D, E)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn adjustments_are_off_until_the_admin_posts_a_cap() {
    let (mut f, g) = setup();
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(0)]).unwrap();
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::CoverAdjustmentOff);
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
        f.set_config(vec![ConfigParam::MaxCoverAdjustBps(MAX_COVER_ADJUST_BPS + 1)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(MAX_COVER_ADJUST_BPS)])
        .expect("at the bound");
}

#[test]
fn only_the_admin_sets_the_cap() {
    let mut f = Fixture::new();
    let op = f.operator.insecure_clone();
    let ix = f.set_config_ix(&op.pubkey(), vec![ConfigParam::MaxCoverAdjustBps(CAP_BPS)]);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
}

#[test]
fn the_per_guarantee_cap_still_binds() {
    let (mut f, g) = setup();
    f.set_config(vec![ConfigParam::MaxCoverPerGuarantee(D + E)])
        .unwrap();
    assert_mutav_err(
        f.adjust_cover(g.id, up(D + 1, E)),
        MutavError::GuaranteeCapExceeded,
    );
}

// ---------------------------------------------------------------------------
// Once a year (rule 4)
// ---------------------------------------------------------------------------

#[test]
fn the_first_adjustment_waits_a_year_from_registration() {
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + YEAR - 1);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::CoverAdjustTooSoon);
    set_time(&mut f.svm, T0 + YEAR);
    f.adjust_cover(g.id, full()).expect("on the anniversary");
}

#[test]
fn the_next_adjustment_waits_a_year_from_the_last() {
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + YEAR + 1_000);
    let a = full();
    f.adjust_cover(g.id, a.clone()).unwrap();
    let next = up(a.default_cover + BRL, a.exit_cover);
    set_time(&mut f.svm, T0 + 2 * YEAR + 999);
    assert_mutav_err(
        f.adjust_cover(g.id, next.clone()),
        MutavError::CoverAdjustTooSoon,
    );
    set_time(&mut f.svm, T0 + 2 * YEAR + 1_000);
    f.adjust_cover(g.id, next).expect("a year after the last");
}

#[test]
fn a_missed_year_is_not_caught_up() {
    // Three years late: still one capped step.
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + 3 * YEAR);
    let a = full();
    assert_mutav_err(
        f.adjust_cover(g.id, up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.adjust_cover(g.id, a.clone()).unwrap();
    assert_mutav_err(
        f.adjust_cover(g.id, up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustTooSoon,
    );
}

// ---------------------------------------------------------------------------
// Good standing (rule 2)
// ---------------------------------------------------------------------------

#[test]
fn an_open_claim_blocks_the_adjustment() {
    let (mut f, g) = setup();
    f.file_claim(Claim::on(&g, BRL)).unwrap();
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::OpenClaims);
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
            f.adjust_cover(g.id, full()),
            MutavError::GuaranteeHasPayments,
        );
    }
}

#[test]
fn claims_after_an_adjustment_use_the_new_cover() {
    let (mut f, g) = setup();
    f.adjust_cover(g.id, full()).unwrap();
    // The default leg is claimable up to 6,270 now, above the old 6,000.
    let c = Claim::on(&g, D + 100 * BRL);
    f.file_claim(c).expect("file above the old cover");
    f.pay_claim(c).expect("pay above the old cover");
    let x = f.guarantee(&g.id);
    assert_eq!(x.default_paid, D + 100 * BRL);
    assert_eq!(remaining_cover(&x), 6_270 * BRL + 12_540 * BRL - (D + 100 * BRL));
}

#[test]
fn close_after_an_adjustment_releases_the_adjusted_cover() {
    for reason in [CLOSE_RELEASED, CLOSE_VOID] {
        let (mut f, g) = setup();
        f.adjust_cover(g.id, full()).unwrap();
        f.close_guarantee_reason(g.id, reason).unwrap();
        let s = f.state();
        assert_eq!((s.remaining_cover_total, s.coverage_required), (0, 0));
    }
}

#[test]
fn the_cap_in_force_at_each_adjustment_applies() {
    let (mut f, g) = setup();
    f.adjust_cover(g.id, full()).unwrap();
    let (d1, e1) = (6_270 * BRL, 12_540 * BRL);
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(100)]).unwrap();
    set_time(&mut f.svm, T0 + 2 * YEAR);
    // 1% of the adjusted cover, not 4.5%.
    assert_mutav_err(
        f.adjust_cover(g.id, up(d1 * 10_101 / 10_000, e1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.adjust_cover(g.id, up(d1 * 10_100 / 10_000, e1 * 10_100 / 10_000))
        .expect("compounds on the adjusted cover");
}

#[test]
fn the_clock_stepping_back_never_opens_an_early_adjustment() {
    let (mut f, g) = setup();
    f.adjust_cover(g.id, full()).unwrap();
    let a = full();
    set_time(&mut f.svm, T0);
    assert_mutav_err(
        f.adjust_cover(g.id, up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustTooSoon,
    );
}

#[test]
fn a_closed_guarantee_is_refused() {
    let (mut f, g) = setup();
    f.close_guarantee(g.id).unwrap();
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::GuaranteeNotActive);
}

#[test]
fn an_unknown_guarantee_fails() {
    let (mut f, _) = setup();
    assert!(f.adjust_cover(unique_hash(), full()).is_err());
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
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::Paused);
}

#[test]
fn adjust_is_refused_in_under_coverage() {
    let (mut f, g) = setup();
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    f.write_state(&s);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::UnderCovered);

    // Checked inline with the stored mode `Normal`.
    let (mut f, g) = setup();
    let mut s = f.state();
    s.remaining_cover_total = s.brs_balance + 1;
    f.write_state(&s);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::UnderCovered);
}

#[test]
fn adjust_is_refused_on_a_frozen_reserve() {
    let (mut f, g) = setup();
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    assert_mutav_err(f.adjust_cover(g.id, full()), MutavError::ReserveFrozen);
}

#[test]
fn the_increase_must_fit_in_free_capital() {
    // Funded with exactly the cover at c = 1.0: no room for the increase.
    let mut f = Fixture::new();
    f.fund_reserve(D + E);
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(CAP_BPS)])
        .unwrap();
    set_time(&mut f.svm, T0);
    let g = guarantee_args(unique_hash(), D, E);
    f.register(g.clone()).unwrap();
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        f.adjust_cover(g.id, up(D + 1, E)),
        MutavError::InsufficientFreeCapital,
    );
    f.fund_reserve(1);
    f.adjust_cover(g.id, up(D + 1, E)).expect("one unit of room");
}

// ---------------------------------------------------------------------------
// Invariant 3 with adjustments in the sequence
// ---------------------------------------------------------------------------

#[test]
fn remaining_cover_total_matches_the_book_with_adjustments() {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    f.set_config(vec![ConfigParam::MaxCoverAdjustBps(1_000)])
        .unwrap();
    let mut now = T0;
    set_time(&mut f.svm, now);
    let mut book: Vec<[u8; 32]> = Vec::new();
    let mut x: u64 = 0x2545_f491;
    for step in 0..60 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        match x % 4 {
            0 if !book.is_empty() => {
                let id = book.swap_remove((x / 4) as usize % book.len());
                f.close_guarantee(id).unwrap();
            }
            1 | 2 if !book.is_empty() => {
                let id = book[(x / 4) as usize % book.len()];
                let g = f.guarantee(&id);
                let bump = (x >> 16) % 1_000;
                // Refusals (too soon, over the cap, no room) change nothing.
                let _ = f.adjust_cover(
                    id,
                    up(g.default_cover * (10_000 + bump) / 10_000, g.exit_cover),
                );
            }
            _ => {
                let d = (x >> 8) % 5_000 * BRL + 1;
                let args = guarantee_args(unique_hash(), d, (x >> 24) % 3_000 * BRL);
                if f.register(args.clone()).is_ok() {
                    book.push(args.id);
                }
            }
        }
        now += YEAR / 4;
        set_time(&mut f.svm, now);

        let total: u64 = book.iter().map(|id| remaining_cover(&f.guarantee(id))).sum();
        let s = f.state();
        assert_eq!(s.remaining_cover_total, total, "step {step}");
        assert_eq!(s.coverage_required, total, "step {step} (c = 1.0)");
    }
}
