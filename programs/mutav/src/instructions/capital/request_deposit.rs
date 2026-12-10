//! `request_deposit(assets, min_shares_out, eligibility)` (spec §5.5;
//! ADR 0023). `min_shares_out` is the owner's price limit (`0` = none).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::{
    transfer_checked, Mint, TokenAccount, TokenInterface, TransferChecked,
};

use crate::{
    constants::*,
    errors::MutavError,
    events::DepositRequested,
    instructions::capital::{require_eligible, require_request_size, Eligibility},
    state::{DepositRequest, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct RequestDeposit<'info> {
    /// The investor. Pays the request's rent.
    #[account(mut)]
    pub owner: Signer<'info>,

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
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        init,
        payer = owner,
        space = DEPOSIT_REQUEST_SIZE,
        seeds = [DEPOSIT_SEED, reserve_config.key().as_ref(), state.next_deposit_seq.to_le_bytes().as_ref()],
        bump,
    )]
    pub deposit_request: Box<Account<'info, DepositRequest>>,

    /// The owner's BRS account. Owner, never delegate (spec §5).
    #[account(
        mut,
        constraint = source.owner == owner.key() @ MutavError::Unauthorized,
        constraint = source.mint == reserve_config.reserve_mint @ MutavError::InvalidMint,
    )]
    pub source: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [PENDING_DEPOSITS_SEED, reserve_config.key().as_ref()], bump)]
    pub pending_deposits: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,

    pub system_program: Program<'info, System>,
}

pub fn handle_request_deposit(
    ctx: Context<RequestDeposit>,
    assets: u64,
    min_shares_out: u64,
    eligibility: Eligibility,
) -> Result<()> {
    let reserve_config = &ctx.accounts.reserve_config;
    let owner = ctx.accounts.owner.key();
    require!(!ctx.accounts.protocol.is_paused(), MutavError::Paused);
    require!(
        ctx.accounts.reserve_config.disabled_ops & DISABLED_OP_DEPOSITS == 0,
        MutavError::DepositsStopped
    );
    require_eligible(reserve_config, &owner, &eligibility)?;
    require_request_size(reserve_config, assets)?;
    // The source's owner is the signer (account constraint).

    transfer_checked(
        CpiContext::new(
            ctx.accounts.token_program.key(),
            TransferChecked {
                from: ctx.accounts.source.to_account_info(),
                mint: ctx.accounts.reserve_mint.to_account_info(),
                to: ctx.accounts.pending_deposits.to_account_info(),
                authority: ctx.accounts.owner.to_account_info(),
            },
        ),
        assets,
        ctx.accounts.reserve_mint.decimals,
    )?;

    let now = Clock::get()?.unix_timestamp;
    let state = &mut ctx.accounts.state;
    let seq = state.next_deposit_seq;
    state.next_deposit_seq = seq.checked_add(1).ok_or(MutavError::MathOverflow)?;
    state.pending_deposits_total = state
        .pending_deposits_total
        .checked_add(assets)
        .ok_or(MutavError::MathOverflow)?;

    let r = &mut ctx.accounts.deposit_request;
    r.version = PROGRAM_LAYOUT_VERSION;
    r.bump = ctx.bumps.deposit_request;
    r.reserve_config = ctx.accounts.reserve_config.key();
    r.owner = owner;
    r.seq = seq;
    r.assets = assets;
    r.requested_at = now;
    r.min_shares_out = min_shares_out;
    r.status = DEPOSIT_PENDING;

    emit_event!(
        ctx,
        DepositRequested {
            reserve: ctx.accounts.reserve_config.key(),
            ts: now,
            owner,
            seq,
            assets,
            min_shares_out,
        }
    );
    Ok(())
}
