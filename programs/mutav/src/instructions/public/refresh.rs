//! `refresh()` (spec §5.8, §6, §7). Anyone. Values the reserve's asset
//! slots, detects frozen reserve token accounts, recomputes and publishes
//! the spec §4 quantities, runs the NAV-move guard and sets `mode`. Its
//! remaining accounts go through `split_adapter_accounts`: the reserve's
//! external slot, if it has one (ADR 0043).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::{Coverage, CoverageInputs},
    errors::MutavError,
    events::{FulfilHaltRaised, ModeChanged, ReserveFrozenDetected, StateRefreshed},
    pricing::{guard_nav, nav_move_exceeds, published_nav},
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct Refresh<'info> {
    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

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

    /// The four reserve token accounts (spec §3.3), for freeze detection.
    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(seeds = [PENDING_DEPOSITS_SEED, reserve_config.key().as_ref()], bump)]
    pub pending_deposits: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(seeds = [PENDING_REDEMPTIONS_SEED, reserve_config.key().as_ref()], bump)]
    pub pending_redemptions: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(seeds = [CLAIMS_SEED, reserve_config.key().as_ref()], bump)]
    pub claims: Box<InterfaceAccount<'info, TokenAccount>>,
}

pub fn handle_refresh(ctx: Context<Refresh>) -> Result<()> {
    let clock = Clock::get()?;
    let now = clock.unix_timestamp;
    // The asset slots are valued first, into the cached totals
    // (ADR 0041 d6, d8): a stale, marked-down or zero slot counts less or
    // nothing, and never stops this instruction.
    crate::instructions::capital::split_adapter_accounts(
        &ctx.accounts.reserve_config,
        &mut ctx.accounts.state,
        ctx.remaining_accounts,
        now,
    )?;
    let reserve_config = &ctx.accounts.reserve_config;
    let config_key = reserve_config.key();

    // 1. Frozen reserve token accounts: reported, and a frozen `reserve`
    // does not count in `stable_assets` (fail closed). The tracked
    // `brs_balance` is unchanged.
    let a = &ctx.accounts;
    let frozen = [
        (&a.reserve, true),
        (&a.pending_deposits, false),
        (&a.pending_redemptions, false),
        (&a.claims, false),
    ]
    .map(|(account, counts)| (account.is_frozen(), account.key(), counts));
    let mut reserve_frozen = false;
    for (is_frozen, token_account, counts) in frozen {
        if is_frozen {
            reserve_frozen |= counts;
            emit_event!(
                ctx,
                ReserveFrozenDetected {
                    reserve: config_key,
                    ts: now,
                    token_account,
                }
            );
        }
    }

    // 2. The spec §4 quantities, with the asset slots' totals (ADR 0041
    // d6): at par in NAV, at their haircut in the coverage gate.
    let state = &ctx.accounts.state;
    let (held_par, held_haircut) = state.held(now, reserve_config.max_value_age_secs);
    let sol = Coverage::compute(&CoverageInputs {
        brs_balance: if reserve_frozen { 0 } else { state.brs_balance },
        held_par,
        held_haircut,
        settlement_floor: 0,
        remaining_cover_total: state.remaining_cover_total,
        coverage_ratio_bps: reserve_config.c_eff(&ctx.accounts.protocol),
        provisions: state.provisions,
        stress_buffer: reserve_config.caps.stress_buffer,
    })?;
    let nav = published_nav(sol.net_assets, state.shares_outstanding)?;

    let max_nav_move_bps = reserve_config.caps.max_nav_move_bps;
    let state = &mut ctx.accounts.state;

    // 3. NAV-move guard (spec §7): measured against the guard's baseline
    // (ADR 0038 d4), net of the NAV per share that verified inflows added
    // since it was anchored (ADR 0017), so guarantee fees and swept income
    // never trip it, even when fills changed the share count in between.
    // `refresh` never moves the baseline or resets the inflows: only a
    // protocol-admin fill inside its `nav_bounds` and `clear_fulfil_halt`
    // re-anchor it, so `[file_claim, refresh] × n` cannot walk NAV past the
    // bound (#140). A frozen reserve counted as 0 is a measured move, and so
    // is the thaw. Only the admin's `clear_fulfil_halt` clears the flag
    // (ADR 0015).
    let (prev_nav, inflow) = (state.nav_per_share, state.inflow_nav);
    let baseline = state.nav_guard_baseline;
    let moved_nav = guard_nav(nav, inflow);
    let exceeded = nav_move_exceeds(baseline, moved_nav, max_nav_move_bps);
    let raised = exceeded && !state.fulfil_halted;
    if exceeded {
        state.fulfil_halted = true;
    }

    // 4. Mode (spec §6).
    let (from, to) = (state.mode, sol.mode());

    state.coverage_required = sol.coverage_required;
    state.nav_per_share = nav;
    state.mode = to;
    state.last_refresh_ts = now;
    state.last_refresh_slot = clock.slot;
    let (provisions, shares_outstanding, fulfil_halted) = (
        state.provisions,
        state.shares_outstanding,
        state.fulfil_halted,
    );
    if raised {
        emit_event!(
            ctx,
            FulfilHaltRaised {
                reserve: config_key,
                ts: now,
                prev_nav_per_share: baseline,
                guard_nav: moved_nav,
                inflow_nav: inflow,
                max_nav_move_bps,
                source: HALT_SOURCE_REFRESH,
            }
        );
    }

    if from != to {
        emit_event!(
            ctx,
            ModeChanged {
                reserve: config_key,
                ts: now,
                from,
                to,
                deficit: sol.deficit(),
            }
        );
    }
    emit_event!(
        ctx,
        StateRefreshed {
            reserve: config_key,
            ts: now,
            stable_assets: sol.stable_assets,
            coverage_required: sol.coverage_required,
            surplus: sol.surplus,
            provisions,
            nav_per_share: nav,
            mode: to,
            prev_nav_per_share: prev_nav,
            inflow_nav: inflow,
            guard_nav: moved_nav,
            shares_outstanding,
            net_assets: sol.net_assets,
            fulfil_halted,
        }
    );
    Ok(())
}
