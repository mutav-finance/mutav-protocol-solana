//! `open_agency_book` (ADR 0036, plan §3.3): the agency's `AgencyBook` on a
//! reserve, opened once before its first registration.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::AgencyBookOpened,
    state::{AgencyBook, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16])]
pub struct OpenAgencyBook<'info> {
    pub operator: Signer<'info>,

    /// Pays the book's rent; never the operator key (plan D28).
    #[account(
        mut,
        constraint = payer.key() != operator.key() @ MutavError::InvalidParameter,
    )]
    pub payer: Signer<'info>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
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

    /// Explicit `init`: a second open fails "already in use".
    #[account(
        init,
        payer = payer,
        space = AGENCY_BOOK_SIZE,
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), agency_key.as_ref()],
        bump,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_open_agency_book(ctx: Context<OpenAgencyBook>, agency_key: [u8; 16]) -> Result<()> {
    require!(agency_key != [0; 16], MutavError::InvalidParameter);

    let book = &mut ctx.accounts.book;
    book.version = PROGRAM_LAYOUT_VERSION;
    book.bump = ctx.bumps.book;
    book.agency_key = agency_key;

    let state = &mut ctx.accounts.state;
    state.books_opened = state
        .books_opened
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    emit_event!(
        ctx,
        AgencyBookOpened {
            reserve: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            books_opened: state.books_opened,
        }
    );
    Ok(())
}
