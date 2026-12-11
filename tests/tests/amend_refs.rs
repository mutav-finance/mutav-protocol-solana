//! `amend_refs` (ADR 0036 decision 15c; plan step 2.10): the operator
//! replaces a guarantee's `refs_root` with no cover or money effect. Stale
//! roots, closed guarantees, other signers, unknown reasons and a pending
//! cover adjustment are refused with nothing written.

use anchor_lang::AnchorSerialize;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{GuaranteeState, RefsAmended},
    AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const T0: i64 = 1_700_000_000;

fn setup() -> (Fixture, [u8; 16], u32) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(40_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 2_000 * BRL));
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

#[test]
fn amend_replaces_the_root_and_nothing_else() {
    let (mut f, k, s) = setup();
    let (g0, state0) = (f.record(&k, s), f.state());
    let rec = record_pda(&f.pdas.config, &k, s);
    let raw0 = f.raw(&rec);
    let book0 = f.raw(&book_pda(&f.pdas.config, &k));
    let new_root = unique_hash();
    let meta = f
        .amend_refs(k, s, new_root, AMEND_BENEFICIARY_CHANGE)
        .unwrap();

    // The record: only `refs_root` moved.
    assert_eq!(f.record(&k, s).refs_root, new_root);
    let mut raw = f.raw(&rec);
    raw[125..157].copy_from_slice(&g0.refs_root);
    assert_eq!(raw, raw0);
    // Not a book writer; the state moves only its sequence counters.
    assert_eq!(f.raw(&book_pda(&f.pdas.config, &k)), book0);
    let mut state = f.state();
    assert_eq!(state.mutation_seq, state0.mutation_seq + 1);
    assert_eq!(state.event_seq, state0.event_seq + 2);
    (state.mutation_seq, state.event_seq, state.event_hash) =
        (state0.mutation_seq, state0.event_seq, state0.event_hash);
    let bytes = |x: &mutav::state::VaultState| {
        let mut v = Vec::new();
        x.serialize(&mut v).unwrap();
        v
    };
    assert_eq!(bytes(&state), bytes(&state0));

    // `RefsAmended` then `GuaranteeState`, one `event_seq` each.
    let ev = events::<RefsAmended>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].reserve,
            ev[0].agency_key,
            ev[0].agency_seq,
            ev[0].old_refs_root,
            ev[0].new_refs_root,
            ev[0].reason
        ),
        (
            f.pdas.config,
            k,
            s,
            g0.refs_root,
            new_root,
            AMEND_BENEFICIARY_CHANGE
        )
    );
    let st = events::<GuaranteeState>(&meta);
    assert_eq!(st.len(), 1);
    assert_eq!(ev[0].event_seq, state0.event_seq + 1);
    assert_eq!(st[0].event_seq, ev[0].event_seq + 1);
    assert_eq!(st[0].event_seq, f.state().event_seq);
    assert_eq!(st[0].mutation_seq, f.state().mutation_seq);
    assert_eq!(
        &st[0].record[117..149],
        &new_root,
        "refs_root in the record"
    );
}

#[test]
fn a_stale_root_is_refused_so_two_amendments_cannot_race() {
    let (mut f, k, s) = setup();
    let root0 = f.record(&k, s).refs_root;
    let op = f.operator.insecure_clone();
    // Two amendments built against the same root: the first lands.
    let a = f.amend_refs_ix(&op.pubkey(), k, s, root0, unique_hash(), AMEND_ADDENDUM);
    let b = f.amend_refs_ix(&op.pubkey(), k, s, root0, unique_hash(), AMEND_CORRECTION);
    f.send(a, &op).unwrap();
    let before = snap(&f, &k, s);
    assert_mutav_err(f.send(b, &op), MutavError::RefsRootMismatch);
    // Any other expected root, including zero.
    for expected in [[0u8; 32], unique_hash()] {
        let ix = f.amend_refs_ix(&op.pubkey(), k, s, expected, unique_hash(), AMEND_OTHER);
        assert_mutav_err(f.send(ix, &op), MutavError::RefsRootMismatch);
    }
    assert_eq!(snap(&f, &k, s), before);
}

#[test]
fn only_the_operator_amends() {
    let (mut f, k, s) = setup();
    let root = f.record(&k, s).refs_root;
    let before = snap(&f, &k, s);
    for key in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let ix = f.amend_refs_ix(&key.pubkey(), k, s, root, unique_hash(), AMEND_ADDENDUM);
        assert_mutav_err(f.send(ix, &key), MutavError::Unauthorized);
    }
    assert_eq!(snap(&f, &k, s), before);
}

#[test]
fn reasons_are_one_to_four() {
    let (mut f, k, s) = setup();
    let before = snap(&f, &k, s);
    for reason in [0u8, AMEND_OTHER + 1, u8::MAX] {
        assert_mutav_err(
            f.amend_refs(k, s, unique_hash(), reason),
            MutavError::InvalidParameter,
        );
    }
    assert_eq!(snap(&f, &k, s), before);
    for reason in AMEND_ADDENDUM..=AMEND_OTHER {
        f.amend_refs(k, s, unique_hash(), reason)
            .unwrap_or_else(|e| panic!("reason {reason}: {:?}", e.err));
    }
}

#[test]
fn a_closed_guarantee_is_refused_every_other_status_amends() {
    let (mut f, k, s) = setup();
    f.close_guarantee(k, s, CLOSE_VOID).unwrap();
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.amend_refs(k, s, unique_hash(), AMEND_ADDENDUM),
        MutavError::InvalidGuaranteeStatus,
    );
    assert_eq!(snap(&f, &k, s), before);

    for status in [GUARANTEE_ENDING, GUARANTEE_ENDED, GUARANTEE_EXHAUSTED] {
        let (mut f, k, s) = setup();
        let mut g = f.record(&k, s);
        g.status = status;
        f.write_record(&k, s, &g);
        f.amend_refs(k, s, unique_hash(), AMEND_CORRECTION)
            .unwrap_or_else(|e| panic!("status {status}: {:?}", e.err));
    }
}

#[test]
fn a_pending_cover_adjustment_is_refused() {
    // Its finalize would overwrite the amended root with the proposed one.
    let (mut f, k, s) = setup();
    f.set_config(vec![
        ReserveParam::MaxCoverAdjustBps(450),
        ReserveParam::MaxCoverAdjustUntil(T0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    f.adjust_cover(AdjustCoverArgs {
        agency_key: k,
        agency_seq: s,
        covers: [10_000 * BRL + 1, 2_000 * BRL, 0, 0],
        refs_root: unique_hash(),
    })
    .unwrap();
    let before = snap(&f, &k, s);
    assert_mutav_err(
        f.amend_refs(k, s, unique_hash(), AMEND_ADDENDUM),
        MutavError::AdjustmentPending,
    );
    assert_eq!(snap(&f, &k, s), before);
    let op = f.operator.insecure_clone();
    f.send(f.cancel_cover_adjustment_ix(&op.pubkey(), k, s), &op)
        .unwrap();
    f.amend_refs(k, s, unique_hash(), AMEND_ADDENDUM)
        .expect("after the cancel");
}

#[test]
fn amend_runs_while_paused() {
    // No exposure added: not paused, like `record_liability_end`.
    let (mut f, k, s) = setup();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.amend_refs(k, s, unique_hash(), AMEND_ADDENDUM)
        .expect("paused");
}
