//! Capital rules of the claims-and-capital release (ADR 0022, ADR 0023):
//! the stress-buffer term of `coverage_required`, inflows refused at zero
//! supply, `ReserveUnderwater`, the fills' inline NAV-move guard and its
//! baseline, exit open to holders, the full exit below `min_request` and the
//! 0-asset fill of a head worth nothing.

use anchor_lang::prelude::Pubkey;
use anchor_spl::token::spl_token::instruction::transfer;
use mutav::{
    constants::*,
    coverage::{Coverage, CoverageInputs},
    errors::MutavError,
    events::FulfilHaltRaised,
    math::assets_for,
    pricing::published_nav,
    ReserveParam::*,
};
use mutav_tests::helpers::*;

const T0: i64 = 1_760_000_000;

/// A fresh reserve with `n` allowlisted investors holding `brs` BRS each.
fn setup(n: usize, brs: u64) -> (Fixture, Allowlist, Vec<Investor>) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    let invs: Vec<Investor> = (0..n).map(|_| f.investor(brs)).collect();
    let keys: Vec<Pubkey> = invs.iter().map(|i| i.pubkey()).collect();
    let list = f.allowlist(&keys);
    (f, list, invs)
}

/// `n` holders who deposited `each`.
fn holders(n: usize, each: u64) -> (Fixture, Allowlist, Vec<Investor>) {
    let (mut f, list, inv) = setup(n, each);
    for i in &inv {
        f.deposit(i, &list, each);
    }
    (f, list, inv)
}

fn coverage(f: &Fixture) -> Coverage {
    let (c, s) = (f.config(), f.state());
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

/// Moves `amount` shares from `from`'s share account to `to`, signed by the
/// owner of `from`.
fn send_shares(f: &mut Fixture, from: &Investor, to: &Pubkey, amount: u64) {
    let ix = transfer(
        &TOKEN_PROGRAM,
        &from.shares,
        to,
        &from.pubkey(),
        &[],
        amount,
    )
    .unwrap();
    f.send_as(ix, &from.key).expect("share transfer");
}

fn share_balance(f: &Fixture, account: &Pubkey) -> u64 {
    f.balance(account)
}

// ===========================================================================
// Stress buffer (ADR 0022)
// ===========================================================================

#[test]
fn the_registration_gate_counts_the_stress_buffer() {
    let mut f = Fixture::new();
    f.fund_reserve(18_000 * BRL);
    f.set_config(vec![CoverageRatioBps(1_000), StressBuffer(19_000 * BRL)])
        .unwrap();
    // c × 30,000 = 3,000, but the next claims need min(19,000, 30,000):
    // 19,000 > 18,000 of stable assets.
    let g = guarantee_args(unique_hash(), 30_000 * BRL, 0);
    assert_mutav_err(f.register(g), MutavError::InsufficientFreeCapital);

    f.set_config(vec![StressBuffer(15_000 * BRL)]).unwrap();
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .expect("15,000 fits");
    assert_eq!(f.state().coverage_required, 15_000 * BRL);
}

#[test]
fn set_config_recomputes_coverage_with_the_stress_buffer() {
    let mut f = Fixture::new();
    f.fund_reserve(18_000 * BRL);
    f.set_config(vec![CoverageRatioBps(1_000)]).unwrap();
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    assert_eq!(f.state().coverage_required, 3_000 * BRL);

    f.set_config(vec![StressBuffer(19_000 * BRL)]).unwrap();
    assert_eq!(f.state().coverage_required, 19_000 * BRL, "cached at once");
    // The next `refresh` publishes the deficit; nothing else moved.
    f.refresh().unwrap();
    let s = f.state();
    assert_eq!(s.mode, MODE_UNDER_COVERED);
    assert_eq!(s.coverage_required, coverage(&f).coverage_required);

    f.set_config(vec![StressBuffer(0)]).unwrap();
    assert_eq!(f.state().coverage_required, 3_000 * BRL);
}

#[test]
fn the_stress_buffer_is_bounded_by_max_tvl() {
    let mut f = Fixture::new();
    let max_tvl = f.config().caps.max_tvl;
    assert_mutav_err(
        f.set_config(vec![StressBuffer(max_tvl + 1)]),
        MutavError::InvalidParameter,
    );
    f.set_config(vec![StressBuffer(max_tvl)])
        .expect("at the bound");
}

#[test]
fn file_claim_and_close_keep_the_stress_term_in_the_cache() {
    let mut f = Fixture::new();
    f.fund_reserve(30_000 * BRL);
    f.set_config(vec![CoverageRatioBps(1_000), StressBuffer(19_000 * BRL)])
        .unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    assert_eq!(f.state().coverage_required, 19_000 * BRL);
    // 4,000 filed + min(19,000, 26,000 unprovisioned).
    let c = Claim::on(&g, 4_000 * BRL);
    f.file_claim(c).unwrap();
    assert_eq!(f.state().coverage_required, 23_000 * BRL);
    // Paid: 26,000 of cover left, nothing filed: the buffer alone.
    f.pay_claim(c).unwrap();
    assert_eq!(f.state().coverage_required, 19_000 * BRL);
    f.end_and_release(g.k, g.seq()).unwrap();
    assert_eq!(
        f.state().coverage_required,
        0,
        "an empty book needs nothing"
    );
}

#[test]
fn a_claim_is_paid_when_the_stress_buffer_leaves_the_reserve_under_covered() {
    let mut f = Fixture::new();
    f.fund_reserve(20_000 * BRL);
    f.set_config(vec![CoverageRatioBps(1_000)]).unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    let c = Claim::on(&g, 5_000 * BRL);
    f.file_claim(c).unwrap();
    f.set_config(vec![StressBuffer(25_000 * BRL)]).unwrap();
    f.refresh().unwrap();
    assert_eq!(f.state().mode, MODE_UNDER_COVERED);
    f.pay_claim(c)
        .expect("the stress term never gates a claim payment");
    assert_eq!(f.state().provisions, 0);
}

// ===========================================================================
// Inflows at zero supply (ADR 0023, F2)
// ===========================================================================

#[test]
fn inflows_are_refused_while_only_the_locked_shares_exist() {
    // ADR 0038 d1: refused at `shares_outstanding <= LOCKED_MIN_SHARES`,
    // before the first fill and again after a full wind-down, so no inflow
    // ends up behind shares nobody can redeem.
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    assert_eq!(f.state().shares_outstanding, LOCKED_MIN_SHARES);
    assert_mutav_err(f.contribute(1_000 * BRL).0, MutavError::NoSharesOutstanding);
    f.pay_income(500 * BRL);
    let inbox = f.income_inbox();
    assert_mutav_err(f.sweep(500 * BRL).0, MutavError::NoSharesOutstanding);
    assert_eq!(f.balance(&inbox), 500 * BRL, "income waits in the inbox");
    assert_eq!(f.state().brs_balance, LOCKED_MIN_SHARES);

    f.deposit(&inv[0], &list, 10_000 * BRL);
    f.contribute(1_000 * BRL)
        .0
        .expect("fees after the first fill");
    f.sweep(500 * BRL).0.expect("income after the first fill");

    // Every holder leaves: only the locked shares remain, inflows refused.
    let held = f.balance(&inv[0].shares);
    let (r, seq) = f.request_redeem(&inv[0], &list, held);
    r.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    assert_eq!(f.state().shares_outstanding, LOCKED_MIN_SHARES);
    assert_mutav_err(f.contribute(1_000 * BRL).0, MutavError::NoSharesOutstanding);
}

// ===========================================================================
// Underwater reserve (ADR 0022)
// ===========================================================================

#[test]
fn fills_refuse_an_underwater_reserve() {
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let newcomer = f.investor(5_000 * BRL);
    let list = {
        let mut keys: Vec<Pubkey> = inv.iter().map(|i| i.pubkey()).collect();
        keys.push(newcomer.pubkey());
        let _ = list;
        f.allowlist(&keys)
    };
    let (r, dseq) = f.request_deposit(&newcomer, &list, 5_000 * BRL);
    r.unwrap();
    let (r, rseq) = f.request_redeem(&inv[0], &list, 5_000 * BRL);
    r.unwrap();
    // Net assets 0 with shares outstanding: provisions take every BRS.
    let mut s = f.state();
    s.provisions = s.brs_balance;
    s.remaining_cover_total = s.brs_balance;
    f.write_state(&s);
    assert_eq!(coverage(&f).net_assets, 0);
    assert!(!coverage(&f).under_covered());

    assert_mutav_err(f.fulfil_deposits(1, &[dseq]), MutavError::ReserveUnderwater);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[rseq]),
        MutavError::ReserveUnderwater,
    );
    let r = f.redeem_request(rseq).unwrap();
    assert_eq!(r.status, REDEEM_PENDING, "no shares burned for nothing");
}

#[test]
fn a_first_deposit_converts_at_par_over_the_locked_shares() {
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    assert_eq!(f.deposit(&inv[0], &list, 10_000 * BRL), 10_000 * BRL);
    assert_eq!(
        f.state().shares_outstanding,
        10_000 * BRL + LOCKED_MIN_SHARES
    );
}

// ===========================================================================
// Inline NAV-move guard and its baseline (ADR 0023, F4)
// ===========================================================================

#[test]
fn the_guard_starts_at_par_and_a_full_redemption_keeps_the_locked_shares() {
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    let s = f.state();
    assert_eq!(
        (s.nav_per_share, s.nav_guard_baseline),
        (NAV_SCALE, NAV_SCALE)
    );
    f.deposit(&inv[0], &list, 10_000 * BRL);
    let s = f.state();
    assert_eq!(
        s.nav_guard_baseline,
        published_nav(10_000 * BRL + LOCKED_MIN_SHARES, s.shares_outstanding).unwrap()
    );
    assert_eq!((s.nav_guard_baseline, s.inflow_nav), (NAV_SCALE, 0));

    let (r, seq) = f.request_redeem(&inv[0], &list, 10_000 * BRL);
    r.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    let s = f.state();
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES);
    assert_eq!((s.nav_guard_baseline, s.inflow_nav), (NAV_SCALE, 0));
}

/// Holders of 90,000 at NAV 1.0, a 30,000 guarantee and the guard at 1%.
fn guarded_book() -> (Fixture, Allowlist, Vec<Investor>, GuaranteeArgs) {
    let (mut f, list, inv) = holders(3, 30_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    assert_eq!(f.config().caps.max_nav_move_bps, 100);
    (f, list, inv, g)
}

#[test]
fn fills_refuse_a_nav_move_the_guard_would_halt_before_any_refresh() {
    let (mut f, list, inv, g) = guarded_book();
    let (r, rseq) = f.request_redeem(&inv[0], &list, 1_000 * BRL);
    r.unwrap();
    let newcomer = f.investor(5_000 * BRL);
    let keys: Vec<Pubkey> = inv
        .iter()
        .map(|i| i.pubkey())
        .chain([newcomer.pubkey()])
        .collect();
    let list = f.allowlist(&keys);
    let (r, dseq) = f.request_deposit(&newcomer, &list, 5_000 * BRL);
    r.unwrap();

    // A filed claim lowers NAV by 11%: no `refresh` has measured it yet.
    f.file_claim(Claim::on(&g, 10_000 * BRL)).unwrap();
    assert!(!f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_deposits(1, &[dseq]), MutavError::FulfilHalted);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[rseq]),
        MutavError::FulfilHalted,
    );
    // The refusal changes nothing; the next `refresh` raises the halt.
    assert!(!f.state().fulfil_halted);
    let meta = f.refresh().unwrap();
    let raised = events::<FulfilHaltRaised>(&meta);
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0].source, HALT_SOURCE_REFRESH);
    assert!(f.state().fulfil_halted);
}

#[test]
fn verified_inflows_do_not_trip_the_inline_guard() {
    let (mut f, list, inv, _) = guarded_book();
    let (r, rseq) = f.request_redeem(&inv[0], &list, 1_000 * BRL);
    r.unwrap();
    // A guarantee fee raises NAV by ~4%, booked by the instruction that moved
    // it (ADR 0017): the fill still runs.
    f.contribute(5_000 * BRL).0.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[rseq])
        .expect("fees never trip the guard");
}

#[test]
fn a_move_within_the_bound_fills() {
    let (mut f, list, inv, g) = guarded_book();
    let (r, rseq) = f.request_redeem(&inv[0], &list, 1_000 * BRL);
    r.unwrap();
    // 900 of 90,000 is exactly 1%: not strictly beyond the bound.
    f.file_claim(Claim::on(&g, 900 * BRL)).unwrap();
    f.fulfil_redeems(1, u64::MAX, &[rseq])
        .expect("a 1% move is within a 1% bound");
}

// ===========================================================================
// Exit rights (ADR 0023, AV-6, Q-1, NEW-B)
// ===========================================================================

#[test]
fn a_delisted_holder_can_still_exit() {
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    // inv[0] leaves the allowlist.
    let _ = f.allowlist(&[inv[1].pubkey()]);
    let a = &inv[0];
    assert_mutav_err(
        f.request_deposit(a, &list, 1_000 * BRL).0,
        MutavError::NotAllowlisted,
    );
    let ix = f.request_redeem_ix(&a.pubkey(), &a.shares, 5_000 * BRL, vec![]);
    f.send_as(ix, &a.key).expect("exit is open to holders");
    // A wallet with no shares still needs a proof.
    let outsider = f.investor(0);
    let ix = f.request_redeem_ix(&outsider.pubkey(), &outsider.shares, 1, vec![]);
    assert_mutav_err(f.send_as(ix, &outsider.key), MutavError::NotAllowlisted);
}

#[test]
fn an_exit_of_the_balance_may_be_below_min_request() {
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let (a, b) = (&inv[0], &inv[1]);
    // `a` keeps 500 BRL of shares, below the 1,000 minimum.
    send_shares(&mut f, a, &b.shares, 9_500 * BRL);
    let left = share_balance(&f, &a.shares);
    assert_eq!(left, 500 * BRL);
    // Below the floor (1,000 / 10 = 100) even as an exit: refused.
    assert_mutav_err(
        f.request_redeem(a, &list, 99 * BRL).0,
        MutavError::RequestTooSmall,
    );
    // The whole balance of the canonical account.
    let (r, seq) = f.request_redeem(a, &list, left);
    r.expect("exit below min_request");
    f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    assert_eq!(f.redeem_request(seq).unwrap().assets_out, 500 * BRL);
}

#[test]
fn a_partial_request_below_the_minimum_must_leave_less_than_the_minimum() {
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let (a, b) = (&inv[0], &inv[1]);
    // 1,500 left: a 400 request would leave 1,100, a normal-size balance.
    send_shares(&mut f, a, &b.shares, 8_500 * BRL);
    assert_mutav_err(
        f.request_redeem(a, &list, 400 * BRL).0,
        MutavError::RequestTooSmall,
    );
    // 600 leaves 900, below the minimum: an exit in two steps (ADR 0010's
    // remainder rule), then the 900 as the rest of the balance.
    f.request_redeem(a, &list, 600 * BRL)
        .0
        .expect("leaves < min");
    f.request_redeem(a, &list, 900 * BRL).0.expect("the rest");
}

#[test]
fn a_share_sent_into_the_account_does_not_block_an_exit() {
    // Griefing: someone sends 1 share unit into a holder's account below the
    // minimum, so the balance is no longer what the holder asked for.
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let (a, b) = (&inv[0], &inv[1]);
    send_shares(&mut f, a, &b.shares, 9_500 * BRL);
    send_shares(&mut f, b, &a.shares, 1);
    assert_eq!(share_balance(&f, &a.shares), 500 * BRL + 1);
    f.request_redeem(a, &list, 500 * BRL)
        .0
        .expect("the 1-unit remainder is below the minimum");
}

#[test]
fn a_sub_minimum_exit_from_another_share_account_is_refused() {
    let (mut f, list, inv) = holders(1, 10_000 * BRL);
    let a = &inv[0];
    // A second, non-associated share account of the same owner.
    let payer = f.payer.insecure_clone();
    let share_mint = f.pdas.share_mint;
    let side = create_token_account(&mut f.svm, &payer, &share_mint, &a.pubkey(), &TOKEN_PROGRAM);
    send_shares(&mut f, a, &side, 500 * BRL);
    let ix = f.request_redeem_ix(&a.pubkey(), &side, 500 * BRL, list.proof(&a.pubkey()));
    assert_mutav_err(f.send_as(ix, &a.key), MutavError::RequestTooSmall);
}

#[test]
fn many_one_unit_exits_cannot_fill_the_queue() {
    // Dust splitting: 1 share unit in another wallet's canonical account is
    // worth 1 base unit, below the floor.
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let (a, b) = (&inv[0], &inv[1]);
    send_shares(&mut f, b, &a.shares, 10_000 * BRL - 1);
    assert_mutav_err(f.request_redeem(b, &list, 1).0, MutavError::RequestTooSmall);
}

#[test]
fn a_head_worth_zero_is_not_filled_and_the_admin_cancels_it() {
    // A 1-unit request (allowed here: min_request is 1 base unit), then NAV
    // falls below 1.0 so the head is worth 0 at fill time. No reference pays
    // nothing: the batch stops, and the admin's cancel moves the queue.
    let (mut f, list, inv) = holders(2, 30_000 * BRL);
    f.set_config(vec![MaxNavMoveBps(10_000), MinRequest(1)])
        .unwrap();
    let (a, b) = (&inv[0], &inv[1]);
    let (r, seq) = f.request_redeem(a, &list, 1);
    r.expect("1 unit at NAV 1.0");
    let (r, next) = f.request_redeem(b, &list, 1_000 * BRL);
    r.unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    f.file_claim(Claim::on(&g, 10_000 * BRL)).unwrap();
    let (so, na) = (f.state().shares_outstanding, coverage(&f).net_assets);
    assert_eq!(assets_for(1, so, na).unwrap(), 0, "worth 0 at fill time");
    assert!(!mutav::coverage::is_underwater(na, so));
    assert_mutav_err(
        f.fulfil_redeems(2, u64::MAX, &[seq, next]),
        MutavError::RequestTooSmall,
    );
    assert_eq!(f.redeem_request(seq).unwrap().status, REDEEM_PENDING);
    f.admin_cancel_redeem(a, seq)
        .expect("admin cancels the head");
    f.fulfil_redeems(1, u64::MAX, &[seq, next])
        .expect("the queue moves");
    assert_eq!(f.redeem_request(next).unwrap().status, REDEEM_FILLED);
}

#[test]
fn a_near_underwater_reserve_burns_no_shares() {
    // BRS = provisions + 1: NAV is far below the smallest unit, so heads
    // would be paid 0. Both fills refuse (ADR 0029).
    let (mut f, list, inv) = holders(2, 10_000 * BRL);
    let (r, rseq) = f.request_redeem(&inv[0], &list, 5_000 * BRL);
    r.unwrap();
    let mut s = f.state();
    s.provisions = s.brs_balance - 1;
    s.remaining_cover_total = s.brs_balance;
    f.write_state(&s);
    let sol = coverage(&f);
    assert_eq!(sol.net_assets, 1);
    assert!(!sol.under_covered());
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[rseq]),
        MutavError::ReserveUnderwater,
    );
    assert_eq!(f.redeem_request(rseq).unwrap().status, REDEEM_PENDING);
    // Recovery in this binary: a guarantee fee lifts NAV (ADR 0029).
    f.contribute(2_000 * BRL)
        .0
        .expect("fees are accepted underwater");
    assert!(!mutav::coverage::is_underwater(
        coverage(&f).net_assets,
        f.state().shares_outstanding
    ));
}

#[test]
fn a_full_exit_worth_nothing_at_request_is_refused() {
    let (mut f, list, inv) = holders(2, 30_000 * BRL);
    f.set_config(vec![MaxNavMoveBps(10_000)]).unwrap();
    let (a, b) = (&inv[0], &inv[1]);
    send_shares(&mut f, a, &b.shares, 30_000 * BRL - 1);
    let g = f.registered(guarantee_args(unique_hash(), 30_000 * BRL, 0));
    f.file_claim(Claim::on(&g, 10_000 * BRL)).unwrap();
    assert_mutav_err(f.request_redeem(a, &list, 1).0, MutavError::RequestTooSmall);
}

/// Audit #5 AV-P2-3: `disabled_ops` bit 0 stops deposits on this reserve at
/// once (a tightening): new requests and fills are refused, cancels run.
/// Clearing it is a loosening, so it waits the config delay. Bit 1 (a
/// redemption stop nothing reads) is refused.
#[test]
fn the_deposit_stop_refuses_requests_and_fills() {
    let (mut f, list, inv) = setup(2, 10_000 * BRL);
    let (r, queued) = f.request_deposit(&inv[0], &list, 1_000 * BRL);
    r.unwrap();
    f.set_config(vec![DisabledOps(DISABLED_OP_DEPOSITS)])
        .expect("a stop is immediate");
    let (r, _) = f.request_deposit(&inv[1], &list, 1_000 * BRL);
    assert_mutav_err(r, MutavError::DepositsStopped);
    assert_mutav_err(f.fulfil_deposits(1, &[queued]), MutavError::DepositsStopped);
    f.cancel_deposit(&inv[0], queued)
        .expect("cancels still run");
    assert_mutav_err(
        f.set_config_alone(vec![DisabledOps(0)]),
        MutavError::LooseningNeedsDelay,
    );
    assert_mutav_err(
        f.set_config(vec![DisabledOps(
            DISABLED_OP_DEPOSITS | DISABLED_OP_REDEEMS,
        )]),
        MutavError::InvalidParameter,
    );
}

/// Audit #5 F-P2-1: shares a holder burns with the token program still count
/// in `shares_outstanding`, so that alone cannot tell a full exit. The gate
/// reads the share mint's supply plus the fills not yet claimed: a holder
/// who burns every share leaves no one to credit, and fees, issuer income
/// and unsolicited bookings wait; a backstop is still accepted.
#[test]
fn self_burned_shares_do_not_open_the_inflow_gate() {
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    let held = f.deposit(&inv[0], &list, 10_000 * BRL);
    assert_eq!(f.state().unclaimed_shares, 0, "claimed");
    let ix = anchor_spl::token::spl_token::instruction::burn(
        &TOKEN_PROGRAM,
        &inv[0].shares,
        &f.pdas.share_mint,
        &inv[0].pubkey(),
        &[],
        held,
    )
    .unwrap();
    f.send_as(ix, &inv[0].key)
        .expect("holder burns every share");
    let s = f.state();
    assert_eq!(s.shares_outstanding, LOCKED_MIN_SHARES + held);
    assert_eq!(f.share_supply(), LOCKED_MIN_SHARES);
    // Invariant 5: supply + unclaimed ≤ shares_outstanding; the gap is the burn.
    assert_eq!(
        s.shares_outstanding - (f.share_supply() + s.unclaimed_shares),
        held
    );
    assert_mutav_err(f.contribute(1_000 * BRL).0, MutavError::NoSharesOutstanding);
    f.pay_income(500 * BRL);
    assert_mutav_err(f.sweep(500 * BRL).0, MutavError::NoSharesOutstanding);
    f.fund_unsolicited(100 * BRL);
    assert_mutav_err(
        f.book_unsolicited(10 * BRL, INCOME_KIND_UNSOLICITED).0,
        MutavError::NoSharesOutstanding,
    );
    f.book_unsolicited(10 * BRL, INCOME_KIND_BACKSTOP)
        .0
        .expect("a backstop is exempt");
}

/// A fill not yet claimed counts: its shares are owed to the depositor, so
/// fees are accepted before the claim, and `claim_shares` moves them from
/// the counter to the supply.
#[test]
fn an_unclaimed_fill_opens_the_inflow_gate() {
    let (mut f, list, inv) = setup(1, 10_000 * BRL);
    let (r, seq) = f.request_deposit(&inv[0], &list, 10_000 * BRL);
    r.unwrap();
    f.fulfil_deposits(1, &[seq]).unwrap();
    let shares = f.deposit_request(seq).unwrap().shares_out;
    assert_eq!(f.state().unclaimed_shares, shares);
    assert_eq!(f.share_supply(), LOCKED_MIN_SHARES);
    f.contribute(1_000 * BRL)
        .0
        .expect("fees while the fill is unclaimed");
    f.claim_shares(&inv[0], seq).unwrap();
    assert_eq!(f.state().unclaimed_shares, 0);
    assert_eq!(f.share_supply(), LOCKED_MIN_SHARES + shares);
    assert_eq!(
        f.state().shares_outstanding,
        f.share_supply() + f.state().unclaimed_shares
    );
}
