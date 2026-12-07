//! Operator instructions (spec §5.2–§5.4, §5.3a), signed by the mutav-app KMS key.
//! Every one checks `ReserveConfig::is_operator`, so a revoked operator
//! (`revoke_operator`) is refused until a new operator accepts its role
//! (`propose_role` / `accept_role`, ADR 0020). The exceptions sit with
//! `adjust_cover`: `finalize_cover_adjustment` is permissionless and
//! `cancel_cover_adjustment` also takes the pauser or a guardian (ADR 0032).

pub mod adjust_cover;
pub mod close_guarantee;
pub mod contribute_fees;
pub mod file_claim;
pub mod open_agency_book;
pub mod pay_claim;
pub mod register_guarantee;
pub mod settle_payout;
pub mod sweep_income;

pub use adjust_cover::*;
pub use close_guarantee::*;
pub use contribute_fees::*;
pub use file_claim::*;
pub use open_agency_book::*;
pub use pay_claim::*;
pub use register_guarantee::*;
pub use settle_payout::*;
pub use sweep_income::*;

use anchor_lang::prelude::*;

use crate::{
    coverage::{Coverage, CoverageInputs},
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

/// The spec §4 quantities for the current state.
pub(crate) fn coverage_snapshot(
    reserve_config: &ReserveConfig,
    protocol: &ProtocolConfig,
    state: &VaultState,
) -> Result<Coverage> {
    Coverage::compute(&CoverageInputs {
        brs_balance: state.brs_balance,
        remaining_cover_total: state.remaining_cover_total,
        coverage_ratio_bps: reserve_config.c_eff(protocol),
        provisions: state.provisions,
        stress_buffer: reserve_config.caps.stress_buffer,
    })
}
