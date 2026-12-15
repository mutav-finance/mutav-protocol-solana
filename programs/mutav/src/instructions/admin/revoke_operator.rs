//! `revoke_operator` and `revoke_pauser` (spec §5.1; ADR 0020, ADR 0044).

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::{field, PROTOCOL_SEED, SEGMENT_SEED, STATE_SEED},
    errors::MutavError,
    events::{emit_config_changes, ConfigChanges, OperatorRevoked, PauserRevoked},
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct RevokeOperator<'info> {
    /// The pauser, the protocol admin or a guardian (ADR 0044). No time lock.
    pub signer: Signer<'info>,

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
        constraint = protocol.can_pause(&signer.key()) @ MutavError::Unauthorized,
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

/// Sets `operator = Pubkey::default()` and clears the pending operator key
/// (ADR 0020), so an operator key proposed before the incident cannot accept
/// afterwards. Operator instructions fail (`ReserveConfig::is_operator`) until
/// the admin proposes a new operator and it accepts. Only the admin
/// appoints.
///
/// The pending **pauser** is left alone: a pauser that is itself in doubt
/// could otherwise cancel its own replacement by calling `revoke_operator`
/// between the admin's proposal and the new pauser's acceptance. The admin
/// removes a doubtful pauser with `propose_config_change([RevokePauser])`,
/// after the config delay (audit #5 NEW-P2-1).
pub fn handle_revoke_operator(ctx: Context<RevokeOperator>) -> Result<()> {
    let by = ctx.accounts.signer.key();
    let reserve_config = &mut ctx.accounts.reserve_config;
    let mut ch = ConfigChanges::default();
    ch.set(
        field::OPERATOR,
        &mut reserve_config.operator,
        Pubkey::default(),
    );
    ch.set(
        field::PENDING_OPERATOR,
        &mut reserve_config.pending_operator,
        Pubkey::default(),
    );
    reserve_config.pending_operator_expires_at = 0;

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
        OperatorRevoked {
            reserve: config_key,
            ts,
            by,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct RevokePauser<'info> {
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

/// Clears the pending pauser at once. Removing a set pauser takes a vetoer
/// away, so it waits the config delay as `PendingParam::RevokePauser`
/// (audit #5 NEW-P2-1): with a pauser set this is `LooseningNeedsDelay`.
pub fn handle_revoke_pauser(ctx: Context<RevokePauser>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let by = ctx.accounts.admin.key();
    let protocol = &mut ctx.accounts.protocol;
    require_keys_eq!(
        protocol.pauser,
        Pubkey::default(),
        MutavError::LooseningNeedsDelay
    );
    let mut ch = ConfigChanges::default();
    ch.set(field::PAUSER, &mut protocol.pauser, Pubkey::default());
    ch.set(
        field::PENDING_PAUSER,
        &mut protocol.pending_pauser,
        Pubkey::default(),
    );
    protocol.pending_pauser_expires_at = 0;

    let config = protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        PauserRevoked {
            protocol: config,
            ts,
            by,
        }
    );
    Ok(())
}
