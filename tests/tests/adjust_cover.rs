//! `adjust_cover`, `finalize_cover_adjustment` and `cancel_cover_adjustment`
//! (spec §5.2; ADR 0032): the yearly rent adjustment raises a guarantee's
//! covers after a 48 h delay. Happy path, every error, the cap, its date, the
//! window, the delay, the veto and the gate edges, and the
//! `remaining_cover_total` invariant.

use anchor_lang::{prelude::Pubkey, solana_program::instruction::Instruction};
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

/// A guarantee record's address: `(agency_key, agency_seq)`.
type Gid = ([u8; 16], u32);

const T0: i64 = 1_700_000_000;
/// The rental product's timings (`product_v1()`, plan D10).
const YEAR: i64 = 365 * 86_400;
/// The admin's posted index: 4.5% (the higher of IGP-M and IPCA).
const CAP_BPS: u16 = 450;
const D: u64 = 6_000 * BRL;
const E: u64 = 12_000 * BRL;

/// A funded reserve, the cap posted, one guarantee registered at `T0`, the
/// clock one year later.
fn setup() -> (Fixture, GuaranteeArgs) {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)])
        .expect("post the cap");
    set_time(&mut f.svm, T0);
    let args = f.registered(guarantee_args(unique_hash(), D, E));
    set_time(&mut f.svm, T0 + YEAR);
    (f, args)
}

const DELAY: i64 = 48 * 3_600;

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
fn adjust(f: &mut Fixture, id: Gid, args: Up) -> TransactionResult {
    date_cap(f);
    f.propose(id, args)?;
    let t = now(f);
    set_time(&mut f.svm, t + DELAY);
    f.finalize(id)
}

/// `adjust` by one unit on the default leg.
fn adjust_bump(f: &mut Fixture, id: Gid) -> TransactionResult {
    let a = bump(f, &id);
    adjust(f, id, a)
}

/// Closes `id` with `reason`: `VOID` at once; `RELEASED` after a liability
/// end and the claims tail (ADR 0012, plan D26).
fn close(f: &mut Fixture, id: Gid, reason: u8) -> TransactionResult {
    if reason == CLOSE_VOID {
        f.close_guarantee(id.0, id.1, CLOSE_VOID)
    } else {
        f.end_and_release(id.0, id.1)
    }
}

fn up(default_cover: u64, exit_cover: u64) -> Up {
    Up {
        default_cover,
        exit_cover,
        refs_hash: unique_hash(),
    }
}

/// Both legs raised by exactly the cap.
fn full() -> Up {
    up(D * 10_450 / 10_000, E * 10_450 / 10_000)
}

/// A proposal on the two rental legs: the new covers and `refs_root`.
#[derive(Clone, Debug)]
struct Up {
    default_cover: u64,
    exit_cover: u64,
    refs_hash: [u8; 32],
}

/// The guarantee as these tests read it: the layout record `(k, s)`
/// and its `PendingAdjustment` (zeros when none).
struct V {
    default_cover: u64,
    exit_cover: u64,
    refs_hash: [u8; 32],
    default_paid: u64,
    exit_paid: u64,
    open_claims: u16,
    status: u8,
    cover_adjusted_at: i64,
    cover_anniversary_at: i64,
    pending_default_cover: u64,
    pending_exit_cover: u64,
    pending_refs_hash: [u8; 32],
    pending_at: i64,
}

impl V {
    fn remaining(&self) -> u64 {
        (self.default_cover - self.default_paid) + (self.exit_cover - self.exit_paid)
    }
}

fn args(id: Gid, a: &Up) -> AdjustCoverArgs {
    let (k, s) = id;
    AdjustCoverArgs {
        agency_key: k,
        agency_seq: s,
        covers: [a.default_cover, a.exit_cover, 0, 0],
        refs_root: a.refs_hash,
    }
}

/// The adjustment instructions addressed by the record `(k, s)`.
trait Adj {
    fn propose(&mut self, id: Gid, a: Up) -> TransactionResult;
    fn propose_ix(&self, signer: &Pubkey, id: Gid, a: Up) -> Instruction;
    fn finalize(&mut self, id: Gid) -> TransactionResult;
    fn finalize_ix(&self, id: Gid) -> Instruction;
    fn cancel(&mut self, k: &Keypair, id: Gid) -> TransactionResult;
    fn view(&self, id: &Gid) -> V;
}

impl Adj for Fixture {
    fn propose(&mut self, id: Gid, a: Up) -> TransactionResult {
        self.adjust_cover(args(id, &a))
    }
    fn propose_ix(&self, signer: &Pubkey, id: Gid, a: Up) -> Instruction {
        self.adjust_cover_ix(signer, &self.payer.pubkey(), args(id, &a))
    }
    fn finalize(&mut self, id: Gid) -> TransactionResult {
        let (k, s) = id;
        self.finalize_cover_adjustment(k, s)
    }
    fn finalize_ix(&self, id: Gid) -> Instruction {
        let (k, s) = id;
        self.finalize_cover_adjustment_ix(k, s)
    }
    fn cancel(&mut self, key: &Keypair, id: Gid) -> TransactionResult {
        let (k, s) = id;
        self.cancel_cover_adjustment(key, k, s)
    }
    fn view(&self, id: &Gid) -> V {
        let (k, s) = *id;
        let r = self.record(&k, s);
        let p = self.pending_adjustment(&k, s);
        assert_eq!(
            r.flags & G_FLAG_PENDING_ADJ != 0,
            p.is_some(),
            "PENDING_ADJ iff a PendingAdjustment"
        );
        if let Some(p) = &p {
            assert_eq!(p.guarantee, record_pda(&self.pdas.config, &k, s), "NEW-4");
            assert_eq!(p.covers[2..], [0, 0]);
        }
        assert_eq!(r.legs[2..].iter().map(|l| l.cover).sum::<u64>(), 0);
        V {
            default_cover: r.legs[0].cover,
            exit_cover: r.legs[1].cover,
            refs_hash: r.refs_root,
            default_paid: r.legs[0].paid,
            exit_paid: r.legs[1].paid,
            open_claims: r.open_claims,
            status: r.status,
            cover_adjusted_at: r.cover_adjusted_at.into(),
            cover_anniversary_at: r.cover_anniversary_at.into(),
            pending_default_cover: p.as_ref().map_or(0, |p| p.covers[0]),
            pending_exit_cover: p.as_ref().map_or(0, |p| p.covers[1]),
            pending_refs_hash: p.as_ref().map_or([0; 32], |p| p.refs_root),
            pending_at: p.as_ref().map_or(0, |p| p.pending_at.into()),
        }
    }
}

#[test]
fn adjust_raises_the_covers_and_books_the_increase() {
    let (mut f, g) = setup();
    let before = f.state();
    let a = full();
    let meta = adjust(&mut f, g.key(), a.clone()).expect("adjust");

    let x = f.view(&g.key());
    assert_eq!((x.default_cover, x.exit_cover), (6_270 * BRL, 12_540 * BRL));
    assert_eq!(x.refs_hash, a.refs_hash);
    assert_eq!(x.cover_adjusted_at, T0 + YEAR);
    assert_eq!((x.default_paid, x.exit_paid, x.open_claims), (0, 0, 0));
    assert_eq!(x.status, GUARANTEE_ACTIVE);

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
        (e.reserve, e.ts, (e.agency_key, e.agency_seq)),
        (f.pdas.config, T0 + YEAR + DELAY, (g.k, g.seq()))
    );
    assert_eq!((e.old_refs_root, e.refs_root), (g.refs_hash, a.refs_hash));
    assert_eq!(e.old_covers, [D, E, 0, 0]);
    assert_eq!(e.covers, [a.default_cover, a.exit_cover, 0, 0]);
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
    adjust(&mut f, g.key(), up(D + BRL, E)).expect("default leg only");
    assert_eq!(f.view(&g.key()).exit_cover, E);
}

#[test]
fn a_zero_leg_stays_zero() {
    let (mut f, _) = setup();
    set_time(&mut f.svm, T0);
    let g = f.registered(guarantee_args(unique_hash(), D, 0));
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D, 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.key(), up(D + BRL, 0)).expect("default leg");
}

// ---------------------------------------------------------------------------
// The cap (rule 5)
// ---------------------------------------------------------------------------

#[test]
fn a_leg_above_the_cap_is_refused() {
    let (mut f, g) = setup();
    let a = full();
    assert_mutav_err(
        adjust(&mut f, g.key(), up(a.default_cover + 1, a.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        adjust(&mut f, g.key(), up(a.default_cover, a.exit_cover + 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.key(), a).expect("at the cap");
}

#[test]
fn the_cap_rounds_down() {
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(1)])
        .unwrap();
    set_time(&mut f.svm, T0);
    // 9_999 × 1.0001 = 9_999.9999 → 9_999: no room on this leg.
    let g = f.registered(guarantee_args(unique_hash(), 9_999, 0));
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.key(), up(10_000, 0)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn a_decrease_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D - 1, E + BRL)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D + BRL, E - 1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn an_unchanged_cover_is_refused() {
    let (mut f, g) = setup();
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D, E)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
}

#[test]
fn adjustments_are_off_until_the_admin_posts_a_cap() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(0)])
        .unwrap();
    assert_mutav_err(
        adjust(&mut f, g.key(), full()),
        MutavError::CoverAdjustmentOff,
    );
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
        adjust(&mut f, g.key(), full()),
        MutavError::GuaranteeCapExceeded,
    );
    assert_eq!(f.view(&g.key()).default_cover, D);
    let c = Claim::on(&g, BRL);
    f.file_claim(c).expect("claims still run");
}

#[test]
fn the_per_guarantee_cap_still_binds() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverPerGuarantee(D + E)])
        .unwrap();
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D + 1, E)),
        MutavError::GuaranteeCapExceeded,
    );
}

// ---------------------------------------------------------------------------
// The anniversary window (rule 4)
// ---------------------------------------------------------------------------

const WINDOW: i64 = 30 * 86_400;

/// `setup`, with the first adjustment made at `T0 + YEAR`: the anchor.
fn anchored() -> (Fixture, GuaranteeArgs, i64) {
    let (mut f, g) = setup();
    adjust(&mut f, g.key(), up(D + BRL, E)).expect("first adjustment");
    (f, g, T0 + YEAR)
}

/// One unit more on the default leg: always within the cap.
fn bump(f: &Fixture, id: &Gid) -> Up {
    let x = f.view(id);
    up(x.default_cover + 1, x.exit_cover)
}

#[test]
fn the_first_adjustment_may_come_any_time_and_anchors_the_anniversary() {
    let (mut f, g) = setup();
    set_time(&mut f.svm, T0 + 1);
    adjust(&mut f, g.key(), full()).expect("the day after registration");
    let x = f.view(&g.key());
    assert_eq!(
        (x.cover_adjusted_at, x.cover_anniversary_at),
        (T0 + 1, T0 + 1)
    );
}

#[test]
fn a_later_adjustment_waits_for_the_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR - 1);
    let next = bump(&f, &g.key());
    assert_mutav_err(
        adjust(&mut f, g.key(), next.clone()),
        MutavError::CoverAdjustTooSoon,
    );
    set_time(&mut f.svm, a + YEAR);
    adjust(&mut f, g.key(), next).expect("on the anniversary");
    let x = f.view(&g.key());
    assert_eq!((x.cover_adjusted_at, x.cover_anniversary_at), (a + YEAR, a));
}

#[test]
fn the_window_closes_thirty_days_after_the_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW - 1);
    adjust_bump(&mut f, g.key()).expect("the window's last second");

    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW);
    assert_mutav_err(adjust_bump(&mut f, g.key()), MutavError::CoverAdjustTooSoon);
}

#[test]
fn one_adjustment_per_window() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + 10);
    adjust_bump(&mut f, g.key()).unwrap();
    set_time(&mut f.svm, a + YEAR + 20);
    assert_mutav_err(adjust_bump(&mut f, g.key()), MutavError::CoverAdjustTooSoon);
    set_time(&mut f.svm, a + 2 * YEAR);
    adjust_bump(&mut f, g.key()).expect("the next window");
}

#[test]
fn a_late_adjustment_does_not_move_the_next_anniversary() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + WINDOW - 1);
    adjust_bump(&mut f, g.key()).unwrap();
    // Less than a year after the last adjustment, but in the next window.
    set_time(&mut f.svm, a + 2 * YEAR);
    adjust_bump(&mut f, g.key()).expect("anchored, no drift");
    assert_eq!(f.view(&g.key()).cover_anniversary_at, a);
}

#[test]
fn a_missed_window_is_lost_and_not_caught_up() {
    let (mut f, g, a) = anchored();
    // The first window passed with no adjustment.
    set_time(&mut f.svm, a + YEAR + WINDOW + 86_400);
    assert_mutav_err(adjust_bump(&mut f, g.key()), MutavError::CoverAdjustTooSoon);
    // The next window takes one capped step, not two.
    set_time(&mut f.svm, a + 2 * YEAR + 86_400);
    let x = f.view(&g.key());
    let max = x.default_cover * 10_450 / 10_000;
    assert_mutav_err(
        adjust(&mut f, g.key(), up(max + 1, x.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(&mut f, g.key(), up(max, x.exit_cover)).expect("one step");
    assert_eq!(f.view(&g.key()).cover_anniversary_at, a);
}

#[test]
fn calendar_anniversaries_stay_in_the_window_across_leap_years() {
    // The lease's anniversary moves one day later per leap year against the
    // 365-day period. 28 years drift 7 days, well inside 30.
    let (mut f, g, a) = anchored();
    for year in 1..=28i64 {
        let calendar = a + year * YEAR + (year / 4) * 86_400;
        set_time(&mut f.svm, calendar);
        adjust_bump(&mut f, g.key()).unwrap_or_else(|e| panic!("year {year}: {e:?}"));
    }
}

#[test]
fn the_clock_stepping_back_never_reopens_a_window() {
    let (mut f, g, a) = anchored();
    set_time(&mut f.svm, a + YEAR + 5);
    adjust_bump(&mut f, g.key()).unwrap();
    for t in [a + YEAR + 1, a + 5, a - 1, T0] {
        set_time(&mut f.svm, t);
        assert_mutav_err(adjust_bump(&mut f, g.key()), MutavError::CoverAdjustTooSoon);
    }
}

// ---------------------------------------------------------------------------
// Good standing (rule 2)
// ---------------------------------------------------------------------------

#[test]
fn an_open_claim_blocks_the_adjustment() {
    let (mut f, g) = setup();
    f.file_claim(Claim::on(&g, BRL)).unwrap();
    assert_mutav_err(adjust(&mut f, g.key(), full()), MutavError::OpenClaims);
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
        assert_eq!(f.view(&g.key()).open_claims, 0);
        assert_mutav_err(
            adjust(&mut f, g.key(), full()),
            MutavError::GuaranteeHasPayments,
        );
    }
}

#[test]
fn claims_after_an_adjustment_use_the_new_cover() {
    let (mut f, g) = setup();
    adjust(&mut f, g.key(), full()).unwrap();
    // The default leg is claimable up to 6,270 now, above the old 6,000.
    let c = Claim::on(&g, D + 100 * BRL);
    f.file_claim(c).expect("file above the old cover");
    // Inside the post-adjustment cooldown: the protocol admin approves.
    f.approve_claim(c).expect("approve");
    f.pay_claim(c).expect("pay above the old cover");
    let x = f.view(&g.key());
    assert_eq!(x.default_paid, D + 100 * BRL);
    assert_eq!(x.remaining(), 6_270 * BRL + 12_540 * BRL - (D + 100 * BRL));
}

const COOLDOWN: i64 = COVER_ADJUST_CLAIM_COOLDOWN_SECS;

/// `[finalize, file, pay]` in one transaction, signed by the operator.
fn finalize_file_pay(f: &mut Fixture, id: Gid, c: Claim) -> TransactionResult {
    let op = f.operator.insecure_clone();
    let payer = f.payer.insecure_clone();
    let payments = f.config().payments_account;
    let ixs = [
        f.finalize_ix(id),
        f.file_claim_ix(&op.pubkey(), c),
        f.pay_claim_ix(&op.pubkey(), c, &payments),
    ];
    send_ixs(&mut f.svm, &ixs, &[&payer, &op])
}

#[test]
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
        finalize_file_pay(&mut f, g.key(), c),
        MutavError::ClaimNeedsApproval,
    );
    let x = f.view(&g.key());
    assert_eq!((x.default_cover, x.open_claims), (D, 0), "all rolled back");
    assert_eq!(
        f.state().remaining_cover_total,
        before.remaining_cover_total
    );

    // With the approval it pays (the approval needs the filing first).
    let op = f.operator.insecure_clone();
    let payer = f.payer.insecure_clone();
    let ixs = [f.finalize_ix(g.key()), f.file_claim_ix(&op.pubkey(), c)];
    send_ixs(&mut f.svm, &ixs, &[&payer, &op]).expect("finalize + file");
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    f.approve_claim(c).expect("approve");
    f.pay_claim(c).expect("pay with the approval");
    assert_eq!(f.view(&g.key()).default_paid, a.default_cover);
}

#[test]
fn the_cooldown_runs_from_the_proposal_and_then_the_per_call_cap_applies() {
    let (mut f, g) = setup();
    adjust(&mut f, g.key(), full()).unwrap();
    let adjusted_at = f.view(&g.key()).cover_adjusted_at;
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
fn a_guarantee_never_adjusted_pays_without_approval_after_the_cooldown() {
    // Registration started the cooldown (ADR 0038 d6); a year later it is
    // long over.
    let (mut f, g) = setup();
    assert_eq!(f.view(&g.key()).cover_adjusted_at, T0);
    let c = Claim::on(&g, D);
    f.file_claim(c).unwrap();
    f.pay_claim(c).expect("cooldown over");
}

/// #143: close VOID and re-register with a higher cover, then file and pay
/// at once: the registration starts the cooldown, so the claim needs the
/// protocol admin's approval (ADR 0038 d6).
#[test]
fn registration_starts_the_claim_cooldown() {
    let (mut f, g) = setup();
    let now0 = now(&f);
    close(&mut f, g.key(), CLOSE_VOID).unwrap();
    let g2 = f.registered(guarantee_args(g.agency_id, D + 1_000 * BRL, E));
    assert_eq!(f.view(&g2.key()).cover_adjusted_at, now0);
    let c = Claim::on(&g2, BRL);
    f.file_claim(c).unwrap();
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    // Filed 61 days after registration: the normal rules.
    let g3 = f.registered(guarantee_args(g.agency_id, D, E));
    set_time(&mut f.svm, now0 + 61 * 86_400);
    let c3 = Claim::on(&g3, BRL);
    f.file_claim(c3).unwrap();
    f.pay_claim(c3).expect("registered 61 days ago");
}

#[test]
fn close_after_an_adjustment_releases_the_adjusted_cover() {
    for reason in [CLOSE_RELEASED, CLOSE_VOID] {
        let (mut f, g) = setup();
        adjust(&mut f, g.key(), full()).unwrap();
        let meta = close(&mut f, g.key(), reason).unwrap();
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
    adjust(&mut f, g.key(), full()).unwrap();
    let (d1, e1) = (6_270 * BRL, 12_540 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(100)])
        .unwrap();
    // The next anniversary of the first adjustment (`T0 + YEAR`).
    set_time(&mut f.svm, T0 + 2 * YEAR);
    // 1% of the adjusted cover, not 4.5%.
    assert_mutav_err(
        adjust(&mut f, g.key(), up(d1 * 10_101 / 10_000, e1)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    adjust(
        &mut f,
        g.key(),
        up(d1 * 10_100 / 10_000, e1 * 10_100 / 10_000),
    )
    .expect("compounds on the adjusted cover");
}

#[test]
fn a_closed_guarantee_is_refused() {
    let (mut f, g) = setup();
    close(&mut f, g.key(), CLOSE_VOID).unwrap();
    assert_mutav_err(
        adjust(&mut f, g.key(), full()),
        MutavError::GuaranteeNotActive,
    );
}

#[test]
fn an_unknown_guarantee_fails() {
    let (mut f, _) = setup();
    date_cap(&mut f);
    let a = full();
    let res = f.adjust_cover(AdjustCoverArgs {
        agency_key: unique_agency_key(),
        agency_seq: 0,
        covers: [a.default_cover, a.exit_cover, 0, 0],
        refs_root: a.refs_hash,
    });
    assert!(res.is_err());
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
        let ix = f.propose_ix(&k.pubkey(), g.key(), full());
        assert_mutav_err(f.send(ix, k), MutavError::Unauthorized);
    }
    assert_eq!(f.view(&g.key()).default_cover, D);
}

// ---------------------------------------------------------------------------
// The gate (rules 1 and 7)
// ---------------------------------------------------------------------------

#[test]
fn adjust_is_refused_while_paused() {
    let (mut f, g) = setup();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    assert_mutav_err(adjust(&mut f, g.key(), full()), MutavError::Paused);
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
    assert_mutav_err(f.propose(g.key(), full()), MutavError::UnderCovered);

    // Checked inline with the stored mode `Normal`.
    let (mut f, g) = setup();
    date_cap(&mut f);
    let mut s = f.state();
    s.remaining_cover_total = s.brs_balance + 1;
    f.write_state(&s);
    assert_mutav_err(f.propose(g.key(), full()), MutavError::UnderCovered);
}

#[test]
fn adjust_is_refused_on_a_frozen_reserve() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    assert_mutav_err(f.propose(g.key(), full()), MutavError::ReserveFrozen);
}

#[test]
fn the_increase_must_fit_in_free_capital() {
    // Funded with exactly the cover at c = 1.0: no room for the increase.
    let mut f = Fixture::new();
    f.fund_reserve(D + E - LOCKED_MIN_SHARES);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(CAP_BPS)])
        .unwrap();
    set_time(&mut f.svm, T0);
    let g = f.registered(guarantee_args(unique_hash(), D, E));
    set_time(&mut f.svm, T0 + YEAR);
    assert_mutav_err(
        adjust(&mut f, g.key(), up(D + 1, E)),
        MutavError::InsufficientFreeCapital,
    );
    f.fund_reserve(1);
    adjust(&mut f, g.key(), up(D + 1, E)).expect("one unit of room");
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
    let ids: Vec<Gid> = (0..10)
        .map(|_| {
            let g = f.registered(guarantee_args(unique_hash(), 1_800 * BRL, 0));
            g.key()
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
    close(&mut f, ids[0], CLOSE_VOID).unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq])
        .expect("fills once freed");
}

// ---------------------------------------------------------------------------
// The delay, finalize and cancel (ADR 0032 decisions A and D)
// ---------------------------------------------------------------------------

/// `setup`, the cap dated, and `full()` proposed at `T0 + YEAR`.
fn proposed() -> (Fixture, GuaranteeArgs, Up) {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let a = full();
    f.propose(g.key(), a.clone()).expect("propose");
    (f, g, a)
}

#[test]
fn a_proposal_moves_nothing_until_finalized() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let before = f.state();
    let a = full();
    let meta = f.propose(g.key(), a.clone()).expect("propose");
    let x = f.view(&g.key());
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
    assert_eq!((x.cover_adjusted_at, x.cover_anniversary_at), (T0, 0));
    let s = f.state();
    assert_eq!(
        (s.remaining_cover_total, s.coverage_required),
        (before.remaining_cover_total, before.coverage_required)
    );
    let e = &events::<CoverAdjustmentProposed>(&meta)[0];
    assert_eq!(
        (e.reserve, e.ts, (e.agency_key, e.agency_seq), e.refs_root),
        (f.pdas.config, T0 + YEAR, (g.k, g.seq()), a.refs_hash)
    );
    assert_eq!(
        (e.old_covers, e.covers),
        ([D, E, 0, 0], [a.default_cover, a.exit_cover, 0, 0])
    );
    assert_eq!(e.ready_at, T0 + YEAR + DELAY);
}

#[test]
fn finalize_waits_for_the_delay_and_applies_the_proposal() {
    let (mut f, g, a) = proposed();
    set_time(&mut f.svm, T0 + YEAR + DELAY - 1);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentNotReady);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    f.finalize(g.key()).expect("exactly at the delay");
    let x = f.view(&g.key());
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
    assert_anchor_err(
        f.finalize(g.key()),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn finalize_without_a_proposal_fails() {
    let (mut f, g) = setup();
    assert_anchor_err(
        f.finalize(g.key()),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn one_pending_adjustment_at_a_time() {
    let (mut f, g, _) = proposed();
    // `PendingAdjustment` exists: its `init` refuses before any rule.
    let before = f.raw(&record_pda(
        &f.pdas.config,
        &(g.k, g.seq()).0,
        (g.k, g.seq()).1,
    ));
    assert_already_in_use(f.propose(g.key(), up(D + 1, E)));
    assert_eq!(
        f.raw(&record_pda(
            &f.pdas.config,
            &(g.k, g.seq()).0,
            (g.k, g.seq()).1
        )),
        before
    );
}

#[test]
fn a_claim_filed_during_the_delay_blocks_the_finalize() {
    // The front-running guard: an adjustment and a claim cannot land together.
    let (mut f, g, _) = proposed();
    let c = Claim::on(&g, BRL);
    f.file_claim(c).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::OpenClaims);
    // Paid and closed out, the lease is proven delinquent: still refused.
    f.pay_claim(c).unwrap();
    assert_mutav_err(f.finalize(g.key()), MutavError::GuaranteeHasPayments);
    assert_eq!(f.view(&g.key()).default_cover, D);
}

#[test]
fn closing_a_guarantee_drops_its_pending_adjustment() {
    for reason in [CLOSE_RELEASED, CLOSE_VOID] {
        let (mut f, g, a) = proposed();
        let meta = close(&mut f, g.key(), reason).unwrap();
        // The drop is reported, by the operator (audit #3 E-R1-2).
        let ev = events::<CoverAdjustmentCancelled>(&meta);
        assert_eq!(ev.len(), 1);
        assert_eq!(
            (
                ev[0].reserve,
                ev[0].ts,
                (ev[0].agency_key, ev[0].agency_seq),
                ev[0].by,
                ev[0].refs_root
            ),
            (
                f.pdas.config,
                now(&f),
                (g.k, g.seq()),
                f.operator.pubkey(),
                a.refs_hash
            )
        );
        let x = f.view(&g.key());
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
        assert_anchor_err(
            f.finalize(g.key()),
            anchor_lang::error::ErrorCode::AccountNotInitialized,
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
    assert_mutav_err(f.finalize(g.key()), MutavError::Paused);

    // Under-covered.
    let (mut f, g, _) = proposed();
    let mut s = f.state();
    s.remaining_cover_total = s.brs_balance + 1;
    f.write_state(&s);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::UnderCovered);

    // The reserve frozen since the proposal.
    let (mut f, g, _) = proposed();
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::ReserveFrozen);

    // Free capital gone since the proposal.
    let (mut f, g, _) = proposed();
    f.register(guarantee_args(unique_hash(), 40_000 * BRL - D - E, 0))
        .unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::InsufficientFreeCapital);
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
    assert_mutav_err(f.finalize(g.key()), MutavError::UnderCovered);

    // Only the mode blocked it: a refresh restores Normal and it passes.
    f.refresh().expect("refresh");
    assert_eq!(f.state().mode, MODE_NORMAL);
    f.finalize(g.key()).expect("finalize");
    let after = f.view(&g.key());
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
    assert_mutav_err(f.finalize(g.key()), MutavError::CoverAdjustmentOutOfBounds);
    // Turned off.
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(0)])
        .unwrap();
    assert_mutav_err(f.finalize(g.key()), MutavError::CoverAdjustmentOff);

    // The per-guarantee cap lowered.
    let (mut f, g, _) = proposed();
    f.set_config(vec![ReserveParam::MaxCoverPerGuarantee(D + E)])
        .unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::GuaranteeCapExceeded);
}

#[test]
fn an_expired_cap_blocks_the_finalize() {
    let (mut f, g) = setup();
    // Dated to expire one second before the delay ends.
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
        T0 + YEAR + DELAY - 1,
    )])
    .unwrap();
    f.propose(g.key(), full()).expect("propose before expiry");
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::CoverAdjustmentCapExpired);
    // Re-dated while the proposal is still inside its 30-day lifetime.
    date_cap(&mut f);
    f.finalize(g.key()).expect("dated again");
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
    f.finalize(g.key()).expect("the lifetime's last second");

    let (mut f, g, _) = proposed();
    set_time(&mut f.svm, p + WINDOW);
    date_cap(&mut f);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentExpired);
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
    f.propose(g.key(), bump(&f, &g.key())).unwrap();
    set_time(&mut f.svm, a + YEAR + 5 + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::CoverAdjustmentCapExpired);

    set_time(&mut f.svm, a + 2 * YEAR + 1);
    date_cap(&mut f);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentExpired);
    assert_already_in_use(f.propose(g.key(), bump(&f, &g.key())));
    let op = f.operator.insecure_clone();
    f.cancel(&op, g.key()).expect("the way out");

    let x = f.view(&g.key());
    let max = x.default_cover * 10_450 / 10_000;
    assert_mutav_err(
        f.propose(g.key(), up(max + 1, x.exit_cover)),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    f.propose(g.key(), up(max, x.exit_cover)).unwrap();
    set_time(&mut f.svm, a + 2 * YEAR + 1 + DELAY);
    f.finalize(g.key()).unwrap();
    assert_eq!(f.view(&g.key()).cover_adjusted_at, a + 2 * YEAR + 1);
    assert_mutav_err(
        f.propose(g.key(), bump(&f, &g.key())),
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
    f.propose(g.key(), full()).unwrap();
    set_time(&mut f.svm, T0 + 1 + 370 * 86_400);
    date_cap(&mut f);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentExpired);
    let x = f.view(&g.key());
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
    assert_mutav_err(f.finalize(g.key()), MutavError::Paused);
    // The revoked operator can no longer cancel; a guardian can.
    assert_mutav_err(f.cancel(&op, g.key()), MutavError::Unauthorized);
    f.cancel(&guardian, g.key()).expect("guardian");
    assert_eq!(f.view(&g.key()).pending_at, 0);

    // The pauser can too.
    let (mut f, g, _) = proposed();
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.cancel(&pauser, g.key()).expect("pauser");
    assert_eq!(f.view(&g.key()).pending_at, 0);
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
        if f.view(&g.key()).pending_at == 0 {
            date_cap(&mut f);
            f.propose(g.key(), full()).unwrap();
        }
        let refs = f.view(&g.key()).pending_refs_hash;
        let meta = f.cancel(k, g.key()).expect("cancel");
        let e = &events::<CoverAdjustmentCancelled>(&meta)[0];
        assert_eq!(
            (e.reserve, (e.agency_key, e.agency_seq), e.by, e.refs_root),
            (f.pdas.config, (g.k, g.seq()), k.pubkey(), refs)
        );
        let x = f.view(&g.key());
        assert_eq!(
            (x.pending_at, x.pending_default_cover, x.default_cover),
            (0, 0, D)
        );
        set_time(&mut f.svm, T0 + YEAR + DELAY);
        assert_anchor_err(
            f.finalize(g.key()),
            anchor_lang::error::ErrorCode::AccountNotInitialized,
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
        assert_mutav_err(f.cancel(k, g.key()), MutavError::Unauthorized);
    }
    assert_ne!(f.view(&g.key()).pending_at, 0);
}

#[test]
fn cancel_works_while_paused_and_needs_a_pending_adjustment() {
    let (mut f, g, _) = proposed();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.cancel(&pauser, g.key()).expect("never paused");
    assert_anchor_err(
        f.cancel(&pauser, g.key()),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn a_correction_is_cancel_and_propose_again_in_the_window() {
    let (mut f, g, _) = anchored();
    let a = T0 + YEAR;
    set_time(&mut f.svm, a + YEAR + 10);
    date_cap(&mut f);
    let wrong = bump(&f, &g.key());
    f.propose(g.key(), up(wrong.default_cover + 50, wrong.exit_cover))
        .unwrap();
    let op = f.operator.insecure_clone();
    f.cancel(&op, g.key()).unwrap();
    // Same window: `cover_adjusted_at` moves only at finalize.
    set_time(&mut f.svm, a + YEAR + 20);
    f.propose(g.key(), wrong.clone()).expect("proposed again");
    set_time(&mut f.svm, a + YEAR + 20 + DELAY);
    f.finalize(g.key()).unwrap();
    let x = f.view(&g.key());
    assert_eq!(
        (x.default_cover, x.cover_adjusted_at, x.cover_anniversary_at),
        (wrong.default_cover, a + YEAR + 20, a)
    );
    // Finalized: no second adjustment in that window.
    set_time(&mut f.svm, a + YEAR + 25 * 86_400);
    date_cap(&mut f);
    assert_mutav_err(
        f.propose(g.key(), bump(&f, &g.key())),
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
        f.propose(g.key(), full()),
        MutavError::CoverAdjustmentCapExpired,
    );
}

#[test]
fn a_cap_past_its_date_is_refused() {
    let (mut f, g) = setup();
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(T0 + YEAR)])
        .unwrap();
    f.propose(g.key(), up(D + 1, E))
        .expect("on the date itself");
    let op = f.operator.insecure_clone();
    f.cancel(&op, g.key()).unwrap();
    set_time(&mut f.svm, T0 + YEAR + 1);
    assert_mutav_err(
        f.propose(g.key(), up(D + 1, E)),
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
    assert_mutav_err(f.propose(g.key(), full()), MutavError::InvalidParameter);
    assert_eq!(f.view(&g.key()).pending_at, 0);
}

// ---------------------------------------------------------------------------
// The layout pass (plan §2.9, §3.3, §4): `PendingAdjustment`, its rent, the
// product's timings, the book, the events
// ---------------------------------------------------------------------------

/// The `GuaranteeState` of `meta` is the record of `id` as it is now.
fn assert_guarantee_state(f: &Fixture, meta: &litesvm::types::TransactionMetadata, id: &Gid) {
    use mutav::{events::GuaranteeState, hashing::state_hash};
    let (k, s) = *id;
    let ev = events::<GuaranteeState>(meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.agency_key, e.agency_seq),
        (f.pdas.config, k, s)
    );
    assert_eq!(
        &e.record[..],
        &f.raw(&record_pda(&f.pdas.config, &k, s))[8..]
    );
    assert_eq!(e.state_hash, state_hash(&f.pdas.config, &k, s, &e.record));
    assert_eq!(e.mutation_seq, f.state().mutation_seq);
}

/// `full()` proposed with `rent` paying the `PendingAdjustment`.
fn propose_paid_by(f: &mut Fixture, id: Gid, rent: &Keypair) -> TransactionResult {
    date_cap(f);
    let op = f.operator.insecure_clone();
    let ix = f.adjust_cover_ix(&op.pubkey(), &rent.pubkey(), args(id, &full()));
    let fee = f.payer.insecure_clone();
    send_ixs(&mut f.svm, &[ix], &[&fee, &op, rent])
}

fn lamports(f: &Fixture, k: &Pubkey) -> u64 {
    f.svm.get_account(k).map_or(0, |a| a.lamports)
}

#[test]
fn the_pending_rent_returns_to_its_payer_on_finalize_cancel_and_close() {
    let rent = f_rent();
    for path in ["finalize", "cancel", "close"] {
        let (mut f, g) = setup();
        let payer = Keypair::new();
        f.svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();
        let start = lamports(&f, &payer.pubkey());
        propose_paid_by(&mut f, g.key(), &payer).expect("propose");
        let (k, s) = (g.k, g.seq());
        let p = f.pending_adjustment(&k, s).expect("pending");
        assert_eq!(p.payer, payer.pubkey());
        assert_eq!(
            lamports(&f, &payer.pubkey()),
            start - rent,
            "{path}: rent paid"
        );
        set_time(&mut f.svm, T0 + YEAR + DELAY);
        let op = f.operator.insecure_clone();
        match path {
            "finalize" => f.finalize(g.key()).map(|_| ()),
            "cancel" => f.cancel(&op, g.key()).map(|_| ()),
            _ => close(&mut f, g.key(), CLOSE_VOID).map(|_| ()),
        }
        .unwrap_or_else(|e| panic!("{path}: {e:?}"));
        assert!(
            f.svm
                .get_account(&adjustment_pda(&f.pdas.config, &k, s))
                .is_none_or(|a| a.lamports == 0),
            "{path}: closed"
        );
        assert_eq!(lamports(&f, &payer.pubkey()), start, "{path}: rent back");
        assert_eq!(f.record(&k, s).flags & G_FLAG_PENDING_ADJ, 0);
    }
}

/// The rent of a `PendingAdjustment`.
fn f_rent() -> u64 {
    Fixture::new()
        .svm
        .minimum_balance_for_rent_exemption(PENDING_ADJUSTMENT_SIZE)
}

#[test]
fn the_payer_is_never_the_operator() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let op = f.operator.insecure_clone();
    let ix = f.adjust_cover_ix(&op.pubkey(), &op.pubkey(), args(g.key(), &full()));
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidParameter);
}

#[test]
fn finalize_and_cancel_pay_the_stored_payer_only() {
    let (mut f, g, _) = proposed();
    let (k, s) = (g.k, g.seq());
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    let thief = Keypair::new().pubkey();
    let mut ix = f.finalize_cover_adjustment_ix(k, s);
    let at = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == f.payer.pubkey())
        .unwrap();
    ix.accounts[at].pubkey = thief;
    let fee = f.payer.insecure_clone();
    assert_anchor_err(
        f.send(ix, &fee),
        anchor_lang::error::ErrorCode::ConstraintHasOne,
    );
    let op = f.operator.insecure_clone();
    let mut ix = f.cancel_cover_adjustment_ix(&op.pubkey(), k, s);
    let at = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == f.payer.pubkey())
        .unwrap();
    ix.accounts[at].pubkey = thief;
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintHasOne,
    );
    assert!(f.pending_adjustment(&k, s).is_some());
}

#[test]
fn finalize_writes_the_agency_book_and_refuses_a_foreign_one() {
    let (mut f, g, a) = proposed();
    let (k, s) = (g.k, g.seq());
    // Another agency's book.
    let other = guarantee_args(unique_hash(), BRL, 0);
    f.fund_reserve(BRL);
    let other = f.registered(other);
    let ko = (other.k, other.seq()).0;
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    let mut ix = f.finalize_cover_adjustment_ix(k, s);
    let book = book_pda(&f.pdas.config, &k);
    let at = ix.accounts.iter().position(|m| m.pubkey == book).unwrap();
    ix.accounts[at].pubkey = book_pda(&f.pdas.config, &ko);
    let fee = f.payer.insecure_clone();
    assert_anchor_err(
        f.send(ix, &fee),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );

    let before = f.book(&k);
    f.finalize(g.key()).expect("finalize");
    let delta = a.default_cover + a.exit_cover - D - E;
    assert_eq!(
        f.book(&k).remaining_cover_sum,
        before.remaining_cover_sum + delta
    );
    f.assert_book_invariant(&[k, ko], 0);
}

#[test]
fn every_step_bumps_mutation_seq_and_emits_the_guarantee_state() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let seq = f.state().mutation_seq;
    let meta = f.propose(g.key(), full()).unwrap();
    assert_eq!(f.state().mutation_seq, seq + 1);
    assert_eq!(
        f.record(&(g.k, g.seq()).0, (g.k, g.seq()).1).flags,
        G_FLAG_PENDING_ADJ
    );
    assert_guarantee_state(&f, &meta, &g.key());

    let op = f.operator.insecure_clone();
    let meta = f.cancel(&op, g.key()).unwrap();
    assert_eq!(f.state().mutation_seq, seq + 2);
    assert_guarantee_state(&f, &meta, &g.key());

    f.propose(g.key(), full()).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    let meta = f.finalize(g.key()).unwrap();
    assert_eq!(f.state().mutation_seq, seq + 4);
    assert_guarantee_state(&f, &meta, &g.key());
}

/// Overwrites a field of product 1 v1 at byte `off` (plan §2.5).
fn edit_product(f: &mut Fixture, off: usize, bytes: &[u8]) {
    let addr = product_pda(1, 1);
    let mut data = f.raw(&addr);
    data[off..off + bytes.len()].copy_from_slice(bytes);
    f.write_raw(&addr, &data);
}

#[test]
fn the_timings_are_the_products() {
    // A 24 h delay, a 10-day lifetime: finalize follows them, not 48 h / 30 d.
    let (mut f, g) = setup();
    edit_product(&mut f, 145, &(24 * 3_600i64).to_le_bytes());
    edit_product(&mut f, 153, &(10 * 86_400i64).to_le_bytes());
    date_cap(&mut f);
    f.propose(g.key(), full()).unwrap();
    set_time(&mut f.svm, T0 + YEAR + 24 * 3_600 - 1);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentNotReady);
    set_time(&mut f.svm, T0 + YEAR + 10 * 86_400);
    date_cap(&mut f);
    assert_mutav_err(f.finalize(g.key()), MutavError::AdjustmentExpired);
    set_time(&mut f.svm, T0 + YEAR + 10 * 86_400 - 1);
    f.finalize(g.key()).expect("inside the product's lifetime");

    // The window: a 100-day interval, 5-day window.
    edit_product(&mut f, 129, &(100 * 86_400i64).to_le_bytes());
    edit_product(&mut f, 137, &(5 * 86_400i64).to_le_bytes());
    let a = T0 + YEAR;
    set_time(&mut f.svm, a + 100 * 86_400 + 5 * 86_400);
    assert_mutav_err(adjust_bump(&mut f, g.key()), MutavError::CoverAdjustTooSoon);
    set_time(&mut f.svm, a + 100 * 86_400);
    let b = bump(&f, &g.key());
    adjust(&mut f, g.key(), b).expect("the product's next window");
}

#[test]
fn a_product_without_adjustments_refuses_them() {
    let (mut f, g) = setup();
    edit_product(&mut f, 128, &[0]);
    assert_mutav_err(
        adjust(&mut f, g.key(), full()),
        MutavError::CoverAdjustmentOff,
    );
}

#[test]
fn a_sandboxed_reserve_refuses_the_proposal_and_the_finalize() {
    let sandbox = |f: &mut Fixture, on: bool| {
        let mut c = f.config();
        c.status_flags = if on { RESERVE_SANDBOX } else { 0 };
        f.write_config(&c);
    };
    let (mut f, g) = setup();
    date_cap(&mut f);
    sandbox(&mut f, true);
    assert_mutav_err(f.propose(g.key(), full()), MutavError::ReserveSandboxed);
    sandbox(&mut f, false);
    f.propose(g.key(), full()).unwrap();
    sandbox(&mut f, true);
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    assert_mutav_err(f.finalize(g.key()), MutavError::ReserveSandboxed);
    let op = f.operator.insecure_clone();
    f.cancel(&op, g.key()).expect("cancel is never sandboxed");
}

#[test]
fn compute_units_of_the_adjustment() {
    let (mut f, g) = setup();
    date_cap(&mut f);
    let propose = f.propose(g.key(), full()).unwrap().compute_units_consumed;
    let op = f.operator.insecure_clone();
    let cancel = f.cancel(&op, g.key()).unwrap().compute_units_consumed;
    f.propose(g.key(), full()).unwrap();
    set_time(&mut f.svm, T0 + YEAR + DELAY);
    let finalize = f.finalize(g.key()).unwrap().compute_units_consumed;
    println!(
        "adjust_cover {propose} CU; finalize_cover_adjustment {finalize} CU; \
         cancel_cover_adjustment {cancel} CU"
    );
    // A guard, not a budget: each fits the 200k default with headroom.
    assert!(propose.max(finalize).max(cancel) < 120_000);
}
