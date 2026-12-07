//! `set_treasury_account` (spec §5.1; ADR 0026). The treasury receives the
//! fee take of `contribute_fees` (ADR 0007).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::{PROTOCOL_SEED, SEGMENT_SEED, STATE_SEED},
    errors::MutavError,
    events::TreasuryAccountUpdated,
    instructions::admin::{install_money_account, Installing},
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct SetTreasuryAccount<'info> {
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

    /// The new treasury token account (BRS). Its owner is MUTAV's treasury
    /// wallet, an off-chain fact; the program records the account. It may
    /// not be owned by the operator (ADR 0020).
    pub treasury_account: Box<InterfaceAccount<'info, TokenAccount>>,

    /// The current payments token account, to compare (spec §2.1). Read
    /// leniently in the handler (`load_money_account`): a closed account is
    /// skipped, so it never blocks replacing the treasury.
    /// CHECK: address-bound to `reserve_config.payments_account`; decoded in the handler.
    #[account(address = reserve_config.payments_account @ MutavError::InvalidPaymentsAccount)]
    pub payments_account: UncheckedAccount<'info>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_set_treasury_account(ctx: Context<SetTreasuryAccount>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let a = &mut *ctx.accounts;
    let (old, new, ts) = install_money_account(
        &mut a.reserve_config,
        &a.treasury_account,
        &a.payments_account,
        Installing::Treasury,
        &a.event_authority,
        &mut a.state,
    )?;
    emit_event!(
        ctx,
        TreasuryAccountUpdated {
            reserve: ctx.accounts.reserve_config.key(),
            ts,
            old,
            new,
        }
    );
    Ok(())
}
