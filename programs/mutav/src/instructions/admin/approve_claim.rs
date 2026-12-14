//! `approve_claim(agency_key, agency_seq, notice_ref_hash, amount,
//! expected_revision)` (spec §5.4; ADR 0021 decisions 2
//! and 8): the reserve admin approves the exact amount a filed claim takes
//! out of the reserve, so `pay_claim` can pay it above `max_claim_per_call`.
//!
//! The admin approves the amount, not the merits of the claim (ADR 0020).
//! Never paused, never coverage-gated. It moves no funds and reads no cap.
//! An approved payment counts in the 31-day window but skips the period cap;
//! one that would not fit pays only after the config delay from
//! `approved_at`, while the pauser or a guardian may `veto_approval`
//! (ADR 0039).

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::*,
    errors::MutavError,
    events::ClaimApproved,
    state::{ClaimFiling, Guarantee, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32, notice_ref_hash: [u8; 32])]
pub struct ApproveClaim<'info> {
    /// The admin (the Squads vault, through the admin time lock).
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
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

    /// `is_supported` accepts every known status (`CLAIM_WITHDRAWN` included);
    /// the handler's `status == CLAIM_FILED` check keeps an approval off a
    /// withdrawn, paid or settled filing (audit #5 E-P1-2).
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

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_approve_claim(
    ctx: Context<ApproveClaim>,
    agency_key: [u8; 16],
    agency_seq: u32,
    notice_ref_hash: [u8; 32],
    amount: u64,
    expected_revision: u16,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let x = &mut ctx.accounts.claim_filing;
    // Rule 1: a filed claim. A paid or settled filing takes no approval.
    require!(x.status == CLAIM_FILED, MutavError::ClaimNotFiled);
    // Rule 2: `0` means "not approved" (ADR 0019) and is never written as an
    // approval.
    require!(amount > 0, MutavError::InvalidParameter);
    // Rule 3: the exact amount the claim pays, which is its provision
    // (ADR 0021 decision 3).
    require!(amount == x.provision, MutavError::ExpectedAmountMismatch);
    // Rule 4: the version of the filing the proposal was composed against.
    // Always 0 in this binary (no amend yet, audit #5 E-P1-2). Once amendments
    // exist, X → Y → X restores the amount but not the revision, so an
    // approval proposed for the first X cannot execute on the second.
    require!(
        expected_revision == x.revision,
        MutavError::ClaimRevisionMismatch
    );

    let previous_amount = x.approved_amount;
    let ts = Clock::get()?.unix_timestamp;
    x.approved_amount = amount;
    // Re-approving restarts the clock. A u32 second count holds until 2106.
    x.approved_at = u32::try_from(ts).map_err(|_| MutavError::MathOverflow)?;

    emit_event!(
        ctx,
        ClaimApproved {
            reserve: ctx.accounts.reserve_config.key(),
            ts,
            agency_key,
            agency_seq,
            leg: x.leg,
            notice_ref_hash,
            amount,
            revision: x.revision,
            previous_amount,
            max_claim_per_call: ctx.accounts.reserve_config.caps.max_claim_per_call,
        }
    );
    Ok(())
}
