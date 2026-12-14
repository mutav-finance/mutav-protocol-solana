//! Coverage quantities (spec §4).
//!
//! Pure functions over plain numbers, no accounts: instructions read their
//! accounts, call these and act on the result. The pilot reserve holds BRS
//! only (ADR 0018), so its stable assets are the tracked BRS balance; adapter
//! positions are valued here when they are built (ADR 0019).
//!
//! ```text
//! stable_assets     = brs_balance
//! unprovisioned     = max(0, remaining_cover_total − provisions)
//! coverage_required = max(ceil(c × remaining_cover_total / 10_000),
//!                         provisions + min(stress_buffer, unprovisioned))
//! surplus           = max(0, stable_assets − coverage_required)
//! free_capital      = surplus
//! liquid_budget     = max(0, brs_balance − provisions)
//! net_assets        = max(0, stable_assets − provisions)
//! nav_per_share     = floor(net_assets × NAV_SCALE / shares_outstanding)
//! NAV_SCALE = 10^9 (spec §8)
//! ```

use anchor_lang::prelude::*;

use crate::{
    constants::{BPS_DENOMINATOR, NAV_SCALE},
    math::{mul_div, Rounding},
};

/// `max(ceil(c × remaining_cover_total / 10_000), provisions +
/// min(stress_buffer, unprovisioned))` (spec §4; ADR 0016, ADR 0022). The
/// ratio term is rounded up, in the reserve's favour. The second term keeps
/// filed claims fully covered when `c < 1`, plus the claims that could be
/// filed next (`stress_buffer`, an admin-set amount in BRS units), never more
/// than the book could still claim (`unprovisioned`). It saturates
/// ([`stress_term`]); only the ratio term can fail, and only for `c > 1`.
pub fn coverage_required(
    remaining_cover_total: u64,
    coverage_ratio_bps: u16,
    provisions: u64,
    stress_buffer: u64,
) -> Result<u64> {
    let by_ratio = mul_div(
        remaining_cover_total,
        coverage_ratio_bps as u64,
        BPS_DENOMINATOR as u64,
        Rounding::Up,
    )?;
    Ok(by_ratio.max(stress_term(
        remaining_cover_total,
        provisions,
        stress_buffer,
    )))
}

/// `provisions + min(stress_buffer, max(0, remaining_cover_total −
/// provisions))`, saturating (ADR 0022). While invariant 2 holds
/// (`provisions ≤ remaining_cover_total`) it never exceeds
/// `remaining_cover_total`, so the saturation never binds.
pub fn stress_term(remaining_cover_total: u64, provisions: u64, stress_buffer: u64) -> u64 {
    let unprovisioned = remaining_cover_total.saturating_sub(provisions);
    provisions.saturating_add(stress_buffer.min(unprovisioned))
}

/// [`coverage_required`] for the claim-payment path, which never fails on it
/// (ADR 0022 decision 3): an error saturates to `u64::MAX`. `validate_config`
/// keeps `c ≤ 1.0`, where the ratio term always fits, so this is defence in
/// depth for a cached value.
pub fn coverage_required_saturating(
    remaining_cover_total: u64,
    coverage_ratio_bps: u16,
    provisions: u64,
    stress_buffer: u64,
) -> u64 {
    coverage_required(
        remaining_cover_total,
        coverage_ratio_bps,
        provisions,
        stress_buffer,
    )
    .unwrap_or(u64::MAX)
}

/// Capital above required coverage, saturating at 0.
pub fn surplus(stable_assets: u64, coverage_required: u64) -> u64 {
    stable_assets.saturating_sub(coverage_required)
}

/// Liquid BRS a redemption fill may use: `max(0, brs_balance − provisions)`.
/// Filed claims come first.
pub fn liquid_budget(brs_balance: u64, provisions: u64) -> u64 {
    brs_balance.saturating_sub(provisions)
}

/// `max(0, stable_assets − provisions)`.
pub fn net_assets(stable_assets: u64, provisions: u64) -> u64 {
    stable_assets.saturating_sub(provisions)
}

/// `floor(net_assets × NAV_SCALE / shares_outstanding)`. Pending deposits and
/// redemptions are excluded by the caller's inputs.
///
/// `shares_outstanding == 0` is unreachable on-chain: `init_reserve` books
/// `LOCKED_MIN_SHARES` that no instruction moves, so `shares_outstanding >=
/// LOCKED_MIN_SHARES` holds (ADR 0038 d1), and the published value
/// ([`crate::pricing::published_nav`]) refuses it. The `0` here only keeps
/// this pure function equal to the client's `navPerShare` mirror (vectors).
pub fn nav_per_share(net_assets: u64, shares_outstanding: u64) -> Result<u64> {
    if shares_outstanding == 0 {
        return Ok(0);
    }
    mul_div(net_assets, NAV_SCALE, shares_outstanding, Rounding::Down)
}

/// An underwater reserve (ADR 0022, ADR 0029): shares are outstanding and
/// NAV per share is below the smallest published unit, `net_assets ×
/// NAV_SCALE < shares_outstanding` (`nav_per_share` would floor to 0). The
/// references refuse to price at a zero NAV (the SF vault's `nav > 0`,
/// OnRe's `price > 0`); net assets of exactly 0 are the extreme case.
pub fn is_underwater(net_assets: u64, shares_outstanding: u64) -> bool {
    shares_outstanding > 0
        && (net_assets as u128) * (NAV_SCALE as u128) < shares_outstanding as u128
}

/// Everything §4 derives from one snapshot of state and config.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverageInputs {
    pub brs_balance: u64,
    pub remaining_cover_total: u64,
    pub coverage_ratio_bps: u16,
    pub provisions: u64,
    /// `Caps.stress_buffer` (ADR 0022).
    pub stress_buffer: u64,
}

/// The §4 quantities for one snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub stable_assets: u64,
    pub coverage_required: u64,
    pub surplus: u64,
    pub free_capital: u64,
    pub liquid_budget: u64,
    pub net_assets: u64,
}

impl Coverage {
    pub fn compute(i: &CoverageInputs) -> Result<Self> {
        let stable_assets = i.brs_balance;
        let coverage_required = coverage_required(
            i.remaining_cover_total,
            i.coverage_ratio_bps,
            i.provisions,
            i.stress_buffer,
        )?;
        let surplus = surplus(stable_assets, coverage_required);
        Ok(Self {
            stable_assets,
            coverage_required,
            surplus,
            free_capital: surplus,
            liquid_budget: liquid_budget(i.brs_balance, i.provisions),
            net_assets: net_assets(stable_assets, i.provisions),
        })
    }

    /// `true` when the reserve is under-covered (spec §6).
    pub fn under_covered(&self) -> bool {
        self.stable_assets < self.coverage_required
    }

    /// The `mode` this snapshot calls for (spec §6).
    pub fn mode(&self) -> u8 {
        if self.under_covered() {
            crate::constants::MODE_UNDER_COVERED
        } else {
            crate::constants::MODE_NORMAL
        }
    }

    /// `coverage_required − stable_assets`, saturating at 0 (`ModeChanged`).
    pub fn deficit(&self) -> u64 {
        self.coverage_required.saturating_sub(self.stable_assets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::MIN_COVERAGE_RATIO_BPS;
    use proptest::prelude::*;

    fn cfg() -> ProptestConfig {
        ProptestConfig {
            cases: 256,
            failure_persistence: None,
            ..ProptestConfig::default()
        }
    }

    // -- point tests ------------------------------------------------------

    #[test]
    fn scales_are_pinned() {
        // Spec §8 (decided 2026-10-06).
        assert_eq!(NAV_SCALE, 1_000_000_000);
    }

    #[test]
    fn coverage_required_rounds_up() {
        assert_eq!(coverage_required(1, 10_000, 0, 0).unwrap(), 1);
        // 1 × 1.5 = 1.5 → 2.
        assert_eq!(coverage_required(1, 15_000, 0, 0).unwrap(), 2);
        // 3 × 0.3333 = 0.9999 → 1.
        assert_eq!(coverage_required(3, 3_333, 0, 0).unwrap(), 1);
        assert_eq!(coverage_required(0, 15_000, 0, 0).unwrap(), 0);
        assert_eq!(coverage_required(u64::MAX, 10_000, 0, 0).unwrap(), u64::MAX);
        assert!(coverage_required(u64::MAX, 10_001, 0, 0).is_err());
        // c = 0.10 (the floor): 11 × 0.1 = 1.1 → 2.
        assert_eq!(
            coverage_required(11, MIN_COVERAGE_RATIO_BPS, 0, 0).unwrap(),
            2
        );
    }

    #[test]
    fn coverage_required_is_never_below_provisions() {
        // ADR 0016. c = 0.10 on 100,000 of cover is 10,000.
        assert_eq!(coverage_required(100_000, 1_000, 4_000, 0).unwrap(), 10_000);
        // Provisions above the ratio term bind.
        assert_eq!(
            coverage_required(100_000, 1_000, 25_000, 0).unwrap(),
            25_000
        );
        assert_eq!(coverage_required(0, 1_000, 7, 0).unwrap(), 7);
        // At c ≥ 1, provisions ≤ remaining_cover_total never bind.
        assert_eq!(
            coverage_required(100_000, 10_000, 100_000, 0).unwrap(),
            100_000
        );
        assert_eq!(
            coverage_required(100_000, 15_000, 100_000, 0).unwrap(),
            150_000
        );
    }

    #[test]
    fn the_stress_buffer_covers_the_next_claims() {
        // ADR 0022. c = 0.10 on 100,000 of cover is 10,000; provisions 4,000
        // plus a 19,000 buffer bind instead.
        assert_eq!(
            coverage_required(100_000, 1_000, 4_000, 19_000).unwrap(),
            23_000
        );
        // The buffer never asks for more than the book could still claim:
        // 4,000 filed + min(19,000, 6,000 unprovisioned) = 10,000 = the cover.
        assert_eq!(
            coverage_required(10_000, 1_000, 4_000, 19_000).unwrap(),
            10_000
        );
        // The ratio term still binds on a large book.
        assert_eq!(
            coverage_required(1_000_000, 1_000, 4_000, 19_000).unwrap(),
            100_000
        );
        // Zero buffer is ADR 0016's formula.
        assert_eq!(coverage_required(100_000, 1_000, 4_000, 0).unwrap(), 10_000);
        // Empty book: nothing to cover, whatever the buffer.
        assert_eq!(coverage_required(0, 1_000, 0, 19_000).unwrap(), 0);
    }

    #[test]
    fn underwater_is_a_nav_below_the_smallest_unit() {
        assert!(!is_underwater(0, 0), "an empty reserve");
        assert!(is_underwater(0, 1));
        // 1 BRS unit behind 10⁹ shares is NAV 10⁻⁹: the smallest unit.
        assert!(!is_underwater(1, 1_000_000_000));
        assert!(is_underwater(1, 1_000_000_001));
        assert!(!is_underwater(u64::MAX, u64::MAX));
    }

    #[test]
    fn the_stress_term_saturates() {
        assert_eq!(stress_term(u64::MAX, 0, u64::MAX), u64::MAX);
        assert_eq!(stress_term(u64::MAX, u64::MAX - 1, u64::MAX), u64::MAX);
        // Provisions above the cover (a broken invariant 2): no buffer on top,
        // and no wrap.
        assert_eq!(stress_term(5, 9, u64::MAX), 9);
        assert_eq!(
            coverage_required(u64::MAX, 10_000, 1, u64::MAX).unwrap(),
            u64::MAX
        );
        // The claim path never fails on the recompute.
        assert_eq!(
            coverage_required_saturating(u64::MAX, 10_001, 0, 0),
            u64::MAX
        );
        assert_eq!(
            coverage_required_saturating(100_000, 1_000, 4_000, 19_000),
            23_000
        );
    }

    #[test]
    fn compute_below_one_with_provisions_binding() {
        let i = CoverageInputs {
            brs_balance: 30_000,
            remaining_cover_total: 100_000,
            coverage_ratio_bps: 1_000,
            provisions: 2_000,
            stress_buffer: 0,
        };
        let s = Coverage::compute(&i).unwrap();
        assert_eq!(s.coverage_required, 10_000);
        assert_eq!(s.surplus, 20_000);
        assert_eq!(s.free_capital, 20_000);
        // BRS only: liquid_budget ≥ free_capital (fulfil_redeems relies on it).
        assert_eq!(s.liquid_budget, 28_000);

        let s = Coverage::compute(&CoverageInputs {
            provisions: 18_000,
            ..i
        })
        .unwrap();
        assert_eq!(s.coverage_required, 18_000);
        assert_eq!(s.surplus, 12_000);
        assert_eq!(s.liquid_budget, 12_000);
        assert!(!s.under_covered());

        let s = Coverage::compute(&CoverageInputs {
            provisions: 31_000,
            ..i
        })
        .unwrap();
        assert!(s.under_covered());
        assert_eq!(s.deficit(), 1_000);
    }

    #[test]
    fn mode_and_deficit() {
        use crate::constants::{MODE_NORMAL, MODE_UNDER_COVERED};
        let s = |stable_assets, coverage_required| Coverage {
            stable_assets,
            coverage_required,
            ..Default::default()
        };
        assert_eq!((s(10, 10).mode(), s(10, 10).deficit()), (MODE_NORMAL, 0));
        assert_eq!((s(11, 10).mode(), s(11, 10).deficit()), (MODE_NORMAL, 0));
        assert_eq!(
            (s(9, 10).mode(), s(9, 10).deficit()),
            (MODE_UNDER_COVERED, 1)
        );
    }

    #[test]
    fn surplus_free_capital_and_net_assets_saturate() {
        assert_eq!(surplus(10, 4), 6);
        assert_eq!(surplus(4, 10), 0);
        assert_eq!(net_assets(10, 3), 7);
        assert_eq!(net_assets(3, 10), 0);
        assert_eq!(liquid_budget(10, 3), 7);
        assert_eq!(liquid_budget(3, 10), 0);
    }

    #[test]
    fn nav_per_share_floors() {
        // 10 / 3 at NAV_SCALE = 3.333333333… → 3_333_333_333.
        assert_eq!(nav_per_share(10, 3).unwrap(), 3_333_333_333);
        // One share per BRS base unit is NAV 1.0.
        assert_eq!(nav_per_share(5_000_000, 5_000_000).unwrap(), NAV_SCALE);
        assert_eq!(nav_per_share(0, 3).unwrap(), 0);
        assert_eq!(nav_per_share(10, 0).unwrap(), 0);
        assert!(nav_per_share(u64::MAX, 1).is_err());
    }

    #[test]
    fn compute_matches_the_formulas() {
        let i = CoverageInputs {
            brs_balance: 100_200,
            remaining_cover_total: 80_000,
            coverage_ratio_bps: 10_000,
            provisions: 2_000,
            stress_buffer: 0,
        };
        let s = Coverage::compute(&i).unwrap();
        assert_eq!(s.stable_assets, 100_200);
        assert_eq!(s.coverage_required, 80_000);
        assert_eq!(s.surplus, 20_200);
        assert_eq!(s.free_capital, 20_200);
        assert_eq!(s.liquid_budget, 98_200);
        assert_eq!(s.net_assets, 98_200);
        assert!(!s.under_covered());

        let under = Coverage::compute(&CoverageInputs {
            remaining_cover_total: 200_000,
            ..i
        })
        .unwrap();
        assert!(under.under_covered());
        assert_eq!(under.surplus, 0);
        assert_eq!(under.free_capital, 0);
    }

    #[test]
    fn compute_saturates_never_wraps() {
        let i = CoverageInputs {
            brs_balance: u64::MAX,
            remaining_cover_total: u64::MAX,
            coverage_ratio_bps: 10_000,
            provisions: u64::MAX,
            stress_buffer: 0,
        };
        let s = Coverage::compute(&i).unwrap();
        assert_eq!(s.stable_assets, u64::MAX);
        assert_eq!(s.surplus, 0);
        assert_eq!(s.net_assets, 0);
        assert!(Coverage::compute(&CoverageInputs {
            coverage_ratio_bps: 10_001,
            ..i
        })
        .is_err());
    }

    // -- property tests ---------------------------------------------------

    fn inputs() -> impl Strategy<Value = CoverageInputs> {
        (
            0u64..=1u64 << 50,
            0u64..=1u64 << 50,
            MIN_COVERAGE_RATIO_BPS..=20_000,
            0u64..=1u64 << 50,
            prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)],
        )
            .prop_map(|(brs, cover, c, prov, stress)| CoverageInputs {
                brs_balance: brs,
                remaining_cover_total: cover,
                coverage_ratio_bps: c,
                provisions: prov,
                stress_buffer: stress,
            })
    }

    /// Independent oracle for `coverage_required`, in `u128` (ADR 0022).
    fn oracle_coverage(i: &CoverageInputs) -> u128 {
        let unprovisioned = (i.remaining_cover_total as u128).saturating_sub(i.provisions as u128);
        let stress = i.provisions as u128 + (i.stress_buffer as u128).min(unprovisioned);
        (i.remaining_cover_total as u128 * i.coverage_ratio_bps as u128)
            .div_ceil(10_000)
            .max(stress)
    }

    /// Independent oracle for `surplus`, in `u128`.
    fn oracle_surplus(i: &CoverageInputs) -> u64 {
        (i.brs_balance as u128).saturating_sub(oracle_coverage(i)) as u64
    }

    proptest! {
        #![proptest_config(cfg())]

        /// BRS only: `free_capital == surplus` and the liquid budget is
        /// never below it (`fulfil_redeems` relies on it).
        #[test]
        fn free_capital_is_surplus(i in inputs()) {
            let s = Coverage::compute(&i).unwrap();
            prop_assert_eq!(s.coverage_required as u128, oracle_coverage(&i));
            prop_assert!(s.coverage_required >= i.provisions);
            prop_assert!(
                s.coverage_required
                    >= coverage_required(i.remaining_cover_total, i.coverage_ratio_bps, i.provisions, 0).unwrap(),
                "the buffer never lowers coverage"
            );
            prop_assert_eq!(s.surplus, oracle_surplus(&i));
            prop_assert_eq!(s.free_capital, s.surplus);
            prop_assert_eq!(s.liquid_budget, i.brs_balance.saturating_sub(i.provisions));
            prop_assert!(s.liquid_budget >= s.free_capital);
        }

        /// Invariant 7, generalised to any `c` (ADR 0016): a claim payment of
        /// `a` lowers `brs_balance` and `remaining_cover_total` by `a` and
        /// releases its provision (here equal to `a`). While the ratio term
        /// binds before and after, the
        /// surplus changes by `(c − 1)·a` (± 1 base unit of rounding): it
        /// grows for `c > 1`, is unchanged at `c = 1`, and shrinks for
        /// `c < 1`. When the provisions term binds, coverage never falls
        /// below the provisions still open.
        #[test]
        fn claim_payment_moves_surplus_by_c_minus_one(
            brs in 0u64..=1u64 << 50,
            cover in 1u64..=1u64 << 50,
            c in MIN_COVERAGE_RATIO_BPS..=20_000,
            other_prov_frac in 0u64..=100,
            a_frac in 1u64..=100,
        ) {
            let a = (brs.min(cover) * a_frac / 100).max(1).min(brs.min(cover));
            prop_assume!(a > 0);
            let other = (cover - a) * other_prov_frac / 100;
            let before_i = CoverageInputs {
                brs_balance: brs,
                remaining_cover_total: cover,
                coverage_ratio_bps: c,
                provisions: other + a,
                stress_buffer: 0,
            };
            let after_i = CoverageInputs {
                brs_balance: brs - a,
                remaining_cover_total: cover - a,
                provisions: other,
                ..before_i
            };
            let before = Coverage::compute(&before_i).unwrap();
            let after = Coverage::compute(&after_i).unwrap();
            prop_assert!(after.coverage_required >= after_i.provisions);
            let ratio = |cv: u64| (cv as u128 * c as u128).div_ceil(10_000);
            let ratio_binds = ratio(cover) >= before_i.provisions as u128
                && ratio(cover - a) >= after_i.provisions as u128;
            let stable_ok = before.stable_assets >= before.coverage_required
                && after.stable_assets >= after.coverage_required;
            if ratio_binds && stable_ok {
                let delta = after.surplus as i128 - before.surplus as i128;
                let expected = (c as i128 - 10_000) * a as i128 / 10_000;
                prop_assert!((delta - expected).abs() <= 1, "delta {} expected {}", delta, expected);
                if c == 10_000 {
                    prop_assert_eq!(delta, 0);
                }
            }
        }
    }
}
