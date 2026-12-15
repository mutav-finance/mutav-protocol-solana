//! Unsolicited money and backstops (ADR 0024, ADR 0022; layout pass 2.13):
//! `skim`, `classify_unsolicited`, `book_unsolicited`, `return_unsolicited`.

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{UnsolicitedBooked, UnsolicitedClassified, UnsolicitedReturned, UnsolicitedSkimmed},
    UnsolicitedSource,
};
use mutav_tests::helpers::{
    mints::{create_token2022_account, create_token2022_mint},
    *,
};
use solana_keypair::Keypair;
use solana_signer::Signer;

use UnsolicitedSource::*;

/// A reserve of 100,000 BRS behind 100,000 shares (NAV 1.0).
fn funded() -> Fixture {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    f.fund_reserve_to(100_000 * BRL);
    f
}

fn admin(f: &Fixture) -> Keypair {
    f.admin.insecure_clone()
}

/// A stranger sends `amount` BRS straight to `reserve`, and anyone skims it.
fn stray_to_unsolicited(f: &mut Fixture, amount: u64) {
    let reserve = f.pdas.reserve;
    f.mint_brs(&reserve, amount);
    f.skim(SKIM_RESERVE).expect("skim");
}

// ---------------------------------------------------------------------------
// skim
// ---------------------------------------------------------------------------

#[test]
fn skim_moves_the_reserve_surplus_and_leaves_nav_alone() {
    let mut f = funded();
    let (nav, s0) = (f.nav(), f.state());
    let reserve = f.pdas.reserve;
    f.mint_brs(&reserve, 7 * BRL);
    let meta = f.skim(SKIM_RESERVE).expect("skim");
    assert_eq!(f.balance(&reserve), s0.brs_balance);
    assert_eq!(f.balance(&f.pdas.unsolicited), 7 * BRL);
    assert_eq!((f.state().brs_balance, f.nav()), (s0.brs_balance, nav));
    let ev = events::<UnsolicitedSkimmed>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].account,
            ev[0].source,
            ev[0].amount,
            ev[0].unsolicited_after
        ),
        (SKIM_RESERVE, reserve, 7 * BRL, 7 * BRL)
    );
    // Nothing left: a second skim is refused.
    assert_mutav_err(f.skim(SKIM_RESERVE), MutavError::NothingToSkim);
}

#[test]
fn skim_keeps_escrowed_deposits_and_takes_only_the_surplus() {
    let mut f = Fixture::new();
    f.fund_reserve_to(50_000 * BRL);
    let inv = f.investor(5_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.request_deposit(&inv, &list, 2_000 * BRL)
        .0
        .expect("request");
    let pd = f.pdas.pending_deposits;
    assert_mutav_err(f.skim(SKIM_PENDING_DEPOSITS), MutavError::NothingToSkim);
    f.mint_brs(&pd, 3 * BRL);
    f.skim(SKIM_PENDING_DEPOSITS).expect("skim");
    assert_eq!(f.balance(&pd), 2_000 * BRL);
    assert_eq!(f.state().pending_deposits_total, 2_000 * BRL);
    assert_eq!(f.balance(&f.pdas.unsolicited), 3 * BRL);
}

#[test]
fn skim_takes_the_claims_surplus() {
    let mut f = funded();
    let claims = f.pdas.claims;
    assert_mutav_err(f.skim(SKIM_CLAIMS), MutavError::NothingToSkim);
    f.mint_brs(&claims, 4);
    f.skim(SKIM_CLAIMS).expect("skim");
    assert_eq!((f.balance(&claims), f.balance(&f.pdas.unsolicited)), (0, 4));
}

#[test]
fn skim_refuses_frozen_accounts_wrong_accounts_and_unknown_kinds() {
    let mut f = funded();
    let (reserve, unsolicited) = (f.pdas.reserve, f.pdas.unsolicited);
    f.mint_brs(&reserve, 5);
    f.set_frozen(&reserve, true);
    assert_mutav_err(f.skim(SKIM_RESERVE), MutavError::ReserveFrozen);
    f.set_frozen(&reserve, false);
    f.set_frozen(&unsolicited, true);
    assert_mutav_err(f.skim(SKIM_RESERVE), MutavError::ReserveFrozen);
    f.set_frozen(&unsolicited, false);

    let payer = f.payer.insecure_clone();
    // The account named by `account` is pinned.
    let ix = f.skim_ix(SKIM_CLAIMS, reserve);
    assert_mutav_err(f.send(ix, &payer), MutavError::InvalidParameter);
    let ix = f.skim_ix(3, reserve);
    assert_mutav_err(f.send(ix, &payer), MutavError::InvalidParameter);
    // The income inbox is never skimmed: it is classified by the admin.
    let ix = f.skim_ix(SKIM_RESERVE, f.income_inbox());
    assert_mutav_err(f.send(ix, &payer), MutavError::InvalidParameter);

    // Not paused.
    let ix = f.pause_ix(&f.admin.pubkey());
    let a = admin(&f);
    f.send(ix, &a).expect("pause");
    f.skim(SKIM_RESERVE).expect("skim while paused");
}

// ---------------------------------------------------------------------------
// classify_unsolicited
// ---------------------------------------------------------------------------

/// The runbook order: the operator sweeps the issuer statement first; what
/// is left in the inbox is unsolicited, and the admin classifies it.
#[test]
fn classify_moves_what_the_statement_left_in_the_inbox() {
    let mut f = funded();
    f.pay_income(1_000 * BRL);
    f.pay_income(5 * BRL); // a stranger's transfer to the same account
    f.sweep(1_000 * BRL).0.expect("sweep the statement");
    let brs = f.state().brs_balance;
    assert_mutav_err(
        f.classify_unsolicited(5 * BRL + 1),
        MutavError::IncomeExceedsInbox,
    );
    let meta = f.classify_unsolicited(5 * BRL).expect("classify");
    assert_eq!(f.balance(&f.income_inbox()), 0);
    assert_eq!(f.balance(&f.pdas.unsolicited), 5 * BRL);
    assert_eq!(f.state().brs_balance, brs, "nothing booked");
    let ev = events::<UnsolicitedClassified>(&meta);
    assert_eq!(
        (ev[0].amount, ev[0].inbox_after, ev[0].unsolicited_after),
        (5 * BRL, 0, 5 * BRL)
    );
}

#[test]
fn classify_refuses_zero_a_stranger_and_a_frozen_inbox() {
    let mut f = funded();
    f.pay_income(5 * BRL);
    assert_mutav_err(f.classify_unsolicited(0), MutavError::InvalidParameter);
    let op = f.operator.insecure_clone();
    let ix = f.classify_unsolicited_ix(&op.pubkey(), 5 * BRL);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    let inbox = f.income_inbox();
    f.set_frozen(&inbox, true);
    assert_mutav_err(f.classify_unsolicited(5 * BRL), MutavError::ReserveFrozen);
}

// ---------------------------------------------------------------------------
// book_unsolicited
// ---------------------------------------------------------------------------

#[test]
fn book_unsolicited_raises_nav_with_no_shares_and_no_take() {
    let mut f = funded();
    stray_to_unsolicited(&mut f, 1_000 * BRL);
    let (supply, treasury) = (f.share_supply(), f.balance(&f.treasury));
    let (res, r) = f.book_unsolicited(1_000 * BRL, INCOME_KIND_UNSOLICITED);
    let meta = res.expect("book");
    let s = f.state();
    assert_eq!(s.brs_balance, 101_000 * BRL);
    assert_eq!((s.unsolicited_total, s.backstop_total), (1_000 * BRL, 0));
    assert_eq!((s.income_total, s.fees_in_total), (0, 0));
    assert_eq!(s.inflow_nav, NAV_SCALE / 100);
    assert_eq!(f.share_supply(), supply, "no shares minted");
    assert_eq!(f.balance(&f.treasury), treasury, "no take");
    assert_eq!(f.nav(), NAV_SCALE + NAV_SCALE / 100);
    assert_eq!(f.balance(&f.pdas.reserve), s.brs_balance);
    assert_eq!(f.balance(&f.pdas.unsolicited), 0);
    let rc = f.unsolicited_receipt(&r);
    assert_eq!(
        (rc.kind, rc.gross, rc.take, rc.net, rc.period),
        (INCOME_KIND_UNSOLICITED, 1_000 * BRL, 0, 1_000 * BRL, 0)
    );
    let ev = events::<UnsolicitedBooked>(&meta);
    assert_eq!(
        (ev[0].kind, ev[0].amount, ev[0].ref_hash, ev[0].brs_balance),
        (INCOME_KIND_UNSOLICITED, 1_000 * BRL, r, s.brs_balance)
    );
    assert_share_identity(&f.state());
}

#[test]
fn a_reference_books_once_whatever_its_kind() {
    let mut f = funded();
    stray_to_unsolicited(&mut f, 10 * BRL);
    let a = admin(&f);
    let r = unique_hash();
    let ix = f.book_unsolicited_ix(&a.pubkey(), 4 * BRL, r, INCOME_KIND_BACKSTOP);
    f.send(ix, &a).expect("book");
    for kind in [INCOME_KIND_BACKSTOP, INCOME_KIND_UNSOLICITED] {
        let ix = f.book_unsolicited_ix(&a.pubkey(), 4 * BRL, r, kind);
        assert_already_in_use(f.send(ix, &a));
    }
    // Audit #5 R5P-7: bookings have their own receipt namespace, so an
    // issuer statement of the same reference still sweeps, and its receipt
    // is a different account.
    f.pay_income(BRL);
    let ix = f.sweep_income_ix(f.income_accounts(), r, PERIOD, BRL);
    let op = f.operator.insecure_clone();
    f.send(ix, &op)
        .expect("a statement is not blocked by a booking");
    assert_ne!(
        income_receipt_pda(&f.pdas.config, &r),
        unsolicited_receipt_pda(&f.pdas.config, &r)
    );
    assert_eq!(f.income_receipt(&r).kind, INCOME_KIND_ISSUER_STATEMENT);
    assert_eq!(f.unsolicited_receipt(&r).kind, INCOME_KIND_BACKSTOP);
}

#[test]
fn a_large_backstop_is_a_verified_inflow_for_the_nav_guard() {
    let mut f = funded();
    // 50% of the reserve, far above `max_nav_move_bps` (1%).
    f.fund_unsolicited(50_000 * BRL);
    let (res, r) = f.book_unsolicited(50_000 * BRL, INCOME_KIND_BACKSTOP);
    res.expect("backstop");
    let s = f.state();
    assert_eq!((s.backstop_total, s.unsolicited_total), (50_000 * BRL, 0));
    assert_eq!(f.unsolicited_receipt(&r).kind, INCOME_KIND_BACKSTOP);
    f.refresh().expect("refresh");
    let s = f.state();
    assert!(!s.fulfil_halted, "a backstop never trips the guard");
    assert_eq!(s.nav_per_share, NAV_SCALE * 3 / 2);
}

#[test]
fn unsolicited_waits_for_shares_and_a_backstop_does_not() {
    // A fresh reserve holds only the locked minimum shares (ADR 0038 d1).
    let mut f = Fixture::new();
    assert_eq!(f.state().shares_outstanding, LOCKED_MIN_SHARES);
    f.fund_unsolicited(1_000 * BRL);
    let (res, _) = f.book_unsolicited(500 * BRL, INCOME_KIND_UNSOLICITED);
    assert_mutav_err(res, MutavError::NoSharesOutstanding);
    // Wind-down: a backstop is accepted at the lock (founders, 2026-12-09).
    let brs = f.state().brs_balance;
    let (res, _) = f.book_unsolicited(500 * BRL, INCOME_KIND_BACKSTOP);
    res.expect("backstop at the lock");
    assert_eq!(f.state().brs_balance, brs + 500 * BRL);
    // Guarantee fees stay refused there.
    let (res, _) = f.contribute(1_000 * BRL);
    assert_mutav_err(res, MutavError::NoSharesOutstanding);
}

/// A wound-down reserve (only the locked shares) with an open provision it
/// cannot pay: MUTAV books a backstop and the claim is paid. The same
/// amount as unsolicited money, and guarantee fees, stay refused there.
#[test]
fn a_wound_down_reserve_takes_a_backstop_and_pays_its_last_claim() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    // Partial coverage (c = 0.25): 4,000 BRS back 10,000 of cover.
    let mut c = f.config();
    c.coverage_ratio_bps = 2_500;
    f.write_config(&c);
    f.fund_reserve_brs(4_000 * BRL);
    let k = unique_agency_key();
    f.ready_to_register(k);
    f.register_layout(layout_args(k, 0, [10_000 * BRL, 0, 0, 0]))
        .expect("register");
    assert_eq!(f.state().shares_outstanding, LOCKED_MIN_SHARES);
    // Past the post-registration claim cooldown.
    set_time(&mut f.svm, 1_770_000_000);
    let c = Claim::at(k, 0, 5_000 * BRL);
    f.file_claim(c).expect("file");
    assert_mutav_err(f.pay_claim(c), MutavError::InsufficientLiquidBalance);

    let short = 5_000 * BRL - f.state().brs_balance;
    f.fund_unsolicited(2 * short);
    let (res, _) = f.book_unsolicited(short, INCOME_KIND_UNSOLICITED);
    assert_mutav_err(res, MutavError::NoSharesOutstanding);
    let (res, _) = f.contribute(short);
    assert_mutav_err(res, MutavError::NoSharesOutstanding);
    let (res, _) = f.book_unsolicited(short, INCOME_KIND_BACKSTOP);
    res.expect("a backstop at the lock");
    assert_eq!(f.state().backstop_total, short);
    f.pay_claim(c).expect("the last claim is paid");
    let s = f.state();
    assert_eq!((s.brs_balance, s.provisions), (0, 0));
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES);
    assert_share_identity(&f.state());
}

#[test]
fn book_refuses_other_kinds_bad_amounts_strangers_and_freezes() {
    let mut f = funded();
    stray_to_unsolicited(&mut f, 10 * BRL);
    for kind in [INCOME_KIND_ISSUER_STATEMENT, INCOME_KIND_FEE, 4, u8::MAX] {
        let (res, _) = f.book_unsolicited(BRL, kind);
        assert_mutav_err(res, MutavError::InvalidIncomeKind);
    }
    let (res, _) = f.book_unsolicited(0, INCOME_KIND_UNSOLICITED);
    assert_mutav_err(res, MutavError::InvalidParameter);
    let (res, _) = f.book_unsolicited(10 * BRL + 1, INCOME_KIND_UNSOLICITED);
    assert_mutav_err(res, MutavError::UnsolicitedExceedsBalance);
    let op = f.operator.insecure_clone();
    let ix = f.book_unsolicited_ix(&op.pubkey(), BRL, unique_hash(), INCOME_KIND_BACKSTOP);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    let reserve = f.pdas.reserve;
    f.set_frozen(&reserve, true);
    let (res, _) = f.book_unsolicited(BRL, INCOME_KIND_BACKSTOP);
    assert_mutav_err(res, MutavError::ReserveFrozen);
    f.set_frozen(&reserve, false);
    // Not paused.
    let ix = f.pause_ix(&f.admin.pubkey());
    let a = admin(&f);
    f.send(ix, &a).expect("pause");
    f.book_unsolicited(BRL, INCOME_KIND_BACKSTOP)
        .0
        .expect("book while paused");
}

// ---------------------------------------------------------------------------
// return_unsolicited
// ---------------------------------------------------------------------------

#[test]
fn return_sends_brs_to_the_compliance_account_from_unsolicited_only() {
    let mut f = funded();
    stray_to_unsolicited(&mut f, 10 * BRL);
    let brs = f.state().brs_balance;
    let a = admin(&f);
    let r = unique_hash();
    // No compliance account yet (audit #5 R5T-2): refused.
    let stranger = f.token_account(&Pubkey::new_unique());
    let ix = f.return_unsolicited_ix(
        &a.pubkey(),
        f.return_brs_accounts(stranger),
        Unsolicited,
        BRL,
        r,
    );
    assert_mutav_err(f.send(ix, &a), MutavError::ComplianceAccountNotSet);
    let compliance = f.set_compliance();
    let to = f.token_account(&compliance);
    let ix = f.return_unsolicited_ix(
        &a.pubkey(),
        f.return_brs_accounts(to),
        Unsolicited,
        6 * BRL,
        r,
    );
    let meta = f.send(ix, &a).expect("return");
    assert_eq!(f.balance(&to), 6 * BRL);
    assert_eq!(f.balance(&f.pdas.unsolicited), 4 * BRL);
    assert_eq!(f.state().brs_balance, brs);
    let ev = events::<UnsolicitedReturned>(&meta);
    assert_eq!(
        (
            ev[0].source,
            ev[0].from,
            ev[0].mint,
            ev[0].amount,
            ev[0].destination,
            ev[0].ref_hash
        ),
        (0, f.pdas.unsolicited, f.reserve_mint, 6 * BRL, to, r)
    );

    assert_mutav_err(
        f.return_unsolicited(f.return_brs_accounts(to), Unsolicited, 4 * BRL + 1),
        MutavError::UnsolicitedExceedsBalance,
    );
    // Never to anyone else: another owner's token account, or the
    // compliance wallet itself for a token.
    for other in [stranger, compliance] {
        assert_mutav_err(
            f.return_unsolicited(f.return_brs_accounts(other), Unsolicited, BRL),
            MutavError::InvalidParameter,
        );
    }
    // Never to the reserve's own accounts: a compliance account set to the
    // vault authority (a System-owned PDA, so `propose_destination` takes
    // it; written directly here) is refused, for a token and for lamports.
    let mut p = f.protocol();
    p.compliance_account = f.pdas.authority;
    f.write_protocol(&p);
    assert_mutav_err(
        f.return_unsolicited(f.return_brs_accounts(f.pdas.reserve), Unsolicited, BRL),
        MutavError::InvalidParameter,
    );
    let mut acc = f.return_brs_accounts(f.pdas.authority);
    acc.from = f.pdas.state;
    acc.mint = None;
    acc.token_program = None;
    assert_mutav_err(
        f.return_unsolicited(acc, Lamports, 1),
        MutavError::InvalidParameter,
    );
    p.compliance_account = compliance;
    f.write_protocol(&p);
    // Never from `reserve` or the income inbox, under any source.
    f.pay_income(5 * BRL);
    for from in [f.pdas.reserve, f.income_inbox(), f.pdas.claims] {
        for source in [Unsolicited, Foreign] {
            let mut acc = f.return_brs_accounts(to);
            acc.from = from;
            assert_mutav_err(
                f.return_unsolicited(acc, source, BRL),
                MutavError::InvalidReturnSource,
            );
        }
    }
    // Only surplus shares may be burned.
    let mut acc = f.return_brs_accounts(to);
    acc.to = None;
    assert_mutav_err(
        f.return_unsolicited(acc, Unsolicited, BRL),
        MutavError::InvalidParameter,
    );
    // The mint is pinned.
    let mut acc = f.return_brs_accounts(to);
    acc.mint = Some(f.pdas.share_mint);
    assert_mutav_err(
        f.return_unsolicited(acc, Unsolicited, BRL),
        MutavError::InvalidMint,
    );
    // A stranger is refused; the pause does not stop it.
    let op = f.operator.insecure_clone();
    let ix = f.return_unsolicited_ix(&op.pubkey(), f.return_brs_accounts(to), Unsolicited, BRL, r);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    let ix = f.pause_ix(&f.admin.pubkey());
    f.send(ix, &a).expect("pause");
    f.return_unsolicited(f.return_brs_accounts(to), Unsolicited, BRL)
        .expect("return while paused");
}

/// An investor with an open redeem request, who also sent shares straight to
/// `pending_redemptions`.
fn shares_sent_to_escrow() -> (Fixture, Investor, u64) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    f.fund_reserve_to(50_000 * BRL);
    let inv = f.investor(10_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    let shares = f.deposit(&inv, &list, 5_000 * BRL);
    f.request_redeem(&inv, &list, 2_000 * BRL)
        .0
        .expect("request_redeem");
    let ix = anchor_spl::token::spl_token::instruction::transfer(
        &TOKEN_PROGRAM,
        &inv.shares,
        &f.pdas.pending_redemptions,
        &inv.pubkey(),
        &[],
        1_000 * BRL,
    )
    .unwrap();
    f.send_as(ix, &inv.key).expect("stray shares");
    (f, inv, shares)
}

#[test]
fn surplus_shares_go_back_and_escrow_stays() {
    let (mut f, inv, shares) = shares_sent_to_escrow();
    let pr = f.pdas.pending_redemptions;
    let compliance = f.set_compliance();
    let share_mint = f.pdas.share_mint;
    let to = f.create_ata(&compliance, &share_mint, &TOKEN_PROGRAM);
    // Not to the sender's own account: only the compliance account.
    assert_mutav_err(
        f.return_unsolicited(
            f.return_shares_accounts(Some(inv.shares)),
            PendingRedemptionsSurplus,
            1,
        ),
        MutavError::InvalidParameter,
    );
    let acc = f.return_shares_accounts(Some(to));
    assert_mutav_err(
        f.return_unsolicited(acc, PendingRedemptionsSurplus, 1_000 * BRL + 1),
        MutavError::UnsolicitedExceedsBalance,
    );
    f.return_unsolicited(acc, PendingRedemptionsSurplus, 1_000 * BRL)
        .expect("return shares");
    assert_eq!(f.balance(&pr), 2_000 * BRL, "escrow untouched");
    assert_eq!(f.balance(&inv.shares), shares - 3_000 * BRL);
    assert_eq!(f.balance(&to), 1_000 * BRL);
    // Wrong mint or program for this source.
    let mut acc = f.return_shares_accounts(Some(to));
    acc.token_program = Some(f.token_program);
    acc.mint = Some(f.reserve_mint);
    assert_mutav_err(
        f.return_unsolicited(acc, PendingRedemptionsSurplus, 1),
        MutavError::InvalidMint,
    );
    assert_share_identity(&f.state());
}

#[test]
fn burning_surplus_shares_raises_nav_for_every_holder() {
    let (mut f, _inv, _) = shares_sent_to_escrow();
    f.refresh().expect("refresh");
    // The guard credit is priced at this slot's NAV (audit #5 R5P-3): a
    // refresh of an earlier slot is refused.
    let acc = f.return_shares_accounts(None);
    let mut c = clock(&f.svm);
    c.slot += 1;
    f.svm.set_sysvar(&c);
    assert_mutav_err(
        f.return_unsolicited(acc, PendingRedemptionsSurplus, 1_000 * BRL),
        MutavError::RefreshRequired,
    );
    f.refresh().expect("refresh");
    let (s0, supply) = (f.state(), f.share_supply());
    let meta = f
        .return_unsolicited(acc, PendingRedemptionsSurplus, 1_000 * BRL)
        .expect("burn");
    let s = f.state();
    assert_eq!(s.shares_outstanding, s0.shares_outstanding - 1_000 * BRL);
    // The lifetime counter keeps the share identity (audit #5 R5P-4).
    assert_eq!(s.burned_surplus_shares_total, 1_000 * BRL);
    assert_eq!(
        s.shares_outstanding + s.burned_surplus_shares_total,
        s0.shares_outstanding + s0.burned_surplus_shares_total,
        "minted − redeemed − burned reconciles"
    );
    assert_eq!(
        (s.minted_shares_total, s.redeemed_shares_total),
        (s0.minted_shares_total, s0.redeemed_shares_total)
    );
    let ev = events::<UnsolicitedReturned>(&meta);
    assert_eq!(ev[0].burned_surplus_shares_total, 1_000 * BRL);
    assert_eq!(f.share_supply(), supply - 1_000 * BRL);
    assert!(f.nav() > s0.nav_per_share);
    // The guard credit `nav × b / (S − b)`, rounded up (spec §4; registered
    // in `rounding_sites.rs`).
    let b = 1_000 * BRL as u128;
    let rise = (s0.nav_per_share as u128 * b).div_ceil(s0.shares_outstanding as u128 - b);
    assert_eq!((s.inflow_nav - s0.inflow_nav) as u128, rise);
    f.refresh().expect("refresh");
    assert!(
        !f.state().fulfil_halted,
        "the burn is credited to the guard"
    );
    assert_eq!(f.balance(&f.pdas.pending_redemptions), 2_000 * BRL);
    assert_share_identity(&f.state());
}

#[test]
fn foreign_tokens_go_back_and_protected_mints_never_do() {
    let mut f = funded();
    let payer = f.payer.insecure_clone();
    let fa = f.freeze_authority.pubkey();
    let other = create_brs_mint(&mut f.svm, &payer, &fa);
    let auth = f.pdas.authority;
    let held = f.create_ata(&auth, &other, &TOKEN_PROGRAM);
    litesvm_token::MintTo::new(&mut f.svm, &payer, &other, &held, 50)
        .send()
        .unwrap();
    let compliance = f.set_compliance();
    let sender = f.create_ata(&compliance, &other, &TOKEN_PROGRAM);
    let acc = ReturnAccounts {
        from: held,
        to: Some(sender),
        mint: Some(other),
        token_program: Some(TOKEN_PROGRAM),
    };
    assert_mutav_err(
        f.return_unsolicited(acc, Foreign, 51),
        MutavError::UnsolicitedExceedsBalance,
    );
    let meta = f.return_unsolicited(acc, Foreign, 50).expect("return");
    assert_eq!(f.balance(&sender), 50);
    assert_eq!(events::<UnsolicitedReturned>(&meta)[0].source, 2);

    // Not the vault authority's account.
    let mut acc2 = acc;
    acc2.from = sender;
    assert_mutav_err(
        f.return_unsolicited(acc2, Foreign, 1),
        MutavError::InvalidReturnSource,
    );
    // The share mint.
    let acc3 = ReturnAccounts {
        from: f.pdas.pending_redemptions,
        to: Some(sender),
        mint: Some(f.pdas.share_mint),
        token_program: Some(TOKEN_PROGRAM),
    };
    assert_mutav_err(
        f.return_unsolicited(acc3, Foreign, 1),
        MutavError::InvalidReturnSource,
    );
    // A Token-2022 mint, even one with no extensions.
    let t22 = create_token2022_mint(&mut f.svm, &payer, &fa, &[]);
    let t22_held = create_token2022_account(&mut f.svm, &payer, &t22, &auth);
    let acc4 = ReturnAccounts {
        from: t22_held,
        to: Some(sender),
        mint: Some(t22),
        token_program: Some(TOKEN_2022_PROGRAM),
    };
    assert_mutav_err(
        f.return_unsolicited(acc4, Foreign, 1),
        MutavError::InvalidReturnSource,
    );
    // A reserve with adapters fails closed (no adapter in this binary).
    let mut c = f.config();
    c.adapter_count = 1;
    f.write_config(&c);
    assert_mutav_err(
        f.return_unsolicited(acc, Foreign, 1),
        MutavError::FeatureNotSupported,
    );
}

/// ADR 0041: the settlement asset never leaves as a "foreign" token, from
/// any account that holds it.
#[test]
fn the_settlement_mint_never_leaves_as_foreign() {
    let mut f = funded();
    let compliance = f.set_compliance();
    let to = f.token_account(&compliance);
    stray_to_unsolicited(&mut f, 5 * BRL);
    f.pay_income(5 * BRL);
    for stray in [f.pdas.pending_deposits, f.pdas.claims] {
        f.mint_brs(&stray, 5 * BRL);
    }
    for from in [
        f.pdas.reserve,
        f.pdas.pending_deposits,
        f.pdas.claims,
        f.pdas.unsolicited,
        f.income_inbox(),
    ] {
        let before = f.balance(&from);
        assert!(before >= 5 * BRL);
        let mut acc = f.return_brs_accounts(to);
        acc.from = from;
        assert_mutav_err(
            f.return_unsolicited(acc, Foreign, 1),
            MutavError::InvalidReturnSource,
        );
        assert_eq!(f.balance(&from), before);
    }
    assert_eq!(f.balance(&to), 0);
}

/// ADR 0041: while a reserve has any asset slot, no token leaves as
/// "foreign". This binary cannot tell a slot's mint from a stranger's, so
/// every mint counts as a reserve asset, whatever account holds it.
#[test]
fn a_reserve_with_asset_slots_returns_no_foreign_token() {
    let mut f = funded();
    let payer = f.payer.insecure_clone();
    let fa = f.freeze_authority.pubkey();
    let other = create_brs_mint(&mut f.svm, &payer, &fa);
    let auth = f.pdas.authority;
    let held = f.create_ata(&auth, &other, &TOKEN_PROGRAM);
    litesvm_token::MintTo::new(&mut f.svm, &payer, &other, &held, 50)
        .send()
        .unwrap();
    let compliance = f.set_compliance();
    let sender = f.create_ata(&compliance, &other, &TOKEN_PROGRAM);
    // The accounts a held slot would use, at the reserved seeds: a vault
    // and an escrow holding the asset, and a program-owned state account.
    let config = f.pdas.config;
    let slot_pda = |seed: &[u8]| {
        Pubkey::find_program_address(&[seed, config.as_ref(), other.as_ref()], &mutav::ID).0
    };
    let vault = slot_pda(b"asset_vault");
    let escrow = slot_pda(b"asset_escrow");
    let state = slot_pda(b"asset_state");
    let token = f.svm.get_account(&held).unwrap();
    f.svm.set_account(vault, token.clone()).unwrap();
    f.svm.set_account(escrow, token.clone()).unwrap();
    let mut owned = token;
    owned.owner = mutav::ID;
    f.svm.set_account(state, owned).unwrap();

    let acc = |from| ReturnAccounts {
        from,
        to: Some(sender),
        mint: Some(other),
        token_program: Some(TOKEN_PROGRAM),
    };
    let set_slots = |f: &mut Fixture, count: u8, bitmap: u8| {
        let mut c = f.config();
        (c.adapter_count, c.adapter_bitmap) = (count, bitmap);
        f.write_config(&c);
    };
    // A slot by count, or by any bitmap bit alone.
    for (count, bitmap, err) in [
        (1, 0, MutavError::FeatureNotSupported),
        (0, 1, MutavError::InvalidReturnSource),
        (0, 1 << 7, MutavError::InvalidReturnSource),
    ] {
        set_slots(&mut f, count, bitmap);
        for from in [held, vault, escrow, state] {
            assert_mutav_err(f.return_unsolicited(acc(from), Foreign, 1), err);
        }
    }
    for from in [held, vault, escrow] {
        assert_eq!(f.balance(&from), 50);
    }
    assert_eq!(f.balance(&sender), 0);
    // With no slot the plain account returns as before.
    set_slots(&mut f, 0, 0);
    f.return_unsolicited(acc(held), Foreign, 50)
        .expect("return");
    assert_eq!(f.balance(&sender), 50);
}

#[test]
fn lamports_go_back_above_the_rent_exempt_minimum() {
    let mut f = funded();
    let dest = f.set_compliance();
    let none = |from| ReturnAccounts {
        from,
        to: Some(dest),
        mint: None,
        token_program: None,
    };
    // This reserve's config and state, and its vault authority.
    for from in [f.pdas.config, f.pdas.state, f.pdas.authority] {
        f.svm.airdrop(&from, 5_000_000).unwrap();
        let acc = f.svm.get_account(&from).unwrap();
        let min = f.svm.minimum_balance_for_rent_exemption(acc.data.len());
        let spare = acc.lamports - min;
        let before = f.svm.get_account(&dest).map_or(0, |a| a.lamports);
        assert_mutav_err(
            f.return_unsolicited(none(from), Lamports, spare + 1),
            MutavError::UnsolicitedExceedsBalance,
        );
        f.return_unsolicited(none(from), Lamports, spare)
            .unwrap_or_else(|e| panic!("{from}: {:?}", e.err));
        assert_eq!(f.svm.get_account(&dest).unwrap().lamports, before + spare);
        assert_eq!(f.svm.get_account(&from).unwrap().lamports, min);
    }
    // Token accounts, strangers' accounts and other program accounts (the
    // protocol config, attributed to no reserve; audit #5 R5P-6) are not
    // lamport sources.
    let stranger = Pubkey::new_unique();
    f.svm.airdrop(&stranger, 5_000_000).unwrap();
    f.svm.airdrop(&f.pdas.protocol, 5_000_000).unwrap();
    for from in [f.pdas.reserve, stranger, f.pdas.protocol] {
        assert_mutav_err(
            f.return_unsolicited(none(from), Lamports, 1),
            MutavError::InvalidReturnSource,
        );
    }
}
