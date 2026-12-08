//! Event sequence and running event hash (ADR 0036 decision 14; plan step
//! 2.9a). Every reserve event carries `VaultState.event_seq` after `+= 1`,
//! in emission order, and folds into `event_hash`; every protocol event
//! carries `ProtocolConfig.config_seq`. A mixed run over every instruction
//! family checks, per step, that `event_seq` moves by exactly the number of
//! reserve events, and that an off-chain fold of the whole run's events
//! equals `VaultState.event_hash`.

use anchor_lang::{prelude::Pubkey, Discriminator};
use mutav::{
    constants::*, events::RentWithdrawn, hashing::fold_event, AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_signer::Signer;

const T0: i64 = 1_700_000_000;

/// The first field of every sequenced event: the reserve or the protocol
/// (or the product, for product events), then the sequence (bytes 48..56 of
/// the event data: tag 8, discriminator 8, key 32).
fn key_of(data: &[u8]) -> Pubkey {
    Pubkey::try_from(&data[16..48]).unwrap()
}

fn seq_of(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[48..56].try_into().unwrap())
}

fn is_reserve_event(data: &[u8], reserve: &Pubkey) -> bool {
    &data[8..16] != RentWithdrawn::DISCRIMINATOR && key_of(data) == *reserve
}

fn is_protocol_event(data: &[u8], f: &Fixture) -> bool {
    use mutav::events::{ProductCreated, ProductStatusChanged};
    let disc = &data[8..16];
    key_of(data) == f.pdas.protocol
        || disc == ProductCreated::DISCRIMINATOR
        || disc == ProductStatusChanged::DISCRIMINATOR
}

/// Runs `act` as one step and checks that `VaultState.event_seq` and
/// `ProtocolConfig.config_seq` moved by exactly the number of reserve and
/// protocol events it emitted, each carrying its own number.
fn step<R>(f: &mut Fixture, name: &str, act: impl FnOnce(&mut Fixture) -> R) -> R {
    let (seq0, cseq0, n0) = (
        f.state().event_seq,
        f.protocol().config_seq,
        recorded_events().len(),
    );
    let out = act(f);
    let new = recorded_events()[n0..].to_vec();
    let reserve: Vec<_> = new
        .iter()
        .filter(|d| is_reserve_event(d, &f.pdas.config))
        .collect();
    let protocol: Vec<_> = new.iter().filter(|d| is_protocol_event(d, f)).collect();
    assert_eq!(
        f.state().event_seq - seq0,
        reserve.len() as u64,
        "{name}: event_seq moves by its reserve event count"
    );
    for (i, d) in reserve.iter().enumerate() {
        assert_eq!(seq_of(d), seq0 + 1 + i as u64, "{name}: event {i}");
    }
    assert_eq!(
        f.protocol().config_seq - cseq0,
        protocol.len() as u64,
        "{name}: config_seq moves by its protocol event count"
    );
    for (i, d) in protocol.iter().enumerate() {
        assert_eq!(
            seq_of(d),
            cseq0 + 1 + i as u64,
            "{name}: protocol event {i}"
        );
    }
    out
}

/// The mixed run: init, the pilot instruction list (book, income, capital,
/// queue heads), then register, cover adjustment (cancelled, then
/// finalized), claims (file, approve, pay, settle, late settlement), fees,
/// refresh, liability end and close, reclaim, products, and last the pilot
/// list's admin tail (config, roles, destinations, pause).
fn mixed_run() -> Fixture {
    record_events();
    let mut f = step_new();
    set_time(&mut f.svm, T0);
    // The pilot list is built for a fresh reserve; its admin tail (role
    // handovers, revocations) runs last, so the operator and admin stay.
    let mut pilot = f.pilot_instructions();
    let admin_at = pilot
        .iter()
        .position(|(name, _, _)| *name == "set_reserve_config")
        .expect("admin list");
    let admin_tail = pilot.split_off(admin_at);
    for (name, ix, signer) in pilot {
        step(&mut f, name, |f| {
            f.pilot_ready(name);
            f.send(ix, &signer)
                .unwrap_or_else(|e| panic!("{name}: {:?}", e.err))
        });
    }
    f.fund_reserve(40_000 * BRL);
    let g = step(&mut f, "register", |f| {
        f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0))
    });
    let (k, s) = g.key();

    step(&mut f, "set_reserve_config", |f| {
        f.set_config(vec![
            ReserveParam::MaxCoverAdjustBps(450),
            ReserveParam::MaxCoverAdjustUntil(T0 + MAX_COVER_ADJUST_VALIDITY_SECS),
        ])
        .unwrap()
    });
    let adjust = |f: &mut Fixture| {
        f.adjust_cover(AdjustCoverArgs {
            agency_key: k,
            agency_seq: s,
            covers: [10_000 * BRL + 1, 0, 0, 0],
            refs_root: unique_hash(),
        })
        .unwrap()
    };
    step(&mut f, "adjust_cover", adjust);
    step(&mut f, "cancel_cover_adjustment", |f| {
        let op = f.operator.insecure_clone();
        f.cancel_cover_adjustment(&op, k, s).unwrap()
    });
    step(&mut f, "adjust_cover", adjust);
    step(&mut f, "finalize_cover_adjustment", |f| {
        let delay = f.product(1, 1).adjust_delay_secs;
        set_time(&mut f.svm, T0 + delay);
        f.finalize_cover_adjustment(k, s).unwrap()
    });

    let settled = Claim::on(&g, 100 * BRL);
    let paid = Claim::on(&g, 200 * BRL);
    for c in [settled, paid] {
        step(&mut f, "file_claim", |f| f.file_claim(c).unwrap());
        step(&mut f, "approve_claim", |f| f.approve_claim(c).unwrap());
        step(&mut f, "pay_claim", |f| f.pay_claim(c).unwrap());
    }
    step(&mut f, "settle_payout", |f| {
        f.settle_payout(settled, [0x5e; 32]).unwrap()
    });
    step(&mut f, "record_late_settlement", |f| {
        let op = f.operator.insecure_clone();
        let ix = f.record_late_settlement_ix(&op.pubkey(), paid, unique_hash());
        f.send(ix, &op).unwrap()
    });
    step(&mut f, "contribute_fees", |f| {
        f.inject_shares(1_000 * BRL);
        f.contribute(1_000 * BRL).0.unwrap()
    });
    step(&mut f, "refresh", |f| f.refresh().unwrap());
    step(&mut f, "liability end and close", |f| {
        f.end_and_release(k, s).unwrap()
    });

    let collector = step(&mut f, "enable_reclaim", |f| f.enable_reclaim());
    assert_ne!(collector, Pubkey::default());
    let delay_end = f.record(&k, s).closed_at as i64 + f.config().close_delay_secs;
    let grace = f.config().settle_grace_secs;
    set_time(&mut f.svm, delay_end + grace + 1);
    for c in [settled, paid] {
        step(&mut f, "close_claim_filing", |f| {
            let ix = f.close_claim_filing_ix(k, s, &c.notice);
            send_ixs(&mut f.svm, &[ix], &[&f.payer.insecure_clone()]).unwrap()
        });
    }
    step(&mut f, "close_guarantee_account", |f| {
        let ix = f.close_guarantee_account_ix(k, s);
        send_ixs(&mut f.svm, &[ix], &[&f.payer.insecure_clone()]).unwrap()
    });
    step(&mut f, "withdraw_excess_rent (not sequenced)", |f| {
        let book = book_pda(&f.pdas.config, &k);
        f.svm.airdrop(&book, 1_000).unwrap();
        let ix = f.withdraw_excess_rent_ix(&book);
        send_ixs(&mut f.svm, &[ix], &[&f.payer.insecure_clone()]).unwrap()
    });

    step(&mut f, "products", |f| {
        let mut p = product_v1();
        p.product_id = 2;
        f.create_product(p).unwrap();
        f.activate_product(2, 1).unwrap();
        let admin = f.admin.insecure_clone();
        let ix = f.retire_product_ix(&admin.pubkey(), 2, 1);
        f.send(ix, &admin).unwrap()
    });

    for (name, ix, signer) in admin_tail {
        step(&mut f, name, |f| {
            f.pilot_ready(name);
            f.send(ix, &signer)
                .unwrap_or_else(|e| panic!("{name}: {:?}", e.err))
        });
    }
    f
}

/// `Fixture::new` as a step: `initialize_protocol` (protocol event 1),
/// `init_reserve` (reserve event 1) and `promote_reserve`.
fn step_new() -> Fixture {
    let f = Fixture::new();
    let events = recorded_events();
    let reserve: Vec<_> = events
        .iter()
        .filter(|d| is_reserve_event(d, &f.pdas.config))
        .collect();
    assert_eq!(f.state().event_seq, reserve.len() as u64);
    assert_eq!(f.protocol().config_seq, 1, "ProtocolInitialized");
    f
}

#[test]
fn every_instruction_advances_event_seq_by_its_event_count() {
    let f = mixed_run();
    // The run touched every family; the sequence is long and gap-free.
    assert!(f.state().event_seq > 60, "{}", f.state().event_seq);
}

#[test]
fn an_off_chain_fold_of_the_run_equals_the_event_hash() {
    let f = mixed_run();
    let mut hash = [0u8; 32];
    let mut seq = 0;
    for d in recorded_events()
        .iter()
        .filter(|d| is_reserve_event(d, &f.pdas.config))
    {
        seq += 1;
        assert_eq!(seq_of(d), seq, "contiguous from 1");
        hash = fold_event(&hash, seq, d);
    }
    let s = f.state();
    assert_eq!((s.event_seq, s.event_hash), (seq, hash));
    assert_ne!(hash, [0; 32]);
}

#[test]
fn a_changed_event_byte_changes_the_fold() {
    let f = mixed_run();
    let events: Vec<_> = recorded_events()
        .into_iter()
        .filter(|d| is_reserve_event(d, &f.pdas.config))
        .collect();
    let fold = |evs: &[Vec<u8>]| {
        evs.iter()
            .enumerate()
            .fold([0u8; 32], |h, (i, d)| fold_event(&h, i as u64 + 1, d))
    };
    let mut tampered = events.clone();
    let last = tampered[5].len() - 1;
    tampered[5][last] ^= 1;
    assert_eq!(fold(&events), f.state().event_hash);
    assert_ne!(fold(&tampered), f.state().event_hash);
}
