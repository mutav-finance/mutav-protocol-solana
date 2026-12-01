//! `DepositRequest` and `RedeemRequest` of the layout pass (ADR 0033): the
//! pilot layouts with `reserve_config` inserted after `bump`.

use anchor_lang::prelude::*;

use crate::constants::{
    DEPOSIT_CANCELLED, DEPOSIT_FULFILLED, DEPOSIT_PENDING, DEPOSIT_REQUEST_SIZE,
    PROGRAM_LAYOUT_VERSION, REDEEM_CANCELLED, REDEEM_FILLED, REDEEM_PENDING, REDEEM_REQUEST_SIZE,
};

/// Seeds: `["deposit", reserve_config, seq u64 LE]`.
#[account]
#[derive(InitSpace)]
pub struct DepositRequest {
    pub version: u8,
    pub bump: u8,
    pub reserve_config: Pubkey,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
    pub shares_out: u64,
    pub nav_at_fulfil: u64,
    pub requested_at: i64,
    pub fulfilled_at: i64,
    pub status: u8,
    pub min_shares_out: u64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 56],
}

const _: () = assert!(8 + DepositRequest::INIT_SPACE == DEPOSIT_REQUEST_SIZE);

impl DepositRequest {
    /// Version guard (spec §14.2 R1b): known version and status.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && matches!(
                self.status,
                DEPOSIT_PENDING | DEPOSIT_FULFILLED | DEPOSIT_CANCELLED
            )
    }
}

/// Seeds: `["redeem", reserve_config, seq u64 LE]`.
#[account]
#[derive(InitSpace)]
pub struct RedeemRequest {
    pub version: u8,
    pub bump: u8,
    pub reserve_config: Pubkey,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares: u64,
    pub assets_out: u64,
    pub nav_at_fill: u64,
    pub requested_at: i64,
    pub filled_at: i64,
    pub status: u8,
    pub shares_filled: u64,
    pub min_assets_out: u64,
    /// Zeroed. Never read or written by logic. Holds the rest of the ADR 0010
    /// partial-fill fields.
    pub _reserved: [u8; 48],
}

const _: () = assert!(8 + RedeemRequest::INIT_SPACE == REDEEM_REQUEST_SIZE);

impl RedeemRequest {
    /// Version guard (spec §14.2 R1b): known version and status.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
            && matches!(
                self.status,
                REDEEM_PENDING | REDEEM_FILLED | REDEEM_CANCELLED
            )
    }
}
