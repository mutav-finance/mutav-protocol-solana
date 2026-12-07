//! `LegacyGuarantee`: the pilot guarantee (spec §3.5), one per lease id.
//! Still read by `close_guarantee` until step 2.7 ports it to the layout
//! `Guarantee` (the claim instructions moved in step 2.5, the adjustment
//! instructions in step 2.6); deleted then. Nothing
//! creates it any more (`register_guarantee` writes the layout record).

use anchor_lang::prelude::*;

use crate::{
    constants::{GUARANTEE_ACTIVE, GUARANTEE_CLOSED, LEGACY_GUARANTEE_SIZE, LEG_DEFAULT, LEG_EXIT},
    errors::MutavError,
};

/// Seeds: `["guarantee", config, id]`. A second registration with the same
/// `id` fails at account creation. Kept after closing so the public claims
/// history stays readable.
// TODO(spec: §3.5 — whether and when a closed guarantee may be closed for
// rent is TBD). It is never closed.
#[account]
#[derive(InitSpace)]
pub struct LegacyGuarantee {
    pub version: u8,
    pub bump: u8,
    /// Opaque random id assigned by the operator platform. Never a contract
    /// number or any other personal or commercial reference (spec §3.5).
    pub id: [u8; 32],
    /// Opaque per-agency id assigned by the operator platform. Never a CNPJ or
    /// a name; the mapping stays with the operator (spec §3.5).
    pub agency_id: [u8; 32],
    /// Salted commitment to the lease, guarantee contract and landlord
    /// mandate; the salt stays with the operator (spec §3.5).
    pub refs_hash: [u8; 32],
    /// Absolute default (rent-arrears) cover.
    pub default_cover: u64,
    /// Absolute exit (property-recovery) cover.
    pub exit_cover: u64,
    pub default_paid: u64,
    pub exit_paid: u64,
    /// Open provisions on the default leg.
    pub provision_default: u64,
    /// Open provisions on the exit leg.
    pub provision_exit: u64,
    /// Filed, unpaid claims.
    pub open_claims: u16,
    /// `GUARANTEE_ACTIVE` / `GUARANTEE_CLOSED`.
    pub status: u8,
    pub registered_at: i64,
    /// `0` while active.
    pub closed_at: i64,
    /// `CLOSE_RELEASED` or `CLOSE_VOID`, written by `close_guarantee`
    /// (ADR 0020). `0` while active.
    pub close_reason: u8,
    /// When `adjust_cover` last raised the covers (ADR 0032). `0` until the
    /// first adjustment; carved from the front of `_reserved`.
    pub cover_adjusted_at: i64,
    /// The first adjustment's time: the anchor of the guarantee's yearly
    /// anniversary windows (ADR 0032). `0` until then; carved after
    /// `cover_adjusted_at`.
    pub cover_anniversary_at: i64,
    /// The pending adjustment `adjust_cover` proposed (ADR 0032 decision A):
    /// the new covers and commitment `finalize_cover_adjustment` applies
    /// after `COVER_ADJUST_DELAY_SECS`. Carved after `cover_anniversary_at`.
    pub pending_default_cover: u64,
    pub pending_exit_cover: u64,
    pub pending_refs_hash: [u8; 32],
    /// When the pending adjustment was proposed. `0` = none pending.
    pub pending_at: i64,
    /// Zeroed. Never read or written by logic. The pilot budget (spec §14.2)
    /// holds the ADR 0012 lifecycle fields (88 bytes) without a migration; it
    /// was grown from 64 before the layout freeze, the 12 bytes of the
    /// removed display fields (`rent`, `default_multiplier_bps`,
    /// `exit_multiplier_bps`) returned to it, and `close_reason` took one
    /// (ADR 0019). The ADR 0032 fields took 72: `cover_adjusted_at`,
    /// `cover_anniversary_at` and the pending adjustment.
    pub _reserved: [u8; 131],
}

const _: () = assert!(8 + LegacyGuarantee::INIT_SPACE == LEGACY_GUARANTEE_SIZE);

impl LegacyGuarantee {
    /// Version guard (spec §14.2 R1b): a known layout version and status.
    pub fn is_supported(&self) -> bool {
        self.version <= crate::constants::PROGRAM_LAYOUT_VERSION
            && matches!(self.status, GUARANTEE_ACTIVE | GUARANTEE_CLOSED)
    }

    /// `remaining_cover(g) = (default_cover − default_paid) + (exit_cover −
    /// exit_paid)` (spec §4).
    pub fn remaining_cover(&self) -> Result<u64> {
        let d = self
            .default_cover
            .checked_sub(self.default_paid)
            .ok_or(MutavError::MathOverflow)?;
        let e = self
            .exit_cover
            .checked_sub(self.exit_paid)
            .ok_or(MutavError::MathOverflow)?;
        Ok(d.checked_add(e).ok_or(MutavError::MathOverflow)?)
    }

    /// `(cover, paid, provision)` of `leg`; `InvalidParameter` for an unknown
    /// leg.
    pub fn leg(&self, leg: u8) -> Result<(u64, u64, u64)> {
        match leg {
            LEG_DEFAULT => Ok((
                self.default_cover,
                self.default_paid,
                self.provision_default,
            )),
            LEG_EXIT => Ok((self.exit_cover, self.exit_paid, self.provision_exit)),
            _ => err!(MutavError::InvalidParameter),
        }
    }

    /// Mutable `(paid, provision)` of `leg`.
    pub fn leg_mut(&mut self, leg: u8) -> Result<(&mut u64, &mut u64)> {
        match leg {
            LEG_DEFAULT => Ok((&mut self.default_paid, &mut self.provision_default)),
            LEG_EXIT => Ok((&mut self.exit_paid, &mut self.provision_exit)),
            _ => err!(MutavError::InvalidParameter),
        }
    }
}
