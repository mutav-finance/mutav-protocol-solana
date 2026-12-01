//! `ReserveConfig` (ADR 0033): one per reserve segment. Replaces the pilot
//! `VaultConfig`; the roles, fee take and pause moved to `ProtocolConfig`.

use anchor_lang::prelude::*;

use crate::{
    constants::{PROGRAM_LAYOUT_VERSION, RESERVE_CONFIG_SIZE, RESERVE_SANDBOX},
    state::Caps,
};

/// Seeds: `["segment", reserve_index u32 LE]`. Created by `init_reserve`;
/// never closed.
#[account]
#[derive(InitSpace)]
pub struct ReserveConfig {
    pub version: u8,
    pub bump: u8,
    /// Bump of the vault authority `["authority", reserve_config]`.
    pub authority_bump: u8,
    /// Bit 0 `RESERVE_SANDBOX`; every other bit is 0.
    pub status_flags: u8,
    /// Equals the seed.
    pub reserve_index: u32,
    /// The `ProtocolConfig` this reserve belongs to.
    pub protocol: Pubkey,
    /// Operator key. Default = revoked.
    pub operator: Pubkey,
    /// Written zero; read by no instruction (ADR 0033 §6 option (a)). Kept
    /// so a per-reserve admin is a carve-free upgrade.
    pub reserve_admin: Pubkey,
    /// Immutable.
    pub reserve_mint: Pubkey,
    /// Immutable.
    pub reserve_token_program: Pubkey,
    /// Immutable.
    pub reserve_decimals: u8,
    pub share_mint: Pubkey,
    /// `c`, `>= ProtocolConfig.min_coverage_ratio_bps`.
    pub coverage_ratio_bps: u16,
    pub payments_account: Pubkey,
    pub treasury_account: Pubkey,
    pub investor_allowlist_root: [u8; 32],
    pub caps: Caps,
    /// `SUPPORTED_FEATURES = 0`.
    pub feature_flags: u64,
    pub mutav_capital_wallet: Pubkey,
    pub adapter_count: u8,
    pub adapter_bitmap: u8,
    pub pending_operator: Pubkey,
    pub pending_operator_expires_at: i64,
    /// Bit 0 deposits, bit 1 redeems (read by nothing yet), bit 2
    /// `DISABLED_OP_RECLAIM`.
    pub disabled_ops: u8,
    pub kyc_attester: Pubkey,
    pub attestation_program: Pubkey,
    pub required_attestation_type: [u8; 32],
    pub attester_epoch: u32,
    /// Until when `caps.max_cover_adjust_bps` may be used (ADR 0032 C).
    pub max_cover_adjust_until: i64,
    /// ISO 3166-1 alpha-2, `A`–`Z`.
    pub jurisdiction: [u8; 2],
    /// Bit `product_id − 1` per eligible product.
    pub product_mask: u64,
    pub risk_band_min: u8,
    pub risk_band_max: u8,
    /// Must be zero: the agency proof is not built (plan D18).
    pub agency_root: [u8; 32],
    /// `0` = reclaim off (ADR 0036 §6).
    pub close_delay_secs: i64,
    pub settle_grace_secs: i64,
    /// Proposed payments account under the destination delay (ADR 0034 §7).
    pub pending_payments_account: Pubkey,
    /// When it may be activated. `0` = none.
    pub pending_payments_at: i64,
    pub pending_treasury_account: Pubkey,
    pub pending_treasury_at: i64,
    /// Zeroed. Never read or written by logic. Planned: phase-2
    /// `ExitParams` 275, the backstop amount and commitment 40, ADR 0034 d2
    /// per-reserve pause 33, ADR 0034 d4 new-cover budget 8.
    pub _reserved: [u8; 512],
}

const _: () = assert!(8 + ReserveConfig::INIT_SPACE == RESERVE_CONFIG_SIZE);

impl ReserveConfig {
    /// Version guard (spec §14.2 R1b): a known version and no unknown
    /// `status_flags` bit.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.status_flags & !RESERVE_SANDBOX == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_status_flags_fail_closed() {
        let mut r = ReserveConfig::deserialize(&mut &[0u8; 2048][..]).unwrap();
        assert!(r.is_supported());
        r.status_flags = RESERVE_SANDBOX;
        assert!(r.is_supported());
        for bit in 1..8 {
            r.status_flags = RESERVE_SANDBOX | 1 << bit;
            assert!(!r.is_supported(), "bit {bit}");
        }
    }
}
