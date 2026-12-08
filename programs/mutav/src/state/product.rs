//! `Product` (ADR 0035): an immutable guarantee type and version. Only
//! `status` and `activated_at` change after creation.

use anchor_lang::prelude::*;

use crate::constants::{
    PRODUCT_ACTIVE, PRODUCT_DRAFT, PRODUCT_RETIRED, PRODUCT_SIZE, PROGRAM_LAYOUT_VERSION,
};

/// The rules of one leg. `meaning == 0` = leg unused.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, InitSpace, PartialEq, Eq, Debug, Default,
)]
pub struct LegRules {
    pub meaning: u8,
    /// Bit `c` set = category `c` may be claimed on this leg.
    pub category_mask: u32,
    pub _reserved: [u8; 11],
}

/// Seeds: `["product", product_id u16 LE, product_version u16 LE]`. Created
/// by `create_product`; never closed. Protocol-wide.
#[account]
#[derive(InitSpace)]
pub struct Product {
    pub version: u8,
    pub bump: u8,
    /// `1..=MAX_PRODUCTS`.
    pub product_id: u16,
    pub product_version: u16,
    pub kind: u8,
    /// `PRODUCT_DRAFT` / `PRODUCT_ACTIVE` / `PRODUCT_RETIRED`.
    pub status: u8,
    pub created_at: i64,
    pub activated_at: i64,
    pub legs: [LegRules; 4],
    /// Indexed by category code: `RULE_*` bits.
    pub category_rules: [u8; 32],
    pub adjust_enabled: u8,
    pub adjust_interval_secs: i64,
    pub adjust_window_secs: i64,
    pub adjust_delay_secs: i64,
    pub adjust_proposal_lifetime_secs: i64,
    pub claims_tail_secs: i64,
    pub payment_term_secs: i64,
    pub guarantor_notice_secs: i64,
    pub terms_hash: [u8; 32],
    /// Indexed by end reason: `END_*` bits. Slot 0 is 0.
    pub end_reason_rules: [u8; 8],
    /// The leaf format of `refs_root` (ADR 0036 decision 15b):
    /// `REF_SCHEMA_V1`. Carved from `_reserved`.
    pub ref_schema: u8,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 127],
}

const _: () = assert!(8 + Product::INIT_SPACE == PRODUCT_SIZE);
const _: () = assert!(LegRules::INIT_SPACE == 16);

impl Product {
    /// Version guard (spec §14.2 R1b): known version and status.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && matches!(
                self.status,
                PRODUCT_DRAFT | PRODUCT_ACTIVE | PRODUCT_RETIRED
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_status_fails_closed() {
        let mut p = Product::deserialize(&mut &[0u8; 1024][..]).unwrap();
        for s in [PRODUCT_DRAFT, PRODUCT_ACTIVE, PRODUCT_RETIRED] {
            p.status = s;
            assert!(p.is_supported());
        }
        p.status = PRODUCT_RETIRED + 1;
        assert!(!p.is_supported());
    }
}
