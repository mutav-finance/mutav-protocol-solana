//! ADR 0038, pre-audit gate hardening (layout pass step 2.12).
//!
//! - d8 (#139): a fill skips a remaining account that is not the PDA of the
//!   current seq, so a head cancel plus `advance_queue_head` under the time
//!   lock never reverts a stored batch.
//! - d9 (#144): every context that takes `reserve_config` or `protocol`
//!   checks its seeds, so a forged copy is refused everywhere; a
//!   `shares_for` overflow stops the deposit batch at that request.

use anchor_lang::prelude::{AccountMeta, Pubkey};
use mutav::{constants::*, errors::MutavError};
use mutav_tests::helpers::*;
use proptest::prelude::*;
use solana_signer::Signer;

const T0: i64 = 1_800_000_000;

fn setup(n: usize, brs: u64) -> (Fixture, Allowlist, Vec<Investor>) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    let invs: Vec<Investor> = (0..n).map(|_| f.investor(brs)).collect();
    let keys: Vec<Pubkey> = invs.iter().map(|i| i.pubkey()).collect();
    let list = f.allowlist(&keys);
    (f, list, invs)
}

// ---------------------------------------------------------------------------
// d8: fills skip a mismatched account
// ---------------------------------------------------------------------------

/// The reviewer's `f1` deposit repro: a batch for seqs 0..3 is stored; the
/// head is cancelled and the queue advanced; the stored batch now fills the
/// live requests instead of reverting.
#[test]
fn f1_deposit_batch_survives_a_head_cancel_and_advance() {
    let (mut f, list, inv) = setup(1, 100_000 * BRL);
    let a = &inv[0];
    for _ in 0..3 {
        f.request_deposit(a, &list, 1_000 * BRL).0.unwrap();
    }
    let admin = f.admin.insecure_clone();
    let stored = f.fulfil_deposits_ix(&admin.pubkey(), 3, &[0, 1, 2]);
    f.cancel_deposit(a, 0).unwrap();
    f.advance_queue_head(QUEUE_DEPOSIT, 1, &[0]).unwrap();
    assert_eq!(f.state().deposit_head, 1);
    f.send(stored, &admin)
        .expect("stored batch fills the live seqs");
    assert_eq!(f.deposit_request(1).unwrap().status, DEPOSIT_FULFILLED);
    assert_eq!(f.deposit_request(2).unwrap().status, DEPOSIT_FULFILLED);
    assert_eq!(f.state().deposit_head, 3);
    f.assert_capital_invariants("f1 deposits");
}

/// The redeem side of `f1`.
#[test]
fn f1_redeem_batch_survives_a_head_cancel_and_advance() {
    let (mut f, list, inv) = setup(3, 30_000 * BRL);
    for i in &inv {
        f.deposit(i, &list, 10_000 * BRL);
    }
    let mut seqs = vec![];
    for i in &inv {
        let (r, s) = f.request_redeem(i, &list, 2_000 * BRL);
        r.unwrap();
        seqs.push(s);
    }
    let admin = f.admin.insecure_clone();
    let stored = f.fulfil_redeems_ix(&admin.pubkey(), 3, u64::MAX, &seqs);
    f.cancel_redeem(&inv[0], seqs[0]).unwrap();
    f.advance_queue_head(QUEUE_REDEEM, 1, &[seqs[0]]).unwrap();
    f.send(stored, &admin)
        .expect("stored batch fills the live seqs");
    assert_eq!(f.redeem_request(seqs[1]).unwrap().status, REDEEM_FILLED);
    assert_eq!(f.redeem_request(seqs[2]).unwrap().status, REDEEM_FILLED);
    assert_eq!(f.state().redeem_head, seqs[2] + 1);
    f.assert_capital_invariants("f1 redeems");
}

/// An all-mismatch list fills nothing and changes no state.
#[test]
fn an_all_mismatch_list_fills_nothing() {
    let (mut f, list, inv) = setup(1, 100_000 * BRL);
    f.request_deposit(&inv[0], &list, 1_000 * BRL).0.unwrap();
    let before = f.raw_state_but_events();
    f.fulfil_deposits(1, &[5, 6, 7]).unwrap();
    assert_eq!(f.raw_state_but_events(), before);
    assert_eq!(f.deposit_request(0).unwrap().status, DEPOSIT_PENDING);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

    /// Over random account lists (seqs in and out of order, repeats, foreign
    /// seqs), a deposit fill never fills a seq out of order or twice: the
    /// filled seqs are exactly `head..new_head` minus the dead ones.
    #[test]
    fn fills_never_go_out_of_order(lists in prop::collection::vec(prop::collection::vec(0u64..8, 0..8), 1..5)) {
        let (mut f, list, inv) = setup(1, 100_000 * BRL);
        for _ in 0..6 {
            f.request_deposit(&inv[0], &list, 1_000 * BRL).0.unwrap();
        }
        let mut filled: Vec<u64> = vec![];
        for seqs in lists {
            let head = f.state().deposit_head;
            let r = f.fulfil_deposits(MAX_FULFIL_BATCH, &seqs);
            let new_head = f.state().deposit_head;
            if r.is_err() {
                prop_assert_eq!(new_head, head);
                continue;
            }
            // The head moved over a contiguous run that the list named in order.
            let mut expect = head;
            for s in &seqs {
                if *s == expect && expect < new_head {
                    expect += 1;
                }
            }
            prop_assert_eq!(expect, new_head);
            for s in head..new_head {
                prop_assert!(!filled.contains(&s), "seq {} filled twice", s);
                prop_assert_eq!(f.deposit_request(s).unwrap().status, DEPOSIT_FULFILLED);
                filled.push(s);
            }
            for s in new_head..6 {
                prop_assert_eq!(f.deposit_request(s).unwrap().status, DEPOSIT_PENDING);
            }
        }
        f.assert_capital_invariants("random lists");
    }
}

// ---------------------------------------------------------------------------
// d9: seeds on every config, and the overflow stop
// ---------------------------------------------------------------------------

const ROLE_IXS: [&str; 5] = [
    "propose_role",
    "accept_role",
    "propose_admin",
    "accept_admin",
    "set_guardians",
];

/// A program-owned copy of `of` at a fresh address: what a forged config
/// would look like if one could ever be created.
fn forge(f: &mut Fixture, of: &Pubkey) -> Pubkey {
    let acc = f.svm.get_account(of).expect("account");
    let key = Pubkey::new_unique();
    f.svm.set_account(key, acc).expect("forge");
    key
}

/// Every instruction of `pilot_instructions`, with its `reserve_config` (or
/// `protocol`) replaced by a forged copy, is refused with `ConstraintSeeds`;
/// the original then runs, so the list's order still holds.
#[test]
fn a_forged_config_is_refused_in_every_context() {
    let mut f = Fixture::new();
    let (config, protocol) = (f.pdas.config, f.pdas.protocol);
    let forged_reserve = forge(&mut f, &config);
    let forged_protocol = forge(&mut f, &protocol);
    let mut checked = (0, 0);
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        for (real, fake, n) in [
            (config, forged_reserve, &mut checked.0),
            (protocol, forged_protocol, &mut checked.1),
        ] {
            if !ix.accounts.iter().any(|m| m.pubkey == real) {
                continue;
            }
            let mut bad = ix.clone();
            for m in bad.accounts.iter_mut().filter(|m| m.pubkey == real) {
                *m = AccountMeta {
                    pubkey: fake,
                    ..m.clone()
                };
            }
            let res = f.send(bad, &signer);
            let err = format!("{:?}", res.as_ref().err().map(|e| &e.err));
            // The role instructions take every reserve config as remaining
            // accounts (2.11c) and check each PDA by hand.
            let code = if ROLE_IXS.contains(&name) && real == config {
                MutavError::InvalidParameter as u32 + 6000
            } else {
                anchor_lang::error::ErrorCode::ConstraintSeeds as u32
            };
            assert!(
                err.contains(&format!("Custom({code})")),
                "{name}: forged {} not refused by seeds: {err}",
                if real == config {
                    "reserve_config"
                } else {
                    "protocol"
                }
            );
            *n += 1;
        }
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
    }
    // Every reserve-scoped and protocol-scoped instruction in the list.
    assert!(checked.0 >= 30 && checked.1 >= 20, "{checked:?}");
}

/// The IDL: every `reserve_config` and `protocol` account of every
/// instruction carries a PDA constraint (or is being created at one).
#[test]
fn every_config_account_in_the_idl_is_a_pda() {
    let idl: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/idl/mutav.json"),
        )
        .expect("run `anchor build` first"),
    )
    .unwrap();
    let mut n = 0;
    for ix in idl["instructions"].as_array().unwrap() {
        for a in ix["accounts"].as_array().unwrap() {
            let name = a["name"].as_str().unwrap();
            if name == "reserve_config" || name == "protocol" {
                assert!(a.get("pda").is_some(), "{}.{name} has no seeds", ix["name"]);
                n += 1;
            }
        }
    }
    assert!(n > 60, "{n}");
}

/// The near-zero-NAV repro of #144: a deposit whose `shares_for` does not
/// fit `u64` stops the batch at that request; the requests before it fill.
#[test]
fn a_shares_for_overflow_stops_the_batch() {
    let (mut f, list, inv) = setup(2, 100_000 * BRL);
    f.request_deposit(&inv[0], &list, 1_000 * BRL).0.unwrap();
    f.request_deposit(&inv[1], &list, 30_000 * BRL).0.unwrap();
    // NAV at the published floor (10⁻⁹ BRS per share, not underwater): seq 0
    // still converts; seq 1 would mint more than `u64::MAX` shares.
    let mut s = f.state();
    let shares = BRL * NAV_SCALE;
    s.shares_outstanding = shares;
    s.brs_balance = BRL;
    f.write_state(&s);
    let assets_ok = 1_000 * BRL;
    assert!(
        mutav::math::shares_for(assets_ok, shares, BRL).is_ok()
            && mutav::math::shares_for(30_000 * BRL, shares, BRL).is_err()
    );
    // The guard would halt on such a move; this test is about the overflow.
    let mut s = f.state();
    s.nav_guard_baseline = 0;
    f.write_state(&s);
    let mut c = f.config();
    c.caps.max_tvl = u64::MAX;
    f.write_config(&c);
    f.fulfil_deposits(2, &[0, 1])
        .expect("fills seq 0, stops at seq 1");
    assert_eq!(f.deposit_request(0).unwrap().status, DEPOSIT_FULFILLED);
    assert_eq!(f.deposit_request(1).unwrap().status, DEPOSIT_PENDING);
    assert_eq!(f.state().deposit_head, 1);
    // Alone at the head, it fails with the reason.
    assert_mutav_err(f.fulfil_deposits(1, &[1]), MutavError::MathOverflow);
}

// ---------------------------------------------------------------------------
// d1: locked minimum shares (#141, #142)
// ---------------------------------------------------------------------------

/// The reviewer's `n1a` repro: one base unit of investor shares left. With
/// the locked shares the dust holder takes at most `1 / (L + 1)` of a fee.
#[test]
fn n1a_a_dust_holder_takes_at_most_its_share_of_a_fee() {
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    let a = &inv[0];
    f.deposit(a, &list, 2_000 * BRL);
    let (r, seq) = f.request_redeem(a, &list, 2_000 * BRL - 1);
    r.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    let s = f.state();
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES + 1);
    let fee = 1_000 * BRL;
    f.contribute(fee)
        .0
        .expect("a holder beyond the lock: fees taken");
    let s = f.state();
    let net = 800 * BRL;
    let dust = mutav::math::assets_for(1, s.shares_outstanding, s.brs_balance).unwrap();
    // Its par unit plus at most 1/(L+1) of the net fee (rounded down).
    assert!(dust <= 1 + net / (LOCKED_MIN_SHARES + 1), "{dust}");
}

/// The reviewer's `n1b` repro: net assets far above R$18,446 per share unit
/// no longer overflow `nav_per_share`; with the lock it overflows only above
/// about R$184 billion, and then `refresh` publishes a saturated NAV.
#[test]
fn n1b_refresh_never_overflows_and_saturates() {
    let mut f = Fixture::new();
    let mut s = f.state();
    s.brs_balance = 1_000_000 * BRL; // R$1M over the locked shares only
    f.write_state(&s);
    f.refresh().expect("no MathOverflow");
    assert_eq!(
        f.state().nav_per_share,
        mutav::coverage::nav_per_share(1_000_000 * BRL, LOCKED_MIN_SHARES).unwrap()
    );
    // Past u64 per share: saturated, never an error.
    let mut s = f.state();
    s.brs_balance = u64::MAX / 2;
    f.write_state(&s);
    f.refresh().expect("saturated NAV");
    assert_eq!(f.state().nav_per_share, u64::MAX);
}

/// #142 cannot be built: no instruction takes the supply below the lock, so
/// "an empty supply with unfunded provisions" never exists. Every holder
/// leaves; the locked shares stay, owned by their own PDA.
#[test]
fn issue_142_an_empty_supply_is_unbuildable() {
    let (mut f, list, inv) = setup(2, 10_000 * BRL);
    for i in &inv {
        f.deposit(i, &list, 5_000 * BRL);
    }
    for i in &inv {
        let (r, seq) = f.request_redeem(i, &list, 5_000 * BRL);
        r.unwrap();
        f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    }
    let s = f.state();
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES);
    assert_eq!(f.balance(&f.pdas.locked_shares), LOCKED_MIN_SHARES);
    let locked = f.svm.get_account(&f.pdas.locked_shares).unwrap();
    assert_eq!(
        &locked.data[32..64],
        f.pdas.locked_shares.as_ref(),
        "self-owned"
    );
}

/// The `"locked_shares"` seed appears only in `init_reserve` (and its
/// constant): no other instruction can address the account.
#[test]
fn the_locked_shares_seed_is_used_only_by_init_reserve() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../programs/mutav/src");
    let mut users = vec![];
    let mut stack = vec![src.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if std::fs::read_to_string(&p)
                .unwrap()
                .contains("LOCKED_SHARES_SEED")
            {
                users.push(p.strip_prefix(&src).unwrap().display().to_string());
            }
        }
    }
    users.sort();
    assert_eq!(users, ["constants.rs", "instructions/admin/init.rs"]);
}

#[derive(Debug, Clone)]
enum CapOp {
    Deposit(u8, u64),
    Redeem(u8, u8),
    Fee(u64),
    Claim(u64),
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, failure_persistence: None, ..ProptestConfig::default() })]

    /// Over random deposits, redemptions (full ones included), fees and claim
    /// payments, `shares_outstanding >= LOCKED_MIN_SHARES` and the locked
    /// account keeps exactly the lock (ADR 0038 d1).
    #[test]
    fn the_supply_never_falls_below_the_lock(ops in prop::collection::vec(prop_oneof![
        (0u8..2, 1_000u64..5_000).prop_map(|(i, a)| CapOp::Deposit(i, a)),
        (0u8..2, 1u8..=100).prop_map(|(i, p)| CapOp::Redeem(i, p)),
        (1u64..500).prop_map(CapOp::Fee),
        (1u64..300).prop_map(CapOp::Claim),
    ], 1..12)) {
        let (mut f, list, inv) = setup(2, 100_000 * BRL);
        let mut s = f.state();
        // The guard is not under test here.
        let mut c = f.config();
        c.caps.max_nav_move_bps = 10_000;
        f.write_config(&c);
        s.nav_guard_baseline = 0;
        f.write_state(&s);
        f.fund_reserve(20_000 * BRL);
        let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
        for op in ops {
            match op {
                CapOp::Deposit(i, a) => {
                    let _ = f.request_deposit(&inv[i as usize], &list, a * BRL);
                    let head = f.state().deposit_head;
                    let next = f.state().next_deposit_seq;
                    let seqs: Vec<u64> = (head..next).take(8).collect();
                    let _ = f.fulfil_deposits(seqs.len().max(1) as u8, &seqs);
                    for sq in seqs {
                        let _ = f.claim_shares(&inv[i as usize], sq);
                        let _ = f.claim_shares(&inv[1 - i as usize], sq);
                    }
                }
                CapOp::Redeem(i, pct) => {
                    let held = f.balance(&inv[i as usize].shares);
                    let n = held * pct as u64 / 100;
                    if n > 0 {
                        let (r, seq) = f.request_redeem(&inv[i as usize], &list, n);
                        if r.is_ok() {
                            let _ = f.fulfil_redeems(1, u64::MAX, &[seq]);
                        }
                    }
                }
                CapOp::Fee(a) => {
                    let _ = f.contribute(a * BRL);
                }
                CapOp::Claim(a) => {
                    let c = Claim::on(&g, a * BRL);
                    if f.file_claim(c).is_ok() {
                        let _ = f.approve_claim(c);
                        let _ = f.pay_claim(c);
                    }
                }
            }
            prop_assert!(f.state().shares_outstanding >= LOCKED_MIN_SHARES);
            prop_assert_eq!(f.balance(&f.pdas.locked_shares), LOCKED_MIN_SHARES);
        }
    }
}

// ---------------------------------------------------------------------------
// d4: the NAV-guard baseline (#140)
// ---------------------------------------------------------------------------

/// 30,000 at NAV 1.0 with a 20,000 guarantee and the test bound of 1%.
fn guarded() -> (Fixture, GuaranteeArgs) {
    let (mut f, list, inv) = setup(1, 40_000 * BRL);
    f.deposit(&inv[0], &list, 30_000 * BRL - LOCKED_MIN_SHARES);
    let g = f.registered(guarantee_args(unique_hash(), 20_000 * BRL, 0));
    set_time(&mut f.svm, T0 + 61 * 86_400);
    (f, g)
}

/// The reviewer's split-filings repro: `[file_claim(100), refresh] × 4` in
/// one transaction moves NAV by 1.33% and now halts, because `refresh`
/// never moves the baseline.
#[test]
fn split_filings_in_one_transaction_halt() {
    let (mut f, g) = guarded();
    let op = f.operator.insecure_clone();
    let mut ixs = vec![];
    for _ in 0..4 {
        ixs.push(f.file_claim_ix(&op.pubkey(), Claim::on(&g, 100 * BRL)));
        ixs.push(f.refresh_ix());
    }
    let payer = f.payer.insecure_clone();
    send_ixs(&mut f.svm, &ixs, &[&payer, &op]).expect("split filings");
    assert!(
        f.state().fulfil_halted,
        "the walk is measured from the baseline"
    );
    assert_eq!(f.state().nav_guard_baseline, NAV_SCALE);
}

/// The control: one filing of the same total halts too.
#[test]
fn one_filing_of_the_same_size_halts() {
    let (mut f, g) = guarded();
    f.file_claim(Claim::on(&g, 400 * BRL)).unwrap();
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
}

/// A long run of fees and refreshes with no fill never halts: the inflows
/// are netted from the last re-anchor.
#[test]
fn a_long_run_of_fees_without_fills_does_not_halt() {
    let (mut f, _) = guarded();
    for _ in 0..10 {
        f.contribute(500 * BRL).0.unwrap();
        f.refresh().unwrap();
    }
    let s = f.state();
    assert!(!s.fulfil_halted);
    assert!(s.nav_per_share > NAV_SCALE + 100_000_000);
    assert_eq!(s.nav_guard_baseline, NAV_SCALE);
}
