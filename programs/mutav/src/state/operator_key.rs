//! `OperatorKey` (audit #5 AV-P2-2, decision b1): a permanent marker that a
//! key has been the operator, or a proposed operator, of some reserve.

use anchor_lang::prelude::*;

use crate::constants::{OPERATOR_KEY_SIZE, PROGRAM_LAYOUT_VERSION};

/// Seeds: `["operator_key", key]`. Created, if absent, by `init_reserve`
/// (the operator) and `propose_operator` (the proposed key); never closed,
/// never rewritten. A protocol role change refuses a key whose marker
/// exists (`RolesNotDistinct`), so no protocol role key has ever been an
/// operator key. Existence is ownership by this program: an address
/// pre-funded by anyone stays system-owned and reads as "no marker".
#[account]
#[derive(InitSpace)]
pub struct OperatorKey {
    pub version: u8,
    pub bump: u8,
    /// The marked key.
    pub key: Pubkey,
    /// The reserve that first named it.
    pub first_reserve_index: u32,
    pub created_at: i64,
    /// Zeroed. Never read or written by logic (R9: 16 bytes).
    pub _reserved: [u8; 16],
}

const _: () = assert!(8 + OperatorKey::INIT_SPACE == OPERATOR_KEY_SIZE);

impl OperatorKey {
    /// Version guard (spec §14.2 R1b).
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
    }
}
