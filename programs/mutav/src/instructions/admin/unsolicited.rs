//! Unsolicited money (ADR 0024 §3): `classify_unsolicited`,
//! `book_unsolicited` and `return_unsolicited`. Protocol admin (Squads);
//! none is pause-gated; each refuses a durable-nonce transaction.
//!
//! - `classify_unsolicited` moves BRS from the income inbox to
//!   `unsolicited`, once the operator has swept every issuer statement for
//!   the period (a runbook condition: the program cannot see statements).
//! - `book_unsolicited` moves BRS from `unsolicited` into `reserve` as a
//!   verified inflow: no shares, no take, an `IncomeReceipt` of kind
//!   `UNSOLICITED` or `BACKSTOP`. A backstop is MUTAV's own money (ADR 0022).
//! - `return_unsolicited` sends money to MUTAV's compliance account
//!   (`ProtocolConfig.compliance_account`, changed only under the 48 h
//!   destination delay with veto; audit #5 R5T-2, design B), which screens
//!   and refunds off-chain; `ref_hash` names the original transfer. Never
//!   from the income inbox or `reserve`.

use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::get_associated_token_address_with_program_id,
    token_interface::{burn, Burn, Mint, TokenAccount, TokenInterface},
};

use crate::{
    constants::*,
    errors::MutavError,
    events::{UnsolicitedBooked, UnsolicitedClassified, UnsolicitedReturned},
    instructions::{admin::refuse_advance_nonce, vault_transfer},
    math::{mul_div, Rounding},
    pricing::inflow_nav,
    state::{IncomeReceipt, ProtocolConfig, ReserveConfig, VaultState},
};

/// Where a `return_unsolicited` takes money from (ADR 0024 §3).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnsolicitedSource {
    /// BRS in the `unsolicited` PDA.
    Unsolicited,
    /// Shares in `pending_redemptions` above the escrowed requests.
    PendingRedemptionsSurplus,
    /// Tokens of a classic SPL Token mint other than the reserve and share
    /// mints, in a token account owned by the vault authority.
    Foreign,
    /// SOL above the rent-exempt minimum of this reserve's `ReserveConfig`
    /// or `VaultState`, or of its vault authority (audit #5 R5P-6).
    Lamports,
}

#[event_cpi]
#[derive(Accounts)]
pub struct ClassifyUnsolicited<'info> {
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
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// The income inbox: the vault authority's associated token account for
    /// the reserve mint (checked in the handler).
    #[account(mut)]
    pub income_inbox: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [UNSOLICITED_SEED, reserve_config.key().as_ref()], bump)]
    pub unsolicited: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA, seeds-checked; signs the transfer.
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

pub fn handle_classify_unsolicited(ctx: Context<ClassifyUnsolicited>, amount: u64) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(amount > 0, MutavError::InvalidParameter);
    let a = &ctx.accounts;
    let inbox = get_associated_token_address_with_program_id(
        &a.vault_authority.key(),
        &a.reserve_config.reserve_mint,
        &a.reserve_config.reserve_token_program,
    );
    require_keys_eq!(a.income_inbox.key(), inbox, MutavError::InvalidIncomeSource);
    require!(
        amount <= a.income_inbox.amount,
        MutavError::IncomeExceedsInbox
    );
    require!(
        !a.income_inbox.is_frozen() && !a.unsolicited.is_frozen(),
        MutavError::ReserveFrozen
    );

    let (inbox_before, unsolicited_before) = (a.income_inbox.amount, a.unsolicited.amount);
    vault_transfer(
        a.token_program.key(),
        a.income_inbox.to_account_info(),
        a.reserve_mint.to_account_info(),
        a.unsolicited.to_account_info(),
        a.vault_authority.to_account_info(),
        &a.reserve_config.key(),
        a.reserve_config.authority_bump,
        amount,
        a.reserve_mint.decimals,
    )?;
    ctx.accounts.income_inbox.reload()?;
    ctx.accounts.unsolicited.reload()?;
    let (inbox_after, unsolicited_after) = (
        ctx.accounts.income_inbox.amount,
        ctx.accounts.unsolicited.amount,
    );
    require!(
        inbox_before.checked_sub(amount) == Some(inbox_after)
            && unsolicited_before.checked_add(amount) == Some(unsolicited_after),
        MutavError::PostCpiCheckFailed
    );

    emit_event!(
        ctx,
        UnsolicitedClassified {
            reserve: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            amount,
            inbox_after,
            unsolicited_after,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(amount: u64, ref_hash: [u8; 32])]
pub struct BookUnsolicited<'info> {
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
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// The reserve's share mint, read-only: its supply counts the shares
    /// holders still hold (audit #5 F-P2-1).
    #[account(address = reserve_config.share_mint @ MutavError::InvalidMint)]
    pub share_mint: Box<InterfaceAccount<'info, Mint>>,

    /// One per reference, in the issuer statements' namespace (`"income"`):
    /// a second booking of the same `ref_hash` fails here.
    #[account(
        init,
        payer = payer,
        space = INCOME_RECEIPT_SIZE,
        seeds = [UNASKED_SEED, reserve_config.key().as_ref(), ref_hash.as_ref()],
        bump,
    )]
    pub receipt: Box<Account<'info, IncomeReceipt>>,

    #[account(mut, seeds = [UNSOLICITED_SEED, reserve_config.key().as_ref()], bump)]
    pub unsolicited: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(mut, seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    /// CHECK: data-less PDA, seeds-checked; signs the transfer.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(address = reserve_config.reserve_mint @ MutavError::InvalidMint)]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(address = reserve_config.reserve_token_program @ MutavError::InvalidTokenProgram)]
    pub token_program: Interface<'info, TokenInterface>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_book_unsolicited(
    ctx: Context<BookUnsolicited>,
    amount: u64,
    ref_hash: [u8; 32],
    kind: u8,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(
        matches!(kind, INCOME_KIND_UNSOLICITED | INCOME_KIND_BACKSTOP),
        MutavError::InvalidIncomeKind
    );
    require!(amount > 0, MutavError::InvalidParameter);
    // Inflows wait for shares beyond the locked minimum (ADR 0038 d1). A
    // backstop is exempt, so MUTAV can pay a wound-down reserve's last
    // claims (founders, 2026-12-09): it accrues to the locked shares.
    if kind != INCOME_KIND_BACKSTOP {
        ctx.accounts
            .state
            .require_holders(ctx.accounts.share_mint.supply)?;
    }
    let a = &ctx.accounts;
    require!(
        amount <= a.unsolicited.amount,
        MutavError::UnsolicitedExceedsBalance
    );
    require!(
        !a.unsolicited.is_frozen() && !a.reserve.is_frozen(),
        MutavError::ReserveFrozen
    );

    let (reserve_before, unsolicited_before) = (a.reserve.amount, a.unsolicited.amount);
    vault_transfer(
        a.token_program.key(),
        a.unsolicited.to_account_info(),
        a.reserve_mint.to_account_info(),
        a.reserve.to_account_info(),
        a.vault_authority.to_account_info(),
        &a.reserve_config.key(),
        a.reserve_config.authority_bump,
        amount,
        a.reserve_mint.decimals,
    )?;
    ctx.accounts.reserve.reload()?;
    ctx.accounts.unsolicited.reload()?;
    require!(
        reserve_before.checked_add(amount) == Some(ctx.accounts.reserve.amount)
            && unsolicited_before.checked_sub(amount) == Some(ctx.accounts.unsolicited.amount),
        MutavError::PostCpiCheckFailed
    );

    // No take and no shares: the whole amount raises NAV for every holder.
    let state = &mut ctx.accounts.state;
    state.brs_balance = state
        .brs_balance
        .checked_add(amount)
        .ok_or(MutavError::MathOverflow)?;
    let total = if kind == INCOME_KIND_BACKSTOP {
        &mut state.backstop_total
    } else {
        &mut state.unsolicited_total
    };
    *total = total.checked_add(amount).ok_or(MutavError::MathOverflow)?;
    // A verified inflow for the NAV-move guard (ADR 0017 d4, ADR 0038 d4).
    // Saturating, as in `sweep_income`: never refused; a saturated counter
    // reads as a fall and halts (fail closed).
    state.inflow_nav = state
        .inflow_nav
        .saturating_add(inflow_nav(amount, state.shares_outstanding));

    let clock = Clock::get()?;
    let r = &mut ctx.accounts.receipt;
    r.version = PROGRAM_LAYOUT_VERSION;
    r.bump = ctx.bumps.receipt;
    r.kind = kind;
    r.reserve_config = ctx.accounts.reserve_config.key();
    r.ref_hash = ref_hash;
    r.gross = amount;
    r.net = amount;
    r.slot = clock.slot;

    let s = &ctx.accounts.state;
    let (unsolicited_total, backstop_total, brs_balance) =
        (s.unsolicited_total, s.backstop_total, s.brs_balance);
    emit_event!(
        ctx,
        UnsolicitedBooked {
            reserve: ctx.accounts.reserve_config.key(),
            ts: clock.unix_timestamp,
            ref_hash,
            kind,
            amount,
            unsolicited_total,
            backstop_total,
            brs_balance,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct ReturnUnsolicited<'info> {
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
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// CHECK: data-less PDA, seeds-checked; signs token moves and is the
    /// `Lamports` source it may be.
    #[account(mut, seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump = reserve_config.authority_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    /// CHECK: checked per source in the handler.
    #[account(mut)]
    pub from: UncheckedAccount<'info>,

    /// The compliance account (lamports) or a token account it owns
    /// (tokens). `None` only to burn surplus shares.
    /// CHECK: checked against `protocol.compliance_account` in the handler;
    /// token programs check its mint.
    #[account(mut)]
    pub to: Option<UncheckedAccount<'info>>,

    /// The mint of a token return; `None` for `Lamports`. Writable for a
    /// burn of surplus shares.
    #[account(mut)]
    pub mint: Option<Box<InterfaceAccount<'info, Mint>>>,

    /// The token program of a token return; `None` for `Lamports`.
    pub token_program: Option<Interface<'info, TokenInterface>>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_return_unsolicited(
    ctx: Context<ReturnUnsolicited>,
    source: UnsolicitedSource,
    amount: u64,
    ref_hash: [u8; 32],
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(amount > 0, MutavError::InvalidParameter);
    let a = &ctx.accounts;
    let config = a.reserve_config.key();
    let burn_shares = a.to.is_none();
    // Only surplus shares may be burned; every other return has a recipient.
    require!(
        !burn_shares || source == UnsolicitedSource::PendingRedemptionsSurplus,
        MutavError::InvalidParameter
    );
    let compliance = a.protocol.compliance_account;
    if !burn_shares {
        require_keys_neq!(
            compliance,
            Pubkey::default(),
            MutavError::ComplianceAccountNotSet
        );
        // Never back to this reserve: its token accounts are the vault
        // authority's; its other accounts are this program's, which
        // `propose_destination` refuses as a compliance account.
        require_keys_neq!(
            compliance,
            a.vault_authority.key(),
            MutavError::InvalidParameter
        );
    }
    let destination = a.to.as_ref().map_or(Pubkey::default(), |t| t.key());
    let pda = |seed: &[u8]| Pubkey::find_program_address(&[seed, config.as_ref()], &crate::ID).0;

    let mut mint_key = Pubkey::default();
    if source == UnsolicitedSource::Lamports {
        let from = a.from.to_account_info();
        let to = a.to.as_ref().unwrap().to_account_info();
        require_keys_eq!(to.key(), compliance, MutavError::InvalidParameter);
        // This reserve's own accounts only, so the event's `reserve` is the
        // account's owner (audit #5 R5P-6).
        let program_owned = from.key() == config || from.key() == a.state.key();
        require!(
            program_owned || from.key() == a.vault_authority.key(),
            MutavError::InvalidReturnSource
        );
        let keep = Rent::get()?.minimum_balance(from.data_len());
        let spare = from.lamports().saturating_sub(keep);
        require!(amount <= spare, MutavError::UnsolicitedExceedsBalance);
        if program_owned {
            from.sub_lamports(amount)?;
            to.add_lamports(amount)?;
        } else {
            let seeds: &[&[u8]] = &[
                AUTHORITY_SEED,
                config.as_ref(),
                &[a.reserve_config.authority_bump],
            ];
            anchor_lang::system_program::transfer(
                CpiContext::new_with_signer(
                    a.system_program.key(),
                    anchor_lang::system_program::Transfer { from, to },
                    &[seeds],
                ),
                amount,
            )?;
        }
    } else {
        let mint = a.mint.as_ref().ok_or(MutavError::InvalidMint)?;
        let token_program = a
            .token_program
            .as_ref()
            .ok_or(MutavError::InvalidTokenProgram)?;
        mint_key = mint.key();
        let rc = &a.reserve_config;
        // The source's own untracked balance: what a return may take.
        let (expected_mint, expected_program, tracked) = match source {
            UnsolicitedSource::Unsolicited => {
                require_keys_eq!(
                    a.from.key(),
                    pda(UNSOLICITED_SEED),
                    MutavError::InvalidReturnSource
                );
                (rc.reserve_mint, rc.reserve_token_program, 0)
            }
            UnsolicitedSource::PendingRedemptionsSurplus => {
                require_keys_eq!(
                    a.from.key(),
                    pda(PENDING_REDEMPTIONS_SEED),
                    MutavError::InvalidReturnSource
                );
                (
                    rc.share_mint,
                    anchor_spl::token::ID,
                    a.state.pending_redeem_shares,
                )
            }
            _ => {
                // Foreign: a classic SPL Token mint, never Token-2022, never
                // a reserve asset: the settlement mint, the share mint or an
                // asset slot's mint (ADR 0041). No slot exists in this
                // binary, so a reserve with slots fails closed.
                require!(rc.adapter_count == 0, MutavError::FeatureNotSupported);
                require!(
                    *mint.to_account_info().owner == anchor_spl::token::ID
                        && !rc.is_reserve_asset_mint(&mint_key),
                    MutavError::InvalidReturnSource
                );
                (mint_key, anchor_spl::token::ID, 0)
            }
        };
        require_keys_eq!(mint_key, expected_mint, MutavError::InvalidMint);
        require_keys_eq!(
            token_program.key(),
            expected_program,
            MutavError::InvalidTokenProgram
        );
        require_keys_eq!(
            *a.from.owner,
            expected_program,
            MutavError::InvalidReturnSource
        );
        // Owner checked above; Token-2022 extensions follow the base layout.
        let from_ta = TokenAccount::try_deserialize(&mut &a.from.try_borrow_data()?[..])?;
        require!(
            from_ta.owner == a.vault_authority.key() && from_ta.mint == mint_key,
            MutavError::InvalidReturnSource
        );
        require!(!from_ta.is_frozen(), MutavError::ReserveFrozen);
        let spare = from_ta.amount.saturating_sub(tracked);
        require!(amount <= spare, MutavError::UnsolicitedExceedsBalance);

        if burn_shares {
            let seeds: &[&[u8]] = &[AUTHORITY_SEED, config.as_ref(), &[rc.authority_bump]];
            burn(
                CpiContext::new_with_signer(
                    token_program.key(),
                    Burn {
                        mint: mint.to_account_info(),
                        from: a.from.to_account_info(),
                        authority: a.vault_authority.to_account_info(),
                    },
                    &[seeds],
                ),
                amount,
            )?;
        } else {
            // A token account of the compliance account (audit #5 R5T-2).
            let to = a.to.as_ref().unwrap();
            require_keys_eq!(*to.owner, expected_program, MutavError::InvalidParameter);
            let to_ta = TokenAccount::try_deserialize(&mut &to.try_borrow_data()?[..])?;
            require_keys_eq!(to_ta.owner, compliance, MutavError::InvalidParameter);
            vault_transfer(
                token_program.key(),
                a.from.to_account_info(),
                mint.to_account_info(),
                a.to.as_ref().unwrap().to_account_info(),
                a.vault_authority.to_account_info(),
                &config,
                rc.authority_bump,
                amount,
                mint.decimals,
            )?;
        }
    }

    if burn_shares {
        // Burning raises NAV per share for every holder, like a booking
        // (ADR 0024 §3): credit the guard with the rise at the published
        // NAV, `nav × b / (S − b)`, rounded up. The NAV must be this slot's
        // (`refresh` first, in the same transaction; audit #5 R5P-3), so
        // the credit matches the rise the next refresh sees.
        let state = &mut ctx.accounts.state;
        require!(
            state.last_refresh_slot == Clock::get()?.slot,
            MutavError::RefreshRequired
        );
        let left = state
            .shares_outstanding
            .checked_sub(amount)
            .ok_or(MutavError::MathOverflow)?;
        require!(
            left >= LOCKED_MIN_SHARES,
            MutavError::UnsolicitedExceedsBalance
        );
        let rise = mul_div(state.nav_per_share, amount, left, Rounding::Up).unwrap_or(u64::MAX);
        state.inflow_nav = state.inflow_nav.saturating_add(rise);
        state.shares_outstanding = left;
        state.burned_surplus_shares_total = state
            .burned_surplus_shares_total
            .checked_add(amount)
            .ok_or(MutavError::MathOverflow)?;
    }
    let burned_surplus_shares_total = ctx.accounts.state.burned_surplus_shares_total;

    emit_event!(
        ctx,
        UnsolicitedReturned {
            reserve: config,
            ts: Clock::get()?.unix_timestamp,
            source: source as u8,
            from: ctx.accounts.from.key(),
            mint: mint_key,
            amount,
            destination,
            ref_hash,
            burned_surplus_shares_total,
        }
    );
    Ok(())
}
