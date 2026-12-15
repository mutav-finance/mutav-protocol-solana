//! Investor capital, async (spec §5.5, §5.6; ADRs 0008, 0010). MUTAV's
//! capital wallet uses the same flow as every investor.
//!
//! Design reference: the async request lifecycle of `solana-foundation/vault`;
//! no code is copied (see docs/provenance.md). Design notes: Merkle allowlist, request-size limits, strict FIFO queues by
//! `seq` with a skip proof, admin fulfilment at the NAV at fulfil, gated by
//! pause, the NAV-move guard, `free_capital` and
//! `liquid_budget`; owner-only debits.

pub mod cancel_deposit;
pub mod cancel_redeem;
pub mod claim_assets;
pub mod claim_shares;
pub mod fulfil_deposits;
pub mod fulfil_redeems;
pub mod request_deposit;
pub mod request_redeem;

pub use cancel_deposit::*;
pub use cancel_redeem::*;
pub use claim_assets::*;
pub use claim_shares::*;
pub use fulfil_deposits::*;
pub use fulfil_redeems::*;
pub use request_deposit::*;
pub use request_redeem::*;

use anchor_lang::{prelude::*, Discriminator};
use anchor_spl::associated_token::{self, get_associated_token_address_with_program_id};

use crate::{
    allowlist,
    constants::{DEPOSIT_SEED, REDEEM_SEED},
    errors::MutavError,
    pricing::{guard_nav, nav_move_exceeds, published_nav},
    state::{ExternalSlot, ReserveConfig, VaultState},
};

/// The NAV per share range (`NAV_SCALE`) a fill may run at (ADR 0023).
/// `/admin` composes it at proposal time around the NAV it shows; a fill at
/// a NAV outside `[min, max]` refuses with `NavOutOfBounds`, so a proposal
/// that waits on the time lock never executes at a NAV the admin did not
/// agree to.
///
/// Fills (`fulfil_deposits`, `fulfil_redeems`) check the conversion NAV, the
/// price each fill converts at (`V = 1` on an empty reserve).
/// `clear_fulfil_halt` checks the published NAV (`nav_per_share`, floored at
/// 1, and 0 with no shares outstanding).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavBounds {
    pub min: u64,
    pub max: u64,
}

impl NavBounds {
    /// `min ≤ max`, else `InvalidParameter`.
    pub fn validate(&self) -> Result<()> {
        require!(self.min <= self.max, MutavError::InvalidParameter);
        Ok(())
    }

    /// `nav` is inside the bounds, else `NavOutOfBounds`.
    pub fn check(&self, nav: u64) -> Result<()> {
        require!(
            self.min <= nav && nav <= self.max,
            MutavError::NavOutOfBounds
        );
        Ok(())
    }
}

/// The fills' own NAV-move guard (ADR 0023): the rule `refresh` applies,
/// evaluated inline at the NAV the fill would use. Measured from the guard's
/// baseline (`state.nav_guard_baseline`, ADR 0038 d4) to the NAV now, net of
/// the NAV per share verified inflows added since it was anchored
/// (`state.inflow_nav`, ADR 0017). A move beyond `max_nav_move_bps` refuses
/// with `FulfilHalted`: no fill runs across a move the guard would halt,
/// even before a `refresh` records it. The refusal changes nothing; the next
/// `refresh` raises the halt.
pub(crate) fn require_nav_within_guard(
    state: &VaultState,
    net_assets: u64,
    max_nav_move_bps: u16,
) -> Result<()> {
    let published = published_nav(net_assets, state.shares_outstanding)?;
    let moved = guard_nav(published, state.inflow_nav);
    require!(
        !nav_move_exceeds(state.nav_guard_baseline, moved, max_nav_move_bps),
        MutavError::FulfilHalted
    );
    Ok(())
}

/// An underwater reserve ([`crate::coverage::is_underwater`]; ADR 0022,
/// ADR 0029): NAV per share below the smallest published unit while shares
/// are outstanding. A deposit would buy the holders' losses at a near-zero
/// price and a redemption would pay nothing, so both fills refuse with
/// `ReserveUnderwater` until NAV is restored (spec §6: interim recovery).
pub(crate) fn require_not_underwater(shares_outstanding: u64, net_assets: u64) -> Result<()> {
    require!(
        !crate::coverage::is_underwater(net_assets, shares_outstanding),
        MutavError::ReserveUnderwater
    );
    Ok(())
}

/// How an investor shows it may enter the reserve (spec §5.5).
///
/// **Append-only.** Borsh encodes the variant index, so a variant is never
/// removed or reordered; an attestation variant (`kyc_attester`, carved in
/// `ReserveConfig`) is added at the end when it is built.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub enum Eligibility {
    /// A proof that the owner is a leaf of `investor_allowlist_root`.
    Merkle { proof: Vec<[u8; 32]> },
}

/// `owner` is eligible (spec §5.5): on the investor allowlist.
pub(crate) fn require_eligible(
    reserve_config: &ReserveConfig,
    owner: &Pubkey,
    eligibility: &Eligibility,
) -> Result<()> {
    match eligibility {
        Eligibility::Merkle { proof } => require!(
            allowlist::verify(&reserve_config.investor_allowlist_root, owner, proof),
            MutavError::NotAllowlisted
        ),
    }
    Ok(())
}

/// The remaining accounts of a gate (`refresh`, `fulfil_deposits`,
/// `fulfil_redeems`): the first `reserve_config.adapter_count` are the state
/// accounts of the enabled asset slots, in bitmap order (ADR 0018, ADR 0027,
/// ADR 0041), the rest follow (request PDAs). With `adapter_count == 0`
/// every remaining account is passed through unchanged.
///
/// With one slot, the reserve's external slot (ADR 0043), that account is
/// read, checked and valued into the reserve's cached totals
/// ([`ExternalSlot::value_into`]), so the gate runs on a current value. A
/// missing or wrong account is `AssetSlotMismatch`. This binary knows no
/// other slot: a higher count fails closed (`FeatureNotSupported`).
pub(crate) fn split_adapter_accounts<'a, 'info>(
    reserve_config: &Account<ReserveConfig>,
    state: &mut VaultState,
    remaining: &'a [AccountInfo<'info>],
    now: i64,
) -> Result<(Option<Box<ExternalSlot>>, &'a [AccountInfo<'info>])> {
    match reserve_config.adapter_count {
        0 => Ok((None, remaining)),
        1 => {
            let (first, rest) = remaining
                .split_first()
                .ok_or(MutavError::AssetSlotMismatch)?;
            let slot = ExternalSlot::load(first, &reserve_config.key())?;
            slot.value_into(state, now);
            Ok((Some(slot), rest))
        }
        _ => err!(MutavError::FeatureNotSupported),
    }
}

/// `caps.min_request ≤ assets ≤ caps.max_request` (spec §5.5, §8).
pub(crate) fn require_request_size(reserve_config: &ReserveConfig, assets: u64) -> Result<()> {
    require!(
        assets >= reserve_config.caps.min_request,
        MutavError::RequestTooSmall
    );
    require!(
        assets <= reserve_config.caps.max_request,
        MutavError::RequestTooLarge
    );
    Ok(())
}

/// The owner's associated token account for `mint` under `token_program`:
/// the only destination of a refund, a share mint or a redemption payout
/// (ADR 0023).
pub fn owner_ata(owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    get_associated_token_address_with_program_id(owner, mint, token_program)
}

/// Creates `ata` (the owner's associated token account for `mint`) if it
/// does not exist, with `payer` paying the rent (ADR 0023). Idempotent: an
/// existing account is left as is. The address is checked by the caller's
/// account constraint and again by the associated token program.
pub(crate) fn create_owner_ata<'info>(
    payer: AccountInfo<'info>,
    ata: AccountInfo<'info>,
    owner: AccountInfo<'info>,
    mint: AccountInfo<'info>,
    system_program: AccountInfo<'info>,
    token_program: AccountInfo<'info>,
    associated_token_program: Pubkey,
) -> Result<()> {
    associated_token::create_idempotent(CpiContext::new(
        associated_token_program,
        associated_token::Create {
            payer,
            associated_token: ata,
            authority: owner,
            mint,
            system_program,
            token_program,
        },
    ))
}

/// `DepositRequest` PDA of `seq`.
pub fn deposit_request_address(reserve_config: &Pubkey, seq: u64) -> Pubkey {
    Pubkey::find_program_address(
        &[DEPOSIT_SEED, reserve_config.as_ref(), &seq.to_le_bytes()],
        &crate::ID,
    )
    .0
}

/// Re-anchors the NAV-move guard after a protocol-admin fill that ran inside
/// its `nav_bounds` (ADR 0038 d4): the baseline becomes the NAV after the
/// fill, which includes every inflow so far, so `inflow_nav` restarts at 0.
pub(crate) fn reanchor_guard(state: &mut VaultState, net_assets: u64) -> Result<()> {
    state.nav_guard_baseline = published_nav(net_assets, state.shares_outstanding)?;
    state.inflow_nav = 0;
    Ok(())
}

/// `RedeemRequest` PDA of `seq`.
pub fn redeem_request_address(reserve_config: &Pubkey, seq: u64) -> Pubkey {
    Pubkey::find_program_address(
        &[REDEEM_SEED, reserve_config.as_ref(), &seq.to_le_bytes()],
        &crate::ID,
    )
    .0
}

/// One queue slot, read from a remaining account at the PDA of its `seq`.
pub(crate) enum Slot<T> {
    /// Closed: `owner == system_program && data_is_empty()`. Lamports may be
    /// non-zero (anyone can send lamports to a closed address).
    Closed,
    Open(T),
}

/// Reads the queue slot at `expected` (spec §5.8 skip proof, first half): the
/// account must be the PDA of the seq, and either closed or a decodable
/// request of this program. Anything else is `QueueOrderViolation`.
pub(crate) fn load_slot<T: AccountDeserialize + Discriminator>(
    info: &AccountInfo,
    expected: &Pubkey,
) -> Result<Slot<T>> {
    require_keys_eq!(*info.key, *expected, MutavError::QueueOrderViolation);
    if *info.owner == anchor_lang::system_program::ID && info.data_is_empty() {
        return Ok(Slot::Closed);
    }
    require_keys_eq!(*info.owner, crate::ID, MutavError::QueueOrderViolation);
    let data = info.try_borrow_data()?;
    let t =
        T::try_deserialize(&mut &data[..]).map_err(|_| error!(MutavError::QueueOrderViolation))?;
    Ok(Slot::Open(t))
}

/// Writes `t` back over its account, in place (spec §14.2 R6: the decoded
/// padding is re-written unchanged).
pub(crate) fn store<T: AccountSerialize>(info: &AccountInfo, t: &T) -> Result<()> {
    require!(info.is_writable, MutavError::QueueOrderViolation);
    t.try_serialize(&mut &mut info.try_borrow_mut_data()?[..])
}
