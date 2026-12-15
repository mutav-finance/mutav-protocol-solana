//! `Caps`, nested in `ReserveConfig` (spec §8), and its instruction input.

use anchor_lang::prelude::*;

/// Caps (spec §8). All values in BRS base units unless noted.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, InitSpace, PartialEq, Eq, Debug)]
pub struct Caps {
    pub max_tvl: u64,
    pub max_cover_per_guarantee: u64,
    pub max_claim_per_call: u64,
    /// The most `pay_claim` may pay in any `CLAIM_WINDOW_DAYS` (31) UTC days
    /// without the protocol admin's approval (ADR 0019); an approved payment
    /// may exceed it after the config delay (ADR 0039).
    pub max_claim_per_period: u64,
    pub min_request: u64,
    pub max_request: u64,
    /// The NAV-move guard (spec §7): a NAV-per-share move of more than this,
    /// in bps, between two `refresh`es halts fulfilment.
    pub max_nav_move_bps: u16,
    // -- ADR 0019 carves, set by `initialize` and `set_config` (ADR 0026).
    // `stress_buffer` is read by the coverage gate (`coverage_required`); no
    // instruction reads `max_queue_wait_secs` or `max_reinstate_age` yet.
    // Zero is the pilot behaviour. --
    /// R$ amount of claims that could be filed next, for the stress term of
    /// `coverage_required`. `0` = no stress term.
    pub stress_buffer: u64,
    /// After this wait anyone may fill the head redemption under the same
    /// rules (exit fallback). `0` = off.
    pub max_queue_wait_secs: i64,
    /// How long after closing a guarantee may be reinstated. `0` = never.
    pub max_reinstate_age: i64,
    /// The most one `adjust_cover` may raise each leg, in bps: the higher of
    /// the IGP-M and IPCA 12-month variation, posted by the protocol admin
    /// (ADR 0032).
    /// `0` = adjustments off. Carved from the front of `_reserved`.
    pub max_cover_adjust_bps: u16,
    /// New cover per `CLAIM_WINDOW_DAYS` (ADR 0038 d2, PC-43): `register_guarantee`
    /// and `finalize_cover_adjustment` refuse beyond it. `0` = off.
    pub max_new_cover_per_period: u64,
    /// Open claim provisions (ADR 0038 d5): `file_claim` refuses beyond it;
    /// never gates `pay_claim`. `0` = off.
    pub max_open_provisions: u64,
    /// Zeroed. Later caps are carved here.
    pub _reserved: [u8; 14],
}

// ---------------------------------------------------------------------------
// Instruction arguments. Same fields as the nested structs, without
// `_reserved`, so an instruction can never write padding (spec §14.2 R4, R6).
// ---------------------------------------------------------------------------

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CapsInput {
    pub max_tvl: u64,
    pub max_cover_per_guarantee: u64,
    pub max_claim_per_call: u64,
    pub max_claim_per_period: u64,
    pub min_request: u64,
    pub max_request: u64,
    pub max_nav_move_bps: u16,
    pub stress_buffer: u64,
    pub max_queue_wait_secs: i64,
    pub max_reinstate_age: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_sizes() {
        assert_eq!(Caps::INIT_SPACE, 106);
    }
}
