//! `ClaimFiling` of the layout pass (ADR 0036): a 160-byte closable record
//! per claim notice, from filing to settlement.

use anchor_lang::prelude::*;

use crate::constants::{
    CLAIM_FILED, CLAIM_FILING_SIZE, CLAIM_PAID, CLAIM_SETTLED, MAX_LEGS, PROGRAM_LAYOUT_VERSION,
};

/// Seeds: `["filing", reserve_config, agency_key, agency_seq u32 LE,
/// notice_ref_hash]`. Created by `file_claim`; closed by
/// `close_claim_filing`.
#[account]
#[derive(InitSpace)]
pub struct ClaimFiling {
    pub version: u8,
    pub bump: u8,
    /// Leg id, `1..=MAX_LEGS`.
    pub leg: u8,
    /// Category code, a bit of the leg's `category_mask`.
    pub category: u8,
    /// `CLAIM_FILED` / `CLAIM_PAID` / `CLAIM_SETTLED` (`CLAIM_WITHDRAWN`
    /// reserved and refused).
    pub status: u8,
    /// `PAYOUT_ADMIN_PATH`; `PAYOUT_BACKSTOP_REIMBURSEMENT` reserved.
    pub flags: u8,
    /// Incremented by every amendment; `approve_claim` must name it.
    pub revision: u16,
    pub provision: u64,
    /// The exact amount the protocol admin approved. `0` = not approved.
    pub approved_amount: u64,
    pub filed_at: u32,
    pub accrued_until_ts: u32,
    /// The guarantee's address.
    pub guarantee: Pubkey,
    pub notice_ref_hash: [u8; 32],
    /// Commitment to the settlement. Zero until settled.
    pub settlement_hash: [u8; 32],
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 24],
}

const _: () = assert!(8 + ClaimFiling::INIT_SPACE == CLAIM_FILING_SIZE);

impl ClaimFiling {
    /// Version guard (spec §14.2 R1b): known version, leg and status.
    /// `CLAIM_WITHDRAWN` is refused until the instruction that writes it
    /// ships (ADR 0019).
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && (1..=MAX_LEGS as u8).contains(&self.leg)
            && matches!(self.status, CLAIM_FILED | CLAIM_PAID | CLAIM_SETTLED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::CLAIM_WITHDRAWN;

    #[test]
    fn leg_and_status_guard() {
        let mut x = ClaimFiling::deserialize(&mut &[0u8; 512][..]).unwrap();
        assert!(!x.is_supported(), "leg 0");
        for leg in 1..=4 {
            x.leg = leg;
            assert!(x.is_supported(), "leg {leg}");
        }
        x.leg = 5;
        assert!(!x.is_supported(), "leg 5");
        x.leg = 1;
        for s in [CLAIM_FILED, CLAIM_PAID, CLAIM_SETTLED] {
            x.status = s;
            assert!(x.is_supported(), "status {s}");
        }
        x.status = CLAIM_WITHDRAWN;
        assert!(!x.is_supported(), "WITHDRAWN refused");
        x.status = CLAIM_SETTLED + 1;
        assert!(!x.is_supported());
    }
}
