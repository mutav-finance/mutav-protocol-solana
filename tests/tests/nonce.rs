//! The advance-nonce refusal (ADR 0034 §3, plan §3 "N"): every admin
//! instruction takes the instructions sysvar and fails `DurableNonceRefused`
//! when the transaction advances a durable nonce, so an admin signature can
//! never be collected now and used at a later time. Fast-role, operator,
//! owner and permissionless instructions stay usable from a durable-nonce
//! transaction. A CPI caller (a Squads-style program) is covered, since the
//! sysvar lists the outer transaction.

use anchor_lang::{
    prelude::{AccountMeta, Pubkey},
    solana_program::instruction::Instruction,
    InstructionData,
};
use litesvm::types::TransactionResult;
use mutav::{constants::*, errors::MutavError, AdjustCoverArgs, ReserveParam};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_message::{Hash, Message, VersionedMessage};
use solana_signer::Signer;
use solana_system_interface::instruction::{advance_nonce_account, create_nonce_account};
use solana_transaction::versioned::VersionedTransaction;

/// Every instruction of plan §3 marked **N**, as `pilot_instructions`
/// names them (`cancel_pending` and `cancel_pending_destination` signed by
/// the admin there; a veto by the pauser or a guardian is checked in
/// `destinations.rs`).
const N_IN_PILOT_LIST: [&str; 22] = [
    "set_reserve_config",
    "set_protocol_config",
    "set_agency_exposure_limit",
    "propose_config_change",
    "withdraw_filing",
    "propose_operator",
    "propose_role",
    "cancel_pending",
    "set_guardians",
    "propose_destination",
    "cancel_pending_destination",
    "set_allowlist_root",
    "unpause",
    "revoke_pauser",
    "propose_admin",
    "accept_admin",
    "approve_claim",
    "fulfil_deposits",
    "fulfil_redeems",
    "classify_unsolicited",
    "book_unsolicited",
    "return_unsolicited",
];

/// A durable nonce account whose authority is the fixture's payer.
fn nonce_account(f: &mut Fixture) -> Pubkey {
    let nonce = Keypair::new();
    let payer = f.payer.insecure_clone();
    let ixs = create_nonce_account(
        &payer.pubkey(),
        &nonce.pubkey(),
        &payer.pubkey(),
        10_000_000,
    );
    send_ixs(&mut f.svm, &ixs, &[&payer, &nonce]).expect("create nonce account");
    nonce.pubkey()
}

/// A real durable-nonce transaction: `AdvanceNonceAccount` first, the
/// stored nonce as the blockhash, paid by the payer and signed by `signer`.
fn send_nonced(
    f: &mut Fixture,
    nonce: &Pubkey,
    ixs: &[Instruction],
    signer: &Keypair,
) -> TransactionResult {
    let payer = f.payer.insecure_clone();
    // `Versions` tag (4) ‖ `State` tag (4) ‖ authority (32) ‖ durable nonce (32).
    let data = f.svm.get_account(nonce).expect("nonce account").data;
    let durable = Hash::new_from_array(data[40..72].try_into().unwrap());
    let mut all = vec![advance_nonce_account(nonce, &payer.pubkey())];
    all.extend_from_slice(ixs);
    let msg = Message::new_with_blockhash(&all, Some(&payer.pubkey()), &durable);
    let signers: Vec<&Keypair> = if signer.pubkey() == payer.pubkey() {
        vec![&payer]
    } else {
        vec![&payer, signer]
    };
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &signers).expect("sign");
    let res = f.svm.send_transaction(tx);
    f.svm.expire_blockhash();
    res
}

fn refused(res: TransactionResult) {
    assert_mutav_err(res, MutavError::DurableNonceRefused);
}

#[test]
fn every_admin_instruction_refuses_a_durable_nonce_and_the_rest_accept_one() {
    let mut f = Fixture::new();
    let nonce = nonce_account(&mut f);
    let mut seen = Vec::new();
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        if N_IN_PILOT_LIST.contains(&name) {
            refused(send_nonced(&mut f, &nonce, &[ix.clone()], &signer));
            f.send(ix, &signer)
                .unwrap_or_else(|e| panic!("{name} without a nonce: {:?}", e.err));
            seen.push(name);
        } else {
            // Fast-role (pause, revoke_operator), operator, owner and
            // permissionless instructions.
            send_nonced(&mut f, &nonce, &[ix], &signer)
                .unwrap_or_else(|e| panic!("{name} with a nonce: {:?}", e.err));
        }
    }
    for name in N_IN_PILOT_LIST {
        assert!(seen.contains(&name), "{name} is not in pilot_instructions");
    }
}

#[test]
fn setup_and_product_instructions_refuse_a_durable_nonce() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).expect("initialize_protocol");
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();

    let ix = init_reserve_ix(&f.init_accounts(), &a, args.reserve_args(0));
    let cu = set_compute_unit_limit(INITIALIZE_COMPUTE_UNIT_LIMIT);
    refused(send_nonced(&mut f, &nonce, &[cu, ix], &admin));
    f.init_reserve(&args).expect("init_reserve");

    refused(send_nonced(
        &mut f,
        &nonce,
        &[promote_reserve_ix(&a, 0)],
        &admin,
    ));
    f.promote().expect("promote_reserve");

    let ix = f.create_product_ix(&a, product_v1());
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    f.create_product(product_v1()).expect("create_product");

    let ix = f.activate_product_ix(&a, 1, 1);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    f.activate_product(1, 1).expect("activate_product");

    // retire_product: the admin's call is refused, the pauser's (a fast
    // role) is not.
    let ix = f.retire_product_ix(&a, 1, 1);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    let pauser = f.pauser.insecure_clone();
    let ix = f.retire_product_ix(&pauser.pubkey(), 1, 1);
    send_nonced(&mut f, &nonce, &[ix], &pauser).expect("retire_product by the pauser");
    assert_eq!(f.product(1, 1).status, PRODUCT_RETIRED);
}

#[test]
fn operator_handover_and_fulfil_halt_refuse_a_durable_nonce() {
    let mut f = Fixture::new();
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();

    let ix = f.propose_operator_ix(&a, Keypair::new().pubkey());
    f.send(ix, &admin).expect("propose_operator");
    let ix = f.cancel_pending_operator_ix(&a);
    refused(send_nonced(&mut f, &nonce, &[ix.clone()], &admin));
    f.send(ix, &admin).expect("cancel_pending_operator");

    let mut s = f.state();
    s.fulfil_halted = true;
    f.write_state(&s);
    let ix = f.clear_fulfil_halt_ix(&a);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    f.clear_fulfil_halt().expect("clear_fulfil_halt");
    assert!(!f.state().fulfil_halted);
}

#[test]
fn the_admin_cancel_refuses_a_durable_nonce_and_the_owner_cancel_does_not() {
    let mut f = Fixture::new();
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();
    let inv = f.investor(10_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);

    // Deposits: the admin parks one, the owner cancels another.
    let (r, d0) = f.request_deposit(&inv, &list, 1_000 * BRL);
    r.expect("request_deposit");
    let (r, d1) = f.request_deposit(&inv, &list, 1_000 * BRL);
    r.expect("request_deposit");
    let ix = f.cancel_deposit_ix(&admin.pubkey(), &inv.pubkey(), d0, &inv.brs);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    f.admin_cancel_deposit(&inv, d0)
        .expect("admin cancel_deposit");
    let ix = f.cancel_deposit_ix(&inv.pubkey(), &inv.pubkey(), d1, &inv.brs);
    send_nonced(&mut f, &nonce, &[ix], &inv.key).expect("owner cancel_deposit");

    // Redemptions, the same way.
    f.deposit(&inv, &list, 3_000 * BRL);
    let (r, r0) = f.request_redeem(&inv, &list, 1_000 * BRL);
    r.expect("request_redeem");
    let (r, r1) = f.request_redeem(&inv, &list, 1_000 * BRL);
    r.expect("request_redeem");
    let ix = f.cancel_redeem_ix(&admin.pubkey(), &inv.pubkey(), r0, &inv.shares);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    f.admin_cancel_redeem(&inv, r0)
        .expect("admin cancel_redeem");
    let ix = f.cancel_redeem_ix(&inv.pubkey(), &inv.pubkey(), r1, &inv.shares);
    send_nonced(&mut f, &nonce, &[ix], &inv.key).expect("owner cancel_redeem");
}

#[test]
fn the_pauser_vetoes_a_cover_adjustment_from_a_durable_nonce_transaction() {
    const T0: i64 = 1_700_000_000;
    let mut f = Fixture::new();
    f.fund_reserve(40_000 * BRL);
    f.set_config(vec![ReserveParam::MaxCoverAdjustBps(450)])
        .expect("post the cap");
    set_time(&mut f.svm, T0);
    let g = f.registered(guarantee_args(unique_hash(), 6_000 * BRL, 12_000 * BRL));
    let now = T0 + 365 * 86_400;
    set_time(&mut f.svm, now);
    f.set_config(vec![ReserveParam::MaxCoverAdjustUntil(
        now + MAX_COVER_ADJUST_VALIDITY_SECS,
    )])
    .expect("date the cap");
    f.adjust_cover(AdjustCoverArgs {
        agency_key: g.k,
        agency_seq: g.s,
        covers: [6_000 * BRL + 1, 12_000 * BRL, 0, 0],
        refs_root: unique_hash(),
    })
    .expect("adjust_cover");

    let nonce = nonce_account(&mut f);
    let pauser = f.pauser.insecure_clone();
    let ix = f.cancel_cover_adjustment_ix(&pauser.pubkey(), g.k, g.s);
    send_nonced(&mut f, &nonce, &[ix], &pauser).expect("veto with a nonce");
    assert!(f.pending_adjustment(&g.k, g.s).is_none());
}

#[test]
fn the_refusal_scans_every_top_level_instruction() {
    // `AdvanceNonceAccount` that is not first does not make a durable-nonce
    // transaction, but is refused all the same (plan §3: any top-level
    // instruction).
    let mut f = Fixture::new();
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();
    let payer = f.payer.insecure_clone();
    let ixs = [
        f.unpause_ix(&admin.pubkey()),
        advance_nonce_account(&nonce, &payer.pubkey()),
    ];
    refused(send_ixs(&mut f.svm, &ixs, &[&payer, &admin]));
}

#[test]
fn a_wrong_instructions_sysvar_is_refused() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let fake = Pubkey::new_unique();
    let swap = |mut ix: Instruction| {
        let m = ix
            .accounts
            .iter_mut()
            .find(|m| m.pubkey == IX_SYSVAR)
            .expect("the sysvar account");
        m.pubkey = fake;
        ix
    };
    let ix = swap(f.unpause_ix(&admin.pubkey()));
    assert_anchor_err(
        f.send(ix, &admin),
        anchor_lang::error::ErrorCode::ConstraintAddress,
    );
    // Also where the check itself is conditional: the owner's cancel.
    let inv = f.investor(10_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    let (r, d) = f.request_deposit(&inv, &list, 1_000 * BRL);
    r.expect("request_deposit");
    let ix = swap(f.cancel_deposit_ix(&inv.pubkey(), &inv.pubkey(), d, &inv.brs));
    assert_anchor_err(
        f.send_as(ix, &inv.key),
        anchor_lang::error::ErrorCode::ConstraintAddress,
    );
}

/// `ix` called through the mock adapter's `forward`, a Squads-style CPI
/// caller.
fn forwarded(ix: Instruction) -> Instruction {
    let mut metas = vec![AccountMeta::new_readonly(mutav::ID, false)];
    metas.extend(ix.accounts);
    Instruction::new_with_bytes(
        mutav_adapter_mock::ID,
        &mutav_adapter_mock::instruction::Forward { data: ix.data }.data(),
        metas,
    )
}

#[test]
fn an_admin_call_by_cpi_sees_the_outer_transaction() {
    let mut f = Fixture::new();
    let so = std::fs::read(program_so("mutav_adapter_mock")).expect("anchor build first");
    f.svm
        .add_program(mutav_adapter_mock::ID, &so)
        .expect("deploy the mock caller");
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();

    // The pause is a fast role: allowed through the caller with a nonce.
    let ix = forwarded(f.pause_ix(&admin.pubkey()));
    send_nonced(&mut f, &nonce, &[ix], &admin).expect("pause by CPI, nonced");
    assert!(f.protocol().is_paused());

    let ix = forwarded(f.unpause_ix(&admin.pubkey()));
    refused(send_nonced(&mut f, &nonce, &[ix.clone()], &admin));
    assert!(f.protocol().is_paused());
    f.send(ix, &admin).expect("unpause by CPI");
    assert!(!f.protocol().is_paused());
}

#[test]
fn a_veto_stays_usable_from_a_durable_nonce_transaction() {
    // `cancel_pending(ROLE_ADMIN)` and `cancel_pending_destination` check
    // the nonce only when the admin signs (plan §3.2): the pauser's or a
    // guardian's veto stays fast.
    let mut f = Fixture::new();
    let nonce = nonce_account(&mut f);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let guardian = Keypair::new();
    f.svm.airdrop(&guardian.pubkey(), 1_000_000_000).unwrap();
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&a, [guardian.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    let pauser = f.pauser.insecure_clone();
    for by in [&pauser, &guardian] {
        let ix = f.propose_admin_ix(&a, Pubkey::new_unique());
        f.send(ix, &admin).unwrap();
        let ix = f.cancel_pending_ix(&by.pubkey(), ROLE_ADMIN);
        send_nonced(&mut f, &nonce, &[ix], by).expect("admin veto with a nonce");

        let new = f.token_account(&Pubkey::new_unique());
        let ix = f.propose_destination_ix(&a, DEST_PAYMENTS, &new);
        f.send(ix, &admin).unwrap();
        let ix = f.cancel_destination_ix(&by.pubkey(), DEST_PAYMENTS);
        send_nonced(&mut f, &nonce, &[ix], by).expect("destination veto with a nonce");
    }
    // The admin's own cancel of a pending admin is refused with one.
    let ix = f.propose_admin_ix(&a, Pubkey::new_unique());
    f.send(ix, &admin).unwrap();
    let ix = f.cancel_pending_ix(&a, ROLE_ADMIN);
    refused(send_nonced(&mut f, &nonce, &[ix], &admin));
    // `activate_pending_destination` is permissionless: a nonce is fine.
    let new = f.token_account(&Pubkey::new_unique());
    let ix = f.propose_destination_ix(&a, DEST_PAYMENTS, &new);
    f.send(ix, &admin).unwrap();
    let t = f.destination_at(DEST_PAYMENTS);
    set_time(&mut f.svm, t);
    let ix = f.activate_destination_ix(DEST_PAYMENTS, &new);
    let payer = f.payer.insecure_clone();
    send_nonced(&mut f, &nonce, &[ix], &payer).expect("activation with a nonce");
}
