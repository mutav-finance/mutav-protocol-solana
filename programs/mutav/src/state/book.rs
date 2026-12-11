//! `AgencyBook` (ADR 0036): one per agency per reserve, the agency's totals
//! for verification. Never closed, never reallocated; `agency_key` is never
//! reassigned.

use anchor_lang::prelude::*;

use crate::constants::{AGENCY_BOOK_SIZE, PROGRAM_LAYOUT_VERSION};

/// Seeds: `["book", reserve_config, agency_key]`. Created by
/// `open_agency_book` (explicit `init`).
#[account]
#[derive(InitSpace)]
pub struct AgencyBook {
    pub version: u8,
    pub bump: u8,
    /// The full 16-byte key; every writer checks it against its argument.
    pub agency_key: [u8; 16],
    /// Guarantees of this agency not `CLOSED`.
    pub guarantee_count: u32,
    /// The next `agency_seq`: the agency's registrations so far. `u32`, the
    /// width of the seed and of `Guarantee.agency_seq` (audit #4 L-4).
    pub next_agency_seq: u32,
    pub remaining_cover_sum: u64,
    pub provisions_sum: u64,
    /// Claims filed against this agency's guarantees (`file_claim`).
    pub claims_filed_count: u32,
    /// Claim payments made (`pay_claim`, saturating: never refuses).
    pub claims_paid_sum: u64,
    /// The most `remaining_cover_sum` new cover may reach (ADR 0038 d3).
    /// `0` = off. May sit below the current exposure: that stops new cover
    /// for the agency and touches nothing existing.
    pub exposure_limit: u64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 186],
}

const _: () = assert!(8 + AgencyBook::INIT_SPACE == AGENCY_BOOK_SIZE);

impl AgencyBook {
    /// Version guard (spec §14.2 R1b). The book has no status.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
    }
}
