//! The coverage gate on `register_guarantee` (spec §4, §5.2 rule 5; plan
//! Task 3): `coverage_required_after ≤ stable_assets`, at the boundary, with
//! `c > 1`, with `c < 1` (ADR 0016) and with provisions.

use mutav::{
    constants::MIN_COVERAGE_RATIO_BPS,
    coverage::{Coverage, CoverageInputs},
    errors::MutavError,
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

fn free_capital(f: &Fixture) -> u64 {
    coverage(&f.config(), &f.state()).free_capital
}

/// Demo step: "the gate refusing an over-capacity registration" (plan
/// Task 19). R$50k of capital backs R$50k of cover at `c = 1.0`; the next
/// registration is refused and changes nothing.
#[test]
fn demo_registration_over_capacity_is_refused() {
    let mut f = Fixture::new();
    f.fund_reserve_to(50_000 * BRL);
    f.register(guarantee_args(unique_hash(), 20_000 * BRL, 10_000 * BRL))
        .expect("R$30k");
    f.register(guarantee_args(unique_hash(), 20_000 * BRL, 0))
        .expect("R$20k, exactly the free capital");
    assert_eq!(free_capital(&f), 0);

    let refused = guarantee_args(unique_hash(), 1_000 * BRL, 0);
    // The agency's book first: the snapshot covers the registration only.
    f.ready_to_register(mutav::hashing::agency_key(&refused.agency_id));
    let before = (f.raw(&f.pdas.state), f.state().active_guarantees);
    assert_mutav_err(
        f.register(refused.clone()),
        MutavError::InsufficientFreeCapital,
    );
    assert_eq!((f.raw(&f.pdas.state), f.state().active_guarantees), before);
    assert!(f
        .svm
        .get_account(&record_pda(&f.pdas.config, &refused.k, 0))
        .is_none());
}

#[test]
fn registration_fits_exactly_up_to_free_capital() {
    let mut f = Fixture::new();
    f.fund_reserve_to(12_345 * BRL + 678);
    let free = free_capital(&f);
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), free + 1, 0)),
        MutavError::InsufficientFreeCapital,
    );
    f.register(guarantee_args(unique_hash(), free, 0))
        .expect("exactly free capital");
    assert_eq!(free_capital(&f), 0);
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 0, 1)),
        MutavError::InsufficientFreeCapital,
    );
}

#[test]
fn coverage_after_rounds_up_with_c_above_one() {
    // c = 1.5: R$30k of capital backs R$20k of cover. One more base unit
    // needs ceil(1.5 × 1) = 2 base units more coverage.
    let mut f = Fixture::new();
    // c above 1.0 is refused by `set_config` since ADR 0022; a stored one
    // (from an older binary) is still honoured by the gate.
    let mut c = f.config();
    c.coverage_ratio_bps = 15_000;
    f.write_config(&c);
    f.fund_reserve_to(30_000 * BRL);
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 20_000 * BRL + 1, 0)),
        MutavError::InsufficientFreeCapital,
    );
    f.register(guarantee_args(unique_hash(), 20_000 * BRL, 0))
        .expect("exactly at c = 1.5");
    let s = f.state();
    assert_eq!(s.coverage_required, 30_000 * BRL);
    assert_eq!(s.remaining_cover_total, 20_000 * BRL);
}

#[test]
fn provisions_do_not_shrink_registration_capacity() {
    // Invariant 6: a provision lowers NAV, never `stable_assets`, so it is
    // not counted twice against coverage.
    let mut f = Fixture::new();
    f.fund_reserve_to(10_000 * BRL);
    let mut s = f.state();
    s.provisions = 4_000 * BRL;
    f.write_state(&s);
    f.register(guarantee_args(unique_hash(), 10_000 * BRL, 0))
        .expect("full capacity despite provisions");
}

/// c = 0.10 (ADR 0016): R$10k of capital backs R$100k of cover, and the
/// coverage ratio term rounds up at the boundary.
#[test]
fn registration_at_the_coverage_floor() {
    let mut f = Fixture::new();
    f.set_config(vec![mutav::ReserveParam::CoverageRatioBps(
        MIN_COVERAGE_RATIO_BPS,
    )])
    .unwrap();
    f.fund_reserve_to(10_000 * BRL);
    for _ in 0..3 {
        f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
            .expect("R$30k at c = 0.10");
    }
    // R$90k of cover needs R$9k; R$10k more fills the reserve exactly.
    assert_eq!(f.state().coverage_required, 9_000 * BRL);
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 10_000 * BRL + 1, 0)),
        MutavError::InsufficientFreeCapital,
    );
    f.register(guarantee_args(unique_hash(), 10_000 * BRL, 0))
        .expect("exactly at c = 0.10");
    let s = f.state();
    assert_eq!(s.remaining_cover_total, 100_000 * BRL);
    assert_eq!(s.coverage_required, 10_000 * BRL);
    assert_eq!(free_capital(&f), 0);
}

/// c = 0.10 (ADR 0016): `coverage_required` never falls below the open
/// provisions. Once filed claims exceed `stable_assets` the reserve is
/// under-covered and a registration the ratio term alone would allow is
/// refused.
#[test]
fn provisions_bind_coverage_below_one_and_block_registration() {
    let mut f = Fixture::new();
    f.set_config(vec![mutav::ReserveParam::CoverageRatioBps(
        MIN_COVERAGE_RATIO_BPS,
    )])
    .unwrap();
    f.fund_reserve_to(10_000 * BRL);
    let g1 = guarantee_args(unique_hash(), 30_000 * BRL, 0);
    let g2 = guarantee_args(unique_hash(), 30_000 * BRL, 0);
    let g1 = f.registered(g1);
    let g2 = f.registered(g2);
    assert_eq!(f.state().coverage_required, 6_000 * BRL);

    // R$9k filed: the provisions term binds (9k > 0.10 × 60k).
    f.file_claim(Claim::on(&g1, 6_000 * BRL)).unwrap();
    f.file_claim(Claim::on(&g2, 3_000 * BRL)).unwrap();
    let sol = coverage(&f.config(), &f.state());
    assert_eq!(sol.coverage_required, 9_000 * BRL);
    assert_eq!(f.state().coverage_required, 9_000 * BRL, "cached on file");
    assert_eq!(sol.free_capital, 1_000 * BRL);

    // While the provisions bind, new cover adds no coverage until the ratio
    // term catches up: R$30k more (0.10 × 90k = 9k) still fits.
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .expect("ratio term still at or below the provisions");
    assert_eq!(f.state().coverage_required, 9_000 * BRL);

    // R$2k more filed: provisions of R$11k exceed the R$10k of stable
    // assets. The ratio term alone (0.10 × 91k = 9.1k) would allow the next
    // registration; the provisions term refuses it.
    f.file_claim(Claim::on(&g2, 2_000 * BRL)).unwrap();
    let sol = coverage(&f.config(), &f.state());
    assert_eq!(sol.coverage_required, 11_000 * BRL);
    assert!(sol.under_covered());
    let refused = guarantee_args(unique_hash(), 1_000 * BRL, 0);
    f.ready_to_register(mutav::hashing::agency_key(&refused.agency_id));
    let before = f.raw(&f.pdas.state);
    assert_mutav_err(f.register(refused), MutavError::UnderCovered);
    assert_eq!(f.raw(&f.pdas.state), before);
}
