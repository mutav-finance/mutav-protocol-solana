//! `settle_payout` (spec §5.4; plan §3.4): commits the settlement of a paid
//! claim (`settlement_hash`) on its `ClaimFiling`. The program sets no settlement deadline: the payout SLA
//! belongs to the operator platform (ADR 0019).

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::PayoutSettled,
    state::{ClaimFiling, Guarantee, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32, notice_ref_hash: [u8; 32])]
pub struct SettlePayout<'info> {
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

    #[account(
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
        ],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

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

pub fn handle_settle_payout(
    ctx: Context<SettlePayout>,
    agency_key: [u8; 16],
    agency_seq: u32,
    notice_ref_hash: [u8; 32],
    settlement_hash: [u8; 32],
) -> Result<()> {
    let x = &mut ctx.accounts.claim_filing;
    require!(x.status != CLAIM_SETTLED, MutavError::PayoutAlreadySettled);
    require!(x.status == CLAIM_PAID, MutavError::ClaimNotPaid);
    require!(settlement_hash != [0; 32], MutavError::InvalidParameter);

    x.status = CLAIM_SETTLED;
    x.settlement_hash = settlement_hash;

    emit_event!(
        ctx,
        PayoutSettled {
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
