//! `pause` / `unpause` (spec §5.1; ADR 0020, ADR 0033 §5). One global pause
//! on `ProtocolConfig`: while paused, capital flows (`request_*`, `fulfil_*`)
//! and new guarantees are rejected in every reserve; fees, income, claims,
//! settlement, closes, `refresh`, `advance_queue_head`, `cancel_*`,
//! `claim_*` and every role instruction stay open (ADRs 0008, 0009, 0020).
//! Each gated instruction checks `protocol.paused`.

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::{field, PROTOCOL_SEED},
    errors::MutavError,
    events::{emit_config_changes, ConfigChanges, Paused, Unpaused},
    state::ProtocolConfig,
};

#[event_cpi]
#[derive(Accounts)]
pub struct Pause<'info> {
    /// The pauser, the admin or a guardian (ADR 0020). No time lock.
    pub signer: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.can_pause(&signer.key()) @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct Unpause<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_pause(ctx: Context<Pause>) -> Result<()> {
    let by = ctx.accounts.signer.key();
    set_paused(&mut ctx.accounts.protocol, 1, &ctx.accounts.event_authority)?;
    let config = ctx.accounts.protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_protocol_event!(
        ctx,
        Paused {
            protocol: config,
            ts,
            by
        }
    );
    Ok(())
}

pub fn handle_unpause(ctx: Context<Unpause>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let by = ctx.accounts.admin.key();
    set_paused(&mut ctx.accounts.protocol, 0, &ctx.accounts.event_authority)?;
    let config = ctx.accounts.protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_protocol_event!(
        ctx,
        Unpaused {
            protocol: config,
            ts,
            by
        }
    );
    Ok(())
}

fn set_paused(
    protocol: &mut Account<ProtocolConfig>,
    value: u8,
    event_authority: &AccountInfo,
) -> Result<()> {
    let mut ch = ConfigChanges::default();
    ch.set(field::PAUSED, &mut protocol.paused, value);
    let key = protocol.key();
    emit_config_changes(
        event_authority,
        &mut **protocol,
        key,
        Clock::get()?.unix_timestamp,
        &ch,
    )
}
