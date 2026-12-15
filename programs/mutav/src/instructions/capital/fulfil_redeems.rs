//! `fulfil_redeems(count, max_assets, nav_bounds)` (spec §5.5; ADR 0023).
//! Admin. Strict FIFO from
//! `redeem_head`, out of `free_capital` and `liquid_budget` only, whole fills
//! each at its own NAV. While an asset slot holds value, `liquid_budget`
//! keeps the settlement floor back (ADR 0041 d5), not only the provisions. Refused while the reserve is underwater
//! (`ReserveUnderwater`, ADR 0022) and across a NAV move the guard would halt
//! (inline guard, ADR 0023). A head worth 0 BRS is never filled (ADR 0029);
//! the last shares out clear the guard's baseline.

use anchor_lang::prelude::*;
use anchor_spl::{
    token::Token,
    token_interface::{burn, Burn, Mint, TokenAccount, TokenInterface},
};

use crate::instructions::admin::refuse_advance_nonce;
use crate::instructions::capital::reanchor_guard;
use crate::instructions::vault_transfer;
use crate::{
    constants::*,
    coverage::{settlement_floor, Coverage, CoverageInputs},
    errors::MutavError,
    events::{RedeemFilled, RedeemsFulfilled},
    instructions::capital::{
        load_slot, redeem_request_address, require_nav_within_guard, require_not_underwater,
        split_adapter_accounts, store, NavBounds, Slot,
    },
    math::{assets_for, conversion_nav},
    state::{ProtocolConfig, RedeemRequest, ReserveConfig, VaultState},
};

/// Remaining accounts: the `RedeemRequest` PDAs from `redeem_head`, in `seq`
/// order, writable.
#[event_cpi]
#[derive(Accounts)]
pub struct FulfilRedeems<'info> {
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

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [CLAIMS_SEED, reserve_config.key().as_ref()], bump)]
    pub claims: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [PENDING_REDEMPTIONS_SEED, reserve_config.key().as_ref()], bump)]
    pub pending_redemptions: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, address = reserve_config.share_mint @ MutavError::InvalidMint)]
    pub share_mint: Box<InterfaceAccount<'info, Mint>>,

    /// CHECK: data-less PDA that owns the token accounts; signs the moves.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,

    pub share_token_program: Program<'info, Token>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// The error for a call that fills nothing: `InsufficientLiquidBalance` when
/// `liquid_budget` was the binding term of the budget, else
/// `InsufficientFreeCapital` (spec §5.5). With BRS only, `liquid_budget ≥
/// free_capital` holds at any `c`, because `coverage_required` includes the
/// provisions by construction (`max(ceil(c × remaining_cover_total),
/// provisions)`, ADR 0016), so the liquid term binds only once an asset
/// slot holds value: then `liquid_budget` keeps the settlement floor back
/// (ADR 0041 d5).
pub fn nothing_filled_error(admin_left: u64, free_capital: u64, liquid_budget: u64) -> MutavError {
    if liquid_budget < free_capital && liquid_budget < admin_left {
        MutavError::InsufficientLiquidBalance
    } else {
        MutavError::InsufficientFreeCapital
    }
}

/// One fill, for the per-fill event.
struct Fill {
    owner: Pubkey,
    seq: u64,
    shares: u64,
    assets: u64,
    nav: u64,
}

pub fn handle_fulfil_redeems(
    ctx: Context<FulfilRedeems>,
    count: u8,
    max_assets: u64,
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
    let reserve_config = &ctx.accounts.reserve_config;
    let state = &ctx.accounts.state;
    nav_bounds.validate()?;

    // Rules, in the spec's order.
    require!(!ctx.accounts.protocol.is_paused(), MutavError::Paused);
    require!(
        count > 0 && count <= MAX_FULFIL_BATCH,
        MutavError::InvalidParameter
    );
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    require!(!state.fulfil_halted, MutavError::FulfilHalted);

    // The asset slots' totals hold for the whole batch (ADR 0041 d6).
    let (held_par, held_haircut) = state.held(now, reserve_config.max_value_age_secs);
    // The settlement floor (ADR 0041 d5) applies while a slot holds value,
    // even a value that counts 0 (stale, marked down or over its cap): the
    // assets are still outside the reserve. It is measured before each
    // fill; a fill lowers total assets, so the floor after it is never
    // higher. `pay_claim` never reads it.
    let floor_applies = slot.is_some_and(|x| x.value > 0);
    let snapshot = |brs_balance: u64| {
        let floor = if floor_applies {
            settlement_floor(
                reserve_config.min_settlement_bps(),
                brs_balance.saturating_add(held_par),
                state.provisions,
                reserve_config.caps.max_claim_per_period,
            )
        } else {
            0
        };
        Coverage::compute(&CoverageInputs {
            brs_balance,
            held_par,
            held_haircut,
            settlement_floor: floor,
            remaining_cover_total: state.remaining_cover_total,
            coverage_ratio_bps: reserve_config.c_eff(&ctx.accounts.protocol),
            provisions: state.provisions,
            stress_buffer: reserve_config.caps.stress_buffer,
        })
    };
    let start = snapshot(state.brs_balance)?;
    require!(!start.under_covered(), MutavError::UnderCovered);
    require_not_underwater(state.shares_outstanding, start.net_assets)?;
    require_nav_within_guard(
        state,
        start.net_assets,
        reserve_config.caps.max_nav_move_bps,
    )?;

    let config_key = reserve_config.key();
    let next_seq = state.next_redeem_seq;
    let mut seq = state.redeem_head;
    let mut brs_balance = state.brs_balance;
    let mut shares_outstanding = state.shares_outstanding;
    let (mut paid, mut burned) = (0u64, 0u64);
    let mut fills: Vec<Fill> = Vec::with_capacity(count as usize);
    let mut blocked: Option<MutavError> = None;

    for info in requests.iter() {
        if seq >= next_seq || fills.len() >= count as usize {
            break;
        }
        let expected = redeem_request_address(&config_key, seq);
        // Not the PDA of the current seq: skipped (ADR 0038 d8, #139).
        if *info.key != expected {
            continue;
        }
        let mut r = match load_slot::<RedeemRequest>(info, &expected)? {
            // A closed seq passes the skip proof.
            Slot::Closed => {
                seq += 1;
                continue;
            }
            Slot::Open(r) => r,
        };
        require!(r.is_supported(), MutavError::UnsupportedVersion);
        require!(
            r.seq == seq && r.reserve_config == config_key,
            MutavError::QueueOrderViolation
        );
        if r.status != REDEEM_PENDING {
            // Filled, or parked by the admin (ADR 0030): dead for the queue,
            // skipped, never filled.
            seq += 1;
            continue;
        }

        // The live head. Budget recomputed before every fill.
        let sol = snapshot(brs_balance)?;
        let admin_left = max_assets - paid; // paid ≤ max_assets by construction
        let budget = admin_left.min(sol.free_capital).min(sol.liquid_budget);
        let value = assets_for(r.shares, shares_outstanding, sol.net_assets)?;
        if value == 0 {
            // Worth nothing at this NAV: no fill, as every reference refuses
            // a zero output (ADR 0029). The batch stops with the head
            // untouched; the owner or the admin cancels it (ADR 0023).
            blocked = Some(MutavError::RequestTooSmall);
            break;
        }
        if value > budget {
            // Whole fills only (ADR 0019): a head that does not fit stops the
            // batch and is left untouched.
            blocked = Some(nothing_filled_error(
                admin_left,
                sol.free_capital,
                sol.liquid_budget,
            ));
            break;
        }

        // The owner's price limit: the batch stops at this request, which
        // stays pending (no fill, no skip).
        if value < r.min_assets_out {
            blocked = Some(MutavError::PriceLimitNotMet);
            break;
        }

        // Whole fill at the NAV of this fill, inside the admin's bounds.
        let nav = conversion_nav(shares_outstanding, sol.net_assets)?;
        nav_bounds.check(nav)?;
        let shares = r.shares;
        r.shares_filled = shares;
        r.assets_out = value;
        r.nav_at_fill = nav;
        r.filled_at = now;
        r.status = REDEEM_FILLED;
        store(info, &r)?;

        fills.push(Fill {
            owner: r.owner,
            seq,
            shares,
            assets: value,
            nav,
        });
        paid += value; // value ≤ admin_left
        burned = burned.checked_add(shares).ok_or(MutavError::MathOverflow)?;
        brs_balance -= value; // value ≤ liquid_budget ≤ brs_balance
        shares_outstanding = shares_outstanding
            .checked_sub(shares)
            .ok_or(MutavError::MathOverflow)?;
        // A completed request: the head moves past it.
        seq += 1;
    }

    // A call that fills nothing fails, so an empty batch is never recorded.
    if fills.is_empty() {
        return Err(blocked.unwrap_or(MutavError::QueueOrderViolation).into());
    }

    require!(
        !ctx.accounts.reserve.is_frozen() && !ctx.accounts.claims.is_frozen(),
        MutavError::ReserveFrozen
    );
    let authority_seeds: &[&[u8]] = &[
        AUTHORITY_SEED,
        config_key.as_ref(),
        &[reserve_config.authority_bump],
    ];
    burn(
        CpiContext::new_with_signer(
            ctx.accounts.share_token_program.key(),
            Burn {
                mint: ctx.accounts.share_mint.to_account_info(),
                from: ctx.accounts.pending_redemptions.to_account_info(),
                authority: ctx.accounts.vault_authority.to_account_info(),
            },
            &[authority_seeds],
        ),
        burned,
    )?;
    vault_transfer(
        ctx.accounts.token_program.key(),
        ctx.accounts.reserve.to_account_info(),
        ctx.accounts.reserve_mint.to_account_info(),
        ctx.accounts.claims.to_account_info(),
        ctx.accounts.vault_authority.to_account_info(),
        &config_key,
        reserve_config.authority_bump,
        paid,
        ctx.accounts.reserve_mint.decimals,
    )?;

    let idle_free_capital = snapshot(brs_balance)?.free_capital;
    let state = &mut ctx.accounts.state;
    state.brs_balance = brs_balance;
    state.claimable_assets_total = state
        .claimable_assets_total
        .checked_add(paid)
        .ok_or(MutavError::MathOverflow)?;
    state.shares_outstanding = shares_outstanding;
    // A fill re-anchors the guard (ADR 0038 d4). The locked shares never
    // leave, so the supply never reaches zero (ADR 0038 d1).
    let net_after = Coverage::compute(&CoverageInputs {
        brs_balance,
        held_par,
        held_haircut,
        settlement_floor: 0,
        remaining_cover_total: state.remaining_cover_total,
        coverage_ratio_bps: ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        provisions: state.provisions,
        stress_buffer: ctx.accounts.reserve_config.caps.stress_buffer,
    })?
    .net_assets;
    reanchor_guard(state, net_after)?;
    state.pending_redeem_shares = state
        .pending_redeem_shares
        .checked_sub(burned)
        .ok_or(MutavError::MathOverflow)?;
    state.redeem_head = seq;
    state.redeemed_shares_total = state
        .redeemed_shares_total
        .checked_add(burned)
        .ok_or(MutavError::MathOverflow)?;
    state.redeemed_assets_total = state
        .redeemed_assets_total
        .checked_add(paid)
        .ok_or(MutavError::MathOverflow)?;
    let (redeemed_shares_total, redeemed_assets_total) =
        (state.redeemed_shares_total, state.redeemed_assets_total);

    for x in &fills {
        emit_event!(
            ctx,
            RedeemFilled {
                reserve: config_key,
                ts: now,
                owner: x.owner,
                seq: x.seq,
                shares: x.shares,
                assets: x.assets,
                nav: x.nav,
            }
        );
    }
    let (first, last) = (&fills[0], &fills[fills.len() - 1]);
    emit_event!(
        ctx,
        RedeemsFulfilled {
            reserve: config_key,
            ts: now,
            from_seq: first.seq,
            to_seq: last.seq,
            shares: burned,
            assets: paid,
            nav: last.nav,
            idle_free_capital,
            redeemed_shares_total,
            redeemed_assets_total,
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_binding_term_names_the_error() {
        use MutavError::*;
        let e = |a, f, l| nothing_filled_error(a, f, l) as u32;
        assert_eq!(e(100, 50, 40), InsufficientLiquidBalance as u32);
        assert_eq!(e(100, 40, 50), InsufficientFreeCapital as u32);
        // A tie, or the admin limit binding, reports free capital.
        assert_eq!(e(100, 40, 40), InsufficientFreeCapital as u32);
        assert_eq!(e(10, 40, 30), InsufficientFreeCapital as u32);
    }
}
