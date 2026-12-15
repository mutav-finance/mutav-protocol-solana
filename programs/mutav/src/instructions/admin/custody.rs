//! Moves between the reserve and the external slot's custody account
//! (ADR 0043 d5; spec §5.7).
//!
//! - `move_to_custody(amount)`: the protocol admin sends the settlement
//!   asset from `reserve` to the slot's one pinned custody account. The
//!   amount is booked as external value at once, so NAV does not move. It
//!   is refused unless, after the move, the whole booked value counts
//!   (fresh, not marked down, within the cap), the settlement balance is at
//!   or above the settlement floor, and the coverage gate holds.
//! - `return_from_custody(amount)`: the custody account's own token
//!   authority sends the settlement asset back. The amount measured on
//!   `reserve` is booked, and the external value falls by it, floored at 0.
//!   Never refused for pause, cap, floor or age: a move into the settlement
//!   asset removes risk (ADR 0027 A7).
//!
//! No other instruction sends reserve assets to custody. Claim payments and
//! redemptions never use the external portion.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::{
    transfer_checked, Mint, TokenAccount, TokenInterface, TransferChecked,
};

use crate::{
    constants::*,
    coverage::settlement_floor,
    errors::MutavError,
    events::ExternalMoved,
    instructions::{
        admin::{
            load_money_account, refuse_advance_nonce, require_plain_account, vault_authority_key,
        },
        operator::coverage_snapshot,
        vault_transfer,
    },
    state::{ExternalSlot, ProtocolConfig, ReserveConfig, VaultState},
    token_guard::check_reserve_mint,
};

/// The custody account (ADR 0043 d5): a plain token account of the
/// settlement asset, kept apart from the reserve's other money flows. Not
/// owned by the vault authority (it would be one of the reserve's own
/// accounts), the operator, the capital wallet, the protocol admin, the
/// pauser or a guardian, and neither the treasury nor the payments account.
/// Checked when it is proposed, when it is activated and at every move out:
/// a role handed to the owner later is not refused there, and stops the next
/// move.
pub(crate) fn check_custody(
    p: &ProtocolConfig,
    r: &Account<ReserveConfig>,
    custody: &AccountInfo,
) -> Result<()> {
    let err = MutavError::InvalidCustodyAccount;
    let a = load_money_account(custody, &r.reserve_token_program, err)?.ok_or(err)?;
    require_keys_eq!(a.mint, r.reserve_mint, MutavError::InvalidMint);
    require_plain_account(&a, err)?;
    let vault_authority = vault_authority_key(&r.key(), r.authority_bump)?;
    require!(
        ![vault_authority, r.operator, r.mutav_capital_wallet].contains(&a.owner)
            // The protocol admin, the pauser and the guardians.
            && !p.can_pause(&a.owner)
            && ![r.treasury_account, r.payments_account].contains(custody.key),
        MutavError::InvalidCustodyAccount
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct MoveToCustody<'info> {
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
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
        mut,
        seeds = [ASSET_STATE_SEED, reserve_config.key().as_ref(), EXTERNAL_SEED],
        bump = external.bump,
        constraint = external.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub external: Box<Account<'info, ExternalSlot>>,

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    /// The slot's pinned custody account.
    #[account(mut, address = external.custody_account @ MutavError::InvalidCustodyAccount)]
    pub custody_account: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA, seeds-checked; signs the transfer.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_move_to_custody(ctx: Context<MoveToCustody>, amount: u64) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(amount > 0, MutavError::InvalidParameter);
    let a = &ctx.accounts;
    require!(!a.protocol.is_paused(), MutavError::Paused);
    // The mint and the pinned account are screened at every move
    // (ADR 0027 A2): either may have changed since it was pinned.
    check_reserve_mint(&a.reserve_mint.to_account_info())?;
    check_custody(
        &a.protocol,
        &a.reserve_config,
        &a.custody_account.to_account_info(),
    )?;
    require!(!a.reserve.is_frozen(), MutavError::ReserveFrozen);
    require!(
        a.state.brs_balance >= amount,
        MutavError::InsufficientLiquidBalance
    );
    let now = Clock::get()?.unix_timestamp;
    let reserve = a.reserve_config.key();
    let custody_account = a.custody_account.key();

    let (reserve_before, custody_before) = (a.reserve.amount, a.custody_account.amount);
    vault_transfer(
        a.token_program.key(),
        a.reserve.to_account_info(),
        a.reserve_mint.to_account_info(),
        a.custody_account.to_account_info(),
        a.vault_authority.to_account_info(),
        &reserve,
        a.reserve_config.authority_bump,
        amount,
        a.reserve_mint.decimals,
    )?;
    ctx.accounts.reserve.reload()?;
    ctx.accounts.custody_account.reload()?;
    require!(
        reserve_before.checked_sub(amount) == Some(ctx.accounts.reserve.amount)
            && custody_before.checked_add(amount) == Some(ctx.accounts.custody_account.amount),
        MutavError::PostCpiCheckFailed
    );

    // Booked at the amount sent, at once (ADR 0043 d5). An empty slot holds
    // nothing a post could be stale about, so the first move starts its age.
    let x = &mut ctx.accounts.external;
    let state = &mut ctx.accounts.state;
    let value_before = x.value;
    if value_before == 0 {
        x.posted_at = now;
    }
    x.value = value_before
        .checked_add(amount)
        .ok_or(MutavError::MathOverflow)?;
    x.sent_total = x
        .sent_total
        .checked_add(amount)
        .ok_or(MutavError::MathOverflow)?;
    state.brs_balance -= amount; // checked above
    x.value_into(state, now);

    // After the move (ADR 0027 A7). Nothing more goes to a slot whose value
    // is stale or marked down, and the whole booked value must count, so
    // the move leaves NAV where it was.
    let rc = &ctx.accounts.reserve_config;
    x.require_fully_counted(state, rc.max_value_age_secs, now)?;
    let floor = settlement_floor(
        rc.min_settlement_bps(),
        state.brs_balance.saturating_add(x.value),
        state.provisions,
        rc.caps.max_claim_per_period,
    );
    require!(
        state.brs_balance >= floor,
        MutavError::SettlementFloorBreached
    );
    // The coverage gate counts the external portion at its haircut.
    let sol = coverage_snapshot(rc, &ctx.accounts.protocol, state)?;
    require!(!sol.under_covered(), MutavError::UnderCovered);

    let (value_after, brs_balance_after) = (x.value, state.brs_balance);
    emit_event!(
        ctx,
        ExternalMoved {
            reserve,
            ts: now,
            direction: EXTERNAL_OUT,
            custody_account,
            amount,
            value_before,
            value_after,
            brs_balance_after,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct ReturnFromCustody<'info> {
    /// The custody account's token authority (its owner or a delegate): the
    /// token program checks it.
    pub authority: Signer<'info>,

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

    #[account(
        mut,
        seeds = [ASSET_STATE_SEED, reserve_config.key().as_ref(), EXTERNAL_SEED],
        bump = external.bump,
        constraint = external.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub external: Box<Account<'info, ExternalSlot>>,

    /// Only the pinned custody account returns: money from anywhere else is
    /// unsolicited (ADR 0024).
    #[account(mut, address = external.custody_account @ MutavError::InvalidCustodyAccount)]
    pub custody_account: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,
}

pub fn handle_return_from_custody(ctx: Context<ReturnFromCustody>, amount: u64) -> Result<()> {
    require!(amount > 0, MutavError::InvalidParameter);
    let a = &ctx.accounts;
    let reserve_before = a.reserve.amount;
    transfer_checked(
        CpiContext::new(
            a.token_program.key(),
            TransferChecked {
                from: a.custody_account.to_account_info(),
                mint: a.reserve_mint.to_account_info(),
                to: a.reserve.to_account_info(),
                authority: a.authority.to_account_info(),
            },
        ),
        amount,
        a.reserve_mint.decimals,
    )?;
    ctx.accounts.reserve.reload()?;
    // The amount that arrived, measured on `reserve` (ADR 0043 d5).
    let received = ctx
        .accounts
        .reserve
        .amount
        .checked_sub(reserve_before)
        .ok_or(MutavError::PostCpiCheckFailed)?;
    require!(received == amount, MutavError::PostCpiCheckFailed);

    let now = Clock::get()?.unix_timestamp;
    let x = &mut ctx.accounts.external;
    let state = &mut ctx.accounts.state;
    let value_before = x.value;
    // Floored at 0: a return above the booked value is a gain already in
    // the settlement asset. It is not a verified inflow, so the NAV-move
    // guard measures it.
    x.value = value_before.saturating_sub(received);
    x.returned_total = x
        .returned_total
        .checked_add(received)
        .ok_or(MutavError::MathOverflow)?;
    state.brs_balance = state
        .brs_balance
        .checked_add(received)
        .ok_or(MutavError::MathOverflow)?;
    x.value_into(state, now);

    let (value_after, brs_balance_after) = (x.value, state.brs_balance);
    let reserve = ctx.accounts.reserve_config.key();
    let custody_account = ctx.accounts.custody_account.key();
    emit_event!(
        ctx,
        ExternalMoved {
            reserve,
            ts: now,
            direction: EXTERNAL_BACK,
            custody_account,
            amount: received,
            value_before,
            value_after,
            brs_balance_after,
        }
    );
    Ok(())
}
