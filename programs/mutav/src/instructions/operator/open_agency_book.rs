//! SPIKE `open_agency_book(agency_key)`: explicit `init`, once per agency.
//! No close instruction exists: a re-opened book would restart its seq.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    state::{AgencyBook, VaultConfig},
};

#[derive(Accounts)]
#[instruction(agency_key: [u8; 16])]
pub struct OpenAgencyBook<'info> {
    pub operator: Signer<'info>,

    #[account(
        constraint = config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub config: Box<Account<'info, VaultConfig>>,

    #[account(
        init,
        payer = payer,
        space = AGENCY_BOOK_SIZE,
        seeds = [AGENCY_BOOK_SEED, config.key().as_ref(), agency_key.as_ref()],
        bump,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,
}

pub fn handle_open_agency_book(ctx: Context<OpenAgencyBook>, agency_key: [u8; 16]) -> Result<()> {
    let b = &mut ctx.accounts.book;
    b.version = PROGRAM_LAYOUT_VERSION;
    b.bump = ctx.bumps.book;
    b.agency_key = agency_key;
    Ok(())
}
