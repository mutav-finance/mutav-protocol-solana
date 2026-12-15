//! The guarantee lifecycle of plan §3.3 (ADR 0012, ADR 0036; step 2.7):
//! `record_liability_end` and `close_guarantee` (AgencyBook writer 5). The
//! end only moves earlier, `RETURNED` is set whenever a return is recorded,
//! `ENDING`/`ENDED` close only after the claims tail, the strict
//! `VOID`/`RELEASED` matrix (plan D26: no `ACTIVE → RELEASED`), and a close
//! drops a pending adjustment, its rent back to its payer.

use mutav::{
    constants::*,
    errors::MutavError,
    events::{CoverAdjustmentCancelled, GuaranteeClosed, GuaranteeState, LiabilityEnded},
    AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;
/// Product 1 v1 end reasons (plan D10).
const KEYS_RETURNED: u8 = 1;
const NOTICE: u8 = 2;

fn tail() -> i64 {
    product_v1().claims_tail_secs
}

fn notice_secs() -> i64 {
    product_v1().guarantor_notice_secs
}

/// A funded reserve at `T0` with one guarantee (default and exit legs).
fn setup() -> (Fixture, [u8; 16], u32) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(40_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 10_000 * BRL));
    (f, g.k, g.seq())
}

/// The bytes a refused instruction must leave alone: state, book, record.
fn snap(f: &Fixture, k: &[u8; 16], s: u32) -> [Vec<u8>; 3] {
    let c = f.pdas.config;
    [
        f.raw(&f.pdas.state),
        f.raw(&book_pda(&c, k)),
        f.raw(&record_pda(&c, k, s)),
    ]
}

// ---------------------------------------------------------------------------
// record_liability_end
// ---------------------------------------------------------------------------

#[test]
fn keys_returned_ends_the_liability_at_the_stated_time() {
    let (mut f, k, s) = setup();
    set_time(&mut f.svm, T0 + 10 * DAY);
    let (state, book) = (f.state(), f.raw(&book_pda(&f.pdas.config, &k)));
    let meta = f
        .record_liability_end(k, s, KEYS_RETURNED, (T0 + 5 * DAY) as u32)
        .unwrap();
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.liability_end_ts, g.end_reason, g.flags),
        (
            GUARANTEE_ENDED,
            (T0 + 5 * DAY) as u32,
            KEYS_RETURNED,
            G_FLAG_RETURNED
        )
    );
    // Not a book writer; only `mutation_seq` moves on the state.
    assert_eq!(f.raw(&book_pda(&f.pdas.config, &k)), book);
    let after = f.state();
    assert_eq!(after.mutation_seq, state.mutation_seq + 1);
    assert_eq!(
        (after.remaining_cover_total, after.active_guarantees),
        (state.remaining_cover_total, state.active_guarantees)
    );
    let ev = events::<LiabilityEnded>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].reserve,
            ev[0].ts,
            ev[0].agency_key,
            ev[0].agency_seq,
            ev[0].reason
        ),
        (f.pdas.config, T0 + 10 * DAY, k, s, KEYS_RETURNED)
    );
    assert_eq!(
        (
            ev[0].liability_end_ts,
            ev[0].claims_tail_until,
            ev[0].returned,
            ev[0].status
        ),
        (
            (T0 + 5 * DAY) as u32,
            // Recorded on day T0 + 10 DAY: the tail starts the next day.
            ((T0 + 10 * DAY) / DAY + 1) * DAY + tail(),
            true,
            GUARANTEE_ENDED
        )
    );
    let st = events::<GuaranteeState>(&meta);
    assert_eq!(st.len(), 1);
    assert_eq!(
        (st[0].mutation_seq, st[0].record[2]),
        (after.mutation_seq, GUARANTEE_ENDED)
    );
}

#[test]
fn a_guarantor_notice_ends_the_liability_after_the_notice_period() {
    let (mut f, k, s) = setup();
    // `ts` is ignored for a notice.
    let meta = f.record_liability_end(k, s, NOTICE, 0).unwrap();
    let g = f.record(&k, s);
    let end = (T0 + notice_secs()) as u32;
    assert_eq!(
        (g.status, g.liability_end_ts, g.end_reason, g.flags),
        (GUARANTEE_ENDING, end, NOTICE, 0)
    );
    let ev = events::<LiabilityEnded>(&meta);
    assert_eq!((ev[0].returned, ev[0].status), (false, GUARANTEE_ENDING));
    // A claim may still be filed while ENDING (within the liability).
    f.file_claim(Claim::at(k, s, BRL)).expect("ENDING files");
}

#[test]
fn a_notice_then_a_return_moves_the_end_earlier() {
    let (mut f, k, s) = setup();
    f.record_liability_end(k, s, NOTICE, 0).unwrap();
    set_time(&mut f.svm, T0 + 10 * DAY);
    f.record_liability_end(k, s, KEYS_RETURNED, (T0 + 7 * DAY) as u32)
        .unwrap();
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.liability_end_ts, g.end_reason, g.flags),
        (
            GUARANTEE_ENDED,
            (T0 + 7 * DAY) as u32,
            KEYS_RETURNED,
            G_FLAG_RETURNED
        )
    );
}

#[test]
fn a_later_end_never_moves_it_later() {
    let (mut f, k, s) = setup();
    set_time(&mut f.svm, T0 + DAY);
    f.record_liability_end(k, s, KEYS_RETURNED, T0 as u32)
        .unwrap();
    // A notice (end = now + 120 d) and a later return both leave it.
    set_time(&mut f.svm, T0 + 2 * DAY);
    let meta = f.record_liability_end(k, s, NOTICE, 0).unwrap();
    assert_eq!(
        events::<LiabilityEnded>(&meta)[0].liability_end_ts,
        T0 as u32
    );
    f.record_liability_end(k, s, KEYS_RETURNED, (T0 + DAY) as u32)
        .unwrap();
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.liability_end_ts, g.end_reason),
        (GUARANTEE_ENDED, T0 as u32, KEYS_RETURNED)
    );
    // The same end again changes nothing but `mutation_seq`.
    let before = f.record(&k, s);
    f.record_liability_end(k, s, KEYS_RETURNED, T0 as u32)
        .unwrap();
    assert_eq!(
        (f.record(&k, s).liability_end_ts, f.record(&k, s).end_reason),
        (before.liability_end_ts, before.end_reason)
    );
}

#[test]
fn returned_is_set_by_a_return_recorded_after_the_end() {
    let (mut f, k, s) = setup();
    f.record_liability_end(k, s, NOTICE, 0).unwrap();
    let end = T0 + notice_secs();
    // Past the end; the stored status is still ENDING.
    set_time(&mut f.svm, end + 30 * DAY);
    let c = Claim::at(k, s, BRL).leg(LEG_EXIT).category(CAT_DAMAGE);
    assert_mutav_err(f.file_claim(c), MutavError::AssetNotReturned);
    // The keys came back after the end: the end stays, RETURNED is set.
    f.record_liability_end(k, s, KEYS_RETURNED, (end + 20 * DAY) as u32)
        .unwrap();
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.liability_end_ts, g.end_reason, g.flags),
        (GUARANTEE_ENDED, end as u32, NOTICE, G_FLAG_RETURNED)
    );
    f.file_claim(c).expect("damage after the return");
}

#[test]
fn record_liability_end_refusals() {
    let (mut f, k, s) = setup();
    set_time(&mut f.svm, T0 + DAY);
    let before = snap(&f, &k, s);
    // Not the operator.
    for key in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let ix = f.record_liability_end_ix(&key.pubkey(), k, s, KEYS_RETURNED, T0 as u32);
        assert_mutav_err(f.send(ix, &key), MutavError::Unauthorized);
    }
    // Reasons the product does not define: 0, 3..=7 (no END_DEFINED), > 7.
    for reason in [0u8, 3, 7, 8, u8::MAX] {
        assert_mutav_err(
            f.record_liability_end(k, s, reason, T0 as u32),
            MutavError::InvalidParameter,
        );
    }
    // A stated end must be non-zero and not in the future.
    for ts in [0u32, (T0 + DAY + 1) as u32] {
        assert_mutav_err(
            f.record_liability_end(k, s, KEYS_RETURNED, ts),
            MutavError::InvalidParameter,
        );
    }
    assert_eq!(snap(&f, &k, s), before);
    // The exact present is fine.
    f.record_liability_end(k, s, KEYS_RETURNED, (T0 + DAY) as u32)
        .expect("ts == now");
}

/// Audit #5 L-P1-1: an end backdated to just after registration, recorded
/// years later, cannot start the claims tail in the past. The tail runs from
/// the UTC day after the recording, so the guarantee stays in required
/// coverage, and open to filings, for the full tail. A debt that accrues
/// within the liability (rule 8) must still have accrued by the stated end.
#[test]
fn a_backdated_end_cannot_skip_the_claims_tail() {
    let (mut f, k, s) = setup();
    let recorded = T0 + 2 * 365 * DAY;
    set_time(&mut f.svm, recorded);
    f.record_liability_end(k, s, KEYS_RETURNED, (T0 + 1) as u32)
        .expect("a past end is accepted");
    let g = f.record(&k, s);
    assert_eq!(
        (g.liability_end_ts, g.end_recorded_day as i64),
        ((T0 + 1) as u32, recorded / DAY)
    );
    let until = (recorded / DAY + 1) * DAY + tail();
    assert_eq!(g.tail_until(&f.product(1, 1)).unwrap(), until);
    // The tail is open, but a category-1 debt accrued after the stated end is
    // refused.
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.file_claim(Claim::at(k, s, BRL).accrued_until((T0 + 2) as u32)),
        MutavError::AccruedAfterLiabilityEnd,
    );
    assert_eq!(snap(&f, &k, s), before);
    for t in [recorded, until - 1, until] {
        set_time(&mut f.svm, t);
        let before = snap(&f, &k, s);
        assert_mutav_err(
            f.close_guarantee(k, s, CLOSE_RELEASED),
            MutavError::ClaimsTailOpen,
        );
        assert_eq!(snap(&f, &k, s), before, "t = {t}");
    }
    set_time(&mut f.svm, until + 1);
    f.close_guarantee(k, s, CLOSE_RELEASED).expect("tail over");
}

#[test]
fn record_liability_end_refuses_closed_and_exhausted_guarantees() {
    let (mut f, k, s) = setup();
    f.close_guarantee(k, s, CLOSE_VOID).unwrap();
    assert_mutav_err(
        f.record_liability_end(k, s, NOTICE, 0),
        MutavError::GuaranteeNotActive,
    );

    let (mut f, k, s) = setup();
    let mut g = f.record(&k, s);
    g.status = GUARANTEE_EXHAUSTED;
    f.write_record(&k, s, &g);
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.record_liability_end(k, s, NOTICE, 0),
        MutavError::GuaranteeNotActive,
    );
    assert_eq!(snap(&f, &k, s), before);
}

#[test]
fn a_product_without_a_claims_tail_cannot_end_a_liability() {
    // With no tail an ended guarantee could never be released (plan R6).
    let (mut f, _, _) = setup();
    let mut v2 = product_v1();
    v2.version = 2;
    v2.claims_tail_secs = 0;
    f.create_product(v2).unwrap();
    f.activate_product(1, 2).unwrap();
    let k = unique_agency_key();
    f.ready_to_register(k);
    let mut args = layout_args(k, 0, [BRL, 0, 0, 0]);
    args.product_version = 2;
    f.register_layout(args).unwrap();
    let before = snap(&f, &k, 0);
    assert_mutav_err(
        f.record_liability_end(k, 0, NOTICE, 0),
        MutavError::ClaimsTailNotSet,
    );
    assert_eq!(snap(&f, &k, 0), before);
    // VOID still releases it.
    f.close_guarantee(k, 0, CLOSE_VOID).unwrap();
}

#[test]
fn record_liability_end_runs_while_paused() {
    // It only narrows liability: never paused (plan §3.3).
    let (mut f, k, s) = setup();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.record_liability_end(k, s, NOTICE, 0).expect("paused");
}

// ---------------------------------------------------------------------------
// close_guarantee: the ADR 0012 matrix
// ---------------------------------------------------------------------------

#[test]
fn ending_closes_only_after_the_claims_tail() {
    let (mut f, k, s) = setup();
    f.record_liability_end(k, s, NOTICE, 0).unwrap();
    let until = T0 + notice_secs() + tail();
    for t in [T0, T0 + notice_secs(), until - 1, until] {
        set_time(&mut f.svm, t);
        let before = snap(&f, &k, s);
        assert_mutav_err(
            f.close_guarantee(k, s, CLOSE_RELEASED),
            MutavError::ClaimsTailOpen,
        );
        assert_eq!(snap(&f, &k, s), before, "t = {t}");
    }
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_VOID),
        MutavError::InvalidGuaranteeStatus,
    );
    // L-P1-2: the tail's last second takes a filing, so it does not close.
    set_time(&mut f.svm, until + 1);
    let meta = f.close_guarantee(k, s, CLOSE_RELEASED).expect("tail over");
    let ev = events::<GuaranteeClosed>(&meta);
    assert_eq!(
        (ev[0].from_status, ev[0].reason, ev[0].released_cover),
        (GUARANTEE_ENDING, CLOSE_RELEASED, 20_000 * BRL)
    );
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.prev_status, g.close_reason, g.closed_at),
        (
            GUARANTEE_CLOSED,
            GUARANTEE_ENDING,
            CLOSE_RELEASED,
            (until + 1) as u32
        )
    );
    f.assert_book_invariant(&[k], 0);
    assert_eq!(f.book(&k).guarantee_count, 0);
}

#[test]
fn the_void_released_matrix() {
    // ACTIVE: VOID only (plan D26 removes ACTIVE → RELEASED).
    let (mut f, k, s) = setup();
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_RELEASED),
        MutavError::InvalidGuaranteeStatus,
    );
    for reason in [0u8, 3, u8::MAX] {
        assert_mutav_err(
            f.close_guarantee(k, s, reason),
            MutavError::InvalidParameter,
        );
    }
    assert_eq!(snap(&f, &k, s), before);
    let meta = f.close_guarantee(k, s, CLOSE_VOID).expect("void");
    assert_eq!(
        events::<GuaranteeClosed>(&meta)[0].from_status,
        GUARANTEE_ACTIVE
    );
    // CLOSED: never again.
    for reason in [CLOSE_VOID, CLOSE_RELEASED] {
        assert_mutav_err(
            f.close_guarantee(k, s, reason),
            MutavError::InvalidGuaranteeStatus,
        );
    }

    // An open claim refuses both; once paid, VOID is refused.
    let (mut f, k, s) = setup();
    let c = Claim::at(k, s, 1_000 * BRL);
    f.file_claim(c).unwrap();
    for reason in [CLOSE_VOID, CLOSE_RELEASED] {
        assert_mutav_err(f.close_guarantee(k, s, reason), MutavError::OpenClaims);
    }
    // Within the registration cooldown (ADR 0038 d6).
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_VOID),
        MutavError::GuaranteeHasPayments,
    );
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_RELEASED),
        MutavError::InvalidGuaranteeStatus,
    );
    assert_eq!(snap(&f, &k, s), before);
    // ENDED: RELEASED after the tail only; VOID never.
    set_time(&mut f.svm, T0 + DAY);
    f.record_liability_end(k, s, KEYS_RETURNED, (T0 + DAY) as u32)
        .unwrap();
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_RELEASED),
        MutavError::ClaimsTailOpen,
    );
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_VOID),
        MutavError::InvalidGuaranteeStatus,
    );
    // Recorded on day T0 + DAY: the tail starts the next UTC day (L-P1-1).
    let start = ((T0 + DAY) / DAY + 1) * DAY;
    set_time(&mut f.svm, start + tail() - 1);
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_RELEASED),
        MutavError::ClaimsTailOpen,
    );
    set_time(&mut f.svm, start + tail() + 1);
    let meta = f.close_guarantee(k, s, CLOSE_RELEASED).unwrap();
    let ev = events::<GuaranteeClosed>(&meta);
    assert_eq!(
        (ev[0].from_status, ev[0].released_cover),
        (GUARANTEE_ENDED, 19_000 * BRL)
    );
    f.assert_book_invariant(&[k], 0);
}

#[test]
fn an_exhausted_guarantee_is_released_at_once() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(10_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 1_000 * BRL, 0));
    let (k, s) = g.key();
    let c = Claim::at(k, s, 1_000 * BRL);
    f.file_claim(c).unwrap();
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_eq!(f.record(&k, s).status, GUARANTEE_EXHAUSTED);
    assert_mutav_err(
        f.close_guarantee(k, s, CLOSE_VOID),
        MutavError::InvalidGuaranteeStatus,
    );
    let meta = f.close_guarantee(k, s, CLOSE_RELEASED).unwrap();
    let ev = events::<GuaranteeClosed>(&meta);
    assert_eq!(
        (ev[0].from_status, ev[0].released_cover),
        (GUARANTEE_EXHAUSTED, 0)
    );
    let b = f.book(&k);
    assert_eq!((b.guarantee_count, b.remaining_cover_sum), (0, 0));
    assert_eq!(f.state().active_guarantees, 0);
    f.assert_book_invariant(&[k], 0);
}

// ---------------------------------------------------------------------------
// close_guarantee drops a pending adjustment
// ---------------------------------------------------------------------------

/// A guarantee with a pending adjustment, its rent paid by `payer`.
fn proposed() -> (Fixture, [u8; 16], u32, Keypair, [u8; 32]) {
    let (mut f, k, s) = setup();
    f.set_config(vec![
        ReserveParam::MaxCoverAdjustBps(450),
        ReserveParam::MaxCoverAdjustUntil(T0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    let payer = Keypair::new();
    f.svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();
    let refs = unique_hash();
    let op = f.operator.insecure_clone();
    let ix = f.adjust_cover_ix(
        &op.pubkey(),
        &payer.pubkey(),
        AdjustCoverArgs {
            agency_key: k,
            agency_seq: s,
            covers: [10_000 * BRL + 1, 10_000 * BRL, 0, 0],
            refs_root: refs,
        },
    );
    send_ixs(&mut f.svm, &[ix], &[&op, &payer]).expect("propose");
    assert!(f.pending_adjustment(&k, s).is_some());
    (f, k, s, payer, refs)
}

fn lamports(f: &Fixture, k: &anchor_lang::prelude::Pubkey) -> u64 {
    f.svm.get_account(k).map_or(0, |a| a.lamports)
}

#[test]
fn close_drops_a_pending_adjustment_and_returns_its_rent() {
    let (mut f, k, s, payer, refs) = proposed();
    let pending = adjustment_pda(&f.pdas.config, &k, s);
    let (rent, start) = (lamports(&f, &pending), lamports(&f, &payer.pubkey()));
    assert!(rent > 0);
    let meta = f.close_guarantee(k, s, CLOSE_VOID).expect("close");
    assert_eq!(lamports(&f, &pending), 0, "pending closed");
    assert_eq!(lamports(&f, &payer.pubkey()), start + rent, "rent back");
    let g = f.record(&k, s);
    assert_eq!(
        (g.status, g.flags & G_FLAG_PENDING_ADJ, g.legs[0].cover),
        (GUARANTEE_CLOSED, 0, 10_000 * BRL)
    );
    let ev = events::<CoverAdjustmentCancelled>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].agency_key,
            ev[0].agency_seq,
            ev[0].by,
            ev[0].refs_root
        ),
        (k, s, f.operator.pubkey(), refs)
    );
    assert_eq!(
        events::<GuaranteeClosed>(&meta)[0].released_cover,
        20_000 * BRL,
        "the pending raise was never applied"
    );
    f.assert_book_invariant(&[k], 0);
}

#[test]
fn a_pending_adjustment_must_be_passed_with_its_own_payer() {
    let (mut f, k, s, payer, _) = proposed();
    let op = f.operator.insecure_clone();
    let full = f.close_guarantee_ix(&op.pubkey(), k, s, CLOSE_VOID);
    let pending = adjustment_pda(&f.pdas.config, &k, s);
    let before = (snap(&f, &k, s), f.raw(&pending));
    // Left out (Anchor's `None` placeholder is the program id).
    let mut ix = full.clone();
    for m in ix.accounts.iter_mut() {
        if m.pubkey == pending || m.pubkey == payer.pubkey() {
            m.pubkey = mutav::ID;
            m.is_writable = false;
        }
    }
    assert_mutav_err(f.send(ix, &op), MutavError::AdjustmentPending);
    // Passed, but its rent sent elsewhere.
    let mut ix = full.clone();
    let i = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == payer.pubkey())
        .unwrap();
    ix.accounts[i].pubkey = Keypair::new().pubkey();
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintHasOne,
    );
    // Passed without a payer.
    let mut ix = full;
    ix.accounts[i].pubkey = mutav::ID;
    ix.accounts[i].is_writable = false;
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintAccountIsNone,
    );
    assert_eq!((snap(&f, &k, s), f.raw(&pending)), before);
}

// ---------------------------------------------------------------------------
// Compute units
// ---------------------------------------------------------------------------

#[test]
fn compute_units_of_the_lifecycle() {
    let (mut f, k, s) = setup();
    let end = f
        .record_liability_end(k, s, NOTICE, 0)
        .unwrap()
        .compute_units_consumed;
    let g2 = f.registered(guarantee_args(unique_hash(), BRL, 0));
    let close = f
        .close_guarantee(g2.k, g2.seq(), CLOSE_VOID)
        .unwrap()
        .compute_units_consumed;
    let (mut f, k, s, _, _) = proposed();
    let close_pending = f
        .close_guarantee(k, s, CLOSE_VOID)
        .unwrap()
        .compute_units_consumed;
    println!(
        "record_liability_end {end} CU; close_guarantee {close} CU, {close_pending} CU with a pending adjustment"
    );
    // A guard, not a budget (plan §6 step 4.2 budgets at 120k).
    assert!(end < 60_000 && close.max(close_pending) < 100_000);
}
