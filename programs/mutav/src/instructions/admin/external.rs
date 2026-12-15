//! The external holdings slot (ADR 0043; spec §3.9, §5.7): assets in
//! custody outside the program, counted at a value the protocol admin posts
//! and a third party attests, within bounds.
//!
//! - `add_external_slot`: the protocol admin creates the reserve's one
//!   external slot, inert (every bound 0, value 0). It moves nothing and
//!   counts nothing.
//! - `set_external_bounds(bounds)`: the protocol admin tightens the bounds
//!   at once. A loosening is refused (`LooseningNeedsDelay`) and goes
//!   through `propose_config_change` (`PendingParam::ExternalBounds`).
//!
//! The slot is built inert: nothing is usable until the founders set its
//! bounds, the settlement floor (`max_held_bps`) and `max_value_age_secs`,
//! each through the config delay with veto.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::{ExternalBoundsSet, ExternalSlotAdded},
    instructions::admin::refuse_advance_nonce,
    state::{ExternalBounds, ExternalSlot, ProtocolConfig, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
pub struct AddExternalSlot<'info> {
    pub admin: Signer<'info>,

    /// Pays the slot account's rent.
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        mut,
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    /// The reserve's event log (ADR 0036 decision 14a).
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        init,
        payer = payer,
        space = EXTERNAL_SLOT_SIZE,
        seeds = [ASSET_STATE_SEED, reserve_config.key().as_ref(), EXTERNAL_SEED],
        bump,
    )]
    pub external: Box<Account<'info, ExternalSlot>>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_add_external_slot(ctx: Context<AddExternalSlot>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    // One slot per reserve in this binary, and it is the external one.
    let rc = &mut ctx.accounts.reserve_config;
    require!(
        rc.adapter_count == 0 && rc.adapter_bitmap == 0,
        MutavError::FeatureNotSupported
    );
    // Slot 1 is bit 0 of the bitmap (ADR 0041 d3).
    rc.adapter_count = 1;
    rc.adapter_bitmap = 1;
    let reserve = rc.key();

    // `init` zeroed the account: every bound, the value and the custody
    // account start inert.
    let x = &mut ctx.accounts.external;
    x.version = PROGRAM_LAYOUT_VERSION;
    x.bump = ctx.bumps.external;
    x.kind = ASSET_KIND_EXTERNAL;
    x.slot = 1;
    x.reserve_config = reserve;
    let slot = x.key();

    emit_event!(
        ctx,
        ExternalSlotAdded {
            reserve,
            ts: Clock::get()?.unix_timestamp,
            slot,
            slot_index: 1,
        }
    );
    Ok(())
}

/// The accounts of a protocol-admin change of the slot:
/// `set_external_bounds` and `post_external_value`.
#[event_cpi]
#[derive(Accounts)]
pub struct ManageExternal<'info> {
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

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Tightens the slot's bounds at once (ADR 0043 d3) and re-values the slot.
pub fn handle_set_external_bounds(
    ctx: Context<ManageExternal>,
    bounds: ExternalBounds,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let now = Clock::get()?.unix_timestamp;
    let x = &mut ctx.accounts.external;
    let old = x.bounds();
    require!(!bounds.loosens(&old), MutavError::LooseningNeedsDelay);
    x.set_bounds(&bounds)?;
    x.value_into(&mut ctx.accounts.state, now);
    emit_event!(
        ctx,
        ExternalBoundsSet {
            reserve: ctx.accounts.reserve_config.key(),
            ts: now,
            old,
            new: bounds,
        }
    );
    Ok(())
}
