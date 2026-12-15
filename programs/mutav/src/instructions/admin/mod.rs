//! Admin and role instructions (spec §5.1; ADR 0020, ADR 0026), and the
//! external holdings slot (ADR 0043). Planned later: `whitelist_adapter`,
//! `remove_adapter`.

pub mod approve_claim;
pub mod clear_fulfil_halt;
pub mod config_change;
pub mod custody;
pub mod destinations;
pub mod external;
pub mod external_value;
pub mod init;
pub mod pause;
pub mod products;
pub mod revoke_operator;
pub mod roles;
pub mod set_allowlist_root;
pub mod set_config;
pub mod unsolicited;
pub mod veto_approval;
pub mod withdraw_filing;

pub use approve_claim::*;
pub use clear_fulfil_halt::*;
pub use config_change::*;
pub use custody::*;
pub use destinations::*;
pub use external::*;
pub use external_value::*;
pub use init::*;
pub use pause::*;
pub use products::*;
pub use revoke_operator::*;
pub use roles::*;
pub use set_allowlist_root::*;
pub use set_config::*;
pub use unsolicited::*;
pub use veto_approval::*;
pub use withdraw_filing::*;

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::{
        AUTHORITY_SEED, BPS_DENOMINATOR, KNOWN_DISABLED_OPS, MAX_CLOSE_DELAY_SECS,
        MAX_CONFIG_DELAY_SECS, MAX_COVERAGE_RATIO_BPS, MAX_COVER_ADJUST_BPS,
        MAX_COVER_ADJUST_VALIDITY_SECS, MAX_FEE_TAKE_BPS, MAX_SETTLE_GRACE_SECS,
        MIN_CLOSE_DELAY_SECS, MIN_CONFIG_DELAY_SECS, MIN_COVERAGE_RATIO_BPS, MIN_SETTLE_GRACE_SECS,
        OPERATOR_KEY_SEED, OPERATOR_KEY_SIZE, PROGRAM_LAYOUT_VERSION, ROLE_ADMIN, ROLE_OPERATOR,
        ROLE_PAUSER, SUPPORTED_FEATURES,
    },
    errors::MutavError,
    state::{OperatorKey, ProtocolConfig, ReserveConfig},
};

/// Refuses a transaction that advances a durable nonce (ADR 0034 §3), so an
/// admin signature cannot be collected now and replayed at any later time.
/// The instructions sysvar lists the transaction's top-level instructions,
/// so an admin call made by CPI (a Squads vault transaction) is covered.
/// Checks every one, not only index 0, where the runtime looks for it.
pub(crate) fn refuse_advance_nonce(ix_sysvar: &AccountInfo) -> Result<()> {
    let n = {
        let data = ix_sysvar.try_borrow_data()?;
        let b = data.get(..2).ok_or(ProgramError::InvalidAccountData)?;
        u16::from_le_bytes([b[0], b[1]])
    };
    for i in 0..n {
        let ix = solana_instructions_sysvar::load_instruction_at_checked(i.into(), ix_sysvar)?;
        // `SystemInstruction::AdvanceNonceAccount` is variant 4 (u32 LE).
        require!(
            ix.program_id != anchor_lang::system_program::ID || !ix.data.starts_with(&[4, 0, 0, 0]),
            MutavError::DurableNonceRefused
        );
    }
    Ok(())
}

/// `key` may take `role` (ADR 0020, ADR 0033 §6): it is not the default key,
/// it differs from the keys of the other roles it is compared with, and it
/// is not a guardian. `ROLE_ADMIN` and `ROLE_PAUSER` live on
/// `ProtocolConfig` and are compared with each other; `ROLE_OPERATOR` lives
/// on one reserve and is compared with both. Checked when a handover is
/// proposed and again when it is accepted, since the other roles may have
/// changed in between. An unknown role is `InvalidParameter`.
pub(crate) fn validate_role_key(p: &ProtocolConfig, role: u8, key: &Pubkey) -> Result<()> {
    require_keys_neq!(*key, Pubkey::default(), MutavError::InvalidParameter);
    let others = match role {
        ROLE_OPERATOR => [p.admin, p.pauser],
        ROLE_PAUSER => [p.admin, p.admin],
        ROLE_ADMIN => [p.pauser, p.pauser],
        _ => return err!(MutavError::InvalidParameter),
    };
    require!(
        !others.contains(key) && !p.is_guardian(key),
        MutavError::RolesNotDistinct
    );
    Ok(())
}

/// Each set guardian is distinct from the others, the admin and the pauser
/// (ADR 0020). The default key is an empty slot.
pub(crate) fn check_guardians(p: &ProtocolConfig, guardians: &[Pubkey; 3]) -> Result<()> {
    for (i, g) in guardians.iter().enumerate() {
        if *g == Pubkey::default() {
            continue;
        }
        require!(
            *g != p.admin && *g != p.pauser && !guardians[..i].contains(g),
            MutavError::RolesNotDistinct
        );
    }
    Ok(())
}

/// No `key` has ever been an operator or proposed operator of any reserve
/// (ADR 0020; audit #5 AV-P2-2, b1). `markers` are the remaining accounts:
/// the `["operator_key", key]` address of each non-default key, in order,
/// and nothing else (`InvalidParameter`). A marker owned by this program
/// exists: `RolesNotDistinct`. O(1) in the number of reserves.
pub(crate) fn refuse_operator_keys(markers: &[AccountInfo], keys: &[Pubkey]) -> Result<()> {
    let mut m = markers.iter();
    for k in keys.iter().filter(|k| **k != Pubkey::default()) {
        let info = m.next().ok_or(MutavError::InvalidParameter)?;
        let (pda, _) = operator_key_address(k);
        require_keys_eq!(*info.key, pda, MutavError::InvalidParameter);
        require_keys_neq!(*info.owner, crate::ID, MutavError::RolesNotDistinct);
    }
    require!(m.next().is_none(), MutavError::InvalidParameter);
    Ok(())
}

/// `["operator_key", key]` and its bump.
pub(crate) fn operator_key_address(key: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[OPERATOR_KEY_SEED, key.as_ref()], &crate::ID)
}

/// Creates the `OperatorKey` marker of `key` at `marker` unless it exists
/// (audit #5 AV-P2-2). Tolerates a pre-funded address, as Anchor `init`
/// does (`create_pda_account`).
pub(crate) fn mark_operator_key<'info>(
    payer: AccountInfo<'info>,
    marker: AccountInfo<'info>,
    system_program: Pubkey,
    key: &Pubkey,
    reserve_index: u32,
) -> Result<()> {
    let (pda, bump) = operator_key_address(key);
    require_keys_eq!(marker.key(), pda, MutavError::InvalidParameter);
    if *marker.owner == crate::ID {
        return Ok(());
    }
    let seeds: &[&[u8]] = &[OPERATOR_KEY_SEED, key.as_ref(), &[bump]];
    init::create_pda_account(
        payer,
        marker.clone(),
        system_program,
        OPERATOR_KEY_SIZE,
        &crate::ID,
        seeds,
    )?;
    let m = OperatorKey {
        version: PROGRAM_LAYOUT_VERSION,
        bump,
        key: *key,
        first_reserve_index: reserve_index,
        created_at: Clock::get()?.unix_timestamp,
        _reserved: [0; 16],
    };
    let mut data = marker.try_borrow_mut_data()?;
    m.try_serialize(&mut &mut data[..])
}

/// Program bounds on `ProtocolConfig`, after `initialize_protocol` writes it
/// or `set_protocol_config` applies its params (ADR 0033 §5).
pub(crate) fn validate_protocol_config(p: &ProtocolConfig) -> Result<()> {
    require!(
        p.fee_take_bps <= MAX_FEE_TAKE_BPS,
        MutavError::InvalidParameter
    );
    require!(
        (MIN_COVERAGE_RATIO_BPS..=MAX_COVERAGE_RATIO_BPS).contains(&p.min_coverage_ratio_bps),
        MutavError::InvalidParameter
    );
    require!(
        p.max_cover_adjust_bps_ceiling <= MAX_COVER_ADJUST_BPS,
        MutavError::InvalidParameter
    );
    require!(
        (MIN_CONFIG_DELAY_SECS..=MAX_CONFIG_DELAY_SECS).contains(&p.config_delay_secs),
        MutavError::InvalidParameter
    );
    Ok(())
}

/// Program bounds on one reserve's whole config against `p`, after
/// `init_reserve` writes it or `set_reserve_config` applies its params (spec
/// §5.1, §7, §8; ADRs 0021, 0022, 0026, 0033, 0036).
pub(crate) fn validate_reserve_config(
    c: &ReserveConfig,
    p: &ProtocolConfig,
    now: i64,
) -> Result<()> {
    require!(c.is_supported(), MutavError::InvalidParameter);
    // Feature bits this binary does not support fail closed (spec §14.3).
    // Clearing a bit is always allowed.
    require!(
        c.feature_flags & !SUPPORTED_FEATURES == 0,
        MutavError::FeatureNotSupported
    );
    // The protocol floor ≤ c ≤ 1.0 (ADR 0016, ADR 0022, ADR 0033 §5): above
    // 1.0 the reserve would hold more than every cover it backs.
    require!(
        (p.min_coverage_ratio_bps.max(MIN_COVERAGE_RATIO_BPS)..=MAX_COVERAGE_RATIO_BPS)
            .contains(&c.coverage_ratio_bps),
        MutavError::InvalidParameter
    );
    let k = &c.caps;
    require!(
        k.max_nav_move_bps <= BPS_DENOMINATOR,
        MutavError::InvalidParameter
    );
    require!(
        k.max_tvl > 0 && k.max_cover_per_guarantee > 0,
        MutavError::InvalidParameter
    );
    // A zero per-call cap would block every claim payment (F7).
    require!(
        k.max_claim_per_call > 0 && k.max_claim_per_period >= k.max_claim_per_call,
        MutavError::InvalidParameter
    );
    require!(
        k.min_request > 0 && k.min_request <= k.max_request,
        MutavError::InvalidParameter
    );
    // The stress buffer asks for capital the reserve could hold: never more
    // than `max_tvl` (ADR 0022). `0` = no stress term.
    require!(k.stress_buffer <= k.max_tvl, MutavError::InvalidParameter);
    require!(
        k.max_queue_wait_secs >= 0 && k.max_reinstate_age >= 0,
        MutavError::InvalidParameter
    );
    require!(
        k.max_cover_adjust_bps <= MAX_COVER_ADJUST_BPS
            && k.max_cover_adjust_bps <= p.max_cover_adjust_bps_ceiling,
        MutavError::InvalidParameter
    );
    // The posted index is dated at most 45 days ahead (ADR 0032 decision C).
    let latest = now
        .checked_add(MAX_COVER_ADJUST_VALIDITY_SECS)
        .ok_or(MutavError::MathOverflow)?;
    require!(
        (0..=latest).contains(&c.max_cover_adjust_until),
        MutavError::InvalidParameter
    );
    require_keys_neq!(
        c.mutav_capital_wallet,
        Pubkey::default(),
        MutavError::InvalidParameter
    );
    // Eligibility (ADR 0033 §4): only products that exist, a band range, and
    // no agency proof (not built, plan D18).
    require!(
        c.product_mask
            .checked_shr(u32::from(p.product_count))
            .unwrap_or(0)
            == 0,
        MutavError::InvalidParameter
    );
    require!(
        c.risk_band_min <= c.risk_band_max,
        MutavError::InvalidParameter
    );
    require!(c.agency_root == [0; 32], MutavError::InvalidParameter);
    // Reclaim (ADR 0036 §6): off, or at least the reinstate age and 30 days.
    require!(
        c.close_delay_secs == 0
            || (MIN_CLOSE_DELAY_SECS.max(k.max_reinstate_age)..=MAX_CLOSE_DELAY_SECS)
                .contains(&c.close_delay_secs),
        MutavError::InvalidParameter
    );
    require!(
        (MIN_SETTLE_GRACE_SECS..=MAX_SETTLE_GRACE_SECS).contains(&c.settle_grace_secs),
        MutavError::InvalidParameter
    );
    require!(
        c.disabled_ops & !KNOWN_DISABLED_OPS == 0,
        MutavError::InvalidParameter
    );
    // The settlement floor's complement is a share (ADR 0041 d5).
    require!(
        c.max_held_bps <= BPS_DENOMINATOR,
        MutavError::InvalidParameter
    );
    Ok(())
}

/// Which money account is being installed, and so has to be a plain account
/// (no delegate, no close authority, not frozen). The account already in
/// place is not re-checked for plainness: an issuer freeze or a delegate set
/// on it must not block replacing either account or changing the reserve_config.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Installing {
    /// `init_reserve`: both accounts are new.
    Both,
    /// A treasury destination (`DEST_TREASURY`).
    Treasury,
    /// A payments destination (`DEST_PAYMENTS`).
    Payments,
    /// `set_config`: neither; only the owner rules are re-checked.
    Neither,
}

/// One money account (treasury or payments) as the money-flow rules see it:
/// its address and, unless it is closed, its token account. The account
/// being installed is always decoded; a current one is read leniently
/// ([`load_money_account`]).
#[derive(Clone, Copy)]
pub(crate) struct Money<'a> {
    pub key: Pubkey,
    pub account: Option<&'a TokenAccount>,
}

impl<'a> Money<'a> {
    /// A decoded token account (the one being installed).
    pub fn of(a: &'a InterfaceAccount<TokenAccount>) -> Self {
        Self {
            key: a.key(),
            account: Some(a),
        }
    }

    /// A current account read with [`load_money_account`].
    pub fn loaded(key: Pubkey, account: &'a Option<TokenAccount>) -> Self {
        Self {
            key,
            account: account.as_ref(),
        }
    }
}

/// Reads a **current** money account (the one recorded in `ReserveConfig`)
/// leniently, so a closed treasury or payments account never blocks
/// `set_config`, `accept_role` or replacing either account:
///
/// - owned by the system program with no data: closed, `None` (it may still
///   hold lamports, which anyone can send to a closed address);
/// - owned by `token_program`: decoded as a token account, else `err` (a mint
///   or a malformed account is refused);
/// - owned by any other program, with or without data: `err`.
pub(crate) fn load_money_account(
    info: &AccountInfo,
    token_program: &Pubkey,
    err: MutavError,
) -> Result<Option<TokenAccount>> {
    if *info.owner == anchor_lang::system_program::ID && info.data_is_empty() {
        return Ok(None);
    }
    require_keys_eq!(*info.owner, *token_program, err);
    let data = info.try_borrow_data()?;
    let a = TokenAccount::try_deserialize(&mut &data[..]).map_err(|_| error!(err))?;
    Ok(Some(a))
}

/// The three MUTAV money flows stay apart (spec §2.1): the treasury and
/// payments token accounts are different BRS accounts, the capital wallet owns
/// neither of them, neither is one of the reserve's own token accounts (owned
/// by the vault authority PDA), and the operator owns neither (ADR 0020):
/// claim payments and the fee take never land in an account the operator
/// controls. A revoked operator (the default key) is not compared. The
/// account being installed (`installing`) may not have a delegate or a close
/// authority (someone other than the owner could move or close it) or be
/// frozen (a frozen payments account would stop `pay_claim` until it is
/// replaced). A closed current account has no owner to compare: its rules
/// are skipped, and the admin replaces it.
pub(crate) fn validate_money_accounts(
    reserve_mint: &Pubkey,
    treasury: Money,
    payments: Money,
    mutav_capital_wallet: &Pubkey,
    vault_authority: &Pubkey,
    operator: &Pubkey,
    installing: Installing,
) -> Result<()> {
    let (t, p) = (treasury.account, payments.account);
    for a in t.iter().chain(p.iter()) {
        require_keys_eq!(a.mint, *reserve_mint, MutavError::InvalidMint);
    }
    require_keys_neq!(treasury.key, payments.key, MutavError::InvalidParameter);
    if matches!(installing, Installing::Both | Installing::Treasury) {
        let a = t.ok_or(MutavError::InvalidTreasuryAccount)?;
        require_plain_account(a, MutavError::InvalidTreasuryAccount)?;
    }
    if matches!(installing, Installing::Both | Installing::Payments) {
        let a = p.ok_or(MutavError::InvalidPaymentsAccount)?;
        require_plain_account(a, MutavError::InvalidPaymentsAccount)?;
    }
    for a in t.iter().chain(p.iter()) {
        require!(
            *mutav_capital_wallet != a.owner,
            MutavError::InvalidParameter
        );
    }
    for a in t.iter().chain(p.iter()) {
        require!(*vault_authority != a.owner, MutavError::InvalidParameter);
    }
    require_not_operator_owned(t, p, operator)
}

/// `a` has no delegate, no close authority and is not frozen.
fn require_plain_account(a: &TokenAccount, err: MutavError) -> Result<()> {
    if a.delegate.is_some() || a.close_authority.is_some() || a.is_frozen() {
        return Err(error!(err));
    }
    Ok(())
}

/// Neither money account is owned by `operator` (ADR 0020). Also checked
/// when a new operator accepts its role. A closed account (`None`) is owned
/// by no one and passes.
pub(crate) fn require_not_operator_owned(
    treasury: Option<&TokenAccount>,
    payments: Option<&TokenAccount>,
    operator: &Pubkey,
) -> Result<()> {
    if *operator == Pubkey::default() {
        return Ok(());
    }
    if let Some(t) = treasury {
        require_keys_neq!(t.owner, *operator, MutavError::InvalidTreasuryAccount);
    }
    if let Some(p) = payments {
        require_keys_neq!(p.owner, *operator, MutavError::InvalidPaymentsAccount);
    }
    Ok(())
}

/// The vault authority PDA of `reserve_config`, from its stored bump.
pub(crate) fn vault_authority_key(config_key: &Pubkey, authority_bump: u8) -> Result<Pubkey> {
    Pubkey::create_program_address(
        &[AUTHORITY_SEED, config_key.as_ref(), &[authority_bump]],
        &crate::ID,
    )
    .map_err(|_| error!(MutavError::InvalidParameter))
}
