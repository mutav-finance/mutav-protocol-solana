//! Posts and markdowns of the external slot's value (ADR 0043 d2;
//! ADR 0041 d9; spec §5.7).
//!
//! - `post_external_value(loss, attestation_hash)`: the protocol admin
//!   lowers the posted value by `loss` on a new attestation, at once. A
//!   `loss` of 0 confirms the value and restarts its age. A raise is a
//!   `PendingParam::ExternalGain`: it waits the config delay, with veto.
//! - `mark_down_external(markdown_bps)`: the protocol admin, the pauser or a
//!   guardian marks the slot down at once. The markdown only rises here;
//!   lowering it is a `PendingParam::ExternalMarkdown`, delayed.
//!
//! Each post stores the hash of the attestation document it is based on and
//! emits it. The program cannot check the document: readers can.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::{ExternalMarkdownSet, ExternalValuePosted},
    instructions::admin::{refuse_advance_nonce, ManageExternal},
    state::{ExternalSlot, ProtocolConfig, ReserveConfig, VaultState},
};

pub fn handle_post_external_value(
    ctx: Context<ManageExternal>,
    loss: u64,
    attestation_hash: [u8; 32],
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let now = Clock::get()?.unix_timestamp;
    let x = &mut ctx.accounts.external;
    let value_before = x.value;
    x.post_loss(loss, attestation_hash, now);
    x.value_into(&mut ctx.accounts.state, now);
    let value_after = x.value;
    emit_event!(
        ctx,
        ExternalValuePosted {
            reserve: ctx.accounts.reserve_config.key(),
            ts: now,
            value_before,
            value_after,
            attestation_hash,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct MarkDownExternal<'info> {
    /// The protocol admin, the pauser or a guardian (ADR 0041 d9). No time
    /// lock and no nonce check, so it stays fast.
    pub signer: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.can_pause(&signer.key()) @ MutavError::Unauthorized,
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
}

pub fn handle_mark_down_external(ctx: Context<MarkDownExternal>, markdown_bps: u16) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let x = &mut ctx.accounts.external;
    let old_bps = x.markdown_bps;
    x.mark_down(markdown_bps)?;
    x.value_into(&mut ctx.accounts.state, now);
    emit_event!(
        ctx,
        ExternalMarkdownSet {
            reserve: ctx.accounts.reserve_config.key(),
            ts: now,
            by: ctx.accounts.signer.key(),
            old_bps,
            new_bps: markdown_bps,
        }
    );
    Ok(())
}
