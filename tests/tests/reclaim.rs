//! Record reclaim (ADR 0036 §6; plan §3.5, step 2.8): `close_claim_filing`,
//! `close_guarantee_account`, `withdraw_excess_rent`. Permissionless; every
//! lamport goes to `rent_collector` and the caller earns nothing. Every
//! refusal of the shared gate, `LiveFilings`, `FilingNotClosable` around the
//! settle grace, the closed-history root against an off-chain fold of the
//! events, and ten filing closes in one transaction (audit #4 L-3).

use anchor_lang::{prelude::Pubkey, AccountSerialize, Discriminator};
use mutav::{
    constants::*,
    errors::MutavError,
    events::{ClaimFilingFinalized, GuaranteeFinalized, GuaranteeState, RentWithdrawn},
    hashing::{filing_hash, fold_history, state_hash},
    state::{DepositRequest, PendingAdjustment, RedeemRequest},
    ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const T0: i64 = 1_700_000_000;

/// A closed guarantee with one `SETTLED` and one `PAID` filing, reclaim on.
struct Closed {
    f: Fixture,
    k: [u8; 16],
    s: u32,
    settled: Claim,
    paid: Claim,
    collector: Pubkey,
    /// `closed_at + close_delay_secs`.
    delay_end: i64,
}

fn closed_with_filings() -> Closed {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(40_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let (k, s) = g.key();
    let settled = Claim::on(&g, 100 * BRL);
    let paid = Claim::on(&g, 200 * BRL);
    for c in [settled, paid] {
        f.file_claim(c).unwrap();
        f.approve_claim(c).unwrap();
        f.pay_claim(c).unwrap();
    }
    f.settle_payout(settled, [0x5e; 32]).unwrap();
    f.end_and_release(k, s).unwrap();
    let collector = f.enable_reclaim();
    let delay_end = f.record(&k, s).closed_at as i64 + f.config().close_delay_secs;
    Closed {
        f,
        k,
        s,
        settled,
        paid,
        collector,
        delay_end,
    }
}

fn lamports(f: &Fixture, a: &Pubkey) -> u64 {
    f.svm.get_account(a).map_or(0, |x| x.lamports)
}

fn gone(f: &Fixture, a: &Pubkey) -> bool {
    f.svm.get_account(a).is_none_or(|x| x.lamports == 0)
}

/// Sends `ixs` paid and signed by a fresh cranker; returns it with the result.
fn crank(
    f: &mut Fixture,
    ixs: &[anchor_lang::solana_program::instruction::Instruction],
) -> (Keypair, litesvm::types::TransactionResult) {
    let cranker = Keypair::new();
    f.svm.airdrop(&cranker.pubkey(), 1_000_000_000).unwrap();
    let res = send_ixs(&mut f.svm, ixs, &[&cranker]);
    (cranker, res)
}

fn filing_ix(c: &Closed, n: &Claim) -> anchor_lang::solana_program::instruction::Instruction {
    c.f.close_claim_filing_ix(c.k, c.s, &n.notice)
}

// ---------------------------------------------------------------------------
// The shared gate
// ---------------------------------------------------------------------------

#[test]
fn reclaim_ships_off() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    c.f.set_config(vec![ReserveParam::CloseDelaySecs(0)])
        .unwrap();
    let ix = filing_ix(&c, &c.settled);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::ReclaimDisabled);
    let ix = c.f.close_guarantee_account_ix(c.k, c.s);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::ReclaimDisabled);
}

#[test]
fn the_reclaim_bit_disables_it() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    c.f.set_config(vec![ReserveParam::DisabledOps(DISABLED_OP_RECLAIM)])
        .unwrap();
    let ix = filing_ix(&c, &c.settled);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::ReclaimDisabled);
    let ix = c.f.close_guarantee_account_ix(c.k, c.s);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::ReclaimDisabled);
}

#[test]
fn an_unset_rent_collector_refuses_every_reclaim() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    let book = book_pda(&c.f.pdas.config, &c.k);
    c.f.svm.airdrop(&book, 1_000).unwrap();
    let mut p = c.f.protocol();
    p.rent_collector = Pubkey::default();
    c.f.write_protocol(&p);
    for ix in [
        filing_ix(&c, &c.settled),
        c.f.close_guarantee_account_ix(c.k, c.s),
        c.f.withdraw_excess_rent_ix(&book),
    ] {
        assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::RentCollectorNotSet);
    }
}

#[test]
fn a_rent_collector_other_than_the_protocols_is_refused() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    let book = book_pda(&c.f.pdas.config, &c.k);
    c.f.svm.airdrop(&book, 1_000).unwrap();
    let thief = Pubkey::new_unique();
    for (mut ix, at) in [
        (filing_ix(&c, &c.settled), 6),
        (c.f.close_guarantee_account_ix(c.k, c.s), 4),
        (c.f.withdraw_excess_rent_ix(&book), 1),
    ] {
        assert_eq!(ix.accounts[at].pubkey, c.collector);
        ix.accounts[at].pubkey = thief;
        assert_anchor_err(
            crank(&mut c.f, &[ix]).1,
            anchor_lang::error::ErrorCode::ConstraintAddress,
        );
    }
}

#[test]
fn a_guarantee_not_closed_keeps_its_records() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(20_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let (k, s) = g.key();
    let x = Claim::on(&g, 100 * BRL);
    f.file_claim(x).unwrap();
    f.approve_claim(x).unwrap();
    f.pay_claim(x).unwrap();
    f.settle_payout(x, [1; 32]).unwrap();
    f.enable_reclaim();
    set_time(&mut f.svm, T0 + 10 * MAX_CLOSE_DELAY_SECS);
    let ix = f.close_claim_filing_ix(k, s, &x.notice);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::GuaranteeNotClosed);
    let ix = f.close_guarantee_account_ix(k, s);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::GuaranteeNotClosed);
}

#[test]
fn the_close_delay_runs_from_closed_at() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end);
    let ix = filing_ix(&c, &c.settled);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::CloseDelayNotElapsed);
    set_time(&mut c.f.svm, c.delay_end + 1);
    let ix = filing_ix(&c, &c.settled);
    crank(&mut c.f, &[ix]).1.unwrap();

    // Same gate on the account close (filings gone first).
    let mut c = closed_with_filings();
    let x = c.f.claim_filing(&c.paid);
    let mut x2 = x.clone();
    x2.status = CLAIM_SETTLED;
    c.f.write_claim_filing(&c.paid, &x2);
    set_time(&mut c.f.svm, c.delay_end + 1);
    let ixs = [filing_ix(&c, &c.settled), filing_ix(&c, &c.paid)];
    crank(&mut c.f, &ixs).1.unwrap();
    set_time(&mut c.f.svm, c.delay_end);
    let ix = c.f.close_guarantee_account_ix(c.k, c.s);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::CloseDelayNotElapsed);
}

// ---------------------------------------------------------------------------
// close_claim_filing
// ---------------------------------------------------------------------------

#[test]
fn a_paid_filing_waits_for_the_settle_grace() {
    let mut c = closed_with_filings();
    let grace_end = c.delay_end + c.f.config().settle_grace_secs;
    set_time(&mut c.f.svm, grace_end);
    let ix = filing_ix(&c, &c.paid);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::FilingNotClosable);
    // A settled one closes before the grace.
    let ix = filing_ix(&c, &c.settled);
    crank(&mut c.f, &[ix]).1.unwrap();
    set_time(&mut c.f.svm, grace_end + 1);
    let ix = filing_ix(&c, &c.paid);
    crank(&mut c.f, &[ix]).1.unwrap();
    assert_eq!(c.f.record(&c.k, c.s).live_filings, 0);
}

#[test]
fn a_filed_filing_never_closes() {
    let mut c = closed_with_filings();
    let mut x = c.f.claim_filing(&c.paid);
    x.status = CLAIM_FILED;
    c.f.write_claim_filing(&c.paid, &x);
    set_time(&mut c.f.svm, c.delay_end + 10 * MAX_SETTLE_GRACE_SECS);
    let ix = filing_ix(&c, &c.paid);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::FilingNotClosable);
}

#[test]
fn a_filing_closes_to_the_rent_collector_only() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    let x = filing_pda(&c.f.pdas.config, &c.k, c.s, &c.settled.notice);
    let rent = lamports(&c.f, &x);
    let collector = lamports(&c.f, &c.collector);
    let (state, g) = (c.f.state(), c.f.record(&c.k, c.s));
    let ix = filing_ix(&c, &c.settled);
    let (cranker, res) = crank(&mut c.f, &[ix]);
    let meta = res.unwrap();
    println!("close_claim_filing: {} CU", meta.compute_units_consumed);
    assert!(gone(&c.f, &x));
    assert_eq!(lamports(&c.f, &c.collector), collector + rent);
    // The caller pays the fee and earns nothing.
    assert_eq!(lamports(&c.f, &cranker.pubkey()), 1_000_000_000 - meta.fee);
    assert_eq!(c.f.record(&c.k, c.s).live_filings, g.live_filings - 1);
    let after = c.f.state();
    assert_eq!(
        (after.closed_history_count, after.mutation_seq),
        (state.closed_history_count + 1, state.mutation_seq + 1)
    );
    assert_eq!(events::<GuaranteeState>(&meta).len(), 1);
}

#[test]
fn ten_filings_of_one_guarantee_close_in_one_transaction() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(40_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let (k, s) = g.key();
    let claims: Vec<Claim> = (0..10).map(|_| Claim::on(&g, 100 * BRL)).collect();
    for c in &claims {
        f.file_claim(*c).unwrap();
        f.approve_claim(*c).unwrap();
        f.pay_claim(*c).unwrap();
        f.settle_payout(*c, [7; 32]).unwrap();
    }
    f.end_and_release(k, s).unwrap();
    f.enable_reclaim();
    let delay_end = f.record(&k, s).closed_at as i64 + f.config().close_delay_secs;
    set_time(&mut f.svm, delay_end + 1);
    let ixs: Vec<_> = claims
        .iter()
        .map(|c| f.close_claim_filing_ix(k, s, &c.notice))
        .collect();
    let cranker = Keypair::new();
    let size = tx_size(&ixs, &cranker.pubkey(), 1);
    assert!(size <= 1_232, "{size} bytes");
    println!("10 close_claim_filing: {size} bytes");
    f.svm.airdrop(&cranker.pubkey(), 1_000_000_000).unwrap();
    let meta = send_ixs(&mut f.svm, &ixs, &[&cranker]).unwrap();
    println!("10 close_claim_filing: {} CU", meta.compute_units_consumed);
    assert_eq!(events::<ClaimFilingFinalized>(&meta).len(), 10);
    assert_eq!(f.record(&k, s).live_filings, 0);
    let ix = f.close_guarantee_account_ix(k, s);
    crank(&mut f, &[ix]).1.unwrap();
    assert_eq!(f.state().closed_history_count, 11);
}

// ---------------------------------------------------------------------------
// close_guarantee_account
// ---------------------------------------------------------------------------

#[test]
fn a_guarantee_with_live_filings_stays() {
    let mut c = closed_with_filings();
    set_time(&mut c.f.svm, c.delay_end + 1);
    let ix = filing_ix(&c, &c.settled);
    crank(&mut c.f, &[ix]).1.unwrap();
    let ix = c.f.close_guarantee_account_ix(c.k, c.s);
    assert_mutav_err(crank(&mut c.f, &[ix]).1, MutavError::LiveFilings);
}

/// A guarantee with no filing, closed (`VOID`), reclaim on, past the delay.
fn closed_bare() -> (Fixture, [u8; 16], u32, Pubkey) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(20_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let (k, s) = g.key();
    f.close_guarantee(k, s, CLOSE_VOID).unwrap();
    let collector = f.enable_reclaim();
    let t = f.record(&k, s).closed_at as i64 + f.config().close_delay_secs + 1;
    set_time(&mut f.svm, t);
    (f, k, s, collector)
}

#[test]
fn a_pending_adjustment_or_an_extension_keeps_the_account() {
    let (mut f, k, s, _) = closed_bare();
    let good = f.record(&k, s);
    let mut g = good.clone();
    g.flags |= G_FLAG_PENDING_ADJ;
    f.write_record(&k, s, &g);
    let ix = f.close_guarantee_account_ix(k, s);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::AdjustmentPending);
    let mut g = good.clone();
    g.extensions = 1;
    f.write_record(&k, s, &g);
    let ix = f.close_guarantee_account_ix(k, s);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::InvalidParameter);
}

#[test]
fn a_guarantee_closes_to_the_rent_collector_only() {
    let (mut f, k, s, collector) = closed_bare();
    let addr = record_pda(&f.pdas.config, &k, s);
    let (rent, before) = (lamports(&f, &addr), lamports(&f, &collector));
    let book = f.raw(&book_pda(&f.pdas.config, &k));
    let ix = f.close_guarantee_account_ix(k, s);
    let (cranker, res) = crank(&mut f, &[ix]);
    let meta = res.unwrap();
    println!(
        "close_guarantee_account: {} CU",
        meta.compute_units_consumed
    );
    assert!(gone(&f, &addr));
    assert_eq!(lamports(&f, &collector), before + rent);
    assert_eq!(lamports(&f, &cranker.pubkey()), 1_000_000_000 - meta.fee);
    // Not a book writer.
    assert_eq!(f.raw(&book_pda(&f.pdas.config, &k)), book);
    let ev = events::<GuaranteeFinalized>(&meta);
    assert_eq!(ev.len(), 1);
    let st = f.state();
    assert_eq!(
        (ev[0].closed_history_root, ev[0].closed_history_count),
        (st.closed_history_root, st.closed_history_count)
    );
    // The address can never hold a guarantee again: re-registering seq `s`
    // is refused by the book's sequence.
    assert_mutav_err(
        f.register_layout(layout_args(k, s, [BRL, 0, 0, 0])),
        MutavError::AgencySeqMismatch,
    );
}

// ---------------------------------------------------------------------------
// The closed-history root
// ---------------------------------------------------------------------------

#[test]
fn the_history_root_is_an_off_chain_fold_of_the_events() {
    let mut c = closed_with_filings();
    let t = c.delay_end + c.f.config().settle_grace_secs + 1;
    set_time(&mut c.f.svm, t);
    let reserve = c.f.pdas.config;
    let ixs = [
        filing_ix(&c, &c.settled),
        filing_ix(&c, &c.paid),
        c.f.close_guarantee_account_ix(c.k, c.s),
    ];
    let meta = crank(&mut c.f, &ixs).1.unwrap();

    let mut root = [0u8; 32];
    let mut count = 0u64;
    for e in events::<ClaimFilingFinalized>(&meta) {
        let h = filing_hash(
            &reserve,
            &e.agency_key,
            e.agency_seq,
            &e.notice_ref_hash,
            &e.record,
        );
        assert_eq!(h, e.final_state_hash);
        let addr = filing_pda(&reserve, &e.agency_key, e.agency_seq, &e.notice_ref_hash);
        root = fold_history(&root, &addr, &h);
        count += 1;
        assert_eq!(
            (e.closed_history_root, e.closed_history_count),
            (root, count)
        );
    }
    for e in events::<GuaranteeFinalized>(&meta) {
        let h = state_hash(&reserve, &e.agency_key, e.agency_seq, &e.record);
        assert_eq!(h, e.final_state_hash);
        root = fold_history(
            &root,
            &record_pda(&reserve, &e.agency_key, e.agency_seq),
            &h,
        );
        count += 1;
        assert_eq!(
            (e.closed_history_root, e.closed_history_count),
            (root, count)
        );
    }
    let st = c.f.state();
    assert_eq!((st.closed_history_root, st.closed_history_count), (root, 3));
}

// ---------------------------------------------------------------------------
// withdraw_excess_rent
// ---------------------------------------------------------------------------

#[test]
fn excess_rent_of_a_book_goes_to_the_rent_collector() {
    let (mut f, k, _, collector) = closed_bare();
    let book = book_pda(&f.pdas.config, &k);
    let (min, before) = (lamports(&f, &book), lamports(&f, &collector));
    f.svm.airdrop(&book, 12_345).unwrap();
    let ix = f.withdraw_excess_rent_ix(&book);
    let (cranker, res) = crank(&mut f, &[ix]);
    let meta = res.unwrap();
    println!("withdraw_excess_rent: {} CU", meta.compute_units_consumed);
    assert_eq!(lamports(&f, &book), min);
    assert_eq!(lamports(&f, &collector), before + 12_345);
    assert_eq!(lamports(&f, &cranker.pubkey()), 1_000_000_000 - meta.fee);
    let ev = events::<RentWithdrawn>(&meta);
    assert_eq!((ev[0].account, ev[0].amount), (book, 12_345));
    // Nothing left: refused.
    let ix = f.withdraw_excess_rent_ix(&book);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::InvalidParameter);
}

#[test]
fn every_protocol_account_kind_releases_its_excess() {
    let (mut f, k, _, _) = closed_bare();
    let mut f2 = closed_with_filings();
    let live_filing = filing_pda(&f2.f.pdas.config, &f2.k, f2.s, &f2.paid.notice);
    let live_record = record_pda(&f2.f.pdas.config, &f2.k, f2.s);
    for t in [live_filing, live_record] {
        f2.f.svm.airdrop(&t, 1_000).unwrap();
        let ix = f2.f.withdraw_excess_rent_ix(&t);
        crank(&mut f2.f, &[ix]).1.unwrap();
    }
    let receipt = {
        f.inject_shares(1_000 * BRL);
        let (res, invoice) = f.contribute(1_000 * BRL);
        res.unwrap();
        fee_receipt_pda(&f.pdas.config, &invoice)
    };
    f.add_external_slot().unwrap();
    let marker = operator_key_pda(&f.config().operator);
    for t in [
        f.pdas.protocol,
        f.pdas.config,
        f.pdas.state,
        product_pda(1, 1),
        book_pda(&f.pdas.config, &k),
        receipt,
        f.external_pda(),
        marker,
    ] {
        let before = f.svm.get_account(&t).expect("the account");
        f.svm.airdrop(&t, 1_000).unwrap();
        let ix = f.withdraw_excess_rent_ix(&t);
        crank(&mut f, &[ix]).1.unwrap();
        // Only the excess leaves: the account, an operator-key marker
        // included, stays with its rent and its data.
        assert_eq!(f.svm.get_account(&t).expect("still there"), before);
    }
}

/// Plants a program-owned account of type `T` holding more than its rent.
fn plant<T: AccountSerialize + Discriminator>(f: &mut Fixture, data: Vec<u8>) -> Pubkey {
    let addr = Pubkey::new_unique();
    f.svm
        .set_account(
            addr,
            solana_account::Account {
                lamports: 10_000_000_000,
                data,
                owner: mutav::ID,
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();
    addr
}

fn zeroed<T: Discriminator>(len: usize) -> Vec<u8> {
    let mut d = vec![0u8; len];
    d[..8].copy_from_slice(T::DISCRIMINATOR);
    d
}

#[test]
fn rent_owed_to_a_payer_is_not_withdrawn() {
    let (mut f, _, _, _) = closed_bare();
    let targets = [
        plant::<DepositRequest>(&mut f, zeroed::<DepositRequest>(DEPOSIT_REQUEST_SIZE)),
        plant::<RedeemRequest>(&mut f, zeroed::<RedeemRequest>(REDEEM_REQUEST_SIZE)),
        plant::<PendingAdjustment>(&mut f, zeroed::<PendingAdjustment>(PENDING_ADJUSTMENT_SIZE)),
        // Too short to carry a discriminator.
        plant::<PendingAdjustment>(&mut f, vec![1, 2, 3]),
    ];
    for t in targets {
        let ix = f.withdraw_excess_rent_ix(&t);
        assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::InvalidParameter);
    }
    // Not owned by the program (a token account).
    let ix = f.withdraw_excess_rent_ix(&f.pdas.reserve);
    assert_mutav_err(crank(&mut f, &[ix]).1, MutavError::InvalidParameter);
}
