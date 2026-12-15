//! Event wire format (spec §9, §14.2): every event leaves the program as the
//! `emit_cpi!` self-CPI — this program, one account (the event authority,
//! signed by its seeds), data = event-ix tag ++ discriminator ++ Borsh body —
//! and the pilot instruction list emits the same events in the same order as
//! the golden list below, captured before the shared emit helper replaced
//! the inlined `emit_cpi!` sites.

use anchor_lang::{event::EVENT_IX_TAG_LE, AnchorDeserialize, Discriminator};
use mutav::events::*;
use mutav_tests::helpers::*;

/// One row per event type.
struct EventRow {
    disc: &'static [u8],
    name: &'static str,
    /// Decodes a body exactly (no trailing bytes).
    decodes: fn(&[u8]) -> bool,
    /// Decodes a sample from `bytes` and returns
    /// `(emit_event bytes, emit_cpi! bytes)` for it.
    both_encodings: fn(&[u8]) -> (Vec<u8>, Vec<u8>),
}

macro_rules! event_table {
    ($($e:ident),* $(,)?) => {
        vec![$(EventRow {
            disc: <$e as Discriminator>::DISCRIMINATOR,
            name: stringify!($e),
            decodes: |b| <$e>::try_from_slice(b).is_ok(),
            both_encodings: |bytes| {
                let sample = <$e>::deserialize(&mut &bytes[..]).expect("sample");
                let ours = mutav::events::event_ix_data(&sample).expect("encode");
                // What `emit_cpi!` builds: the tag, then `Event::data`.
                let anchor: Vec<u8> = EVENT_IX_TAG_LE
                    .iter()
                    .copied()
                    .chain(anchor_lang::Event::data(&sample))
                    .collect();
                (ours, anchor)
            },
        }),*]
    };
}

fn all_events() -> Vec<EventRow> {
    event_table!(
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
        ClaimApprovalVetoed,
        ClaimWithdrawn,
        AgencyExposureLimitSet,
        ConfigChangeProposed,
        ConfigChangeActivated,
        ConfigChangeCancelled,
        ProtocolConfigChangeProposed,
        ProtocolConfigChangeActivated,
        ProtocolConfigChangeCancelled,
        ExternalSlotAdded,
        ExternalBoundsSet,
        ExternalMarkdownSet,
        ExternalValuePosted,
        ExternalMoved,
    )
}

#[test]
fn the_table_lists_every_idl_event() {
    let idl: serde_json::Value = serde_json::from_slice(
        &std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../target/idl/mutav.json"
        ))
        .expect("read IDL (run `anchor build`)"),
    )
    .expect("parse IDL");
    let mut idl_names: Vec<String> = idl["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["name"].as_str().expect("name").to_string())
        .collect();
    let mut ours: Vec<String> = all_events().iter().map(|e| e.name.to_string()).collect();
    idl_names.sort();
    ours.sort();
    assert_eq!(ours, idl_names);
}

#[test]
fn emit_event_bytes_equal_emit_cpi_bytes_for_every_event() {
    // Pseudo-random sample values; a second, 0/1-only stream keeps `bool`
    // fields decodable.
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let random: Vec<u8> = (0..512)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect();
    let bits: Vec<u8> = random.iter().map(|b| b & 1).collect();
    // Zeros: an empty `Vec` (the pending config params, ADR 0038 d7).
    let zeros = vec![0u8; 512];
    for row in all_events() {
        let mut decoded = 0;
        for bytes in [&random, &bits, &zeros] {
            let sample = std::panic::catch_unwind(|| (row.both_encodings)(bytes));
            let Ok((ours, anchor)) = sample else { continue };
            assert_eq!(ours, anchor, "{}", row.name);
            assert!(ours.starts_with(EVENT_IX_TAG_LE) && ours[8..].starts_with(row.disc));
            decoded += 1;
        }
        // At least the 0/1 or the zero stream decodes for every event.
        assert!(decoded >= 1, "{}", row.name);
    }
}

/// Checks the shape of every self-CPI in `meta` and returns the event names,
/// in emit order.
fn event_names(
    meta: &litesvm::types::TransactionMetadata,
    keys: &[anchor_lang::prelude::Pubkey],
    event_authority: &anchor_lang::prelude::Pubkey,
) -> Vec<&'static str> {
    let table = all_events();
    let mut out = Vec::new();
    for inner in meta.inner_instructions.iter().flatten() {
        let ix = &inner.instruction;
        if keys[ix.program_id_index as usize] != mutav::ID {
            continue;
        }
        // Only the event self-CPI calls back into this program.
        let rest = ix
            .data
            .strip_prefix(EVENT_IX_TAG_LE)
            .expect("self-CPI is an event");
        assert_eq!(ix.accounts.len(), 1, "one account: the event authority");
        assert_eq!(&keys[ix.accounts[0] as usize], event_authority);
        let row = table
            .iter()
            .find(|r| rest.starts_with(r.disc))
            .unwrap_or_else(|| panic!("unknown event discriminator {:?}", &rest[..8]));
        assert!(
            (row.decodes)(&rest[8..]),
            "{}: body is exactly one Borsh value",
            row.name
        );
        out.push(row.name);
    }
    out
}

#[test]
fn pilot_list_emits_the_golden_events_in_the_cpi_wire_format() {
    use solana_signer::Signer;
    let mut f = Fixture::uninitialized();
    let ea = f.pdas.event_authority;
    let mut got = Vec::new();
    let payer = f.payer.insecure_clone();
    let args = f.init_args();
    let admin = f.admin.insecure_clone();
    let init = [
        (
            "initialize_protocol",
            initialize_protocol_ix(&payer.pubkey(), &payer.pubkey(), args.protocol_args()),
            payer.insecure_clone(),
        ),
        (
            "init_reserve",
            init_reserve_ix(&f.init_accounts(), &admin.pubkey(), args.reserve_args(0)),
            admin.insecure_clone(),
        ),
        (
            "promote_reserve",
            promote_reserve_ix(&admin.pubkey(), 0),
            admin.insecure_clone(),
        ),
    ];
    for (name, ix, signer) in init {
        let (res, keys) = f.send_traced(ix, &signer);
        let meta = res.unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        got.push((name, event_names(&meta, &keys, &ea)));
    }
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        let (res, keys) = f.send_traced(ix, &signer);
        let meta = res.unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        got.push((name, event_names(&meta, &keys, &ea)));
    }
    assert_eq!(got, golden());
}

/// Audit #3 E-R1-2: `close_guarantee` reports a pending adjustment it drops,
/// before `GuaranteeClosed`, in the same wire format.
#[test]
fn close_guarantee_reports_a_dropped_adjustment_before_the_close() {
    use mutav::{constants::MAX_COVER_ADJUST_VALIDITY_SECS, AdjustCoverArgs, ReserveParam};
    use solana_signer::Signer;
    let t0 = 1_700_000_000;
    let mut f = Fixture::new();
    set_time(&mut f.svm, t0);
    f.fund_reserve(10_000 * BRL);
    f.set_config(vec![
        ReserveParam::MaxCoverAdjustBps(450),
        ReserveParam::MaxCoverAdjustUntil(t0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 1_000 * BRL, 0));
    let (k, s) = (g.k, g.seq());
    f.adjust_cover(AdjustCoverArgs {
        agency_key: k,
        agency_seq: s,
        covers: [1_000 * BRL + 1, 0, 0, 0],
        refs_root: unique_hash(),
    })
    .unwrap();
    let ea = f.pdas.event_authority;
    let op = f.operator.insecure_clone();
    let ix = f.close_guarantee_ix(&op.pubkey(), k, s, mutav::constants::CLOSE_VOID);
    let (res, keys) = f.send_traced(ix, &op);
    assert_eq!(
        event_names(&res.expect("close"), &keys, &ea),
        vec![
            "CoverAdjustmentCancelled",
            "GuaranteeClosed",
            "GuaranteeState"
        ]
    );
}

/// Captured from the program with the inlined `emit_cpi!` sites; the
/// initialize and admin rows follow the ADR 0033 instructions (the old
/// `set_config` changed two fields, `set_reserve_config` changes one).
fn golden() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("initialize_protocol", vec!["ProtocolInitialized"]),
        ("init_reserve", vec!["ReserveInitialized"]),
        ("promote_reserve", vec!["ConfigUpdated", "ReservePromoted"]),
        ("contribute_fees", vec!["FeesContributed"]),
        (
            "register_guarantee",
            vec!["GuaranteeRegistered", "GuaranteeState"],
        ),
        ("file_claim", vec!["ClaimFiled", "GuaranteeState"]),
        ("approve_claim", vec!["ClaimApproved"]),
        ("pay_claim", vec!["ClaimPaid", "GuaranteeState"]),
        ("file_claim", vec!["ClaimFiled", "GuaranteeState"]),
        ("withdraw_filing", vec!["ClaimWithdrawn", "GuaranteeState"]),
        ("settle_payout", vec!["PayoutSettled"]),
        ("record_late_settlement", vec!["LateSettlementRecorded"]),
        ("close_guarantee", vec!["GuaranteeClosed", "GuaranteeState"]),
        (
            "record_liability_end",
            vec!["LiabilityEnded", "GuaranteeState"],
        ),
        ("amend_refs", vec!["RefsAmended", "GuaranteeState"]),
        ("sweep_income", vec!["IncomeSwept"]),
        ("skim", vec!["UnsolicitedSkimmed"]),
        ("classify_unsolicited", vec!["UnsolicitedClassified"]),
        ("book_unsolicited", vec!["UnsolicitedBooked"]),
        ("return_unsolicited", vec!["UnsolicitedReturned"]),
        ("request_deposit", vec!["DepositRequested"]),
        ("request_deposit", vec!["DepositRequested"]),
        ("cancel_deposit", vec!["DepositCancelled"]),
        (
            "fulfil_deposits",
            vec!["DepositFilled", "DepositsFulfilled"],
        ),
        ("claim_shares", vec!["SharesClaimed"]),
        ("request_redeem", vec!["RedeemRequested"]),
        ("request_redeem", vec!["RedeemRequested"]),
        ("cancel_redeem", vec!["RedeemCancelled"]),
        ("fulfil_redeems", vec!["RedeemFilled", "RedeemsFulfilled"]),
        ("claim_assets", vec!["AssetsClaimed"]),
        ("advance_queue_head", vec!["QueueHeadsAdvanced"]),
        ("advance_queue_head", vec!["QueueHeadsAdvanced"]),
        ("refresh", vec!["StateRefreshed"]),
        ("set_reserve_config", vec!["ConfigUpdated"]),
        ("set_protocol_config", vec!["ProtocolConfigUpdated"]),
        ("set_agency_exposure_limit", vec!["AgencyExposureLimitSet"]),
        ("propose_config_change", vec!["ConfigChangeProposed"]),
        ("cancel_config_change", vec!["ConfigChangeCancelled"]),
        (
            "propose_config_change",
            vec!["ProtocolConfigChangeProposed"],
        ),
        ("propose_operator", vec!["ConfigUpdated", "RoleProposed"]),
        (
            "accept_operator",
            vec!["ConfigUpdated", "ConfigUpdated", "RoleAccepted"],
        ),
        (
            "set_guardians",
            vec!["ProtocolConfigUpdated", "GuardiansUpdated"],
        ),
        (
            "propose_destination",
            vec!["ConfigUpdated", "DestinationProposed"],
        ),
        (
            "cancel_pending_destination",
            vec!["ConfigUpdated", "DestinationCancelled"],
        ),
        (
            "propose_destination",
            vec!["ConfigUpdated", "DestinationProposed"],
        ),
        (
            "set_allowlist_root",
            vec!["ConfigUpdated", "AllowlistRootUpdated"],
        ),
        ("pause", vec!["ProtocolConfigUpdated", "Paused"]),
        ("unpause", vec!["ProtocolConfigUpdated", "Unpaused"]),
        ("revoke_operator", vec!["ConfigUpdated", "OperatorRevoked"]),
        (
            "propose_admin",
            vec!["ProtocolConfigUpdated", "ProtocolRoleProposed"],
        ),
        // The pending protocol change also revokes the pauser (audit #5
        // NEW-P2-1); `revoke_pauser` then finds no pauser to clear, and
        // `propose_role` appoints into the empty seat.
        (
            "activate_config_change",
            vec![
                "ProtocolConfigUpdated",
                "PauserRevoked",
                "ProtocolConfigChangeActivated",
            ],
        ),
        ("revoke_pauser", vec!["PauserRevoked"]),
        (
            "propose_role",
            vec!["ProtocolConfigUpdated", "ProtocolRoleProposed"],
        ),
        (
            "cancel_pending",
            vec!["ProtocolConfigUpdated", "ProtocolHandoverCancelled"],
        ),
        (
            "activate_pending_destination",
            vec!["ConfigUpdated", "ConfigUpdated", "DestinationActivated"],
        ),
        (
            "accept_admin",
            vec![
                "ProtocolConfigUpdated",
                "ProtocolConfigUpdated",
                "ProtocolRoleAccepted",
            ],
        ),
    ]
}

/// ADR 0036 decision 14: `GuaranteeState` carries `event_seq` and the
/// book's totals after the change; the book counts claims filed and paid;
/// protocol events carry `protocol` and `config_seq`.
#[test]
fn decision_14_fields_decode() {
    use solana_signer::Signer;
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let c = Claim::on(&g, 300 * BRL);
    let book_key = g.k;

    let meta = f.file_claim(c).expect("file");
    let st = events::<GuaranteeState>(&meta);
    let b = f.book(&book_key);
    assert_eq!(b.claims_filed_count, 1);
    assert_eq!(st.len(), 1);
    assert_eq!(
        (
            st[0].event_seq,
            st[0].remaining_cover_sum,
            st[0].provisions_sum,
            st[0].guarantee_count
        ),
        (
            f.state().event_seq,
            b.remaining_cover_sum,
            b.provisions_sum,
            b.guarantee_count
        )
    );
    assert_eq!(b.provisions_sum, 300 * BRL);
    let filed = events::<ClaimFiled>(&meta);
    assert_eq!(filed[0].event_seq + 1, st[0].event_seq, "emission order");

    let meta = f.pay_claim(c).expect("pay");
    let b = f.book(&book_key);
    assert_eq!(b.claims_paid_sum, 300 * BRL);
    let st = events::<GuaranteeState>(&meta);
    assert_eq!(
        (st[0].remaining_cover_sum, st[0].provisions_sum),
        (b.remaining_cover_sum, 0)
    );

    let admin = f.admin.insecure_clone();
    let before = f.protocol().config_seq;
    let meta = f.send(f.pause_ix(&admin.pubkey()), &admin).expect("pause");
    let upd = events::<ProtocolConfigUpdated>(&meta);
    let paused = events::<Paused>(&meta);
    assert_eq!(
        (upd[0].protocol, upd[0].config_seq),
        (f.pdas.protocol, before + 1)
    );
    assert_eq!(
        (paused[0].protocol, paused[0].config_seq),
        (f.pdas.protocol, before + 2)
    );
    assert_eq!(f.protocol().config_seq, before + 2);
}
