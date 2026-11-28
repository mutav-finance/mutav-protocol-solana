//! `adjust_cover(id, args)` (spec §5.2; ADR 0032): the lease's yearly rent
//! adjustment raises the guarantee's covers. Increase only, each leg within
//! `caps.max_cover_adjust_bps`, at most once a year, coverage-gated like
//! `register_guarantee`.

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::CoverAdjusted,
    instructions::operator::coverage_snapshot,
    state::{Guarantee, VaultConfig, VaultState},
};

/// The new absolute covers and the new salted commitment to the lease, the
/// guarantee contract and the adjustment notice (ADR 0032 decision 7).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct AdjustCoverArgs {
    pub default_cover: u64,
    pub exit_cover: u64,
    pub refs_hash: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(id: [u8; 32])]
pub struct AdjustCover<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [CONFIG_SEED, config.reserve_mint.as_ref()],
        bump = config.bump,
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub config: Box<Account<'info, VaultConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        mut,
        seeds = [GUARANTEE_SEED, config.key().as_ref(), id.as_ref()],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// Read for its freeze state, as in `register_guarantee` (ADR 0020).
    #[account(seeds = [RESERVE_SEED, config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,
}

/// `⌊cover × (10,000 + cap_bps) / 10,000⌋`: the most one adjustment may set a
/// leg to, rounded down (the reserve's favour).
pub fn max_adjusted_cover(cover: u64, cap_bps: u16) -> Result<u64> {
    let v = (cover as u128)
        .checked_mul(BPS_DENOMINATOR as u128 + cap_bps as u128)
        .ok_or(MutavError::MathOverflow)?
        / BPS_DENOMINATOR as u128;
    u64::try_from(v).map_err(|_| error!(MutavError::MathOverflow))
}

pub fn handle_adjust_cover(
    ctx: Context<AdjustCover>,
    id: [u8; 32],
    args: AdjustCoverArgs,
) -> Result<()> {
    let config = &ctx.accounts.config;
    let state = &mut ctx.accounts.state;

    // Rule 1: the entry checks of `register_guarantee`; this adds liability.
    require!(!config.paused, MutavError::Paused);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    require!(!ctx.accounts.reserve.is_frozen(), MutavError::ReserveFrozen);
    let before = coverage_snapshot(config, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // Rule 2: in good standing. A paid claim proves a delinquency; a change
    // reported after one is not taken (ADR 0032).
    let g = &mut ctx.accounts.guarantee;
    require!(g.status == GUARANTEE_ACTIVE, MutavError::GuaranteeNotActive);
    require!(g.open_claims == 0, MutavError::OpenClaims);
    require!(
        g.default_paid == 0 && g.exit_paid == 0,
        MutavError::GuaranteeHasPayments
    );

    // Rule 3: the admin has posted an index.
    let cap = config.caps.max_cover_adjust_bps;
    require!(cap > 0, MutavError::CoverAdjustmentOff);

    // Rule 4: once a year.
    let now = Clock::get()?.unix_timestamp;
    let last = if g.cover_adjusted_at != 0 {
        g.cover_adjusted_at
    } else {
        g.registered_at
    };
    let next = last
        .checked_add(COVER_ADJUST_INTERVAL_SECS)
        .ok_or(MutavError::MathOverflow)?;
    require!(now >= next, MutavError::CoverAdjustTooSoon);

    // Rule 5: per leg, increase only, within the cap; the total goes up.
    for (old, new) in [
        (g.default_cover, args.default_cover),
        (g.exit_cover, args.exit_cover),
    ] {
        require!(
            old <= new && new <= max_adjusted_cover(old, cap)?,
            MutavError::CoverAdjustmentOutOfBounds
        );
    }
    let old_total = g
        .default_cover
        .checked_add(g.exit_cover)
        .ok_or(MutavError::MathOverflow)?;
    let new_total = args
        .default_cover
        .checked_add(args.exit_cover)
        .ok_or(MutavError::MathOverflow)?;
    require!(
        new_total > old_total,
        MutavError::CoverAdjustmentOutOfBounds
    );
    let delta = new_total - old_total;

    // Rule 6: the per-guarantee cap.
    require!(
        new_total <= config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 7: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(delta)
        .ok_or(MutavError::MathOverflow)?;
    let coverage_after = coverage_required(
        cover_total_after,
        config.coverage_ratio_bps,
        state.provisions,
        config.caps.stress_buffer,
    )?;
    require!(
        coverage_after <= before.stable_assets,
        MutavError::InsufficientFreeCapital
    );

    // Effects, in place (spec §14.2 R6).
    let (old_default_cover, old_exit_cover, old_refs_hash) =
        (g.default_cover, g.exit_cover, g.refs_hash);
    g.default_cover = args.default_cover;
    g.exit_cover = args.exit_cover;
    g.refs_hash = args.refs_hash;
    g.cover_adjusted_at = now;
    state.remaining_cover_total = cover_total_after;
    state.coverage_required = coverage_after;

    emit_event!(
        ctx,
        CoverAdjusted {
            config: config.key(),
            ts: now,
            id,
            old_refs_hash,
            refs_hash: args.refs_hash,
            old_default_cover,
            old_exit_cover,
            default_cover: args.default_cover,
            exit_cover: args.exit_cover,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_adjusted_cover_rounds_down() {
        assert_eq!(max_adjusted_cover(10_000, 450).unwrap(), 10_450);
        // 999 × 1.0001 = 999.0999 → 999.
        assert_eq!(max_adjusted_cover(999, 1).unwrap(), 999);
        assert_eq!(max_adjusted_cover(0, 5_000).unwrap(), 0);
        assert!(max_adjusted_cover(u64::MAX, 1).is_err());
    }
}
