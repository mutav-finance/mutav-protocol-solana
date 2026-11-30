//! SPIKE (throwaway): `AgencyBook` compute units and transaction size.
//! Run on the same code before and after the book lands.
//!
//! ```text
//! cargo test -p mutav-tests --test agency_book -- --nocapture
//! ```

use anchor_lang::error::ErrorCode;
use mutav::{constants::*, errors::MutavError, events::GuaranteeRegistered};
use mutav_tests::helpers::*;
use solana_signer::Signer;

const SAMPLES: usize = 12;

fn range(v: &[u64]) -> (u64, u64) {
    (*v.iter().min().unwrap(), *v.iter().max().unwrap())
}

fn tx_size(f: &Fixture, ix: anchor_lang::solana_program::instruction::Instruction) -> usize {
    // payer + operator signatures (1 B count + 64 B each) + the legacy message.
    let msg = solana_message::Message::new(&[ix], Some(&f.payer.pubkey()));
    1 + 2 * 64 + msg.serialize().len()
}

#[test]
fn spike_cu_register_and_close() {
    let (mut reg, mut reg2, mut close) = (vec![], vec![], vec![]);
    let (mut reg_sz, mut close_sz) = (0, 0);
    for _ in 0..SAMPLES {
        let mut f = Fixture::new();
        f.fund_reserve(100_000 * BRL);
        let ag = unique_hash();
        let a = guarantee_args(ag, 10_000 * BRL, 5_000 * BRL);
        reg.push(f.register(a.clone()).expect("register").compute_units_consumed);
        let b = guarantee_args(ag, 10_000 * BRL, 5_000 * BRL);
        reg2.push(f.register(b.clone()).expect("register 2").compute_units_consumed);
        close.push(f.close_guarantee(a.id).expect("close").compute_units_consumed);
        let op = f.operator.pubkey();
        reg_sz = tx_size(&f, f.register_guarantee_ix(&op, guarantee_args(ag, BRL, 0)));
        close_sz = tx_size(&f, f.close_guarantee_ix(&op, b.id));
    }
    let mut open = vec![];
    for _ in 0..SAMPLES {
        let mut f = Fixture::new();
        open.push(f.open_agency_book(&unique_hash()).expect("open").compute_units_consumed);
    }
    println!("open_agency_book CU {:?}", range(&open));
    println!("register_guarantee (1st of agency) CU {:?}", range(&reg));
    println!("register_guarantee (2nd of agency) CU {:?}", range(&reg2));
    println!("close_guarantee CU {:?}", range(&close));
    println!("tx bytes: register {reg_sz}, close {close_sz}");
}

// ---------------------------------------------------------------------------
// Σ books = VaultState, under random register / close across agencies
// ---------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn run(seed: u64, steps: usize) {
    let mut f = Fixture::new();
    f.fund_reserve(2_000_000 * BRL);
    let agencies: Vec<[u8; 32]> = (0..5).map(|_| unique_hash()).collect();
    let mut live: Vec<[u8; 32]> = vec![]; // ids
    let mut issued = vec![0u64; agencies.len()]; // successful registrations per agency
    let mut r = Rng(seed);
    let (mut regs, mut closes) = (0, 0);
    for step in 0..steps {
        let x = r.next();
        if !live.is_empty() && x % 5 == 0 {
            let id = live.swap_remove((x / 5) as usize % live.len());
            f.close_guarantee(id)
                .unwrap_or_else(|e| panic!("seed {seed} step {step} close: {:?}", e.err));
            closes += 1;
        } else {
            let a = (x / 7) as usize % agencies.len();
            let d = (x >> 8) % 40_000 * BRL;
            let e = (x >> 24) % 20_000 * BRL + 1;
            let args = guarantee_args(agencies[a], d, e);
            // Refusals (cap, free capital) must change nothing.
            if f.register(args.clone()).is_ok() {
                live.push(args.id);
                issued[a] += 1;
                regs += 1;
            }
        }

        let s = f.state();
        let books: Vec<_> = agencies.iter().filter_map(|ag| f.book(ag)).collect();
        let sum: u64 = books.iter().map(|b| b.remaining_cover_sum).sum();
        let count: u64 = books.iter().map(|b| b.guarantee_count as u64).sum();
        let ctx = format!("seed {seed} step {step}");
        assert_eq!(sum, s.remaining_cover_total, "{ctx}: Σ cover");
        assert_eq!(count, s.active_guarantees as u64, "{ctx}: Σ count");
        for (i, ag) in agencies.iter().enumerate() {
            let Some(b) = f.book(ag) else { continue };
            assert_eq!(b.next_agency_seq, issued[i], "{ctx}: seq of agency {i}");
            // Per agency: the book equals its own active records.
            let mine: Vec<_> = live
                .iter()
                .map(|id| f.guarantee(id))
                .filter(|g| g.agency_id == *ag)
                .collect();
            assert_eq!(b.guarantee_count as usize, mine.len(), "{ctx}: count {i}");
            let cover: u64 = mine.iter().map(remaining_cover).sum();
            assert_eq!(b.remaining_cover_sum, cover, "{ctx}: cover {i}");
        }
    }
    println!("seed {seed}: {regs} registered, {closes} closed, {} live", live.len());
    assert!(regs > 10 && closes > 5);
}

#[test]
fn spike_sum_of_books_equals_vault_state() {
    for seed in [0x9e37_79b9, 1, 0xdead_beef, 42, 7_777, 123_456_789, 0x5eed, 31_337] {
        run(seed, 120);
    }
}

// ---------------------------------------------------------------------------
// Binding: another agency's book is refused
// ---------------------------------------------------------------------------

fn two_agencies() -> (Fixture, [u8; 32], [u8; 32], [u8; 32]) {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    let (a, b) = (unique_hash(), unique_hash());
    let ga = guarantee_args(a, 10_000 * BRL, 0);
    f.register(ga.clone()).unwrap();
    f.register(guarantee_args(b, 10_000 * BRL, 0)).unwrap();
    (f, a, b, ga.id)
}

#[test]
fn spike_close_with_another_agencys_book_is_refused() {
    let (mut f, a, b, id) = two_agencies();
    let op = f.operator.insecure_clone();
    let (ba, bb) = (f.book(&a).unwrap(), f.book(&b).unwrap());
    let wrong = book_pda(&f.pdas.config, &b);
    let ix = f.close_guarantee_book_ix(&op.pubkey(), id, CLOSE_RELEASED, wrong);
    assert_anchor_err(f.send(ix, &op), ErrorCode::ConstraintSeeds);
    // Nothing moved.
    assert_eq!(f.book(&a).unwrap().remaining_cover_sum, ba.remaining_cover_sum);
    assert_eq!(f.book(&b).unwrap().remaining_cover_sum, bb.remaining_cover_sum);
    assert_eq!(f.guarantee(&id).status, GUARANTEE_ACTIVE);
    // A random account at the book slot fails too (not a book PDA).
    let ix = f.close_guarantee_book_ix(&op.pubkey(), id, CLOSE_RELEASED, f.pdas.state);
    assert!(f.send(ix, &op).is_err());
    f.close_guarantee(id).expect("the right book closes it");
}

#[test]
fn spike_register_with_another_agencys_book_is_refused() {
    let (mut f, _a, b, _) = two_agencies();
    let op = f.operator.insecure_clone();
    // The ix names agency `c` but passes agency `b`'s book.
    let args = guarantee_args(unique_hash(), BRL, 0);
    let mut ix = f.register_guarantee_seq_ix(&op.pubkey(), args, 1);
    let wrong = book_pda(&f.pdas.config, &b);
    ix.accounts[4].pubkey = wrong; // operator, config, state, guarantee, book
    assert_anchor_err(f.send(ix, &op), ErrorCode::ConstraintSeeds);
    assert_eq!(f.book(&b).unwrap().next_agency_seq, 1);
}

#[test]
fn spike_register_needs_an_open_book() {
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let op = f.operator.insecure_clone();
    let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(unique_hash(), BRL, 0), 0);
    assert_anchor_err(f.send(ix, &op), ErrorCode::AccountNotInitialized);
}

#[test]
fn spike_seq_must_be_the_books_next() {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    let ag = unique_hash();
    let op = f.operator.insecure_clone();
    let meta = f.register(guarantee_args(ag, BRL, 0)).unwrap(); // seq 0
    assert_eq!(events::<GuaranteeRegistered>(&meta)[0].agency_seq, 0);
    for bad in [0u64, 2, u64::MAX] {
        let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(ag, BRL, 0), bad);
        assert_mutav_err(f.send(ix, &op), MutavError::AgencySeqMismatch);
    }
    let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(ag, BRL, 0), 1);
    f.send(ix, &op).expect("seq 1");
    assert_eq!(f.book(&ag).unwrap().next_agency_seq, 2);
}

#[test]
fn spike_open_twice_fails_and_needs_the_operator() {
    let mut f = Fixture::new();
    let ag = unique_hash();
    f.open_agency_book(&ag).unwrap();
    assert_already_in_use(f.open_agency_book(&ag));
    let k = f.admin.insecure_clone();
    let ix = f.open_agency_book_ix(&k.pubkey(), &unique_hash());
    assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
}
