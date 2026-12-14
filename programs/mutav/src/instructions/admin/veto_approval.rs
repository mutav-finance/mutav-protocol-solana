//! `veto_approval(agency_key, agency_seq, notice_ref_hash)` (ADR 0039): the
//! pauser or a guardian clears the protocol admin's approval of a filed
//! claim, so an over-cap payment waiting its delay is not paid. The filing
//! stays `FILED` with its provision; the admin may approve it again, which
//! restarts the delay.
//!
//! Never paused (a veto stays available), no nonce check (a veto stays
//! fast). Moves no funds.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::ClaimApprovalVetoed,
    state::{ClaimFiling, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32, notice_ref_hash: [u8; 32])]
pub struct VetoApproval<'info> {
    /// The pauser or a current guardian (`can_veto`).
    pub vetoer: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.can_veto(&vetoer.key()) @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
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

    #[account(
        mut,
        seeds = [
            FILING_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
            notice_ref_hash.as_ref(),
        ],
        bump = claim_filing.bump,
        constraint = claim_filing.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub claim_filing: Box<Account<'info, ClaimFiling>>,
}

pub fn handle_veto_approval(
    ctx: Context<VetoApproval>,
    agency_key: [u8; 16],
    agency_seq: u32,
    notice_ref_hash: [u8; 32],
) -> Result<()> {
    let x = &mut ctx.accounts.claim_filing;
    require!(x.status == CLAIM_FILED, MutavError::ClaimNotFiled);
    require!(x.approved_amount != 0, MutavError::ClaimNotApproved);
    let amount = x.approved_amount;
    let approved_at = x.approved_at;
    x.approved_amount = 0;
    x.approved_at = 0;
    let leg = x.leg;
    emit_event!(
        ctx,
        ClaimApprovalVetoed {
            reserve: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            agency_seq,
            leg,
            notice_ref_hash,
            amount,
            approved_at,
            by: ctx.accounts.vetoer.key(),
        }
    );
    Ok(())
}
