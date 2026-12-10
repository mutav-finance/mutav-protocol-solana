//! `open_agency_book` and `register_guarantee` (ADR 0036, plan §3.3, step
//! 2.4: book writer 1) and `close_guarantee` (spec §3.5, §5.2; step 2.7:
//! book writer 5) on the layout record: happy paths, every error, the role and pause rules, the version guard,
//! padding, and the book and `remaining_cover_total` invariants.

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{AgencyBookOpened, GuaranteeClosed, GuaranteeRegistered, GuaranteeState},
    hashing::{agency_key, state_hash},
    AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

fn agency() -> [u8; 32] {
    unique_hash()
}

// ---------------------------------------------------------------------------
// open_agency_book
// ---------------------------------------------------------------------------

#[test]
fn open_agency_book_creates_an_empty_book() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_700_000_000);
    let k = unique_agency_key();
    let meta = f.open_book(k).expect("open");
    let b = f.book(&k);
    assert_eq!((b.version, b.agency_key), (PROGRAM_LAYOUT_VERSION, k));
    assert_ne!(b.bump, 0);
    assert_eq!(
        (
            b.guarantee_count,
            b.next_agency_seq,
            b.remaining_cover_sum,
            b.provisions_sum
        ),
        (0, 0, 0, 0)
    );
    assert_eq!((b.claims_filed_count, b.claims_paid_sum), (0, 0));
    assert_eq!(b._reserved, [0; 186]);
    assert_eq!(f.state().books_opened, 1);
    let ev = events::<AgencyBookOpened>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].reserve,
            ev[0].ts,
            ev[0].agency_key,
            ev[0].books_opened
        ),
        (f.pdas.config, 1_700_000_000, k, 1)
    );
    // The rent comes from the payer, not the operator.
    let op = f.operator.pubkey();
    let before = f.svm.get_account(&op).unwrap().lamports;
    f.open_book(unique_agency_key()).unwrap();
    assert_eq!(f.svm.get_account(&op).unwrap().lamports, before);
    assert_eq!(f.state().books_opened, 2);
}

#[test]
fn a_second_open_of_the_same_book_is_refused() {
    let mut f = Fixture::new();
    let k = unique_agency_key();
    f.open_book(k).unwrap();
    assert_already_in_use(f.open_book(k));
    assert_eq!(f.state().books_opened, 1);
}

#[test]
fn open_agency_book_refusals() {
    let mut f = Fixture::new();
    // The zero key.
    assert_mutav_err(f.open_book([0; 16]), MutavError::InvalidParameter);
    // Not the operator.
    let payer = f.payer.pubkey();
    for k in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let ix = f.open_agency_book_ix(&k.pubkey(), &payer, unique_agency_key());
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    // The operator paying its own rent (plan D28).
    let op = f.operator.insecure_clone();
    let ix = f.open_agency_book_ix(&op.pubkey(), &op.pubkey(), unique_agency_key());
    assert_mutav_err(
        send_ix(&mut f.svm, ix, &[&op]),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.state().books_opened, 0);
}

// ---------------------------------------------------------------------------
// register_guarantee (book writer 1)
// ---------------------------------------------------------------------------

/// A funded fixture with product 1 v1 eligible and the book of `k` open.
fn ready(capital: u64) -> (Fixture, [u8; 16]) {
    let mut f = Fixture::new();
    f.fund_reserve_to(capital);
    let k = unique_agency_key();
    f.ready_to_register(k);
    (f, k)
}

/// The accounts a refused registration must leave untouched.
fn snapshot(f: &Fixture, k: &[u8; 16], s: u32) -> (Vec<u8>, Vec<u8>, bool) {
    (
        f.raw(&f.pdas.state),
        f.raw(&book_pda(&f.pdas.config, k)),
        f.svm
            .get_account(&record_pda(&f.pdas.config, k, s))
            .is_some(),
    )
}

#[test]
fn register_creates_the_record_and_moves_book_and_state() {
    let (mut f, k) = ready(50_000 * BRL);
    set_time(&mut f.svm, 1_700_000_000);
    let before = f.state();
    let mut args = layout_args(k, 0, [20_000 * BRL, 10_000 * BRL, 0, 0]);
    args.risk_band = 7;
    let meta = f.register_layout(args.clone()).expect("register");

    let g = f.record(&k, 0);
    assert_eq!(
        (
            g.version,
            g.status,
            g.prev_status,
            g.close_reason,
            g.end_reason
        ),
        (PROGRAM_LAYOUT_VERSION, GUARANTEE_ACTIVE, 0, 0, 0)
    );
    assert_ne!(g.bump, 0);
    assert_eq!((g.product_id, g.product_version, g.agency_seq), (1, 1, 0));
    assert_eq!(
        g.legs.map(|l| (l.cover, l.paid, l.provision)),
        [
            (20_000 * BRL, 0, 0),
            (10_000 * BRL, 0, 0),
            (0, 0, 0),
            (0, 0, 0)
        ]
    );
    assert_eq!(g.refs_root, args.refs_root);
    assert_eq!(
        (g.flags, g.open_claims, g.live_filings, g.extensions),
        (0, 0, 0, 0)
    );
    assert_eq!(
        (
            g.liability_end_ts,
            g.closed_at,
            g.cover_anniversary_at,
            g.cover_adjusted_at
        ),
        // Registration starts the claim cooldown (ADR 0038 d6).
        (0, 0, 0, clock(&f.svm).unix_timestamp as u32)
    );
    assert_eq!(g._reserved, [0; 17]);

    let b = f.book(&k);
    assert_eq!(
        (
            b.next_agency_seq,
            b.guarantee_count,
            b.remaining_cover_sum,
            b.provisions_sum
        ),
        (1, 1, 30_000 * BRL, 0)
    );
    let s = f.state();
    assert_eq!(s.remaining_cover_total, 30_000 * BRL);
    assert_eq!(s.coverage_required, 30_000 * BRL);
    assert_eq!(s.active_guarantees, 1);
    assert_eq!(s.guarantees_created, before.guarantees_created + 1);
    assert_eq!(s.mutation_seq, before.mutation_seq + 1);
    assert_eq!(s.brs_balance, 50_000 * BRL);

    let ev = events::<GuaranteeRegistered>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!((e.reserve, e.ts), (f.pdas.config, 1_700_000_000));
    assert_eq!(
        (e.guarantee_id, e.agency_key, e.agency_seq, e.creation_index),
        (args.guarantee_id, k, 0, before.guarantees_created)
    );
    assert_eq!(
        (e.product_id, e.product_version, e.risk_band, e.refs_root),
        (1, 1, 7, args.refs_root)
    );
    assert_eq!(e.covers, args.covers);
    assert_eq!(
        (
            e.remaining_cover_total,
            e.coverage_required,
            e.active_guarantees
        ),
        (30_000 * BRL, 30_000 * BRL, 1)
    );

    // The full-state event: the account bytes, their hash, the counter.
    let st = events::<GuaranteeState>(&meta);
    assert_eq!(st.len(), 1);
    let data = f.raw(&record_pda(&f.pdas.config, &k, 0));
    let record: [u8; 184] = data[8..].try_into().unwrap();
    assert_eq!(
        (st[0].reserve, st[0].agency_key, st[0].agency_seq),
        (f.pdas.config, k, 0)
    );
    assert_eq!(st[0].record, record);
    assert_eq!(st[0].state_hash, state_hash(&f.pdas.config, &k, 0, &record));
    assert_eq!(st[0].mutation_seq, s.mutation_seq);

    // The next one takes seq 1 and creation index 1.
    let meta = f
        .register_layout(layout_args(k, 1, [BRL, 0, 0, 0]))
        .unwrap();
    assert_eq!(
        events::<GuaranteeRegistered>(&meta)[0].creation_index,
        before.guarantees_created + 1
    );
    assert_eq!(f.book(&k).next_agency_seq, 2);
}

#[test]
fn registration_needs_an_open_book() {
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let k = unique_agency_key();
    f.ready_to_register(k);
    let other = unique_agency_key();
    assert_anchor_err(
        f.register_layout(layout_args(other, 0, [BRL, 0, 0, 0])),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn a_wrong_agency_seq_is_refused() {
    let (mut f, k) = ready(10_000 * BRL);
    f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0]))
        .unwrap();
    // Replay: seq 0's record exists, and Anchor's `init` runs before any
    // constraint, so the refusal is "already in use".
    let before = snapshot(&f, &k, 0);
    assert_already_in_use(f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])));
    assert_eq!(snapshot(&f, &k, 0), before);
    // Skip, and the top of the range.
    for s in [2, u32::MAX] {
        let before = snapshot(&f, &k, s);
        assert_mutav_err(
            f.register_layout(layout_args(k, s, [BRL, 0, 0, 0])),
            MutavError::AgencySeqMismatch,
        );
        assert_eq!(snapshot(&f, &k, s), before, "seq {s}");
    }
    f.register_layout(layout_args(k, 1, [BRL, 0, 0, 0]))
        .expect("the next seq");
}

#[test]
fn the_last_seq_of_an_agency_cannot_be_registered() {
    // `next_agency_seq` is u32 (audit #4 L-4): at u32::MAX it cannot advance.
    let (mut f, k) = ready(10_000 * BRL);
    let mut b = f.book(&k);
    b.next_agency_seq = u32::MAX - 1;
    f.write_book(&b);
    f.register_layout(layout_args(k, u32::MAX - 1, [BRL, 0, 0, 0]))
        .expect("u32::MAX − 1");
    let before = snapshot(&f, &k, u32::MAX);
    assert_mutav_err(
        f.register_layout(layout_args(k, u32::MAX, [BRL, 0, 0, 0])),
        MutavError::MathOverflow,
    );
    assert_eq!(snapshot(&f, &k, u32::MAX), before);
}

#[test]
fn a_wrong_book_fails_the_seeds_and_changes_nothing() {
    // One `agency_key` argument feeds both seeds (plan §4): another agency's
    // book is refused.
    let (mut f, k) = ready(10_000 * BRL);
    let other = unique_agency_key();
    f.open_book(other).unwrap();
    let args = layout_args(k, 0, [BRL, 0, 0, 0]);
    let mut ix = f.register_layout_ix(&f.operator.pubkey(), args);
    let at = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == book_pda(&f.pdas.config, &k))
        .unwrap();
    ix.accounts[at].pubkey = book_pda(&f.pdas.config, &other);
    let before = (
        f.raw(&f.pdas.state),
        f.raw(&book_pda(&f.pdas.config, &k)),
        f.raw(&book_pda(&f.pdas.config, &other)),
    );
    let op = f.operator.insecure_clone();
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    assert_eq!(
        (
            f.raw(&f.pdas.state),
            f.raw(&book_pda(&f.pdas.config, &k)),
            f.raw(&book_pda(&f.pdas.config, &other)),
        ),
        before
    );
    for key in [k, other] {
        assert!(f
            .svm
            .get_account(&record_pda(&f.pdas.config, &key, 0))
            .is_none());
    }
}

#[test]
fn two_agency_ids_sharing_16_bytes_get_two_books() {
    // F-T2-2: the key is a hash of the whole id, not its prefix.
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let a = unique_hash();
    let mut b = a;
    b[31] ^= 1;
    assert_eq!(a[..16], b[..16]);
    let (ka, kb) = (agency_key(&a), agency_key(&b));
    assert_ne!(ka, kb);
    f.register(guarantee_args(a, BRL, 0)).unwrap();
    f.register(guarantee_args(b, 2 * BRL, 0)).unwrap();
    assert_eq!(
        (
            f.book(&ka).remaining_cover_sum,
            f.book(&kb).remaining_cover_sum
        ),
        (BRL, 2 * BRL)
    );
    assert_eq!(f.state().books_opened, 2);
    assert_eq!(
        (f.record(&ka, 0).agency_seq, f.record(&kb, 0).agency_seq),
        (0, 0)
    );
}

#[test]
fn the_same_guarantee_id_registers_twice() {
    // Plan D1: on-chain uniqueness of the opaque id is dropped; the platform
    // keeps the id → (agency_key, agency_seq) map unique.
    let (mut f, k) = ready(10_000 * BRL);
    let a = layout_args(k, 0, [BRL, 0, 0, 0]);
    let mut b = layout_args(k, 1, [2 * BRL, 0, 0, 0]);
    b.guarantee_id = a.guarantee_id;
    f.register_layout(a).unwrap();
    f.register_layout(b).unwrap();
    assert_eq!(f.state().active_guarantees, 2);
}

#[test]
fn eligibility_is_enforced() {
    // Product 2 exists in `DRAFT`, eligible on the reserve.
    let (mut f, k) = ready(10_000 * BRL);
    let mut p2 = product_v1();
    p2.product_id = 2;
    f.create_product(p2).unwrap();
    let mut c = f.config();
    c.product_mask |= 0b10;
    f.write_config(&c);
    let at = |covers| layout_args(k, 0, covers);
    let mut draft = at([BRL, 0, 0, 0]);
    draft.product_id = 2;
    assert_mutav_err(f.register_layout(draft), MutavError::ProductNotActive);

    // Product 1 out of the mask.
    let mut c = f.config();
    c.product_mask = 0b10;
    f.write_config(&c);
    assert_mutav_err(
        f.register_layout(at([BRL, 0, 0, 0])),
        MutavError::NotEligible,
    );
    c.product_mask = 0b11;
    f.write_config(&c);

    // The risk band, below and above the reserve's range.
    c.risk_band_min = 2;
    c.risk_band_max = 5;
    f.write_config(&c);
    for band in [1, 6] {
        let mut a = at([BRL, 0, 0, 0]);
        a.risk_band = band;
        assert_mutav_err(f.register_layout(a), MutavError::NotEligible);
    }

    // Cover on a leg the product does not use (legs 3 and 4).
    for leg in [2, 3] {
        let mut covers = [BRL, 0, 0, 0];
        covers[leg] = 1;
        let mut a = at(covers);
        a.risk_band = 2;
        assert_mutav_err(f.register_layout(a), MutavError::InvalidParameter);
    }

    // A retired product.
    let pauser = f.pauser.insecure_clone();
    let mut ok = at([BRL, 0, 0, 0]);
    ok.risk_band = 5;
    let before = snapshot(&f, &k, 0);
    f.send(f.retire_product_ix(&pauser.pubkey(), 1, 1), &pauser)
        .unwrap();
    assert_mutav_err(f.register_layout(ok.clone()), MutavError::ProductNotActive);
    assert_eq!(snapshot(&f, &k, 0), before);
}

#[test]
fn a_sandboxed_reserve_takes_no_new_cover() {
    let (mut f, k) = ready(10_000 * BRL);
    let mut c = f.config();
    c.status_flags |= RESERVE_SANDBOX;
    f.write_config(&c);
    let before = snapshot(&f, &k, 0);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])),
        MutavError::ReserveSandboxed,
    );
    assert_eq!(snapshot(&f, &k, 0), before);
}

#[test]
fn the_operator_cannot_pay_the_rent() {
    let (mut f, k) = ready(10_000 * BRL);
    let op = f.operator.insecure_clone();
    let mut ix = f.register_layout_ix(&op.pubkey(), layout_args(k, 0, [BRL, 0, 0, 0]));
    let payer = f.payer.pubkey();
    for m in ix.accounts.iter_mut().filter(|m| m.pubkey == payer) {
        m.pubkey = op.pubkey();
    }
    assert_mutav_err(
        send_ix(&mut f.svm, ix, &[&op]),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.state().active_guarantees, 0);
}

#[test]
fn zero_cover_is_invalid() {
    let (mut f, k) = ready(10_000 * BRL);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [0; 4])),
        MutavError::InvalidParameter,
    );
    // The smallest valid guarantee: one base unit of cover.
    f.register_layout(layout_args(k, 0, [0, 1, 0, 0]))
        .expect("one base unit");
}

#[test]
fn cover_sum_overflow_errors() {
    let (mut f, k) = ready(10_000 * BRL);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [u64::MAX, 1, 0, 0])),
        MutavError::MathOverflow,
    );
}

#[test]
fn the_cap_and_free_capital_bound_a_registration() {
    let (mut f, k) = ready(100_000 * BRL);
    let cap = f.config().caps.max_cover_per_guarantee;
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [cap, 1, 0, 0])),
        MutavError::GuaranteeCapExceeded,
    );
    // R$20 in all: the locked minimum is R$10 (ADR 0038 d1).
    let (mut f, k) = ready(20 * BRL);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [20 * BRL + 1, 0, 0, 0])),
        MutavError::InsufficientFreeCapital,
    );
    f.register_layout(layout_args(k, 0, [20 * BRL, 0, 0, 0]))
        .expect("exactly the free capital");
}

#[test]
fn guarantees_of_one_agency_are_not_capped_together() {
    // ADR 0019: only the per-guarantee cap applies.
    let (mut f, k) = ready(90_000 * BRL);
    for s in 0..3 {
        f.register_layout(layout_args(k, s, [20_000 * BRL, 10_000 * BRL, 0, 0]))
            .unwrap();
    }
    assert_eq!(f.state().active_guarantees, 3);
    assert_eq!(f.book(&k).remaining_cover_sum, 90_000 * BRL);
}

#[test]
fn register_rejects_a_non_operator() {
    let (mut f, k) = ready(10_000 * BRL);
    for s in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let ix = f.register_layout_ix(&s.pubkey(), layout_args(k, 0, [BRL, 0, 0, 0]));
        assert_mutav_err(f.send(ix, &s), MutavError::Unauthorized);
    }
    assert_eq!(f.state().active_guarantees, 0);
}

#[test]
fn register_is_refused_while_paused() {
    let (mut f, k) = ready(10_000 * BRL);
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    let args = layout_args(k, 0, [1_000 * BRL, 0, 0, 0]);
    assert_mutav_err(f.register_layout(args.clone()), MutavError::Paused);
    let admin = f.admin.insecure_clone();
    f.send(f.unpause_ix(&admin.pubkey()), &admin).unwrap();
    f.register_layout(args).expect("after unpause");
}

#[test]
fn register_is_refused_in_under_coverage_or_on_a_frozen_reserve() {
    // Stored mode.
    let (mut f, k) = ready(10_000 * BRL);
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    f.write_state(&s);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])),
        MutavError::UnderCovered,
    );

    // Checked inline (spec §6): `stable_assets < coverage_required` with the
    // stored mode still `Normal`.
    let (mut f, k) = ready(10_000 * BRL);
    let mut s = f.state();
    s.remaining_cover_total = 10_000 * BRL + 1;
    f.write_state(&s);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])),
        MutavError::UnderCovered,
    );

    // A frozen reserve token account counts as 0 BRS.
    let (mut f, k) = ready(10_000 * BRL);
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    assert_mutav_err(
        f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])),
        MutavError::ReserveFrozen,
    );
}

#[test]
fn a_newer_or_unknown_book_is_refused() {
    let (mut f, k) = ready(10_000 * BRL);
    for version in [PROGRAM_LAYOUT_VERSION + 1, u8::MAX] {
        let mut b = f.book(&k);
        b.version = version;
        f.write_book(&b);
        assert_mutav_err(
            f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0])),
            MutavError::UnsupportedVersion,
        );
    }
}

#[test]
fn book_padding_is_preserved_by_a_registration() {
    let (mut f, k) = ready(10_000 * BRL);
    let mut b = f.book(&k);
    b._reserved = [0xa5; 186];
    f.write_book(&b);
    f.register_layout(layout_args(k, 0, [BRL, 0, 0, 0]))
        .unwrap();
    assert_eq!(f.book(&k)._reserved, [0xa5; 186]);
}

#[test]
fn compute_units_of_open_agency_book_and_register_guarantee() {
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let k = unique_agency_key();
    f.ready_to_register(unique_agency_key()); // product only
    let open = f.open_book(k).unwrap().compute_units_consumed;
    let first = f
        .register_layout(layout_args(k, 0, [BRL, BRL, 0, 0]))
        .unwrap()
        .compute_units_consumed;
    let next = f
        .register_layout(layout_args(k, 1, [BRL, 0, 0, 0]))
        .unwrap()
        .compute_units_consumed;
    println!(
        "open_agency_book {open} CU; register_guarantee {first} CU (seq 0), {next} CU (seq 1)"
    );
    // A guard, not a budget: both fit the 200k default with headroom.
    assert!(open < 60_000 && first.max(next) < 100_000);
}

#[test]
fn the_books_sum_to_the_reserve_after_any_writer_sequence() {
    // Writers 1 (register), 2 (finalize_cover_adjustment), 3 (file_claim),
    // 4 (pay_claim) and 5 (close_guarantee, after a liability end when paid),
    // refusals included. The plan §4 invariant holds after every step,
    // through `Fixture::assert_book_invariant`.
    let mut f = Fixture::new();
    f.fund_reserve(500_000 * BRL);
    let mut keys: Vec<[u8; 16]> = Vec::new();
    let mut records: Vec<([u8; 16], u32)> = Vec::new();
    let mut open: Vec<Claim> = Vec::new();
    let (mut filed, mut paid, mut adjusted, mut closed) = (0, 0, 0, 0);
    let mut now = 1_750_000_000i64;
    set_time(&mut f.svm, now);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(450)])
        .unwrap();
    let delay = product_v1().adjust_delay_secs;
    let mut x: u64 = 0x2545_f491;
    for step in 0..120 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        match x % 10 {
            _ if keys.is_empty() || x % 10 == 0 => {
                let k = unique_agency_key();
                f.ready_to_register(k);
                keys.push(k);
            }
            1..=4 => {
                let k = keys[(x / 10) as usize % keys.len()];
                let seq = f.book(&k).next_agency_seq;
                // A wrong seq now and then; refusals (cap, free capital) must
                // change nothing.
                let seq = if x % 7 == 0 { seq + 1 } else { seq };
                let covers = [(x >> 8) % 20_000 * BRL, (x >> 24) % 10_000 * BRL, 0, 0];
                if f.register_layout(layout_args(k, seq, covers)).is_ok() {
                    records.push((k, seq));
                }
            }
            5..=7 if !records.is_empty() => {
                let (k, s) = records[(x / 10) as usize % records.len()];
                let leg = 1 + (x >> 4) as u8 % 2;
                // Sometimes over the leg's cover: refused, nothing moves.
                let c = Claim::at(k, s, 1 + (x >> 12) % 12_000 * BRL).leg(leg);
                if f.file_claim(c).is_ok() {
                    open.push(c);
                    filed += 1;
                }
            }
            8 if !records.is_empty() && x % 3 == 0 => {
                // Propose +1% on both legs, then finalize after the delay
                // (refused when a claim or a window is in the way: cancel).
                let (k, s) = records[(x / 10) as usize % records.len()];
                f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
                    now + MAX_COVER_ADJUST_VALIDITY_SECS,
                )])
                .unwrap();
                let covers = f.record(&k, s).legs.map(|l| l.cover * 101 / 100);
                let args = AdjustCoverArgs {
                    agency_key: k,
                    agency_seq: s,
                    covers,
                    refs_root: unique_hash(),
                };
                if f.adjust_cover(args).is_ok() {
                    f.assert_book_invariant(&keys, step);
                    now += delay;
                    set_time(&mut f.svm, now);
                    if f.finalize_cover_adjustment(k, s).is_ok() {
                        adjusted += 1;
                    } else {
                        let op = f.operator.insecure_clone();
                        f.cancel_cover_adjustment(&op, k, s).unwrap();
                    }
                }
            }
            9 if !records.is_empty() && x % 3 == 0 => {
                let i = (x / 10) as usize % records.len();
                let (k, s) = records[i];
                let g = f.record(&k, s);
                // An open claim refuses the close (nothing moves).
                let res = if g.open_claims > 0 || g.total_paid().unwrap() == 0 {
                    f.close_guarantee(k, s, CLOSE_VOID)
                } else if g.status == GUARANTEE_EXHAUSTED {
                    f.close_guarantee(k, s, CLOSE_RELEASED)
                } else {
                    let res = f.end_and_release(k, s);
                    now = clock(&f.svm).unix_timestamp;
                    res
                };
                assert_eq!(res.is_ok(), g.open_claims == 0, "step {step} close");
                if res.is_ok() {
                    records.swap_remove(i);
                    closed += 1;
                }
            }
            _ if !open.is_empty() => {
                let c = open.swap_remove((x / 10) as usize % open.len());
                // A fresh window per payment keeps the period cap out of play;
                // above the per-call cap, the admin approves first.
                now += 31 * 86_400;
                set_time(&mut f.svm, now);
                // So does a filing inside an adjustment's cooldown.
                if c.amount > test_caps().max_claim_per_call
                    || f.record(&c.k, c.s).cover_adjusted_at != 0
                {
                    f.approve_claim(c).unwrap();
                }
                f.pay_claim(c)
                    .unwrap_or_else(|e| panic!("step {step} pay: {:?}", e.err));
                paid += 1;
            }
            _ => {}
        }
        f.assert_book_invariant(&keys, step);
    }
    assert!(f.state().guarantees_created > 10);
    assert!(filed > 5 && paid > 3, "filed {filed}, paid {paid}");
    assert!(adjusted > 0, "no finalize reached");
    assert!(closed > 1, "closed {closed}");
}

#[test]
fn register_guarantee_records_no_retired_agency_account() {
    // No per-agency cap account (ADR 0019): the retired seed stays empty.
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let ag = agency();
    f.register(guarantee_args(ag, BRL, 0)).unwrap();
    let retired =
        Pubkey::find_program_address(&[RETIRED_SEEDS[0], f.pdas.config.as_ref(), &ag], &mutav::ID)
            .0;
    assert!(f.svm.get_account(&retired).is_none());
}

// ---------------------------------------------------------------------------
// close_guarantee (book writer 5; the status matrix is in `lifecycle.rs`)
// ---------------------------------------------------------------------------

#[test]
fn close_releases_the_remaining_cover() {
    let mut f = Fixture::new();
    f.fund_reserve(60_000 * BRL);
    let ag = agency();
    let a1 = f.registered(guarantee_args(ag, 20_000 * BRL, 10_000 * BRL));
    let a2 = f.registered(guarantee_args(ag, 5_000 * BRL, 0));
    let (k, s1) = (a1.k, a1.seq());
    let seq_before = f.state().mutation_seq;

    set_time(&mut f.svm, 1_800_000_000);
    let meta = f.close_guarantee(k, s1, CLOSE_VOID).expect("close");
    let g = f.record(&k, s1);
    assert_eq!(
        (g.status, g.prev_status, g.close_reason, g.closed_at),
        (
            GUARANTEE_CLOSED,
            GUARANTEE_ACTIVE,
            CLOSE_VOID,
            1_800_000_000
        )
    );
    // The account stays, with its history.
    assert_eq!(g.legs[0].cover, 20_000 * BRL);

    let s = f.state();
    assert_eq!(s.remaining_cover_total, 5_000 * BRL);
    assert_eq!(s.coverage_required, 5_000 * BRL);
    assert_eq!(s.active_guarantees, 1);
    assert_eq!(s.mutation_seq, seq_before + 1);
    let b = f.book(&k);
    assert_eq!((b.remaining_cover_sum, b.guarantee_count), (5_000 * BRL, 1));
    assert_eq!(b.next_agency_seq, 2, "a close never touches the seq");
    f.assert_book_invariant(&[k], 0);
    let _ = a2;

    let ev = events::<GuaranteeClosed>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (ev[0].agency_key, ev[0].agency_seq, ev[0].released_cover),
        (k, s1, 30_000 * BRL)
    );
    assert_eq!(
        (ev[0].reserve, ev[0].ts, ev[0].reason, ev[0].from_status),
        (f.pdas.config, 1_800_000_000, CLOSE_VOID, GUARANTEE_ACTIVE)
    );
    assert_eq!(
        (ev[0].remaining_cover_total, ev[0].active_guarantees),
        (5_000 * BRL, 1)
    );
    let st = events::<GuaranteeState>(&meta);
    assert_eq!(st.len(), 1);
    assert_eq!(st[0].mutation_seq, s.mutation_seq);
    assert_eq!(st[0].record[2], GUARANTEE_CLOSED, "status after the bump");
}

#[test]
fn close_releases_only_what_is_left_after_payments() {
    // `remaining_cover(g) = Σ (cover − paid)`. Payments are injected here
    // (`claims.rs` pays them for real), with the book and state moved too.
    let mut f = Fixture::new();
    f.fund_reserve(30_000 * BRL);
    let args = f.registered(guarantee_args(agency(), 20_000 * BRL, 10_000 * BRL));
    let (k, sq) = (args.k, args.seq());
    let mut g = f.record(&k, sq);
    g.legs[0].paid = 4_000 * BRL;
    g.legs[1].paid = 1_000 * BRL;
    f.write_record(&k, sq, &g);
    let mut s = f.state();
    s.remaining_cover_total -= 5_000 * BRL;
    f.write_state(&s);
    let mut b = f.book(&k);
    b.remaining_cover_sum -= 5_000 * BRL;
    f.write_book(&b);

    // Paid: VOID is refused; the guarantee ends and is released after the
    // claims tail.
    assert_mutav_err(
        f.close_guarantee(k, sq, CLOSE_VOID),
        MutavError::GuaranteeHasPayments,
    );
    let meta = f.end_and_release(k, sq).unwrap();
    let ev = events::<GuaranteeClosed>(&meta);
    assert_eq!(
        (ev[0].released_cover, ev[0].from_status),
        (25_000 * BRL, GUARANTEE_ENDED)
    );
    assert_eq!(f.state().remaining_cover_total, 0);
    assert_eq!(f.book(&k).remaining_cover_sum, 0);
    f.assert_book_invariant(&[k], 0);
}

#[test]
fn close_twice_fails() {
    let mut f = Fixture::new();
    let args = f.funded_guarantee(agency(), 1_000 * BRL);
    let (k, sq) = (args.k, args.seq());
    f.close_guarantee(k, sq, CLOSE_VOID).unwrap();
    let book = f.raw(&book_pda(&f.pdas.config, &k));
    for reason in [CLOSE_VOID, CLOSE_RELEASED] {
        assert_mutav_err(
            f.close_guarantee(k, sq, reason),
            MutavError::InvalidGuaranteeStatus,
        );
    }
    assert_eq!(f.raw(&book_pda(&f.pdas.config, &k)), book);
}

#[test]
fn close_fails_with_open_claims() {
    // A filed claim is injected here; `lifecycle.rs` files one for real.
    let mut f = Fixture::new();
    let args = f.funded_guarantee(agency(), 1_000 * BRL);
    let (k, sq) = (args.k, args.seq());
    let mut g = f.record(&k, sq);
    g.open_claims = 1;
    f.write_record(&k, sq, &g);
    assert_mutav_err(f.close_guarantee(k, sq, CLOSE_VOID), MutavError::OpenClaims);
    assert_eq!(f.record(&k, sq).status, GUARANTEE_ACTIVE);
}

#[test]
fn close_unknown_guarantee_fails() {
    let mut f = Fixture::new();
    let args = f.funded_guarantee(agency(), 1_000 * BRL);
    // The book exists; seq 1 was never registered.
    let res = f.close_guarantee(args.k, 1, CLOSE_VOID);
    assert_anchor_err(res, anchor_lang::error::ErrorCode::AccountNotInitialized);
}

#[test]
fn close_refuses_a_foreign_book() {
    // Book writer 5: the book and the guarantee derive from one agency key.
    let mut f = Fixture::new();
    let a = f.funded_guarantee(agency(), 1_000 * BRL);
    let b = f.funded_guarantee(agency(), 1_000 * BRL);
    let op = f.operator.insecure_clone();
    let mut ix = f.close_guarantee_ix(&op.pubkey(), a.k, a.seq(), CLOSE_VOID);
    let own = book_pda(&f.pdas.config, &a.k);
    let i = ix.accounts.iter().position(|m| m.pubkey == own).unwrap();
    ix.accounts[i].pubkey = book_pda(&f.pdas.config, &b.k);
    let before = (
        f.raw(&own),
        f.raw(&book_pda(&f.pdas.config, &b.k)),
        f.raw(&f.pdas.state),
    );
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    assert_eq!(
        (
            f.raw(&own),
            f.raw(&book_pda(&f.pdas.config, &b.k)),
            f.raw(&f.pdas.state)
        ),
        before
    );
}

#[test]
fn close_rejects_a_non_operator() {
    let mut f = Fixture::new();
    let args = f.funded_guarantee(agency(), 1_000 * BRL);
    for key in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let ix = f.close_guarantee_ix(&key.pubkey(), args.k, args.seq(), CLOSE_VOID);
        assert_mutav_err(f.send(ix, &key), MutavError::Unauthorized);
    }
}

#[test]
fn close_works_while_paused_and_in_under_coverage() {
    // Not coverage-gated, not paused: it only releases liability (spec §5.2,
    // ADR 0008).
    let mut f = Fixture::new();
    let ag = agency();
    let a1 = f.funded_guarantee(ag, 1_000 * BRL);
    let a2 = f.funded_guarantee(ag, 1_000 * BRL);
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.close_guarantee(a1.k, a1.seq(), CLOSE_VOID)
        .expect("paused");

    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    s.brs_balance = 0;
    f.write_state(&s);
    f.close_guarantee(a2.k, a2.seq(), CLOSE_VOID)
        .expect("under-covered");
    assert_eq!(f.state().remaining_cover_total, 0);
}

// ---------------------------------------------------------------------------
// Roles: revoke_operator blocks operator instructions (Task 1, deferred)
// ---------------------------------------------------------------------------

#[test]
fn revoke_operator_blocks_operator_instructions_until_a_new_operator_accepts() {
    let mut f = Fixture::new();
    let ag = agency();
    let live = f.funded_guarantee(ag, 1_000 * BRL);
    f.fund_reserve(10_000 * BRL);
    let old = f.operator.insecure_clone();
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();

    let reg = f.register_guarantee_ix(&old.pubkey(), guarantee_args(ag, BRL, 0));
    assert_mutav_err(f.send(reg, &old), MutavError::Unauthorized);
    let close = f.close_guarantee_ix(&old.pubkey(), live.k, live.seq(), CLOSE_VOID);
    assert_mutav_err(f.send(close.clone(), &old), MutavError::Unauthorized);

    // The admin appoints a new operator; the old key stays refused.
    let new_op = Keypair::new();
    f.svm.airdrop(&new_op.pubkey(), 1_000_000_000).unwrap();
    f.handover(ROLE_OPERATOR, &new_op).unwrap();
    assert_mutav_err(f.send(close, &old), MutavError::Unauthorized);
    let reg = f.register_guarantee_ix(&new_op.pubkey(), guarantee_args(ag, BRL, 0));
    f.send(reg, &new_op).expect("new operator registers");
    let close = f.close_guarantee_ix(&new_op.pubkey(), live.k, live.seq(), CLOSE_VOID);
    f.send(close, &new_op).expect("new operator closes");
}

// ---------------------------------------------------------------------------
// Version guard (spec §14.2 R1b; carried from 2a)
// ---------------------------------------------------------------------------

#[test]
fn a_newer_or_unknown_vault_state_is_refused() {
    for (version, mode) in [
        (PROGRAM_LAYOUT_VERSION + 1, MODE_NORMAL),
        (u8::MAX, MODE_NORMAL),
        (PROGRAM_LAYOUT_VERSION, MODE_UNDER_COVERED + 1),
        (PROGRAM_LAYOUT_VERSION, u8::MAX),
    ] {
        let mut f = Fixture::new();
        let ag = agency();
        let live = f.funded_guarantee(ag, 1_000 * BRL);
        f.fund_reserve(1_000 * BRL);
        let mut s = f.state();
        s.version = version;
        s.mode = mode;
        f.write_state(&s);
        let before = f.raw(&f.pdas.state);
        assert_mutav_err(
            f.register(guarantee_args(ag, BRL, 0)),
            MutavError::UnsupportedVersion,
        );
        assert_mutav_err(
            f.close_guarantee(live.k, live.seq(), CLOSE_VOID),
            MutavError::UnsupportedVersion,
        );
        assert_eq!(f.raw(&f.pdas.state), before);
    }
}

#[test]
fn a_newer_or_unknown_guarantee_is_refused() {
    for (version, status) in [
        (PROGRAM_LAYOUT_VERSION + 1, GUARANTEE_ACTIVE),
        (PROGRAM_LAYOUT_VERSION, GUARANTEE_EXHAUSTED + 1),
        (PROGRAM_LAYOUT_VERSION, u8::MAX),
    ] {
        let mut f = Fixture::new();
        let args = f.funded_guarantee(agency(), 1_000 * BRL);
        let (k, sq) = (args.k, args.seq());
        let mut g = f.record(&k, sq);
        g.version = version;
        g.status = status;
        f.write_record(&k, sq, &g);
        assert_mutav_err(
            f.close_guarantee(k, sq, CLOSE_VOID),
            MutavError::UnsupportedVersion,
        );
        assert_mutav_err(
            f.record_liability_end(k, sq, 1, 1),
            MutavError::UnsupportedVersion,
        );
    }
}

// ---------------------------------------------------------------------------
// Padding (spec §14.2 R4, R6; carried from 2a)
// ---------------------------------------------------------------------------

#[test]
fn guarantee_padding_is_zero_at_init_and_preserved() {
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let ag = agency();
    let args = f.registered(guarantee_args(ag, 1_000 * BRL, 0));
    let (k, sq) = (args.k, args.seq());
    assert_eq!(f.record(&k, sq)._reserved, [0; 17]);

    let mut g = f.record(&k, sq);
    g._reserved = [0xa5; 17];
    f.write_record(&k, sq, &g);

    // A liability end and a close update the account in place.
    set_time(&mut f.svm, 1_700_000_000);
    f.record_liability_end(k, sq, 1, 1_700_000_000).unwrap();
    assert_eq!(f.record(&k, sq)._reserved, [0xa5; 17]);
    let until = f.record(&k, sq).tail_until(&f.product(1, 1)).unwrap();
    set_time(&mut f.svm, until + 1);
    f.close_guarantee(k, sq, CLOSE_RELEASED).unwrap();
    assert_eq!(f.record(&k, sq)._reserved, [0xa5; 17]);
}

#[test]
fn guarantee_padding_is_preserved_across_adjust_finalize_and_cancel() {
    // Audit #3 L-R2-4: the cover adjustment instructions write in place too.
    let t0 = 1_700_000_000;
    let mut f = Fixture::new();
    set_time(&mut f.svm, t0);
    f.fund_reserve(10_000 * BRL);
    f.set_config(vec![
        ReserveParam::MaxCoverAdjustBps(450),
        ReserveParam::MaxCoverAdjustUntil(t0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    let args = f.registered(guarantee_args(agency(), 1_000 * BRL, 0));
    let (k, sq) = (args.k, args.seq());
    let mut g = f.record(&k, sq);
    g._reserved = [0xa5; 17];
    f.write_record(&k, sq, &g);
    let up = |n: u64| AdjustCoverArgs {
        agency_key: k,
        agency_seq: sq,
        covers: [1_000 * BRL + n, 0, 0, 0],
        refs_root: unique_hash(),
    };

    // Propose → cancel.
    f.adjust_cover(up(1)).unwrap();
    assert_eq!(f.record(&k, sq)._reserved, [0xa5; 17]);
    let op = f.operator.insecure_clone();
    f.cancel_cover_adjustment(&op, k, sq).unwrap();
    assert_eq!(f.record(&k, sq)._reserved, [0xa5; 17]);

    // Propose → finalize.
    f.adjust_cover(up(2)).unwrap();
    set_time(&mut f.svm, t0 + product_v1().adjust_delay_secs);
    f.finalize_cover_adjustment(k, sq).unwrap();
    let x = f.record(&k, sq);
    assert_eq!(
        (x.legs[0].cover, x._reserved),
        (1_000 * BRL + 2, [0xa5; 17])
    );
}

// ---------------------------------------------------------------------------
// Invariant 3: remaining_cover_total = Σ remaining cover of active guarantees
// ---------------------------------------------------------------------------

#[test]
fn remaining_cover_total_matches_the_book_after_any_sequence() {
    let mut f = Fixture::new();
    f.fund_reserve(1_000_000 * BRL);
    let agencies: Vec<[u8; 32]> = (0..3).map(|_| agency()).collect();
    let mut book: Vec<([u8; 16], u32)> = Vec::new();
    let keys: Vec<[u8; 16]> = agencies.iter().map(agency_key).collect();
    for k in &keys {
        f.ready_to_register(*k);
    }
    let mut x: u64 = 0x9e37_79b9;
    for step in 0..60 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let close = !book.is_empty() && x % 3 == 0;
        if close {
            let i = (x / 3) as usize % book.len();
            let (k, sq) = book.swap_remove(i);
            f.close_guarantee(k, sq, CLOSE_VOID)
                .unwrap_or_else(|e| panic!("step {step} close: {:?}", e.err));
        } else {
            let ag = agencies[(x / 7) as usize % agencies.len()];
            let d = (x >> 8) % 8_000 * BRL;
            let e = (x >> 24) % 4_000 * BRL + 1;
            let args = guarantee_args(ag, d, e);
            // Refusals (caps, free capital) are fine; they must change nothing.
            if f.register(args.clone()).is_ok() {
                book.push((args.k, f.book(&args.k).next_agency_seq - 1));
            }
        }

        let s = f.state();
        let total: u64 = book
            .iter()
            .map(|(k, sq)| f.record(k, *sq).remaining_cover().unwrap())
            .sum();
        assert_eq!(s.remaining_cover_total, total, "step {step}");
        assert_eq!(s.coverage_required, total, "step {step} (c = 1.0)");
        assert_eq!(s.active_guarantees as usize, book.len(), "step {step}");
        f.assert_book_invariant(&keys, step);
    }
}
