//! `amend_refs(k, s, expected_refs_root, new_refs_root, reason)` (ADR 0036
//! decision 15c; plan step 2.10): replaces a guarantee's `refs_root` when
//! its documents change without a cover change (an addendum, a corrected
//! document, a new beneficiary mandate). The program stays
//! document-agnostic (15a): it never reads leaves.
//!
//! Moves no money and changes no cover; not a book writer. Never paused,
//! never coverage-gated, like the other operator record updates that add no
//! exposure (`record_liability_end`). Refused while a cover adjustment is
//! pending: its finalize would overwrite the amended root with the one it
//! proposed.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::RefsAmended,
    instructions::operator::{adjust_cover::bump_mutation_seq, guarantee_state},
    state::{AgencyBook, Guarantee, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct AmendRefs<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    /// Written for `mutation_seq` and the event sequence.
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// Read for its totals, carried by `GuaranteeState` (ADR 0036 decision 14c).
    #[account(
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
}

pub fn handle_amend_refs(
    ctx: Context<AmendRefs>,
    agency_key: [u8; 16],
    agency_seq: u32,
    expected_refs_root: [u8; 32],
    new_refs_root: [u8; 32],
    reason: u8,
) -> Result<()> {
    require!(
        (AMEND_ADDENDUM..=AMEND_OTHER).contains(&reason),
        MutavError::InvalidParameter
    );
    let g = &mut ctx.accounts.guarantee;
    require!(
        g.status != GUARANTEE_CLOSED,
        MutavError::InvalidGuaranteeStatus
    );
    require!(
        g.flags & G_FLAG_PENDING_ADJ == 0,
        MutavError::AdjustmentPending
    );
    // The staleness guard (decision 1): two amendments cannot race.
    require!(
        g.refs_root == expected_refs_root,
        MutavError::RefsRootMismatch
    );
    let old_refs_root = g.refs_root;
    g.refs_root = new_refs_root;
    bump_mutation_seq(&mut ctx.accounts.state)?;

    let reserve = ctx.accounts.reserve_config.key();
    emit_event!(
        ctx,
        RefsAmended {
            reserve,
            agency_key,
            agency_seq,
            old_refs_root,
            new_refs_root,
            reason,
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
