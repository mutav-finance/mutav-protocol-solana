//! `close_guarantee(k, s, reason)` (spec §5.2; ADR 0012, ADR 0020, ADR 0036;
//! plan §3.3): releases a guarantee's remaining cover. AgencyBook writer 5
//! (plan §4). Strict ADR 0012 (plan D26): `VOID` only from `ACTIVE` with
//! nothing paid; `RELEASED` from `EXHAUSTED`, or from `ENDING` / `ENDED`
//! once the claims tail has run out (`Guarantee::close_allowed`). Not
//! coverage-gated and not paused: it only releases liability.
//!
//! A pending cover adjustment is dropped with the close: its
//! `PendingAdjustment` must be passed (with its payer) and is closed to that
//! payer, and `CoverAdjustmentCancelled` is emitted before
//! `GuaranteeClosed` (audit #3 E-R1-2).

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    coverage::coverage_required_saturating,
    errors::MutavError,
    events::{CoverAdjustmentCancelled, GuaranteeClosed},
    instructions::operator::{adjust_cover::bump_mutation_seq, guarantee_state},
    state::{
        AgencyBook, Guarantee, PendingAdjustment, Product, ProtocolConfig, ReserveConfig,
        VaultState,
    },
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct CloseGuarantee<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        has_one = protocol,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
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
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(
        mut,
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
        ],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    #[account(
        seeds = [
            PRODUCT_SEED,
            &guarantee.product_id.to_le_bytes(),
            &guarantee.product_version.to_le_bytes(),
        ],
        bump = product.bump,
        constraint = product.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub product: Box<Account<'info, Product>>,

    /// Required iff the guarantee has a pending adjustment
    /// (`AdjustmentPending` otherwise); closed to its stored payer in the
    /// handler (Anchor's `close = payer` demands `payer` even when `pending`
    /// is absent).
    #[account(
        mut,
        seeds = [ADJUSTMENT_SEED, guarantee.key().as_ref()],
        bump = pending.bump,
        has_one = guarantee,
        constraint = pending.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub pending: Option<Box<Account<'info, PendingAdjustment>>>,

    /// CHECK: receives the pending adjustment's rent; must be the payer it
    /// stored (checked in the handler). Only read when `pending` is passed.
    #[account(mut)]
    pub payer: Option<UncheckedAccount<'info>>,
}

pub fn handle_close_guarantee(
    ctx: Context<CloseGuarantee>,
    agency_key: [u8; 16],
    agency_seq: u32,
    reason: u8,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let closed_at = u32::try_from(now).map_err(|_| MutavError::MathOverflow)?;
    let g = &mut ctx.accounts.guarantee;
    g.close_allowed(reason, &ctx.accounts.product, now)?;
    let has_pending = g.flags & G_FLAG_PENDING_ADJ != 0;
    // A pending adjustment exists exactly while the flag is set, so the
    // account is passed iff the flag is.
    require!(
        has_pending == ctx.accounts.pending.is_some(),
        MutavError::AdjustmentPending
    );

    let released = g.remaining_cover()?;
    let from_status = g.status;
    g.prev_status = from_status;
    g.status = GUARANTEE_CLOSED;
    g.closed_at = closed_at;
    g.close_reason = reason;
    g.flags &= !G_FLAG_PENDING_ADJ;

    let state = &mut ctx.accounts.state;
    state.remaining_cover_total = state
        .remaining_cover_total
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    state.coverage_required = coverage_required_saturating(
        state.remaining_cover_total,
        ctx.accounts.reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        ctx.accounts.reserve_config.caps.stress_buffer,
    );
    state.active_guarantees = state
        .active_guarantees
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;
    bump_mutation_seq(state)?;
    // The book moves with `state` by the same amount (plan §4), checked.
    let book = &mut ctx.accounts.book;
    book.remaining_cover_sum = book
        .remaining_cover_sum
        .checked_sub(released)
        .ok_or(MutavError::MathOverflow)?;
    book.guarantee_count = book
        .guarantee_count
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;

    let reserve = ctx.accounts.reserve_config.key();
    if let Some(p) = &ctx.accounts.pending {
        let payer = ctx
            .accounts
            .payer
            .as_ref()
            .ok_or(anchor_lang::error::ErrorCode::ConstraintAccountIsNone)?;
        require_keys_eq!(
            payer.key(),
            p.payer,
            anchor_lang::error::ErrorCode::ConstraintHasOne
        );
        emit_event!(
            ctx,
            CoverAdjustmentCancelled {
                reserve,
                ts: now,
                agency_key,
                agency_seq,
                by: ctx.accounts.operator.key(),
                refs_root: p.refs_root,
            }
        );
        p.close(payer.to_account_info())?;
    }
    let state = &ctx.accounts.state;
    emit_event!(
        ctx,
        GuaranteeClosed {
            reserve,
            ts: now,
            agency_key,
            agency_seq,
            reason,
            from_status,
            released_cover: released,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            active_guarantees: state.active_guarantees,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            agency_key,
            agency_seq,
            &ctx.accounts.guarantee,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}
