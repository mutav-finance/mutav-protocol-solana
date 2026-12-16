//! `ReserveConfig` (ADR 0033): one per reserve segment. Replaces the pilot
//! `VaultConfig`; the roles, fee take and pause moved to `ProtocolConfig`.

use anchor_lang::prelude::*;

use crate::{
    constants::{
        field, BPS_DENOMINATOR, PROGRAM_LAYOUT_VERSION, RESERVE_CONFIG_SIZE, RESERVE_SANDBOX,
    },
    events::ConfigChanges,
    state::{Caps, CapsInput, ProtocolConfig},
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
    // The count and bitmap of enabled asset slots, of any kind (ADR 0041):
    // bit k is slot k + 1; slot 0 is the settlement asset `reserve_mint`.
    // Both are 0 in this binary. (`//`, not `///`: the IDL must not move.)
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
    /// `pending_payments_at` + 72 h: activation after it is refused and a
    /// new proposal may replace the pending key. `0` = none.
    pub pending_payments_expires_at: i64,
    pub pending_treasury_expires_at: i64,
    /// The settlement floor, stored as its complement (ADR 0041 d5): the
    /// most of total assets at par that may sit outside the settlement
    /// asset. `0` = everything in the settlement asset. Carved from
    /// `_reserved`.
    pub max_held_bps: u16,
    /// A cached slot total older than this counts `0` (ADR 0041 d8). `0` =
    /// it never counts. Carved from `_reserved`.
    pub max_value_age_secs: u32,
    /// Zeroed. Never read or written by logic. Planned: phase-2
    /// `ExitParams` 275, the backstop amount and commitment 40, ADR 0034 d2
    /// per-reserve pause 33. (The d4 new-cover budget lives in `Caps`.)
    pub _reserved: [u8; 490],
}

const _: () = assert!(8 + ReserveConfig::INIT_SPACE == RESERVE_CONFIG_SIZE);

impl ReserveConfig {
    /// Version guard (spec §14.2 R1b): a known version and no unknown
    /// `status_flags` bit.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.status_flags & !RESERVE_SANDBOX == 0
    }

    /// `true` while the reserve is in its sandbox (ADR 0033 §7).
    pub fn is_sandboxed(&self) -> bool {
        self.status_flags & RESERVE_SANDBOX != 0
    }

    /// `true` only for the current, non-revoked operator.
    pub fn is_operator(&self, key: &Pubkey) -> bool {
        self.operator != Pubkey::default() && *key == self.operator
    }

    /// `true` when `mint` belongs to this reserve and can never leave as a
    /// "foreign" token: the settlement mint, the share mint, and the mint of
    /// every asset slot (ADR 0041). This binary cannot read a slot's mint, so
    /// while any slot exists every mint counts: fail closed.
    pub fn is_reserve_asset_mint(&self, mint: &Pubkey) -> bool {
        // Returning foreign tokens while a slot exists is left to ADR 0042: it
        // replaces the slot clause with "the mint of a slot whose bit is set"
        // (inputs disabled or impaired included) and never just deletes it.
        self.adapter_count != 0
            || self.adapter_bitmap != 0
            || *mint == self.reserve_mint
            || *mint == self.share_mint
    }

    /// The floor's first term as a share of total assets at par
    /// (ADR 0041 d5): `10_000 − max_held_bps`.
    pub fn min_settlement_bps(&self) -> u16 {
        BPS_DENOMINATOR.saturating_sub(self.max_held_bps)
    }

    /// The effective coverage ratio (ADR 0033 §5): the reserve's own, never
    /// below the protocol floor.
    pub fn c_eff(&self, p: &ProtocolConfig) -> u16 {
        self.coverage_ratio_bps.max(p.min_coverage_ratio_bps)
    }

    /// The effective cover adjustment cap (ADR 0033 §5): the reserve's own,
    /// never above the protocol ceiling.
    pub fn cap_eff(&self, p: &ProtocolConfig) -> u16 {
        self.caps
            .max_cover_adjust_bps
            .min(p.max_cover_adjust_bps_ceiling)
    }

    /// Writes `caps` in place, field by field, recording changes.
    pub fn apply_caps(&mut self, a: &CapsInput, ch: &mut ConfigChanges) {
        let c = &mut self.caps;
        ch.set(field::CAPS_MAX_TVL, &mut c.max_tvl, a.max_tvl);
        ch.set(
            field::CAPS_MAX_COVER_PER_GUARANTEE,
            &mut c.max_cover_per_guarantee,
            a.max_cover_per_guarantee,
        );
        ch.set(
            field::CAPS_MAX_CLAIM_PER_CALL,
            &mut c.max_claim_per_call,
            a.max_claim_per_call,
        );
        ch.set(
            field::CAPS_MAX_CLAIM_PER_PERIOD,
            &mut c.max_claim_per_period,
            a.max_claim_per_period,
        );
        ch.set(field::CAPS_MIN_REQUEST, &mut c.min_request, a.min_request);
        ch.set(field::CAPS_MAX_REQUEST, &mut c.max_request, a.max_request);
        ch.set(
            field::MAX_NAV_MOVE_BPS,
            &mut c.max_nav_move_bps,
            a.max_nav_move_bps,
        );
        ch.set(
            field::CAPS_STRESS_BUFFER,
            &mut c.stress_buffer,
            a.stress_buffer,
        );
        ch.set(
            field::CAPS_MAX_QUEUE_WAIT_SECS,
            &mut c.max_queue_wait_secs,
            a.max_queue_wait_secs,
        );
        ch.set(
            field::CAPS_MAX_REINSTATE_AGE,
            &mut c.max_reinstate_age,
            a.max_reinstate_age,
        );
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

    fn zeroed() -> ReserveConfig {
        ReserveConfig::deserialize(&mut &[0u8; 2048][..]).unwrap()
    }

    #[test]
    fn revoked_operator_is_nobody() {
        let mut c = zeroed();
        assert!(!c.is_operator(&Pubkey::default()));
        let op = Pubkey::new_unique();
        c.operator = op;
        assert!(c.is_operator(&op));
        assert!(!c.is_operator(&Pubkey::new_unique()));
    }

    #[test]
    fn a_reserve_asset_mint_is_never_foreign() {
        let mut c = zeroed();
        (c.reserve_mint, c.share_mint) = (Pubkey::new_unique(), Pubkey::new_unique());
        let other = Pubkey::new_unique();
        // No slot: only the settlement and share mints.
        assert!(c.is_reserve_asset_mint(&c.reserve_mint));
        assert!(c.is_reserve_asset_mint(&c.share_mint));
        assert!(!c.is_reserve_asset_mint(&other));
        // Any slot, by count or by any bitmap bit: every mint.
        c.adapter_count = 1;
        assert!(c.is_reserve_asset_mint(&other));
        c.adapter_count = 0;
        for k in 0..8 {
            c.adapter_bitmap = 1 << k;
            assert!(c.is_reserve_asset_mint(&other), "bit {k}");
        }
    }

    #[test]
    fn apply_never_touches_padding() {
        let mut c = zeroed();
        c.caps._reserved = [7; 14];
        c._reserved = [9; 490];
        c.pending_operator = Pubkey::new_unique();
        let carved = c.pending_operator;
        let mut ch = ConfigChanges::default();
        c.apply_caps(
            &CapsInput {
                max_tvl: 1,
                max_nav_move_bps: 2,
                ..Default::default()
            },
            &mut ch,
        );
        assert_eq!(c.caps._reserved, [7; 14]);
        assert_eq!(c._reserved, [9; 490]);
        assert_eq!(c.pending_operator, carved);
        assert_eq!(ch.0.len(), 2);
    }

    #[test]
    fn a_zeroed_floor_keeps_everything_in_the_settlement_asset() {
        let mut c = zeroed();
        assert_eq!(c.min_settlement_bps(), 10_000);
        c.max_held_bps = 2_500;
        assert_eq!(c.min_settlement_bps(), 7_500);
        c.max_held_bps = u16::MAX;
        assert_eq!(c.min_settlement_bps(), 0);
    }

    #[test]
    fn effective_values_respect_the_protocol_bounds() {
        let mut r = zeroed();
        let mut p = ProtocolConfig::deserialize(&mut &[0u8; 1024][..]).unwrap();
        p.min_coverage_ratio_bps = 2_000;
        p.max_cover_adjust_bps_ceiling = 1_000;
        r.coverage_ratio_bps = 1_500;
        r.caps.max_cover_adjust_bps = 3_000;
        assert_eq!((r.c_eff(&p), r.cap_eff(&p)), (2_000, 1_000));
        r.coverage_ratio_bps = 2_500;
        r.caps.max_cover_adjust_bps = 500;
        assert_eq!((r.c_eff(&p), r.cap_eff(&p)), (2_500, 500));
    }
}
