//! Event sequence and running event hash (ADR 0036 decision 14; plan step
//! 2.9a). Every reserve event carries `VaultState.event_seq` after `+= 1`,
//! in emission order, and folds into `event_hash`; every protocol event
//! carries `ProtocolConfig.config_seq`. A mixed run over every instruction
//! family checks, per step, that `event_seq` moves by exactly the number of
//! reserve events, and that an off-chain fold of the whole run's events
//! equals `VaultState.event_hash`.

use anchor_lang::{prelude::Pubkey, Discriminator};
use mutav::{
    constants::*,
    events::RentWithdrawn,
    hashing::fold_event,
    state::{AgencyBook, ClaimFiling, Guarantee},
    AdjustCoverArgs, ReserveParam,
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
    // Only once the filing is reclaimed (audit #5 E-P1-1).
    step(&mut f, "record_late_settlement", |f| {
        let op = f.operator.insecure_clone();
        let ix = f.record_late_settlement_ix(&op.pubkey(), paid, unique_hash());
        f.send(ix, &op).unwrap()
    });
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

// ---------------------------------------------------------------------------
// Reclaim replay (ADR 0036 §6 gate; plan step 4.2)
// ---------------------------------------------------------------------------

/// The event's body if `d` is a `T`.
fn as_event<T: anchor_lang::AnchorDeserialize + Discriminator>(d: &[u8]) -> Option<T> {
    (&d[8..16] == T::DISCRIMINATOR).then(|| T::try_from_slice(&d[16..]).expect("event body"))
}

/// The record rebuilt from events: the account bytes it must hold, or the
/// final record a `*Finalized` event committed to once it is closed.
#[derive(Default)]
struct Rebuilt {
    guarantees: std::collections::BTreeMap<Pubkey, Vec<u8>>,
    filings: std::collections::BTreeMap<Pubkey, ClaimFiling>,
    books: std::collections::BTreeMap<Pubkey, AgencyBook>,
    closed: std::collections::BTreeSet<Pubkey>,
    history_root: [u8; 32],
    history_count: u64,
}

/// Replays the reserve's events, in order, into every `Guarantee`,
/// `ClaimFiling` and `AgencyBook` and the closed-history root. Guarantees
/// come from their `GuaranteeState` snapshots; filings and books are folded
/// field by field from the instruction events, independently of the
/// snapshots.
fn replay(config: &Pubkey, events: &[Vec<u8>]) -> Rebuilt {
    use anchor_lang::AccountSerialize;
    use mutav::{events::*, hashing::*};
    let bump = |seeds: &[&[u8]]| Pubkey::find_program_address(seeds, &mutav::ID);
    let mut r = Rebuilt::default();
    fn book<'a>(r: &'a mut Rebuilt, c: &Pubkey, k: &[u8; 16]) -> &'a mut AgencyBook {
        r.books.get_mut(&book_pda(c, k)).expect("book opened")
    }
    fn filing<'a>(
        r: &'a mut Rebuilt,
        c: &Pubkey,
        k: &[u8; 16],
        s: u32,
        n: &[u8; 32],
    ) -> &'a mut ClaimFiling {
        r.filings
            .get_mut(&filing_pda(c, k, s, n))
            .expect("filing filed")
    }
    for d in events.iter().filter(|d| is_reserve_event(d, config)) {
        if let Some(e) = as_event::<AgencyBookOpened>(d) {
            let (addr, b) = bump(&[BOOK_SEED, config.as_ref(), &e.agency_key]);
            r.books.insert(
                addr,
                AgencyBook {
                    version: PROGRAM_LAYOUT_VERSION,
                    bump: b,
                    agency_key: e.agency_key,
                    guarantee_count: 0,
                    next_agency_seq: 0,
                    remaining_cover_sum: 0,
                    provisions_sum: 0,
                    claims_filed_count: 0,
                    claims_paid_sum: 0,
                    exposure_limit: 0,
                    _reserved: [0; 186],
                },
            );
        } else if let Some(e) = as_event::<GuaranteeRegistered>(d) {
            let b = book(&mut r, config, &e.agency_key);
            assert_eq!(b.next_agency_seq, e.agency_seq, "seq in order");
            b.next_agency_seq += 1;
            b.guarantee_count += 1;
            b.remaining_cover_sum += e.covers.iter().sum::<u64>();
        } else if let Some(e) = as_event::<GuaranteeState>(d) {
            assert_eq!(
                e.state_hash,
                state_hash(config, &e.agency_key, e.agency_seq, &e.record)
            );
            let mut data = Guarantee::DISCRIMINATOR.to_vec();
            data.extend_from_slice(&e.record);
            r.guarantees
                .insert(record_pda(config, &e.agency_key, e.agency_seq), data);
        } else if let Some(e) = as_event::<CoverAdjusted>(d) {
            let delta = e.covers.iter().sum::<u64>() - e.old_covers.iter().sum::<u64>();
            book(&mut r, config, &e.agency_key).remaining_cover_sum += delta;
        } else if let Some(e) = as_event::<GuaranteeClosed>(d) {
            let b = book(&mut r, config, &e.agency_key);
            b.remaining_cover_sum -= e.released_cover;
            b.guarantee_count -= 1;
        } else if let Some(e) = as_event::<ClaimFiled>(d) {
            let b = book(&mut r, config, &e.agency_key);
            b.provisions_sum += e.amount;
            b.claims_filed_count += 1;
            let g = record_pda(config, &e.agency_key, e.agency_seq);
            let s = e.agency_seq.to_le_bytes();
            let (addr, fb) = bump(&[
                FILING_SEED,
                config.as_ref(),
                &e.agency_key,
                &s,
                &e.notice_ref_hash,
            ]);
            r.filings.insert(
                addr,
                ClaimFiling {
                    version: PROGRAM_LAYOUT_VERSION,
                    bump: fb,
                    leg: e.leg,
                    category: e.category,
                    status: CLAIM_FILED,
                    flags: 0,
                    revision: 0,
                    provision: e.amount,
                    approved_amount: 0,
                    filed_at: e.ts as u32,
                    accrued_until_ts: e.accrued_until_ts,
                    guarantee: g,
                    notice_ref_hash: e.notice_ref_hash,
                    settlement_hash: [0; 32],
                    approved_at: 0,
                    _reserved: [0; 20],
                },
            );
        } else if let Some(e) = as_event::<ClaimApproved>(d) {
            let x = filing(
                &mut r,
                config,
                &e.agency_key,
                e.agency_seq,
                &e.notice_ref_hash,
            );
            assert_eq!(x.revision, e.revision);
            x.approved_amount = e.amount;
            x.approved_at = e.ts as u32;
        } else if let Some(e) = as_event::<ClaimApprovalVetoed>(d) {
            let x = filing(
                &mut r,
                config,
                &e.agency_key,
                e.agency_seq,
                &e.notice_ref_hash,
            );
            x.approved_amount = 0;
            x.approved_at = 0;
        } else if let Some(e) = as_event::<ClaimPaid>(d) {
            let x = filing(
                &mut r,
                config,
                &e.agency_key,
                e.agency_seq,
                &e.notice_ref_hash,
            );
            let released = x.provision;
            x.status = CLAIM_PAID;
            if x.approved_amount == e.amount {
                x.flags |= PAYOUT_ADMIN_PATH;
            }
            let b = book(&mut r, config, &e.agency_key);
            b.remaining_cover_sum = b.remaining_cover_sum.saturating_sub(e.amount);
            b.provisions_sum = b.provisions_sum.saturating_sub(released);
            b.claims_paid_sum = b.claims_paid_sum.saturating_add(e.amount);
        } else if let Some(e) = as_event::<ClaimWithdrawn>(d) {
            filing(
                &mut r,
                config,
                &e.agency_key,
                e.agency_seq,
                &e.notice_ref_hash,
            )
            .status = CLAIM_WITHDRAWN;
            book(&mut r, config, &e.agency_key).provisions_sum -= e.amount;
        } else if let Some(e) = as_event::<PayoutSettled>(d) {
            let x = filing(
                &mut r,
                config,
                &e.agency_key,
                e.agency_seq,
                &e.notice_ref_hash,
            );
            x.status = CLAIM_SETTLED;
            x.settlement_hash = e.settlement_hash;
        } else if let Some(e) = as_event::<AgencyExposureLimitSet>(d) {
            let b = book(&mut r, config, &e.agency_key);
            assert_eq!(b.exposure_limit, e.old_limit);
            b.exposure_limit = e.new_limit;
        } else if let Some(e) = as_event::<GuaranteeFinalized>(d) {
            let addr = record_pda(config, &e.agency_key, e.agency_seq);
            assert_eq!(
                r.guarantees[&addr][8..],
                e.record[..],
                "the final record is the last GuaranteeState"
            );
            assert_eq!(
                e.final_state_hash,
                state_hash(config, &e.agency_key, e.agency_seq, &e.record)
            );
            r.history_root = fold_history(&r.history_root, &addr, &e.final_state_hash);
            r.history_count += 1;
            assert_eq!(
                (r.history_root, r.history_count),
                (e.closed_history_root, e.closed_history_count)
            );
            r.closed.insert(addr);
        } else if let Some(e) = as_event::<ClaimFilingFinalized>(d) {
            let addr = filing_pda(config, &e.agency_key, e.agency_seq, &e.notice_ref_hash);
            let mut data = vec![];
            r.filings[&addr].try_serialize(&mut data).unwrap();
            assert_eq!(data[8..], e.record[..], "filing rebuilt = final record");
            assert_eq!(
                e.final_state_hash,
                filing_hash(
                    config,
                    &e.agency_key,
                    e.agency_seq,
                    &e.notice_ref_hash,
                    &e.record
                )
            );
            r.history_root = fold_history(&r.history_root, &addr, &e.final_state_hash);
            r.history_count += 1;
            assert_eq!(
                (r.history_root, r.history_count),
                (e.closed_history_root, e.closed_history_count)
            );
            r.closed.insert(addr);
        }
    }
    r
}

#[test]
fn a_replay_of_the_events_rebuilds_every_record_byte_for_byte() {
    use anchor_lang::AccountSerialize;
    use solana_account::ReadableAccount;

    let f = mixed_run();
    let config = f.pdas.config;
    let r = replay(&config, &recorded_events());

    // Every live account the replay rebuilt holds exactly those bytes;
    // every closed one is gone.
    let account = |a: &Pubkey| f.svm.get_account(a).filter(|a| !a.data.is_empty());
    let mut live = 0;
    for (addr, data) in &r.guarantees {
        if r.closed.contains(addr) {
            assert!(account(addr).is_none(), "closed guarantee {addr}");
        } else {
            assert_eq!(&account(addr).expect("guarantee").data, data, "{addr}");
            live += 1;
        }
    }
    for (addr, x) in &r.filings {
        if r.closed.contains(addr) {
            assert!(account(addr).is_none(), "closed filing {addr}");
        } else {
            let mut data = vec![];
            x.try_serialize(&mut data).unwrap();
            assert_eq!(account(addr).expect("filing").data, data, "{addr}");
            live += 1;
        }
    }
    for (addr, b) in &r.books {
        let mut data = vec![];
        b.try_serialize(&mut data).unwrap();
        assert_eq!(account(addr).expect("book").data, data, "{addr}");
    }
    let s = f.state();
    assert_eq!(
        (s.closed_history_root, s.closed_history_count),
        (r.history_root, r.history_count)
    );

    // And no record exists that the events do not account for.
    let known = |a: &Pubkey| {
        r.guarantees.contains_key(a) || r.filings.contains_key(a) || r.books.contains_key(a)
    };
    for (addr, acc) in f.svm.accounts_db().inner.iter() {
        let d = acc.data();
        if acc.owner() != &mutav::ID || d.len() < 8 {
            continue;
        }
        let disc = &d[..8];
        if disc == Guarantee::DISCRIMINATOR
            || disc == ClaimFiling::DISCRIMINATOR
            || disc == AgencyBook::DISCRIMINATOR
        {
            assert!(known(addr), "{addr} has no events");
        }
    }

    // The run exercised what the gate is about.
    assert!(r.history_count >= 2, "a guarantee and a filing closed");
    assert!(
        live >= 2 && r.books.len() >= 2,
        "{live} live, {} books",
        r.books.len()
    );
    assert!(
        r.filings.values().any(|x| x.status == CLAIM_SETTLED)
            && r.filings.values().any(|x| x.status == CLAIM_WITHDRAWN)
            && r.filings.values().any(|x| x.flags & PAYOUT_ADMIN_PATH != 0)
            && r.books.values().any(|b| b.exposure_limit != 0),
        "settled, withdrawn, admin-path and exposure-limit cases covered"
    );
}
