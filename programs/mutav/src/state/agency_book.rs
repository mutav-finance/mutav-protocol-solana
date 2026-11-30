//! SPIKE `AgencyBook`: one per agency per reserve, never closed. Holds the
//! agency's running totals, moved by the same delta as `VaultState`.

use anchor_lang::prelude::*;

use crate::constants::{AGENCY_BOOK_SIZE, PROGRAM_LAYOUT_VERSION};

/// Seeds: `["book", config, agency_key]`.
#[account]
#[derive(InitSpace)]
pub struct AgencyBook {
    pub version: u8,
    pub bump: u8,
    pub agency_key: [u8; 16],
    /// Active guarantees of the agency.
    pub guarantee_count: u32,
    /// The `agency_seq` the next registration must carry. Monotonic.
    pub next_agency_seq: u64,
    pub remaining_cover_sum: u64,
    pub provisions_sum: u64,
    pub _reserved: [u8; 202],
}

const _: () = assert!(8 + AgencyBook::INIT_SPACE == AGENCY_BOOK_SIZE);

impl AgencyBook {
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
    }
}
