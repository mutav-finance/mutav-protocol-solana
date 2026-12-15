//! `ConfigUpdated` coverage (spec §9): walks the field-id table in
//! `constants.rs` and checks that every mutable `ReserveConfig` field has an
//! event path, with the right id and the right old/new encoding.

use anchor_lang::{prelude::Pubkey, AccountDeserialize, AnchorSerialize, Discriminator};
use mutav::{
    constants::{
        field, CONFIG_FIELDS, DEST_COMPLIANCE, DEST_PAYMENTS, DEST_RENT_COLLECTOR, DEST_TREASURY,
        INSTANT_EXIT, MIN_CLOSE_DELAY_SECS, RESERVE_SANDBOX, ROLE_OPERATOR, ROLE_PAUSER,
    },
    events::{ConfigUpdated, FieldBytes, ProtocolConfigUpdated},
    state::{ProtocolConfig, ReserveConfig},
    ProtocolParam, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

/// `true` for the fields that live on `ProtocolConfig` (ADR 0033): their
/// `ConfigUpdated.config` is the protocol account.
fn is_protocol_field(id: u16) -> bool {
    use field::*;
    [
        ADMIN,
        PAUSER,
        FEE_TAKE_BPS,
        PAUSED,
        PENDING_ADMIN,
        PENDING_PAUSER,
        GUARDIAN_0,
        GUARDIAN_1,
        GUARDIAN_2,
        MIN_COVERAGE_RATIO_BPS,
        MAX_COVER_ADJUST_BPS_CEILING,
        CONFIG_DELAY_SECS,
        RENT_COLLECTOR,
        PENDING_RENT_COLLECTOR,
        COMPLIANCE_ACCOUNT,
        PENDING_COMPLIANCE,
    ]
    .contains(&id)
}

/// The value of field `id` in `(p, c)`, encoded as `ConfigUpdated` encodes
/// it. Independent of the program's mapping, so a mis-wired id is caught.
fn value_bytes(p: &ProtocolConfig, c: &ReserveConfig, id: u16) -> [u8; 32] {
    use field::*;
    match id {
        ADMIN => p.admin.field_bytes(),
        OPERATOR => c.operator.field_bytes(),
        PAUSER => p.pauser.field_bytes(),
        RESERVE_MINT => c.reserve_mint.field_bytes(),
        RESERVE_TOKEN_PROGRAM => c.reserve_token_program.field_bytes(),
        RESERVE_DECIMALS => c.reserve_decimals.field_bytes(),
        SHARE_MINT => c.share_mint.field_bytes(),
        COVERAGE_RATIO_BPS => c.coverage_ratio_bps.field_bytes(),
        FEE_TAKE_BPS => p.fee_take_bps.field_bytes(),
        PAYMENTS_ACCOUNT => c.payments_account.field_bytes(),
        TREASURY_ACCOUNT => c.treasury_account.field_bytes(),
        INVESTOR_ALLOWLIST_ROOT => c.investor_allowlist_root.field_bytes(),
        PAUSED => p.paused.field_bytes(),
        FEATURE_FLAGS => c.feature_flags.field_bytes(),
        MUTAV_CAPITAL_WALLET => c.mutav_capital_wallet.field_bytes(),
        CAPS_MAX_TVL => c.caps.max_tvl.field_bytes(),
        CAPS_MAX_COVER_PER_GUARANTEE => c.caps.max_cover_per_guarantee.field_bytes(),
        CAPS_MAX_CLAIM_PER_CALL => c.caps.max_claim_per_call.field_bytes(),
        CAPS_MAX_CLAIM_PER_PERIOD => c.caps.max_claim_per_period.field_bytes(),
        CAPS_MIN_REQUEST => c.caps.min_request.field_bytes(),
        CAPS_MAX_REQUEST => c.caps.max_request.field_bytes(),
        MAX_NAV_MOVE_BPS => c.caps.max_nav_move_bps.field_bytes(),
        PENDING_ADMIN => p.pending_admin.field_bytes(),
        PENDING_OPERATOR => c.pending_operator.field_bytes(),
        PENDING_PAUSER => p.pending_pauser.field_bytes(),
        GUARDIAN_0 => p.guardians[0].field_bytes(),
        GUARDIAN_1 => p.guardians[1].field_bytes(),
        GUARDIAN_2 => p.guardians[2].field_bytes(),
        CAPS_STRESS_BUFFER => c.caps.stress_buffer.field_bytes(),
        CAPS_MAX_QUEUE_WAIT_SECS => c.caps.max_queue_wait_secs.field_bytes(),
        CAPS_MAX_REINSTATE_AGE => c.caps.max_reinstate_age.field_bytes(),
        CAPS_MAX_COVER_ADJUST_BPS => c.caps.max_cover_adjust_bps.field_bytes(),
        MAX_COVER_ADJUST_UNTIL => c.max_cover_adjust_until.field_bytes(),
        MIN_COVERAGE_RATIO_BPS => p.min_coverage_ratio_bps.field_bytes(),
        MAX_COVER_ADJUST_BPS_CEILING => p.max_cover_adjust_bps_ceiling.field_bytes(),
        RENT_COLLECTOR => p.rent_collector.field_bytes(),
        PENDING_RENT_COLLECTOR => p.pending_rent_collector.field_bytes(),
        COMPLIANCE_ACCOUNT => p.compliance_account.field_bytes(),
        PENDING_COMPLIANCE => p.pending_compliance_account.field_bytes(),
        PRODUCT_MASK => c.product_mask.field_bytes(),
        RISK_BAND_MIN => c.risk_band_min.field_bytes(),
        RISK_BAND_MAX => c.risk_band_max.field_bytes(),
        CLOSE_DELAY_SECS => c.close_delay_secs.field_bytes(),
        SETTLE_GRACE_SECS => c.settle_grace_secs.field_bytes(),
        DISABLED_OPS => c.disabled_ops.field_bytes(),
        STATUS_FLAGS => c.status_flags.field_bytes(),
        PENDING_PAYMENTS => c.pending_payments_account.field_bytes(),
        PENDING_TREASURY => c.pending_treasury_account.field_bytes(),
        CONFIG_DELAY_SECS => p.config_delay_secs.field_bytes(),
        CAPS_MAX_NEW_COVER_PER_PERIOD => c.caps.max_new_cover_per_period.field_bytes(),
        CAPS_MAX_OPEN_PROVISIONS => c.caps.max_open_provisions.field_bytes(),
        MAX_HELD_BPS => c.max_held_bps.field_bytes(),
        MAX_VALUE_AGE_SECS => c.max_value_age_secs.field_bytes(),
        other => panic!("field id {other} has no value mapping in this test"),
    }
}

/// A `set_reserve_config` param that changes only field `id`, or `None` if
/// the field is not one it can change on the fixture as it stands
/// (`product_mask` needs a product: `change_field` injects one).
fn change_in_set_config(c: &ReserveConfig, id: u16) -> Option<ReserveParam> {
    use field::*;
    use ReserveParam::*;
    let k = &c.caps;
    Some(match id {
        COVERAGE_RATIO_BPS => CoverageRatioBps(c.coverage_ratio_bps - 1),
        MUTAV_CAPITAL_WALLET => MutavCapitalWallet(Pubkey::new_unique()),
        CAPS_MAX_TVL => MaxTvl(k.max_tvl + 1),
        CAPS_MAX_COVER_PER_GUARANTEE => MaxCoverPerGuarantee(k.max_cover_per_guarantee + 1),
        CAPS_MAX_CLAIM_PER_CALL => MaxClaimPerCall(k.max_claim_per_call + 1),
        CAPS_MAX_CLAIM_PER_PERIOD => MaxClaimPerPeriod(k.max_claim_per_period + 1),
        CAPS_MIN_REQUEST => MinRequest(k.min_request + 1),
        CAPS_MAX_REQUEST => MaxRequest(k.max_request + 1),
        MAX_NAV_MOVE_BPS => MaxNavMoveBps(k.max_nav_move_bps + 1),
        CAPS_STRESS_BUFFER => StressBuffer(k.stress_buffer + 1),
        CAPS_MAX_QUEUE_WAIT_SECS => MaxQueueWaitSecs(k.max_queue_wait_secs + 1),
        CAPS_MAX_REINSTATE_AGE => MaxReinstateAge(k.max_reinstate_age + 1),
        CAPS_MAX_COVER_ADJUST_BPS => MaxCoverAdjustBps(k.max_cover_adjust_bps + 1),
        MAX_COVER_ADJUST_UNTIL => MaxCoverAdjustUntil(c.max_cover_adjust_until + 1),
        RISK_BAND_MIN => RiskBandMin(c.risk_band_min + 1),
        RISK_BAND_MAX => RiskBandMax(c.risk_band_max - 1),
        CLOSE_DELAY_SECS => CloseDelaySecs(if c.close_delay_secs == 0 {
            MIN_CLOSE_DELAY_SECS
        } else {
            0
        }),
        SETTLE_GRACE_SECS => SettleGraceSecs(c.settle_grace_secs + 1),
        DISABLED_OPS => DisabledOps(c.disabled_ops ^ 1),
        CAPS_MAX_NEW_COVER_PER_PERIOD => MaxNewCoverPerPeriod(k.max_new_cover_per_period + 1),
        CAPS_MAX_OPEN_PROVISIONS => MaxOpenProvisions(k.max_open_provisions + 1),
        MAX_HELD_BPS => MaxHeldBps(c.max_held_bps + 1),
        MAX_VALUE_AGE_SECS => MaxValueAgeSecs(c.max_value_age_secs + 1),
        _ => return None,
    })
}

/// A `set_protocol_config` param that changes only field `id`.
fn change_in_protocol_config(p: &ProtocolConfig, id: u16) -> Option<ProtocolParam> {
    use field::*;
    use ProtocolParam::*;
    Some(match id {
        FEE_TAKE_BPS => FeeTakeBps(p.fee_take_bps + 1),
        MIN_COVERAGE_RATIO_BPS => MinCoverageRatioBps(p.min_coverage_ratio_bps + 1),
        MAX_COVER_ADJUST_BPS_CEILING => {
            MaxCoverAdjustBpsCeiling(p.max_cover_adjust_bps_ceiling - 1)
        }
        CONFIG_DELAY_SECS => ConfigDelaySecs(p.config_delay_secs + 1),
        _ => return None,
    })
}

/// Writes `feature_flags` directly into the account, as a newer binary could.
fn inject_feature_flags(f: &mut Fixture, flags: u64) {
    let mut c = f.config();
    c.feature_flags = flags;
    let mut acc = f.svm.get_account(&f.pdas.config).unwrap();
    let mut data = ReserveConfig::DISCRIMINATOR.to_vec();
    c.serialize(&mut data).unwrap();
    acc.data[..data.len()].copy_from_slice(&data);
    f.svm.set_account(f.pdas.config, acc).unwrap();
    assert_eq!(
        ReserveConfig::try_deserialize(
            &mut f.svm.get_account(&f.pdas.config).unwrap().data.as_slice()
        )
        .unwrap()
        .feature_flags,
        flags
    );
}

/// Changes field `id` through its instruction and returns the transaction.
fn change_field(f: &mut Fixture, id: u16) -> litesvm::types::TransactionMetadata {
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let fresh = |f: &mut Fixture| {
        let k = Keypair::new();
        f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
        k
    };
    match id {
        // An acceptance changes the role and clears the pending key; a
        // proposal changes the pending key only.
        field::OPERATOR | field::PAUSER => {
            let role = if id == field::OPERATOR {
                ROLE_OPERATOR
            } else {
                ROLE_PAUSER
            };
            let k = fresh(f);
            if role == ROLE_PAUSER {
                // A set pauser changes through its delayed revocation
                // (audit #5 NEW-P2-1); `propose_role` only fills an empty seat.
                let (target, old) = (f.pdas.protocol, f.protocol().pauser);
                return f
                    .loosen(
                        target,
                        vec![mutav::PendingParam::RevokePauser { old }],
                        None,
                    )
                    .expect("revoke the pauser");
            }
            let ix = f.propose_role_ix(&a, role, k.pubkey());
            f.send(ix, &admin).unwrap();
            f.wait_operator_handover(); // ADR 0040; a no-op for the pauser
            let ix = f.accept_role_ix(&k.pubkey(), role);
            f.send(ix, &k)
        }
        field::PENDING_OPERATOR => {
            let ix = f.propose_role_ix(&a, ROLE_OPERATOR, Pubkey::new_unique());
            f.send(ix, &admin)
        }
        field::PENDING_PAUSER => {
            let ix = f.propose_role_ix(&a, ROLE_PAUSER, Pubkey::new_unique());
            f.send(ix, &admin)
        }
        field::PENDING_ADMIN => {
            let ix = f.propose_admin_ix(&a, Pubkey::new_unique());
            f.send(ix, &admin)
        }
        field::ADMIN => {
            let k = fresh(f);
            let ix = f.propose_admin_ix(&a, k.pubkey());
            f.send(ix, &admin).unwrap();
            f.wait_for_admin_delay();
            let res = f.send(f.accept_admin_ix(&k.pubkey()), &k);
            f.admin = k;
            res
        }
        field::GUARDIAN_0 | field::GUARDIAN_1 | field::GUARDIAN_2 => {
            let mut g = f.protocol().guardians;
            g[(id - field::GUARDIAN_0) as usize] = Pubkey::new_unique();
            let ix = f.set_guardians_ix(&a, g);
            f.send(ix, &admin)
        }
        // A destination: the proposal changes the pending key; the
        // activation changes the account and clears the pending key. An
        // earlier row may have left a proposal pending: it is activated.
        field::PAYMENTS_ACCOUNT
        | field::TREASURY_ACCOUNT
        | field::RENT_COLLECTOR
        | field::COMPLIANCE_ACCOUNT => {
            let kind = match id {
                field::PAYMENTS_ACCOUNT => DEST_PAYMENTS,
                field::TREASURY_ACCOUNT => DEST_TREASURY,
                field::COMPLIANCE_ACCOUNT => DEST_COMPLIANCE,
                _ => DEST_RENT_COLLECTOR,
            };
            let new = match (kind, f.destination_at(kind)) {
                (DEST_PAYMENTS, at) if at != 0 => f.config().pending_payments_account,
                (DEST_TREASURY, at) if at != 0 => f.config().pending_treasury_account,
                (DEST_RENT_COLLECTOR, at) if at != 0 => f.protocol().pending_rent_collector,
                (DEST_COMPLIANCE, at) if at != 0 => f.protocol().pending_compliance_account,
                (DEST_RENT_COLLECTOR | DEST_COMPLIANCE, _) => Pubkey::new_unique(),
                _ => f.token_account(&Pubkey::new_unique()),
            };
            f.install_destination(kind, &new)
        }
        field::PENDING_PAYMENTS
        | field::PENDING_TREASURY
        | field::PENDING_RENT_COLLECTOR
        | field::PENDING_COMPLIANCE => {
            let (kind, new) = match id {
                field::PENDING_PAYMENTS => (DEST_PAYMENTS, f.token_account(&Pubkey::new_unique())),
                field::PENDING_TREASURY => (DEST_TREASURY, f.token_account(&Pubkey::new_unique())),
                field::PENDING_COMPLIANCE => (DEST_COMPLIANCE, Pubkey::new_unique()),
                _ => (DEST_RENT_COLLECTOR, Pubkey::new_unique()),
            };
            let ix = f.propose_destination_ix(&a, kind, &new);
            f.send(ix, &admin)
        }
        field::INVESTOR_ALLOWLIST_ROOT => {
            let ix = f.set_allowlist_root_ix(&a, [42; 32]);
            f.send(ix, &admin)
        }
        field::PAUSED => {
            let ix = f.pause_ix(&a);
            f.send(ix, &admin)
        }
        // The pilot cannot set a feature bit, but clearing one is always
        // allowed: the caller injects `INSTANT_EXIT` as a newer binary would
        // have, then this clears it.
        field::FEATURE_FLAGS => f.set_config(vec![ReserveParam::FeatureFlags(0)]),
        // The caller injects the sandbox bit; `promote_reserve` clears it.
        field::STATUS_FLAGS => f.promote(),
        // Products land in a later step: a product the mask can name is
        // injected into the count.
        field::PRODUCT_MASK => {
            let mut p = f.protocol();
            p.product_count = 1;
            f.write_protocol(&p);
            f.set_config(vec![ReserveParam::ProductMask(f.config().product_mask ^ 1)])
        }
        id => match change_in_protocol_config(&f.protocol(), id) {
            Some(p) => f.set_protocol_config(vec![p]),
            None => {
                let p = change_in_set_config(&f.config(), id)
                    .unwrap_or_else(|| panic!("mutable field {id} has no event path"));
                f.set_config(vec![p])
            }
        },
    }
    .unwrap_or_else(|e| {
        panic!(
            "changing field {id}: {:?}\n{}",
            e.err,
            e.meta.logs.join("\n")
        )
    })
}

#[test]
fn every_mutable_config_field_emits_config_updated() {
    let mut f = Fixture::new();
    let mut covered = 0;
    for row in CONFIG_FIELDS {
        if row.id == field::FEATURE_FLAGS {
            inject_feature_flags(&mut f, INSTANT_EXIT);
        }
        if row.id == field::STATUS_FLAGS {
            let mut c = f.config();
            c.status_flags |= RESERVE_SANDBOX;
            f.write_config(&c);
        }
        let before = (f.protocol(), f.config());
        // Every row maps to a value (catches a table entry with no field).
        let _ = value_bytes(&before.0, &before.1, row.id);
        if !row.mutable {
            continue;
        }
        let meta = change_field(&mut f, row.id);
        let after = (f.protocol(), f.config());
        // An acceptance also clears its pending key; every other path changes
        // one field. Either way the field appears exactly once.
        // (field, old, new, account) of `ConfigUpdated` and
        // `ProtocolConfigUpdated` alike.
        let ev: Vec<_> = events::<ConfigUpdated>(&meta)
            .into_iter()
            .map(|e| (e.field, e.old, e.new, e.reserve))
            .chain(
                events::<ProtocolConfigUpdated>(&meta)
                    .into_iter()
                    .map(|e| (e.field, e.old, e.new, e.protocol)),
            )
            .filter(|e| e.0 == row.id)
            .collect();
        assert_eq!(ev.len(), 1, "{}: expected one ConfigUpdated", row.name);
        let e = &ev[0];
        assert_eq!(e.0, row.id, "{}", row.name);
        let account = if is_protocol_field(row.id) {
            f.pdas.protocol
        } else {
            f.pdas.config
        };
        assert_eq!(e.3, account, "{} account", row.name);
        let old = value_bytes(&before.0, &before.1, row.id);
        assert_eq!(e.1, old, "{} old", row.name);
        let new = value_bytes(&after.0, &after.1, row.id);
        assert_eq!(e.2, new, "{} new", row.name);
        assert_ne!(e.1, e.2, "{}", row.name);
        covered += 1;
    }
    assert_eq!(
        covered,
        CONFIG_FIELDS.iter().filter(|r| r.mutable).count(),
        "every mutable field with an instruction was exercised"
    );
}

#[test]
fn fixed_fields_have_no_path() {
    let fixed: Vec<&str> = CONFIG_FIELDS
        .iter()
        .filter(|r| !r.mutable)
        .map(|r| r.name)
        .collect();
    assert_eq!(
        fixed,
        vec![
            "reserve_mint",
            "reserve_token_program",
            "reserve_decimals",
            "share_mint"
        ]
    );
    // `set_config` args carry none of them (compile-time: `ReserveParam` has
    // no such variants); `reserve_mint_and_token_program_never_change` in
    // `set_config.rs` checks the values survive every update.
}

#[test]
fn many_fields_in_one_set_config() {
    let mut f = Fixture::new();
    let before = f.config();
    let params: Vec<ReserveParam> = CONFIG_FIELDS
        .iter()
        .filter_map(|r| change_in_set_config(&before, r.id))
        // Tightening only: a loosening waits its delay (ADR 0038 d7).
        .filter(|p| !p.loosens(&before))
        .collect();
    assert!(params.len() >= 6, "{}", params.len());
    let ids: Vec<u16> = params.iter().map(|p| p.field()).collect();
    let admin = f.admin.insecure_clone();
    let ix = f.set_config_ix(&admin.pubkey(), params);
    let payer = f.payer.insecure_clone();
    let refresh = f.refresh_ix();
    let meta = send_ixs(&mut f.svm, &[refresh, ix], &[&payer, &admin]).expect("bulk set_config");
    let got: Vec<u16> = events::<ConfigUpdated>(&meta)
        .iter()
        .map(|e| e.field)
        .collect();
    assert_eq!(got, ids, "one event per changed field, in param order");
    println!(
        "set_config changing {} fields: {} CU",
        ids.len(),
        meta.compute_units_consumed
    );
}
