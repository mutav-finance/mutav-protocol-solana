//! `IncomeReceipt` of the layout pass (ADR 0033, ADR 0036 R9): the pilot
//! layout with `reserve_config` after `kind` and 256 bytes reserved, as a
//! never-closed account.

use anchor_lang::prelude::*;

use crate::constants::{
    INCOME_KIND_FEE, INCOME_KIND_ISSUER_STATEMENT, INCOME_RECEIPT_SIZE, PROGRAM_LAYOUT_VERSION,
};

/// Seeds: `["income" | "fee", reserve_config, ref_hash]`. Never closed.
#[account]
#[derive(InitSpace)]
pub struct IncomeReceipt {
    pub version: u8,
    pub bump: u8,
    pub kind: u8,
    pub reserve_config: Pubkey,
    pub ref_hash: [u8; 32],
    pub period: u32,
    pub gross: u64,
    pub take: u64,
    pub net: u64,
    pub slot: u64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 256],
}

const _: () = assert!(8 + IncomeReceipt::INIT_SPACE == INCOME_RECEIPT_SIZE);

impl IncomeReceipt {
    /// Version guard (spec §14.2 R1b): a kind this binary writes.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && matches!(self.kind, INCOME_KIND_ISSUER_STATEMENT | INCOME_KIND_FEE)
    }
}
