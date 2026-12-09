//! `initialize_protocol`, `init_reserve` and `promote_reserve` (spec §5.1,
//! ADR 0033): upgrade-authority gate, accounts created, bounds, roles, the
//! reserve index counter, the sandbox, MUTAV money-flow separation.

use anchor_lang::{prelude::Pubkey, AccountDeserialize};
use anchor_spl::token_interface::{Mint, TokenAccount};
use mutav::{
    constants::*,
    errors::MutavError,
    events::{ProtocolInitialized, ReserveInitialized, ReservePromoted},
};
use mutav_tests::helpers::*;
use solana_account::Account;
use solana_keypair::Keypair;
use solana_signer::Signer;

fn mint_at(f: &Fixture, addr: &Pubkey) -> Mint {
    let acc = f.svm.get_account(addr).expect("mint");
    Mint::try_deserialize(&mut acc.data.as_slice()).expect("decode mint")
}

fn token_at(f: &Fixture, addr: &Pubkey) -> TokenAccount {
    let acc = f.svm.get_account(addr).expect("token account");
    TokenAccount::try_deserialize(&mut acc.data.as_slice()).expect("decode token account")
}

/// `initialize_protocol` with the default args, then `init_reserve(0)` with
/// `accts`, signed by the admin.
fn init_reserve_with(f: &mut Fixture, accts: &InitAccounts) -> litesvm::types::TransactionResult {
    let args = f.init_args();
    f.initialize_protocol(&args).expect("initialize_protocol");
    let admin = f.admin.pubkey();
    let ix = init_reserve_ix(accts, &admin, args.reserve_args(0));
    f.send_init(ix, &admin)
}

/// A second BRS mint with its own treasury and payments accounts.
fn second_reserve_accounts(f: &mut Fixture) -> InitAccounts {
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let mut account = || {
        create_token_account(
            &mut f.svm,
            &payer,
            &other_mint,
            &Pubkey::new_unique(),
            &TOKEN_PROGRAM,
        )
    };
    let (treasury, payments) = (account(), account());
    let locked_source = locked_source(
        &mut f.svm,
        &payer,
        &other_mint,
        &payer.pubkey(),
        &TOKEN_PROGRAM,
    );
    InitAccounts {
        payer: payer.pubkey(),
        upgrade_authority: payer.pubkey(),
        reserve_mint: other_mint,
        reserve_token_program: TOKEN_PROGRAM,
        treasury,
        payments,
        locked_source,
    }
}

#[test]
fn initialize_protocol_creates_the_singleton() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    let meta = f.initialize_protocol(&args).expect("initialize_protocol");
    let acc = f.svm.get_account(&f.pdas.protocol).unwrap();
    assert_eq!(acc.owner, mutav::ID);
    assert_eq!(acc.data.len(), PROTOCOL_CONFIG_SIZE);
    let p = f.protocol();
    let (_, bump) = Pubkey::find_program_address(&[PROTOCOL_SEED], &mutav::ID);
    assert_eq!((p.version, p.bump), (PROGRAM_LAYOUT_VERSION, bump));
    assert_eq!((p.admin, p.pauser), (args.admin, args.pauser));
    assert_eq!(p.fee_take_bps, args.fee_take_bps);
    assert_eq!(p.min_coverage_ratio_bps, TEST_MIN_COVERAGE_RATIO_BPS);
    assert_eq!(
        p.max_cover_adjust_bps_ceiling,
        TEST_MAX_COVER_ADJUST_BPS_CEILING
    );
    assert_eq!(p.paused, 0);
    assert_eq!(p.guardians, [Pubkey::default(); 3]);
    assert_eq!((p.reserve_count, p.product_count), (0, 0));
    assert_eq!(p._reserved, [0; 177]);

    let ev = events::<ProtocolInitialized>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].protocol, f.pdas.protocol);
    assert_eq!((ev[0].admin, ev[0].pauser), (args.admin, args.pauser));
    assert_eq!(ev[0].fee_take_bps, args.fee_take_bps);
}

#[test]
fn initialize_creates_the_reserve() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).expect("initialize_protocol");
    let meta = f.init_reserve(&args).expect("init_reserve");
    let p = f.pdas;

    // ReserveConfig.
    let acc = f.svm.get_account(&p.config).unwrap();
    assert_eq!(acc.owner, mutav::ID);
    assert_eq!(acc.data.len(), RESERVE_CONFIG_SIZE);
    let c = f.config();
    assert_eq!(c.version, PROGRAM_LAYOUT_VERSION);
    let (_, config_bump) =
        Pubkey::find_program_address(&[SEGMENT_SEED, &0u32.to_le_bytes()], &mutav::ID);
    let (_, authority_bump) =
        Pubkey::find_program_address(&[AUTHORITY_SEED, p.config.as_ref()], &mutav::ID);
    assert_eq!(c.bump, config_bump);
    assert_eq!(c.authority_bump, authority_bump);
    assert_eq!(c.reserve_index, 0);
    assert_eq!(c.protocol, p.protocol);
    assert_eq!(c.operator, args.operator);
    assert_eq!(c.reserve_mint, f.reserve_mint);
    assert_eq!(c.reserve_token_program, TOKEN_PROGRAM);
    assert_eq!(c.reserve_decimals, BRS_DECIMALS);
    assert_eq!(c.share_mint, p.share_mint);
    assert_eq!(c.coverage_ratio_bps, args.coverage_ratio_bps);
    assert_eq!(c.payments_account, f.payments);
    assert_eq!(c.treasury_account, f.treasury);
    assert_eq!(c.investor_allowlist_root, [0; 32]);
    assert_eq!(c.caps.max_tvl, args.caps.max_tvl);
    assert_eq!(c.caps.max_nav_move_bps, args.caps.max_nav_move_bps);
    assert_eq!(c.mutav_capital_wallet, args.mutav_capital_wallet);
    assert_eq!(c.jurisdiction, *b"BR");
    assert_eq!(c.settle_grace_secs, TEST_SETTLE_GRACE_SECS);
    assert_eq!(c.close_delay_secs, 0);
    // Every reserve starts in its sandbox (ADR 0033 §7).
    assert_eq!(c.status_flags, RESERVE_SANDBOX);
    assert!(c.is_sandboxed());
    // Pilot defaults: no features, zero padding.
    assert_eq!(c.feature_flags, 0);
    assert_eq!(c.caps._reserved, [0; 14]);
    assert_eq!(c._reserved, [0; 496]);
    assert_eq!(c.max_cover_adjust_until, 0);
    assert_eq!(f.protocol().reserve_count, 1);

    // VaultState: empty.
    let acc = f.svm.get_account(&p.state).unwrap();
    assert_eq!(acc.owner, mutav::ID);
    assert_eq!(acc.data.len(), VAULT_STATE_SIZE);
    let s = f.state();
    assert_eq!(s.version, PROGRAM_LAYOUT_VERSION);
    assert_eq!(s.reserve_config, p.config);
    assert_eq!(s.mode, MODE_NORMAL);
    // The locked minimum shares, booked as a deposit at par (ADR 0038 d1).
    assert_eq!(s.brs_balance, LOCKED_MIN_SHARES);
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES);
    assert_eq!(
        (s.deposited_assets_total, s.minted_shares_total),
        (LOCKED_MIN_SHARES, LOCKED_MIN_SHARES)
    );
    assert_eq!(
        (s.nav_per_share, s.nav_guard_baseline),
        (NAV_SCALE, NAV_SCALE)
    );
    assert_eq!(f.balance(&p.reserve), LOCKED_MIN_SHARES);
    assert_eq!(f.balance(&p.locked_shares), LOCKED_MIN_SHARES);
    assert_eq!(f.share_supply(), LOCKED_MIN_SHARES);
    assert_eq!(f.balance(&f.locked_source), 0, "paid by the payer");
    // The locked shares' token authority is their own PDA.
    let locked = f.svm.get_account(&p.locked_shares).unwrap();
    assert_eq!(locked.owner, TOKEN_PROGRAM);
    assert_eq!(&locked.data[32..64], p.locked_shares.as_ref());
    assert_eq!(s.next_redeem_seq, 0);
    assert!(!s.fulfil_halted);
    assert_eq!((s.income_total, s.inflow_nav), (0, 0));
    assert_eq!((s.unsolicited_total, s.backstop_total), (0, 0));
    assert_eq!(s._reserved, [0; 412]);

    // Share mint: 6 dp, mint and freeze authority = vault authority; the
    // supply is the locked minimum (ADR 0038 d1).
    let m = mint_at(&f, &p.share_mint);
    assert_eq!(m.decimals, SHARE_DECIMALS);
    assert_eq!(m.supply, LOCKED_MIN_SHARES);
    assert_eq!(m.mint_authority, Some(p.authority).into());
    assert_eq!(m.freeze_authority, Some(p.authority).into());
    assert_eq!(
        f.svm.get_account(&p.share_mint).unwrap().owner,
        TOKEN_PROGRAM
    );

    // Four token accounts, each a PDA owned by the vault authority.
    for (addr, mint) in [
        (p.reserve, f.reserve_mint),
        (p.pending_deposits, f.reserve_mint),
        (p.pending_redemptions, p.share_mint),
        (p.claims, f.reserve_mint),
    ] {
        let t = token_at(&f, &addr);
        assert_eq!(t.owner, p.authority);
        assert_eq!(t.mint, mint);
        // `reserve` holds the locked minimum's BRS (ADR 0038 d1).
        let held = if addr == p.reserve {
            LOCKED_MIN_SHARES
        } else {
            0
        };
        assert_eq!(t.amount, held);
    }
    // The income inbox (ADR 0017): the vault authority's associated token
    // account for BRS, empty, and not one of the reserve's PDA accounts.
    let inbox = f.income_inbox();
    let t = token_at(&f, &inbox);
    assert_eq!(
        (t.owner, t.mint, t.amount),
        (p.authority, f.reserve_mint, 0)
    );
    assert_ne!(inbox, p.reserve);
    // The vault authority holds no data.
    assert!(f
        .svm
        .get_account(&p.authority)
        .is_none_or(|a| a.data.is_empty()));

    // Event.
    let ev = events::<ReserveInitialized>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].reserve, p.config);
    assert_eq!(ev[0].reserve_index, 0);
    assert_eq!(ev[0].status_flags, RESERVE_SANDBOX);
    assert_eq!(ev[0].operator, args.operator);
    assert_eq!(ev[0].reserve_mint, f.reserve_mint);
    assert_eq!(ev[0].share_mint, p.share_mint);
}

#[test]
fn initialize_fits_in_legacy_transactions() {
    let f = Fixture::uninitialized();
    let args = f.init_args();
    let payer = f.payer.pubkey();
    let ix = initialize_protocol_ix(&payer, &payer, args.protocol_args());
    let size = tx_size(&[ix], &payer, 1);
    assert!(size <= 1_232, "initialize_protocol tx is {size} bytes");
    let ix = init_reserve_ix(&f.init_accounts(), &f.admin.pubkey(), args.reserve_args(0));
    let ixs = [set_compute_unit_limit(INITIALIZE_COMPUTE_UNIT_LIMIT), ix];
    let size = tx_size(&ixs, &payer, 2);
    assert!(size <= 1_232, "init_reserve tx is {size} bytes");
}

#[test]
fn initialize_only_by_the_upgrade_authority() {
    let mut f = Fixture::uninitialized();
    let intruder = Keypair::new();
    let ix = initialize_protocol_ix(
        &f.payer.pubkey(),
        &intruder.pubkey(),
        f.init_args().protocol_args(),
    );
    let payer = f.payer.insecure_clone();
    let res = send_ix(&mut f.svm, ix, &[&payer, &intruder]);
    assert_mutav_err(res, MutavError::Unauthorized);
    assert!(f.svm.get_account(&f.pdas.protocol).is_none());

    // A program with no upgrade authority (immutable) cannot be initialized.
    set_upgrade_authority(&mut f.svm, None);
    let res = f.initialize(f.init_args());
    assert_mutav_err(res, MutavError::Unauthorized);
}

#[test]
fn second_initialize_fails() {
    let mut f = Fixture::new();
    let args = f.init_args();
    assert_already_in_use(f.initialize_protocol(&args));
    // Reserve 0 again: its config account exists.
    assert_already_in_use(f.init_reserve(&args));
    assert_eq!(f.protocol().reserve_count, 1);
}

#[test]
fn init_reserve_index_must_equal_the_reserve_count() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).unwrap();
    let admin = f.admin.pubkey();
    // Index 1 while the count is 0.
    let ix = init_reserve_ix(&f.init_accounts(), &admin, args.reserve_args(1));
    assert_mutav_err(f.send_init(ix, &admin), MutavError::InvalidParameter);
    assert!(f.svm.get_account(&reserve_pda(1)).is_none());
    assert_eq!(f.protocol().reserve_count, 0);

    f.init_reserve(&args).expect("reserve 0");
    assert_eq!(f.protocol().reserve_count, 1);
    // Index 0 again (its config exists), and index 2 skipping 1.
    let accts = second_reserve_accounts(&mut f);
    let ix = init_reserve_ix(&accts, &admin, args.reserve_args(0));
    assert_already_in_use(f.send_init(ix, &admin));
    let ix = init_reserve_ix(&accts, &admin, args.reserve_args(2));
    assert_mutav_err(f.send_init(ix, &admin), MutavError::InvalidParameter);
    assert!(f.svm.get_account(&reserve_pda(2)).is_none());
    assert_eq!(f.protocol().reserve_count, 1);
}

#[test]
fn a_second_reserve_gets_its_own_accounts() {
    let mut f = Fixture::new();
    let admin = f.admin.pubkey();
    let accts = second_reserve_accounts(&mut f);
    let ix = init_reserve_ix(&accts, &admin, f.init_args().reserve_args(1));
    f.send_init(ix, &admin).expect("second reserve");
    assert_eq!(f.protocol().reserve_count, 2);

    let (p0, p1) = (Pdas::new(0), Pdas::new(1));
    assert_eq!(p0.protocol, p1.protocol);
    for (a, b) in [
        (p0.config, p1.config),
        (p0.state, p1.state),
        (p0.authority, p1.authority),
        (p0.share_mint, p1.share_mint),
        (p0.reserve, p1.reserve),
        (p0.pending_deposits, p1.pending_deposits),
        (p0.pending_redemptions, p1.pending_redemptions),
        (p0.claims, p1.claims),
        (p0.unsolicited, p1.unsolicited),
    ] {
        assert_ne!(a, b);
    }
    let acc = f.svm.get_account(&p1.config).unwrap();
    let c1 = mutav::state::ReserveConfig::try_deserialize(&mut acc.data.as_slice()).unwrap();
    assert_eq!(c1.reserve_index, 1);
    assert_eq!(c1.reserve_mint, accts.reserve_mint);
    assert!(c1.is_sandboxed());
    let acc = f.svm.get_account(&p1.state).unwrap();
    let s1 = mutav::state::VaultState::try_deserialize(&mut acc.data.as_slice()).unwrap();
    assert_eq!(s1.reserve_config, p1.config);
    // Reserve 0 is untouched and still promoted.
    assert_eq!(f.config().reserve_mint, f.reserve_mint);
    assert!(!f.config().is_sandboxed());
}

#[test]
fn init_reserve_only_by_the_admin() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).unwrap();
    let intruder = Keypair::new();
    let ix = init_reserve_ix(&f.init_accounts(), &intruder.pubkey(), args.reserve_args(0));
    let res = send_ixs(
        &mut f.svm,
        &[set_compute_unit_limit(INITIALIZE_COMPUTE_UNIT_LIMIT), ix],
        &[&f.payer.insecure_clone(), &intruder],
    );
    assert_mutav_err(res, MutavError::Unauthorized);
}

#[test]
fn promote_reserve_clears_the_sandbox_once() {
    let mut f = Fixture::uninitialized();
    f.initialize(f.init_args()).unwrap();
    assert!(f.config().is_sandboxed());

    // Only the admin.
    let intruder = Keypair::new();
    let ix = promote_reserve_ix(&intruder.pubkey(), 0);
    assert_mutav_err(f.send(ix, &intruder), MutavError::Unauthorized);
    let op = f.operator.insecure_clone();
    let ix = promote_reserve_ix(&op.pubkey(), 0);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    assert!(f.config().is_sandboxed());

    let meta = f.promote().expect("promote");
    let c = f.config();
    assert!(!c.is_sandboxed());
    assert_eq!(c.status_flags & RESERVE_SANDBOX, 0);
    let ev = events::<ReservePromoted>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].reserve, f.pdas.config);
    let up = events::<mutav::events::ConfigUpdated>(&meta);
    assert_eq!(up.len(), 1);
    assert_eq!(
        (up[0].reserve, up[0].field),
        (f.pdas.config, field::STATUS_FLAGS)
    );

    // Twice is refused.
    assert_mutav_err(f.promote(), MutavError::InvalidParameter);
}

#[test]
fn fee_take_bounded_by_program_max() {
    let mut f = Fixture::uninitialized();
    let mut args = f.init_args();
    args.fee_take_bps = MAX_FEE_TAKE_BPS + 1;
    assert_mutav_err(f.initialize(args), MutavError::InvalidParameter);

    let mut args = f.init_args();
    args.fee_take_bps = MAX_FEE_TAKE_BPS;
    f.initialize(args).expect("3_000 bps is allowed");
    assert_eq!(f.protocol().fee_take_bps, 3_000);
}

#[test]
fn initialize_protocol_bounds() {
    // The coverage floor in [MIN_COVERAGE_RATIO_BPS, MAX_COVERAGE_RATIO_BPS]
    // and the cover-adjust ceiling ≤ MAX_COVER_ADJUST_BPS (ADR 0033 §5).
    let cases: Vec<Box<dyn Fn(&mut mutav::InitializeProtocolArgs)>> = vec![
        Box::new(|a| a.min_coverage_ratio_bps = MIN_COVERAGE_RATIO_BPS - 1),
        Box::new(|a| a.min_coverage_ratio_bps = MAX_COVERAGE_RATIO_BPS + 1),
        Box::new(|a| a.max_cover_adjust_bps_ceiling = MAX_COVER_ADJUST_BPS + 1),
        Box::new(|a| a.admin = Pubkey::default()),
        Box::new(|a| a.pauser = Pubkey::default()),
    ];
    for (i, case) in cases.iter().enumerate() {
        let mut f = Fixture::uninitialized();
        let mut a = f.init_args().protocol_args();
        case(&mut a);
        let payer = f.payer.insecure_clone();
        let ix = initialize_protocol_ix(&payer.pubkey(), &payer.pubkey(), a);
        let res = send_ix(&mut f.svm, ix, &[&payer]);
        assert!(res.is_err(), "case {i} should fail");
        assert_mutav_err(res, MutavError::InvalidParameter);
    }
    // The edges are accepted.
    let mut f = Fixture::uninitialized();
    let mut a = f.init_args().protocol_args();
    a.min_coverage_ratio_bps = MAX_COVERAGE_RATIO_BPS;
    a.max_cover_adjust_bps_ceiling = MAX_COVER_ADJUST_BPS;
    let payer = f.payer.insecure_clone();
    let ix = initialize_protocol_ix(&payer.pubkey(), &payer.pubkey(), a);
    send_ix(&mut f.svm, ix, &[&payer]).expect("edges");
}

#[test]
fn coverage_ratio_bounded_by_program_min() {
    // ADR 0016: c ≥ 0.10, so 999 is refused and 1_000 is the floor.
    assert_eq!(MIN_COVERAGE_RATIO_BPS, 1_000);
    let mut f = Fixture::uninitialized();
    let mut args = f.init_args();
    args.coverage_ratio_bps = MIN_COVERAGE_RATIO_BPS - 1;
    assert_mutav_err(f.initialize(args), MutavError::InvalidParameter);

    for c in [MIN_COVERAGE_RATIO_BPS, 5_000] {
        let mut f = Fixture::uninitialized();
        let mut args = f.init_args();
        args.coverage_ratio_bps = c;
        f.initialize(args).expect("c at or above the floor");
        assert_eq!(f.config().coverage_ratio_bps, c);
    }
}

#[test]
fn init_reserve_coverage_ratio_bounded_by_the_protocol_floor() {
    // The protocol floor above the program minimum binds `init_reserve`.
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    let payer = f.payer.insecure_clone();
    let mut pa = args.protocol_args();
    pa.min_coverage_ratio_bps = 2_500;
    let ix = initialize_protocol_ix(&payer.pubkey(), &payer.pubkey(), pa);
    send_ix(&mut f.svm, ix, &[&payer]).unwrap();
    let mut a = args.clone();
    a.coverage_ratio_bps = 2_499;
    assert_mutav_err(f.init_reserve(&a), MutavError::InvalidParameter);
    a.coverage_ratio_bps = 2_500;
    f.init_reserve(&a).expect("c at the protocol floor");
}

#[test]
fn roles_must_be_distinct_and_set() {
    // The pauser vs the admin: `initialize_protocol`.
    let mut f = Fixture::uninitialized();
    let mut a = f.init_args();
    a.pauser = a.admin;
    assert_mutav_err(f.initialize(a), MutavError::RolesNotDistinct);

    // The operator vs the admin and the pauser: `init_reserve`.
    for which in 0..2 {
        let mut f = Fixture::uninitialized();
        let mut a = f.init_args();
        a.operator = if which == 0 { a.admin } else { a.pauser };
        assert_mutav_err(f.initialize(a), MutavError::RolesNotDistinct);
    }

    for which in 0..3 {
        let mut f = Fixture::uninitialized();
        let mut a = f.init_args();
        match which {
            0 => a.admin = Pubkey::default(),
            1 => a.operator = Pubkey::default(),
            _ => a.pauser = Pubkey::default(),
        }
        assert_mutav_err(f.initialize(a), MutavError::InvalidParameter);
    }
}

#[test]
fn params_out_of_program_bounds_rejected() {
    let cases: Vec<Box<dyn Fn(&mut InitializeArgs)>> = vec![
        // Coverage ratio below the 0.10 floor (ADR 0016).
        Box::new(|a| a.coverage_ratio_bps = MIN_COVERAGE_RATIO_BPS - 1),
        Box::new(|a| a.coverage_ratio_bps = 0),
        Box::new(|a| a.caps.max_nav_move_bps = 10_001),
        Box::new(|a| a.caps.min_request = a.caps.max_request + 1),
    ];
    for (i, case) in cases.iter().enumerate() {
        let mut f = Fixture::uninitialized();
        let mut a = f.init_args();
        case(&mut a);
        let res = f.initialize(a);
        assert!(res.is_err(), "case {i} should fail");
        assert_mutav_err(res, MutavError::InvalidParameter);
    }
}

#[test]
fn init_reserve_eligibility_and_timing_bounds() {
    // ADR 0033 §4, ADR 0036 §6: no product exists yet, bands ordered,
    // settle grace in [7d, 365d], an upper-case jurisdiction.
    let cases: Vec<Box<dyn Fn(&mut mutav::InitReserveArgs)>> = vec![
        Box::new(|a| a.product_mask = 1),
        Box::new(|a| {
            a.risk_band_min = 5;
            a.risk_band_max = 4;
        }),
        Box::new(|a| a.settle_grace_secs = MIN_SETTLE_GRACE_SECS - 1),
        Box::new(|a| a.settle_grace_secs = MAX_SETTLE_GRACE_SECS + 1),
        Box::new(|a| a.jurisdiction = *b"br"),
    ];
    for (i, case) in cases.iter().enumerate() {
        let mut f = Fixture::uninitialized();
        let args = f.init_args();
        f.initialize_protocol(&args).unwrap();
        let mut ra = args.reserve_args(0);
        case(&mut ra);
        let admin = f.admin.pubkey();
        let ix = init_reserve_ix(&f.init_accounts(), &admin, ra);
        let res = f.send_init(ix, &admin);
        assert!(res.is_err(), "case {i} should fail");
        assert_mutav_err(res, MutavError::InvalidParameter);
    }
}

#[test]
fn treasury_and_payments_must_differ() {
    let mut f = Fixture::uninitialized();
    let mut accts = f.init_accounts();
    accts.payments = accts.treasury;
    assert_mutav_err(
        init_reserve_with(&mut f, &accts),
        MutavError::InvalidParameter,
    );
}

#[test]
fn capital_wallet_cannot_own_treasury_or_payments() {
    let mut f = Fixture::uninitialized();
    let mut a = f.init_args();
    a.mutav_capital_wallet = f.treasury_owner;
    assert_mutav_err(f.initialize(a), MutavError::InvalidParameter);

    let mut f = Fixture::uninitialized();
    let mut a = f.init_args();
    a.mutav_capital_wallet = f.payments_owner;
    assert_mutav_err(f.initialize(a), MutavError::InvalidParameter);
}

#[test]
fn treasury_and_payments_must_hold_brs() {
    let mut f = Fixture::uninitialized();
    let payer = f.payer.insecure_clone();
    let other_mint = create_brs_mint(&mut f.svm, &payer, &Pubkey::new_unique());
    let wrong = create_token_account(
        &mut f.svm,
        &payer,
        &other_mint,
        &Pubkey::new_unique(),
        &TOKEN_PROGRAM,
    );

    let mut accts = f.init_accounts();
    accts.treasury = wrong;
    assert_mutav_err(init_reserve_with(&mut f, &accts), MutavError::InvalidMint);

    let mut accts = f.init_accounts();
    accts.payments = wrong;
    let admin = f.admin.pubkey();
    let ix = init_reserve_ix(&accts, &admin, f.init_args().reserve_args(0));
    assert_mutav_err(f.send_init(ix, &admin), MutavError::InvalidMint);
}

#[test]
fn treasury_and_payments_cannot_be_reserve_accounts() {
    // The reserve's own token accounts are owned by the vault authority; none
    // may stand in for MUTAV's treasury or payments account (spec §2.1).
    let mut f = Fixture::uninitialized();
    let authority = f.pdas.authority;
    let reserve = f.pdas.reserve;
    let admin = f.admin.pubkey();

    // The `reserve` PDA created by this same instruction, as the treasury:
    // Anchor loads the treasury before `reserve` exists, so it is rejected
    // before the handler runs.
    let mut accts = f.init_accounts();
    accts.treasury = reserve;
    assert_anchor_err(
        init_reserve_with(&mut f, &accts),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );

    // Any BRS account owned by the vault authority, as treasury or payments.
    let owned = f.token_account(&authority);
    let mut accts = f.init_accounts();
    accts.treasury = owned;
    let ix = init_reserve_ix(&accts, &admin, f.init_args().reserve_args(0));
    assert_mutav_err(f.send_init(ix, &admin), MutavError::InvalidParameter);

    let mut accts = f.init_accounts();
    accts.payments = owned;
    let ix = init_reserve_ix(&accts, &admin, f.init_args().reserve_args(0));
    assert_mutav_err(f.send_init(ix, &admin), MutavError::InvalidParameter);

    // The valid accounts still initialize.
    f.init_reserve(&f.init_args()).expect("init_reserve");
}

// ---------------------------------------------------------------------------
// The `ProgramData` gate, form by form. `initialize_protocol` reads the upgrade
// authority out of the loader's `ProgramData` account; every malformed or
// foreign form must fail before any account is created, with the same error
// Anchor's typed `Account<ProgramData>` load returned.
// ---------------------------------------------------------------------------

/// Rewrites the `ProgramData` account with `edit` applied to a copy of it.
fn edit_program_data(f: &mut Fixture, edit: impl FnOnce(&mut Account)) {
    let addr = program_data_address();
    let mut acc = f.svm.get_account(&addr).expect("program data");
    edit(&mut acc);
    f.svm.set_account(addr, acc).expect("set program data");
}

#[test]
fn program_data_with_the_signer_as_authority_initializes() {
    // The authority bytes are read exactly: a different signer that is the
    // recorded authority may initialize.
    let mut f = Fixture::uninitialized();
    let squads = Keypair::new();
    set_upgrade_authority(&mut f.svm, Some(squads.pubkey()));
    let ix = initialize_protocol_ix(
        &f.payer.pubkey(),
        &squads.pubkey(),
        f.init_args().protocol_args(),
    );
    let payer = f.payer.insecure_clone();
    send_ix(&mut f.svm, ix, &[&payer, &squads]).expect("initialize by the recorded authority");
}

#[test]
fn program_data_without_authority_rejected() {
    let mut f = Fixture::uninitialized();
    set_upgrade_authority(&mut f.svm, None);
    // Even a stale key left in the authority bytes does not count once the
    // option byte says `None`.
    let payer = f.payer.pubkey();
    edit_program_data(&mut f, |a| a.data[13..45].copy_from_slice(payer.as_ref()));
    let res = f.initialize(f.init_args());
    assert_mutav_err(res, MutavError::Unauthorized);
}

#[test]
fn program_data_with_another_authority_rejected() {
    let mut f = Fixture::uninitialized();
    set_upgrade_authority(&mut f.svm, Some(Keypair::new().pubkey()));
    let res = f.initialize(f.init_args());
    assert_mutav_err(res, MutavError::Unauthorized);
}

#[test]
fn program_data_of_another_program_rejected() {
    // A genuine `ProgramData` of some other program, whose upgrade authority
    // is the signer, is not this program's: the seeds check rejects it.
    let mut f = Fixture::uninitialized();
    let other_program = Pubkey::new_unique();
    let (other_pd, _) = Pubkey::find_program_address(
        &[other_program.as_ref()],
        &anchor_lang::solana_program::bpf_loader_upgradeable::ID,
    );
    let ours = f
        .svm
        .get_account(&program_data_address())
        .expect("program data");
    f.svm
        .set_account(other_pd, ours)
        .expect("plant foreign program data");
    let payer = f.payer.pubkey();
    let mut ix = initialize_protocol_ix(&payer, &payer, f.init_args().protocol_args());
    assert_eq!(ix.accounts[2].pubkey, program_data_address());
    ix.accounts[2].pubkey = other_pd;
    let payer = f.payer.insecure_clone();
    assert_anchor_err(
        send_ix(&mut f.svm, ix, &[&payer]),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
}

#[test]
fn program_data_owned_by_another_program_rejected() {
    let mut f = Fixture::uninitialized();
    edit_program_data(&mut f, |a| a.owner = Pubkey::new_unique());
    assert_anchor_err(
        f.initialize(f.init_args()),
        anchor_lang::error::ErrorCode::AccountOwnedByWrongProgram,
    );

    // Same bytes under the system program (lamports left in place).
    let mut f = Fixture::uninitialized();
    edit_program_data(&mut f, |a| {
        a.owner = anchor_lang::solana_program::system_program::ID
    });
    assert_anchor_err(
        f.initialize(f.init_args()),
        anchor_lang::error::ErrorCode::AccountOwnedByWrongProgram,
    );
}

#[test]
fn program_data_missing_rejected() {
    let mut f = Fixture::uninitialized();
    f.svm
        .set_account(program_data_address(), Account::default())
        .expect("clear program data");
    assert_anchor_err(
        f.initialize(f.init_args()),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn loader_accounts_that_are_not_program_data_rejected() {
    // Well-formed Uninitialized (0), Buffer (1, no authority) and Program (2)
    // loader states.
    for tag in [0u32, 1, 2] {
        let mut f = Fixture::uninitialized();
        edit_program_data(&mut f, |a| {
            a.data[..4].copy_from_slice(&tag.to_le_bytes());
            a.data[4] = 0;
        });
        assert_anchor_err(
            f.initialize(f.init_args()),
            anchor_lang::error::ErrorCode::AccountNotProgramData,
        );
    }
}

/// Asserts the runtime-level `InvalidAccountData` (what a loader state that
/// fails to decode has always returned).
fn assert_invalid_account_data(res: litesvm::types::TransactionResult) {
    use solana_instruction::error::InstructionError;
    use solana_transaction_error::TransactionError;
    match res {
        // Any index: the fixture puts a compute-unit limit before initialize.
        Err(e) => assert!(
            matches!(
                e.err,
                TransactionError::InstructionError(_, InstructionError::InvalidAccountData)
            ),
            "got {:?}, logs:\n{}",
            e.err,
            e.meta.logs.join("\n")
        ),
        Ok(_) => panic!("expected InvalidAccountData, transaction succeeded"),
    }
}

#[test]
fn malformed_program_data_rejected() {
    // An unknown loader-state tag.
    let mut f = Fixture::uninitialized();
    edit_program_data(&mut f, |a| a.data[..4].copy_from_slice(&4u32.to_le_bytes()));
    assert_invalid_account_data(f.initialize(f.init_args()));

    // An option byte that is neither `None` (0) nor `Some` (1).
    for byte in [2u8, 0xff] {
        let mut f = Fixture::uninitialized();
        edit_program_data(&mut f, |a| a.data[12] = byte);
        assert_invalid_account_data(f.initialize(f.init_args()));
    }

    // Truncated: `Some` with fewer than 32 authority bytes, and data too short
    // to hold the option byte or the tag.
    for len in [44usize, 13, 12, 3, 0] {
        let mut f = Fixture::uninitialized();
        edit_program_data(&mut f, |a| a.data.truncate(len));
        assert_invalid_account_data(f.initialize(f.init_args()));
    }

    // Cut right after a `None` option byte: well-formed, no authority.
    let mut f = Fixture::uninitialized();
    edit_program_data(&mut f, |a| {
        a.data.truncate(13);
        a.data[12] = 0;
    });
    assert_mutav_err(f.initialize(f.init_args()), MutavError::Unauthorized);

    // Exactly the 45-byte header with `Some(signer)`: accepted.
    let mut f = Fixture::uninitialized();
    edit_program_data(&mut f, |a| a.data.truncate(45));
    f.initialize(f.init_args())
        .expect("45-byte program data header");
}

/// AV-P2-1 (#189): anyone can send lamports to the next reserve's
/// predictable locked-shares address. `init_reserve` still creates it, the
/// way Anchor's `init` handles a pre-funded account.
#[test]
fn init_reserve_succeeds_on_a_pre_funded_locked_shares_address() {
    let rent = Fixture::uninitialized()
        .svm
        .minimum_balance_for_rent_exemption(anchor_spl::token::TokenAccount::LEN);
    for (prefund, label) in [
        (rent, "rent-exempt minimum"),
        (1, "1 lamport"),
        (rent + 5_000, "above rent"),
    ] {
        let mut f = Fixture::uninitialized();
        let args = f.init_args();
        f.initialize_protocol(&args).expect("initialize_protocol");
        let p = f.pdas;
        f.svm
            .set_account(
                p.locked_shares,
                Account {
                    lamports: prefund,
                    data: vec![],
                    owner: solana_system_interface::program::ID,
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .unwrap();
        let meta = f
            .init_reserve(&args)
            .unwrap_or_else(|e| panic!("{label}: {:?}", e.meta.logs));
        eprintln!(
            "init_reserve, pre-funded ({label}): {} CU",
            meta.compute_units_consumed
        );
        let acc = f.svm.get_account(&p.locked_shares).unwrap();
        assert_eq!(acc.owner, TOKEN_PROGRAM, "{label}");
        assert_eq!(
            acc.data.len(),
            anchor_spl::token::TokenAccount::LEN,
            "{label}"
        );
        assert_eq!(acc.lamports, prefund.max(rent), "{label}");
        let t = token_at(&f, &p.locked_shares);
        assert_eq!(t.mint, p.share_mint, "{label}");
        assert_eq!(t.owner, p.locked_shares, "{label}");
        assert_eq!(t.amount, LOCKED_MIN_SHARES, "{label}");
        assert_eq!(f.share_supply(), LOCKED_MIN_SHARES, "{label}");
        assert_eq!(f.balance(&p.reserve), LOCKED_MIN_SHARES, "{label}");
    }
}

/// The normal path (no pre-funding) is unchanged: exactly rent exemption.
#[test]
fn init_reserve_locked_shares_rent_is_exact() {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).expect("initialize_protocol");
    let meta = f.init_reserve(&args).expect("init_reserve");
    eprintln!("init_reserve, fresh: {} CU", meta.compute_units_consumed);
    let rent = f
        .svm
        .minimum_balance_for_rent_exemption(anchor_spl::token::TokenAccount::LEN);
    let acc = f.svm.get_account(&f.pdas.locked_shares).unwrap();
    assert_eq!(
        (acc.lamports, acc.data.len()),
        (rent, anchor_spl::token::TokenAccount::LEN)
    );
    assert_eq!(
        token_at(&f, &f.pdas.locked_shares).amount,
        LOCKED_MIN_SHARES
    );
}
