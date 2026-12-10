//! `initialize_protocol`, `init_reserve` and `promote_reserve` (spec §5.1;
//! ADR 0033). `initialize_protocol` creates the `ProtocolConfig` singleton;
//! `init_reserve` creates one reserve segment in its sandbox.
//!
//! Design reference: `solana-foundation/vault` (`create_vault`); no code is
//! copied (see docs/provenance.md). Design notes: only the program's upgrade authority may initialize; a data-less
//! vault-authority PDA (not the config account) owns four per-purpose token
//! accounts and the program-created share mint; roles, caps and price bounds
//! are validated. The upstream unrestricted asset withdrawal (`withdraw_assets`)
//! is not carried over: no instruction in this program moves reserve funds to an
//! arbitrary account (spec §1 principle 5).
//!
//! `init_reserve` also creates the income inbox (ADR 0017): the vault
//! authority's associated token account for the reserve mint, created
//! idempotently so it succeeds even if someone created it first; and the
//! `unsolicited` token account (ADR 0019, ADR 0024), which holds money sent
//! to the reserve unasked until the reserve admin books or returns it.
//!
//! The reserve mint must have 6 decimals (BRS), so every cap means what it
//! says in R$; a Token-2022 mint must pass the mint guard
//! (`token_guard::check_reserve_mint`), which also refuses a transfer-fee
//! config authority (ADR 0020).

use anchor_lang::{prelude::*, solana_program::bpf_loader_upgradeable, system_program};
use anchor_spl::{
    associated_token::{get_associated_token_address_with_program_id, AssociatedToken},
    token::{self, Token},
    token_interface::{self, Mint, TokenAccount, TokenInterface},
};

use crate::instructions::admin::{mark_operator_key, refuse_advance_nonce};
use crate::{
    constants::*,
    errors::MutavError,
    events::{
        emit_config_changes, ConfigChanges, ProtocolInitialized, ReserveInitialized,
        ReservePromoted,
    },
    instructions::{
        admin::{
            validate_money_accounts, validate_protocol_config, validate_reserve_config,
            validate_role_key, Installing, Money,
        },
        capital::create_owner_ata,
    },
    state::{CapsInput, ProtocolConfig, ReserveConfig, VaultState},
    token_guard,
};

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct InitializeProtocolArgs {
    /// Squads vault address.
    pub admin: Pubkey,
    pub pauser: Pubkey,
    pub fee_take_bps: u16,
    pub min_coverage_ratio_bps: u16,
    pub max_cover_adjust_bps_ceiling: u16,
    /// May be the default key: reclaim then stays off (ADR 0036 §6).
    pub rent_collector: Pubkey,
}

#[event_cpi]
#[derive(Accounts)]
pub struct InitializeProtocol<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    /// Must be the program's upgrade authority, so nobody can front-run
    /// initialization.
    pub upgrade_authority: Signer<'info>,

    // One-line CHECK so the IDL keeps no docs for this account.
    /// CHECK: this program's `ProgramData` (seeds); owner and bytes checked by `upgrade_authority_of`.
    #[account(
        seeds = [crate::ID.as_ref()],
        bump,
        seeds::program = bpf_loader_upgradeable::ID,
        constraint = upgrade_authority_of(&program_data)? == Some(upgrade_authority.key())
            @ MutavError::Unauthorized,
    )]
    pub program_data: UncheckedAccount<'info>,

    #[account(
        init,
        payer = payer,
        space = PROTOCOL_CONFIG_SIZE,
        seeds = [PROTOCOL_SEED],
        bump,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_initialize_protocol(
    ctx: Context<InitializeProtocol>,
    args: InitializeProtocolArgs,
) -> Result<()> {
    require_keys_neq!(args.admin, Pubkey::default(), MutavError::InvalidParameter);
    let p = &mut ctx.accounts.protocol;
    p.version = PROGRAM_LAYOUT_VERSION;
    p.bump = ctx.bumps.protocol;
    p.admin = args.admin;
    p.pauser = args.pauser;
    p.fee_take_bps = args.fee_take_bps;
    p.config_delay_secs = DEFAULT_CONFIG_DELAY_SECS;
    p.min_coverage_ratio_bps = args.min_coverage_ratio_bps;
    p.max_cover_adjust_bps_ceiling = args.max_cover_adjust_bps_ceiling;
    p.rent_collector = args.rent_collector;
    // Counts, guardians, pending handovers and `_reserved` stay zero.
    validate_role_key(p, ROLE_PAUSER, &args.pauser)?;
    validate_protocol_config(p)?;

    emit_protocol_event!(
        ctx,
        ProtocolInitialized {
            protocol: ctx.accounts.protocol.key(),
            ts: Clock::get()?.unix_timestamp,
            admin: args.admin,
            pauser: args.pauser,
            fee_take_bps: args.fee_take_bps,
            min_coverage_ratio_bps: args.min_coverage_ratio_bps,
            max_cover_adjust_bps_ceiling: args.max_cover_adjust_bps_ceiling,
            rent_collector: args.rent_collector,
        }
    );
    Ok(())
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct InitReserveArgs {
    /// Must equal `ProtocolConfig.reserve_count`.
    pub reserve_index: u32,
    /// ISO 3166-1 alpha-2, `A`–`Z`.
    pub jurisdiction: [u8; 2],
    pub operator: Pubkey,
    pub mutav_capital_wallet: Pubkey,
    pub coverage_ratio_bps: u16,
    pub caps: CapsInput,
    pub product_mask: u64,
    pub risk_band_min: u8,
    pub risk_band_max: u8,
    pub settle_grace_secs: i64,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: InitReserveArgs)]
pub struct InitReserve<'info> {
    pub admin: Signer<'info>,

    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
        constraint = args.reserve_index == protocol.reserve_count @ MutavError::InvalidParameter,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        mint::token_program = reserve_token_program,
        constraint = reserve_mint.decimals == RESERVE_DECIMALS @ MutavError::InvalidMint,
    )]
    pub reserve_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(
        init,
        payer = payer,
        space = RESERVE_CONFIG_SIZE,
        seeds = [SEGMENT_SEED, &args.reserve_index.to_le_bytes()],
        bump,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        init,
        payer = payer,
        space = VAULT_STATE_SIZE,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump,
    )]
    pub state: Box<Account<'info, VaultState>>,
    /// CHECK: data-less PDA; owns the reserve token accounts and the share mint.
    #[account(seeds = [AUTHORITY_SEED, reserve_config.key().as_ref()], bump)]
    pub vault_authority: UncheckedAccount<'info>,

    #[account(
        init,
        payer = payer,
        seeds = [SHARE_MINT_SEED, reserve_config.key().as_ref()],
        bump,
        mint::decimals = SHARE_DECIMALS,
        mint::authority = vault_authority,
        mint::freeze_authority = vault_authority,
        mint::token_program = share_token_program,
    )]
    pub share_mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(
        init,
        payer = payer,
        seeds = [RESERVE_SEED, reserve_config.key().as_ref()],
        bump,
        token::mint = reserve_mint,
        token::authority = vault_authority,
        token::token_program = reserve_token_program,
    )]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(
        init,
        payer = payer,
        seeds = [PENDING_DEPOSITS_SEED, reserve_config.key().as_ref()],
        bump,
        token::mint = reserve_mint,
        token::authority = vault_authority,
        token::token_program = reserve_token_program,
    )]
    pub pending_deposits: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(
        init,
        payer = payer,
        seeds = [PENDING_REDEMPTIONS_SEED, reserve_config.key().as_ref()],
        bump,
        token::mint = share_mint,
        token::authority = vault_authority,
        token::token_program = share_token_program,
    )]
    pub pending_redemptions: Box<InterfaceAccount<'info, TokenAccount>>,

    #[account(
        init,
        payer = payer,
        seeds = [CLAIMS_SEED, reserve_config.key().as_ref()],
        bump,
        token::mint = reserve_mint,
        token::authority = vault_authority,
        token::token_program = reserve_token_program,
    )]
    pub claims: Box<InterfaceAccount<'info, TokenAccount>>,

    /// Money sent to the reserve unasked (ADR 0024): `["unsolicited", reserve_config]`.
    #[account(
        init,
        payer = payer,
        seeds = [UNSOLICITED_SEED, reserve_config.key().as_ref()],
        bump,
        token::mint = reserve_mint,
        token::authority = vault_authority,
        token::token_program = reserve_token_program,
    )]
    pub unsolicited: Box<InterfaceAccount<'info, TokenAccount>>,

    /// The income inbox (ADR 0017): the vault authority's associated token
    /// account for `reserve_mint`, created here idempotently.
    /// CHECK: address checked in the handler; the ATA program creates it.
    #[account(mut)]
    pub income_inbox: UncheckedAccount<'info>,

    /// The locked minimum shares (ADR 0038 d1): `["locked_shares",
    /// reserve_config]`, a share token account whose token authority is
    /// itself, so no instruction can ever move, burn or redeem them. Created
    /// in the handler (its authority is its own address).
    /// CHECK: seeds checked here; created and initialised by the handler.
    #[account(mut, seeds = [LOCKED_SHARES_SEED, reserve_config.key().as_ref()], bump)]
    pub locked_shares: UncheckedAccount<'info>,

    /// The payer's reserve-mint token account: pays `LOCKED_MIN_SHARES`
    /// base units into the reserve at par.
    #[account(
        mut,
        token::mint = reserve_mint,
        token::authority = payer,
        token::token_program = reserve_token_program,
    )]
    pub locked_source: Box<InterfaceAccount<'info, TokenAccount>>,

    /// The operator's `["operator_key", operator]` marker (audit #5
    /// AV-P2-2), created if absent.
    /// CHECK: address checked and created in the handler.
    #[account(mut)]
    pub operator_key: UncheckedAccount<'info>,

    /// MUTAV treasury token account (BRS); receives the fee take.
    pub treasury_account: Box<InterfaceAccount<'info, TokenAccount>>,

    /// MUTAV payments token account (BRS); receives claim payments.
    pub payments_account: Box<InterfaceAccount<'info, TokenAccount>>,

    pub reserve_token_program: Interface<'info, TokenInterface>,
    /// The share mint is a classic SPL Token mint.
    pub share_token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
    pub associated_token_program: Program<'info, AssociatedToken>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_init_reserve(ctx: Context<InitReserve>, args: InitReserveArgs) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    token_guard::check_reserve_mint(&ctx.accounts.reserve_mint.to_account_info())?;
    require!(
        args.jurisdiction.iter().all(u8::is_ascii_uppercase),
        MutavError::InvalidParameter
    );
    let protocol = &ctx.accounts.protocol;
    // The operator is set, and differs from the admin, the pauser and every
    // guardian (ADR 0020).
    validate_role_key(protocol, ROLE_OPERATOR, &args.operator)?;
    validate_money_accounts(
        &ctx.accounts.reserve_mint.key(),
        Money::of(&ctx.accounts.treasury_account),
        Money::of(&ctx.accounts.payments_account),
        &args.mutav_capital_wallet,
        &ctx.accounts.vault_authority.key(),
        &args.operator,
        Installing::Both,
    )?;
    create_income_inbox(&ctx)?;
    lock_min_shares(&ctx)?;
    mark_operator_key(
        ctx.accounts.payer.to_account_info(),
        ctx.accounts.operator_key.to_account_info(),
        ctx.accounts.system_program.key(),
        &args.operator,
        args.reserve_index,
    )?;

    let reserve_key = ctx.accounts.reserve_config.key();
    let protocol_key = ctx.accounts.protocol.key();
    let share_mint = ctx.accounts.share_mint.key();

    // The account was just created, so every field (and all padding) is zero;
    // write only the non-zero fields, in place.
    let r = &mut ctx.accounts.reserve_config;
    r.version = PROGRAM_LAYOUT_VERSION;
    r.bump = ctx.bumps.reserve_config;
    r.authority_bump = ctx.bumps.vault_authority;
    // Every reserve starts in its sandbox (ADR 0033 §7).
    r.status_flags = RESERVE_SANDBOX;
    r.reserve_index = args.reserve_index;
    r.protocol = protocol_key;
    r.operator = args.operator;
    r.reserve_mint = ctx.accounts.reserve_mint.key();
    r.reserve_token_program = ctx.accounts.reserve_token_program.key();
    r.reserve_decimals = ctx.accounts.reserve_mint.decimals;
    r.share_mint = share_mint;
    r.coverage_ratio_bps = args.coverage_ratio_bps;
    r.payments_account = ctx.accounts.payments_account.key();
    r.treasury_account = ctx.accounts.treasury_account.key();
    r.mutav_capital_wallet = args.mutav_capital_wallet;
    r.jurisdiction = args.jurisdiction;
    r.product_mask = args.product_mask;
    r.risk_band_min = args.risk_band_min;
    r.risk_band_max = args.risk_band_max;
    r.settle_grace_secs = args.settle_grace_secs;
    // Initial values are announced by `ReserveInitialized`, not `ConfigUpdated`.
    let mut ignored = ConfigChanges::default();
    r.apply_caps(&args.caps, &mut ignored);
    // `reserve_admin`, `feature_flags`, `investor_allowlist_root`, the
    // pending handovers and destinations, `close_delay_secs` (reclaim off),
    // `agency_root` and every `_reserved` stay zero. The same bounds as every
    // `set_reserve_config` (ADR 0026, ADR 0033).
    validate_reserve_config(r, &ctx.accounts.protocol, Clock::get()?.unix_timestamp)?;

    let state = &mut ctx.accounts.state;
    state.version = PROGRAM_LAYOUT_VERSION;
    state.bump = ctx.bumps.state;
    state.reserve_config = reserve_key;
    // The locked minimum shares, booked as a deposit at par (ADR 0038 d1):
    // `shares_outstanding >= LOCKED_MIN_SHARES` from here on. Mode Normal
    // (0), every other total and queue seq 0.
    state.brs_balance = LOCKED_MIN_SHARES;
    state.deposited_assets_total = LOCKED_MIN_SHARES;
    state.minted_shares_total = LOCKED_MIN_SHARES;
    state.shares_outstanding = LOCKED_MIN_SHARES;
    state.nav_per_share = NAV_SCALE;
    state.nav_guard_baseline = NAV_SCALE;

    ctx.accounts.protocol.reserve_count = args
        .reserve_index
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let r = &ctx.accounts.reserve_config;
    let event = ReserveInitialized {
        reserve: reserve_key,
        event_seq: 0,
        ts: Clock::get()?.unix_timestamp,
        reserve_index: r.reserve_index,
        jurisdiction: r.jurisdiction,
        status_flags: r.status_flags,
        operator: r.operator,
        reserve_mint: r.reserve_mint,
        reserve_token_program: r.reserve_token_program,
        share_mint,
        coverage_ratio_bps: r.coverage_ratio_bps,
        payments_account: r.payments_account,
        treasury_account: r.treasury_account,
        mutav_capital_wallet: r.mutav_capital_wallet,
        caps: r.caps,
        product_mask: r.product_mask,
        risk_band_min: r.risk_band_min,
        risk_band_max: r.risk_band_max,
        close_delay_secs: r.close_delay_secs,
        settle_grace_secs: r.settle_grace_secs,
        locked_shares: LOCKED_MIN_SHARES,
    };
    emit_event!(ctx, event);
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct PromoteReserve<'info> {
    pub admin: Signer<'info>,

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

    /// Written for the event sequence only (ADR 0036 decision 14a).
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Clears the sandbox (ADR 0033 §7). The admin is a time-locked Squads vault.
pub fn handle_promote_reserve(ctx: Context<PromoteReserve>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let r = &mut ctx.accounts.reserve_config;
    require!(r.is_sandboxed(), MutavError::InvalidParameter);
    require_keys_neq!(r.operator, Pubkey::default(), MutavError::InvalidParameter);
    validate_reserve_config(r, &ctx.accounts.protocol, Clock::get()?.unix_timestamp)?;
    let mut ch = ConfigChanges::default();
    let flags = r.status_flags & !RESERVE_SANDBOX;
    ch.set(field::STATUS_FLAGS, &mut r.status_flags, flags);
    let reserve = r.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        reserve,
        ts,
        &ch,
    )?;
    emit_event!(ctx, ReservePromoted { reserve, ts });
    Ok(())
}

/// The upgrade authority recorded in a `ProgramData` account, read straight
/// from its bytes so that `initialize_protocol` does not link bincode and serde.
///
/// Same accept/reject rules and errors as Anchor's `Account<ProgramData>` load:
/// a missing account is `AccountNotInitialized`; an owner other than the
/// upgradeable loader is `AccountOwnedByWrongProgram`; another loader state is
/// `AccountNotProgramData`; bytes bincode would refuse are
/// `InvalidAccountData`. Layout (bincode `UpgradeableLoaderState::ProgramData`):
/// `u32` tag 3 at 0..4, `u64` slot at 4..12, option byte at 12 (0 `None`,
/// 1 `Some`), authority at 13..45.
fn upgrade_authority_of(info: &AccountInfo) -> Result<Option<Pubkey>> {
    if info.owner == &system_program::ID && info.lamports() == 0 {
        return Err(ErrorCode::AccountNotInitialized.into());
    }
    if info.owner != &bpf_loader_upgradeable::ID {
        return Err(Error::from(ErrorCode::AccountOwnedByWrongProgram)
            .with_pubkeys((*info.owner, bpf_loader_upgradeable::ID)));
    }
    let data = info.try_borrow_data()?;
    let invalid = || Error::from(ProgramError::InvalidAccountData);
    let tag = data.get(..4).ok_or_else(invalid)?;
    match u32::from_le_bytes([tag[0], tag[1], tag[2], tag[3]]) {
        3 => {}
        0..=2 => return Err(ErrorCode::AccountNotProgramData.into()),
        _ => return Err(invalid()),
    }
    match data.get(12) {
        Some(0) => Ok(None),
        Some(1) => {
            let key = data.get(13..45).ok_or_else(invalid)?;
            Ok(Some(Pubkey::try_from(key).map_err(|_| invalid())?))
        }
        _ => Err(invalid()),
    }
}

/// Creates the income inbox (ADR 0017) with an idempotent associated token
/// account create: it succeeds when a third party created the account first.
/// Nora pays issuer income here; it counts toward nothing until
/// `sweep_income` moves a statement's amount into `reserve`.
fn create_income_inbox(ctx: &Context<InitReserve>) -> Result<()> {
    let a = &ctx.accounts;
    let expected = get_associated_token_address_with_program_id(
        &a.vault_authority.key(),
        &a.reserve_mint.key(),
        &a.reserve_token_program.key(),
    );
    require_keys_eq!(
        a.income_inbox.key(),
        expected,
        MutavError::InvalidIncomeSource
    );
    create_owner_ata(
        a.payer.to_account_info(),
        a.income_inbox.to_account_info(),
        a.vault_authority.to_account_info(),
        a.reserve_mint.to_account_info(),
        a.system_program.to_account_info(),
        a.reserve_token_program.to_account_info(),
        a.associated_token_program.key(),
    )
}

/// Creates the PDA `to` with `space` bytes owned by `owner`, the way
/// Anchor's `init` does: `create_account` when it holds no lamports; else
/// (anyone may pre-fund a predictable address, AV-P2-1, #189) top up rent
/// exemption from `payer`, then `allocate` and `assign` signed by `seeds`.
pub(crate) fn create_pda_account<'info>(
    payer: AccountInfo<'info>,
    to: AccountInfo<'info>,
    system_program: Pubkey,
    space: usize,
    owner: &Pubkey,
    seeds: &[&[u8]],
) -> Result<()> {
    let rent = Rent::get()?.minimum_balance(space);
    let held = to.lamports();
    if held == 0 {
        return system_program::create_account(
            CpiContext::new_with_signer(
                system_program,
                system_program::CreateAccount { from: payer, to },
                &[seeds],
            ),
            rent,
            space as u64,
            owner,
        );
    }
    let shortfall = rent.saturating_sub(held);
    if shortfall > 0 {
        system_program::transfer(
            CpiContext::new(
                system_program,
                system_program::Transfer {
                    from: payer,
                    to: to.clone(),
                },
            ),
            shortfall,
        )?;
    }
    system_program::allocate(
        CpiContext::new_with_signer(
            system_program,
            system_program::Allocate {
                account_to_allocate: to.clone(),
            },
            &[seeds],
        ),
        space as u64,
    )?;
    system_program::assign(
        CpiContext::new_with_signer(
            system_program,
            system_program::Assign {
                account_to_assign: to,
            },
            &[seeds],
        ),
        owner,
    )
}

/// Creates the locked-shares token account, mints `LOCKED_MIN_SHARES` into
/// it and moves as many reserve-mint base units from the payer into the
/// reserve (ADR 0038 d1). The account's token authority is its own PDA,
/// which only this instruction ever signs for, and only to create it.
fn lock_min_shares(ctx: &Context<InitReserve>) -> Result<()> {
    let a = &ctx.accounts;
    let reserve_key = a.reserve_config.key();
    let locked_seeds: &[&[u8]] = &[
        LOCKED_SHARES_SEED,
        reserve_key.as_ref(),
        &[ctx.bumps.locked_shares],
    ];
    create_pda_account(
        a.payer.to_account_info(),
        a.locked_shares.to_account_info(),
        a.system_program.key(),
        anchor_spl::token::TokenAccount::LEN,
        &a.share_token_program.key(),
        locked_seeds,
    )?;
    token::initialize_account3(CpiContext::new(
        a.share_token_program.key(),
        token::InitializeAccount3 {
            account: a.locked_shares.to_account_info(),
            mint: a.share_mint.to_account_info(),
            authority: a.locked_shares.to_account_info(),
        },
    ))?;
    let authority_seeds: &[&[u8]] = &[
        AUTHORITY_SEED,
        reserve_key.as_ref(),
        &[ctx.bumps.vault_authority],
    ];
    token::mint_to(
        CpiContext::new_with_signer(
            a.share_token_program.key(),
            token::MintTo {
                mint: a.share_mint.to_account_info(),
                to: a.locked_shares.to_account_info(),
                authority: a.vault_authority.to_account_info(),
            },
            &[authority_seeds],
        ),
        LOCKED_MIN_SHARES,
    )?;
    token_interface::transfer_checked(
        CpiContext::new(
            a.reserve_token_program.key(),
            token_interface::TransferChecked {
                from: a.locked_source.to_account_info(),
                mint: a.reserve_mint.to_account_info(),
                to: a.reserve.to_account_info(),
                authority: a.payer.to_account_info(),
            },
        ),
        LOCKED_MIN_SHARES,
        a.reserve_mint.decimals,
    )
}
