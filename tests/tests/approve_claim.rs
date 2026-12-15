//! `approve_claim(agency_key, agency_seq, notice_ref_hash, amount,
//! expected_revision)` (spec §5.4; ADR 0021 decisions 2 and 8; plan §3.4): the reserve admin approves the exact amount a filed claim above
//! `max_claim_per_call` takes out of the reserve. Admin only, never paused,
//! never coverage-gated; moves no funds; the period cap is applied at payment.
//!
//! Test caps: R$10k per call, R$20k per 31-day window.

use anchor_lang::prelude::Pubkey;
use litesvm::types::TransactionResult;
use mutav::{
    constants::*,
    coverage::{Coverage, CoverageInputs},
    errors::MutavError,
    events::{ClaimApprovalVetoed, ClaimApproved, ClaimPaid},
    state::{ReserveConfig, VaultState},
    ReserveParam,
};
use mutav_tests::helpers::*;
use proptest::{prelude::*, test_runner::FileFailurePersistence};
use solana_keypair::Keypair;
use solana_signer::Signer;

const OVER: u64 = 10_000 * BRL + 1;

fn coverage(c: &ReserveConfig, s: &VaultState) -> Coverage {
    Coverage::compute(&CoverageInputs {
        brs_balance: s.brs_balance,
        remaining_cover_total: s.remaining_cover_total,
        coverage_ratio_bps: c.coverage_ratio_bps,
        provisions: s.provisions,
        stress_buffer: c.caps.stress_buffer,
        ..Default::default()
    })
    .unwrap()
}

/// A reserve holding exactly `capital` with one guarantee of
/// `default_cover` + `exit_cover` registered.
fn book(capital: u64, default_cover: u64, exit_cover: u64) -> (Fixture, GuaranteeArgs) {
    let mut f = Fixture::new();
    f.fund_reserve(capital);
    let args = f.registered(guarantee_args(unique_hash(), default_cover, exit_cover));
    (f, args)
}

/// A filed claim of `amount` on a reserve and guarantee of R$30k.
fn filed(amount: u64) -> (Fixture, GuaranteeArgs, Claim) {
    let (mut f, g) = book(30_000 * BRL, 30_000 * BRL, 0);
    let c = Claim::on(&g, amount);
    f.file_claim(c).expect("file");
    (f, g, c)
}

fn approve_as(f: &mut Fixture, k: &Keypair, c: Claim, amount: u64) -> TransactionResult {
    let ix = f.approve_claim_ix(&k.pubkey(), c, amount);
    f.send(ix, k)
}

// ---------------------------------------------------------------------------
// Happy path
// ---------------------------------------------------------------------------

#[test]
fn approve_claim_records_the_exact_amount_and_unlocks_pay_claim() {
    let (mut f, _, c) = filed(OVER);
    set_time(&mut f.svm, 1_760_000_000);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimCallCapExceeded);

    let state_before = f.raw_state_but_events();
    let config_before = f.raw(&f.pdas.config);
    let record_before = f.raw(&record_pda(&f.pdas.config, &c.k, c.s));
    let book_before = f.raw(&book_pda(&f.pdas.config, &c.k));
    let filing_before = f.claim_filing(&c);
    let reserve_before = f.balance(&f.pdas.reserve);

    let meta = f.approve_claim(c).expect("approve");

    // Only `approved_amount` changes, on the filing.
    let mut expected = filing_before.clone();
    expected.approved_amount = OVER;
    let x = f.claim_filing(&c);
    assert_eq!(x.approved_amount, OVER);
    assert_eq!(
        (x.status, x.provision, x.filed_at, x.flags, x._reserved),
        (
            expected.status,
            expected.provision,
            expected.filed_at,
            expected.flags,
            expected._reserved
        )
    );
    // No funds, no book: state, config, guarantee, book and reserve are
    // untouched.
    assert_eq!(f.raw_state_but_events(), state_before);
    assert_eq!(f.raw(&f.pdas.config), config_before);
    assert_eq!(f.raw(&record_pda(&f.pdas.config, &c.k, c.s)), record_before);
    assert_eq!(
        f.raw(&book_pda(&f.pdas.config, &c.k)),
        book_before,
        "not a book writer"
    );
    assert_eq!(f.balance(&f.pdas.reserve), reserve_before);

    let ev = events::<ClaimApproved>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.agency_key, e.agency_seq),
        (f.pdas.config, 1_760_000_000, c.k, c.s)
    );
    assert_eq!((e.leg, e.notice_ref_hash), (LEG_DEFAULT, c.notice));
    assert_eq!(e.revision, 0);
    assert_eq!(
        (e.amount, e.previous_amount, e.max_claim_per_call),
        (OVER, 0, 10_000 * BRL)
    );

    // The operator now pays exactly the approved amount.
    let payments = f.config().payments_account;
    let meta = f.pay_claim(c).expect("approved above the per-call cap");
    assert_eq!(f.balance(&payments), OVER);
    assert_eq!(events::<ClaimPaid>(&meta)[0].amount, OVER);
    let x = f.claim_filing(&c);
    assert_eq!(
        (x.status, x.provision, x.approved_amount, x.flags),
        (CLAIM_PAID, OVER, OVER, PAYOUT_ADMIN_PATH)
    );
}

#[test]
fn approve_claim_on_the_exit_leg() {
    let (mut f, g) = book(30_000 * BRL, 5_000 * BRL, 25_000 * BRL);
    let c = Claim::on(&g, 12_000 * BRL).leg(LEG_EXIT);
    f.file_claim(c).unwrap();
    let meta = f.approve_claim(c).unwrap();
    assert_eq!(events::<ClaimApproved>(&meta)[0].leg, LEG_EXIT);
    f.pay_claim(c).expect("approved exit-leg claim");
    assert_eq!(f.record(&g.k, g.seq()).legs[1].paid, 12_000 * BRL);
}

#[test]
fn re_approving_the_same_amount_is_idempotent() {
    let (mut f, _, c) = filed(OVER);
    f.approve_claim(c).unwrap();
    // A later identical proposal (e.g. executed twice through the multisig)
    // records the same amount and reports the previous one.
    let meta = f.approve_claim(c).expect("same amount again");
    let e = &events::<ClaimApproved>(&meta)[0];
    assert_eq!((e.amount, e.previous_amount), (OVER, OVER));
    assert_eq!(f.claim_filing(&c).approved_amount, OVER);
    f.pay_claim(c).unwrap();
}

#[test]
fn an_approval_within_the_per_call_cap_is_recorded_and_changes_nothing() {
    // At or below the cap the operator pays alone; an approval there is
    // harmless (for instance, ahead of a later lower `max_claim_per_call`).
    for amount in [BRL, 10_000 * BRL] {
        let (mut f, _, c) = filed(amount);
        f.approve_claim(c).unwrap();
        assert_eq!(f.claim_filing(&c).approved_amount, amount);
        f.pay_claim(c).expect("within the cap");
    }
}

#[test]
fn an_approval_binds_one_filing() {
    // Two filings of the same amount on the same guarantee: approving one
    // does not let the other be paid.
    let (mut f, g, a) = filed(OVER);
    let b = Claim::on(&g, OVER);
    f.file_claim(b).unwrap();
    f.approve_claim(a).unwrap();
    assert_eq!(f.claim_filing(&b).approved_amount, 0);
    assert_mutav_err(f.pay_claim(b), MutavError::ClaimCallCapExceeded);
    f.pay_claim(a).unwrap();
}

#[test]
fn an_approval_survives_a_lower_per_call_cap() {
    // The approval is of the amount, not of a cap value: the admin may move
    // `max_claim_per_call` afterwards and the approved filing still pays.
    let (mut f, _, c) = filed(OVER);
    f.approve_claim(c).unwrap();
    f.set_config(vec![ReserveParam::MaxClaimPerCall(BRL)])
        .unwrap();
    f.pay_claim(c).expect("approved exactly");
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[test]
fn approve_claim_needs_the_admin() {
    let (mut f, _, c) = filed(OVER);
    let guardian = Keypair::new();
    f.svm.airdrop(&guardian.pubkey(), 1_000_000_000).unwrap();
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).unwrap();

    // The operator files and pays; it never approves its own claim
    // (ADR 0020). Neither may the pauser, a guardian or a stranger.
    let stranger = Keypair::new();
    f.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    for k in [
        f.operator.insecure_clone(),
        f.pauser.insecure_clone(),
        guardian,
        stranger,
    ] {
        assert_mutav_err(approve_as(&mut f, &k, c, OVER), MutavError::Unauthorized);
    }
    assert_eq!(f.claim_filing(&c).approved_amount, 0);
}

#[test]
fn a_replaced_admin_cannot_approve() {
    let (mut f, _, c) = filed(OVER);
    let old = f.admin.insecure_clone();
    let new = Keypair::new();
    f.svm.airdrop(&new.pubkey(), 1_000_000_000).unwrap();
    let ix = f.propose_admin_ix(&old.pubkey(), new.pubkey());
    f.send(ix, &old).unwrap();
    f.wait_for_admin_delay();
    let ix = f.accept_admin_ix(&new.pubkey());
    f.send(ix, &new).unwrap();

    assert_mutav_err(approve_as(&mut f, &old, c, OVER), MutavError::Unauthorized);
    approve_as(&mut f, &new, c, OVER).expect("the new admin");
}

#[test]
fn approve_claim_must_name_the_exact_provision() {
    let (mut f, _, c) = filed(OVER);
    for amount in [OVER - 1, OVER + 1, 10_000 * BRL, u64::MAX] {
        let admin = f.admin.insecure_clone();
        assert_mutav_err(
            approve_as(&mut f, &admin, c, amount),
            MutavError::ExpectedAmountMismatch,
        );
    }
    // Zero is "not approved" (ADR 0019): never written as an approval.
    let admin = f.admin.insecure_clone();
    assert_mutav_err(
        approve_as(&mut f, &admin, c, 0),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.claim_filing(&c).approved_amount, 0);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimCallCapExceeded);
}

#[test]
fn approve_claim_is_bound_to_the_filing_revision() {
    // A proposal names the revision it was composed against (ADR 0021
    // decision 8). `amend_claim` is a later upgrade, so its effect (amount
    // changed, revision bumped, approval reset) is injected here.
    let (mut f, _, c) = filed(OVER);
    let admin = f.admin.insecure_clone();
    for rev in [1, u16::MAX] {
        let ix = f.approve_claim_rev_ix(&admin.pubkey(), c, OVER, rev);
        assert_mutav_err(f.send(ix, &admin), MutavError::ClaimRevisionMismatch);
    }

    // X → Y → X: the amount is X again, the revision is 2. The proposal
    // composed at revision 0 for X is stale and refused.
    let stale = f.approve_claim_rev_ix(&admin.pubkey(), c, OVER, 0);
    let mut x = f.claim_filing(&c);
    for (provision, revision) in [(OVER + 5, 1), (OVER, 2)] {
        x.provision = provision;
        x.revision = revision;
        x.approved_amount = 0;
    }
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.send(stale, &admin), MutavError::ClaimRevisionMismatch);
    assert_eq!(f.claim_filing(&c).approved_amount, 0);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimCallCapExceeded);

    // A fresh proposal at revision 2 approves it.
    let ix = f.approve_claim_rev_ix(&admin.pubkey(), c, OVER, 2);
    let meta = f.send(ix, &admin).expect("current revision");
    assert_eq!(events::<ClaimApproved>(&meta)[0].revision, 2);
    f.pay_claim(c).expect("approved at revision 2");
}

#[test]
fn approve_claim_refuses_a_filing_of_another_guarantee() {
    // Seeds: the guarantee must be `["guarantee", reserve, k, s]` and the
    // filing `["filing", reserve, k, s, notice]`, from the same arguments.
    let (mut f, _, c) = filed(OVER);
    let g2 = guarantee_args(unique_hash(), 1_000 * BRL, 0);
    f.fund_reserve(1_000 * BRL);
    let g2 = f.registered(g2);
    let admin = f.admin.insecure_clone();
    let mut ix = f.approve_claim_ix(&admin.pubkey(), c, OVER);
    let own = record_pda(&f.pdas.config, &c.k, c.s);
    let at = ix.accounts.iter().position(|m| m.pubkey == own).unwrap();
    let (k2, s2) = (g2.k, g2.seq());
    ix.accounts[at].pubkey = record_pda(&f.pdas.config, &k2, s2);
    assert_anchor_err(
        f.send(ix, &admin),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    // A guarantee address that is not this config's guarantee PDA (another
    // reserve's): the seeds check fails before the filing is read.
    let other_config = Pubkey::new_unique();
    let foreign = record_pda(&other_config, &c.k, c.s);
    let mut ix = f.approve_claim_ix(&admin.pubkey(), c, OVER);
    ix.accounts[at].pubkey = foreign;
    assert!(f.send(ix, &admin).is_err(), "foreign guarantee accepted");
    assert_eq!(f.claim_filing(&c).approved_amount, 0);
}

#[test]
fn approve_claim_needs_a_filed_claim() {
    let (mut f, g) = book(30_000 * BRL, 30_000 * BRL, 0);
    // No filing for this notice.
    assert_anchor_err(
        f.approve_claim(Claim::on(&g, OVER)),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );

    // Paid, then settled: an approval after payment is refused.
    let c = Claim::on(&g, BRL);
    f.file_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_mutav_err(f.approve_claim(c), MutavError::ClaimNotFiled);
    f.settle_payout(c, unique_hash()).unwrap();
    assert_mutav_err(f.approve_claim(c), MutavError::ClaimNotFiled);
}

#[test]
fn approve_claim_refuses_a_withdrawn_filing() {
    // `CLAIM_WITHDRAWN` is written by `withdraw_filing` (ADR 0038 d5): an
    // approval can never attach to a withdrawn filing (NEW-C).
    let (mut f, _, c) = filed(OVER);
    f.withdraw_filing(c).unwrap();
    assert_mutav_err(f.approve_claim(c), MutavError::ClaimNotFiled);
}

#[test]
fn approve_claim_refuses_unknown_layouts() {
    // Filing: newer version, unknown leg, unknown status.
    for (version, leg, status) in [
        (PROGRAM_LAYOUT_VERSION + 1, LEG_DEFAULT, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, MAX_LEGS as u8 + 1, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, 0, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, LEG_DEFAULT, CLAIM_SETTLED + 1),
    ] {
        let (mut f, _, c) = filed(OVER);
        let mut x = f.claim_filing(&c);
        (x.version, x.leg, x.status) = (version, leg, status);
        f.write_claim_filing(&c, &x);
        assert_mutav_err(f.approve_claim(c), MutavError::UnsupportedVersion);
    }
    // Guarantee with an unknown status.
    let (mut f, _, c) = filed(OVER);
    let mut r = f.record(&c.k, c.s);
    r.status = GUARANTEE_EXHAUSTED + 1;
    f.write_record(&c.k, c.s, &r);
    assert_mutav_err(f.approve_claim(c), MutavError::UnsupportedVersion);
    // A newer config is covered by `version_guard.rs` (pilot list).
}

#[test]
fn approve_claim_preserves_padding() {
    let (mut f, _, c) = filed(OVER);
    let mut x = f.claim_filing(&c);
    x._reserved = [0x3c; 20];
    f.write_claim_filing(&c, &x);
    let record = record_pda(&f.pdas.config, &c.k, c.s);
    let gg_before = f.raw(&record);
    f.approve_claim(c).unwrap();
    assert_eq!(f.claim_filing(&c)._reserved, [0x3c; 20]);
    assert_eq!(f.raw(&record), gg_before);
}

// ---------------------------------------------------------------------------
// Gates: never paused, never coverage-gated
// ---------------------------------------------------------------------------

#[test]
fn approve_claim_works_while_paused_under_covered_and_halted() {
    let (mut f, _, c) = filed(OVER);
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    s.fulfil_halted = true;
    s.remaining_cover_total += 500_000 * BRL;
    f.write_state(&s);
    f.approve_claim(c).expect("never paused, never gated");
    f.pay_claim(c).expect("and paid");
}

#[test]
fn approve_claim_works_with_the_operator_revoked() {
    // Operator-compromise recovery (ADR 0020): approvals stay with the admin;
    // the revoked operator cannot pay, a newly appointed one can.
    let (mut f, _, c) = filed(OVER);
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    f.approve_claim(c).expect("admin only");

    let old = f.operator.insecure_clone();
    let payments = f.config().payments_account;
    let ix = f.pay_claim_ix(&old.pubkey(), c, &payments);
    assert_mutav_err(f.send(ix, &old), MutavError::Unauthorized);

    let new = Keypair::new();
    f.svm.airdrop(&new.pubkey(), 1_000_000_000).unwrap();
    let admin = f.admin.insecure_clone();
    let ix = f.propose_role_ix(&admin.pubkey(), ROLE_OPERATOR, new.pubkey());
    f.send(ix, &admin).unwrap();
    f.wait_operator_handover(); // the config delay (ADR 0040)
    let ix = f.accept_role_ix(&new.pubkey(), ROLE_OPERATOR);
    f.send(ix, &new).unwrap();
    let ix = f.pay_claim_ix(&new.pubkey(), c, &payments);
    f.send(ix, &new)
        .expect("the new operator pays the approved claim");
    assert_eq!(f.balance(&payments), OVER);
}

// ---------------------------------------------------------------------------
// The period cap bounds unapproved payments only (ADR 0039, amends ADR 0021
// decision 2); every payment counts in the window
// ---------------------------------------------------------------------------

#[test]
fn an_approved_claim_skips_the_period_cap_but_counts_in_the_window() {
    // R$15k paid inside the window; an approved R$10k + 1 takes it to
    // R$25k + 1 > R$20k and still pays.
    let (mut f, g) = book(60_000 * BRL, 30_000 * BRL, 0);
    let now = clock(&f.svm).unix_timestamp;
    let t0 = now - now.rem_euclid(SECONDS_PER_DAY); // the start of today
    let g2 = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    for k in [10_000 * BRL, 5_000 * BRL] {
        let c = Claim::on(&g2, k);
        f.file_claim(c).unwrap();
        f.pay_claim(c).unwrap();
    }
    let c = Claim::on(&g, OVER);
    f.file_claim(c).unwrap();
    f.approve_claim(c)
        .expect("approval does not read the window");
    // Over the cap: the payment waits the config delay from the approval.
    f.wait_approval(&c);
    let meta = f
        .pay_claim(c)
        .expect("approved: the period cap does not refuse it");
    let window = 15_000 * BRL + OVER;
    assert_eq!(f.state().claim_window_paid(), window as u128);
    assert_eq!(events::<ClaimPaid>(&meta)[0].window_paid, window);

    // The window is above the cap: an unapproved payment of one base unit is
    // refused until the payments leave the window.
    let small = Claim::on(&g2, BRL);
    f.file_claim(small).unwrap();
    assert_mutav_err(f.pay_claim(small), MutavError::ClaimPeriodCapExceeded);
    set_time(&mut f.svm, t0 + 31 * SECONDS_PER_DAY - 1);
    assert_mutav_err(f.pay_claim(small), MutavError::ClaimPeriodCapExceeded);
    set_time(&mut f.svm, t0 + 31 * SECONDS_PER_DAY);
    f.pay_claim(small).expect("the window slid past the R$15k");
    // The approved payment was booked the day its delay ended, so it is
    // still in the window; with it the window fits the cap again.
    assert_eq!(f.state().claim_window_paid(), (OVER + BRL) as u128);
}

#[test]
fn an_approval_larger_than_the_period_cap_pays_without_a_raise() {
    // An unusually large claim needs only its approval: no cap raise.
    let (mut f, _, c) = filed(25_000 * BRL);
    let cap = f.config().caps.max_claim_per_period;
    f.approve_claim(c).unwrap();
    f.wait_approval(&c);
    f.pay_claim(c).expect("approved above the period cap");
    assert_eq!(f.config().caps.max_claim_per_period, cap);
    assert_eq!(f.state().claim_window_paid(), 25_000 * BRL as u128);
}

#[test]
fn approval_not_the_amount_decides_the_period_cap() {
    // The window is full (R$20k of R$20k). A claim at exactly the per-call
    // cap needs no approval for rule 4, but an approval of its exact amount
    // still lets it skip the period cap, and it is booked.
    let (mut f, g) = book(60_000 * BRL, 30_000 * BRL, 0);
    let g2 = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    for k in [10_000 * BRL, 10_000 * BRL] {
        let c = Claim::on(&g2, k);
        f.file_claim(c).unwrap();
        f.pay_claim(c).unwrap();
    }
    let at = Claim::on(&g, 10_000 * BRL);
    f.file_claim(at).unwrap();
    assert_mutav_err(f.pay_claim(at), MutavError::ClaimPeriodCapExceeded);
    f.approve_claim(at).unwrap();
    f.wait_approval(&at);
    f.pay_claim(at).expect("approved at the per-call cap");
    assert_eq!(f.state().claim_window_paid(), 30_000 * BRL as u128);

    // An approval of any other amount (what an amendment would leave behind
    // without its reset) is no approval: the period cap applies again.
    let c = Claim::on(&g, 5_000 * BRL);
    f.file_claim(c).unwrap();
    let mut x = f.claim_filing(&c);
    x.approved_amount = 5_000 * BRL - 1;
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimPeriodCapExceeded);
}

#[test]
fn an_approved_claim_still_meets_every_other_rule() {
    // Above the per-call cap, an approval of any other amount does not count.
    let (mut f, _, c) = filed(OVER);
    let mut x = f.claim_filing(&c);
    x.approved_amount = OVER - 1;
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimCallCapExceeded);

    // Liquid BRS: an approval does not let the reserve pay what it lacks.
    let (mut f, _, c) = filed(OVER);
    f.approve_claim(c).unwrap();
    let mut s = f.state();
    s.brs_balance = OVER - 1;
    f.write_state(&s);
    assert_mutav_err(f.pay_claim(c), MutavError::InsufficientLiquidBalance);

    // Destination: only the payments account.
    let (mut f, _, c) = filed(OVER);
    f.approve_claim(c).unwrap();
    let op = f.operator.insecure_clone();
    let stranger = f.token_account(&op.pubkey());
    let ix = f.pay_claim_ix(&op.pubkey(), c, &stranger);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidPaymentsAccount);
    f.pay_claim(c).expect("and paid to the payments account");
}

#[test]
fn approval_boundary_at_the_per_call_cap() {
    // At the cap: paid without approval. One base unit above: refused until
    // approved, then paid.
    let (mut f, g) = book(30_000 * BRL, 30_000 * BRL, 0);
    let at = Claim::on(&g, 10_000 * BRL);
    f.file_claim(at).unwrap();
    f.pay_claim(at).expect("exactly the cap, no approval");
    let over = Claim::on(&g, OVER);
    f.file_claim(over).unwrap();
    assert_mutav_err(f.pay_claim(over), MutavError::ClaimCallCapExceeded);
    f.approve_claim(over).unwrap();
    // R$10k + R$10k + 1 is over the R$20k window: the approval waits its delay.
    f.wait_approval(&over);
    f.pay_claim(over).expect("approved");
    assert_eq!(f.state().claims_paid_total, 20_000 * BRL + 1);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: Some(Box::new(FileFailurePersistence::WithSource("regressions"))), ..ProptestConfig::default() })]

    /// An approved claim above the per-call cap is never refused for the
    /// coverage gate, under-coverage or the pause (spec §1 principle 4): the
    /// approval adds no gate, only the caps, liquid BRS and a freeze stop a
    /// payment. With `over_period_cap` the claim is above the period cap
    /// too, and pays once the config delay has passed (ADR 0039).
    #[test]
    fn an_approved_claim_is_never_refused_for_coverage(
        over in 1u64..=10_000 * BRL,
        over_period_cap: bool,
        extra_cover in 0u64..=1u64 << 50,
        extra_provisions in 0u64..=1u64 << 50,
        under_covered: bool,
        under_covered_at_approval: bool,
        paused: bool,
        // Any c the program accepts (ADR 0016), and above 1.0 as a stored
        // value from an older binary, as in `pay_claim_is_never_refused_for_coverage`.
        coverage_ratio_bps in MIN_COVERAGE_RATIO_BPS..=20_000,
        stress_buffer in prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)],
        // ADR 0032: the guarantee mid-adjustment.
        pending_proposal: bool,
        adjusted_bps in prop_oneof![Just(0u64), 1u64..=1_000],
        stale_cap: bool,
    ) {
        // Above the per-call cap; within the R$20k window, or above it.
        let amount = if over_period_cap { 20_000 * BRL + over } else { 10_000 * BRL + over };
        let (mut f, g) = book(30_000 * BRL, 30_000 * BRL, 0);
        let c = Claim::on(&g, amount);
        f.file_claim(c).unwrap();
        // Pause and mode are set before the approval, so neither gate can
        // refuse `approve_claim` either.
        if paused {
            let pauser = f.pauser.insecure_clone();
            f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
        }
        if under_covered_at_approval {
            let mut s = f.state();
            s.mode = MODE_UNDER_COVERED;
            s.remaining_cover_total += extra_cover;
            f.write_state(&s);
        }
        f.approve_claim(c).unwrap();
        let (k, sq) = (g.k, g.seq());
        f.stage_adjustment(k, sq, adjusted_bps, pending_proposal, stale_cap);
        let mut cfg = f.config();
        cfg.coverage_ratio_bps = coverage_ratio_bps;
        cfg.caps.stress_buffer = stress_buffer;
        f.write_config(&cfg);
        let mut s = f.state();
        s.mode = if under_covered { MODE_UNDER_COVERED } else { MODE_NORMAL };
        if !under_covered_at_approval {
            s.remaining_cover_total += extra_cover;
        }
        s.provisions += extra_provisions;
        if under_covered {
            // Really under-covered, not only the stored flag: at c ≥ 0.10,
            // a book over 10× the liquid BRS needs more than it.
            s.remaining_cover_total = s
                .remaining_cover_total
                .max(s.brs_balance.saturating_mul(10).saturating_add(10));
        }
        f.write_state(&s);
        if under_covered {
            prop_assert!(coverage(&f.config(), &f.state()).under_covered());
        }

        if over_period_cap {
            f.wait_approval(&c);
        }
        let res = f.pay_claim(c);
        prop_assert!(res.is_ok(), "refused: {:?}", res.err().map(|e| e.err));
        prop_assert_eq!(f.state().brs_balance, s.brs_balance - amount);
    }
}

// ---------------------------------------------------------------------------
// An approval over the period cap waits the config delay, and the pauser or a
// guardian may veto it (ADR 0039 amendment)
// ---------------------------------------------------------------------------

fn funded(f: &mut Fixture) -> Keypair {
    let k = Keypair::new();
    f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
    k
}

fn veto_as(f: &mut Fixture, k: &Keypair, c: Claim) -> TransactionResult {
    let ix = f.veto_approval_ix(&k.pubkey(), c);
    f.send(ix, k)
}

/// A guardian in slot 0.
fn with_guardian(f: &mut Fixture) -> Keypair {
    let admin = f.admin.insecure_clone();
    let g = funded(f);
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
    f.send(ix, &admin).unwrap();
    g
}

#[test]
fn an_over_cap_approval_pays_only_after_the_config_delay() {
    // R$25k against a R$20k window: the approval alone does not pay at once.
    let (mut f, _, c) = filed(25_000 * BRL);
    f.approve_claim(c).unwrap();
    let now = clock(&f.svm).unix_timestamp;
    assert_eq!(f.claim_filing(&c).approved_at as i64, now);
    let ready = f.approval_ready_at(&c);
    assert_eq!(ready, now + DEFAULT_CONFIG_DELAY_SECS);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    set_time(&mut f.svm, ready - 1);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    set_time(&mut f.svm, ready);
    f.pay_claim(c).expect("after the delay");
    assert_eq!(f.state().claim_window_paid(), 25_000 * BRL as u128);
}

#[test]
fn a_pre_upgrade_approval_is_re_approved_before_an_over_cap_payment() {
    // An approval written by the binary before ADR 0039 has `approved_at`
    // = 0. Over the cap it never counts as ready, however late.
    let (mut f, _, c) = filed(25_000 * BRL);
    let mut x = f.claim_filing(&c);
    x.approved_amount = 25_000 * BRL;
    x.approved_at = 0;
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    let later = clock(&f.svm).unix_timestamp + 10 * DEFAULT_CONFIG_DELAY_SECS;
    set_time(&mut f.svm, later);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    // Re-approved: `approved_at` is set and the delay runs from it.
    f.approve_claim(c).unwrap();
    assert_eq!(i64::from(f.claim_filing(&c).approved_at), later);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    set_time(&mut f.svm, later + DEFAULT_CONFIG_DELAY_SECS);
    f.pay_claim(c)
        .expect("after the delay from the re-approval");

    // Within the cap the same pre-upgrade approval pays at once.
    let (mut f, _, c) = filed(OVER);
    let mut x = f.claim_filing(&c);
    x.approved_amount = OVER;
    x.approved_at = 0;
    f.write_claim_filing(&c, &x);
    f.pay_claim(c)
        .expect("fits the window: approved_at is not read");
}

#[test]
fn an_approval_within_the_cap_pays_at_once() {
    // R$10k + 1 into an empty R$20k window: above the per-call cap, inside
    // the period cap, so no delay.
    let (mut f, _, c) = filed(OVER);
    f.approve_claim(c).unwrap();
    f.pay_claim(c).expect("fits the window: no wait");
}

#[test]
fn a_veto_clears_the_approval_and_the_claim_is_not_paid() {
    let (mut f, _, c) = filed(25_000 * BRL);
    let guardian = with_guardian(&mut f);
    let pauser = f.pauser.insecure_clone();
    for vetoer in [&pauser, &guardian] {
        f.approve_claim(c).unwrap();
        let approved_at = f.claim_filing(&c).approved_at;
        let filing = filing_pda(&f.pdas.config, &c.k, c.s, &c.notice);
        let before = f.raw(&filing);
        let meta = veto_as(&mut f, vetoer, c).expect("veto during the delay");
        let ev = events::<ClaimApprovalVetoed>(&meta);
        assert_eq!(
            (
                ev[0].amount,
                ev[0].approved_at,
                ev[0].by,
                ev[0].notice_ref_hash
            ),
            (25_000 * BRL, approved_at, vetoer.pubkey(), c.notice)
        );
        // Only the approval changes; the filing stays filed with its provision.
        // `approved_amount` at 24..32 and `approved_at` at 136..140.
        let mut expected = before;
        expected[24..32].fill(0);
        expected[136..140].fill(0);
        assert_eq!(f.raw(&filing), expected);
        assert_eq!(f.claim_filing(&c).status, CLAIM_FILED);
        // Without a new approval the claim does not pay, even after the delay.
        set_time(
            &mut f.svm,
            i64::from(approved_at) + DEFAULT_CONFIG_DELAY_SECS,
        );
        assert_mutav_err(f.pay_claim(c), MutavError::ClaimCallCapExceeded);
        // Nothing left to veto.
        assert_mutav_err(veto_as(&mut f, vetoer, c), MutavError::ClaimNotApproved);
    }
}

#[test]
fn re_approving_after_a_veto_restarts_the_clock() {
    let (mut f, _, c) = filed(25_000 * BRL);
    let pauser = f.pauser.insecure_clone();
    let t0 = clock(&f.svm).unix_timestamp;
    f.approve_claim(c).unwrap();
    set_time(&mut f.svm, t0 + DEFAULT_CONFIG_DELAY_SECS - 10);
    veto_as(&mut f, &pauser, c).unwrap();
    let t1 = clock(&f.svm).unix_timestamp;
    f.approve_claim(c).unwrap();
    assert_eq!(i64::from(f.claim_filing(&c).approved_at), t1);
    set_time(&mut f.svm, t0 + DEFAULT_CONFIG_DELAY_SECS);
    assert_mutav_err(f.pay_claim(c), MutavError::ApprovalNotReady);
    set_time(&mut f.svm, t1 + DEFAULT_CONFIG_DELAY_SECS);
    f.pay_claim(c)
        .expect("the delay counts from the new approval");
}

#[test]
fn only_the_pauser_or_a_current_guardian_vetoes_an_approval() {
    let (mut f, _, c) = filed(25_000 * BRL);
    let guardian = with_guardian(&mut f);
    f.approve_claim(c).unwrap();
    // Not the protocol admin, the operator or a stranger.
    let (admin, op, stranger) = (
        f.admin.insecure_clone(),
        f.operator.insecure_clone(),
        funded(&mut f),
    );
    for k in [&admin, &op, &stranger] {
        assert_mutav_err(veto_as(&mut f, k, c), MutavError::Unauthorized);
    }
    // A removed guardian is no longer a vetoer.
    let d = Pubkey::default();
    let target = f.pdas.protocol;
    f.loosen(
        target,
        vec![mutav::PendingParam::Guardian {
            slot: 0,
            key: d,
            old: guardian.pubkey(),
        }],
        None,
    )
    .expect("remove the guardian after the delay");
    assert_eq!(f.protocol().guardians, [d; 3]);
    assert_mutav_err(veto_as(&mut f, &guardian, c), MutavError::Unauthorized);
    assert_ne!(f.claim_filing(&c).approved_amount, 0);
}

#[test]
fn a_veto_needs_a_filed_claim() {
    let (mut f, _, c) = filed(OVER);
    let pauser = f.pauser.insecure_clone();
    // Never approved.
    assert_mutav_err(veto_as(&mut f, &pauser, c), MutavError::ClaimNotApproved);
    // Paid: no longer filed.
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_mutav_err(veto_as(&mut f, &pauser, c), MutavError::ClaimNotFiled);
}
