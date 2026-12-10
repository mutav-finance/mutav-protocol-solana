//! ADR 0038 d2, d3, d5 and d7 (layout pass step 2.12d): the new-cover
//! budget, the per-agency exposure limit, `withdraw_filing` with the
//! open-provisions cap, and the pending-config slot. Every value is a config
//! parameter that starts at 0 (off); a loosening waits `config_delay_secs`.

use mutav::{
    constants::*,
    errors::MutavError,
    events::{ClaimWithdrawn, ConfigChangeCancelled, ConfigChangeProposed},
    AdjustCoverArgs, PendingParam, ProtocolParam, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn fixture() -> Fixture {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve(100_000 * BRL);
    f
}

/// `set_reserve_config` with a `refresh` first, sent as is (no routing).
fn set_now(f: &mut Fixture, params: Vec<ReserveParam>) -> litesvm::types::TransactionResult {
    let ix = f.set_config_ix(&f.admin.pubkey(), params);
    let (admin, payer) = (f.admin.insecure_clone(), f.payer.insecure_clone());
    let refresh = f.refresh_ix();
    send_ixs(&mut f.svm, &[refresh, ix], &[&payer, &admin])
}

// ---------------------------------------------------------------------------
// d2: new-cover budget per 31 days
// ---------------------------------------------------------------------------

#[test]
fn the_new_cover_budget_bounds_registrations_over_31_days() {
    let mut f = fixture();
    // 0 -> a value is a tightening: at once.
    set_now(
        &mut f,
        vec![ReserveParam::MaxNewCoverPerPeriod(10_000 * BRL)],
    )
    .unwrap();
    let ag = unique_hash();
    f.register(guarantee_args(ag, 6_000 * BRL, 0)).unwrap();
    f.register(guarantee_args(ag, 4_000 * BRL, 0))
        .expect("exactly the budget");
    assert_mutav_err(
        f.register(guarantee_args(ag, 1, 0)),
        MutavError::NewCoverBudgetExceeded,
    );
    // Day 30: still in the window. Day 31: the first day left it.
    set_time(&mut f.svm, T0 + 30 * DAY);
    assert_mutav_err(
        f.register(guarantee_args(ag, BRL, 0)),
        MutavError::NewCoverBudgetExceeded,
    );
    set_time(&mut f.svm, T0 + 31 * DAY);
    f.register(guarantee_args(ag, 10_000 * BRL, 0))
        .expect("window rolled");
    assert_eq!(f.state().new_cover_window_units(), 10_000);
}

#[test]
fn whole_units_round_up_so_the_window_never_exceeds_the_cap() {
    let mut f = fixture();
    set_now(&mut f, vec![ReserveParam::MaxNewCoverPerPeriod(2 * BRL)]).unwrap();
    let ag = unique_hash();
    f.register(guarantee_args(ag, 1, 0)).unwrap();
    f.register(guarantee_args(ag, 1, 0)).unwrap();
    // Two base units booked as two whole units: the cap of 2 BRL is used up.
    assert_eq!(f.state().new_cover_window_units(), 2);
    assert_mutav_err(
        f.register(guarantee_args(ag, 1, 0)),
        MutavError::NewCoverBudgetExceeded,
    );
}

#[test]
fn off_by_default_and_recorded_anyway() {
    let mut f = fixture();
    assert_eq!(f.config().caps.max_new_cover_per_period, 0);
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    assert_eq!(f.state().new_cover_window_units(), 60_000);
}

#[test]
fn void_and_reregister_consumes_the_budget_twice() {
    let mut f = fixture();
    set_now(
        &mut f,
        vec![ReserveParam::MaxNewCoverPerPeriod(15_000 * BRL)],
    )
    .unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    f.close_guarantee(g.k, g.seq(), CLOSE_VOID).unwrap();
    // Closes never refund the budget.
    assert_mutav_err(
        f.register(guarantee_args(g.agency_id, 10_000 * BRL, 0)),
        MutavError::NewCoverBudgetExceeded,
    );
}

#[test]
fn a_finalize_counts_the_increase() {
    let mut f = fixture();
    f.set_config(vec![
        ReserveParam::MaxCoverAdjustBps(450),
        ReserveParam::MaxCoverAdjustUntil(T0 + MAX_COVER_ADJUST_VALIDITY_SECS),
    ])
    .unwrap();
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    set_now(
        &mut f,
        vec![ReserveParam::MaxNewCoverPerPeriod(10_100 * BRL)],
    )
    .unwrap();
    f.adjust_cover(AdjustCoverArgs {
        agency_key: g.k,
        agency_seq: g.seq(),
        covers: [10_200 * BRL, 0, 0, 0],
        refs_root: unique_hash(),
    })
    .unwrap();
    let ready = f.pending_adjustment(&g.k, g.seq()).unwrap().pending_at as i64
        + f.product(1, 1).adjust_delay_secs;
    set_time(&mut f.svm, ready);
    // 10,000 + 200 > 10,100: the increase is refused, the proposal stays.
    assert_mutav_err(
        f.finalize_cover_adjustment(g.k, g.seq()),
        MutavError::NewCoverBudgetExceeded,
    );
    assert!(f.pending_adjustment(&g.k, g.seq()).is_some());
}

// ---------------------------------------------------------------------------
// d3: per-agency exposure limit
// ---------------------------------------------------------------------------

#[test]
fn the_exposure_limit_bounds_one_agencys_new_cover() {
    let mut f = fixture();
    let ag = unique_hash();
    let g = f.registered(guarantee_args(ag, 10_000 * BRL, 0));
    let k = g.k;
    // Below the current exposure: stops new cover, touches nothing existing.
    f.set_agency_exposure_limit(k, 5_000 * BRL).unwrap();
    assert_mutav_err(
        f.register(guarantee_args(ag, 1, 0)),
        MutavError::AgencyExposureLimitExceeded,
    );
    let c = Claim::on(&g, 1_000 * BRL);
    f.file_claim(c).expect("filing is never limited");
    f.approve_claim(c).unwrap();
    f.pay_claim(c).expect("pay_claim is never limited");
    f.end_and_release(k, g.seq())
        .expect("close is never limited");
    // Another agency is not affected.
    f.register(guarantee_args(unique_hash(), 10_000 * BRL, 0))
        .unwrap();
    // At and above the limit.
    f.register(guarantee_args(ag, 5_000 * BRL, 0))
        .expect("exactly the limit");
    assert_mutav_err(
        f.register(guarantee_args(ag, 1, 0)),
        MutavError::AgencyExposureLimitExceeded,
    );
}

#[test]
fn raising_or_clearing_a_limit_waits_the_delay() {
    let mut f = fixture();
    let ag = unique_hash();
    let g = f.registered(guarantee_args(ag, 1_000 * BRL, 0));
    f.set_agency_exposure_limit(g.k, 2_000 * BRL).unwrap();
    for loosen in [3_000 * BRL, 0] {
        assert_mutav_err(
            f.set_agency_exposure_limit(g.k, loosen),
            MutavError::LooseningNeedsDelay,
        );
    }
    f.set_agency_exposure_limit(g.k, 1_500 * BRL)
        .expect("lower: at once");
    let target = f.pdas.config;
    f.loosen(
        target,
        vec![PendingParam::AgencyExposureLimit {
            agency_key: g.k,
            limit: 0,
        }],
        Some(g.k),
    )
    .expect("cleared after the delay");
    assert_eq!(f.book(&g.k).exposure_limit, 0);
    f.register(guarantee_args(ag, 20_000 * BRL, 0))
        .expect("off");
}

#[test]
fn another_agencys_book_is_refused_by_the_setter() {
    let mut f = fixture();
    let a = f.registered(guarantee_args(unique_hash(), BRL, 0));
    let b = f.registered(guarantee_args(unique_hash(), BRL, 0));
    let admin = f.admin.insecure_clone();
    let mut ix = f.set_agency_exposure_limit_ix(&admin.pubkey(), a.k, 1);
    let book_b = book_pda(&f.pdas.config, &b.k);
    let at = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == book_pda(&f.pdas.config, &a.k))
        .unwrap();
    ix.accounts[at].pubkey = book_b;
    assert_anchor_err(
        f.send(ix, &admin),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    let stranger = Keypair::new();
    f.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let ix = f.set_agency_exposure_limit_ix(&stranger.pubkey(), a.k, 1);
    assert_mutav_err(f.send(ix, &stranger), MutavError::Unauthorized);
}

// ---------------------------------------------------------------------------
// d5: withdraw_filing and the open-provisions cap
// ---------------------------------------------------------------------------

#[test]
fn withdraw_filing_restores_nav_and_coverage_exactly() {
    let mut f = fixture();
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 5_000 * BRL));
    let (state_before, book_before, record_before) =
        (f.state(), f.book(&g.k), f.record(&g.k, g.seq()));
    let c = Claim::on(&g, 3_000 * BRL);
    f.file_claim(c).unwrap();
    assert_ne!(f.state().provisions, state_before.provisions);
    let meta = f.withdraw_filing(c).expect("withdraw");
    let (s, b, r) = (f.state(), f.book(&g.k), f.record(&g.k, g.seq()));
    assert_eq!(
        (s.provisions, s.coverage_required),
        (state_before.provisions, state_before.coverage_required)
    );
    assert_eq!(f.nav(), NAV_SCALE);
    assert_eq!(b.provisions_sum, book_before.provisions_sum);
    assert_eq!(r.legs, record_before.legs);
    assert_eq!(r.open_claims, 0);
    assert_eq!(f.claim_filing(&c).status, CLAIM_WITHDRAWN);
    let ev = events::<ClaimWithdrawn>(&meta);
    assert_eq!(
        (ev[0].amount, ev[0].by, ev[0].provisions_after),
        (3_000 * BRL, f.admin.pubkey(), state_before.provisions)
    );
    // Nothing more can happen to it: no approval, no payment, no second
    // withdrawal; the guarantee closes.
    assert_mutav_err(f.approve_claim(c), MutavError::ClaimNotFiled);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNotFiled);
    assert_mutav_err(f.withdraw_filing(c), MutavError::ClaimNotFiled);
    f.close_guarantee(g.k, g.seq(), CLOSE_VOID)
        .expect("no open claim left");
    f.assert_book_invariant(&[g.k], 0);
}

#[test]
fn withdraw_filing_refusals() {
    let mut f = fixture();
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let c = Claim::on(&g, 1_000 * BRL);
    f.file_claim(c).unwrap();
    let admin = f.admin.insecure_clone();
    let ix = f.withdraw_filing_ix(&admin.pubkey(), c, c.amount - 1, 0);
    assert_mutav_err(f.send(ix, &admin), MutavError::ExpectedAmountMismatch);
    let ix = f.withdraw_filing_ix(&admin.pubkey(), c, c.amount, 1);
    assert_mutav_err(f.send(ix, &admin), MutavError::ClaimRevisionMismatch);
    let ix = f.withdraw_filing_ix(&admin.pubkey(), c, 0, 0);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    let op = f.operator.insecure_clone();
    let ix = f.withdraw_filing_ix(&op.pubkey(), c, c.amount, 0);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    // Another agency's book.
    let other = f.registered(guarantee_args(unique_hash(), BRL, 0));
    let mut ix = f.withdraw_filing_ix(&admin.pubkey(), c, c.amount, 0);
    let at = ix
        .accounts
        .iter()
        .position(|m| m.pubkey == book_pda(&f.pdas.config, &c.k))
        .unwrap();
    ix.accounts[at].pubkey = book_pda(&f.pdas.config, &other.k);
    assert_anchor_err(
        f.send(ix, &admin),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    // Once paid, nothing to withdraw.
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_mutav_err(f.withdraw_filing(c), MutavError::ClaimNotFiled);
}

#[test]
fn the_open_provisions_cap_bounds_filings_never_payments() {
    let mut f = fixture();
    let g = f.registered(guarantee_args(unique_hash(), 20_000 * BRL, 0));
    set_now(&mut f, vec![ReserveParam::MaxOpenProvisions(5_000 * BRL)]).unwrap();
    let a = Claim::on(&g, 3_000 * BRL);
    f.file_claim(a).unwrap();
    f.file_claim(Claim::on(&g, 2_000 * BRL))
        .expect("exactly the cap");
    assert_mutav_err(
        f.file_claim(Claim::on(&g, 1)),
        MutavError::OpenProvisionsCapExceeded,
    );
    // A cap cut below the open provisions never stops paying them.
    set_now(&mut f, vec![ReserveParam::MaxOpenProvisions(1_000 * BRL)]).unwrap();
    f.approve_claim(a).unwrap();
    f.pay_claim(a)
        .expect("pay_claim of a filing booked before the cut");
}

// ---------------------------------------------------------------------------
// d7: loosening config changes wait; tightening applies at once
// ---------------------------------------------------------------------------

/// Every `ReserveParam`, one tightening and one loosening value against the
/// fixture's config.
fn directions(c: &mutav::state::ReserveConfig) -> Vec<(ReserveParam, ReserveParam)> {
    use ReserveParam::*;
    let k = &c.caps;
    vec![
        (
            CoverageRatioBps(c.coverage_ratio_bps),
            CoverageRatioBps(c.coverage_ratio_bps - 1),
        ),
        (
            FeatureFlags(c.feature_flags),
            FeatureFlags(c.feature_flags ^ 1),
        ),
        (MaxTvl(k.max_tvl - 1), MaxTvl(k.max_tvl + 1)),
        (
            MaxCoverPerGuarantee(k.max_cover_per_guarantee - 1),
            MaxCoverPerGuarantee(k.max_cover_per_guarantee + 1),
        ),
        (
            MaxClaimPerCall(k.max_claim_per_call - 1),
            MaxClaimPerCall(k.max_claim_per_call + 1),
        ),
        (
            MaxClaimPerPeriod(k.max_claim_per_period + 0),
            MaxClaimPerPeriod(k.max_claim_per_period + 1),
        ),
        (MinRequest(k.min_request + 1), MinRequest(k.min_request - 1)),
        (MaxRequest(k.max_request - 1), MaxRequest(k.max_request + 1)),
        (
            MaxNavMoveBps(k.max_nav_move_bps - 1),
            MaxNavMoveBps(k.max_nav_move_bps + 1),
        ),
        (
            StressBuffer(k.stress_buffer + 1),
            StressBuffer(k.stress_buffer),
        ),
        (
            MaxQueueWaitSecs(k.max_queue_wait_secs),
            MaxQueueWaitSecs(k.max_queue_wait_secs + 1),
        ),
        (
            MaxReinstateAge(k.max_reinstate_age),
            MaxReinstateAge(k.max_reinstate_age + 1),
        ),
        (
            MaxCoverAdjustBps(k.max_cover_adjust_bps),
            MaxCoverAdjustBps(k.max_cover_adjust_bps + 1),
        ),
        (
            MaxCoverAdjustUntil(c.max_cover_adjust_until),
            MaxCoverAdjustUntil(T0 + DAY),
        ),
        (
            ProductMask(c.product_mask & !1),
            ProductMask(c.product_mask | 2),
        ),
        (
            RiskBandMin(c.risk_band_min + 1),
            RiskBandMin(c.risk_band_min),
        ),
        (
            RiskBandMax(c.risk_band_max - 1),
            RiskBandMax(c.risk_band_max),
        ),
        (
            CloseDelaySecs(c.close_delay_secs),
            CloseDelaySecs(MIN_CLOSE_DELAY_SECS),
        ),
        (
            SettleGraceSecs(c.settle_grace_secs),
            SettleGraceSecs(c.settle_grace_secs + 1),
        ),
        (
            DisabledOps(c.disabled_ops | 1),
            DisabledOps(c.disabled_ops & !DISABLED_OP_DEPOSITS),
        ),
        (MaxNewCoverPerPeriod(5 * BRL), MaxNewCoverPerPeriod(0)),
        (MaxOpenProvisions(5 * BRL), MaxOpenProvisions(0)),
    ]
}

#[test]
fn every_reserve_field_tightens_at_once_and_loosens_only_after_the_delay() {
    let mut f = fixture();
    let c = f.config();
    let pairs = directions(&c);
    assert_eq!(pairs.len(), 22, "every ReserveParam but MutavCapitalWallet");
    for (tight, loose) in pairs {
        let mut g = fixture();
        // Start each field where its loosening is a real move.
        let mut cc = g.config();
        match loose {
            ReserveParam::RiskBandMin(_) => cc.risk_band_min = 1,
            ReserveParam::RiskBandMax(_) => cc.risk_band_max = 254,
            ReserveParam::StressBuffer(_) => cc.caps.stress_buffer = 1,
            ReserveParam::DisabledOps(_) => cc.disabled_ops |= DISABLED_OP_DEPOSITS,
            _ => {}
        }
        g.write_config(&cc);
        if let (ReserveParam::MaxNewCoverPerPeriod(_) | ReserveParam::MaxOpenProvisions(_), _) =
            (tight, loose)
        {
            set_now(&mut g, vec![tight]).unwrap();
        }
        assert!(loose.loosens(&g.config()), "{loose:?} loosens");
        assert_mutav_err(
            set_now(&mut g, vec![loose]),
            MutavError::LooseningNeedsDelay,
        );
        // In a mixed batch, the loosening refuses the whole call.
        if !matches!(tight, ReserveParam::MaxTvl(_)) {
            assert_mutav_err(
                set_now(
                    &mut g,
                    vec![ReserveParam::MaxTvl(c.caps.max_tvl - 2), loose],
                ),
                MutavError::LooseningNeedsDelay,
            );
        }
        assert!(!tight.loosens(&g.config()), "{tight:?} tightens");
        set_now(&mut g, vec![tight]).unwrap_or_else(|e| panic!("{tight:?}: {:?}", e.err));
    }
    // The capital wallet changes only through the delay.
    let w = ReserveParam::MutavCapitalWallet(Keypair::new().pubkey());
    assert!(w.loosens(&f.config()));
    assert_mutav_err(set_now(&mut f, vec![w]), MutavError::LooseningNeedsDelay);
}

#[test]
fn protocol_fields_tighten_at_once_and_loosen_after_the_delay() {
    let mut f = fixture();
    let p = f.protocol();
    assert_eq!(p.config_delay_secs, DEFAULT_CONFIG_DELAY_SECS);
    let admin = f.admin.insecure_clone();
    for (tight, loose) in [
        (
            ProtocolParam::FeeTakeBps(p.fee_take_bps - 1),
            ProtocolParam::FeeTakeBps(p.fee_take_bps + 1),
        ),
        (
            ProtocolParam::MinCoverageRatioBps(p.min_coverage_ratio_bps + 1),
            ProtocolParam::MinCoverageRatioBps(p.min_coverage_ratio_bps),
        ),
        (
            ProtocolParam::MaxCoverAdjustBpsCeiling(p.max_cover_adjust_bps_ceiling - 1),
            ProtocolParam::MaxCoverAdjustBpsCeiling(p.max_cover_adjust_bps_ceiling),
        ),
        (
            ProtocolParam::ConfigDelaySecs(p.config_delay_secs + 1),
            ProtocolParam::ConfigDelaySecs(p.config_delay_secs),
        ),
    ] {
        let ix = f.set_protocol_config_ix(&admin.pubkey(), vec![tight]);
        f.send(ix, &admin)
            .unwrap_or_else(|e| panic!("{tight:?}: {:?}", e.err));
        let ix = f.set_protocol_config_ix(&admin.pubkey(), vec![loose]);
        assert_mutav_err(f.send(ix, &admin), MutavError::LooseningNeedsDelay);
    }
    // The delay has a program floor: a change below it never activates.
    let target = f.pdas.protocol;
    let ix = f.propose_config_change_ix(
        &admin.pubkey(),
        target,
        vec![PendingParam::Protocol(ProtocolParam::ConfigDelaySecs(
            MIN_CONFIG_DELAY_SECS - 1,
        ))],
    );
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    f.loosen_protocol_config(vec![ProtocolParam::ConfigDelaySecs(MIN_CONFIG_DELAY_SECS)])
        .expect("down to the floor, after the delay");
    assert_eq!(f.protocol().config_delay_secs, MIN_CONFIG_DELAY_SECS);
}

#[test]
fn a_pending_change_activates_only_in_its_window() {
    let mut f = fixture();
    let admin = f.admin.insecure_clone();
    let target = f.pdas.config;
    let max_tvl = f.config().caps.max_tvl;
    let payer_before = f.svm.get_account(&f.payer.pubkey()).unwrap().lamports;
    let ix = f.propose_config_change_ix(
        &admin.pubkey(),
        target,
        vec![PendingParam::Reserve(ReserveParam::MaxTvl(max_tvl * 2))],
    );
    let meta = f.send(ix, &admin).unwrap();
    let ev = &events::<ConfigChangeProposed>(&meta)[0];
    let ready = T0 + DEFAULT_CONFIG_DELAY_SECS;
    assert_eq!(
        (ev.ready_at, ev.expires_at),
        (ready, ready + HANDOVER_WINDOW_SECS)
    );
    // One slot: a second proposal fails on the existing account.
    let ix = f.propose_config_change_ix(
        &admin.pubkey(),
        target,
        vec![PendingParam::Reserve(ReserveParam::MaxTvl(max_tvl * 3))],
    );
    assert_already_in_use(f.send(ix, &admin));
    let payer = f.payer.insecure_clone();
    set_time(&mut f.svm, ready - 1);
    let act = f.activate_config_change_ix(target, None);
    assert_mutav_err(
        send_ixs(&mut f.svm, &[act.clone()], &[&payer]),
        MutavError::ConfigChangeNotReady,
    );
    set_time(&mut f.svm, ready + HANDOVER_WINDOW_SECS);
    assert_mutav_err(
        send_ixs(&mut f.svm, &[act.clone()], &[&payer]),
        MutavError::HandoverExpired,
    );
    set_time(&mut f.svm, ready);
    send_ixs(&mut f.svm, &[act], &[&payer]).expect("ready");
    assert_eq!(f.config().caps.max_tvl, max_tvl * 2);
    assert!(f.svm.get_account(&pending_config_pda(&target)).is_none());
    // The rent came back (less the fees of four transactions at most).
    let after = f.svm.get_account(&f.payer.pubkey()).unwrap().lamports;
    assert!(payer_before - after < 100_000, "{}", payer_before - after);
}

#[test]
fn activation_reruns_every_check() {
    let mut f = fixture();
    let admin = f.admin.insecure_clone();
    let target = f.pdas.config;
    let c = f.config().caps;
    // Valid when proposed: the per-call cap up to the period cap.
    let ix = f.propose_config_change_ix(
        &admin.pubkey(),
        target,
        vec![PendingParam::Reserve(ReserveParam::MaxClaimPerCall(
            c.max_claim_per_period,
        ))],
    );
    f.send(ix, &admin).unwrap();
    // A tightening of the period cap in between breaks the cross-field rule.
    set_now(
        &mut f,
        vec![ReserveParam::MaxClaimPerPeriod(c.max_claim_per_period - 1)],
    )
    .unwrap();
    set_time(&mut f.svm, T0 + DEFAULT_CONFIG_DELAY_SECS);
    let payer = f.payer.insecure_clone();
    let ixs = [f.refresh_ix(), f.activate_config_change_ix(target, None)];
    assert_mutav_err(
        send_ixs(&mut f.svm, &ixs, &[&payer]),
        MutavError::InvalidParameter,
    );
}

#[test]
fn the_pauser_a_guardian_or_the_admin_vetoes_the_operator_cannot() {
    let guardian = Keypair::new();
    for who in 0..4 {
        let mut f = fixture();
        f.svm.airdrop(&guardian.pubkey(), 1_000_000_000).unwrap();
        let admin = f.admin.insecure_clone();
        let ix = f.set_guardians_ix(
            &admin.pubkey(),
            [guardian.pubkey(), Default::default(), Default::default()],
        );
        f.send(ix, &admin).unwrap();
        let target = f.pdas.config;
        let ix = f.propose_config_change_ix(
            &admin.pubkey(),
            target,
            vec![PendingParam::Reserve(ReserveParam::MaxTvl(u64::MAX / 2))],
        );
        f.send(ix, &admin).unwrap();
        let signer = match who {
            0 => f.pauser.insecure_clone(),
            1 => guardian.insecure_clone(),
            2 => admin.insecure_clone(),
            _ => f.operator.insecure_clone(),
        };
        let ix = f.cancel_config_change_ix(&signer.pubkey(), target);
        if who == 3 {
            assert_mutav_err(f.send(ix, &signer), MutavError::Unauthorized);
            // Anyone clears it once expired.
            set_time(
                &mut f.svm,
                T0 + DEFAULT_CONFIG_DELAY_SECS + HANDOVER_WINDOW_SECS,
            );
            let ix = f.cancel_config_change_ix(&signer.pubkey(), target);
            f.send(ix, &signer).expect("expired: anyone");
        } else {
            let meta = f.send(ix, &signer).expect("veto");
            assert_eq!(
                events::<ConfigChangeCancelled>(&meta)[0].by,
                signer.pubkey()
            );
        }
        assert!(f.svm.get_account(&pending_config_pda(&target)).is_none());
    }
}

#[test]
fn a_reserve_change_cannot_target_the_protocol_or_carry_its_params() {
    let mut f = fixture();
    let admin = f.admin.insecure_clone();
    let (rc, pc) = (f.pdas.config, f.pdas.protocol);
    for (target, p) in [
        (rc, PendingParam::Protocol(ProtocolParam::FeeTakeBps(1))),
        (pc, PendingParam::Reserve(ReserveParam::MaxTvl(1))),
        (
            Keypair::new().pubkey(),
            PendingParam::Reserve(ReserveParam::MaxTvl(1)),
        ),
    ] {
        let ix = f.propose_config_change_ix(&admin.pubkey(), target, vec![p]);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    }
    let too_many: Vec<PendingParam> = (0..=MAX_PENDING_PARAMS)
        .map(|i| PendingParam::Reserve(ReserveParam::MaxTvl(i as u64)))
        .collect();
    let ix = f.propose_config_change_ix(&admin.pubkey(), rc, too_many);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
}
