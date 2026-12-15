//! Under-coverage mode and the NAV-move guard (spec §6, §7; plan Task 8, BRS
//! only). `refresh` records `mode` and runs the guard; the gated instructions
//! also check under-coverage inline.
//!
//! The pilot reserve holds BRS only (ADR 0018, ADR 0019), so a coverage
//! shortfall comes from a higher coverage ratio, a claim payment below
//! `c = 1`, or an issuer freeze.

use mutav::{
    constants::*,
    coverage::{nav_per_share, Coverage, CoverageInputs},
    errors::MutavError,
    events::{FulfilHaltCleared, ModeChanged, StateRefreshed},
    state::{ReserveConfig, VaultState},
};
use mutav_tests::helpers::*;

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

/// A reserve of 30,000 (A's deposit) backing a 30,000 guarantee, a second
/// allowlisted investor B with 40,000 BRS, and a pending redemption by A.
struct Book {
    f: Fixture,
    list: Allowlist,
    a: Investor,
    b: Investor,
    g: GuaranteeArgs,
    redeem: u64,
}

fn book() -> Book {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    let a = f.investor(30_000 * BRL);
    let b = f.investor(40_000 * BRL);
    let list = f.allowlist(&[a.pubkey(), b.pubkey()]);
    // 30,000 with the locked minimum (ADR 0038 d1).
    f.deposit(&a, &list, 30_000 * BRL - LOCKED_MIN_SHARES);
    let g = f.registered(guarantee_args(unique_hash(), 20_000 * BRL, 0));
    let (r, redeem) = f.request_redeem(&a, &list, 2_000 * BRL);
    r.unwrap();
    Book {
        f,
        list,
        a,
        b,
        g,
        redeem,
    }
}

/// Sets `c`: through `set_config` up to 1.0; above it (refused by
/// `set_config` since ADR 0022) by injection, as an older binary could
/// have stored it.
fn set_coverage_ratio(f: &mut Fixture, bps: u16) {
    if bps <= mutav::constants::MAX_COVERAGE_RATIO_BPS {
        f.set_config(vec![mutav::ReserveParam::CoverageRatioBps(bps)])
            .unwrap();
    } else {
        let mut c = f.config();
        c.coverage_ratio_bps = bps;
        f.write_config(&c);
    }
}

#[test]
fn a_shortfall_switches_mode_and_freezes_the_gated_instructions() {
    let Book {
        mut f,
        list,
        b,
        g,
        redeem,
        ..
    } = book();
    // The filing below moves NAV by 10%; this test is about the mode, so the
    // NAV-move guard takes the devnet value before it.
    f.set_config(vec![mutav::ReserveParam::MaxNavMoveBps(10_000)])
        .unwrap();
    let c = Claim::on(&g, 3_000 * BRL);
    f.file_claim(c).unwrap();
    // c = 1.6: coverage 32,000 > 30,000.
    set_coverage_ratio(&mut f, 16_000);
    let meta = f.refresh().expect("refresh");
    let s = f.state();
    assert_eq!(s.mode, MODE_UNDER_COVERED);
    let ev = events::<ModeChanged>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (ev[0].from, ev[0].to, ev[0].deficit),
        (MODE_NORMAL, MODE_UNDER_COVERED, 2_000 * BRL)
    );

    // Frozen: new guarantees and redemption fills.
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 1_000 * BRL, 0)),
        MutavError::UnderCovered,
    );
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[redeem]),
        MutavError::UnderCovered,
    );
    // Never frozen: claim payments, fees, deposits (recapitalization), the
    // queues' own requests.
    f.approve_claim(c).unwrap(); // the registration cooldown (ADR 0038 d6)
    f.pay_claim(c).expect("pay_claim is never blocked");
    f.contribute(500 * BRL).0.expect("contribute_fees");
    let (r, d) = f.request_deposit(&b, &list, 1_000 * BRL);
    r.expect("request_deposit");
    f.fulfil_deposits(1, &[d]).expect("fulfil_deposits");
    // A second refresh in the same mode emits no `ModeChanged`.
    let meta = f.refresh().unwrap();
    if f.state().mode == MODE_UNDER_COVERED {
        assert!(events::<ModeChanged>(&meta).is_empty());
    }
}

/// c < 1 (ADR 0016): a claim payment of `a` lowers `stable_assets` by `a`
/// but `coverage_required` only by `c × a`, so it can tip the reserve into
/// under-coverage. The payment is never refused; the next `refresh` records
/// the mode.
#[test]
fn below_one_a_claim_payment_tips_into_under_coverage_and_is_not_refused() {
    let mut f = Fixture::new();
    set_coverage_ratio(&mut f, MIN_COVERAGE_RATIO_BPS);
    f.fund_reserve_to(10_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    for _ in 0..2 {
        f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
            .unwrap();
    }
    // R$90k of cover at c = 0.10: coverage R$9k, free capital R$1k.
    let sol = coverage(&f.config(), &f.state());
    assert_eq!(
        (sol.coverage_required, sol.free_capital),
        (9_000 * BRL, 1_000 * BRL)
    );

    let c = Claim::on(&g, 5_000 * BRL);
    f.file_claim(c).unwrap();
    let meta = f
        .pay_claim(c)
        .expect("pay_claim is never refused by the coverage gate");
    assert!(
        events::<ModeChanged>(&meta).is_empty(),
        "pay_claim does not switch mode"
    );
    // stable 5k < coverage max(0.10 × 85k, 0) = 8.5k.
    let s = f.state();
    assert_eq!(s.coverage_required, 8_500 * BRL);
    assert_eq!(s.mode, MODE_NORMAL, "not refreshed yet");
    assert!(coverage(&f.config(), &s).under_covered());

    let meta = f.refresh().unwrap();
    assert_eq!(f.state().mode, MODE_UNDER_COVERED);
    let ev = events::<ModeChanged>(&meta);
    assert_eq!(
        (ev[0].from, ev[0].to, ev[0].deficit),
        (MODE_NORMAL, MODE_UNDER_COVERED, 3_500 * BRL)
    );

    // Under-covered: further claim payments still go through.
    let c2 = Claim::on(&g, 1_000 * BRL);
    f.file_claim(c2).unwrap();
    f.pay_claim(c2)
        .expect("pay_claim is never blocked while under-covered");
}

#[test]
fn recovery_returns_mode_to_normal() {
    let Book {
        mut f,
        list,
        b,
        redeem,
        ..
    } = book();
    set_coverage_ratio(&mut f, 20_000); // coverage 40,000 > 30,000
    f.refresh().unwrap();
    assert_eq!(f.state().mode, MODE_UNDER_COVERED);
    // MUTAV-style recapitalization through the deposit queue: 15,000 more.
    let (r, d) = f.request_deposit(&b, &list, 15_000 * BRL);
    r.unwrap();
    f.fulfil_deposits(1, &[d]).unwrap();
    // Still stored as under-covered until `refresh` records the recovery.
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[redeem]),
        MutavError::UnderCovered,
    );
    let meta = f.refresh().unwrap();
    assert_eq!(f.state().mode, MODE_NORMAL);
    let ev = events::<ModeChanged>(&meta);
    assert_eq!(
        (ev[0].from, ev[0].to, ev[0].deficit),
        (MODE_UNDER_COVERED, MODE_NORMAL, 0)
    );
    f.fulfil_redeems(1, u64::MAX, &[redeem])
        .expect("open again");
    f.register(guarantee_args(unique_hash(), 1_000 * BRL, 0))
        .expect("open again");
}

#[test]
fn the_gates_check_under_coverage_inline_before_any_refresh() {
    let Book { mut f, redeem, .. } = book();
    set_coverage_ratio(&mut f, 16_000);
    assert_eq!(f.state().mode, MODE_NORMAL, "not refreshed");
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 1_000 * BRL, 0)),
        MutavError::UnderCovered,
    );
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[redeem]),
        MutavError::UnderCovered,
    );
}

#[test]
fn refresh_publishes_the_math_modules_values() {
    let Book { mut f, g, .. } = book();
    f.file_claim(Claim::on(&g, 1_500 * BRL)).unwrap();
    f.contribute(1_000 * BRL).0.unwrap();
    set_time(&mut f.svm, 1_760_000_500);
    let meta = f.refresh().expect("any signer");
    let (c, s) = (f.config(), f.state());
    let sol = coverage(&c, &s);
    let nav = nav_per_share(sol.net_assets, s.shares_outstanding).unwrap();
    assert_eq!(s.coverage_required, sol.coverage_required);
    assert_eq!(s.nav_per_share, nav);
    assert_eq!(s.last_refresh_ts, 1_760_000_500);
    assert_eq!(s.last_refresh_slot, clock(&f.svm).slot);
    let ev = &events::<StateRefreshed>(&meta)[0];
    assert_eq!(
        (ev.stable_assets, ev.coverage_required, ev.surplus),
        (sol.stable_assets, sol.coverage_required, sol.surplus)
    );
    assert_eq!(
        (ev.provisions, ev.nav_per_share, ev.mode),
        (1_500 * BRL, nav, MODE_NORMAL)
    );
    assert_eq!((ev.reserve, ev.ts), (f.pdas.config, 1_760_000_500));
    assert!(events::<ModeChanged>(&meta).is_empty());
}

// ---------------------------------------------------------------------------
// NAV-move guard (spec §7)
// ---------------------------------------------------------------------------

/// The `book()` reserve (30,000 at NAV 1.0), refreshed once (the guard's
/// baseline), with a 5,000 guarantee to file claims on and a pending deposit
/// and redemption.
fn guarded() -> (Fixture, GuaranteeArgs, u64, u64) {
    let Book {
        mut f,
        list,
        b,
        redeem,
        ..
    } = book();
    let g = f.registered(guarantee_args(unique_hash(), 5_000 * BRL, 0));
    let (r, d) = f.request_deposit(&b, &list, 1_000 * BRL);
    r.unwrap();
    // Baseline: the first refresh has no earlier NAV to compare with.
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
    assert_eq!(f.state().nav_per_share, NAV_SCALE);
    (f, g, d, redeem)
}

#[test]
fn a_nav_move_at_the_bound_does_not_halt() {
    let (mut f, g, d, redeem) = guarded();
    // A 300 provision on 30,000 is exactly the 100 bps bound.
    f.file_claim(Claim::on(&g, 300 * BRL)).unwrap();
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
    f.fulfil_deposits(1, &[d]).expect("not halted");
    f.fulfil_redeems(1, u64::MAX, &[redeem])
        .expect("not halted");
}

#[test]
fn a_nav_move_beyond_the_bound_halts_fulfilment() {
    let (mut f, g, d, redeem) = guarded();
    f.file_claim(Claim::on(&g, 300 * BRL + 1)).unwrap();
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::FulfilHalted);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[redeem]),
        MutavError::FulfilHalted,
    );
    // Only the admin's `clear_fulfil_halt` clears it (ADR 0015): later
    // refreshes and `set_config` leave it set.
    f.refresh().unwrap();
    f.set_config(all_params(&f.config())).unwrap();
    assert!(f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::FulfilHalted);
    // Claims are never halted.
    let c = Claim::on(&g, 100 * BRL);
    f.file_claim(c).unwrap();
    f.approve_claim(c).unwrap(); // the registration cooldown (ADR 0038 d6)
    f.pay_claim(c).expect("pay_claim");
}

/// Net assets 0 with shares outstanding: provisions equal stable assets.
fn collapse_net_assets(f: &mut Fixture) {
    let mut s = f.state();
    s.provisions = s.brs_balance;
    f.write_state(&s);
}

#[test]
fn a_collapse_to_zero_nav_with_shares_outstanding_halts() {
    let (mut f, _, d, _) = guarded();
    assert!(f.state().shares_outstanding > 0);
    collapse_net_assets(&mut f);
    f.refresh().unwrap();
    let s = f.state();
    assert!(s.fulfil_halted, "a collapse to NAV 0 must trip the guard");
    // With shares outstanding the published NAV is floored at one unit, so 0
    // always means "no shares" (spec §7).
    assert_eq!(s.nav_per_share, 1);
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::FulfilHalted);
}

#[test]
fn a_recovery_from_zero_nav_with_shares_outstanding_halts() {
    let (mut f, _, _, _) = guarded();
    collapse_net_assets(&mut f);
    f.refresh().unwrap();
    // `refresh` never moves the baseline (ADR 0038 d4): the collapse is
    // measured against 1.0, and so is the recovery back to it.
    assert_eq!(f.state().nav_guard_baseline, NAV_SCALE);
    let mut s = f.state();
    s.fulfil_halted = false;
    s.provisions = 0;
    f.write_state(&s);
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted, "back at the baseline: no move");
    assert_eq!(f.state().nav_per_share, NAV_SCALE);
}

#[test]
fn refresh_never_moves_the_baseline() {
    // ADR 0038 d4: the baseline starts at par and only fills and
    // `clear_fulfil_halt` move it; `refresh` publishes NAV but leaves it.
    let (mut f, g, _, _) = guarded();
    let baseline = f.state().nav_guard_baseline;
    assert_eq!(baseline, NAV_SCALE);
    f.file_claim(Claim::on(&g, 200 * BRL)).unwrap();
    f.refresh().unwrap();
    let s = f.state();
    assert!(s.nav_per_share < NAV_SCALE, "published");
    assert_eq!(s.nav_guard_baseline, baseline, "never written by refresh");
    assert!(!s.fulfil_halted);
}

// ---------------------------------------------------------------------------
// clear_fulfil_halt (spec §5.1, §5.8; ADR 0015, proposed)
// ---------------------------------------------------------------------------

/// `guarded()` with a provision beyond the bound filed and refreshed: halted.
fn halted() -> (Fixture, GuaranteeArgs, u64, u64) {
    let (mut f, g, d, redeem) = guarded();
    f.file_claim(Claim::on(&g, 300 * BRL + 1)).unwrap();
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
    (f, g, d, redeem)
}

#[test]
fn admin_clears_the_halt_and_resets_the_baseline() {
    let (mut f, _, d, redeem) = halted();
    // A further move after the halt: the clear takes the NAV of now as the
    // new baseline, not the one of the last refresh.
    let mut s = f.state();
    s.provisions += 50 * BRL;
    f.write_state(&s);
    let s = f.state();
    let sol = Coverage::compute(&CoverageInputs {
        brs_balance: s.brs_balance,
        remaining_cover_total: s.remaining_cover_total,
        coverage_ratio_bps: f.config().coverage_ratio_bps,
        provisions: s.provisions,
        stress_buffer: f.config().caps.stress_buffer,
        ..Default::default()
    })
    .unwrap();
    let nav = mutav::pricing::published_nav(sol.net_assets, s.shares_outstanding).unwrap();
    assert_ne!(nav, s.nav_per_share);

    let meta = f.clear_fulfil_halt().expect("admin clears");
    let s = f.state();
    assert!(!s.fulfil_halted);
    assert_eq!(s.nav_per_share, nav, "baseline reset to the current NAV");
    let ev = events::<FulfilHaltCleared>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!((ev[0].reserve, ev[0].nav_per_share), (f.pdas.config, nav));

    // No move since the reset: a refresh keeps fulfilment open.
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
    f.fulfil_deposits(1, &[d]).expect("fills work again");
    f.fulfil_redeems(1, u64::MAX, &[redeem])
        .expect("fills work again");
}

#[test]
fn only_the_admin_clears_the_halt() {
    let (mut f, _, _, _) = halted();
    for k in [
        f.operator.insecure_clone(),
        f.pauser.insecure_clone(),
        solana_keypair::Keypair::new(),
    ] {
        use solana_signer::Signer;
        f.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
        let ix = f.clear_fulfil_halt_ix(&k.pubkey());
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    assert!(f.state().fulfil_halted);
}

#[test]
fn clearing_needs_a_halt() {
    let (mut f, _, _, _) = guarded();
    assert_mutav_err(f.clear_fulfil_halt(), MutavError::InvalidParameter);
}

#[test]
fn a_large_fee_batch_above_the_bound_does_not_halt_fulfilment() {
    // ADR 0017: the guard measures the move net of verified inflows. A
    // guarantee-fee batch worth more than `max_nav_move_bps` of NAV (here 400
    // net on 30,000: 133 bps) raises the published NAV but is not a shock.
    let (mut f, _, d, _) = guarded();
    let nav_before = f.state().nav_per_share;
    f.contribute(500 * BRL).0.unwrap();
    // Per share: 400 on 30,000 shares, rounded up.
    assert_eq!(
        f.state().inflow_nav,
        mutav::pricing::inflow_nav(400 * BRL, 30_000 * BRL)
    );
    f.refresh().unwrap();
    let s = f.state();
    assert!(!s.fulfil_halted);
    assert!(
        s.nav_per_share > nav_before,
        "the published NAV includes the fee"
    );
    // The inflows count from the last re-anchor, not the last refresh
    // (ADR 0038 d4).
    assert_eq!(
        s.inflow_nav,
        mutav::pricing::inflow_nav(400 * BRL, 30_000 * BRL),
        "refresh keeps the window"
    );
    f.fulfil_deposits(1, &[d]).expect("not halted");
}

#[test]
fn an_accounting_shock_of_the_same_size_still_halts() {
    // The same 400 move, but not booked by an inflow instruction (an
    // injected balance, standing in for a price or accounting shock): the
    // guard trips.
    let (mut f, _, d, _) = guarded();
    let mut s = f.state();
    s.brs_balance += 400 * BRL;
    f.write_state(&s);
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::FulfilHalted);
}

#[test]
fn a_shock_hidden_behind_an_inflow_is_still_measured() {
    // A 400 fee and a 400 loss in the same window: the published NAV is
    // back where it was, but net of the inflow it fell 133 bps, which trips.
    let (mut f, g, d, _) = guarded();
    f.contribute(500 * BRL).0.unwrap();
    f.file_claim(Claim::on(&g, 400 * BRL)).unwrap();
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::FulfilHalted);
}

#[test]
fn clearing_a_halt_resets_the_inflow_window() {
    // After a halt, `clear_fulfil_halt` sets the baseline to the NAV of now,
    // which already includes the inflows, so they are not subtracted again.
    let (mut f, g, _, _) = guarded();
    f.file_claim(Claim::on(&g, 400 * BRL)).unwrap();
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
    f.contribute(500 * BRL).0.unwrap();
    f.clear_fulfil_halt().unwrap();
    assert_eq!(f.state().inflow_nav, 0);
    f.refresh().unwrap();
    assert!(
        !f.state().fulfil_halted,
        "no move since the reviewed baseline"
    );
}

// ---------------------------------------------------------------------------
// The guard per share across fills (#29, ADR 0017 follow-up)
// ---------------------------------------------------------------------------

/// 30,000 shares at NAV 1.0 (investor `a`), a 27,000-share (90%) redemption
/// waiting, `b` funded for a deposit, and a baseline refresh. No guarantees,
/// so the whole reserve is free capital.
fn fill_window() -> (Fixture, Allowlist, Investor, u64) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    let a = f.investor(30_000 * BRL);
    let b = f.investor(60_000 * BRL);
    let list = f.allowlist(&[a.pubkey(), b.pubkey()]);
    f.deposit(&a, &list, 30_000 * BRL - LOCKED_MIN_SHARES);
    let (r, redeem) = f.request_redeem(&a, &list, 27_000 * BRL);
    r.unwrap();
    f.refresh().unwrap();
    assert_eq!(f.state().nav_per_share, NAV_SCALE);
    (f, list, b, redeem)
}

#[test]
fn a_redemption_fill_between_an_inflow_and_refresh_does_not_halt() {
    // The #29 case: a 1.33% fee (400 net on 30,000), then 90% of the shares
    // redeemed at the live NAV. Counted in BRS, the 400 would be 13% of what
    // is left and read as a 12% fall; per share it is exactly the fee.
    let (mut f, _, _, redeem) = fill_window();
    f.contribute(500 * BRL).0.unwrap();
    let added = f.state().inflow_nav;
    assert_eq!(added, mutav::pricing::inflow_nav(400 * BRL, 30_000 * BRL));
    f.fulfil_redeems(1, u64::MAX, &[redeem]).expect("fill");
    let s = f.state();
    assert_eq!(s.shares_outstanding, 3_000 * BRL);
    assert!(added > 0);
    // The admin's fill re-anchors the guard at the NAV after it, fee
    // included (ADR 0038 d4).
    assert_eq!(s.inflow_nav, 0, "re-anchored by the fill");
    assert!(s.nav_guard_baseline > NAV_SCALE);
    f.refresh().unwrap();
    let s = f.state();
    assert!(!s.fulfil_halted, "no false halt");
    assert!(s.nav_per_share > NAV_SCALE, "the published NAV has the fee");
    assert_eq!(s.nav_guard_baseline, s.nav_per_share);
}

#[test]
fn a_deposit_fill_between_an_inflow_and_refresh_does_not_halt() {
    let (mut f, list, b, _) = fill_window();
    let (r, d) = f.request_deposit(&b, &list, 30_000 * BRL);
    r.unwrap();
    f.contribute(500 * BRL).0.unwrap();
    assert!(f.state().inflow_nav > 0);
    f.fulfil_deposits(1, &[d]).expect("fill");
    assert_eq!(f.state().inflow_nav, 0, "re-anchored by the fill");
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
}

#[test]
fn a_real_shock_after_an_inflow_and_a_fill_still_halts() {
    // Same window, plus a 100 BRS loss (3.3% of the 3,040 left) that no
    // instruction booked: per share the fee is netted out, the loss is not.
    let (mut f, _, _, redeem) = fill_window();
    f.contribute(500 * BRL).0.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[redeem]).expect("fill");
    let mut s = f.state();
    s.brs_balance -= 100 * BRL;
    f.write_state(&s);
    f.refresh().unwrap();
    assert!(f.state().fulfil_halted);
}

#[test]
fn an_inflow_after_a_full_wind_down_is_refused_and_the_next_supply_starts_clean() {
    // Every holder leaves: the locked shares remain (ADR 0038 d1), the fill
    // re-anchors the guard (d4), a fee is refused until holders exist again,
    // and the next deposit converts at the NAV the locked shares keep.
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_760_000_000);
    let a = f.investor(1_000 * BRL);
    let b = f.investor(1_000 * BRL);
    let list = f.allowlist(&[a.pubkey(), b.pubkey()]);
    f.deposit(&a, &list, 1_000 * BRL);
    f.refresh().unwrap();
    assert_eq!(f.state().nav_per_share, NAV_SCALE);
    let (r, redeem) = f.request_redeem(&a, &list, 1_000 * BRL);
    r.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[redeem]).expect("fill");
    let s = f.state();
    assert_eq!(
        (s.shares_outstanding, s.nav_guard_baseline, s.inflow_nav),
        (LOCKED_MIN_SHARES, NAV_SCALE, 0)
    );
    assert_mutav_err(f.contribute(500 * BRL).0, MutavError::NoSharesOutstanding);
    f.deposit(&b, &list, 1_000 * BRL);
    assert_eq!(f.state().nav_guard_baseline, NAV_SCALE, "at par");
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
}
