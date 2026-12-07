//! `set_reserve_config(params)`, `set_protocol_config(params)`,
//! `set_payments_account` and `set_treasury_account` (spec §5.1, §2.1, §14.3;
//! ADR 0026, ADR 0033 §5).

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{
        ConfigUpdated, PaymentsAccountUpdated, ProtocolConfigUpdated, TreasuryAccountUpdated,
    },
    ProtocolParam,
    ReserveParam::{self, *},
};
use mutav_tests::helpers::*;
use solana_signer::Signer;

fn fields(meta: &litesvm::types::TransactionMetadata) -> Vec<u16> {
    // A transaction writes either the reserve's config or the protocol's.
    let reserve = events::<ConfigUpdated>(meta).into_iter().map(|e| e.field);
    let protocol = events::<ProtocolConfigUpdated>(meta)
        .into_iter()
        .map(|e| e.field);
    reserve.chain(protocol).collect()
}

#[test]
fn unchanged_params_change_nothing() {
    let mut f = Fixture::new();
    let before = f.config();
    let meta = f.set_config(all_params(&before)).expect("no-op set_config");
    assert!(events::<ConfigUpdated>(&meta).is_empty());
    assert_eq!(f.config().caps, before.caps);
    // An empty list is refused: a proposal that changes nothing is a
    // mistake.
    assert_mutav_err(f.set_config(vec![]), MutavError::InvalidParameter);
}

#[test]
fn only_the_listed_fields_change() {
    let mut f = Fixture::new();
    let before = f.config();
    let meta = f
        .set_config(vec![
            MaxTvl(before.caps.max_tvl + 1),
            RiskBandMin(before.risk_band_min),
            StressBuffer(19_000 * BRL),
        ])
        .expect("set_config");
    let c = f.config();
    assert_eq!(c.caps.max_tvl, before.caps.max_tvl + 1);
    assert_eq!(c.caps.stress_buffer, 19_000 * BRL);
    // One event per changed field, none for the unchanged value, in order.
    assert_eq!(
        fields(&meta),
        vec![field::CAPS_MAX_TVL, field::CAPS_STRESS_BUFFER]
    );
    let mut expect = before.clone();
    expect.caps.max_tvl += 1;
    expect.caps.stress_buffer = 19_000 * BRL;
    assert_eq!(format!("{:?}", c.caps), format!("{:?}", expect.caps));
    assert_eq!(c.coverage_ratio_bps, before.coverage_ratio_bps);
    assert_eq!(c.treasury_account, before.treasury_account);
}

#[test]
fn the_carved_caps_are_settable() {
    let mut f = Fixture::new();
    f.set_config(vec![
        StressBuffer(19_000 * BRL),
        MaxQueueWaitSecs(7 * 86_400),
        MaxReinstateAge(30 * 86_400),
    ])
    .expect("carved caps");
    let k = f.config().caps;
    assert_eq!(
        (k.stress_buffer, k.max_queue_wait_secs, k.max_reinstate_age),
        (19_000 * BRL, 7 * 86_400, 30 * 86_400)
    );
    for p in [
        MaxQueueWaitSecs(-1),
        MaxReinstateAge(-1),
        MaxReinstateAge(i64::MIN),
    ] {
        assert_mutav_err(f.set_config(vec![p]), MutavError::InvalidParameter);
    }
}

#[test]
fn duplicates_and_long_lists_are_refused() {
    let mut f = Fixture::new();
    let c = f.config();
    assert_mutav_err(
        f.set_config(vec![MaxTvl(1), MinRequest(1), MaxTvl(2)]),
        MutavError::DuplicateParam,
    );
    // The same value twice is still a duplicate.
    assert_mutav_err(
        f.set_config(vec![RiskBandMin(0), RiskBandMin(0)]),
        MutavError::DuplicateParam,
    );
    // More than 24 params, even with no duplicate field among the first 21.
    let mut long = all_params(&c);
    long.extend(
        all_params(&c)
            .into_iter()
            .take(MAX_CONFIG_PARAMS - long.len() + 1),
    );
    assert_eq!(long.len(), MAX_CONFIG_PARAMS + 1);
    assert_mutav_err(f.set_config(long), MutavError::InvalidParameter);
    assert_eq!(f.config().caps, c.caps);
}

#[test]
fn reserve_mint_and_token_program_never_change() {
    let mut f = Fixture::new();
    let before = f.config();
    // `set_config` carries no mint, token program, decimals or share mint;
    // change everything it can and check those stay put.
    let mut params = all_params(&before);
    let protocol_before = f.protocol();
    params[0] = CoverageRatioBps(5_000);
    params[2] = MutavCapitalWallet(Pubkey::new_unique());
    params[3] = MaxTvl(before.caps.max_tvl + 1);
    f.set_config(params).expect("set_config");
    let c = f.config();
    assert_eq!(c.reserve_mint, before.reserve_mint);
    assert_eq!(c.reserve_token_program, before.reserve_token_program);
    assert_eq!(c.reserve_decimals, before.reserve_decimals);
    assert_eq!(c.share_mint, before.share_mint);
    assert_eq!(
        (c.reserve_index, c.protocol),
        (before.reserve_index, before.protocol)
    );
    assert_eq!(f.protocol().admin, protocol_before.admin);
    assert_eq!(f.pdas.config, reserve_pda(before.reserve_index));
}

#[test]
fn single_field_bounds() {
    let mut f = Fixture::new();

    // The fee take is a protocol bound now (ADR 0033 §5).
    assert_mutav_err(
        f.set_protocol_config(vec![ProtocolParam::FeeTakeBps(MAX_FEE_TAKE_BPS + 1)]),
        MutavError::InvalidParameter,
    );
    f.set_protocol_config(vec![ProtocolParam::FeeTakeBps(MAX_FEE_TAKE_BPS)])
        .expect("3_000 bps allowed");
    f.set_protocol_config(vec![ProtocolParam::FeeTakeBps(0)])
        .expect("0 bps allowed");

    // 0.10 ≤ c ≤ 1.0.
    for c in [MIN_COVERAGE_RATIO_BPS, 5_000, MAX_COVERAGE_RATIO_BPS] {
        f.set_config(vec![CoverageRatioBps(c)])
            .expect("c inside the bounds");
        assert_eq!(f.config().coverage_ratio_bps, c);
    }
    let refused: Vec<ReserveParam> = vec![
        CoverageRatioBps(MIN_COVERAGE_RATIO_BPS - 1),
        CoverageRatioBps(0),
        CoverageRatioBps(MAX_COVERAGE_RATIO_BPS + 1),
        CoverageRatioBps(u16::MAX),
        MaxNavMoveBps(10_001),
        MaxTvl(0),
        MaxCoverPerGuarantee(0),
        MaxClaimPerCall(0),
        MinRequest(0),
        MutavCapitalWallet(Pubkey::default()),
    ];
    for p in refused {
        assert_mutav_err(f.set_config(vec![p]), MutavError::InvalidParameter);
    }
    f.set_config(vec![MaxNavMoveBps(10_000)])
        .expect("100% NAV move bound");
}

#[test]
fn cross_field_rules_hold_whatever_is_listed() {
    let mut f = Fixture::new();
    let k = f.config().caps;

    // min_request ≤ max_request, from either side.
    assert_mutav_err(
        f.set_config(vec![MinRequest(k.max_request + 1)]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        f.set_config(vec![MaxRequest(k.min_request - 1)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![MinRequest(k.max_request)])
        .expect("min = max");

    // max_claim_per_period ≥ max_claim_per_call, from either side.
    assert_mutav_err(
        f.set_config(vec![MaxClaimPerCall(k.max_claim_per_period + 1)]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        f.set_config(vec![MaxClaimPerPeriod(k.max_claim_per_call - 1)]),
        MutavError::InvalidParameter,
    );
    // Both in one call: checked on the result, not field by field.
    f.set_config(vec![
        MaxClaimPerCall(k.max_claim_per_period + 1),
        MaxClaimPerPeriod(k.max_claim_per_period + 1),
    ])
    .expect("raise both");
    let k2 = f.config().caps;
    assert_eq!(k2.max_claim_per_call, k2.max_claim_per_period);

    // A refused call changes nothing at all.
    let before = f.config().caps;
    assert_mutav_err(
        f.set_config(vec![MaxTvl(1), MinRequest(0)]),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.config().caps, before);
}

#[test]
fn unsupported_feature_bits_fail_closed() {
    let mut f = Fixture::new();
    for bit in 0..64 {
        assert_mutav_err(
            f.set_config(vec![FeatureFlags(1u64 << bit)]),
            MutavError::FeatureNotSupported,
        );
    }
    for flags in [INSTANT_EXIT, u64::MAX] {
        assert_mutav_err(
            f.set_config(vec![FeatureFlags(flags)]),
            MutavError::FeatureNotSupported,
        );
    }
    assert_eq!(f.config().feature_flags, 0);
}

#[test]
fn a_stored_unsupported_bit_blocks_set_config_until_cleared() {
    // A bit written by a newer binary fails closed: every `set_config` is
    // refused until the call also clears it.
    let mut f = Fixture::new();
    let mut c = f.config();
    c.feature_flags = INSTANT_EXIT;
    f.write_config(&c);
    assert_mutav_err(
        f.set_config(vec![MaxTvl(c.caps.max_tvl + 1)]),
        MutavError::FeatureNotSupported,
    );
    let meta = f
        .set_config(vec![MaxTvl(c.caps.max_tvl + 1), FeatureFlags(0)])
        .expect("clear flags");
    assert_eq!(f.config().feature_flags, 0);
    assert_eq!(
        fields(&meta),
        vec![field::CAPS_MAX_TVL, field::FEATURE_FLAGS]
    );
}

#[test]
fn the_capital_wallet_owns_no_money_account() {
    let mut f = Fixture::new();
    for owner in [f.treasury_owner, f.payments_owner] {
        assert_mutav_err(
            f.set_config(vec![MutavCapitalWallet(owner)]),
            MutavError::InvalidParameter,
        );
    }
    let w = Pubkey::new_unique();
    f.set_config(vec![MutavCapitalWallet(w)]).unwrap();
    assert_eq!(f.config().mutav_capital_wallet, w);
}

#[test]
fn set_config_checks_its_money_accounts() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    // A treasury other than the configured one.
    let mut ix = f.set_config_ix(&admin.pubkey(), vec![MaxTvl(1)]);
    assert_eq!(ix.accounts[4].pubkey, f.config().treasury_account);
    ix.accounts[4].pubkey = f.token_account(&Pubkey::new_unique());
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidTreasuryAccount);
    let mut ix = f.set_config_ix(&admin.pubkey(), vec![MaxTvl(1)]);
    assert_eq!(ix.accounts[5].pubkey, f.config().payments_account);
    ix.accounts[5].pubkey = f.token_account(&Pubkey::new_unique());
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidPaymentsAccount);
}

#[test]
fn set_payments_account_rules() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let treasury = f.treasury;

    // Equal to the treasury.
    let ix = f.set_payments_account_ix(&a, &treasury, &treasury);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);

    // Owned by the MUTAV capital wallet.
    let capital = f.mutav_capital_wallet.pubkey();
    let owned_by_capital = f.token_account(&capital);
    let ix = f.set_payments_account_ix(&a, &owned_by_capital, &treasury);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);

    // Owned by the operator (ADR 0020).
    let operator = f.operator.pubkey();
    let owned_by_operator = f.token_account(&operator);
    let ix = f.set_payments_account_ix(&a, &owned_by_operator, &treasury);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidPaymentsAccount);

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
    let ix = f.set_payments_account_ix(&a, &wrong, &treasury);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidMint);

    // A treasury account other than the configured one.
    let fake_treasury = f.token_account(&Pubkey::new_unique());
    let new_payments = f.token_account(&Pubkey::new_unique());
    let ix = f.set_payments_account_ix(&a, &new_payments, &fake_treasury);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidTreasuryAccount);

    // Valid.
    let ix = f.set_payments_account_ix(&a, &new_payments, &treasury);
    let meta = f.send(ix, &admin).expect("set payments");
    assert_eq!(f.config().payments_account, new_payments);
    let ev = events::<PaymentsAccountUpdated>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!((ev[0].old, ev[0].new), (f.payments, new_payments));
    assert_eq!(fields(&meta), vec![field::PAYMENTS_ACCOUNT]);
}

#[test]
fn set_treasury_account_rules() {
    let mut f = Fixture::new();
    // Fees need shares outstanding (ADR 0023).
    f.inject_shares(1_000 * BRL);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let payments = f.payments;

    // Equal to the payments account.
    let ix = f.set_treasury_account_ix(&a, &payments);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    // Owned by the capital wallet.
    let owned = f.token_account(&f.mutav_capital_wallet.pubkey());
    let ix = f.set_treasury_account_ix(&a, &owned);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    // Owned by the operator (ADR 0020).
    let owned = f.token_account(&f.operator.pubkey());
    let ix = f.set_treasury_account_ix(&a, &owned);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidTreasuryAccount);
    // A reserve account.
    for acct in [f.pdas.claims, f.pdas.reserve, f.pdas.unsolicited] {
        let ix = f.set_treasury_account_ix(&a, &acct);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    }
    // Another mint.
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let wrong = create_token_account(
        &mut f.svm,
        &payer,
        &other_mint,
        &Pubkey::new_unique(),
        &TOKEN_PROGRAM,
    );
    let ix = f.set_treasury_account_ix(&a, &wrong);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidMint);
    // A payments account other than the configured one.
    let new_treasury = f.token_account(&Pubkey::new_unique());
    let mut ix = f.set_treasury_account_ix(&a, &new_treasury);
    assert_eq!(ix.accounts[5].pubkey, payments);
    ix.accounts[5].pubkey = f.token_account(&Pubkey::new_unique());
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidPaymentsAccount);
    assert_eq!(f.config().treasury_account, f.treasury);

    // Valid.
    let ix = f.set_treasury_account_ix(&a, &new_treasury);
    let meta = f.send(ix, &admin).expect("move treasury");
    assert_eq!(f.config().treasury_account, new_treasury);
    assert_eq!(fields(&meta), vec![field::TREASURY_ACCOUNT]);
    let ev = events::<TreasuryAccountUpdated>(&meta);
    assert_eq!((ev[0].old, ev[0].new), (f.treasury, new_treasury));
    // The fee take follows the new treasury.
    let (res, _) = f.contribute(1_000 * BRL);
    res.expect("contribute");
    assert_eq!(f.balance(&new_treasury), 200 * BRL);
}

#[test]
fn payments_cannot_be_a_reserve_account() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let treasury = f.treasury;
    for acct in [f.pdas.claims, f.pdas.reserve, f.pdas.unsolicited] {
        let ix = f.set_payments_account_ix(&admin.pubkey(), &acct, &treasury);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    }
    assert_eq!(f.config().payments_account, f.payments);
}

#[test]
fn a_new_coverage_ratio_recomputes_the_cached_coverage_required() {
    // #29: the cached `coverage_required` follows `c` at once instead of at
    // the next `refresh` (c 1.0 → 0.10 used to leave it 10× too high).
    let mut f = Fixture::new();
    f.fund_reserve(50_000 * BRL);
    f.register(guarantee_args(unique_hash(), 20_001 * BRL, 0))
        .unwrap();
    let s = f.state();
    let cover = s.remaining_cover_total;
    assert_eq!(s.coverage_required, cover, "c = 1.0");
    let mode = s.mode;

    f.set_config(vec![CoverageRatioBps(1_000)]).unwrap();
    let s = f.state();
    // ceil(0.10 × cover), in the reserve's favour.
    assert_eq!(s.coverage_required, cover.div_ceil(10));
    assert_eq!(s.mode, mode, "mode is left to refresh");

    // An unchanged `c` leaves it as it is.
    f.set_config(all_params(&f.config())).unwrap();
    assert_eq!(f.state().coverage_required, cover.div_ceil(10));
}

#[test]
fn a_change_to_c_the_nav_bound_or_the_stress_buffer_needs_a_refresh_first() {
    // These fields move the coverage figures or the NAV-move guard: the
    // admin bundles `refresh` before `set_config` in the same transaction.
    let mut f = Fixture::new();
    // Away from slot 0, where a never-refreshed state would look current.
    let mut clk = clock(&f.svm);
    clk.slot = 100;
    f.svm.set_sysvar(&clk);
    let k = f.config().caps;
    for p in [
        CoverageRatioBps(5_000),
        MaxNavMoveBps(k.max_nav_move_bps + 1),
        StressBuffer(1),
    ] {
        // A new slot: the last refresh is now in the past.
        let mut clk = clock(&f.svm);
        clk.slot += 1;
        f.svm.set_sysvar(&clk);
        assert_mutav_err(f.set_config_alone(vec![p]), MutavError::RefreshRequired);
        f.set_config(vec![p]).expect("with a refresh first");
    }
    // An unchanged value, or any other field, needs no refresh.
    let c = f.config();
    f.set_config_alone(vec![
        CoverageRatioBps(c.coverage_ratio_bps),
        StressBuffer(c.caps.stress_buffer),
        MaxTvl(c.caps.max_tvl + 1),
        RiskBandMin(1),
    ])
    .expect("no refresh needed");
    // A refresh in an earlier slot does not count.
    f.refresh().unwrap();
    let mut clk = clock(&f.svm);
    clk.slot += 1;
    f.svm.set_sysvar(&clk);
    assert_mutav_err(
        f.set_config_alone(vec![CoverageRatioBps(6_000)]),
        MutavError::RefreshRequired,
    );
}

// ===========================================================================
// A closed money account never blocks recovery
// ===========================================================================

/// Closes `addr` as the token program would: no data, owned by the system
/// program. `lamports` may stay non-zero (anyone can send lamports to a
/// closed address).
fn close(f: &mut Fixture, addr: &Pubkey, lamports: u64) {
    let mut acc = f.svm.get_account(addr).expect("account");
    acc.data = vec![];
    acc.owner = anchor_lang::solana_program::system_program::ID;
    acc.lamports = lamports;
    f.svm.set_account(*addr, acc).expect("set_account");
}

#[test]
fn closed_money_accounts_block_neither_config_nor_roles_nor_replacement() {
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let (treasury, payments) = (f.treasury, f.payments);
    close(&mut f, &treasury, 0);
    close(&mut f, &payments, 1_000_000);

    // set_config still works.
    let min = f.config().caps.min_request + 1;
    f.set_config(vec![MinRequest(min)])
        .expect("set_config with both money accounts closed");
    assert_eq!(f.config().caps.min_request, min);

    // A new operator and a new pauser still accept their roles.
    let op = solana_keypair::Keypair::new();
    f.svm.airdrop(&op.pubkey(), 1_000_000_000).unwrap();
    f.handover(ROLE_OPERATOR, &op).expect("operator handover");
    assert_eq!(f.config().operator, op.pubkey());
    let pauser = solana_keypair::Keypair::new();
    f.svm.airdrop(&pauser.pubkey(), 1_000_000_000).unwrap();
    f.handover(ROLE_PAUSER, &pauser).expect("pauser handover");

    // The treasury is replaced while the payments account is closed...
    let t2 = f.token_account(&Pubkey::new_unique());
    let ix = f.set_treasury_account_ix(&a, &t2);
    f.send(ix, &admin).expect("replace the treasury");
    assert_eq!(f.config().treasury_account, t2);
    // ...the new treasury's rules still hold (not the operator's account)...
    let owned = f.token_account(&op.pubkey());
    let ix = f.set_treasury_account_ix(&a, &owned);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidTreasuryAccount);
    // ...and the payments account is replaced while the treasury is closed.
    close(&mut f, &t2, 0);
    let p2_owner = Pubkey::new_unique();
    let p2 = f.token_account(&p2_owner);
    let ix = f.set_payments_account_ix(&a, &p2, &t2);
    f.send(ix, &admin).expect("replace the payments account");
    assert_eq!(f.config().payments_account, p2);
    let t3 = f.token_account(&Pubkey::new_unique());
    let ix = f.set_treasury_account_ix(&a, &t3);
    f.send(ix, &admin).expect("replace the treasury again");

    // Open again: an open current account keeps its rules (the capital
    // wallet owns no money account).
    assert_mutav_err(
        f.set_config(vec![MutavCapitalWallet(p2_owner)]),
        MutavError::InvalidParameter,
    );
}

#[test]
fn an_open_operator_owned_money_account_still_blocks_the_operator() {
    // Only a closed account is skipped: an open one owned by the proposed
    // operator is still refused at acceptance (ADR 0020).
    let mut f = Fixture::new();
    let admin = f.admin.insecure_clone();
    let op = solana_keypair::Keypair::new();
    f.svm.airdrop(&op.pubkey(), 1_000_000_000).unwrap();
    let owned = f.token_account(&op.pubkey());
    let ix = f.set_payments_account_ix(&admin.pubkey(), &owned, &f.treasury.clone());
    f.send(ix, &admin).expect("payments owned by a future key");
    let treasury = f.treasury;
    close(&mut f, &treasury, 0);
    assert_mutav_err(
        f.handover(ROLE_OPERATOR, &op),
        MutavError::InvalidPaymentsAccount,
    );
}

#[test]
fn only_a_token_account_or_a_closed_account_passes_at_a_money_address() {
    // Only a system-owned account with no data counts as closed; anything
    // else at the address must decode as a token account of the reserve
    // mint.
    let refused = |edit: &dyn Fn(&mut Fixture, &Pubkey), err: MutavError| {
        let mut f = Fixture::new();
        let treasury = f.treasury;
        edit(&mut f, &treasury);
        let min = f.config().caps.min_request + 1;
        assert_mutav_err(f.set_config(vec![MinRequest(min)]), err);
    };
    // Data owned by the system program.
    refused(
        &|f, t| {
            let mut acc = f.svm.get_account(t).unwrap();
            acc.owner = anchor_lang::solana_program::system_program::ID;
            f.svm.set_account(*t, acc).unwrap();
        },
        MutavError::InvalidTreasuryAccount,
    );
    // An empty account owned by another program is not "closed".
    refused(
        &|f, t| {
            let mut acc = f.svm.get_account(t).unwrap();
            acc.data = vec![];
            acc.owner = mutav::ID;
            f.svm.set_account(*t, acc).unwrap();
        },
        MutavError::InvalidTreasuryAccount,
    );
    // A mint of the token program at the address.
    refused(
        &|f, t| {
            let mint = f.svm.get_account(&f.reserve_mint).unwrap();
            f.svm.set_account(*t, mint).unwrap();
        },
        MutavError::InvalidTreasuryAccount,
    );
    // A token account of another mint.
    refused(
        &|f, t| {
            let payer = f.payer.insecure_clone();
            let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
            let other = create_token_account(
                &mut f.svm,
                &payer,
                &other_mint,
                &Pubkey::new_unique(),
                &TOKEN_PROGRAM,
            );
            let acc = f.svm.get_account(&other).unwrap();
            f.svm.set_account(*t, acc).unwrap();
        },
        MutavError::InvalidMint,
    );
}

// ===========================================================================
// Protocol bounds and effective values (ADR 0033 §5)
// ===========================================================================

#[test]
fn set_protocol_config_bounds_and_authority() {
    use ProtocolParam::*;
    let mut f = Fixture::new();
    let refused = [
        FeeTakeBps(MAX_FEE_TAKE_BPS + 1),
        MinCoverageRatioBps(MIN_COVERAGE_RATIO_BPS - 1),
        MinCoverageRatioBps(MAX_COVERAGE_RATIO_BPS + 1),
        MinCoverageRatioBps(0),
        MaxCoverAdjustBpsCeiling(MAX_COVER_ADJUST_BPS + 1),
        MaxCoverAdjustBpsCeiling(u16::MAX),
    ];
    let before = f.protocol();
    for p in refused {
        assert_mutav_err(f.set_protocol_config(vec![p]), MutavError::InvalidParameter);
    }
    // 1..=3 params, no field twice.
    assert_mutav_err(f.set_protocol_config(vec![]), MutavError::InvalidParameter);
    assert_mutav_err(
        f.set_protocol_config(vec![FeeTakeBps(1), FeeTakeBps(1)]),
        MutavError::DuplicateParam,
    );
    assert_mutav_err(
        f.set_protocol_config(vec![
            FeeTakeBps(1),
            MinCoverageRatioBps(2_000),
            MaxCoverAdjustBpsCeiling(1),
            FeeTakeBps(2),
        ]),
        MutavError::InvalidParameter,
    );
    // Only the admin: not the operator, not the pauser.
    for k in [f.operator.insecure_clone(), f.pauser.insecure_clone()] {
        let ix = f.set_protocol_config_ix(&k.pubkey(), vec![FeeTakeBps(1)]);
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    let after = f.protocol();
    assert_eq!(
        (
            after.fee_take_bps,
            after.min_coverage_ratio_bps,
            after.max_cover_adjust_bps_ceiling
        ),
        (
            before.fee_take_bps,
            before.min_coverage_ratio_bps,
            before.max_cover_adjust_bps_ceiling
        )
    );

    // The edges, all three in one call: one event each, on the protocol.
    let meta = f
        .set_protocol_config(vec![
            FeeTakeBps(MAX_FEE_TAKE_BPS),
            MinCoverageRatioBps(MAX_COVERAGE_RATIO_BPS),
            MaxCoverAdjustBpsCeiling(0),
        ])
        .expect("edges");
    let ev = events::<ProtocolConfigUpdated>(&meta);
    assert_eq!(
        ev.iter().map(|e| e.field).collect::<Vec<_>>(),
        vec![
            field::FEE_TAKE_BPS,
            field::MIN_COVERAGE_RATIO_BPS,
            field::MAX_COVER_ADJUST_BPS_CEILING
        ]
    );
    assert!(ev.iter().all(|e| e.protocol == f.pdas.protocol));
    let p = f.protocol();
    assert_eq!(
        (
            p.fee_take_bps,
            p.min_coverage_ratio_bps,
            p.max_cover_adjust_bps_ceiling
        ),
        (MAX_FEE_TAKE_BPS, MAX_COVERAGE_RATIO_BPS, 0)
    );
}

#[test]
fn coverage_uses_the_protocol_floor_above_the_reserve_ratio() {
    // c_eff = max(R.c, P.min_coverage_ratio_bps).
    let mut f = Fixture::new();
    f.fund_reserve(50_000 * BRL);
    f.register(guarantee_args(unique_hash(), 20_001 * BRL, 0))
        .unwrap();
    f.set_config(vec![CoverageRatioBps(2_000)]).unwrap();
    let cover = f.state().remaining_cover_total;
    assert_eq!(f.state().coverage_required, (cover * 2).div_ceil(10));

    // The floor rises above R's c (no reserve is rewritten): coverage uses
    // the floor from the next refresh on.
    f.set_protocol_config(vec![ProtocolParam::MinCoverageRatioBps(5_000)])
        .unwrap();
    assert_eq!(f.config().coverage_ratio_bps, 2_000);
    f.refresh().unwrap();
    assert_eq!(f.state().coverage_required, cover.div_ceil(2));

    // While R's c is below the floor, every `set_reserve_config` is refused
    // until the call also lifts c to at least the floor.
    assert_mutav_err(
        f.set_config(vec![MaxTvl(f.config().caps.max_tvl + 1)]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        f.set_config(vec![CoverageRatioBps(4_999)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![CoverageRatioBps(6_000)]).unwrap();
    assert_eq!(f.state().coverage_required, (cover * 6).div_ceil(10));

    // The floor drops back: R's own c applies again.
    f.set_protocol_config(vec![ProtocolParam::MinCoverageRatioBps(1_000)])
        .unwrap();
    f.refresh().unwrap();
    assert_eq!(f.state().coverage_required, (cover * 6).div_ceil(10));
}

#[test]
fn cover_adjustment_uses_the_protocol_ceiling_below_the_reserve_cap() {
    // cap_eff = min(R.max_cover_adjust_bps, P.max_cover_adjust_bps_ceiling).
    use mutav::AdjustCoverArgs;
    let t0 = 1_700_000_000;
    let mut f = Fixture::new();
    set_time(&mut f.svm, t0);
    f.fund_reserve(10_000 * BRL);
    f.set_config(vec![
        MaxCoverAdjustBps(450),
        MaxCoverAdjustUntil(t0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    // A cap above the ceiling is refused when written.
    f.set_protocol_config(vec![ProtocolParam::MaxCoverAdjustBpsCeiling(100)])
        .unwrap();
    assert_mutav_err(
        f.set_config(vec![MaxCoverAdjustBps(101)]),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.config().caps.max_cover_adjust_bps, 450);

    let g = f.registered(guarantee_args(unique_hash(), 1_000 * BRL, 0));
    let (k, sq) = (g.k, g.seq());
    let adjust = |f: &mut Fixture, default_cover| {
        f.adjust_cover(AdjustCoverArgs {
            agency_key: k,
            agency_seq: sq,
            covers: [default_cover, 0, 0, 0],
            refs_root: unique_hash(),
        })
    };
    // R's 4.5% is cut to the ceiling's 1%.
    assert_mutav_err(
        adjust(&mut f, 1_045 * BRL),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    assert_mutav_err(
        adjust(&mut f, 1_010 * BRL + 1),
        MutavError::CoverAdjustmentOutOfBounds,
    );
    // A zero ceiling turns adjustments off whatever R says.
    f.set_protocol_config(vec![ProtocolParam::MaxCoverAdjustBpsCeiling(0)])
        .unwrap();
    assert_mutav_err(adjust(&mut f, 1_001 * BRL), MutavError::CoverAdjustmentOff);
    f.set_protocol_config(vec![ProtocolParam::MaxCoverAdjustBpsCeiling(100)])
        .unwrap();
    adjust(&mut f, 1_010 * BRL).expect("within the ceiling");
}

#[test]
fn layout_pass_reserve_params_bounds() {
    let mut f = Fixture::new();
    let c = f.config();
    // No product exists yet: no mask bit names one.
    assert_eq!(f.protocol().product_count, 0);
    for m in [1u64, 1 << 63, u64::MAX] {
        assert_mutav_err(
            f.set_config(vec![ProductMask(m)]),
            MutavError::InvalidParameter,
        );
    }
    // Bands ordered.
    f.set_config(vec![RiskBandMin(3), RiskBandMax(3)])
        .expect("min = max");
    assert_mutav_err(
        f.set_config(vec![RiskBandMin(4)]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        f.set_config(vec![RiskBandMax(2)]),
        MutavError::InvalidParameter,
    );
    // close_delay ∈ {0} ∪ [max(30d, max_reinstate_age), 365d].
    for d in [1, MIN_CLOSE_DELAY_SECS - 1, MAX_CLOSE_DELAY_SECS + 1, -1] {
        assert_mutav_err(
            f.set_config(vec![CloseDelaySecs(d)]),
            MutavError::InvalidParameter,
        );
    }
    for d in [MIN_CLOSE_DELAY_SECS, MAX_CLOSE_DELAY_SECS, 0] {
        f.set_config(vec![CloseDelaySecs(d)]).expect("close delay");
    }
    let age = MIN_CLOSE_DELAY_SECS + 86_400;
    f.set_config(vec![MaxReinstateAge(age)]).unwrap();
    assert_mutav_err(
        f.set_config(vec![CloseDelaySecs(MIN_CLOSE_DELAY_SECS)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![CloseDelaySecs(age)])
        .expect("at the reinstate age");
    // Raising the reinstate age past a set delay is refused too.
    assert_mutav_err(
        f.set_config(vec![MaxReinstateAge(age + 1)]),
        MutavError::InvalidParameter,
    );
    // settle_grace ∈ [7d, 365d].
    for g in [0, MIN_SETTLE_GRACE_SECS - 1, MAX_SETTLE_GRACE_SECS + 1] {
        assert_mutav_err(
            f.set_config(vec![SettleGraceSecs(g)]),
            MutavError::InvalidParameter,
        );
    }
    for g in [MIN_SETTLE_GRACE_SECS, MAX_SETTLE_GRACE_SECS] {
        f.set_config(vec![SettleGraceSecs(g)])
            .expect("settle grace");
    }
    // disabled_ops ⊆ 0b111.
    for d in [0b1000u8, 0xff] {
        assert_mutav_err(
            f.set_config(vec![DisabledOps(d)]),
            MutavError::InvalidParameter,
        );
    }
    f.set_config(vec![DisabledOps(KNOWN_DISABLED_OPS)])
        .expect("every known op");
    f.set_config(vec![DisabledOps(0)]).unwrap();
    assert_eq!(f.config().product_mask, c.product_mask);

    // An agency root (no proof is built yet, plan D18) fails closed: a
    // stored one blocks every update.
    let mut c = f.config();
    c.agency_root = [1; 32];
    f.write_config(&c);
    assert_mutav_err(
        f.set_config(vec![MaxTvl(c.caps.max_tvl + 1)]),
        MutavError::InvalidParameter,
    );
}

#[test]
fn a_product_mask_names_only_products_that_exist() {
    let mut f = Fixture::new();
    // Products land in a later step: inject the count.
    let mut p = f.protocol();
    p.product_count = 3;
    f.write_protocol(&p);
    f.set_config(vec![ProductMask(0b111)])
        .expect("three products");
    assert_mutav_err(
        f.set_config(vec![ProductMask(0b1000)]),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.config().product_mask, 0b111);
}

// ===========================================================================
// Two reserves: a reserve's accounts never stand in for another's
// ===========================================================================

/// The fixture's reserve 0, promoted, and a reserve 1 on a second mint.
fn two_reserves() -> Fixture {
    let mut f = Fixture::new();
    let payer = f.payer.insecure_clone();
    let mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let mut account = || {
        create_token_account(
            &mut f.svm,
            &payer,
            &mint,
            &Pubkey::new_unique(),
            &TOKEN_PROGRAM,
        )
    };
    let (treasury, payments) = (account(), account());
    let accts = InitAccounts {
        payer: payer.pubkey(),
        upgrade_authority: payer.pubkey(),
        reserve_mint: mint,
        reserve_token_program: TOKEN_PROGRAM,
        treasury,
        payments,
    };
    let admin = f.admin.pubkey();
    let ix = init_reserve_ix(&accts, &admin, f.init_args().reserve_args(1));
    f.send_init(ix, &admin).expect("reserve 1");
    f
}

/// The Anchor error code a failed transaction returned.
fn anchor_code(res: litesvm::types::TransactionResult) -> u32 {
    use solana_instruction::error::InstructionError;
    use solana_transaction_error::TransactionError;
    match res {
        Err(e) => match e.err {
            TransactionError::InstructionError(_, InstructionError::Custom(c)) => c,
            other => panic!("expected a custom error, got {other:?}"),
        },
        Ok(_) => panic!("expected a refusal, transaction succeeded"),
    }
}

#[test]
fn another_reserves_config_never_matches_this_reserves_accounts() {
    use anchor_lang::error::ErrorCode::{ConstraintHasOne, ConstraintSeeds};
    let mut f = two_reserves();
    let (p0, p1) = (Pdas::new(0), Pdas::new(1));
    let admin = f.admin.insecure_clone();
    let mismatch = [ConstraintHasOne as u32, ConstraintSeeds as u32];

    // set_reserve_config: reserve 1's config with reserve 0's state and
    // money accounts, and reserve 0's config with reserve 1's state.
    let mut ix = f.set_config_ix(&admin.pubkey(), vec![MaxTvl(1)]);
    assert_eq!(ix.accounts[2].pubkey, p0.config);
    ix.accounts[2].pubkey = p1.config;
    let code = anchor_code(f.send(ix, &admin));
    assert!(mismatch.contains(&code), "set_reserve_config: {code}");
    let mut ix = f.set_config_ix(&admin.pubkey(), vec![MaxTvl(1)]);
    assert_eq!(ix.accounts[3].pubkey, p0.state);
    ix.accounts[3].pubkey = p1.state;
    let code = anchor_code(f.send(ix, &admin));
    assert!(mismatch.contains(&code), "set_reserve_config state: {code}");

    // refresh: reserve 1's config with reserve 0's children, and the reverse
    // for the state.
    let payer = f.payer.insecure_clone();
    let mut ix = f.refresh_ix();
    assert_eq!(ix.accounts[1].pubkey, p0.config);
    ix.accounts[1].pubkey = p1.config;
    let code = anchor_code(send_ix(&mut f.svm, ix, &[&payer]));
    assert!(mismatch.contains(&code), "refresh: {code}");
    let mut ix = f.refresh_ix();
    ix.accounts[2].pubkey = p1.state;
    let code = anchor_code(send_ix(&mut f.svm, ix, &[&payer]));
    assert!(mismatch.contains(&code), "refresh state: {code}");

    // Reserve 0 is untouched; each reserve still refreshes on its own.
    assert_eq!(f.config().caps.max_tvl, test_caps().max_tvl);
    f.refresh().expect("reserve 0 refresh");
    f.pdas = p1;
    f.refresh().expect("reserve 1 refresh");
}
