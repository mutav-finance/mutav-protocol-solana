//! `set_payments_account` (spec §5.1).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::{PROTOCOL_SEED, SEGMENT_SEED},
    errors::MutavError,
    events::PaymentsAccountUpdated,
    instructions::admin::{install_money_account, Installing},
    state::{ProtocolConfig, ReserveConfig},
};

#[event_cpi]
#[derive(Accounts)]
pub struct SetPaymentsAccount<'info> {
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

    /// The new payments token account (BRS). Its owner is MUTAV's payments
    /// wallet, an off-chain fact; the program records the account. It may
    /// not be owned by the operator (ADR 0020).
    pub payments_account: Box<InterfaceAccount<'info, TokenAccount>>,

    /// The current treasury token account, to compare (spec §2.1). Read
    /// leniently in the handler (`load_money_account`): a closed account is
    /// skipped, so it never blocks replacing the payments account.
    /// CHECK: address-bound to `reserve_config.treasury_account`; decoded in the handler.
    #[account(address = reserve_config.treasury_account @ MutavError::InvalidTreasuryAccount)]
    pub treasury_account: UncheckedAccount<'info>,
}

pub fn handle_set_payments_account(ctx: Context<SetPaymentsAccount>) -> Result<()> {
    let a = &mut *ctx.accounts;
    let (old, new, ts) = install_money_account(
        &mut a.reserve_config,
        &a.payments_account,
        &a.treasury_account,
        Installing::Payments,
        &a.event_authority,
    )?;
    emit_event!(
        ctx,
        PaymentsAccountUpdated {
            reserve: ctx.accounts.reserve_config.key(),
            ts,
            old,
            new,
        }
    );
    Ok(())
}
