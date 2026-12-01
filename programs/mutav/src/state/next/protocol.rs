//! `ProtocolConfig` (ADR 0033): the protocol-wide singleton. Holds the roles,
//! the global pause, the fee take and the bounds every reserve is checked
//! against.

use anchor_lang::prelude::*;

use crate::constants::{PROGRAM_LAYOUT_VERSION, PROTOCOL_CONFIG_SIZE};

/// Seeds: `["protocol"]`. Created by `initialize_protocol`; never closed.
#[account]
#[derive(InitSpace)]
pub struct ProtocolConfig {
    pub version: u8,
    pub bump: u8,
    /// Global pause: `0` or `1` (a `u8`, not a `bool`, so the guard can
    /// refuse any other value).
    pub paused: u8,
    /// MUTAV's take from each guarantee fee, `<= MAX_FEE_TAKE_BPS`.
    pub fee_take_bps: u16,
    /// Floor of every reserve's coverage ratio, within
    /// `[MIN_COVERAGE_RATIO_BPS, MAX_COVERAGE_RATIO_BPS]` (ADR 0033 §5).
    pub min_coverage_ratio_bps: u16,
    /// Ceiling of every reserve's `caps.max_cover_adjust_bps`,
    /// `<= MAX_COVER_ADJUST_BPS`.
    pub max_cover_adjust_bps_ceiling: u16,
    /// Products created with version 1: the next product id is this + 1.
    pub product_count: u16,
    /// The next `reserve_index`.
    pub reserve_count: u32,
    /// Protocol admin: the Squads vault.
    pub admin: Pubkey,
    pub pauser: Pubkey,
    /// Pause-only guardian keys. `Pubkey::default()` = empty slot.
    pub guardians: [Pubkey; 3],
    /// Proposed admin. Default = none pending.
    pub pending_admin: Pubkey,
    /// When the proposed admin may accept: proposal + 24 h (ADR 0034 §7).
    pub pending_admin_ready_at: i64,
    /// `pending_admin_ready_at` + 72 h. `0` = nothing pending.
    pub pending_admin_expires_at: i64,
    pub pending_pauser: Pubkey,
    pub pending_pauser_expires_at: i64,
    /// Where reclaimed rent goes (ADR 0036 §6). Default = unset: reclaim
    /// refuses.
    pub rent_collector: Pubkey,
    /// Proposed `rent_collector` under the destination delay (ADR 0034 §7).
    pub pending_rent_collector: Pubkey,
    /// When the proposed `rent_collector` may be activated. `0` = none.
    pub pending_rent_collector_at: i64,
    /// Zeroed. Never read or written by logic. Planned: the program time
    /// lock (spec §12 Q15, 8 bytes).
    pub _reserved: [u8; 201],
}

const _: () = assert!(8 + ProtocolConfig::INIT_SPACE == PROTOCOL_CONFIG_SIZE);

impl ProtocolConfig {
    /// Version guard (spec §14.2 R1b): a known version and `paused` 0 or 1.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.paused <= 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_is_zero_or_one() {
        let mut p = ProtocolConfig::deserialize(&mut &[0u8; 1024][..]).unwrap();
        p.version = PROGRAM_LAYOUT_VERSION;
        assert!(p.is_supported());
        p.paused = 1;
        assert!(p.is_supported());
        p.paused = 2;
        assert!(!p.is_supported());
    }
}
