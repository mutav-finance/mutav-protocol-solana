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
    s.nav_per_share = 0;
    s.inflow_nav = 0;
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
