//! Money destinations under a delay with veto, and the admin handover delay
//! (ADR 0034 decision 7; plan §3.2, step 3.2): `propose_destination`,
//! `activate_pending_destination`, `cancel_pending_destination` for the
//! payments account, the treasury account and the rent collector;
//! `cancel_pending(ROLE_ADMIN)` by the pauser or a guardian. The
//! money-account rules of a new payments or treasury account (ported from
//! the removed `set_payments_account` / `set_treasury_account`) are checked
//! at proposal and again at activation.

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{
        ConfigUpdated, DestinationActivated, DestinationCancelled, DestinationProposed,
        ProtocolConfigUpdated, ProtocolDestinationActivated, ProtocolDestinationCancelled,
        ProtocolDestinationProposed, ProtocolHandoverCancelled,
    },
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const KINDS: [u8; 4] = [
    DEST_PAYMENTS,
    DEST_TREASURY,
    DEST_RENT_COLLECTOR,
    DEST_COMPLIANCE,
];

/// Kinds on `ProtocolConfig` (its log and `Protocol*` events).
fn on_protocol(kind: u8) -> bool {
    matches!(kind, DEST_RENT_COLLECTOR | DEST_COMPLIANCE)
}

fn funded(f: &mut Fixture) -> Keypair {
    let k = Keypair::new();
    f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
    k
}

/// A valid new destination of `kind`.
fn fresh(f: &mut Fixture, kind: u8) -> Pubkey {
    if on_protocol(kind) {
        Pubkey::new_unique()
    } else {
        f.token_account(&Pubkey::new_unique())
    }
}

fn current(f: &Fixture, kind: u8) -> Pubkey {
    match kind {
        DEST_PAYMENTS => f.config().payments_account,
        DEST_TREASURY => f.config().treasury_account,
        DEST_COMPLIANCE => f.protocol().compliance_account,
        _ => f.protocol().rent_collector,
    }
}

fn pending(f: &Fixture, kind: u8) -> Pubkey {
    match kind {
        DEST_PAYMENTS => f.config().pending_payments_account,
        DEST_TREASURY => f.config().pending_treasury_account,
        DEST_COMPLIANCE => f.protocol().pending_compliance_account,
        _ => f.protocol().pending_rent_collector,
    }
}

fn propose(f: &mut Fixture, kind: u8, new: &Pubkey) -> litesvm::types::TransactionResult {
    let admin = f.admin.insecure_clone();
    let ix = f.propose_destination_ix(&admin.pubkey(), kind, new);
    f.send(ix, &admin)
}

fn activate(f: &mut Fixture, kind: u8, new: &Pubkey) -> litesvm::types::TransactionResult {
    // Permissionless: no signer account; the fee payer has no role.
    let ix = f.activate_destination_ix(kind, new);
    let payer = f.payer.insecure_clone();
    f.send(ix, &payer)
}

/// `(field, account)` of every `ConfigUpdated` / `ProtocolConfigUpdated`.
fn updates(meta: &litesvm::types::TransactionMetadata) -> Vec<(u16, Pubkey)> {
    events::<ConfigUpdated>(meta)
        .into_iter()
        .map(|e| (e.field, e.reserve))
        .chain(
            events::<ProtocolConfigUpdated>(meta)
                .into_iter()
                .map(|e| (e.field, e.protocol)),
        )
        .collect()
}

/// The account whose log carries `kind`'s events: the reserve for the money
/// accounts, the protocol for the rent collector.
fn log_of(f: &Fixture, kind: u8) -> Pubkey {
    if on_protocol(kind) {
        f.pdas.protocol
    } else {
        f.pdas.config
    }
}

fn ids(kind: u8) -> (u16, u16) {
    match kind {
        DEST_PAYMENTS => (field::PAYMENTS_ACCOUNT, field::PENDING_PAYMENTS),
        DEST_TREASURY => (field::TREASURY_ACCOUNT, field::PENDING_TREASURY),
        DEST_COMPLIANCE => (field::COMPLIANCE_ACCOUNT, field::PENDING_COMPLIANCE),
        _ => (field::RENT_COLLECTOR, field::PENDING_RENT_COLLECTOR),
    }
}

// ===========================================================================
// The delay
// ===========================================================================

#[test]
fn a_destination_takes_effect_48_hours_after_its_proposal_and_not_before() {
    for kind in KINDS {
        let mut f = Fixture::new();
        let old = current(&f, kind);
        let new = fresh(&mut f, kind);
        let now = clock(&f.svm).unix_timestamp;
        let meta = propose(&mut f, kind, &new).expect("propose");
        let at = now + DESTINATION_DELAY_SECS;
        assert_eq!((pending(&f, kind), f.destination_at(kind)), (new, at));
        assert_eq!(current(&f, kind), old, "kind {kind}: nothing installed yet");
        let log = log_of(&f, kind);
        assert_eq!(updates(&meta), vec![(ids(kind).1, log)]);
        let ev = if on_protocol(kind) {
            let e = &events::<ProtocolDestinationProposed>(&meta)[0];
            (e.protocol, e.kind, e.key, e.effective_at, e.expires_at)
        } else {
            let e = &events::<DestinationProposed>(&meta)[0];
            (e.reserve, e.kind, e.key, e.effective_at, e.expires_at)
        };
        let exp = at + HANDOVER_WINDOW_SECS;
        assert_eq!(ev, (log, kind, new, at, exp));
        assert_eq!(f.destination_expires_at(kind), exp);

        set_time(&mut f.svm, at - 1);
        assert_mutav_err(
            activate(&mut f, kind, &new),
            MutavError::DestinationNotReady,
        );
        assert_eq!(current(&f, kind), old);

        set_time(&mut f.svm, at);
        let meta = activate(&mut f, kind, &new).expect("activate at effective_at");
        assert_eq!(current(&f, kind), new);
        assert_eq!(
            (
                pending(&f, kind),
                f.destination_at(kind),
                f.destination_expires_at(kind)
            ),
            (Pubkey::default(), 0, 0)
        );
        assert_eq!(updates(&meta), vec![(ids(kind).0, log), (ids(kind).1, log)]);
        let ev = if on_protocol(kind) {
            let e = &events::<ProtocolDestinationActivated>(&meta)[0];
            (e.protocol, e.kind, e.old, e.new)
        } else {
            let e = &events::<DestinationActivated>(&meta)[0];
            (e.reserve, e.kind, e.old, e.new)
        };
        assert_eq!(ev, (log, kind, old, new));
        // A second activation finds nothing pending.
        assert_mutav_err(
            activate(&mut f, kind, &new),
            MutavError::NoPendingDestination,
        );
    }
}

#[test]
fn one_proposal_per_kind_at_a_time() {
    let mut f = Fixture::new();
    for kind in KINDS {
        let a = fresh(&mut f, kind);
        propose(&mut f, kind, &a).expect("first");
        let b = fresh(&mut f, kind);
        assert_mutav_err(propose(&mut f, kind, &b), MutavError::DestinationPending);
        assert_eq!(pending(&f, kind), a);
    }
    // Until it expires a ready proposal still blocks: it is activated or
    // cancelled, never silently replaced.
    let t = f.destination_expires_at(DEST_PAYMENTS);
    set_time(&mut f.svm, t);
    let b = fresh(&mut f, DEST_PAYMENTS);
    assert_mutav_err(
        propose(&mut f, DEST_PAYMENTS, &b),
        MutavError::DestinationPending,
    );
}

/// Julia, 2026-12-08: a pending destination expires 72 h after it becomes
/// ready, as a role handover does; then a new proposal replaces it without
/// a cancel.
#[test]
fn a_pending_destination_expires_72_hours_after_it_is_ready() {
    for kind in KINDS {
        // Activation at `ready + 72 h` passes.
        let mut f = Fixture::new();
        let new = fresh(&mut f, kind);
        propose(&mut f, kind, &new).unwrap();
        let ready = f.destination_at(kind);
        assert_eq!(f.destination_expires_at(kind), ready + HANDOVER_WINDOW_SECS);
        set_time(&mut f.svm, ready + HANDOVER_WINDOW_SECS);
        activate(&mut f, kind, &new).expect("activate at the expiry");
        assert_eq!(current(&f, kind), new);

        // One second later it is refused, and nothing changes.
        let mut f = Fixture::new();
        let old = current(&f, kind);
        let new = fresh(&mut f, kind);
        propose(&mut f, kind, &new).unwrap();
        let exp = f.destination_expires_at(kind);
        set_time(&mut f.svm, exp + 1);
        assert_mutav_err(activate(&mut f, kind, &new), MutavError::HandoverExpired);
        assert_eq!((current(&f, kind), pending(&f, kind)), (old, new));

        // An expired proposal is replaced without a cancel; the new one
        // runs on fresh times.
        let next = fresh(&mut f, kind);
        let now = clock(&f.svm).unix_timestamp;
        let meta = propose(&mut f, kind, &next).expect("replace an expired proposal");
        assert_eq!(updates(&meta), vec![(ids(kind).1, log_of(&f, kind))]);
        let at = now + DESTINATION_DELAY_SECS;
        assert_eq!(
            (
                pending(&f, kind),
                f.destination_at(kind),
                f.destination_expires_at(kind)
            ),
            (next, at, at + HANDOVER_WINDOW_SECS)
        );
        // The old key no longer activates; the new one does once ready.
        set_time(&mut f.svm, at);
        assert_mutav_err(activate(&mut f, kind, &new), MutavError::InvalidParameter);
        activate(&mut f, kind, &next).expect("activate the replacement");
        assert_eq!(current(&f, kind), next);
    }
}

#[test]
fn a_cancel_clears_the_expiry() {
    let mut f = Fixture::new();
    for kind in KINDS {
        let new = fresh(&mut f, kind);
        propose(&mut f, kind, &new).unwrap();
        let admin = f.admin.insecure_clone();
        let ix = f.cancel_destination_ix(&admin.pubkey(), kind);
        f.send(ix, &admin).unwrap();
        assert_eq!(
            (f.destination_at(kind), f.destination_expires_at(kind)),
            (0, 0)
        );
    }
}

#[test]
fn activation_needs_the_pending_key_and_a_known_kind() {
    let mut f = Fixture::new();
    for kind in KINDS {
        let new = fresh(&mut f, kind);
        assert_mutav_err(
            activate(&mut f, kind, &new),
            MutavError::NoPendingDestination,
        );
        propose(&mut f, kind, &new).unwrap();
        let t = f.destination_at(kind);
        set_time(&mut f.svm, t);
        let other = fresh(&mut f, kind);
        assert_mutav_err(activate(&mut f, kind, &other), MutavError::InvalidParameter);
    }
    // Kind 5 is the custody account of an external slot (ADR 0043), which
    // this reserve does not have: `tests/tests/external.rs`.
    for kind in [0, 6, u8::MAX] {
        let new = fresh(&mut f, DEST_PAYMENTS);
        assert_mutav_err(propose(&mut f, kind, &new), MutavError::InvalidParameter);
        assert_mutav_err(activate(&mut f, kind, &new), MutavError::InvalidParameter);
        let admin = f.admin.insecure_clone();
        let ix = f.cancel_destination_ix(&admin.pubkey(), kind);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    }
}

#[test]
fn money_flows_keep_the_current_account_during_the_delay() {
    let mut f = Fixture::new();
    f.fund_reserve(50_000 * BRL);
    let (payments, treasury) = (f.payments, f.treasury);
    let new_payments = f.token_account(&Pubkey::new_unique());
    let new_treasury = f.token_account(&Pubkey::new_unique());
    propose(&mut f, DEST_PAYMENTS, &new_payments).unwrap();
    propose(&mut f, DEST_TREASURY, &new_treasury).unwrap();
    let t = f.destination_at(DEST_PAYMENTS) - 1;
    set_time(&mut f.svm, t);

    // pay_claim pays the current payments account; the pending one is
    // refused.
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let c = Claim::on(&g, 100 * BRL);
    f.file_claim(c).unwrap();
    let op = f.operator.insecure_clone();
    let ix = f.pay_claim_ix(&op.pubkey(), c, &new_payments);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidPaymentsAccount);
    // Within the registration cooldown (ADR 0038 d6).
    f.approve_claim(c).unwrap();
    f.pay_claim(c).expect("pay_claim to the current account");
    assert_eq!(
        (f.balance(&payments), f.balance(&new_payments)),
        (100 * BRL, 0)
    );

    // contribute_fees sends the take to the current treasury.
    let source = f.operator_brs(1_000 * BRL);
    let mut accounts = f.fee_accounts(source);
    accounts.treasury = new_treasury;
    let ix = f.contribute_fees_ix(accounts, unique_hash(), 1_000 * BRL);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidTreasuryAccount);
    f.contribute(1_000 * BRL).0.expect("contribute_fees");
    assert_eq!(
        (f.balance(&treasury), f.balance(&new_treasury)),
        (200 * BRL, 0)
    );

    // After activation both flows follow the new accounts.
    f.install_destination(DEST_PAYMENTS, &new_payments).unwrap();
    f.install_destination(DEST_TREASURY, &new_treasury).unwrap();
    let c = Claim::on(&g, 50 * BRL);
    f.file_claim(c).unwrap();
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_eq!(f.balance(&new_payments), 50 * BRL);
    f.contribute(1_000 * BRL).0.unwrap();
    assert_eq!(f.balance(&new_treasury), 200 * BRL);
}

#[test]
fn activation_runs_the_checks_again() {
    // A payments account frozen during the delay is refused until it thaws.
    let mut f = Fixture::new();
    let new = f.token_account(&Pubkey::new_unique());
    propose(&mut f, DEST_PAYMENTS, &new).unwrap();
    let t = f.destination_at(DEST_PAYMENTS);
    set_time(&mut f.svm, t);
    f.set_frozen(&new, true);
    assert_mutav_err(
        activate(&mut f, DEST_PAYMENTS, &new),
        MutavError::InvalidPaymentsAccount,
    );
    f.set_frozen(&new, false);
    activate(&mut f, DEST_PAYMENTS, &new).expect("thawed");

    // A treasury whose owner became the operator during the delay
    // (ADR 0020).
    let mut f = Fixture::new();
    let k = funded(&mut f);
    let owned = f.token_account(&k.pubkey());
    propose(&mut f, DEST_TREASURY, &owned).unwrap();
    f.handover(ROLE_OPERATOR, &k).expect("operator handover");
    // The handover may already have moved the clock past `t`: never back.
    let t = f
        .destination_at(DEST_TREASURY)
        .max(clock(&f.svm).unix_timestamp);
    set_time(&mut f.svm, t);
    assert_mutav_err(
        activate(&mut f, DEST_TREASURY, &owned),
        MutavError::InvalidTreasuryAccount,
    );

    // A payments account installed meanwhile as the treasury.
    let mut f = Fixture::new();
    let x = f.token_account(&Pubkey::new_unique());
    propose(&mut f, DEST_PAYMENTS, &x).unwrap();
    propose(&mut f, DEST_TREASURY, &x).unwrap();
    let t = f.destination_at(DEST_TREASURY);
    set_time(&mut f.svm, t);
    activate(&mut f, DEST_TREASURY, &x).expect("treasury first");
    assert_mutav_err(
        activate(&mut f, DEST_PAYMENTS, &x),
        MutavError::InvalidParameter,
    );
}

// ===========================================================================
// The veto
// ===========================================================================

#[test]
fn the_admin_the_pauser_and_each_guardian_may_veto() {
    let mut f = Fixture::new();
    let gs = [funded(&mut f), funded(&mut f), funded(&mut f)];
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [gs[0].pubkey(), gs[1].pubkey(), gs[2].pubkey()],
    );
    f.send(ix, &admin).unwrap();
    let pauser = f.pauser.insecure_clone();
    let vetoers = [&admin, &pauser, &gs[0], &gs[1], &gs[2]];
    for kind in KINDS {
        for by in vetoers {
            let new = fresh(&mut f, kind);
            propose(&mut f, kind, &new).unwrap();
            let ix = f.cancel_destination_ix(&by.pubkey(), kind);
            let meta = f.send(ix, by).expect("veto");
            assert_eq!(
                (pending(&f, kind), f.destination_at(kind)),
                (Pubkey::default(), 0)
            );
            let log = log_of(&f, kind);
            assert_eq!(updates(&meta), vec![(ids(kind).1, log)]);
            let ev = if on_protocol(kind) {
                let e = &events::<ProtocolDestinationCancelled>(&meta)[0];
                (e.protocol, e.kind, e.key, e.by)
            } else {
                let e = &events::<DestinationCancelled>(&meta)[0];
                (e.reserve, e.kind, e.key, e.by)
            };
            assert_eq!(ev, (log, kind, new, by.pubkey()));
            let t = clock(&f.svm).unix_timestamp + DESTINATION_DELAY_SECS;
            set_time(&mut f.svm, t);
            assert_mutav_err(
                activate(&mut f, kind, &new),
                MutavError::NoPendingDestination,
            );
        }
    }
}

#[test]
fn a_stranger_or_the_operator_may_not_veto() {
    let mut f = Fixture::new();
    let stranger = funded(&mut f);
    let operator = f.operator.insecure_clone();
    for kind in KINDS {
        let new = fresh(&mut f, kind);
        propose(&mut f, kind, &new).unwrap();
        for by in [&stranger, &operator] {
            let ix = f.cancel_destination_ix(&by.pubkey(), kind);
            assert_mutav_err(f.send(ix, by), MutavError::Unauthorized);
        }
        assert_eq!(pending(&f, kind), new);
    }
    // The pauser may; a second veto finds nothing pending.
    let pauser = f.pauser.insecure_clone();
    for kind in KINDS {
        let ix = f.cancel_destination_ix(&pauser.pubkey(), kind);
        f.send(ix, &pauser).unwrap();
        let ix = f.cancel_destination_ix(&pauser.pubkey(), kind);
        assert_mutav_err(f.send(ix, &pauser), MutavError::NoPendingDestination);
    }
}

// ===========================================================================
// The admin handover delay and its veto
// ===========================================================================

#[test]
fn the_pauser_and_each_guardian_may_veto_a_pending_admin() {
    let mut f = Fixture::new();
    let gs = [funded(&mut f), funded(&mut f), funded(&mut f)];
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let ix = f.set_guardians_ix(&a, [gs[0].pubkey(), gs[1].pubkey(), gs[2].pubkey()]);
    f.send(ix, &admin).unwrap();
    let pauser = f.pauser.insecure_clone();
    let new = funded(&mut f);
    for by in [&pauser, &gs[0], &gs[1], &gs[2], &admin] {
        let ix = f.propose_admin_ix(&a, new.pubkey());
        f.send(ix, &admin).unwrap();
        let ix = f.cancel_pending_ix(&by.pubkey(), ROLE_ADMIN);
        let meta = f.send(ix, by).expect("veto the admin handover");
        let p = f.protocol();
        assert_eq!(
            (
                p.pending_admin,
                p.pending_admin_ready_at,
                p.pending_admin_expires_at
            ),
            (Pubkey::default(), 0, 0)
        );
        let e = &events::<ProtocolHandoverCancelled>(&meta)[0];
        assert_eq!(
            (e.role, e.key, e.by),
            (ROLE_ADMIN, new.pubkey(), by.pubkey())
        );
        let t = clock(&f.svm).unix_timestamp + ADMIN_HANDOVER_DELAY_SECS;
        set_time(&mut f.svm, t);
        assert_mutav_err(
            f.send(f.accept_admin_ix(&new.pubkey()), &new),
            MutavError::NoPendingHandover,
        );
    }
    assert_eq!(f.protocol().admin, a);
}

#[test]
fn only_the_admin_cancels_a_pending_pauser_and_strangers_veto_nothing() {
    let mut f = Fixture::new();
    let g = funded(&mut f);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&a, [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    let pauser = f.pauser.insecure_clone();
    let stranger = funded(&mut f);
    let operator = f.operator.insecure_clone();

    // A pauser never cancels its own replacement; nor does a guardian. The
    // seat is emptied first (audit #5 NEW-P2-1): the old pauser stays a
    // stranger to the pending one.
    let (target, old) = (f.pdas.protocol, f.protocol().pauser);
    f.loosen(
        target,
        vec![mutav::PendingParam::RevokePauser { old }],
        None,
    )
    .unwrap();
    let next = Pubkey::new_unique();
    let ix = f.propose_role_ix(&a, ROLE_PAUSER, next);
    f.send(ix, &admin).unwrap();
    for by in [&pauser, &g, &stranger, &operator] {
        let ix = f.cancel_pending_ix(&by.pubkey(), ROLE_PAUSER);
        assert_mutav_err(f.send(ix, by), MutavError::Unauthorized);
    }
    assert_eq!(f.protocol().pending_pauser, next);

    // Neither a stranger nor the operator vetoes a pending admin.
    let ix = f.propose_admin_ix(&a, Pubkey::new_unique());
    f.send(ix, &admin).unwrap();
    for by in [&stranger, &operator] {
        let ix = f.cancel_pending_ix(&by.pubkey(), ROLE_ADMIN);
        assert_mutav_err(f.send(ix, by), MutavError::Unauthorized);
    }
    assert_ne!(f.protocol().pending_admin, Pubkey::default());
    // An unknown role stays `InvalidParameter` for the admin.
    let ix = f.cancel_pending_ix(&a, 9);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
}

// ===========================================================================
// The proposal's checks (ported from set_payments_account /
// set_treasury_account)
// ===========================================================================

#[test]
fn payments_destination_rules() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let treasury = f.treasury;
    let refused = |f: &mut Fixture, acct: &Pubkey, err: MutavError| {
        let ix = f.propose_destination_ix(&a, DEST_PAYMENTS, acct);
        assert_mutav_err(f.send(ix, &admin), err);
    };

    // Equal to the treasury.
    refused(&mut f, &treasury, MutavError::InvalidParameter);
    // Owned by the MUTAV capital wallet.
    let owned = f.token_account(&f.mutav_capital_wallet.pubkey());
    refused(&mut f, &owned, MutavError::InvalidParameter);
    // Owned by the operator (ADR 0020).
    let owned = f.token_account(&f.operator.pubkey());
    refused(&mut f, &owned, MutavError::InvalidPaymentsAccount);
    // A reserve account (owned by the vault authority).
    for acct in [f.pdas.claims, f.pdas.reserve, f.pdas.unsolicited] {
        refused(&mut f, &acct, MutavError::InvalidParameter);
    }
    // Wrong mint.
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let wrong = create_token_account(
        &mut f.svm,
        &payer,
        &other_mint,
        &Pubkey::new_unique(),
        &TOKEN_PROGRAM,
    );
    refused(&mut f, &wrong, MutavError::InvalidMint);
    // Not a token account at all.
    refused(
        &mut f,
        &Pubkey::new_unique(),
        MutavError::InvalidPaymentsAccount,
    );
    let mint = f.reserve_mint;
    refused(&mut f, &mint, MutavError::InvalidPaymentsAccount);

    // A treasury account other than the configured one.
    let new_payments = f.token_account(&Pubkey::new_unique());
    let mut ix = f.propose_destination_ix(&a, DEST_PAYMENTS, &new_payments);
    assert_eq!(ix.accounts[5].pubkey, treasury);
    ix.accounts[5].pubkey = f.token_account(&Pubkey::new_unique());
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidTreasuryAccount);
    assert_eq!(f.destination_at(DEST_PAYMENTS), 0);

    // Valid.
    f.install_destination(DEST_PAYMENTS, &new_payments)
        .expect("install");
    assert_eq!(f.config().payments_account, new_payments);
}

#[test]
fn treasury_destination_rules() {
    let mut f = Fixture::new();
    f.inject_shares(1_000 * BRL);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let payments = f.payments;
    let refused = |f: &mut Fixture, acct: &Pubkey, err: MutavError| {
        let ix = f.propose_destination_ix(&a, DEST_TREASURY, acct);
        assert_mutav_err(f.send(ix, &admin), err);
    };

    refused(&mut f, &payments, MutavError::InvalidParameter);
    let owned = f.token_account(&f.mutav_capital_wallet.pubkey());
    refused(&mut f, &owned, MutavError::InvalidParameter);
    let owned = f.token_account(&f.operator.pubkey());
    refused(&mut f, &owned, MutavError::InvalidTreasuryAccount);
    for acct in [f.pdas.claims, f.pdas.reserve, f.pdas.unsolicited] {
        refused(&mut f, &acct, MutavError::InvalidParameter);
    }
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let wrong = create_token_account(
        &mut f.svm,
        &payer,
        &other_mint,
        &Pubkey::new_unique(),
        &TOKEN_PROGRAM,
    );
    refused(&mut f, &wrong, MutavError::InvalidMint);

    // A payments account other than the configured one.
    let new_treasury = f.token_account(&Pubkey::new_unique());
    let mut ix = f.propose_destination_ix(&a, DEST_TREASURY, &new_treasury);
    assert_eq!(ix.accounts[5].pubkey, payments);
    ix.accounts[5].pubkey = f.token_account(&Pubkey::new_unique());
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidPaymentsAccount);

    // Valid; the fee take follows the new treasury.
    f.install_destination(DEST_TREASURY, &new_treasury)
        .expect("install");
    assert_eq!(f.config().treasury_account, new_treasury);
    f.contribute(1_000 * BRL).0.expect("contribute");
    assert_eq!(f.balance(&new_treasury), 200 * BRL);
}

/// The rent collector and the compliance account (audit #5 R5T-2): any
/// account but the default key and this program's own.
#[test]
fn protocol_destination_rules() {
    for kind in [DEST_RENT_COLLECTOR, DEST_COMPLIANCE] {
        let mut f = Fixture::new();
        let admin = f.admin.insecure_clone();
        let a = admin.pubkey();
        for acct in [
            Pubkey::default(),
            f.pdas.config,
            f.pdas.protocol,
            f.pdas.state,
        ] {
            let ix = f.propose_destination_ix(&a, kind, &acct);
            assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
        }
        // A wallet (system account) is accepted; a token account only as
        // the rent collector.
        let wallet = funded(&mut f);
        f.install_destination(kind, &wallet.pubkey())
            .expect("wallet");
        assert_eq!(current(&f, kind), wallet.pubkey());
        if kind == DEST_RENT_COLLECTOR {
            let token = f.token_account(&Pubkey::new_unique());
            f.install_destination(kind, &token).expect("token account");
            assert_eq!(current(&f, kind), token);
        }
        // Kinds 3 and 4 do not touch the reserve's money accounts.
        assert_eq!(
            (f.config().payments_account, f.config().treasury_account),
            (f.payments, f.treasury)
        );
    }
}

/// The compliance account (audit #5 delta re-review): a wallet owned by the
/// system program, never funded included, that has never been an operator
/// key; `other_account` is its `["operator_key", key]` marker. Checked at
/// proposal and again at activation.
#[test]
fn compliance_destination_rules() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    // A token account, or a mint (other program-owned accounts): refused.
    let token = f.token_account(&Pubkey::new_unique());
    for acct in [token, f.reserve_mint] {
        let ix = f.propose_destination_ix(&a, DEST_COMPLIANCE, &acct);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    }
    // A key marked as an operator (the current one): refused.
    let op = f.operator.pubkey();
    let ix = f.propose_destination_ix(&a, DEST_COMPLIANCE, &op);
    assert_mutav_err(f.send(ix, &admin), MutavError::RolesNotDistinct);
    // The wrong marker address: refused.
    let wallet = funded(&mut f).pubkey();
    let mut ix = f.propose_destination_ix(&a, DEST_COMPLIANCE, &wallet);
    let marker = operator_key_pda(&wallet);
    for m in ix.accounts.iter_mut().filter(|m| m.pubkey == marker) {
        m.pubkey = operator_key_pda(&op);
    }
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    // A wallet, funded or never funded: accepted.
    f.install_destination(DEST_COMPLIANCE, &wallet)
        .expect("funded wallet");
    let absent = Pubkey::new_unique();
    f.install_destination(DEST_COMPLIANCE, &absent)
        .expect("never-funded wallet");
    assert_eq!(f.protocol().compliance_account, absent);

    // A wallet that becomes an operator during the delay is refused at
    // activation.
    let k = funded(&mut f);
    let ix = f.propose_destination_ix(&a, DEST_COMPLIANCE, &k.pubkey());
    f.send(ix, &admin).expect("propose");
    f.handover(ROLE_OPERATOR, &k).expect("operator handover");
    // The handover may already have moved the clock past `t`: never back.
    let t = f
        .destination_at(DEST_COMPLIANCE)
        .max(clock(&f.svm).unix_timestamp);
    set_time(&mut f.svm, t);
    assert_mutav_err(
        activate(&mut f, DEST_COMPLIANCE, &k.pubkey()),
        MutavError::RolesNotDistinct,
    );
}
