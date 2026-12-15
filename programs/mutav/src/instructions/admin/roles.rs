//! Role handover and guardians (spec §2, §5.1; ADR 0020, ADR 0033 §6).
//!
//! Every role changes in two steps, so a mistyped key never takes a role:
//! the admin proposes a key, and that key accepts by signing within
//! `HANDOVER_WINDOW_SECS` (72 h).
//!
//! - `propose_role(ROLE_PAUSER, key)` / `accept_role(ROLE_PAUSER)`: the
//!   pauser, on `ProtocolConfig`, when none is set; a set pauser is first
//!   revoked after the config delay (`PendingParam::RevokePauser`).
//! - `propose_admin(key)` / `accept_admin()`: the admin (the Squads vault),
//!   on `ProtocolConfig`. The new admin may accept only 24 h after the
//!   proposal (ADR 0034 decision 7), so a veto has time to land.
//! - `cancel_pending(role)`: the admin clears a pending pauser or admin;
//!   the pauser or a guardian may veto a pending admin (ADR 0034 decision 7).
//! - `propose_operator(key)` / `accept_operator()` /
//!   `cancel_pending_operator()`: the operator of one reserve, on its
//!   `ReserveConfig`. The new operator may accept only after the config
//!   delay; a guardian may veto it meanwhile (ADR 0040). The pauser may not:
//!   its `revoke_operator` clears a pending operator too, but with the live
//!   one.
//! - `set_guardians(keys)`: the admin sets up to three guardian keys in
//!   one step; a guardian can only `pause`, `revoke_operator` and veto.
//!
//! None of them is pause-gated (ADR 0020).

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::{
        field, ADMIN_HANDOVER_DELAY_SECS, HANDOVER_WINDOW_SECS, PROTOCOL_SEED, ROLE_ADMIN,
        ROLE_OPERATOR, ROLE_PAUSER, SEGMENT_SEED, STATE_SEED,
    },
    errors::MutavError,
    events::{
        emit_config_changes, ConfigChanges, GuardiansUpdated, HandoverCancelled,
        ProtocolHandoverCancelled, ProtocolRoleAccepted, ProtocolRoleProposed, RoleAccepted,
        RoleProposed,
    },
    instructions::admin::{
        check_guardians, load_money_account, mark_operator_key, refuse_operator_keys,
        require_not_operator_owned, validate_role_key,
    },
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

/// When a pending key may accept.
enum Ready<'a> {
    /// From the proposal (the pauser).
    AtOnce,
    /// From the stored time (the admin).
    Stored(&'a mut i64),
    /// From `expires_at - HANDOVER_WINDOW_SECS` (an operator, ADR 0040).
    FromExpiry,
}

/// A pending handover: the key, when it may accept, its expiry and the key's
/// field id.
struct Pending<'a> {
    key: &'a mut Pubkey,
    ready: Ready<'a>,
    expires_at: &'a mut i64,
    id: u16,
}

fn pending_of(p: &mut ProtocolConfig, role: u8) -> Result<Pending<'_>> {
    match role {
        ROLE_PAUSER => Ok(Pending {
            key: &mut p.pending_pauser,
            ready: Ready::AtOnce,
            expires_at: &mut p.pending_pauser_expires_at,
            id: field::PENDING_PAUSER,
        }),
        ROLE_ADMIN => Ok(Pending {
            key: &mut p.pending_admin,
            ready: Ready::Stored(&mut p.pending_admin_ready_at),
            expires_at: &mut p.pending_admin_expires_at,
            id: field::PENDING_ADMIN,
        }),
        _ => err!(MutavError::InvalidParameter),
    }
}

fn operator_pending(r: &mut ReserveConfig) -> Pending<'_> {
    Pending {
        key: &mut r.pending_operator,
        ready: Ready::FromExpiry,
        expires_at: &mut r.pending_operator_expires_at,
        id: field::PENDING_OPERATOR,
    }
}

/// Records `key` as pending unless a live proposal is pending: it may accept
/// from `now + delay` for 72 h. Returns `(ready_at, expires_at)`.
fn propose(
    pending: Pending,
    key: Pubkey,
    now: i64,
    delay: i64,
    ch: &mut ConfigChanges,
) -> Result<(i64, i64)> {
    let ready_at = now.checked_add(delay).ok_or(MutavError::MathOverflow)?;
    let expires_at = ready_at
        .checked_add(HANDOVER_WINDOW_SECS)
        .ok_or(MutavError::MathOverflow)?;
    require!(
        *pending.key == Pubkey::default() || now > *pending.expires_at,
        MutavError::HandoverPending
    );
    ch.set(pending.id, pending.key, key);
    if let Ready::Stored(r) = pending.ready {
        *r = ready_at;
    }
    *pending.expires_at = expires_at;
    Ok((ready_at, expires_at))
}

/// The pending key, if `signer` is it, its delay has passed and it has not
/// expired.
fn pending_key(pending: &Pending, signer: &Pubkey, now: i64) -> Result<Pubkey> {
    let key = *pending.key;
    require_keys_neq!(key, Pubkey::default(), MutavError::NoPendingHandover);
    require_keys_eq!(*signer, key, MutavError::Unauthorized);
    let ready = match &pending.ready {
        Ready::AtOnce => true,
        Ready::Stored(at) => now >= **at,
        Ready::FromExpiry => now >= *pending.expires_at - HANDOVER_WINDOW_SECS,
    };
    require!(ready, MutavError::HandoverNotReady);
    require!(now <= *pending.expires_at, MutavError::HandoverExpired);
    Ok(key)
}

/// Clears a pending handover; returns the key that was pending.
fn clear(pending: Pending, ch: &mut ConfigChanges) -> Pubkey {
    let key = *pending.key;
    ch.set(pending.id, pending.key, Pubkey::default());
    if let Ready::Stored(r) = pending.ready {
        *r = 0;
    }
    *pending.expires_at = 0;
    key
}

// ---------------------------------------------------------------------------
// Protocol roles: pauser, admin, guardians.
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct AdminRoleUpdate<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Appoints a pauser when none is set. Replacing a set pauser takes a vetoer
/// away, so it is `LooseningNeedsDelay`: the admin proposes
/// `PendingParam::RevokePauser`, then appoints the new key here once it
/// activates (audit #5 NEW-P2-1).
pub fn handle_propose_role(ctx: Context<AdminRoleUpdate>, role: u8, key: Pubkey) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(role == ROLE_PAUSER, MutavError::InvalidParameter);
    emit_proposal(ctx, role, key)
}

pub fn handle_propose_admin(ctx: Context<AdminRoleUpdate>, key: Pubkey) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    emit_proposal(ctx, ROLE_ADMIN, key)
}

fn emit_proposal(ctx: Context<AdminRoleUpdate>, role: u8, key: Pubkey) -> Result<()> {
    let protocol = &mut ctx.accounts.protocol;
    validate_role_key(protocol, role, &key)?;
    refuse_operator_keys(ctx.remaining_accounts, &[key])?;
    if role == ROLE_PAUSER {
        require_keys_eq!(
            protocol.pauser,
            Pubkey::default(),
            MutavError::LooseningNeedsDelay
        );
    }
    let ts = Clock::get()?.unix_timestamp;
    let mut ch = ConfigChanges::default();
    // The admin waits 24 h (ADR 0034 decision 7); the pauser does not.
    let delay = if role == ROLE_ADMIN {
        ADMIN_HANDOVER_DELAY_SECS
    } else {
        0
    };
    let (ready_at, expires_at) = propose(pending_of(protocol, role)?, key, ts, delay, &mut ch)?;
    let config = protocol.key();
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        ProtocolRoleProposed {
            protocol: config,
            ts,
            role,
            key,
            ready_at,
            expires_at,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct CancelPending<'info> {
    /// The admin; for `ROLE_ADMIN` also the pauser or a guardian (a veto).
    pub authority: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it when the admin signs (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// The admin clears a pending pauser or admin. The pauser or a guardian may
/// veto a pending admin (ADR 0034 decision 7), with no nonce check, so a
/// veto stays fast; a pauser never cancels its own replacement.
pub fn handle_cancel_pending(ctx: Context<CancelPending>, role: u8) -> Result<()> {
    let by = ctx.accounts.authority.key();
    if by == ctx.accounts.protocol.admin {
        refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    } else {
        require!(
            role == ROLE_ADMIN && ctx.accounts.protocol.can_veto(&by),
            MutavError::Unauthorized
        );
    }
    let protocol = &mut ctx.accounts.protocol;
    let pending = pending_of(protocol, role)?;
    require_keys_neq!(
        *pending.key,
        Pubkey::default(),
        MutavError::NoPendingHandover
    );
    let mut ch = ConfigChanges::default();
    let key = clear(pending, &mut ch);
    let config = protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        ProtocolHandoverCancelled {
            protocol: config,
            ts,
            role,
            key,
            by,
        }
    );
    Ok(())
}

/// Up to three distinct guardians, none of them the admin, the pauser or a
/// key that has ever been an operator (ADR 0020; remaining accounts: the
/// `OperatorKey` marker address of each set guardian, see
/// `refuse_operator_keys`). `validate_role_key` refuses
/// a guardian as a new operator. Only fills empty slots: removing or
/// replacing a set guardian is `LooseningNeedsDelay`, proposed as
/// `PendingParam::Guardian` (audit #5 NEW-P2-1).
pub fn handle_set_guardians(ctx: Context<AdminRoleUpdate>, guardians: [Pubkey; 3]) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let protocol = &mut ctx.accounts.protocol;
    require!(
        protocol
            .guardians
            .iter()
            .zip(guardians.iter())
            .all(|(old, new)| *old == Pubkey::default() || old == new),
        MutavError::LooseningNeedsDelay
    );
    check_guardians(protocol, &guardians)?;
    refuse_operator_keys(ctx.remaining_accounts, &guardians)?;
    let mut ch = ConfigChanges::default();
    let ids = [field::GUARDIAN_0, field::GUARDIAN_1, field::GUARDIAN_2];
    for (i, g) in guardians.iter().enumerate() {
        ch.set(ids[i], &mut protocol.guardians[i], *g);
    }
    let config = protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        GuardiansUpdated {
            protocol: config,
            ts,
            guardians,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct AcceptRole<'info> {
    pub new_key: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,
}

pub fn handle_accept_role(ctx: Context<AcceptRole>, role: u8) -> Result<()> {
    require!(role == ROLE_PAUSER, MutavError::InvalidParameter);
    let signer = ctx.accounts.new_key.key();
    let ts = Clock::get()?.unix_timestamp;
    let protocol = &mut ctx.accounts.protocol;
    let key = pending_key(&pending_of(protocol, role)?, &signer, ts)?;
    validate_role_key(protocol, role, &key)?;
    // Again at accept: the key may have been proposed as an operator since.
    refuse_operator_keys(ctx.remaining_accounts, &[key])?;
    let mut ch = ConfigChanges::default();
    clear(pending_of(protocol, role)?, &mut ch);
    let old = protocol.pauser;
    ch.set(field::PAUSER, &mut protocol.pauser, key);
    let config = protocol.key();
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        ProtocolRoleAccepted {
            protocol: config,
            ts,
            role,
            old,
            new: key,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct AcceptAdmin<'info> {
    pub new_admin: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// The new admin takes over; the old admin's pending pauser proposal is
/// dropped. A reserve's pending operator stays until it expires or the new
/// admin cancels it (`cancel_pending_operator`).
pub fn handle_accept_admin(ctx: Context<AcceptAdmin>) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let signer = ctx.accounts.new_admin.key();
    let ts = Clock::get()?.unix_timestamp;
    let protocol = &mut ctx.accounts.protocol;
    let key = pending_key(&pending_of(protocol, ROLE_ADMIN)?, &signer, ts)?;
    validate_role_key(protocol, ROLE_ADMIN, &key)?;
    refuse_operator_keys(ctx.remaining_accounts, &[key])?;
    let mut ch = ConfigChanges::default();
    clear(pending_of(protocol, ROLE_ADMIN)?, &mut ch);
    let old = protocol.admin;
    ch.set(field::ADMIN, &mut protocol.admin, key);
    clear(pending_of(protocol, ROLE_PAUSER)?, &mut ch);
    let config = protocol.key();
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        config,
        ts,
        &ch,
    )?;
    emit_protocol_event!(
        ctx,
        ProtocolRoleAccepted {
            protocol: config,
            ts,
            role: ROLE_ADMIN,
            old,
            new: key,
        }
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// The operator of one reserve (ADR 0033 §6).
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct OperatorRoleUpdate<'info> {
    /// The protocol admin; also a guardian (a veto, checked in the handler).
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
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

/// `propose_operator`: `OperatorRoleUpdate` plus the proposed key's
/// `OperatorKey` marker, created if absent, and its payer (audit #5
/// AV-P2-2).
#[event_cpi]
#[derive(Accounts)]
pub struct ProposeOperator<'info> {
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

    /// CHECK: `["operator_key", key]`; address checked and created in the
    /// handler.
    #[account(mut)]
    pub operator_key: UncheckedAccount<'info>,

    /// Pays the marker's rent when it is created (the admin vault).
    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_propose_operator(ctx: Context<ProposeOperator>, key: Pubkey) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    validate_role_key(&ctx.accounts.protocol, ROLE_OPERATOR, &key)?;
    mark_operator_key(
        ctx.accounts.payer.to_account_info(),
        ctx.accounts.operator_key.to_account_info(),
        ctx.accounts.system_program.key(),
        &key,
        ctx.accounts.reserve_config.reserve_index,
    )?;
    let ts = Clock::get()?.unix_timestamp;
    // The config delay, as for a loosening (ADR 0040). The ready time is not
    // stored: it is `expires_at - HANDOVER_WINDOW_SECS`.
    let delay = ctx.accounts.protocol.config_delay();
    let r = &mut ctx.accounts.reserve_config;
    let mut ch = ConfigChanges::default();
    let (_, expires_at) = propose(operator_pending(r), key, ts, delay, &mut ch)?;
    let config = r.key();
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        config,
        ts,
        &ch,
    )?;
    emit_event!(
        ctx,
        RoleProposed {
            reserve: config,
            ts,
            role: ROLE_OPERATOR,
            key,
            expires_at,
        }
    );
    Ok(())
}

/// The protocol admin clears a reserve's pending operator. A guardian may veto
/// it (ADR 0040), with no nonce check, so a veto stays fast. The pauser may not:
/// it already clears a pending operator with `revoke_operator`.
pub fn handle_cancel_pending_operator(ctx: Context<OperatorRoleUpdate>) -> Result<()> {
    let by = ctx.accounts.admin.key();
    if by == ctx.accounts.protocol.admin {
        refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    } else {
        require!(
            ctx.accounts.protocol.is_guardian(&by),
            MutavError::Unauthorized
        );
    }
    let r = &mut ctx.accounts.reserve_config;
    let pending = operator_pending(r);
    require_keys_neq!(
        *pending.key,
        Pubkey::default(),
        MutavError::NoPendingHandover
    );
    let mut ch = ConfigChanges::default();
    let key = clear(pending, &mut ch);
    let config = r.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        config,
        ts,
        &ch,
    )?;
    emit_event!(
        ctx,
        HandoverCancelled {
            reserve: config,
            ts,
            role: ROLE_OPERATOR,
            key,
        }
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct AcceptOperator<'info> {
    pub new_operator: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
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

    /// CHECK: read leniently by `load_money_account` (a closed account passes).
    #[account(address = reserve_config.treasury_account @ MutavError::InvalidTreasuryAccount)]
    pub treasury_account: UncheckedAccount<'info>,

    /// CHECK: read leniently by `load_money_account` (a closed account passes).
    #[account(address = reserve_config.payments_account @ MutavError::InvalidPaymentsAccount)]
    pub payments_account: UncheckedAccount<'info>,
}

/// The new operator owns neither money account (ADR 0020) and is still
/// distinct from the protocol roles. It accepts only after the config delay
/// counted at `propose_operator`, then has 72 h (ADR 0040).
pub fn handle_accept_operator(ctx: Context<AcceptOperator>) -> Result<()> {
    let signer = ctx.accounts.new_operator.key();
    let ts = Clock::get()?.unix_timestamp;
    let r = &mut ctx.accounts.reserve_config;
    let key = pending_key(&operator_pending(r), &signer, ts)?;
    validate_role_key(&ctx.accounts.protocol, ROLE_OPERATOR, &key)?;
    let token_program = r.reserve_token_program;
    let treasury = load_money_account(
        &ctx.accounts.treasury_account,
        &token_program,
        MutavError::InvalidTreasuryAccount,
    )?;
    let payments = load_money_account(
        &ctx.accounts.payments_account,
        &token_program,
        MutavError::InvalidPaymentsAccount,
    )?;
    require_not_operator_owned(treasury.as_ref(), payments.as_ref(), &key)?;
    let mut ch = ConfigChanges::default();
    clear(operator_pending(r), &mut ch);
    let old = r.operator;
    ch.set(field::OPERATOR, &mut r.operator, key);
    let config = r.key();
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        config,
        ts,
        &ch,
    )?;
    emit_event!(
        ctx,
        RoleAccepted {
            reserve: config,
            ts,
            role: ROLE_OPERATOR,
            old,
            new: key,
        }
    );
    Ok(())
}
