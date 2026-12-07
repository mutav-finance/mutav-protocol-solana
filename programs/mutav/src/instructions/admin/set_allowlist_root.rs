//! `set_allowlist_root` (spec §5.1).

use anchor_lang::prelude::*;

use crate::constants::{PROTOCOL_SEED, SEGMENT_SEED, STATE_SEED};
use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::field,
    errors::MutavError,
    events::{emit_config_changes, AllowlistRootUpdated, ConfigChanges},
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct SetAllowlistRoot<'info> {
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        has_one = protocol,
        mut,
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

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Sets the Merkle root of allowlisted investor wallets. A zero root
/// allowlists nobody.
pub fn handle_set_allowlist_root(ctx: Context<SetAllowlistRoot>, root: [u8; 32]) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let reserve_config = &mut ctx.accounts.reserve_config;
    let mut ch = ConfigChanges::default();
    ch.set(
        field::INVESTOR_ALLOWLIST_ROOT,
        &mut reserve_config.investor_allowlist_root,
        root,
    );

    let config_key = reserve_config.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        config_key,
        ts,
        &ch,
    )?;
    emit_event!(
        ctx,
        AllowlistRootUpdated {
            reserve: config_key,
            ts,
            root,
        }
    );
    Ok(())
}
