//! `skim(account)` (ADR 0024 §2). Permissionless.
//!
//! The program counts only BRS it moved itself (spec §1 principle 2), so a
//! direct transfer into `reserve`, `pending_deposits` or `claims` leaves a
//! surplus above the tracked total. `skim` moves that surplus into
//! `unsolicited`, where the protocol admin books or returns it, so untracked
//! balances never sit next to tracked ones. Not paused; a frozen account is
//! refused.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::{
    constants::*,
    errors::MutavError,
    events::UnsolicitedSkimmed,
    instructions::vault_transfer,
    state::{ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct Skim<'info> {
    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// The account named by `account`; its address is checked in the
    /// handler.
    #[account(mut)]
    pub source: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [UNSOLICITED_SEED, reserve_config.key().as_ref()], bump)]
    pub unsolicited: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA, seeds-checked; signs the transfer.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,
}

pub fn handle_skim(ctx: Context<Skim>, account: u8) -> Result<()> {
    let a = &ctx.accounts;
    let (seed, tracked) = match account {
        SKIM_RESERVE => (RESERVE_SEED, a.state.brs_balance),
        SKIM_PENDING_DEPOSITS => (PENDING_DEPOSITS_SEED, a.state.pending_deposits_total),
        SKIM_CLAIMS => (CLAIMS_SEED, a.state.claimable_assets_total),
        _ => return err!(MutavError::InvalidParameter),
    };
    let config = a.reserve_config.key();
    let expected = Pubkey::find_program_address(&[seed, config.as_ref()], &crate::ID).0;
    require_keys_eq!(a.source.key(), expected, MutavError::InvalidParameter);
    require!(
        !a.source.is_frozen() && !a.unsolicited.is_frozen(),
        MutavError::ReserveFrozen
    );
    let amount = a
        .source
        .amount
        .checked_sub(tracked)
        .filter(|s| *s > 0)
        .ok_or(MutavError::NothingToSkim)?;

    let (source_before, unsolicited_before) = (a.source.amount, a.unsolicited.amount);
    vault_transfer(
        a.token_program.key(),
        a.source.to_account_info(),
        a.reserve_mint.to_account_info(),
        a.unsolicited.to_account_info(),
        a.vault_authority.to_account_info(),
        &config,
        a.reserve_config.authority_bump,
        amount,
        a.reserve_mint.decimals,
    )?;
    ctx.accounts.source.reload()?;
    ctx.accounts.unsolicited.reload()?;
    let unsolicited_after = ctx.accounts.unsolicited.amount;
    require!(
        source_before.checked_sub(amount) == Some(ctx.accounts.source.amount)
            && unsolicited_before.checked_add(amount) == Some(unsolicited_after),
        MutavError::PostCpiCheckFailed
    );

    emit_event!(
        ctx,
        UnsolicitedSkimmed {
            reserve: config,
            ts: Clock::get()?.unix_timestamp,
            account,
            source: expected,
            amount,
            unsolicited_after,
        }
    );
    Ok(())
}
