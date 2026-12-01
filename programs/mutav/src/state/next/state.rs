//! `VaultState` of the layout pass (ADR 0033, ADR 0036): the pilot layout
//! with `reserve_config` after `mode` and the registry counters at the end.

use anchor_lang::prelude::*;

use crate::constants::{
    CLAIM_WINDOW_DAYS, MODE_NORMAL, MODE_UNDER_COVERED, PROGRAM_LAYOUT_VERSION, VAULT_STATE_SIZE,
};

/// Seeds: `["state", reserve_config]`. Created by `init_reserve`; written by
/// every state-changing instruction of its reserve.
#[account]
#[derive(InitSpace)]
pub struct VaultState {
    pub version: u8,
    pub bump: u8,
    /// `MODE_NORMAL` / `MODE_UNDER_COVERED`.
    pub mode: u8,
    /// The `ReserveConfig` this state belongs to.
    pub reserve_config: Pubkey,
    pub brs_balance: u64,
    pub remaining_cover_total: u64,
    pub coverage_required: u64,
    pub provisions: u64,
    pub shares_outstanding: u64,
    pub nav_per_share: u64,
    pub pending_deposits_total: u64,
    pub pending_redeem_shares: u64,
    pub claimable_assets_total: u64,
    /// Guarantees not `CLOSED`.
    pub active_guarantees: u32,
    pub next_deposit_seq: u64,
    pub deposit_head: u64,
    pub next_redeem_seq: u64,
    pub redeem_head: u64,
    pub fees_in_total: u64,
    pub fee_take_total: u64,
    pub claims_paid_total: u64,
    pub fulfil_halted: bool,
    pub last_refresh_ts: i64,
    pub last_refresh_slot: u64,
    pub income_total: u64,
    pub inflow_nav: u64,
    pub claim_day_buckets: [u64; CLAIM_WINDOW_DAYS],
    pub claim_day_anchor: i64,
    pub deposited_assets_total: u64,
    pub minted_shares_total: u64,
    pub redeemed_shares_total: u64,
    pub redeemed_assets_total: u64,
    /// `AgencyBook`s opened (ADR 0036): the number of books.
    pub books_opened: u32,
    /// Guarantees ever registered: `Σ book.next_agency_seq`.
    pub guarantees_created: u64,
    /// Fold of every reclaimed record's final hash (ADR 0036 §6).
    pub closed_history_root: [u8; 32],
    pub closed_history_count: u64,
    /// `+= 1` on every guarantee mutation; carried by `GuaranteeState`.
    pub mutation_seq: u64,
    /// Zeroed. Never read or written by logic. Planned: phase-2
    /// `InstantExitState` 88 and the buffer earmark 8, the notice counter 4,
    /// the ADR 0012 counters 16, the ADR 0034 d4 new-cover ring 256, the
    /// registry tree and root 64.
    pub _reserved: [u8; 564],
}

const _: () = assert!(8 + VaultState::INIT_SPACE == VAULT_STATE_SIZE);

impl VaultState {
    /// Version guard (spec §14.2 R1b): known version and `mode`.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && matches!(self.mode, MODE_NORMAL | MODE_UNDER_COVERED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_mode_fails_closed() {
        let mut s = VaultState::deserialize(&mut &[0u8; 2048][..]).unwrap();
        assert!(s.is_supported());
        s.mode = MODE_UNDER_COVERED;
        assert!(s.is_supported());
        s.mode = MODE_UNDER_COVERED + 1;
        assert!(!s.is_supported());
    }
}
