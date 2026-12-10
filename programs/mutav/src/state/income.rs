//! `IncomeReceipt` (spec §3.14, ADR 0017, ADR 0019): each inflow reference
//! counts once. One account type for every booked inflow, told apart by
//! `kind`: issuer income statements, guarantee fees, unsolicited money and
//! MUTAV backstop contributions (ADR 0024).

use anchor_lang::prelude::*;

use crate::constants::{
    INCOME_KIND_BACKSTOP, INCOME_KIND_FEE, INCOME_KIND_ISSUER_STATEMENT, INCOME_KIND_UNSOLICITED,
    INCOME_RECEIPT_SIZE,
};

/// Seeds: `["income", reserve_config, ref_hash]` for issuer statements,
/// `["unasked", reserve_config, ref_hash]` for unsolicited money and
/// backstops (one namespace for both, so a reference books once whatever its
/// kind; audit #5 R5P-7), and
/// `["fee", reserve_config, ref_hash]` for guarantee fees (separate prefixes,
/// so an invoice and a statement can never collide). Never closed; written
/// once, at creation (plan D11: 32 bytes reserved, 143 B).
#[account]
#[derive(InitSpace)]
pub struct IncomeReceipt {
    pub version: u8,
    pub bump: u8,
    /// `INCOME_KIND_ISSUER_STATEMENT` (`sweep_income`), `INCOME_KIND_FEE`
    /// (`contribute_fees`), `INCOME_KIND_UNSOLICITED` or
    /// `INCOME_KIND_BACKSTOP` (`book_unsolicited`).
    pub kind: u8,
    /// The reserve it was booked to (ADR 0033).
    pub reserve_config: Pubkey,
    /// Commitment to the issuer's statement or the fee invoice.
    pub ref_hash: [u8; 32],
    /// The statement's month, `YYYYMM`. `0` for a fee.
    pub period: u32,
    /// Amount received.
    pub gross: u64,
    /// MUTAV's take, sent to the treasury (fees only; `0` for income).
    pub take: u64,
    /// Net into `reserve`.
    pub net: u64,
    pub slot: u64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 32],
}

const _: () = assert!(8 + IncomeReceipt::INIT_SPACE == INCOME_RECEIPT_SIZE);

impl IncomeReceipt {
    /// Version guard (spec §14.2 R1b): a kind this binary writes.
    pub fn is_supported(&self) -> bool {
        self.version <= crate::constants::PROGRAM_LAYOUT_VERSION
            && matches!(
                self.kind,
                INCOME_KIND_ISSUER_STATEMENT
                    | INCOME_KIND_FEE
                    | INCOME_KIND_UNSOLICITED
                    | INCOME_KIND_BACKSTOP
            )
    }
}
