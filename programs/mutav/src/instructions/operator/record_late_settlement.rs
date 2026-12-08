//! `record_late_settlement` (plan §3.4): records a settlement made after its
//! filing was closed for rent. Event only: it reads no record and writes
//! nothing.

use anchor_lang::prelude::*;

use crate::{
    constants::{SEGMENT_SEED, STATE_SEED},
    errors::MutavError,
    events::LateSettlementRecorded,
    state::{ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct RecordLateSettlement<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    /// Written for the event sequence only (ADR 0036 decision 14a).
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,
}

pub fn handle_record_late_settlement(
    ctx: Context<RecordLateSettlement>,
    agency_key: [u8; 16],
    agency_seq: u32,
    notice_ref_hash: [u8; 32],
    settlement_hash: [u8; 32],
) -> Result<()> {
    require!(settlement_hash != [0; 32], MutavError::InvalidParameter);
    emit_event!(
        ctx,
        LateSettlementRecorded {
            reserve: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            agency_seq,
            notice_ref_hash,
            settlement_hash,
        }
    );
    Ok(())
}
