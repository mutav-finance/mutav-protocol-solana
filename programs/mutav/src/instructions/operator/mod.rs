//! Operator instructions (spec §5.2–§5.4, §5.3a), signed by the mutav-app KMS key.
//! Every one checks `ReserveConfig::is_operator`, so a revoked operator
//! (`revoke_operator`) is refused until a new operator accepts its role
//! (`propose_role` / `accept_role`, ADR 0020). The exceptions sit with
//! `adjust_cover`: `finalize_cover_adjustment` is permissionless and
//! `cancel_cover_adjustment` also takes the pauser or a guardian (ADR 0032).

pub mod adjust_cover;
pub mod amend_refs;
pub mod close_guarantee;
pub mod contribute_fees;
pub mod file_claim;
pub mod open_agency_book;
pub mod pay_claim;
pub mod record_late_settlement;
pub mod record_liability_end;
pub mod register_guarantee;
pub mod settle_payout;
pub mod sweep_income;

pub use adjust_cover::*;
pub use amend_refs::*;
pub use close_guarantee::*;
pub use contribute_fees::*;
pub use file_claim::*;
pub use open_agency_book::*;
pub use pay_claim::*;
pub use record_late_settlement::*;
pub use record_liability_end::*;
pub use register_guarantee::*;
pub use settle_payout::*;
pub use sweep_income::*;

use anchor_lang::prelude::*;

use crate::{
    coverage::{Coverage, CoverageInputs},
    events::GuaranteeState,
    hashing::{state_hash, GUARANTEE_RECORD_LEN},
    state::{AgencyBook, Guarantee, ProtocolConfig, ReserveConfig, VaultState},
};

/// The `GuaranteeState` event of `g` after a mutation (plan §3): the record
/// after the discriminator and its `state_hash`.
pub(crate) fn guarantee_state(
    reserve: Pubkey,
    agency_key: [u8; 16],
    agency_seq: u32,
    g: &Guarantee,
    book: &AgencyBook,
    mutation_seq: u64,
) -> Result<GuaranteeState> {
    let mut record = [0u8; GUARANTEE_RECORD_LEN];
    g.serialize(&mut record.as_mut_slice())?;
    Ok(GuaranteeState {
        reserve,
        event_seq: 0,
        agency_key,
        agency_seq,
        record,
        state_hash: state_hash(&reserve, &agency_key, agency_seq, &record),
        mutation_seq,
        remaining_cover_sum: book.remaining_cover_sum,
        provisions_sum: book.provisions_sum,
        guarantee_count: book.guarantee_count,
    })
}

/// The spec §4 quantities for the current state: the settlement balance
/// plus the asset slots' cached totals, which count `0` once stale
/// (ADR 0041 d6, d8). No settlement floor: only `fulfil_redeems` applies it.
pub(crate) fn coverage_snapshot(
    reserve_config: &ReserveConfig,
    protocol: &ProtocolConfig,
    state: &VaultState,
) -> Result<Coverage> {
    let now = Clock::get()?.unix_timestamp;
    let (held_par, held_haircut) = state.held(now, reserve_config.max_value_age_secs);
    Coverage::compute(&CoverageInputs {
        brs_balance: state.brs_balance,
        held_par,
        held_haircut,
        settlement_floor: 0,
        remaining_cover_total: state.remaining_cover_total,
        coverage_ratio_bps: reserve_config.c_eff(protocol),
        provisions: state.provisions,
        stress_buffer: reserve_config.caps.stress_buffer,
    })
}
