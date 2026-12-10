//! `PendingConfigChange` (ADR 0038 d7): one loosening config change waiting
//! for its delay. Transient, so no `_reserved` (R9).

use anchor_lang::prelude::*;

use crate::{
    constants::{MAX_PENDING_PARAMS, PENDING_CONFIG_SIZE, PROGRAM_LAYOUT_VERSION},
    instructions::admin::set_config::{ProtocolParam, ReserveParam},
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
}

impl PendingParam {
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
        ];
        for p in widest {
            let mut v = vec![];
            p.serialize(&mut v).unwrap();
            assert!(v.len() <= PENDING_PARAM_MAX_LEN, "{p:?}");
        }
        assert_eq!(PENDING_CONFIG_SIZE, 622);
    }
}
