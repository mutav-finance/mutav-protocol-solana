//! `fulfil_deposits(count, nav_bounds)` (spec §5.5; ADR 0023). Admin. Strict FIFO from
//! `deposit_head`, priced at the NAV at fulfil. Allowed in under-coverage: it
//! is the recapitalization path (ADR 0008). Refused while the reserve is
//! underwater (`ReserveUnderwater`, ADR 0022) and across a NAV move the guard
//! would halt (inline guard, ADR 0023), and while a raise of the external
//! slot's value is pending (`ExternalRaisePending`) or the slot's booked
//! value does not fully count (`ExternalValueStale`, `ExternalMarkedDown`,
//! `ExternalCapExceeded`; ADR 0043). The first shares seed the guard's
//! baseline.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::instructions::admin::refuse_advance_nonce;
use crate::instructions::capital::reanchor_guard;
use crate::instructions::vault_transfer;
use crate::{
    constants::*,
    errors::MutavError,
    events::{DepositFilled, DepositsFulfilled},
    instructions::capital::{
        deposit_request_address, load_slot, require_nav_within_guard, require_not_underwater,
        split_adapter_accounts, store, NavBounds, Slot,
    },
    instructions::operator::coverage_snapshot,
    math::{conversion_nav, shares_for},
    state::{DepositRequest, ProtocolConfig, ReserveConfig, VaultState},
};

/// Remaining accounts: the `DepositRequest` PDAs from `deposit_head`, in
/// `seq` order, writable.
#[event_cpi]
#[derive(Accounts)]
pub struct FulfilDeposits<'info> {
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
        constraint = admin.key() == protocol.admin @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(mut, seeds = [PENDING_DEPOSITS_SEED, reserve_config.key().as_ref()], bump)]
    pub pending_deposits: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA that owns both token accounts; signs the move.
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

pub fn handle_fulfil_deposits(
    ctx: Context<FulfilDeposits>,
    count: u8,
    nav_bounds: NavBounds,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    // The asset slots are valued first, so the batch is priced on a current
    // value (ADR 0041 d6); the accounts after them are the requests.
    let now = Clock::get()?.unix_timestamp;
    let (slot, requests) = split_adapter_accounts(
        &ctx.accounts.reserve_config,
        &mut ctx.accounts.state,
        ctx.remaining_accounts,
        now,
    )?;
    // No deposit is filled while a raise of the external value is pending
    // (ADR 0043): a known raise is not sold at the price before it.
    // Nor while part of the booked value does not count: it can come back,
    // at once when a post confirms it, and the new shares would take part.
    if let Some(x) = &slot {
        require!(!x.raise_pending(), MutavError::ExternalRaisePending);
        x.require_fully_counted(
            &ctx.accounts.state,
            ctx.accounts.reserve_config.max_value_age_secs,
            now,
        )?;
    }
    let reserve_config = &ctx.accounts.reserve_config;
    let state = &ctx.accounts.state;
    nav_bounds.validate()?;
    require!(
        count > 0 && count <= MAX_FULFIL_BATCH,
        MutavError::InvalidParameter
    );

    // Rules, in the spec's order. Under-coverage is allowed (ADR 0008).
    require!(!ctx.accounts.protocol.is_paused(), MutavError::Paused);
    require!(
        ctx.accounts.reserve_config.disabled_ops & DISABLED_OP_DEPOSITS == 0,
        MutavError::DepositsStopped
    );
    require!(!state.fulfil_halted, MutavError::FulfilHalted);
    let before = coverage_snapshot(reserve_config, &ctx.accounts.protocol, state)?;
    require_not_underwater(state.shares_outstanding, before.net_assets)?;
    require_nav_within_guard(
        state,
        before.net_assets,
        reserve_config.caps.max_nav_move_bps,
    )?;

    let config_key = reserve_config.key();
    let next_seq = state.next_deposit_seq;
    let mut seq = state.deposit_head;
    let mut shares_outstanding = state.shares_outstanding;
    let mut net_assets = before.net_assets;
    let (mut fills, mut total_assets, mut total_shares) = (0u8, 0u64, 0u64);
    let (mut from_seq, mut to_seq, mut batch_nav) = (0u64, 0u64, 0u64);

    let mut filled: Vec<DepositFilled> = Vec::with_capacity(count as usize);
    let mut blocked: Option<MutavError> = None;
    for info in requests.iter() {
        if seq >= next_seq || fills >= count {
            break;
        }
        let expected = deposit_request_address(&config_key, seq);
        // Not the PDA of the current seq (ADR 0038 d8, #139): skipped, as
        // `advance_queue_head` does; `seq` moves only on a match, so FIFO
        // holds and a head cancel under the time lock cannot revert the batch.
        if *info.key != expected {
            continue;
        }
        if let Slot::Open(mut r) = load_slot::<DepositRequest>(info, &expected)? {
            require!(r.is_supported(), MutavError::UnsupportedVersion);
            require!(
                r.seq == seq && r.reserve_config == config_key,
                MutavError::QueueOrderViolation
            );
            if r.status == DEPOSIT_PENDING {
                // Priced at the NAV at fulfil, after the earlier fills.
                let nav = conversion_nav(shares_outstanding, net_assets)?;
                nav_bounds.check(nav)?;
                // A conversion that does not fit `u64` stops the batch at this
                // request, like the zero-share case (ADR 0038 d9, #144).
                let Ok(shares) = shares_for(r.assets, shares_outstanding, net_assets) else {
                    blocked = Some(MutavError::MathOverflow);
                    break;
                };
                if shares == 0 {
                    // Would mint nothing at this NAV: no fill, the BRS stays
                    // pending. The batch stops at this request.
                    blocked = Some(MutavError::RequestTooSmall);
                    break;
                }
                // The owner's price limit: the batch stops at this request,
                // which stays pending (no fill, no skip).
                if shares < r.min_shares_out {
                    blocked = Some(MutavError::PriceLimitNotMet);
                    break;
                }
                r.shares_out = shares;
                r.nav_at_fulfil = nav;
                r.fulfilled_at = now;
                r.status = DEPOSIT_FULFILLED;
                store(info, &r)?;

                if fills == 0 {
                    from_seq = seq;
                    batch_nav = nav;
                }
                to_seq = seq;
                fills += 1;
                total_assets = total_assets
                    .checked_add(r.assets)
                    .ok_or(MutavError::MathOverflow)?;
                total_shares = total_shares
                    .checked_add(shares)
                    .ok_or(MutavError::MathOverflow)?;
                net_assets = net_assets
                    .checked_add(r.assets)
                    .ok_or(MutavError::MathOverflow)?;
                shares_outstanding = shares_outstanding
                    .checked_add(shares)
                    .ok_or(MutavError::MathOverflow)?;
                filled.push(DepositFilled {
                    reserve: config_key,
                    event_seq: 0,
                    ts: now,
                    owner: r.owner,
                    seq,
                    assets: r.assets,
                    shares,
                    nav,
                    shares_outstanding_after: shares_outstanding,
                    net_assets_after: net_assets,
                });
            }
            // A fulfilled (unclaimed) or parked (ADR 0030) request is dead
            // for the queue: skipped, never filled.
        }
        // A closed seq passes the skip proof.
        seq += 1;
    }

    // A batch that stops at a request (price limit, or zero shares) before
    // any fill fails, so the admin sees why; after some fills it succeeds up
    // to that request.
    if fills == 0 {
        if let Some(e) = blocked {
            return Err(e.into());
        }
    }

    // TVL cap on the whole batch, on total assets at par (ADR 0041 d6).
    let tvl_after = (before.total_assets as u128) + (total_assets as u128);
    require!(
        tvl_after <= reserve_config.caps.max_tvl as u128,
        MutavError::TvlCapExceeded
    );

    if total_assets > 0 {
        require!(
            !ctx.accounts.pending_deposits.is_frozen() && !ctx.accounts.reserve.is_frozen(),
            MutavError::ReserveFrozen
        );
        vault_transfer(
            ctx.accounts.token_program.key(),
            ctx.accounts.pending_deposits.to_account_info(),
            ctx.accounts.reserve_mint.to_account_info(),
            ctx.accounts.reserve.to_account_info(),
            ctx.accounts.vault_authority.to_account_info(),
            &config_key,
            reserve_config.authority_bump,
            total_assets,
            ctx.accounts.reserve_mint.decimals,
        )?;
    }

    let state = &mut ctx.accounts.state;
    state.brs_balance = state
        .brs_balance
        .checked_add(total_assets)
        .ok_or(MutavError::MathOverflow)?;
    state.pending_deposits_total = state
        .pending_deposits_total
        .checked_sub(total_assets)
        .ok_or(MutavError::MathOverflow)?;
    state.shares_outstanding = shares_outstanding;
    state.deposit_head = seq;
    state.deposited_assets_total = state
        .deposited_assets_total
        .checked_add(total_assets)
        .ok_or(MutavError::MathOverflow)?;
    state.minted_shares_total = state
        .minted_shares_total
        .checked_add(total_shares)
        .ok_or(MutavError::MathOverflow)?;
    state.unclaimed_shares = state
        .unclaimed_shares
        .checked_add(total_shares)
        .ok_or(MutavError::MathOverflow)?;
    if fills > 0 {
        reanchor_guard(state, net_assets)?;
    }
    let (deposited_assets_total, minted_shares_total) =
        (state.deposited_assets_total, state.minted_shares_total);

    for e in filled {
        emit_event!(ctx, e);
    }
    if fills > 0 {
        emit_event!(
            ctx,
            DepositsFulfilled {
                reserve: config_key,
                ts: now,
                from_seq,
                to_seq,
                assets: total_assets,
                shares: total_shares,
                nav: batch_nav,
                deposited_assets_total,
                minted_shares_total,
            }
        );
    }
    Ok(())
}
