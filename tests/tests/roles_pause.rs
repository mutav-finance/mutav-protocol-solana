//! Roles, the two-step handover, guardians, pause and operator revocation
//! (spec §2, §5.1; ADR 0020, ADR 0033 §6). The admin, the pauser, the
//! guardians and the pause live on `ProtocolConfig`; the operator and its
//! handover on each `ReserveConfig`.

use anchor_lang::{
    prelude::Pubkey, solana_program::instruction::Instruction, InstructionData, ToAccountMetas,
};
use mutav::{
    constants::*,
    errors::MutavError,
    events::{
        ConfigUpdated, GuardiansUpdated, HandoverCancelled, OperatorRevoked, Paused,
        ProtocolConfigUpdated, ProtocolHandoverCancelled, ProtocolRoleAccepted,
        ProtocolRoleProposed, RoleAccepted, RoleProposed, Unpaused,
    },
    ProtocolParam, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_message::{Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;

fn funded(f: &mut Fixture) -> Keypair {
    let k = Keypair::new();
    f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
    k
}

fn fields(meta: &litesvm::types::TransactionMetadata) -> Vec<u16> {
    // A transaction writes either the reserve's config or the protocol's.
    let reserve = events::<ConfigUpdated>(meta).into_iter().map(|e| e.field);
    let protocol = events::<ProtocolConfigUpdated>(meta)
        .into_iter()
        .map(|e| e.field);
    reserve.chain(protocol).collect()
}

fn propose(f: &mut Fixture, role: u8, key: Pubkey) -> litesvm::types::TransactionResult {
    let admin = f.admin.insecure_clone();
    let ix = f.propose_role_ix(&admin.pubkey(), role, key);
    f.send(ix, &admin)
}

/// Empties the pauser's seat through the config delay: `propose_role`
/// only appoints into an empty seat (audit #5 NEW-P2-1).
fn revoke_pauser(f: &mut Fixture) {
    let (target, old) = (f.pdas.protocol, f.protocol().pauser);
    f.loosen(target, vec![revoke(old)], None)
        .expect("revoke the pauser");
}

/// Accepts `role`; an operator first waits out the config delay (ADR 0040).
fn accept(f: &mut Fixture, role: u8, key: &Keypair) -> litesvm::types::TransactionResult {
    if role == ROLE_OPERATOR {
        f.wait_operator_handover();
    }
    let ix = f.accept_role_ix(&key.pubkey(), role);
    f.send(ix, key)
}

/// The protocol-role instructions called with `role`, as raw instructions
/// (the helpers route `ROLE_OPERATOR` to the operator instructions).
fn raw_role_ixs(f: &Fixture, admin: &Pubkey, new_key: &Pubkey, role: u8) -> Vec<Instruction> {
    let mut admin_metas = mutav::accounts::AdminRoleUpdate {
        admin: *admin,
        protocol: f.pdas.protocol,
        instructions_sysvar: mutav_tests::helpers::IX_SYSVAR,
        event_authority: f.pdas.event_authority,
        program: mutav::ID,
    }
    .to_account_metas(None);
    admin_metas.extend(operator_key_metas(&[*new_key]));
    let mut accept_metas = mutav::accounts::AcceptRole {
        new_key: *new_key,
        protocol: f.pdas.protocol,
        event_authority: f.pdas.event_authority,
        program: mutav::ID,
    }
    .to_account_metas(None);
    accept_metas.extend(operator_key_metas(&[*new_key]));
    let ix = |data: Vec<u8>, metas: &Vec<_>| {
        Instruction::new_with_bytes(mutav::ID, &data, metas.clone())
    };
    vec![
        ix(
            mutav::instruction::ProposeRole {
                role,
                key: *new_key,
            }
            .data(),
            &admin_metas,
        ),
        ix(
            mutav::instruction::CancelPending { role }.data(),
            &admin_metas,
        ),
        ix(
            mutav::instruction::AcceptRole { role }.data(),
            &accept_metas,
        ),
    ]
}

#[test]
fn every_admin_instruction_rejects_a_non_admin_signer() {
    let mut f = Fixture::new();
    let payments = f.payments;
    let operator = f.operator.insecure_clone();
    let pauser = f.pauser.insecure_clone();
    let stranger = Keypair::new();
    let guardian = Keypair::new();
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();

    for signer in [&operator, &pauser, &stranger, &guardian] {
        let k = signer.pubkey();
        let new_account = f.token_account(&Pubkey::new_unique());
        let mut ixs = vec![
            f.set_config_ix(&k, vec![ReserveParam::MaxTvl(1)]),
            f.set_protocol_config_ix(&k, vec![ProtocolParam::FeeTakeBps(1)]),
            promote_reserve_ix(&k, 0),
            f.propose_role_ix(&k, ROLE_OPERATOR, Pubkey::new_unique()),
            f.propose_role_ix(&k, ROLE_PAUSER, Pubkey::new_unique()),
            f.propose_admin_ix(&k, Pubkey::new_unique()),
            f.cancel_pending_ix(&k, ROLE_PAUSER),
            f.set_guardians_ix(&k, [Pubkey::default(); 3]),
            f.propose_destination_ix(&k, DEST_PAYMENTS, &new_account),
            f.propose_destination_ix(&k, DEST_TREASURY, &new_account),
            f.propose_destination_ix(&k, DEST_RENT_COLLECTOR, &Pubkey::new_unique()),
            f.set_allowlist_root_ix(&k, [1; 32]),
            f.unpause_ix(&k),
            f.clear_fulfil_halt_ix(&k),
        ];
        // A guardian may veto a pending operator (ADR 0040); the pauser may not.
        if k != guardian.pubkey() {
            ixs.push(f.cancel_pending_ix(&k, ROLE_OPERATOR));
        }
        for ix in ixs {
            assert_mutav_err(f.send(ix, signer), MutavError::Unauthorized);
        }
    }
    // Nothing changed.
    let c = f.config();
    assert_eq!(c.payments_account, payments);
    assert_eq!(c.investor_allowlist_root, [0; 32]);
    assert_eq!(c.operator, operator.pubkey());
    let p = f.protocol();
    assert_eq!(p.pauser, pauser.pubkey());
    assert_eq!(p.guardians[0], guardian.pubkey());
}

// ===========================================================================
// pause / unpause
// ===========================================================================

#[test]
fn pause_by_pauser_admin_or_guardian() {
    let mut f = Fixture::new();
    let pauser = f.pauser.insecure_clone();
    let admin = f.admin.insecure_clone();
    let guardian = funded(&mut f);
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [Pubkey::default(), Pubkey::default(), guardian.pubkey()],
    );
    f.send(ix, &admin).unwrap();

    let meta = f
        .send(f.pause_ix(&pauser.pubkey()), &pauser)
        .expect("pauser pauses");
    assert_eq!(f.protocol().paused, 1);
    let ev = events::<Paused>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].by, pauser.pubkey());
    // The pause is protocol-wide (ADR 0033 §6).
    assert_eq!(ev[0].protocol, f.pdas.protocol);
    let cu = events::<ProtocolConfigUpdated>(&meta);
    assert_eq!(cu.len(), 1);
    assert_eq!(
        (cu[0].field, cu[0].protocol),
        (field::PAUSED, f.pdas.protocol)
    );
    assert_eq!((cu[0].old[0], cu[0].new[0]), (0, 1));

    for who in [&admin, &guardian] {
        f.send(f.unpause_ix(&admin.pubkey()), &admin)
            .expect("admin unpauses");
        assert_eq!(f.protocol().paused, 0);
        let meta = f.send(f.pause_ix(&who.pubkey()), who).expect("pauses");
        assert_eq!(f.protocol().paused, 1);
        assert_eq!(events::<Paused>(&meta)[0].by, who.pubkey());
    }
}

#[test]
fn pause_rejects_others() {
    let mut f = Fixture::new();
    let operator = f.operator.insecure_clone();
    let stranger = Keypair::new();
    for s in [&operator, &stranger] {
        assert_mutav_err(f.send(f.pause_ix(&s.pubkey()), s), MutavError::Unauthorized);
    }
    assert_eq!(f.protocol().paused, 0);
}

#[test]
fn unpause_admin_only() {
    let mut f = Fixture::new();
    let pauser = f.pauser.insecure_clone();
    let admin = f.admin.insecure_clone();
    let guardian = funded(&mut f);
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();

    for s in [&pauser, &guardian] {
        assert_mutav_err(
            f.send(f.unpause_ix(&s.pubkey()), s),
            MutavError::Unauthorized,
        );
    }
    assert_eq!(f.protocol().paused, 1);

    let meta = f
        .send(f.unpause_ix(&admin.pubkey()), &admin)
        .expect("unpause");
    assert_eq!(f.protocol().paused, 0);
    let ev = events::<Unpaused>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].by, admin.pubkey());
}

// ===========================================================================
// Guardians
// ===========================================================================

#[test]
fn set_guardians_sets_and_empties_slots() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let (g0, g1) = (funded(&mut f), funded(&mut f));
    let d = Pubkey::default();

    let ix = f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), d, g1.pubkey()]);
    let meta = f.send(ix, &admin).expect("set_guardians");
    assert_eq!(f.protocol().guardians, [g0.pubkey(), d, g1.pubkey()]);
    // One `ConfigUpdated` per changed slot, none for the unchanged empty one.
    assert_eq!(fields(&meta), vec![field::GUARDIAN_0, field::GUARDIAN_2]);
    let ev = events::<GuardiansUpdated>(&meta);
    assert_eq!(ev[0].guardians, [g0.pubkey(), d, g1.pubkey()]);

    f.send(f.pause_ix(&g1.pubkey()), &g1)
        .expect("guardian pauses");

    // Emptying a set slot waits the config delay (audit #5 NEW-P2-1).
    f.send(f.unpause_ix(&admin.pubkey()), &admin).unwrap();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), d, d]);
    assert_mutav_err(f.send(ix, &admin), MutavError::LooseningNeedsDelay);
    let target = f.pdas.protocol;
    let meta = f
        .loosen(target, vec![guardian(&f, 2, d)], None)
        .expect("delayed removal");
    assert_eq!(fields(&meta), vec![field::GUARDIAN_2]);
    let ev = events::<GuardiansUpdated>(&meta);
    assert_eq!(ev[0].guardians, [g0.pubkey(), d, d]);
    assert_mutav_err(
        f.send(f.pause_ix(&g1.pubkey()), &g1),
        MutavError::Unauthorized,
    );
    // An unchanged call emits no `ConfigUpdated`.
    let ix = f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), d, d]);
    assert!(fields(&f.send(ix, &admin).unwrap()).is_empty());
}

/// Slot `slot` from its current key to `key`.
fn guardian(f: &Fixture, slot: u8, key: Pubkey) -> mutav::PendingParam {
    let old = f.protocol().guardians.get(slot as usize).copied();
    let old = old.unwrap_or_default();
    mutav::PendingParam::Guardian { slot, key, old }
}

fn revoke(old: Pubkey) -> mutav::PendingParam {
    mutav::PendingParam::RevokePauser { old }
}

/// Audit #5 NEW-P2-1: filling an empty slot is instant; removing or
/// replacing a set guardian waits the config delay. The guardian being
/// replaced may not veto it; another guardian, the pauser and the admin may.
#[test]
fn replacing_a_guardian_waits_the_delay_and_only_others_veto() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let (g0, g1, g2) = (funded(&mut f), funded(&mut f), funded(&mut f));
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), d, d]),
        &admin,
    )
    .expect("fill slot 0");
    // Filling more empty slots stays instant.
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), g1.pubkey(), d]),
        &admin,
    )
    .expect("fill slot 1");
    // Replacing, swapping or emptying a set slot is refused at once.
    for keys in [
        [g2.pubkey(), g1.pubkey(), d],
        [g1.pubkey(), g0.pubkey(), d],
        [g0.pubkey(), d, g2.pubkey()],
        [d; 3],
    ] {
        let ix = f.set_guardians_ix(&admin.pubkey(), keys);
        assert_mutav_err(f.send(ix, &admin), MutavError::LooseningNeedsDelay);
    }
    // The delayed path: bad params are refused at propose.
    for (params, e) in [
        (
            vec![guardian(&f, 3, g2.pubkey())],
            MutavError::InvalidParameter,
        ),
        (
            vec![guardian(&f, 0, g2.pubkey()), guardian(&f, 0, d)],
            MutavError::DuplicateParam,
        ),
        (
            vec![guardian(&f, 0, f.protocol().admin)],
            MutavError::RolesNotDistinct,
        ),
        (
            vec![guardian(&f, 0, g1.pubkey())],
            MutavError::RolesNotDistinct,
        ),
    ] {
        let ix = f.propose_config_change_ix(&admin.pubkey(), target, params);
        assert_mutav_err(f.send(ix, &admin), e);
    }
    // A reserve target takes no role param.
    let ix = f.propose_config_change_ix(
        &admin.pubkey(),
        f.pdas.config,
        vec![guardian(&f, 0, g2.pubkey())],
    );
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);

    // Propose replacing g0 by g2: not before the delay; g0 may not veto
    // it, while g1, the pauser and the admin each may.
    let pauser = f.pauser.insecure_clone();
    for vetoer in [&g1, &pauser, &admin] {
        let ix =
            f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 0, g2.pubkey())]);
        f.send(ix, &admin).expect("propose");
        assert_mutav_err(
            f.send(
                f.activate_config_change_ix(target, None),
                &f.payer.insecure_clone(),
            ),
            MutavError::ConfigChangeNotReady,
        );
        assert_mutav_err(
            f.send(f.cancel_config_change_ix(&g0.pubkey(), target), &g0),
            MutavError::CannotVetoOwnRemoval,
        );
        f.send(f.cancel_config_change_ix(&vetoer.pubkey(), target), vetoer)
            .expect("another vetoer vetoes");
        assert_eq!(f.protocol().guardians[0], g0.pubkey());
    }
    // A wrong `old` key is refused at propose.
    let wrong = mutav::PendingParam::Guardian {
        slot: 0,
        key: g2.pubkey(),
        old: g1.pubkey(),
    };
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![wrong]);
    assert_mutav_err(f.send(ix, &admin), MutavError::StaleRoleTarget);
    // Unvetoed, it applies after the delay.
    let meta = f
        .loosen(target, vec![guardian(&f, 0, g2.pubkey())], None)
        .expect("replace after the delay");
    assert_eq!(fields(&meta), vec![field::GUARDIAN_0]);
    assert_eq!(f.protocol().guardians, [g2.pubkey(), g1.pubkey(), d]);
    assert_mutav_err(
        f.send(f.pause_ix(&g0.pubkey()), &g0),
        MutavError::Unauthorized,
    );
}

/// Activation re-runs the distinctness checks (ADR 0020, plan 2.11c): a key
/// that became the pauser or an operator during the delay is refused.
#[test]
fn activating_a_guardian_change_rechecks_role_distinctness() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let g0 = funded(&mut f);
    let (k, p) = (funded(&mut f), funded(&mut f));
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), d, d]),
        &admin,
    )
    .unwrap();
    // `k` becomes the pending operator during the delay.
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 0, k.pubkey())]);
    f.send(ix, &admin).unwrap();
    propose(&mut f, ROLE_OPERATOR, k.pubkey()).unwrap();
    let at =
        clock(&f.svm).unix_timestamp + f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, at);
    let payer = f.payer.insecure_clone();
    assert_mutav_err(
        f.send(f.activate_config_change_ix(target, None), &payer),
        MutavError::RolesNotDistinct,
    );
    // A missing reserve list is refused too.
    let mut ix = f.activate_config_change_ix(target, None);
    ix.accounts.pop();
    assert_mutav_err(f.send(ix, &payer), MutavError::InvalidParameter);
    f.send(f.cancel_config_change_ix(&admin.pubkey(), target), &admin)
        .unwrap();
    // `p` becomes the pauser during the delay.
    revoke_pauser(&mut f);
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 0, p.pubkey())]);
    f.send(ix, &admin).unwrap();
    propose(&mut f, ROLE_PAUSER, p.pubkey()).unwrap();
    accept(&mut f, ROLE_PAUSER, &p).unwrap();
    let at =
        clock(&f.svm).unix_timestamp + f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, at);
    assert_mutav_err(
        f.send(f.activate_config_change_ix(target, None), &payer),
        MutavError::RolesNotDistinct,
    );
    assert_eq!(f.protocol().guardians[0], g0.pubkey());
}

#[test]
fn set_guardians_refuses_role_keys_and_repeats() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let p = f.protocol();
    let g = Pubkey::new_unique();
    let d = Pubkey::default();
    for keys in [
        [p.admin, d, d],
        [d, p.admin, d],
        [d, d, p.pauser],
        [p.pauser, d, d],
        [g, d, g],
        [d, g, g],
    ] {
        let ix = f.set_guardians_ix(&admin.pubkey(), keys);
        assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    }
    assert_eq!(f.protocol().guardians, [d; 3]);
}

#[test]
fn a_guardian_is_never_proposed_or_accepted_as_operator() {
    // `set_guardians` refuses any reserve's operator (plan 2.11c); the
    // operator side refuses a guardian.
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let d = Pubkey::default();
    let op = f.operator.pubkey();
    let ix = f.set_guardians_ix(&admin.pubkey(), [op, d, d]);
    assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    assert_eq!(f.protocol().guardians, [d; 3]);

    let g = funded(&mut f);
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        propose(&mut f, ROLE_OPERATOR, g.pubkey()),
        MutavError::RolesNotDistinct,
    );
    // A pending operator cannot be made a guardian (plan 2.11c).
    let k = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, k.pubkey()).unwrap();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), k.pubkey(), d]);
    assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    assert_eq!(f.config().operator, op);
}

#[test]
fn the_protocol_role_instructions_refuse_the_operator_role() {
    // The operator is handed over per reserve by `propose_operator`,
    // `accept_operator` and `cancel_pending_operator` (ADR 0033 §6).
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let k = funded(&mut f);
    // With an operator handover pending, so nothing is "missing".
    propose(&mut f, ROLE_OPERATOR, k.pubkey()).unwrap();
    let ixs = raw_role_ixs(&f, &admin.pubkey(), &k.pubkey(), ROLE_OPERATOR);
    let signers = [&admin, &admin, &k];
    for (ix, s) in ixs.into_iter().zip(signers) {
        assert_mutav_err(f.send(ix, s), MutavError::InvalidParameter);
    }
    assert_eq!(f.config().pending_operator, k.pubkey());
    accept(&mut f, ROLE_OPERATOR, &k).expect("accept_operator");
}

// ===========================================================================
// Operator and pauser handover
// ===========================================================================

#[test]
fn operator_handover_in_two_steps() {
    let mut f = Fixture::new();
    let old = f.operator.pubkey();
    let new = funded(&mut f);
    let now = clock(&f.svm).unix_timestamp;

    let meta = propose(&mut f, ROLE_OPERATOR, new.pubkey()).expect("propose");
    let c = f.config();
    let delay = f.protocol().config_delay_secs;
    assert_eq!(c.pending_operator, new.pubkey());
    assert_eq!(
        c.pending_operator_expires_at,
        now + delay + HANDOVER_WINDOW_SECS
    );
    assert_eq!(c.operator, old, "nothing changes until accepted");
    assert_eq!(fields(&meta), vec![field::PENDING_OPERATOR]);
    let ev = events::<RoleProposed>(&meta);
    assert_eq!(
        (ev[0].role, ev[0].key, ev[0].expires_at),
        (
            ROLE_OPERATOR,
            new.pubkey(),
            now + delay + HANDOVER_WINDOW_SECS
        )
    );

    let meta = accept(&mut f, ROLE_OPERATOR, &new).expect("accept");
    let c = f.config();
    assert_eq!(c.operator, new.pubkey());
    assert_eq!(
        (c.pending_operator, c.pending_operator_expires_at),
        (Pubkey::default(), 0)
    );
    assert_eq!(
        fields(&meta),
        vec![field::PENDING_OPERATOR, field::OPERATOR]
    );
    let ev = events::<RoleAccepted>(&meta);
    assert_eq!(
        (ev[0].role, ev[0].old, ev[0].new),
        (ROLE_OPERATOR, old, new.pubkey())
    );
    assert!(c.is_operator(&new.pubkey()) && !c.is_operator(&old));
    // A second accept finds nothing pending.
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &new),
        MutavError::NoPendingHandover,
    );
}

#[test]
fn accept_operator_waits_the_config_delay_then_has_the_window() {
    // ADR 0040: the new operator accepts only after the config delay counted
    // at `propose_operator`, then within 72 h.
    let mut f = Fixture::new();
    let new = funded(&mut f);
    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs;
    assert_eq!(delay, DEFAULT_CONFIG_DELAY_SECS);
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    let ready = now + delay;
    let raw = |f: &mut Fixture| {
        let ix = f.accept_role_ix(&new.pubkey(), ROLE_OPERATOR);
        f.send(ix, &new)
    };
    assert_mutav_err(raw(&mut f), MutavError::HandoverNotReady);
    set_time(&mut f.svm, ready - 1);
    assert_mutav_err(raw(&mut f), MutavError::HandoverNotReady);
    set_time(&mut f.svm, ready + HANDOVER_WINDOW_SECS + 1);
    assert_mutav_err(raw(&mut f), MutavError::HandoverExpired);
    set_time(&mut f.svm, ready + HANDOVER_WINDOW_SECS);
    raw(&mut f).expect("the last second of the window");
    assert_eq!(f.config().operator, new.pubkey());

    // The delay follows `config_delay_secs`, floored at the program minimum.
    let mut f = Fixture::new();
    let mut p = f.protocol();
    p.config_delay_secs = MIN_CONFIG_DELAY_SECS + 7;
    f.write_protocol(&p);
    let new = funded(&mut f);
    let now = clock(&f.svm).unix_timestamp;
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    assert_eq!(
        f.config().pending_operator_expires_at,
        now + MIN_CONFIG_DELAY_SECS + 7 + HANDOVER_WINDOW_SECS
    );
}

#[test]
fn only_a_guardian_vetoes_a_pending_operator() {
    // The pauser may not veto an operator hand-over (ADR 0040, amended
    // 2026-12-14): with `revoke_operator` it could otherwise keep the reserve
    // without an operator.
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let guardian = funded(&mut f);
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [guardian.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    let pauser = f.pauser.insecure_clone();
    let op = f.operator.insecure_clone();
    let stranger = funded(&mut f);

    let new = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    // Nobody else cancels: not the pauser, the operator or a stranger.
    for k in [&pauser, &op, &stranger] {
        let ix = f.cancel_pending_ix(&k.pubkey(), ROLE_OPERATOR);
        assert_mutav_err(f.send(ix, k), MutavError::Unauthorized);
        assert_eq!(f.config().pending_operator, new.pubkey());
    }
    let ix = f.cancel_pending_ix(&guardian.pubkey(), ROLE_OPERATOR);
    let meta = f.send(ix, &guardian).expect("veto during the delay");
    let ev = events::<HandoverCancelled>(&meta);
    assert_eq!((ev[0].role, ev[0].key), (ROLE_OPERATOR, new.pubkey()));
    assert_eq!(f.config().pending_operator, Pubkey::default());
    // After the delay the vetoed key finds nothing to accept.
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &new),
        MutavError::NoPendingHandover,
    );
}

#[test]
fn a_removed_guardian_may_not_veto_a_pending_operator() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let g = funded(&mut f);
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    let target = f.pdas.protocol;
    let remove = guardian(&f, 0, d);
    f.loosen(target, vec![remove], None)
        .expect("remove the guardian");
    assert_eq!(f.protocol().guardians, [d; 3]);
    let new = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    let ix = f.cancel_pending_ix(&g.pubkey(), ROLE_OPERATOR);
    assert_mutav_err(f.send(ix, &g), MutavError::Unauthorized);
    assert_eq!(f.config().pending_operator, new.pubkey());
}

#[test]
fn revoke_operator_stays_immediate_while_a_replacement_waits() {
    // Revoking never waits, even during a pending handover's delay; it also
    // drops the pending key (ADR 0020), so the replacement is proposed again
    // and waits its own delay (ADR 0040).
    let mut f = Fixture::new();
    let new = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .expect("revoke at once, during the delay");
    let c = f.config();
    assert_eq!(
        (c.operator, c.pending_operator),
        (Pubkey::default(), Pubkey::default())
    );
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    let ix = f.accept_role_ix(&new.pubkey(), ROLE_OPERATOR);
    assert_mutav_err(f.send(ix, &new), MutavError::HandoverNotReady);
    accept(&mut f, ROLE_OPERATOR, &new).expect("after the delay");
    assert_eq!(f.config().operator, new.pubkey());
}

#[test]
fn pauser_handover_in_two_steps() {
    let mut f = Fixture::new();
    let old = f.pauser.insecure_clone();
    let new = funded(&mut f);
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, new.pubkey()).unwrap();
    let meta = accept(&mut f, ROLE_PAUSER, &new).expect("accept");
    assert_eq!(f.protocol().pauser, new.pubkey());
    assert_eq!(fields(&meta), vec![field::PENDING_PAUSER, field::PAUSER]);
    assert_mutav_err(
        f.send(f.pause_ix(&old.pubkey()), &old),
        MutavError::Unauthorized,
    );
    f.send(f.pause_ix(&new.pubkey()), &new).expect("new pauser");
}

#[test]
fn accept_rules() {
    let mut f = Fixture::new();
    let new = funded(&mut f);
    let other = funded(&mut f);

    // Nothing pending.
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &new),
        MutavError::NoPendingHandover,
    );
    propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
    // Only the proposed key, and only for its role.
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &other),
        MutavError::Unauthorized,
    );
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &new),
        MutavError::NoPendingHandover,
    );
    // Unknown roles (zero is never a role); the admin handover has its own
    // instruction.
    for role in [0, ROLE_ADMIN, 4, u8::MAX] {
        assert_mutav_err(accept(&mut f, role, &new), MutavError::InvalidParameter);
    }
    // At the expiry second it still accepts; one second later it does not.
    let exp = f.config().pending_operator_expires_at;
    set_time(&mut f.svm, exp + 1);
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &new),
        MutavError::HandoverExpired,
    );
    set_time(&mut f.svm, exp);
    accept(&mut f, ROLE_OPERATOR, &new).expect("accept at expiry");
}

#[test]
fn propose_rules() {
    let mut f = Fixture::new();
    let c = f.protocol();
    let operator = f.config().operator;
    let admin = f.admin.insecure_clone();
    let g = Pubkey::new_unique();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g, Pubkey::default(), Pubkey::default()]);
    f.send(ix, &admin).unwrap();

    for role in [0, ROLE_ADMIN, 4, u8::MAX] {
        assert_mutav_err(
            propose(&mut f, role, Pubkey::new_unique()),
            MutavError::InvalidParameter,
        );
    }
    for role in [ROLE_OPERATOR, ROLE_PAUSER] {
        assert_mutav_err(
            propose(&mut f, role, Pubkey::default()),
            MutavError::InvalidParameter,
        );
        assert_mutav_err(propose(&mut f, role, c.admin), MutavError::RolesNotDistinct);
        assert_mutav_err(propose(&mut f, role, g), MutavError::RolesNotDistinct);
    }
    assert_mutav_err(
        propose(&mut f, ROLE_OPERATOR, c.pauser),
        MutavError::RolesNotDistinct,
    );
    // A pauser proposal is compared with every reserve's operator too
    // (plan 2.11c).
    assert_mutav_err(
        propose(&mut f, ROLE_PAUSER, operator),
        MutavError::RolesNotDistinct,
    );

    // While a handover waits, a new proposal is refused: the admin cancels
    // first (both can be in one proposal). An expired one is replaced.
    let (a, b, c2) = (funded(&mut f), funded(&mut f), funded(&mut f));
    propose(&mut f, ROLE_OPERATOR, a.pubkey()).unwrap();
    assert_mutav_err(
        propose(&mut f, ROLE_OPERATOR, b.pubkey()),
        MutavError::HandoverPending,
    );
    let admin = f.admin.insecure_clone();
    let ixs = [
        f.cancel_pending_ix(&admin.pubkey(), ROLE_OPERATOR),
        f.propose_role_ix(&admin.pubkey(), ROLE_OPERATOR, b.pubkey()),
    ];
    let payer = f.payer.insecure_clone();
    send_ixs(&mut f.svm, &ixs, &[&payer, &admin]).expect("cancel + propose");
    assert_mutav_err(accept(&mut f, ROLE_OPERATOR, &a), MutavError::Unauthorized);
    let exp = f.config().pending_operator_expires_at;
    set_time(&mut f.svm, exp + 1);
    propose(&mut f, ROLE_OPERATOR, c2.pubkey()).expect("expired: replaced");
    assert_mutav_err(accept(&mut f, ROLE_OPERATOR, &b), MutavError::Unauthorized);
    accept(&mut f, ROLE_OPERATOR, &c2).expect("latest proposal");
}

#[test]
fn accept_re_checks_the_roles_of_now() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let x = funded(&mut f);
    // The same key proposed for both roles, the pauser first: once the key
    // has been proposed as an operator, the pauser acceptance is refused,
    // even after that proposal is cancelled (the marker is permanent, audit
    // #5 AV-P2-2); a pauser cannot be proposed as an operator.
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, x.pubkey()).unwrap();
    propose(&mut f, ROLE_OPERATOR, x.pubkey()).unwrap();
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &x),
        MutavError::RolesNotDistinct,
    );
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_OPERATOR);
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &x),
        MutavError::RolesNotDistinct,
    );
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_PAUSER);
    f.send(ix, &admin).unwrap();
    let w = funded(&mut f);
    propose(&mut f, ROLE_PAUSER, w.pubkey()).unwrap();
    accept(&mut f, ROLE_PAUSER, &w).unwrap();
    assert_mutav_err(
        propose(&mut f, ROLE_OPERATOR, w.pubkey()),
        MutavError::RolesNotDistinct,
    );
    // Likewise the admin: proposed first, then as operator; the admin
    // acceptance is refused for good.
    let z = funded(&mut f);
    let ix = f.propose_admin_ix(&admin.pubkey(), z.pubkey());
    f.send(ix, &admin).unwrap();
    propose(&mut f, ROLE_OPERATOR, z.pubkey()).unwrap();
    f.wait_for_admin_delay();
    assert_mutav_err(
        f.send(f.accept_admin_ix(&z.pubkey()), &z),
        MutavError::RolesNotDistinct,
    );
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_OPERATOR);
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        f.send(f.accept_admin_ix(&z.pubkey()), &z),
        MutavError::RolesNotDistinct,
    );
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_ADMIN);
    f.send(ix, &admin).unwrap();
    let z = funded(&mut f);
    let ix = f.propose_admin_ix(&admin.pubkey(), z.pubkey());
    f.send(ix, &admin).unwrap();
    f.wait_for_admin_delay();
    f.send(f.accept_admin_ix(&z.pubkey()), &z).unwrap();
    f.admin = z.insecure_clone();
    let admin = z;

    // A key made a guardian after its proposal cannot accept.
    let y = funded(&mut f);
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, y.pubkey()).unwrap();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [y.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &y),
        MutavError::RolesNotDistinct,
    );
}

#[test]
fn a_new_operator_may_not_own_a_money_account() {
    // The payments account's owner as the next operator.
    let mut f = Fixture::new();
    let k = funded(&mut f);
    let admin = f.admin.insecure_clone();
    let owned = f.token_account(&k.pubkey());
    f.install_destination(DEST_PAYMENTS, &owned).unwrap();
    propose(&mut f, ROLE_OPERATOR, k.pubkey()).unwrap();
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &k),
        MutavError::InvalidPaymentsAccount,
    );
    // A pauser may own one: the rule is about the operator. (`k` was
    // proposed as an operator, so it is marked for good: another owner.)
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_OPERATOR);
    f.send(ix, &admin).unwrap();
    let k2 = funded(&mut f);
    let owned2 = f.token_account(&k2.pubkey());
    f.install_destination(DEST_PAYMENTS, &owned2).unwrap();
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, k2.pubkey()).unwrap();
    accept(&mut f, ROLE_PAUSER, &k2).expect("pauser");

    // The treasury's owner likewise.
    let mut f = Fixture::new();
    let k = funded(&mut f);
    let owned = f.token_account(&k.pubkey());
    f.install_destination(DEST_TREASURY, &owned).unwrap();
    propose(&mut f, ROLE_OPERATOR, k.pubkey()).unwrap();
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &k),
        MutavError::InvalidTreasuryAccount,
    );
}

#[test]
fn cancel_pending_clears_a_handover() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let x = funded(&mut f);

    for role in [ROLE_OPERATOR, ROLE_PAUSER, ROLE_ADMIN] {
        assert_mutav_err(
            f.send(f.cancel_pending_ix(&a, role), &admin),
            MutavError::NoPendingHandover,
        );
    }
    for role in [0, 4, u8::MAX] {
        assert_mutav_err(
            f.send(f.cancel_pending_ix(&a, role), &admin),
            MutavError::InvalidParameter,
        );
    }

    // The operator handover is cancelled on its reserve.
    propose(&mut f, ROLE_OPERATOR, x.pubkey()).unwrap();
    let meta = f
        .send(f.cancel_pending_ix(&a, ROLE_OPERATOR), &admin)
        .expect("cancel_pending_operator");
    let c = f.config();
    assert_eq!(
        (c.pending_operator, c.pending_operator_expires_at),
        (Pubkey::default(), 0)
    );
    assert_eq!(fields(&meta), vec![field::PENDING_OPERATOR]);
    assert!(events::<ConfigUpdated>(&meta)
        .iter()
        .all(|e| e.reserve == f.pdas.config));
    let ev = events::<HandoverCancelled>(&meta);
    assert_eq!((ev[0].role, ev[0].key), (ROLE_OPERATOR, x.pubkey()));
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &x),
        MutavError::NoPendingHandover,
    );

    revoke_pauser(&mut f);
    // `x` was proposed as an operator above (marked for good): another key.
    let x = funded(&mut f);
    propose(&mut f, ROLE_PAUSER, x.pubkey()).unwrap();
    let meta = f
        .send(f.cancel_pending_ix(&a, ROLE_PAUSER), &admin)
        .expect("cancel");
    let c = f.protocol();
    assert_eq!(
        (c.pending_pauser, c.pending_pauser_expires_at),
        (Pubkey::default(), 0)
    );
    assert_eq!(fields(&meta), vec![field::PENDING_PAUSER]);
    let ev = events::<ProtocolHandoverCancelled>(&meta);
    assert_eq!((ev[0].role, ev[0].key), (ROLE_PAUSER, x.pubkey()));
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &x),
        MutavError::NoPendingHandover,
    );

    // The admin handover too.
    let ix = f.propose_admin_ix(&a, x.pubkey());
    f.send(ix, &admin).unwrap();
    f.send(f.cancel_pending_ix(&a, ROLE_ADMIN), &admin).unwrap();
    assert_mutav_err(
        f.send(f.accept_admin_ix(&x.pubkey()), &x),
        MutavError::NoPendingHandover,
    );
}

// ===========================================================================
// Admin handover
// ===========================================================================

#[test]
fn admin_handover_in_two_steps() {
    let mut f = Fixture::new();
    let old = f.admin.insecure_clone();
    let new = funded(&mut f);
    let stranger = funded(&mut f);
    let c = f.protocol();
    let guardian = Pubkey::new_unique();
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&old.pubkey(), [guardian, d, d]);
    f.send(ix, &old).unwrap();

    for bad in [Pubkey::default()] {
        let ix = f.propose_admin_ix(&old.pubkey(), bad);
        assert_mutav_err(f.send(ix, &old), MutavError::InvalidParameter);
    }
    // The admin is compared with the pauser and the guardians; a reserve
    // operator is compared with the admin from its side (ADR 0033 §6).
    for bad in [c.pauser, guardian] {
        let ix = f.propose_admin_ix(&old.pubkey(), bad);
        assert_mutav_err(f.send(ix, &old), MutavError::RolesNotDistinct);
    }

    let ix = f.propose_admin_ix(&old.pubkey(), new.pubkey());
    let meta = f.send(ix, &old).expect("propose_admin");
    assert_eq!(fields(&meta), vec![field::PENDING_ADMIN]);
    let ev = &events::<ProtocolRoleProposed>(&meta)[0];
    let now = clock(&f.svm).unix_timestamp;
    assert_eq!(ev.role, ROLE_ADMIN);
    // The new admin waits 24 h, then has 72 h (ADR 0034 decision 7).
    assert_eq!(
        (ev.ready_at, ev.expires_at),
        (
            now + ADMIN_HANDOVER_DELAY_SECS,
            now + ADMIN_HANDOVER_DELAY_SECS + HANDOVER_WINDOW_SECS
        )
    );
    let p = f.protocol();
    assert_eq!(
        (p.pending_admin_ready_at, p.pending_admin_expires_at),
        (ev.ready_at, ev.expires_at)
    );
    assert_mutav_err(
        f.send(f.accept_admin_ix(&stranger.pubkey()), &stranger),
        MutavError::Unauthorized,
    );
    set_time(&mut f.svm, ev.ready_at - 1);
    assert_mutav_err(
        f.send(f.accept_admin_ix(&new.pubkey()), &new),
        MutavError::HandoverNotReady,
    );
    let exp = f.protocol().pending_admin_expires_at;
    set_time(&mut f.svm, exp + 1);
    assert_mutav_err(
        f.send(f.accept_admin_ix(&new.pubkey()), &new),
        MutavError::HandoverExpired,
    );
    set_time(&mut f.svm, exp);
    let meta = f
        .send(f.accept_admin_ix(&new.pubkey()), &new)
        .expect("accept_admin");
    let c = f.protocol();
    assert_eq!(c.admin, new.pubkey());
    assert_eq!(c.pending_admin, Pubkey::default());
    assert_eq!(fields(&meta), vec![field::PENDING_ADMIN, field::ADMIN]);
    let ev = events::<ProtocolRoleAccepted>(&meta);
    assert_eq!(
        (ev[0].role, ev[0].old, ev[0].new),
        (ROLE_ADMIN, old.pubkey(), new.pubkey())
    );

    // The old admin has no power left; the new one has it all.
    let ix = f.set_config_ix(&old.pubkey(), vec![ReserveParam::MaxTvl(1)]);
    assert_mutav_err(f.send(ix, &old), MutavError::Unauthorized);
    let ix = f.set_config_ix(&new.pubkey(), vec![ReserveParam::MaxTvl(1)]);
    f.send(ix, &new).expect("new admin");
    let ix = f.set_protocol_config_ix(&new.pubkey(), vec![ProtocolParam::FeeTakeBps(1)]);
    f.send(ix, &new).expect("new admin sets the protocol");
    let ix = f.set_protocol_config_ix(&old.pubkey(), vec![ProtocolParam::FeeTakeBps(2)]);
    assert_mutav_err(f.send(ix, &old), MutavError::Unauthorized);
    f.send(f.pause_ix(&new.pubkey()), &new).unwrap();
    f.send(f.unpause_ix(&new.pubkey()), &new).unwrap();
}

// ===========================================================================
// revoke_operator
// ===========================================================================

#[test]
fn revoke_operator_until_a_new_operator_accepts() {
    let mut f = Fixture::new();
    // Fees need shares outstanding (ADR 0023).
    f.inject_shares(1_000 * BRL);
    let pauser = f.pauser.insecure_clone();
    let admin = f.admin.insecure_clone();
    let old_operator = f.operator.pubkey();
    // Pending keys proposed before the incident.
    let stale_op = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, stale_op.pubkey()).unwrap();
    let new_admin = Pubkey::new_unique();
    let ix = f.propose_admin_ix(&admin.pubkey(), new_admin);
    f.send(ix, &admin).unwrap();

    let meta = f
        .send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .expect("pauser revokes");
    let c = f.config();
    assert_eq!(c.operator, Pubkey::default());
    assert!(!c.is_operator(&old_operator));
    assert!(!c.is_operator(&Pubkey::default()));
    // The pending operator key is cleared; the pending admin key is not (a
    // doubtful pauser cannot cancel its own replacement).
    assert_eq!(
        (c.pending_operator, c.pending_operator_expires_at),
        (Pubkey::default(), 0)
    );
    assert_eq!(f.protocol().pending_admin, new_admin);
    let ev = events::<OperatorRevoked>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].by, pauser.pubkey());
    assert_eq!(
        fields(&meta),
        vec![field::OPERATOR, field::PENDING_OPERATOR]
    );
    let cu = events::<ConfigUpdated>(&meta);
    assert_eq!(cu[0].old, old_operator.to_bytes());
    assert_eq!(cu[0].new, [0; 32]);
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &stale_op),
        MutavError::NoPendingHandover,
    );

    // Still revoked after unrelated admin actions; operator instructions
    // are refused.
    f.send(f.set_allowlist_root_ix(&admin.pubkey(), [9; 32]), &admin)
        .unwrap();
    assert!(!f.config().is_operator(&old_operator));
    let (res, _) = f.contribute(1_000 * BRL);
    assert_mutav_err(res, MutavError::Unauthorized);

    // A pauser can be handed over while the operator is revoked.
    let next_pauser = funded(&mut f);
    f.handover(ROLE_PAUSER, &next_pauser)
        .expect("pauser handover");
    // Only a new operator's acceptance restores operator instructions.
    let new_operator = funded(&mut f);
    f.handover(ROLE_OPERATOR, &new_operator).expect("handover");
    assert!(f.config().is_operator(&new_operator.pubkey()));
    f.operator = new_operator;
    let (res, _) = f.contribute(1_000 * BRL);
    res.expect("new operator contributes");
}

#[test]
fn revoke_operator_by_admin_and_not_others() {
    let mut f = Fixture::new();
    let operator = f.operator.insecure_clone();
    let stranger = Keypair::new();
    for s in [&operator, &stranger] {
        assert_mutav_err(
            f.send(f.revoke_operator_ix(&s.pubkey()), s),
            MutavError::Unauthorized,
        );
    }
    assert_eq!(f.config().operator, operator.pubkey());

    let admin = f.admin.insecure_clone();
    f.send(f.revoke_operator_ix(&admin.pubkey()), &admin)
        .expect("admin revokes");
    assert_eq!(f.config().operator, Pubkey::default());
}

/// ADR 0044 (audit #2 NEW-R1-5): any set guardian revokes at once.
#[test]
fn each_guardian_slot_revokes_the_operator() {
    for slot in 0..3 {
        let mut f = Fixture::new();
        // Fees need shares outstanding (ADR 0023).
        f.inject_shares(1_000 * BRL);
        let admin = f.admin.insecure_clone();
        let g = funded(&mut f);
        let mut guardians = [Pubkey::default(); 3];
        guardians[slot] = g.pubkey();
        f.send(f.set_guardians_ix(&admin.pubkey(), guardians), &admin)
            .unwrap();
        let pending = funded(&mut f);
        propose(&mut f, ROLE_OPERATOR, pending.pubkey()).unwrap();

        let meta = f
            .send(f.revoke_operator_ix(&g.pubkey()), &g)
            .unwrap_or_else(|e| panic!("guardian {slot} revokes: {e:?}"));
        assert_eq!(
            fields(&meta),
            vec![field::OPERATOR, field::PENDING_OPERATOR]
        );
        assert_eq!(events::<OperatorRevoked>(&meta)[0].by, g.pubkey());
        let c = f.config();
        assert_eq!(
            (
                c.operator,
                c.pending_operator,
                c.pending_operator_expires_at
            ),
            (Pubkey::default(), Pubkey::default(), 0)
        );
        // Operator instructions fail, and the key pending before the revoke
        // finds nothing to accept even after its delay.
        let (res, _) = f.contribute(1_000 * BRL);
        assert_mutav_err(res, MutavError::Unauthorized);
        assert_mutav_err(
            accept(&mut f, ROLE_OPERATOR, &pending),
            MutavError::NoPendingHandover,
        );

        // A newly proposed operator waits the config delay, then works.
        let new = funded(&mut f);
        propose(&mut f, ROLE_OPERATOR, new.pubkey()).unwrap();
        let ix = f.accept_role_ix(&new.pubkey(), ROLE_OPERATOR);
        assert_mutav_err(f.send(ix, &new), MutavError::HandoverNotReady);
        accept(&mut f, ROLE_OPERATOR, &new).expect("after the delay");
        f.operator = new;
        let (res, _) = f.contribute(1_000 * BRL);
        res.expect("new operator contributes");
    }
}

#[test]
fn guardians_set_or_empty_do_not_let_others_revoke() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let operator = f.operator.insecure_clone();
    let (g, stranger) = (funded(&mut f), funded(&mut f));
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    for s in [&operator, &stranger] {
        assert_mutav_err(
            f.send(f.revoke_operator_ix(&s.pubkey()), s),
            MutavError::Unauthorized,
        );
    }
    // Two slots hold the default key. No one can sign for it, so signature
    // checks are off here: the role check alone must refuse it.
    let msg = Message::new_with_blockhash(
        &[f.revoke_operator_ix(&d)],
        Some(&f.payer.pubkey()),
        &f.svm.latest_blockhash(),
    );
    let tx = VersionedTransaction {
        signatures: vec![Default::default(); msg.header.num_required_signatures.into()],
        message: VersionedMessage::Legacy(msg),
    };
    let mut svm = std::mem::take(&mut f.svm).with_sigverify(false);
    assert_mutav_err(svm.send_transaction(tx), MutavError::Unauthorized);
    f.svm = svm;
    assert_eq!(f.config().operator, operator.pubkey());
}

/// The bound ADR 0044 accepts: a guardian being removed can still revoke,
/// also an operator that has just accepted, but cannot veto or outlast its
/// own removal.
#[test]
fn a_guardian_revokes_only_until_its_removal_activates() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let g = funded(&mut f);
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    let first = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, first.pubkey()).unwrap();
    accept(&mut f, ROLE_OPERATOR, &first).unwrap();

    let target = f.pdas.protocol;
    let remove = guardian(&f, 0, d);
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![remove]);
    f.send(ix, &admin).unwrap();
    f.send(f.revoke_operator_ix(&g.pubkey()), &g)
        .expect("revokes the operator that has just accepted");
    let next = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, next.pubkey()).unwrap();
    f.send(f.revoke_operator_ix(&g.pubkey()), &g)
        .expect("clears the next pending operator");
    assert_eq!(f.config().pending_operator, d);
    assert_mutav_err(
        f.send(f.cancel_config_change_ix(&g.pubkey(), target), &g),
        MutavError::CannotVetoOwnRemoval,
    );

    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, now + delay);
    let payer = f.payer.insecure_clone();
    f.send(f.activate_config_change_ix(target, None), &payer)
        .expect("removal activates");
    propose(&mut f, ROLE_OPERATOR, next.pubkey()).unwrap();
    assert_mutav_err(
        f.send(f.revoke_operator_ix(&g.pubkey()), &g),
        MutavError::Unauthorized,
    );
    accept(&mut f, ROLE_OPERATOR, &next).expect("the next operator stays");
    assert_eq!(f.config().operator, next.pubkey());
}

#[test]
fn set_allowlist_root_emits() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let meta = f
        .send(f.set_allowlist_root_ix(&admin.pubkey(), [7; 32]), &admin)
        .expect("set root");
    assert_eq!(f.config().investor_allowlist_root, [7; 32]);
    let ev = events::<mutav::events::AllowlistRootUpdated>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].root, [7; 32]);
}

// ===========================================================================
// revoke_pauser and the pauser handover during an incident
// ===========================================================================

#[test]
fn a_doubtful_pauser_cannot_cancel_its_own_replacement() {
    // The admin proposes revoking the pauser; the old pauser revokes the
    // operator in between and cannot veto (audit #5 NEW-P2-1). The pauser
    // handover still completes.
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let old = f.pauser.insecure_clone();
    let new = funded(&mut f);
    let target = f.pdas.protocol;
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![revoke(old.pubkey())]);
    f.send(ix, &admin).unwrap();
    f.send(f.revoke_operator_ix(&old.pubkey()), &old)
        .expect("old pauser revokes the operator");
    assert_mutav_err(
        f.send(f.cancel_config_change_ix(&old.pubkey(), target), &old),
        MutavError::CannotVetoOwnRemoval,
    );
    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, now + delay);
    let payer = f.payer.insecure_clone();
    f.send(f.activate_config_change_ix(target, None), &payer)
        .expect("revoked");
    propose(&mut f, ROLE_PAUSER, new.pubkey()).unwrap();
    accept(&mut f, ROLE_PAUSER, &new).expect("handover completes");
    assert_eq!(f.protocol().pauser, new.pubkey());
    assert_mutav_err(
        f.send(f.pause_ix(&old.pubkey()), &old),
        MutavError::Unauthorized,
    );
}

/// Audit #5 NEW-P2-1: removing or replacing a set pauser waits the config
/// delay (`RevokePauser`, then `propose_role` into the empty seat). The
/// pauser may not veto its own removal; a guardian and the admin may.
#[test]
fn replacing_the_pauser_waits_the_delay_and_only_others_veto() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let old = f.pauser.insecure_clone();
    let new = funded(&mut f);
    let g = funded(&mut f);
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]),
        &admin,
    )
    .unwrap();
    assert_mutav_err(
        f.send(f.revoke_pauser_ix(&admin.pubkey()), &admin),
        MutavError::LooseningNeedsDelay,
    );
    // Replacing the pauser at once is refused: it waits the delay too.
    let ix = f.propose_role_ix(&admin.pubkey(), ROLE_PAUSER, new.pubkey());
    assert_mutav_err(f.send(ix, &admin), MutavError::LooseningNeedsDelay);
    // A revoke bound to another key is refused at propose.
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![revoke(g.pubkey())]);
    assert_mutav_err(f.send(ix, &admin), MutavError::StaleRoleTarget);
    for vetoer in [&g, &admin] {
        let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![revoke(old.pubkey())]);
        f.send(ix, &admin).expect("propose");
        assert_mutav_err(
            f.send(
                f.activate_config_change_ix(target, None),
                &f.payer.insecure_clone(),
            ),
            MutavError::ConfigChangeNotReady,
        );
        assert_mutav_err(
            f.send(f.cancel_config_change_ix(&old.pubkey(), target), &old),
            MutavError::CannotVetoOwnRemoval,
        );
        f.send(f.cancel_config_change_ix(&vetoer.pubkey(), target), vetoer)
            .expect("another vetoer vetoes");
        assert_eq!(f.protocol().pauser, old.pubkey());
    }
    // Once expired, anyone clears it, the pauser included.
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![revoke(old.pubkey())]);
    f.send(ix, &admin).unwrap();
    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, now + delay + HANDOVER_WINDOW_SECS);
    f.send(f.cancel_config_change_ix(&old.pubkey(), target), &old)
        .expect("an expired change is cleared by anyone");
    set_time(&mut f.svm, now);
    let meta = f
        .loosen(target, vec![revoke(old.pubkey())], None)
        .expect("revoke after the delay");
    assert_eq!(fields(&meta), vec![field::PAUSER]);
    let ev = events::<mutav::events::PauserRevoked>(&meta);
    assert_eq!(ev[0].by, admin.pubkey());
    assert_eq!(f.protocol().pauser, Pubkey::default());
    propose(&mut f, ROLE_PAUSER, new.pubkey()).unwrap();
    for ix in [
        f.pause_ix(&old.pubkey()),
        f.revoke_operator_ix(&old.pubkey()),
    ] {
        assert_mutav_err(f.send(ix, &old), MutavError::Unauthorized);
    }
    // The admin still pauses; the new pauser takes over.
    f.send(f.pause_ix(&admin.pubkey()), &admin).unwrap();
    accept(&mut f, ROLE_PAUSER, &new).expect("new pauser");
    f.send(f.unpause_ix(&admin.pubkey()), &admin).unwrap();
    f.send(f.pause_ix(&new.pubkey()), &new)
        .expect("new pauser pauses");

    // With no pauser set, `revoke_pauser` clears a pending one at once;
    // only the admin calls it.
    let next = funded(&mut f);
    let pauser = f.protocol().pauser;
    f.loosen(target, vec![revoke(pauser)], None).unwrap();
    propose(&mut f, ROLE_PAUSER, next.pubkey()).unwrap();
    for k in [&new, &f.operator.insecure_clone(), &next] {
        assert_mutav_err(
            f.send(f.revoke_pauser_ix(&k.pubkey()), k),
            MutavError::Unauthorized,
        );
    }
    let meta = f.send(f.revoke_pauser_ix(&admin.pubkey()), &admin).unwrap();
    assert_eq!(fields(&meta), vec![field::PENDING_PAUSER]);
    let c = f.protocol();
    assert_eq!(
        (c.pauser, c.pending_pauser),
        (Pubkey::default(), Pubkey::default())
    );
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &next),
        MutavError::NoPendingHandover,
    );
}

/// Audit #5 NEW-P2-1: a guardian change bound to a slot's key is refused
/// at activation once that slot holds another key (here an empty slot
/// filled at once during the delay).
#[test]
fn a_stale_role_target_is_refused_at_activation() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let (g0, g1) = (funded(&mut f), funded(&mut f));
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    let ix =
        f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 0, g0.pubkey())]);
    f.send(ix, &admin)
        .expect("propose a delayed fill of slot 0");
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g1.pubkey(), d, d]),
        &admin,
    )
    .expect("slot 0 filled at once");
    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, now + delay);
    let payer = f.payer.insecure_clone();
    assert_mutav_err(
        f.send(f.activate_config_change_ix(target, None), &payer),
        MutavError::StaleRoleTarget,
    );
    assert_eq!(f.protocol().guardians, [g1.pubkey(), d, d]);
}

/// Audit #5 NEW-P2-1: with no other vetoer set, a vetoer's removal cannot
/// be vetoed by that vetoer and activates after the delay.
#[test]
fn the_last_vetoers_removal_activates_after_the_delay() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let old = f.pauser.insecure_clone();
    let g = funded(&mut f);
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    // The pauser alone (no guardian): its revocation activates.
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![revoke(old.pubkey())]);
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        f.send(f.cancel_config_change_ix(&old.pubkey(), target), &old),
        MutavError::CannotVetoOwnRemoval,
    );
    let now = clock(&f.svm).unix_timestamp;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    set_time(&mut f.svm, now + delay);
    let payer = f.payer.insecure_clone();
    f.send(f.activate_config_change_ix(target, None), &payer)
        .expect("the pauser is revoked");
    assert_eq!(f.protocol().pauser, d);
    // One guardian alone: its removal activates.
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [d, g.pubkey(), d]),
        &admin,
    )
    .unwrap();
    let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 1, d)]);
    f.send(ix, &admin).unwrap();
    assert_mutav_err(
        f.send(f.cancel_config_change_ix(&g.pubkey(), target), &g),
        MutavError::CannotVetoOwnRemoval,
    );
    let now = clock(&f.svm).unix_timestamp;
    set_time(&mut f.svm, now + delay);
    f.send(f.activate_config_change_ix(target, None), &payer)
        .expect("the guardian is removed");
    assert_eq!(f.protocol().guardians, [d; 3]);
}

/// Audit #5 R5P-1: a role param stands alone in its proposal. A bundle that
/// removes every vetoer (each unable to veto its own removal) is refused,
/// as is one removal mixed with a loosening; a lone removal stays vetoable
/// by every other vetoer and the admin.
#[test]
fn a_vetoer_change_must_stand_alone() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let pauser = f.pauser.insecure_clone();
    let (g0, g1, g2) = (funded(&mut f), funded(&mut f), funded(&mut f));
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    f.send(
        f.set_guardians_ix(&admin.pubkey(), [g0.pubkey(), g1.pubkey(), g2.pubkey()]),
        &admin,
    )
    .unwrap();
    let p = f.protocol();
    let bundle = vec![
        revoke(pauser.pubkey()),
        guardian(&f, 0, d),
        guardian(&f, 1, d),
        guardian(&f, 2, d),
        mutav::PendingParam::Protocol(ProtocolParam::FeeTakeBps(p.fee_take_bps + 100)),
        mutav::PendingParam::Protocol(ProtocolParam::MinCoverageRatioBps(p.min_coverage_ratio_bps)),
        mutav::PendingParam::Protocol(ProtocolParam::ConfigDelaySecs(p.config_delay_secs)),
    ];
    assert_eq!(bundle.len(), 7);
    for params in [
        bundle,
        vec![
            guardian(&f, 0, d),
            mutav::PendingParam::Protocol(ProtocolParam::FeeTakeBps(p.fee_take_bps + 100)),
        ],
        vec![revoke(pauser.pubkey()), guardian(&f, 0, d)],
    ] {
        let ix = f.propose_config_change_ix(&admin.pubkey(), target, params);
        assert_mutav_err(f.send(ix, &admin), MutavError::VetoerChangeMustStandAlone);
    }
    for vetoer in [&g1, &g2, &pauser, &admin] {
        let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![guardian(&f, 0, d)]);
        f.send(ix, &admin).expect("a lone removal");
        assert_mutav_err(
            f.send(f.cancel_config_change_ix(&g0.pubkey(), target), &g0),
            MutavError::CannotVetoOwnRemoval,
        );
        f.send(f.cancel_config_change_ix(&vetoer.pubkey(), target), vetoer)
            .expect("another vetoer vetoes");
    }
    assert_eq!(
        f.protocol().guardians,
        [g0.pubkey(), g1.pubkey(), g2.pubkey()]
    );
}

#[test]
fn accept_admin_clears_the_old_admins_pending_pauser_only() {
    // The old admin's pending pauser does not survive the admin handover. A
    // reserve's pending operator stays until it expires or the new admin
    // cancels it (ADR 0033 §6: `accept_admin` touches the protocol only).
    let mut f = Fixture::new();
    let (op, pa, new) = (funded(&mut f), funded(&mut f), funded(&mut f));
    propose(&mut f, ROLE_OPERATOR, op.pubkey()).unwrap();
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, pa.pubkey()).unwrap();
    let admin = f.admin.insecure_clone();
    let ix = f.propose_admin_ix(&admin.pubkey(), new.pubkey());
    f.send(ix, &admin).unwrap();
    f.wait_for_admin_delay();
    let meta = f
        .send(f.accept_admin_ix(&new.pubkey()), &new)
        .expect("accept_admin");
    let p = f.protocol();
    assert_eq!(p.admin, new.pubkey());
    assert_eq!(
        (p.pending_pauser, p.pending_pauser_expires_at),
        (Pubkey::default(), 0)
    );
    assert_eq!(f.config().pending_operator, op.pubkey());
    let ids = fields(&meta);
    assert!(ids.contains(&field::PENDING_PAUSER) && !ids.contains(&field::PENDING_OPERATOR));
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &pa),
        MutavError::NoPendingHandover,
    );
    // The old admin can no longer cancel it; the new admin can.
    let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_OPERATOR);
    assert_mutav_err(f.send(ix, &admin), MutavError::Unauthorized);
    let ix = f.cancel_pending_ix(&new.pubkey(), ROLE_OPERATOR);
    f.send(ix, &new).expect("new admin cancels");
    assert_mutav_err(
        accept(&mut f, ROLE_OPERATOR, &op),
        MutavError::NoPendingHandover,
    );
}

#[test]
fn a_pauser_handover_does_not_need_the_money_accounts() {
    let mut f = Fixture::new();
    // Freeze both money accounts: the pauser still takes its role, passing
    // neither account (`accept_role` takes none).
    let (treasury, payments) = (f.config().treasury_account, f.config().payments_account);
    f.set_frozen(&treasury, true);
    f.set_frozen(&payments, true);
    let pa = funded(&mut f);
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, pa.pubkey()).unwrap();
    accept(&mut f, ROLE_PAUSER, &pa).expect("pauser accepts without the money accounts");
    assert_eq!(f.protocol().pauser, pa.pubkey());

    // The operator needs both, the configured ones, for the ownership check
    // (ADR 0020).
    let op = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, op.pubkey()).unwrap();
    let other = f.token_account(&Pubkey::new_unique());
    let ix = f.accept_operator_ix(&op.pubkey(), &other, &payments);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidTreasuryAccount);
    let ix = f.accept_operator_ix(&op.pubkey(), &treasury, &other);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidPaymentsAccount);
    accept(&mut f, ROLE_OPERATOR, &op).expect("operator accepts with both accounts");
    assert_eq!(f.config().operator, op.pubkey());
}

// ===========================================================================
// Role distinctness across reserves (ADR 0020, ADR 0033 §6; operator-key
// markers, audit #5 AV-P2-2)
// ===========================================================================

/// Reserve 0 (the fixture's operator) and reserve 1 operated by `op1`, with
/// `pending1` pending as reserve 1's next operator.
fn two_operated_reserves() -> (Fixture, Pubkey, Pubkey) {
    let mut f = Fixture::new();
    let (op1, pending1) = (Pubkey::new_unique(), Pubkey::new_unique());
    f.add_reserve(1, op1).expect("reserve 1");
    let admin = f.admin.insecure_clone();
    let mut ix = f.propose_operator_ix(&admin.pubkey(), pending1);
    ix.accounts[2].pubkey = reserve_pda(1);
    ix.accounts[3].pubkey = Pdas::new(1).state;
    f.send(ix, &admin).expect("reserve 1 pending operator");
    assert_eq!(f.protocol().reserve_count, 2);
    (f, op1, pending1)
}

#[test]
fn protocol_roles_refuse_any_reserves_operator_or_pending_operator() {
    let (mut f, op1, pending1) = two_operated_reserves();
    let admin = f.admin.insecure_clone();
    let op0 = f.operator.pubkey();
    let d = Pubkey::default();
    for k in [op0, op1, pending1] {
        assert_mutav_err(
            propose(&mut f, ROLE_PAUSER, k),
            MutavError::RolesNotDistinct,
        );
        let ix = f.propose_admin_ix(&admin.pubkey(), k);
        assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
        for keys in [[k, d, d], [d, d, k]] {
            let ix = f.set_guardians_ix(&admin.pubkey(), keys);
            assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
        }
    }
    // A distinct key passes all three.
    let g = Pubkey::new_unique();
    f.send(f.set_guardians_ix(&admin.pubkey(), [g, d, d]), &admin)
        .expect("distinct guardian");
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, Pubkey::new_unique()).expect("distinct pauser");
    let ix = f.propose_admin_ix(&admin.pubkey(), Pubkey::new_unique());
    f.send(ix, &admin).expect("distinct admin");
}

/// A revoked or replaced operator key keeps its marker: it can never take a
/// protocol role (audit #5 AV-P2-2, b1).
#[test]
fn a_former_operator_key_can_never_take_a_protocol_role() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let old = f.operator.pubkey();
    let new_op = funded(&mut f);
    propose(&mut f, ROLE_OPERATOR, new_op.pubkey()).unwrap();
    accept(&mut f, ROLE_OPERATOR, &new_op).expect("rotated");
    assert_eq!(f.config().operator, new_op.pubkey());
    let d = Pubkey::default();
    let ix = f.propose_admin_ix(&admin.pubkey(), old);
    assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    let ix = f.set_guardians_ix(&admin.pubkey(), [old, d, d]);
    assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    revoke_pauser(&mut f);
    assert_mutav_err(
        propose(&mut f, ROLE_PAUSER, old),
        MutavError::RolesNotDistinct,
    );
    // The marker records the first reserve that named the key.
    let m = f.operator_key(&old).expect("marker");
    assert_eq!((m.key, m.first_reserve_index), (old, 0));
}

/// The remaining accounts are exactly the new keys' marker addresses.
#[test]
fn protocol_roles_pass_exactly_the_new_keys_markers() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let key = Pubkey::new_unique();
    let base = f.propose_admin_ix(&admin.pubkey(), key);
    let n = base.accounts.len();
    let marker = base.accounts[n - 1].clone();
    let other = |k: Pubkey| anchor_lang::prelude::AccountMeta::new_readonly(k, false);
    let fixed = base.accounts[..n - 1].to_vec();
    for (what, tail) in [
        ("none", vec![]),
        ("extra", vec![marker.clone(), marker.clone()]),
        (
            "another key's",
            vec![other(operator_key_pda(&Pubkey::new_unique()))],
        ),
        (
            "the operator's",
            vec![other(operator_key_pda(&f.operator.pubkey()))],
        ),
        ("not a marker", vec![other(f.pdas.config)]),
    ] {
        let mut ix = base.clone();
        ix.accounts = [fixed.clone(), tail].concat();
        let res = f.send(ix, &admin);
        assert!(res.is_err(), "{what} passed");
        assert_mutav_err(res, MutavError::InvalidParameter);
    }
    // set_guardians: one marker per set slot, in slot order.
    let (g0, g2) = (Pubkey::new_unique(), Pubkey::new_unique());
    let d = Pubkey::default();
    let mut ix = f.set_guardians_ix(&admin.pubkey(), [g0, d, g2]);
    let n = ix.accounts.len();
    ix.accounts.swap(n - 1, n - 2);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    let mut ix = f.set_guardians_ix(&admin.pubkey(), [g0, d, g2]);
    ix.accounts.pop();
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    f.send(f.set_guardians_ix(&admin.pubkey(), [g0, d, g2]), &admin)
        .expect("both markers");
    // accept: the accepting key's marker.
    let x = funded(&mut f);
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, x.pubkey()).unwrap();
    let mut ix = f.accept_role_ix(&x.pubkey(), ROLE_PAUSER);
    ix.accounts.pop();
    assert_mutav_err(f.send(ix, &x), MutavError::InvalidParameter);
    accept(&mut f, ROLE_PAUSER, &x).expect("with its marker");
}

#[test]
fn a_key_named_operator_between_propose_and_accept_is_caught_at_accept() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let (p, a) = (funded(&mut f), funded(&mut f));
    revoke_pauser(&mut f);
    propose(&mut f, ROLE_PAUSER, p.pubkey()).unwrap();
    let ix = f.propose_admin_ix(&admin.pubkey(), a.pubkey());
    f.send(ix, &admin).unwrap();
    // Reserve 1 is created with the pending pauser as its operator; the
    // pending admin is proposed as reserve 0's next operator.
    f.add_reserve(1, p.pubkey()).expect("reserve 1");
    propose(&mut f, ROLE_OPERATOR, a.pubkey()).expect("pending operator");
    assert_mutav_err(
        accept(&mut f, ROLE_PAUSER, &p),
        MutavError::RolesNotDistinct,
    );
    f.wait_for_admin_delay();
    assert_mutav_err(
        f.send(f.accept_admin_ix(&a.pubkey()), &a),
        MutavError::RolesNotDistinct,
    );
}

/// A pre-funded marker address (anyone may send lamports to it) is not a
/// marker, and `propose_operator` still creates the marker there.
#[test]
fn a_pre_funded_marker_address_is_no_marker_and_still_gets_created() {
    for lamports in [1, 890_880, 10_000_000] {
        let mut f = Fixture::new();
        let admin = f.admin.insecure_clone();
        let k = Pubkey::new_unique();
        // Below, at and above the rent-exempt minimum of an empty account.
        f.svm
            .set_account(
                operator_key_pda(&k),
                solana_account::Account {
                    lamports,
                    owner: anchor_lang::solana_program::system_program::ID,
                    ..Default::default()
                },
            )
            .unwrap();
        // Not a marker: a protocol role may take the key.
        let ix = f.propose_admin_ix(&admin.pubkey(), k);
        f.send(ix, &admin).expect("system-owned, no marker");
        let ix = f.cancel_pending_ix(&admin.pubkey(), ROLE_ADMIN);
        f.send(ix, &admin).unwrap();
        propose(&mut f, ROLE_OPERATOR, k).expect("pre-funded marker created");
        let acc = f.svm.get_account(&operator_key_pda(&k)).unwrap();
        assert_eq!(acc.owner, mutav::ID);
        assert_eq!(acc.data.len(), OPERATOR_KEY_SIZE);
        assert_eq!(f.operator_key(&k).unwrap().key, k);
        let ix = f.propose_admin_ix(&admin.pubkey(), k);
        assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    }
}

/// A second reserve with the same operator reuses its marker, unchanged.
#[test]
fn an_operator_key_is_marked_once() {
    let mut f = Fixture::new();
    let op = f.operator.pubkey();
    let before = f.svm.get_account(&operator_key_pda(&op)).unwrap();
    f.add_reserve(1, op).expect("same operator");
    assert_eq!(f.svm.get_account(&operator_key_pda(&op)).unwrap(), before);
    assert_eq!(f.operator_key(&op).unwrap().first_reserve_index, 0);
}

/// The check is O(1) in the number of reserves: with 61 reserves every role
/// change still fits one transaction (ADR 0033 §6 as corrected).
#[test]
fn role_changes_do_not_depend_on_the_reserve_count() {
    let mut f = Fixture::new();
    for i in 1..=60 {
        f.add_reserve(i, Pubkey::new_unique()).expect("reserve");
    }
    assert_eq!(f.protocol().reserve_count, 61);
    let admin = f.admin.insecure_clone();
    let gs = [
        Pubkey::new_unique(),
        Pubkey::new_unique(),
        Pubkey::new_unique(),
    ];
    f.send(f.set_guardians_ix(&admin.pubkey(), gs), &admin)
        .expect("guardians");
    let ix = f.propose_admin_ix(&admin.pubkey(), Pubkey::new_unique());
    f.send(ix, &admin).expect("admin");
}
