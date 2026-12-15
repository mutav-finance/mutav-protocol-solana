//! Loosening config changes under a delay with veto (ADR 0038 d7, #108), the
//! `adjust_cover` pattern for the protocol admin:
//!
//! - `propose_config_change(target, params)`: the protocol admin records a
//!   change of the `ReserveConfig` or the `ProtocolConfig` (`target`) in the
//!   transient `["pending_config", target]`; it may be activated
//!   `max(config_delay_secs, MIN_CONFIG_DELAY_SECS)` later.
//! - `activate_config_change(target)`: anyone applies it from then until
//!   `HANDOVER_WINDOW_SECS` (72 h) after, re-running every check of
//!   `set_*_config` (ADR 0026, the refresh-in-slot rule); the account closes
//!   to its payer.
//! - `cancel_config_change(target)`: the protocol admin, the pauser or a
//!   guardian vetoes it; anyone clears an expired one.
//!
//! - Role params (audit #5 NEW-P2-1): removing or replacing a set guardian
//!   (`Guardian`) and revoking the pauser (`RevokePauser`) take a vetoer
//!   away, so they wait here too. Each binds the key it removes (`old`):
//!   activation refuses it once that key is no longer in place
//!   (`StaleRoleTarget`), and that key may not cancel it
//!   (`CannotVetoOwnRemoval`); the admin and every other vetoer may. With a
//!   `Guardian` param, activation takes the new key's `OperatorKey` marker
//!   address as its one remaining account (`refuse_operator_keys`, audit #5
//!   AV-P2-2). A role param stands alone in its
//!   proposal (`VetoerChangeMustStandAlone`, audit #5 R5P-1).
//!
//! - External-slot params (ADR 0043): a raise of the posted value
//!   (`ExternalGain`), new bounds (`ExternalBounds`) and a lower markdown
//!   (`ExternalMarkdown`) of the target reserve's external slot. A proposal
//!   that carries one takes the slot as its one remaining account, writable,
//!   in all three instructions. A change that can raise the value NAV
//!   counts (`PendingParam::raises_external`) sets the slot's
//!   `EXTERNAL_RAISE_PENDING` flag, which stops deposit fills until the
//!   change is activated or cancelled. One change per reserve is pending at a
//!   time (the PDA), so clearing the flag never drops another's.
//!
//! `set_reserve_config` / `set_protocol_config` apply tightening params at
//! once and refuse loosening ones (`LooseningNeedsDelay`). One slot per
//! config: a second proposal fails on the existing account. The three
//! instructions take one account list for both targets; for the protocol any
//! reserve is passed (as `propose_destination` does).

use anchor_lang::prelude::*;

use crate::instructions::admin::{
    check_guardians, refuse_advance_nonce, refuse_operator_keys,
    set_config::{apply_protocol_params, apply_reserve_params, ProtocolParam, ReserveParam},
    validate_reserve_config,
};
use crate::{
    constants::*,
    errors::MutavError,
    events::{
        emit_config_changes, AgencyExposureLimitSet, ConfigChangeActivated, ConfigChangeCancelled,
        ConfigChangeProposed, ConfigChanges, ExternalBoundsSet, ExternalMarkdownSet,
        ExternalValuePosted, GuardiansUpdated, PauserRevoked, ProtocolConfigChangeActivated,
        ProtocolConfigChangeCancelled, ProtocolConfigChangeProposed,
    },
    state::{
        AgencyBook, ExternalSlot, PendingConfigChange, PendingParam, ProtocolConfig, ReserveConfig,
        VaultState,
    },
};

/// The params of one proposal, split by kind and checked against its target.
struct Split {
    reserve: Vec<ReserveParam>,
    protocol: Vec<ProtocolParam>,
    exposure: Option<([u8; 16], u64)>,
    /// `(slot, old, key)` of the protocol's guardians (audit #5 NEW-P2-1).
    guardians: Vec<(u8, Pubkey, Pubkey)>,
    /// The pauser to revoke.
    revoke_pauser: Option<Pubkey>,
    /// The params of the reserve's external slot (ADR 0043), at most one of
    /// each kind.
    external: Vec<PendingParam>,
}

fn split(params: &[PendingParam], protocol_target: bool) -> Result<Split> {
    require!(
        !params.is_empty() && params.len() <= MAX_PENDING_PARAMS,
        MutavError::InvalidParameter
    );
    let mut s = Split {
        reserve: vec![],
        protocol: vec![],
        exposure: None,
        guardians: vec![],
        revoke_pauser: None,
        external: vec![],
    };
    for p in params {
        match (*p, protocol_target) {
            (PendingParam::Protocol(x), true) => s.protocol.push(x),
            (PendingParam::Reserve(x), false) => s.reserve.push(x),
            (PendingParam::AgencyExposureLimit { agency_key, limit }, false) => {
                require!(s.exposure.is_none(), MutavError::DuplicateParam);
                s.exposure = Some((agency_key, limit));
            }
            (PendingParam::Guardian { slot, key, old }, true) => {
                require!((slot as usize) < 3, MutavError::InvalidParameter);
                require!(
                    !s.guardians.iter().any(|(x, _, _)| *x == slot),
                    MutavError::DuplicateParam
                );
                s.guardians.push((slot, old, key));
            }
            (PendingParam::RevokePauser { old }, true) => {
                require!(s.revoke_pauser.is_none(), MutavError::DuplicateParam);
                s.revoke_pauser = Some(old);
            }
            (x, false) if x.is_external() => {
                let kind = std::mem::discriminant(&x);
                require!(
                    !s.external.iter().any(|q| std::mem::discriminant(q) == kind),
                    MutavError::DuplicateParam
                );
                s.external.push(x);
            }
            _ => return err!(MutavError::InvalidParameter),
        }
    }
    // One vetoer change per proposal (audit #5 R5P-1): with one pending
    // change per target, removals go one at a time and every other vetoer
    // can veto each; a bundle would leave each removed key unable to veto.
    require!(
        (s.guardians.is_empty() && s.revoke_pauser.is_none()) || params.len() == 1,
        MutavError::VetoerChangeMustStandAlone
    );
    Ok(s)
}

/// Applies the role params of a protocol proposal: the pauser revoked, then
/// each guardian slot set, then the guardians re-checked against the
/// resulting admin and pauser (ADR 0020). Each param's `old` key must still
/// be in place (`StaleRoleTarget`). The operator-key markers (audit #5
/// AV-P2-2) are checked by the caller, which has the remaining accounts.
fn apply_role_params(p: &mut ProtocolConfig, s: &Split, ch: &mut ConfigChanges) -> Result<()> {
    if let Some(old) = s.revoke_pauser {
        require!(
            old != Pubkey::default() && p.pauser == old,
            MutavError::StaleRoleTarget
        );
        ch.set(field::PAUSER, &mut p.pauser, Pubkey::default());
        ch.set(
            field::PENDING_PAUSER,
            &mut p.pending_pauser,
            Pubkey::default(),
        );
        p.pending_pauser_expires_at = 0;
    }
    let ids = [field::GUARDIAN_0, field::GUARDIAN_1, field::GUARDIAN_2];
    for &(slot, old, key) in &s.guardians {
        require_keys_eq!(p.guardians[slot as usize], old, MutavError::StaleRoleTarget);
        ch.set(ids[slot as usize], &mut p.guardians[slot as usize], key);
    }
    check_guardians(p, &p.guardians)
}

/// The reserve's external slot, read from the one remaining account of a
/// proposal that carries a param for it; `None` when it carries none.
fn external_slot(
    params: &[PendingParam],
    reserve: &Pubkey,
    remaining: &[AccountInfo],
) -> Result<Option<Box<ExternalSlot>>> {
    if params.is_empty() {
        return Ok(None);
    }
    let info = remaining.first().ok_or(MutavError::AssetSlotMismatch)?;
    ExternalSlot::load(info, reserve).map(Some)
}

/// Applies the external-slot params (ADR 0043): a gain within its raise
/// limit, new bounds, a lower markdown.
fn apply_external_params(x: &mut ExternalSlot, params: &[PendingParam], now: i64) -> Result<()> {
    for p in params {
        match *p {
            PendingParam::ExternalGain {
                amount,
                attestation_hash,
            } => x.post_gain(amount, attestation_hash, now)?,
            PendingParam::ExternalBounds(b) => x.set_bounds(&b)?,
            PendingParam::ExternalMarkdown { from, to } => x.lower_markdown(from, to)?,
            _ => {}
        }
    }
    Ok(())
}

/// A raise of the external value is among `params`.
fn has_gain(params: &[PendingParam]) -> bool {
    params
        .iter()
        .any(|p| matches!(p, PendingParam::ExternalGain { .. }))
}

/// `target` is this reserve's config (`false`) or the protocol (`true`).
fn is_protocol_target(target: &Pubkey, protocol: &Pubkey, reserve: &Pubkey) -> Result<bool> {
    if target == protocol {
        Ok(true)
    } else {
        require_keys_eq!(*target, *reserve, MutavError::InvalidParameter);
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// propose_config_change
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
#[instruction(target: Pubkey)]
pub struct ProposeConfigChange<'info> {
    pub admin: Signer<'info>,

    /// Pays the pending account's rent and gets it back.
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(
        mut,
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
        space = PENDING_CONFIG_SIZE,
        seeds = [PENDING_CONFIG_SEED, target.as_ref()],
        bump,
    )]
    pub pending_config: Box<Account<'info, PendingConfigChange>>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_propose_config_change(
    ctx: Context<ProposeConfigChange>,
    target: Pubkey,
    params: Vec<PendingParam>,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let a = &ctx.accounts;
    let protocol_target = is_protocol_target(&target, &a.protocol.key(), &a.reserve_config.key())?;
    let s = split(&params, protocol_target)?;
    let now = Clock::get()?.unix_timestamp;
    // A dry run on copies: a change that could never activate is refused
    // now. `activate_config_change` runs every check again.
    if protocol_target {
        let mut p = (**a.protocol).clone();
        let mut ch = ConfigChanges::default();
        if !s.protocol.is_empty() {
            apply_protocol_params(&mut p, &s.protocol, &mut ch)?;
        }
        apply_role_params(&mut p, &s, &mut ch)?;
    } else if !s.reserve.is_empty() {
        let mut r = (**a.reserve_config).clone();
        let fields: Vec<u16> = s.reserve.iter().map(ReserveParam::field).collect();
        for (i, f) in fields.iter().enumerate() {
            require!(!fields[..i].contains(f), MutavError::DuplicateParam);
        }
        let mut ch = ConfigChanges::default();
        for x in &s.reserve {
            x.apply(&mut r, &mut ch);
        }
        validate_reserve_config(&r, &a.protocol, now)?;
    }
    // External-slot params: a dry run on a copy, as above. A pending raise
    // is flagged on the slot, so deposit fills wait for it (ADR 0043).
    if let Some(mut x) = external_slot(&s.external, &target, ctx.remaining_accounts)? {
        apply_external_params(&mut x.clone(), &s.external, now)?;
        if s.external.iter().any(|p| p.raises_external(&x)) {
            x.set_raise_pending(true);
            x.store(&ctx.remaining_accounts[0])?;
        }
    }
    let delay = a.protocol.config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    let ready_at = now.checked_add(delay).ok_or(MutavError::MathOverflow)?;
    let expires_at = ready_at
        .checked_add(HANDOVER_WINDOW_SECS)
        .ok_or(MutavError::MathOverflow)?;

    let pending = &mut ctx.accounts.pending_config;
    pending.version = PROGRAM_LAYOUT_VERSION;
    pending.bump = ctx.bumps.pending_config;
    pending.target = target;
    pending.ready_at = ready_at;
    pending.expires_at = expires_at;
    pending.payer = ctx.accounts.payer.key();
    pending.params = params.clone();

    if protocol_target {
        emit_protocol_event!(
            ctx,
            ProtocolConfigChangeProposed {
                protocol: target,
                ts: now,
                ready_at,
                expires_at,
                params,
            }
        );
    } else {
        emit_event!(
            ctx,
            ConfigChangeProposed {
                reserve: target,
                ts: now,
                ready_at,
                expires_at,
                params,
            }
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// activate_config_change
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct ActivateConfigChange<'info> {
    #[account(
        mut,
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

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// CHECK: address-bound to `reserve_config.treasury_account`; decoded
    /// by the money-account check.
    #[account(address = reserve_config.treasury_account @ MutavError::InvalidTreasuryAccount)]
    pub treasury_account: UncheckedAccount<'info>,

    /// CHECK: address-bound to `reserve_config.payments_account`.
    #[account(address = reserve_config.payments_account @ MutavError::InvalidPaymentsAccount)]
    pub payments_account: UncheckedAccount<'info>,

    /// The book of an `AgencyExposureLimit` param, else omitted.
    #[account(mut, constraint = book.is_supported() @ MutavError::UnsupportedVersion)]
    pub book: Option<Box<Account<'info, AgencyBook>>>,

    #[account(
        mut,
        close = payer,
        seeds = [PENDING_CONFIG_SEED, pending_config.target.as_ref()],
        bump = pending_config.bump,
        constraint = pending_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub pending_config: Box<Account<'info, PendingConfigChange>>,

    /// CHECK: receives the rent; must be the proposal's payer.
    #[account(mut, address = pending_config.payer @ MutavError::InvalidParameter)]
    pub payer: UncheckedAccount<'info>,
}

pub fn handle_activate_config_change(mut ctx: Context<ActivateConfigChange>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let a = &mut ctx.accounts;
    let target = a.pending_config.target;
    let protocol_target = is_protocol_target(&target, &a.protocol.key(), &a.reserve_config.key())?;
    require!(
        now >= a.pending_config.ready_at,
        MutavError::ConfigChangeNotReady
    );
    require!(
        now < a.pending_config.expires_at,
        MutavError::HandoverExpired
    );
    let s = split(&a.pending_config.params, protocol_target)?;

    let mut ch = ConfigChanges::default();
    if protocol_target {
        if !s.protocol.is_empty() {
            apply_protocol_params(&mut a.protocol, &s.protocol, &mut ch)?;
        }
        apply_role_params(&mut a.protocol, &s, &mut ch)?;
        if !s.guardians.is_empty() {
            // Role distinctness (audit #5 AV-P2-2), at activation: a key may
            // have been proposed as an operator since the proposal. Only the
            // keys this change installs, one marker each.
            let new: Vec<Pubkey> = s.guardians.iter().map(|g| g.2).collect();
            refuse_operator_keys(ctx.remaining_accounts, &new)?;
        }
        emit_config_changes(&a.event_authority, &mut **a.protocol, target, now, &ch)?;
        let admin = a.protocol.admin;
        let guardians = a.protocol.guardians;
        if s.revoke_pauser.is_some() {
            emit_protocol_event!(
                ctx,
                PauserRevoked {
                    protocol: target,
                    ts: now,
                    by: admin,
                }
            );
        }
        if !s.guardians.is_empty() {
            emit_protocol_event!(
                ctx,
                GuardiansUpdated {
                    protocol: target,
                    ts: now,
                    guardians,
                }
            );
        }
        emit_protocol_event!(
            ctx,
            ProtocolConfigChangeActivated {
                protocol: target,
                ts: now,
            }
        );
        return Ok(());
    }
    if !s.reserve.is_empty() {
        apply_reserve_params(
            target,
            &mut a.reserve_config,
            &a.protocol,
            &mut a.state,
            &a.treasury_account,
            &a.payments_account,
            &s.reserve,
            &mut ch,
        )?;
    }
    emit_config_changes(&a.event_authority, &mut **a.state, target, now, &ch)?;
    if let Some((agency_key, limit)) = s.exposure {
        let book = a.book.as_mut().ok_or(MutavError::InvalidParameter)?;
        let expected = Pubkey::create_program_address(
            &[BOOK_SEED, target.as_ref(), &agency_key, &[book.bump]],
            &crate::ID,
        )
        .map_err(|_| error!(anchor_lang::error::ErrorCode::ConstraintSeeds))?;
        require_keys_eq!(
            book.key(),
            expected,
            anchor_lang::error::ErrorCode::ConstraintSeeds
        );
        require!(
            book.agency_key == agency_key,
            anchor_lang::error::ErrorCode::ConstraintSeeds
        );
        let old_limit = book.exposure_limit;
        book.exposure_limit = limit;
        emit_event!(
            ctx,
            AgencyExposureLimitSet {
                reserve: target,
                ts: now,
                agency_key,
                old_limit,
                new_limit: limit,
            }
        );
    }
    // The external slot (ADR 0043): applied with every check run again,
    // the pending-raise flag cleared, and the slot re-valued.
    if let Some(mut x) = external_slot(&s.external, &target, ctx.remaining_accounts)? {
        let before = x.clone();
        apply_external_params(&mut x, &s.external, now)?;
        x.set_raise_pending(false);
        x.value_into(&mut ctx.accounts.state, now);
        x.store(&ctx.remaining_accounts[0])?;
        let by = ctx.accounts.protocol.admin;
        if has_gain(&s.external) {
            emit_event!(
                ctx,
                ExternalValuePosted {
                    reserve: target,
                    ts: now,
                    value_before: before.value,
                    value_after: x.value,
                    attestation_hash: x.attestation_hash,
                }
            );
        }
        if x.bounds() != before.bounds() {
            emit_event!(
                ctx,
                ExternalBoundsSet {
                    reserve: target,
                    ts: now,
                    old: before.bounds(),
                    new: x.bounds(),
                }
            );
        }
        if x.markdown_bps != before.markdown_bps {
            emit_event!(
                ctx,
                ExternalMarkdownSet {
                    reserve: target,
                    ts: now,
                    by,
                    old_bps: before.markdown_bps,
                    new_bps: x.markdown_bps,
                }
            );
        }
    }
    emit_event!(
        ctx,
        ConfigChangeActivated {
            reserve: target,
            ts: now,
        }
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// cancel_config_change
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct CancelConfigChange<'info> {
    /// The protocol admin, the pauser or a guardian (not the one a role
    /// param removes); anyone once expired.
    pub authority: Signer<'info>,

    #[account(
        mut,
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
        close = payer,
        seeds = [PENDING_CONFIG_SEED, pending_config.target.as_ref()],
        bump = pending_config.bump,
        constraint = pending_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub pending_config: Box<Account<'info, PendingConfigChange>>,

    /// CHECK: receives the rent; must be the proposal's payer.
    #[account(mut, address = pending_config.payer @ MutavError::InvalidParameter)]
    pub payer: UncheckedAccount<'info>,
}

pub fn handle_cancel_config_change(ctx: Context<CancelConfigChange>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let a = &ctx.accounts;
    let by = a.authority.key();
    let expired = now >= a.pending_config.expires_at;
    if !expired && by != a.protocol.admin {
        require!(a.protocol.can_veto(&by), MutavError::Unauthorized);
        // Others veto a vetoer's removal, not that vetoer (audit #5 NEW-P2-1).
        require!(
            !a.pending_config.params.iter().any(|p| p.removes(&by)),
            MutavError::CannotVetoOwnRemoval
        );
    }
    let target = a.pending_config.target;
    // A cancelled raise of the external value is no longer pending: the
    // slot's flag is cleared, so deposit fills may run again (ADR 0043).
    if a.pending_config.params.iter().any(|p| p.is_external()) {
        let info = ctx
            .remaining_accounts
            .first()
            .ok_or(MutavError::AssetSlotMismatch)?;
        let mut x = ExternalSlot::load(info, &target)?;
        x.set_raise_pending(false);
        x.store(info)?;
    }
    if is_protocol_target(&target, &a.protocol.key(), &a.reserve_config.key())? {
        emit_protocol_event!(
            ctx,
            ProtocolConfigChangeCancelled {
                protocol: target,
                ts: now,
                by,
            }
        );
    } else {
        emit_event!(
            ctx,
            ConfigChangeCancelled {
                reserve: target,
                ts: now,
                by,
            }
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// set_agency_exposure_limit
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16])]
pub struct SetAgencyExposureLimit<'info> {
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
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Sets one agency's exposure limit (ADR 0038 d3). A tightening (a first
/// limit, or a lower one) applies at once, even below the current exposure:
/// that stops new cover for the agency and touches nothing existing. A
/// loosening goes through `propose_config_change`.
pub fn handle_set_agency_exposure_limit(
    ctx: Context<SetAgencyExposureLimit>,
    agency_key: [u8; 16],
    limit: u64,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let book = &mut ctx.accounts.book;
    let old_limit = book.exposure_limit;
    require!(
        !crate::instructions::admin::set_config::off_cap_loosens(old_limit, limit),
        MutavError::LooseningNeedsDelay
    );
    book.exposure_limit = limit;
    emit_event!(
        ctx,
        AgencyExposureLimitSet {
            reserve: ctx.accounts.reserve_config.key(),
            ts: Clock::get()?.unix_timestamp,
            agency_key,
            old_limit,
            new_limit: limit,
        }
    );
    Ok(())
}
