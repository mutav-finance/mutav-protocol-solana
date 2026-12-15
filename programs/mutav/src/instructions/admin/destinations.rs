//! Money destinations under a delay with veto (ADR 0034 decision 7; plan
//! §3.2): the reserve's payments account (`DEST_PAYMENTS`) and treasury
//! account (`DEST_TREASURY`), on `ReserveConfig`, and the protocol's
//! `rent_collector` (`DEST_RENT_COLLECTOR`) and compliance account
//! (`DEST_COMPLIANCE`, audit #5 R5T-2: where `return_unsolicited` pays), on
//! `ProtocolConfig`; and the custody account of the reserve's external slot
//! (`DEST_CUSTODY`, ADR 0043 d5), on its `ExternalSlot`, which is passed as
//! the first remaining account.
//!
//! - `propose_destination(kind)`: the admin proposes `new_account`; it takes
//!   effect no earlier than `DESTINATION_DELAY_SECS` (48 h) later.
//! - `activate_pending_destination(kind)`: anyone installs it from then on
//!   until `HANDOVER_WINDOW_SECS` (72 h) after that (Julia, 2026-12-08: the
//!   role-handover rule), after the kind's checks run again on the state of
//!   that moment. An expired proposal may be replaced without a cancel.
//! - `cancel_pending_destination(kind)`: the admin, the pauser or a guardian
//!   drops it (the veto).
//!
//! Until activation every flow keeps the current account. Events and
//! `ConfigUpdated` go on the log of the account that changes: the reserve's
//! (`event_seq`) for kinds 1, 2 and 5, the protocol's (`config_seq`) for
//! kinds 3 and 4. The three instructions take one account list for every
//! kind; for kinds 3 and 4 any reserve is passed.

use anchor_lang::prelude::*;

use crate::instructions::admin::{
    check_custody, load_money_account, refuse_advance_nonce, refuse_operator_keys,
    validate_money_accounts, vault_authority_key, Installing, Money,
};
use crate::{
    constants::{
        field, DESTINATION_DELAY_SECS, DEST_COMPLIANCE, DEST_CUSTODY, DEST_PAYMENTS,
        DEST_RENT_COLLECTOR, DEST_TREASURY, HANDOVER_WINDOW_SECS, PROTOCOL_SEED, SEGMENT_SEED,
        STATE_SEED,
    },
    errors::MutavError,
    events::{
        emit_config_changes, ConfigChanges, DestinationActivated, DestinationCancelled,
        DestinationProposed, ProtocolDestinationActivated, ProtocolDestinationCancelled,
        ProtocolDestinationProposed,
    },
    state::{ExternalSlot, ProtocolConfig, ReserveConfig, VaultState},
};

/// One destination: the installed key, the pending key, when it may be
/// activated (`0` = nothing pending), when it expires and the two field ids.
struct Slot<'a> {
    current: &'a mut Pubkey,
    pending: &'a mut Pubkey,
    at: &'a mut i64,
    expires_at: &'a mut i64,
    id: u16,
    pending_id: u16,
}

fn slot<'a>(
    p: &'a mut ProtocolConfig,
    r: &'a mut ReserveConfig,
    x: Option<&'a mut ExternalSlot>,
    kind: u8,
) -> Result<Slot<'a>> {
    Ok(match kind {
        DEST_CUSTODY => {
            let x = x.ok_or(MutavError::AssetSlotMismatch)?;
            Slot {
                current: &mut x.custody_account,
                pending: &mut x.pending_custody_account,
                at: &mut x.pending_custody_at,
                expires_at: &mut x.pending_custody_expires_at,
                id: field::CUSTODY_ACCOUNT,
                pending_id: field::PENDING_CUSTODY,
            }
        }
        DEST_PAYMENTS => Slot {
            current: &mut r.payments_account,
            pending: &mut r.pending_payments_account,
            at: &mut r.pending_payments_at,
            expires_at: &mut r.pending_payments_expires_at,
            id: field::PAYMENTS_ACCOUNT,
            pending_id: field::PENDING_PAYMENTS,
        },
        DEST_TREASURY => Slot {
            current: &mut r.treasury_account,
            pending: &mut r.pending_treasury_account,
            at: &mut r.pending_treasury_at,
            expires_at: &mut r.pending_treasury_expires_at,
            id: field::TREASURY_ACCOUNT,
            pending_id: field::PENDING_TREASURY,
        },
        DEST_RENT_COLLECTOR => Slot {
            current: &mut p.rent_collector,
            pending: &mut p.pending_rent_collector,
            at: &mut p.pending_rent_collector_at,
            expires_at: &mut p.pending_rent_collector_expires_at,
            id: field::RENT_COLLECTOR,
            pending_id: field::PENDING_RENT_COLLECTOR,
        },
        DEST_COMPLIANCE => Slot {
            current: &mut p.compliance_account,
            pending: &mut p.pending_compliance_account,
            at: &mut p.pending_compliance_at,
            expires_at: &mut p.pending_compliance_expires_at,
            id: field::COMPLIANCE_ACCOUNT,
            pending_id: field::PENDING_COMPLIANCE,
        },
        _ => return err!(MutavError::InvalidParameter),
    })
}

/// The reserve's external slot for `DEST_CUSTODY`, read from the first
/// remaining account; `None` for every other kind.
fn custody_slot(
    kind: u8,
    r: &Account<ReserveConfig>,
    remaining: &[AccountInfo],
) -> Result<Option<Box<ExternalSlot>>> {
    if kind != DEST_CUSTODY {
        return Ok(None);
    }
    let info = remaining.first().ok_or(MutavError::AssetSlotMismatch)?;
    ExternalSlot::load(info, &r.key()).map(Some)
}

/// Writes the slot of `custody_slot` back over its account.
fn store_custody_slot(x: &Option<Box<ExternalSlot>>, remaining: &[AccountInfo]) -> Result<()> {
    match (x, remaining.first()) {
        (Some(x), Some(info)) => x.store(info),
        _ => Ok(()),
    }
}

/// The checks of `kind` on `new`, against the state as it is now; run at
/// proposal and again at activation.
///
/// - Payments, treasury: `new` is a plain token account of the reserve's
///   mint and token program (no delegate, no close authority, not frozen),
///   not owned by the vault authority, the capital wallet or the operator,
///   and not the other money account (`other`, the current one, read
///   leniently). Spec §2.1, ADR 0020.
/// - Rent collector, compliance account: not the default key and not an
///   account of this program.
/// - Compliance account, also: owned by the system program (a wallet; an
///   address never funded reads as one, as for the rent collector), so
///   never a token account or another program's account; and never an
///   operator key: `other` is its `["operator_key", key]` marker, which must
///   not exist (`refuse_operator_keys`; audit #5 delta re-review).
/// - Custody account: `check_custody` (ADR 0043 d5); `other` is not read.
fn check_destination(
    p: &ProtocolConfig,
    r: &Account<ReserveConfig>,
    kind: u8,
    new: &AccountInfo,
    other: &AccountInfo,
) -> Result<()> {
    let (side, err, other_key, other_err) = match kind {
        DEST_CUSTODY => return check_custody(p, r, new),
        DEST_RENT_COLLECTOR | DEST_COMPLIANCE => {
            require_keys_neq!(new.key(), Pubkey::default(), MutavError::InvalidParameter);
            require_keys_neq!(*new.owner, crate::ID, MutavError::InvalidParameter);
            if kind == DEST_COMPLIANCE {
                require_keys_eq!(
                    *new.owner,
                    anchor_lang::system_program::ID,
                    MutavError::InvalidParameter
                );
                refuse_operator_keys(std::slice::from_ref(other), &[new.key()])?;
            }
            return Ok(());
        }
        DEST_PAYMENTS => (
            Installing::Payments,
            MutavError::InvalidPaymentsAccount,
            r.treasury_account,
            MutavError::InvalidTreasuryAccount,
        ),
        DEST_TREASURY => (
            Installing::Treasury,
            MutavError::InvalidTreasuryAccount,
            r.payments_account,
            MutavError::InvalidPaymentsAccount,
        ),
        _ => return err!(MutavError::InvalidParameter),
    };
    require_keys_eq!(other.key(), other_key, other_err);
    let installed =
        load_money_account(new, &r.reserve_token_program, err)?.ok_or_else(|| error!(err))?;
    let current = load_money_account(other, &r.reserve_token_program, other_err)?;
    let installed = Money {
        key: new.key(),
        account: Some(&installed),
    };
    let current = Money::loaded(other.key(), &current);
    let (treasury, payments) = if side == Installing::Treasury {
        (installed, current)
    } else {
        (current, installed)
    };
    validate_money_accounts(
        &r.reserve_mint,
        treasury,
        payments,
        &r.mutav_capital_wallet,
        &vault_authority_key(&r.key(), r.authority_bump)?,
        &r.operator,
        side,
    )
}

/// Kinds that live on `ProtocolConfig` (its log, its events).
fn is_protocol(kind: u8) -> bool {
    matches!(kind, DEST_RENT_COLLECTOR | DEST_COMPLIANCE)
}

/// Sends the `ConfigUpdated` of `ch` on the log of `kind`'s account.
fn emit_changes(
    event_authority: &AccountInfo,
    protocol: &mut ProtocolConfig,
    state: &mut VaultState,
    keys: (Pubkey, Pubkey),
    kind: u8,
    ts: i64,
    ch: &ConfigChanges,
) -> Result<()> {
    if is_protocol(kind) {
        emit_config_changes(event_authority, protocol, keys.0, ts, ch)
    } else {
        emit_config_changes(event_authority, state, keys.1, ts, ch)
    }
}

// ---------------------------------------------------------------------------
// propose_destination
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct ProposeDestination<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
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

    /// CHECK: the proposed destination; checked per kind in the handler
    /// (`check_destination`).
    pub new_account: UncheckedAccount<'info>,

    /// CHECK: kind 1: the current treasury account; kind 2: the current
    /// payments account (address-checked and read leniently in the
    /// handler); kinds 3 and 5: not read; kind 4: the new key's
    /// `["operator_key", key]` marker (address-checked; must not exist).
    pub other_account: UncheckedAccount<'info>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_propose_destination(ctx: Context<ProposeDestination>, kind: u8) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let a = &mut *ctx.accounts;
    let mut ext = custody_slot(kind, &a.reserve_config, ctx.remaining_accounts)?;
    check_destination(
        &a.protocol,
        &a.reserve_config,
        kind,
        &a.new_account,
        &a.other_account,
    )?;
    let ts = Clock::get()?.unix_timestamp;
    let effective_at = ts
        .checked_add(DESTINATION_DELAY_SECS)
        .ok_or(MutavError::MathOverflow)?;
    let expires_at = effective_at
        .checked_add(HANDOVER_WINDOW_SECS)
        .ok_or(MutavError::MathOverflow)?;
    let key = a.new_account.key();
    let keys = (a.protocol.key(), a.reserve_config.key());
    let mut ch = ConfigChanges::default();
    {
        let s = slot(
            &mut a.protocol,
            &mut a.reserve_config,
            ext.as_deref_mut(),
            kind,
        )?;
        require!(
            *s.at == 0 || ts > *s.expires_at,
            MutavError::DestinationPending
        );
        ch.set(s.pending_id, s.pending, key);
        *s.at = effective_at;
        *s.expires_at = expires_at;
    }
    store_custody_slot(&ext, ctx.remaining_accounts)?;
    emit_changes(
        &a.event_authority,
        &mut a.protocol,
        &mut a.state,
        keys,
        kind,
        ts,
        &ch,
    )?;
    if is_protocol(kind) {
        emit_protocol_event!(
            ctx,
            ProtocolDestinationProposed {
                protocol: keys.0,
                ts,
                kind,
                key,
                effective_at,
                expires_at,
            }
        );
    } else {
        emit_event!(
            ctx,
            DestinationProposed {
                reserve: keys.1,
                ts,
                kind,
                key,
                effective_at,
                expires_at,
            }
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// activate_pending_destination (permissionless)
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct ActivatePendingDestination<'info> {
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

    /// CHECK: must be the pending key; its checks run again in the handler.
    pub new_account: UncheckedAccount<'info>,

    /// CHECK: as in `propose_destination`.
    pub other_account: UncheckedAccount<'info>,
}

pub fn handle_activate_pending_destination(
    ctx: Context<ActivatePendingDestination>,
    kind: u8,
) -> Result<()> {
    let a = &mut *ctx.accounts;
    let ts = Clock::get()?.unix_timestamp;
    let new = a.new_account.key();
    let keys = (a.protocol.key(), a.reserve_config.key());
    let mut ext = custody_slot(kind, &a.reserve_config, ctx.remaining_accounts)?;
    {
        let s = slot(
            &mut a.protocol,
            &mut a.reserve_config,
            ext.as_deref_mut(),
            kind,
        )?;
        require!(*s.at != 0, MutavError::NoPendingDestination);
        require_keys_eq!(new, *s.pending, MutavError::InvalidParameter);
        require!(ts >= *s.at, MutavError::DestinationNotReady);
        require!(ts <= *s.expires_at, MutavError::HandoverExpired);
    }
    check_destination(
        &a.protocol,
        &a.reserve_config,
        kind,
        &a.new_account,
        &a.other_account,
    )?;
    let mut ch = ConfigChanges::default();
    let old = {
        let s = slot(
            &mut a.protocol,
            &mut a.reserve_config,
            ext.as_deref_mut(),
            kind,
        )?;
        let old = *s.current;
        ch.set(s.id, s.current, new);
        ch.set(s.pending_id, s.pending, Pubkey::default());
        *s.at = 0;
        *s.expires_at = 0;
        old
    };
    store_custody_slot(&ext, ctx.remaining_accounts)?;
    emit_changes(
        &a.event_authority,
        &mut a.protocol,
        &mut a.state,
        keys,
        kind,
        ts,
        &ch,
    )?;
    if is_protocol(kind) {
        emit_protocol_event!(
            ctx,
            ProtocolDestinationActivated {
                protocol: keys.0,
                ts,
                kind,
                old,
                new,
            }
        );
    } else {
        emit_event!(
            ctx,
            DestinationActivated {
                reserve: keys.1,
                ts,
                kind,
                old,
                new,
            }
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// cancel_pending_destination
// ---------------------------------------------------------------------------

#[event_cpi]
#[derive(Accounts)]
pub struct CancelPendingDestination<'info> {
    /// The admin, the pauser or a guardian.
    pub authority: Signer<'info>,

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

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it when the admin signs (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// The veto: no nonce check for the pauser or a guardian, so it stays fast.
pub fn handle_cancel_pending_destination(
    ctx: Context<CancelPendingDestination>,
    kind: u8,
) -> Result<()> {
    let a = &mut *ctx.accounts;
    let by = a.authority.key();
    if by == a.protocol.admin {
        refuse_advance_nonce(&a.instructions_sysvar)?;
    } else {
        require!(a.protocol.can_veto(&by), MutavError::Unauthorized);
    }
    let ts = Clock::get()?.unix_timestamp;
    let keys = (a.protocol.key(), a.reserve_config.key());
    let mut ch = ConfigChanges::default();
    let mut ext = custody_slot(kind, &a.reserve_config, ctx.remaining_accounts)?;
    let key = {
        let s = slot(
            &mut a.protocol,
            &mut a.reserve_config,
            ext.as_deref_mut(),
            kind,
        )?;
        require!(*s.at != 0, MutavError::NoPendingDestination);
        let key = *s.pending;
        ch.set(s.pending_id, s.pending, Pubkey::default());
        *s.at = 0;
        *s.expires_at = 0;
        key
    };
    store_custody_slot(&ext, ctx.remaining_accounts)?;
    emit_changes(
        &a.event_authority,
        &mut a.protocol,
        &mut a.state,
        keys,
        kind,
        ts,
        &ch,
    )?;
    if is_protocol(kind) {
        emit_protocol_event!(
            ctx,
            ProtocolDestinationCancelled {
                protocol: keys.0,
                ts,
                kind,
                key,
                by,
            }
        );
    } else {
        emit_event!(
            ctx,
            DestinationCancelled {
                reserve: keys.1,
                ts,
                kind,
                key,
                by,
            }
        );
    }
    Ok(())
}
