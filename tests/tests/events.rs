//! Event coverage (spec §9; plan Task 10): every token movement is covered
//! by an event whose amounts match. The test walks the pilot instruction
//! list; an instruction that moves tokens without a mapping here fails it.

use mutav::events::*;
use mutav_tests::helpers::*;
use solana_signer::Signer;

use TokenMove::*;

fn sum(moves: &[TokenMove], f: impl Fn(&TokenMove) -> Option<u64>) -> u64 {
    moves.iter().filter_map(f).sum()
}

fn transfers(m: &[TokenMove]) -> u64 {
    sum(m, |x| if let Transfer(a) = x { Some(*a) } else { None })
}

/// Asserts the events of one instruction cover its token movements.
fn assert_covered(name: &str, meta: &litesvm::types::TransactionMetadata, moves: &[TokenMove]) {
    let only_transfers = moves.iter().all(|m| matches!(m, Transfer(_)));
    match name {
        "contribute_fees" => {
            // One event covering both transfers (take to the treasury, net
            // to the reserve).
            let ev = events::<FeesContributed>(meta);
            assert_eq!(ev.len(), 1, "{name}");
            let e = &ev[0];
            assert!(
                only_transfers && moves.len() == 1 + (e.take > 0) as usize,
                "{name}"
            );
            assert_eq!(transfers(moves), e.gross, "{name}");
            assert_eq!(e.take + e.net, e.gross, "{name}");
            assert!(moves.contains(&Transfer(e.net)), "{name}");
        }
        "sweep_income" => {
            // One event for the one transfer out of the inbox, into the
            // reserve (no take on issuer income, ADR 0019).
            let ev = events::<IncomeSwept>(meta);
            assert_eq!(ev.len(), 1, "{name}");
            let e = &ev[0];
            assert!(only_transfers && moves.len() == 1, "{name}");
            assert_eq!(transfers(moves), e.amount, "{name}");
        }
        "skim" => {
            let ev = events::<UnsolicitedSkimmed>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].amount)][..]),
                "{name}"
            );
        }
        "classify_unsolicited" => {
            let ev = events::<UnsolicitedClassified>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].amount)][..]),
                "{name}"
            );
        }
        "book_unsolicited" => {
            let ev = events::<UnsolicitedBooked>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].amount)][..]),
                "{name}"
            );
        }
        "return_unsolicited" => {
            let ev = events::<UnsolicitedReturned>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].amount)][..]),
                "{name}"
            );
        }
        "pay_claim" => {
            let ev = events::<ClaimPaid>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].amount)][..]),
                "{name}"
            );
        }
        "request_deposit" => {
            let ev = events::<DepositRequested>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].assets)][..]),
                "{name}"
            );
        }
        "cancel_deposit" => {
            let ev = events::<DepositCancelled>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].assets)][..]),
                "{name}"
            );
        }
        "fulfil_deposits" => {
            let ev = events::<DepositsFulfilled>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].assets)][..]),
                "{name}"
            );
        }
        "claim_shares" => {
            let ev = events::<SharesClaimed>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[MintTo(ev[0].shares)][..]),
                "{name}"
            );
        }
        "request_redeem" => {
            let ev = events::<RedeemRequested>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].shares)][..]),
                "{name}"
            );
        }
        "cancel_redeem" => {
            let ev = events::<RedeemCancelled>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].shares_returned)][..]),
                "{name}"
            );
        }
        "fulfil_redeems" => assert_redeem_batch(meta, moves),
        "claim_assets" => {
            let ev = events::<AssetsClaimed>(meta);
            assert_eq!(
                (ev.len(), moves),
                (1, &[Transfer(ev[0].assets)][..]),
                "{name}"
            );
        }
        _ => assert!(
            moves.is_empty(),
            "{name} moves tokens ({moves:?}) without an event mapping"
        ),
    }
}

/// One `RedeemFilled` per fill and one `RedeemsFulfilled` per batch; the
/// burn equals the shares filled and the transfer to `claims` the assets.
fn assert_redeem_batch(meta: &litesvm::types::TransactionMetadata, moves: &[TokenMove]) {
    let fills = events::<RedeemFilled>(meta);
    let batch = events::<RedeemsFulfilled>(meta);
    assert!(!fills.is_empty());
    assert_eq!(batch.len(), 1);
    let shares: u64 = fills.iter().map(|e| e.shares).sum();
    let assets: u64 = fills.iter().map(|e| e.assets).sum();
    assert_eq!((batch[0].shares, batch[0].assets), (shares, assets));
    assert_eq!(moves, &[Burn(shares), Transfer(assets)]);
    assert_eq!(batch[0].from_seq, fills[0].seq);
    assert_eq!(batch[0].to_seq, fills[fills.len() - 1].seq);
}

#[test]
fn every_token_movement_in_the_pilot_list_is_covered_by_an_event() {
    let mut f = Fixture::new();
    let mut moved = 0;
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        let (res, keys) = f.send_traced(ix, &signer);
        let meta = res.unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        let moves = token_moves(&meta, &keys);
        moved += moves.len();
        assert_covered(name, &meta, &moves);
    }
    assert!(
        moved >= 12,
        "the list exercises the token-moving instructions"
    );
}

#[test]
fn a_multi_fill_batch_emits_one_event_per_fill() {
    let mut f = Fixture::new();
    let inv: Vec<Investor> = (0..3).map(|_| f.investor(10_000 * BRL)).collect();
    let keys: Vec<_> = inv.iter().map(|i| i.pubkey()).collect();
    let list = f.allowlist(&keys);
    for i in &inv {
        f.deposit(i, &list, 10_000 * BRL);
    }
    f.contribute(1_000 * BRL).0.unwrap(); // NAV above 1.0: fills differ
    let seqs: Vec<u64> = inv
        .iter()
        .enumerate()
        .map(|(n, i)| {
            f.request_redeem(i, &list, (2_000 + 1_000 * n as u64) * BRL)
                .1
        })
        .collect();
    let admin = f.admin.insecure_clone();
    let ix = f.fulfil_redeems_ix(&admin.pubkey(), 3, u64::MAX, &seqs);
    let (res, keys) = f.send_traced(ix, &admin);
    let meta = res.unwrap();
    assert_eq!(events::<RedeemFilled>(&meta).len(), 3);
    assert_redeem_batch(&meta, &token_moves(&meta, &keys));
}

// ---------------------------------------------------------------------------
// Layout pass (plan step 4.2): every new event decoded, and every
// `GuaranteeState` hashes its record
// ---------------------------------------------------------------------------

/// `(discriminator, name, exact decode)` of every event.
macro_rules! decoders {
    ($($e:ident),* $(,)?) => {
        vec![$((
            <$e as anchor_lang::Discriminator>::DISCRIMINATOR,
            stringify!($e),
            (|b: &[u8]| <$e as anchor_lang::AnchorDeserialize>::try_from_slice(b).is_ok())
                as fn(&[u8]) -> bool,
        )),*]
    };
}

/// The events plan §5 adds or ADR 0036 decision 14 and ADR 0034 add.
const NEW_EVENTS: &[&str] = &[
    "ProtocolInitialized",
    "ReserveInitialized",
    "ReservePromoted",
    "ProductCreated",
    "ProductStatusChanged",
    "ProtocolConfigUpdated",
    "ProtocolRoleProposed",
    "ProtocolRoleAccepted",
    "ProtocolHandoverCancelled",
    "AgencyBookOpened",
    "GuaranteeState",
    "LiabilityEnded",
    "RefsAmended",
    "LateSettlementRecorded",
    "ClaimFilingFinalized",
    "GuaranteeFinalized",
    "AgencyBookDrift",
    "RentWithdrawn",
    "DestinationProposed",
    "DestinationActivated",
    "DestinationCancelled",
    "ProtocolDestinationProposed",
    "ProtocolDestinationActivated",
    "ProtocolDestinationCancelled",
];

/// Checks the `GuaranteeState` events of one transaction: `state_hash` is
/// `hashing::state_hash` of `record`, and the last one per record equals the
/// account's bytes after the transaction (when it still exists).
fn check_guarantee_states(f: &Fixture, new: &[Vec<u8>], name: &str) -> usize {
    use anchor_lang::{AnchorDeserialize, Discriminator};
    use mutav::hashing::state_hash;
    let mut last = std::collections::HashMap::new();
    for d in new {
        let Some(body) = d[8..].strip_prefix(GuaranteeState::DISCRIMINATOR) else {
            continue;
        };
        let e = GuaranteeState::try_from_slice(body).expect("GuaranteeState");
        assert_eq!(
            e.state_hash,
            state_hash(&e.reserve, &e.agency_key, e.agency_seq, &e.record),
            "{name}: state_hash"
        );
        last.insert((e.agency_key, e.agency_seq), e);
    }
    for ((k, s), e) in &last {
        if let Some(acc) = f.svm.get_account(&record_pda(&e.reserve, k, *s)) {
            assert_eq!(&acc.data[8..], &e.record[..], "{name}: record = account");
        }
    }
    last.len()
}

#[test]
fn every_new_event_decodes_and_every_guarantee_state_hashes_its_record() {
    record_events();
    let mut states = 0;

    // The pilot list, admin tail included (it hands the roles over last).
    let mut f = Fixture::new();
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        let n0 = recorded_events().len();
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        states += check_guarantee_states(&f, &recorded_events()[n0..], name);
    }

    // The layout lifecycle, then a payment on a drifted book.
    let mut f = Fixture::new();
    let mut lc = f.lifecycle();
    for (name, build) in Fixture::layout_steps() {
        let (ix, signer) = build(&mut f, &mut lc);
        let n0 = recorded_events().len();
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        states += check_guarantee_states(&f, &recorded_events()[n0..], name);
    }
    let g = f.registered(guarantee_args(unique_hash(), 1_000 * BRL, 0));
    let c = Claim::on(&g, 100 * BRL);
    f.file_claim(c).unwrap();
    f.approve_claim(c).unwrap();
    let mut b = f.book(&g.k);
    (b.remaining_cover_sum, b.provisions_sum) = (0, 0);
    f.write_book(&b);
    let n0 = recorded_events().len();
    f.pay_claim(c).expect("pay on a drifted book");
    states += check_guarantee_states(&f, &recorded_events()[n0..], "pay_claim (drift)");
    assert!(states >= 10, "{states} GuaranteeState checked");

    // Every recorded event decodes exactly, and every new one was seen.
    let table = decoders!(
        ProtocolInitialized,
        ReserveInitialized,
        ReservePromoted,
        ProductCreated,
        ProductStatusChanged,
        ConfigUpdated,
        ProtocolConfigUpdated,
        RoleProposed,
        ProtocolRoleProposed,
        RoleAccepted,
        ProtocolRoleAccepted,
        HandoverCancelled,
        ProtocolHandoverCancelled,
        GuardiansUpdated,
        OperatorRevoked,
        PauserRevoked,
        DestinationProposed,
        DestinationActivated,
        DestinationCancelled,
        ProtocolDestinationProposed,
        ProtocolDestinationActivated,
        ProtocolDestinationCancelled,
        AllowlistRootUpdated,
        Paused,
        Unpaused,
        AgencyBookOpened,
        GuaranteeRegistered,
        GuaranteeState,
        GuaranteeClosed,
        LiabilityEnded,
        RefsAmended,
        CoverAdjusted,
        CoverAdjustmentProposed,
        CoverAdjustmentCancelled,
        FeesContributed,
        IncomeSwept,
        UnsolicitedSkimmed,
        UnsolicitedClassified,
        UnsolicitedBooked,
        UnsolicitedReturned,
        ClaimFiled,
        ClaimPaid,
        AgencyBookDrift,
        PayoutSettled,
        LateSettlementRecorded,
        ClaimFilingFinalized,
        GuaranteeFinalized,
        RentWithdrawn,
        DepositRequested,
        DepositCancelled,
        SharesClaimed,
        DepositsFulfilled,
        DepositFilled,
        RedeemRequested,
        RedeemFilled,
        RedeemsFulfilled,
        RedeemCancelled,
        AssetsClaimed,
        QueueHeadsAdvanced,
        StateRefreshed,
        FulfilHaltRaised,
        ModeChanged,
        ReserveFrozenDetected,
        FulfilHaltCleared,
        DepositParked,
        RedeemParked,
        ClaimApproved,
        ClaimWithdrawn,
        AgencyExposureLimitSet,
        ConfigChangeProposed,
        ConfigChangeActivated,
        ConfigChangeCancelled,
        ProtocolConfigChangeProposed,
        ProtocolConfigChangeActivated,
        ProtocolConfigChangeCancelled,
    );
    let mut seen = std::collections::BTreeSet::new();
    for d in recorded_events() {
        let (_, name, decodes) = table
            .iter()
            .find(|(disc, _, _)| *disc == &d[8..16])
            .unwrap_or_else(|| panic!("unknown event discriminator {:?}", &d[8..16]));
        assert!(decodes(&d[16..]), "{name} does not decode exactly");
        seen.insert(*name);
    }
    let missing: Vec<_> = NEW_EVENTS.iter().filter(|e| !seen.contains(*e)).collect();
    assert!(missing.is_empty(), "never emitted: {missing:?}");
}
