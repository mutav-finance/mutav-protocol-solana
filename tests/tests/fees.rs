//! `contribute_fees` (spec §2.1, §3.11, §5.3; ADRs 0007, 0009; plan Task 4):
//! the take-rate split, the whitelisted treasury, per-invoice idempotency,
//! and that fees never mint shares and are never gated.

use anchor_lang::prelude::Pubkey;
use mutav::{constants::*, errors::MutavError, events::FeesContributed};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

/// A fresh reserve with holders: inflows wait for the first shares
/// (ADR 0023), so every fee test starts after them.
fn reserve() -> Fixture {
    let mut f = Fixture::new();
    // Holders beyond the locked minimum (ADR 0038 d1), no BRS of theirs.
    f.inject_shares(1_000 * BRL);
    f
}

fn set_take(f: &mut Fixture, bps: u16) {
    f.set_protocol_config(vec![mutav::ProtocolParam::FeeTakeBps(bps)])
        .unwrap();
}

#[test]
fn contribute_splits_take_to_treasury_and_net_to_reserve() {
    // Test config: fee_take_bps = 2_000 (20%).
    let mut f = reserve();
    set_time(&mut f.svm, 1_750_000_000);
    let source = f.operator_brs(10_000 * BRL);
    let treasury = f.config().treasury_account;
    let invoice = unique_hash();
    let ix = f.contribute_fees_ix(f.fee_accounts(source), invoice, 10_000 * BRL);
    let op = f.operator.insecure_clone();
    let meta = f.send(ix, &op).expect("contribute");

    assert_eq!(f.balance(&source), 0);
    assert_eq!(f.balance(&treasury), 2_000 * BRL);
    assert_eq!(f.balance(&f.pdas.reserve), 8_000 * BRL + LOCKED_MIN_SHARES);
    let s = f.state();
    assert_eq!(s.brs_balance, 8_000 * BRL + LOCKED_MIN_SHARES);
    assert_eq!(s.fees_in_total, 8_000 * BRL);
    assert_eq!(s.fee_take_total, 2_000 * BRL);

    let r = f.fee_receipt(&invoice);
    assert_eq!(
        (r.version, r.kind, r.ref_hash, r.period),
        (PROGRAM_LAYOUT_VERSION, INCOME_KIND_FEE, invoice, 0)
    );
    assert_ne!(r.bump, 0);
    assert_eq!(
        (r.gross, r.take, r.net),
        (10_000 * BRL, 2_000 * BRL, 8_000 * BRL)
    );
    assert_eq!(r.slot, clock(&f.svm).slot);
    assert_eq!(r._reserved, [0; 32]);
    assert_eq!(r.reserve_config, f.pdas.config);

    let ev = events::<FeesContributed>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.invoice_ref_hash),
        (f.pdas.config, 1_750_000_000, invoice)
    );
    assert_eq!(
        (e.gross, e.take, e.net),
        (10_000 * BRL, 2_000 * BRL, 8_000 * BRL)
    );
}

/// Demo step: "a fee raises NAV". 100,000 shares at NAV 1.00; a R$2,000
/// guarantee fee at a 20% take adds R$1,600 to the reserve, so NAV per share
/// rises by exactly 1,600 / 100,000 = 0.016.
#[test]
fn demo_fee_raises_nav() {
    let mut f = Fixture::new();
    // 100,000 with the locked minimum.
    f.fund_reserve(100_000 * BRL - LOCKED_MIN_SHARES);
    assert_eq!(f.nav(), NAV_SCALE);
    let supply = f.share_supply();

    let (res, _) = f.contribute(2_000 * BRL);
    res.expect("contribute");
    assert_eq!(f.nav(), NAV_SCALE + 16_000_000); // 1.016
                                                 // The take never reached the reserve; fees minted no shares.
    assert_eq!(f.state().brs_balance, 101_600 * BRL);
    assert_eq!(f.state().shares_outstanding, 100_000 * BRL);
    assert_eq!(f.share_supply(), supply);
}

#[test]
fn take_rounds_down_in_the_reserves_favour() {
    // 7 base units × 20% = 1.4 → take 1, net 6.
    let mut f = reserve();
    let (res, invoice) = f.contribute(7);
    res.unwrap();
    let r = f.fee_receipt(&invoice);
    assert_eq!((r.take, r.net), (1, 6));
    // 4 × 20% = 0.8 → take 0, all into the reserve.
    let (res, invoice) = f.contribute(4);
    res.unwrap();
    let r = f.fee_receipt(&invoice);
    assert_eq!((r.take, r.net), (0, 4));
    assert_eq!(f.state().brs_balance, 10 + LOCKED_MIN_SHARES);
    assert_eq!(f.balance(&f.config().treasury_account), 1);
}

#[test]
fn zero_take_sends_everything_to_the_reserve() {
    let mut f = reserve();
    set_take(&mut f, 0);
    let treasury = f.config().treasury_account;
    let (res, invoice) = f.contribute(5_000 * BRL);
    res.unwrap();
    assert_eq!(f.balance(&treasury), 0);
    assert_eq!(f.state().brs_balance, 5_000 * BRL + LOCKED_MIN_SHARES);
    assert_eq!(f.state().fee_take_total, 0);
    assert_eq!(f.fee_receipt(&invoice).take, 0);
}

#[test]
fn maximum_take_is_thirty_percent() {
    let mut f = reserve();
    set_take(&mut f, MAX_FEE_TAKE_BPS);
    let treasury = f.config().treasury_account;
    let (res, invoice) = f.contribute(10_000 * BRL);
    res.unwrap();
    assert_eq!(f.balance(&treasury), 3_000 * BRL);
    assert_eq!(f.state().brs_balance, 7_000 * BRL + LOCKED_MIN_SHARES);
    let r = f.fee_receipt(&invoice);
    assert_eq!((r.take, r.net), (3_000 * BRL, 7_000 * BRL));
}

#[test]
fn the_take_never_touches_stable_assets() {
    let mut f = reserve();
    f.fund_reserve(50_000 * BRL - LOCKED_MIN_SHARES);
    let (res, _) = f.contribute(1_000 * BRL);
    res.unwrap();
    let s = f.state();
    // Only the net (R$800) entered the tracked reserve and stable assets.
    assert_eq!(s.brs_balance, 50_800 * BRL);
    assert_eq!(f.balance(&f.pdas.reserve), 50_800 * BRL);
    // A registration now fits exactly R$50,800 of cover.
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 20_800 * BRL + 1, 0)),
        MutavError::InsufficientFreeCapital,
    );
    f.register(guarantee_args(unique_hash(), 20_800 * BRL, 0))
        .unwrap();
}

#[test]
fn the_same_invoice_counts_once() {
    let mut f = reserve();
    let source = f.operator_brs(2_000 * BRL);
    let invoice = unique_hash();
    let op = f.operator.insecure_clone();
    f.send(
        f.contribute_fees_ix(f.fee_accounts(source), invoice, 1_000 * BRL),
        &op,
    )
    .unwrap();
    let before = f.state();
    // Same invoice, different amount: refused at `FeeReceipt` creation.
    assert_already_in_use(f.send(
        f.contribute_fees_ix(f.fee_accounts(source), invoice, 500 * BRL),
        &op,
    ));
    assert_eq!(f.state().brs_balance, before.brs_balance);
    assert_eq!(f.balance(&source), 1_000 * BRL);
    assert_eq!(f.fee_receipt(&invoice).gross, 1_000 * BRL);
}

#[test]
fn fees_wait_for_the_first_shares() {
    // ADR 0023: with no shares a fee would be priced into the first deposit.
    let mut f = Fixture::new();
    let source = f.operator_brs(1_000 * BRL);
    let ix = f.contribute_fees_ix(f.fee_accounts(source), unique_hash(), 1_000 * BRL);
    let op = f.operator.insecure_clone();
    assert_mutav_err(f.send(ix, &op), MutavError::NoSharesOutstanding);
    assert_eq!(
        f.balance(&source),
        1_000 * BRL,
        "the fee stays with the operator"
    );
}

#[test]
fn zero_amount_is_invalid() {
    let mut f = reserve();
    let (res, _) = f.contribute(0);
    assert_mutav_err(res, MutavError::InvalidParameter);
}

#[test]
fn a_treasury_other_than_the_whitelisted_one_is_rejected() {
    let mut f = reserve();
    let source = f.operator_brs(1_000 * BRL);
    let mut a = f.fee_accounts(source);
    for other in [f.payments, f.token_account(&Pubkey::new_unique())] {
        a.treasury = other;
        let ix = f.contribute_fees_ix(a, unique_hash(), 1_000 * BRL);
        let op = f.operator.insecure_clone();
        assert_mutav_err(f.send(ix, &op), MutavError::InvalidTreasuryAccount);
    }
    assert_eq!(f.balance(&source), 1_000 * BRL);
}

#[test]
fn wrong_mint_or_token_program_is_rejected() {
    let mut f = reserve();
    let op = f.operator.insecure_clone();

    // A source holding another token.
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let other_source = create_token_account(
        &mut f.svm,
        &payer,
        &other_mint,
        &op.pubkey(),
        &TOKEN_PROGRAM,
    );
    let a = f.fee_accounts(other_source);
    assert_mutav_err(
        f.send(f.contribute_fees_ix(a, unique_hash(), 1), &op),
        MutavError::InvalidMint,
    );

    // The right source, but another mint account.
    let source = f.operator_brs(1_000 * BRL);
    let mut a = f.fee_accounts(source);
    a.reserve_mint = other_mint;
    assert_mutav_err(
        f.send(f.contribute_fees_ix(a, unique_hash(), 1), &op),
        MutavError::InvalidMint,
    );

    // Token-2022 instead of the configured classic SPL Token program.
    let mut a = f.fee_accounts(source);
    a.token_program = TOKEN_2022_PROGRAM;
    assert_mutav_err(
        f.send(f.contribute_fees_ix(a, unique_hash(), 1), &op),
        MutavError::InvalidTokenProgram,
    );
}

#[test]
fn a_source_not_owned_by_the_operator_is_rejected_even_as_delegate() {
    // Spec §5.3: the operator pays from "its own BRS token account". A
    // third party's account with the operator as delegate is refused.
    let mut f = reserve();
    let op = f.operator.insecure_clone();
    let other = Keypair::new();
    let source = f.token_account(&other.pubkey());
    f.mint_brs(&source, 1_000 * BRL);
    let payer = f.payer.insecure_clone();
    litesvm_token::Approve::new(&mut f.svm, &payer, &op.pubkey(), &source, 1_000 * BRL)
        .owner(&other)
        .send()
        .expect("approve operator as delegate");

    let a = f.fee_accounts(source);
    let ix = f.contribute_fees_ix(a, unique_hash(), 1_000 * BRL);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidParameter);
    assert_eq!(f.balance(&source), 1_000 * BRL);
    assert_eq!(f.state().fees_in_total, 0);
}

#[test]
fn only_the_reserve_receives_the_net() {
    let mut f = reserve();
    let source = f.operator_brs(1_000 * BRL);
    let mut a = f.fee_accounts(source);
    a.reserve = f.pdas.claims; // another reserve token account
    let op = f.operator.insecure_clone();
    assert_anchor_err(
        f.send(f.contribute_fees_ix(a, unique_hash(), 1_000 * BRL), &op),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
}

#[test]
fn contribute_rejects_a_non_operator() {
    let mut f = reserve();
    for k in [
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ] {
        let source = f.token_account(&k.pubkey());
        f.mint_brs(&source, 1_000 * BRL);
        let mut a = f.fee_accounts(source);
        a.operator = k.pubkey();
        let ix = f.contribute_fees_ix(a, unique_hash(), 1_000 * BRL);
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    assert_eq!(f.state().fees_in_total, 0);
}

#[test]
fn revoked_operator_cannot_contribute() {
    let mut f = reserve();
    let source = f.operator_brs(1_000 * BRL);
    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    let op = f.operator.insecure_clone();
    let ix = f.contribute_fees_ix(f.fee_accounts(source), unique_hash(), 1_000 * BRL);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
}

#[test]
fn contribute_works_while_paused_and_in_under_coverage() {
    // Never paused, never coverage-gated (ADR 0009).
    let mut f = reserve();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.contribute(1_000 * BRL).0.expect("paused");

    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    s.remaining_cover_total = 1_000_000 * BRL;
    f.write_state(&s);
    let (res, _) = f.contribute(1_000 * BRL);
    res.expect("under-covered");
    let s = f.state();
    assert_eq!(s.brs_balance, 1_600 * BRL + LOCKED_MIN_SHARES);
    assert_eq!(s.mode, MODE_UNDER_COVERED);
}

#[test]
fn a_newer_vault_state_is_refused() {
    let mut f = reserve();
    let mut s = f.state();
    s.version = PROGRAM_LAYOUT_VERSION + 1;
    f.write_state(&s);
    let (res, _) = f.contribute(1_000 * BRL);
    assert_mutav_err(res, MutavError::UnsupportedVersion);
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 24, failure_persistence: None, ..Default::default() })]

    /// The take is `floor(amount × fee_take_bps / 10_000)` against a `u128`
    /// oracle, so the rounding remainder always goes to the reserve (spec §4;
    /// registered in `rounding_sites.rs`).
    #[test]
    fn fee_take_is_the_floor(amount in 1u64..=1u64 << 50, bps in 0u16..=MAX_FEE_TAKE_BPS) {
        let mut f = reserve();
        set_take(&mut f, bps);
        let (res, invoice) = f.contribute(amount);
        res.unwrap();
        let r = f.fee_receipt(&invoice);
        let take = (amount as u128 * bps as u128 / 10_000) as u64;
        proptest::prop_assert_eq!((r.take, r.net), (take, amount - take));
    }
}
