//! `PendingConfigChange` (ADR 0038 d7): one loosening config change waiting
//! for its delay. Transient, so no `_reserved` (R9).

use anchor_lang::prelude::*;

use crate::{
    constants::{MAX_PENDING_PARAMS, PENDING_CONFIG_SIZE, PROGRAM_LAYOUT_VERSION},
    instructions::admin::set_config::{ProtocolParam, ReserveParam},
    state::{ExternalBounds, ExternalSlot},
};

/// One param of a pending change. Append-only: the Borsh tag is the
/// variant index. At most 66 bytes each.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingParam {
    Reserve(ReserveParam),
    Protocol(ProtocolParam),
    /// `AgencyBook.exposure_limit` of `agency_key` on the target reserve
    /// (ADR 0038 d3).
    AgencyExposureLimit {
        agency_key: [u8; 16],
        limit: u64,
    },
    /// `ProtocolConfig.guardians[slot]` from `old` to `key`, the default key
    /// empties the slot (audit #5 NEW-P2-1): removing or replacing a set
    /// guardian waits the delay, so the vetoers cannot be emptied in one
    /// transaction. `old` binds the target: activation refuses it once the
    /// slot holds another key, and `old` may not veto it.
    Guardian {
        slot: u8,
        key: Pubkey,
        old: Pubkey,
    },
    /// Clears the pauser `old` and the pending pauser (NEW-P2-1); refused
    /// once `old` is no longer the pauser, and `old` may not veto it.
    RevokePauser {
        old: Pubkey,
    },
    /// Raises the posted value of the target reserve's external slot by
    /// `amount` (ADR 0043 d2), on the attestation document
    /// `attestation_hash`. While it is pending, deposit fills are refused.
    ExternalGain {
        amount: u64,
        attestation_hash: [u8; 32],
    },
    /// New bounds of the external slot (ADR 0043 d3), written whole.
    ExternalBounds(ExternalBounds),
    /// Lowers the external slot's markdown from `from` to `to`
    /// (ADR 0041 d9). `from` binds it: activation refuses it once the
    /// markdown is another value.
    ExternalMarkdown {
        from: u16,
        to: u16,
    },
}

impl PendingParam {
    /// A param of the target reserve's external slot (ADR 0043).
    pub fn is_external(&self) -> bool {
        matches!(
            self,
            PendingParam::ExternalGain { .. }
                | PendingParam::ExternalBounds(_)
                | PendingParam::ExternalMarkdown { .. }
        )
    }

    /// Can raise what `x` counts in NAV once it is activated (ADR 0043): a
    /// gain, a lower markdown, or a higher cap or maximum age. The haircut
    /// and the raise limit are not read by NAV.
    pub fn raises_external(&self, x: &ExternalSlot) -> bool {
        match self {
            PendingParam::ExternalGain { .. } | PendingParam::ExternalMarkdown { .. } => true,
            PendingParam::ExternalBounds(b) => {
                b.cap_bps > x.cap_bps || b.max_age_secs > x.max_age_secs
            }
            _ => false,
        }
    }

    /// Takes the vetoer `k` away, so `k` may not cancel it (audit #5 NEW-P2-1).
    pub fn removes(&self, k: &Pubkey) -> bool {
        match self {
            PendingParam::Guardian { key, old, .. } => old == k && key != k,
            PendingParam::RevokePauser { old } => old == k,
            _ => false,
        }
    }
}

/// Seeds: `["pending_config", target]`, `target` the `ReserveConfig` or the
/// `ProtocolConfig`. Created by `propose_config_change`; closed to `payer`
/// by `activate_config_change` or `cancel_config_change`.
#[account]
pub struct PendingConfigChange {
    pub version: u8,
    pub bump: u8,
    /// The config the change applies to, stored so a watcher can attribute
    /// it without an indexer (audit #4 NEW-4).
    pub target: Pubkey,
    pub ready_at: i64,
    /// `ready_at` + 72 h; activation after it is refused.
    pub expires_at: i64,
    /// Paid the rent; gets it back.
    pub payer: Pubkey,
    /// At most `MAX_PENDING_PARAMS`.
    pub params: Vec<PendingParam>,
}

/// The fixed allocation: up to `MAX_PENDING_PARAMS` params of 66 bytes
/// (`Guardian` with its bound `old` key, audit #5 NEW-P2-1).
pub const PENDING_PARAM_MAX_LEN: usize = 66;

const _: () = assert!(
    8 + 1 + 1 + 32 + 8 + 8 + 32 + 4 + MAX_PENDING_PARAMS * PENDING_PARAM_MAX_LEN
        == PENDING_CONFIG_SIZE
);

impl PendingConfigChange {
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_param_fits_its_slot() {
        let widest = [
            PendingParam::Reserve(ReserveParam::MutavCapitalWallet(Pubkey::new_unique())),
            PendingParam::Protocol(ProtocolParam::ConfigDelaySecs(1)),
            PendingParam::AgencyExposureLimit {
                agency_key: [1; 16],
                limit: 1,
            },
            PendingParam::Guardian {
                slot: 2,
                key: Pubkey::new_unique(),
                old: Pubkey::new_unique(),
            },
            PendingParam::RevokePauser {
                old: Pubkey::new_unique(),
            },
            PendingParam::ExternalGain {
                amount: u64::MAX,
                attestation_hash: [0xff; 32],
            },
            PendingParam::ExternalBounds(ExternalBounds {
                cap_bps: u16::MAX,
                haircut_bps: u16::MAX,
                max_age_secs: u32::MAX,
                raise_period_secs: u32::MAX,
                max_raise_per_period: u64::MAX,
            }),
            PendingParam::ExternalMarkdown { from: 2, to: 1 },
        ];
        for (tag, p) in widest.iter().enumerate() {
            // Append-only: the Borsh tag is the variant index.
            let mut v = vec![];
            p.serialize(&mut v).unwrap();
            assert_eq!(v[0] as usize, tag, "{p:?}");
            assert_eq!(p.is_external(), tag >= 5, "{p:?}");
        }
        for p in widest {
            let mut v = vec![];
            p.serialize(&mut v).unwrap();
            assert!(v.len() <= PENDING_PARAM_MAX_LEN, "{p:?}");
        }
        assert_eq!(PENDING_CONFIG_SIZE, 622);
    }
}
