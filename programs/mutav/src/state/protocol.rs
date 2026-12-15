//! `ProtocolConfig` (ADR 0033): the protocol-wide singleton. Holds the roles,
//! the global pause, the fee take and the bounds every reserve is checked
//! against.

use anchor_lang::prelude::*;

use crate::constants::{MIN_CONFIG_DELAY_SECS, PROGRAM_LAYOUT_VERSION, PROTOCOL_CONFIG_SIZE};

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
    /// Guardian keys (ADR 0020, ADR 0044). `Pubkey::default()` = empty slot.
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
    /// Protocol event sequence (ADR 0036 decision 14a): `+= 1` per event of
    /// this account, in emission order; each protocol event carries it.
    pub config_seq: u64,
    /// `pending_rent_collector_at` + 72 h (as `pending_admin_expires_at`).
    pub pending_rent_collector_expires_at: i64,
    /// Delay of a loosening config change (ADR 0038 d7, spec §12 Q15): at
    /// least `MIN_CONFIG_DELAY_SECS`; lowering it is itself a loosening.
    pub config_delay_secs: i64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 177],
    /// MUTAV's compliance account, a wallet: the only place
    /// `return_unsolicited` sends money (audit #5 R5T-2, design B). Default
    /// = unset: returns are refused. Appended after `_reserved` so the R9
    /// floor stays.
    pub compliance_account: Pubkey,
    /// Proposed `compliance_account` under the destination delay (ADR 0034
    /// §7, `DEST_COMPLIANCE`).
    pub pending_compliance_account: Pubkey,
    /// When the proposed `compliance_account` may be activated. `0` = none.
    pub pending_compliance_at: i64,
    /// `pending_compliance_at` + 72 h.
    pub pending_compliance_expires_at: i64,
}

const _: () = assert!(8 + ProtocolConfig::INIT_SPACE == PROTOCOL_CONFIG_SIZE);

impl ProtocolConfig {
    /// Version guard (spec §14.2 R1b): a known version and `paused` 0 or 1.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.paused <= 1
    }

    pub fn is_paused(&self) -> bool {
        self.paused != 0
    }

    /// How long a loosening waits (ADR 0038 d7): `config_delay_secs`, never
    /// below the program floor.
    pub fn config_delay(&self) -> i64 {
        self.config_delay_secs.max(MIN_CONFIG_DELAY_SECS)
    }

    /// `true` for the pauser or the admin.
    pub fn is_pauser_or_admin(&self, key: &Pubkey) -> bool {
        *key == self.pauser || *key == self.admin
    }

    /// `true` for a set guardian slot holding `key` (ADR 0020). The default
    /// key, which marks an empty slot, is never a guardian.
    pub fn is_guardian(&self, key: &Pubkey) -> bool {
        *key != Pubkey::default() && self.guardians.contains(key)
    }

    /// Who may `pause` and `revoke_operator`: the pauser, the admin or a
    /// guardian (ADR 0020, ADR 0044).
    pub fn can_pause(&self, key: &Pubkey) -> bool {
        self.is_pauser_or_admin(key) || self.is_guardian(key)
    }

    /// Who may veto (`cancel_cover_adjustment`) besides the operator: the
    /// set pauser or a guardian (ADR 0032 decision A).
    pub fn can_veto(&self, key: &Pubkey) -> bool {
        (self.pauser != Pubkey::default() && *key == self.pauser) || self.is_guardian(key)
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

    #[test]
    fn guardians_never_include_the_default_key() {
        let mut c = ProtocolConfig::deserialize(&mut &[0u8; 1024][..]).unwrap();
        c.admin = Pubkey::new_unique();
        c.pauser = Pubkey::new_unique();
        let g = Pubkey::new_unique();
        assert!(!c.is_guardian(&Pubkey::default()));
        assert!(!c.can_pause(&Pubkey::default()));
        c.guardians[1] = g;
        assert!(c.is_guardian(&g) && c.can_pause(&g) && c.can_veto(&g));
        assert!(!c.is_guardian(&Pubkey::default()), "empty slots stay empty");
        assert!(c.can_pause(&c.admin.clone()) && c.can_pause(&c.pauser.clone()));
        assert!(!c.can_pause(&Pubkey::new_unique()));
        c.pauser = Pubkey::default();
        assert!(
            !c.can_veto(&Pubkey::default()),
            "an unset pauser vetoes nothing"
        );
    }
}
