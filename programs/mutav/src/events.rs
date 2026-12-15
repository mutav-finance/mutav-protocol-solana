//! Events (spec §9), emitted as `emit_cpi!`-format self-CPIs (`emit_event!`)
//! for the mutav-app indexer and the public transparency page. Most events carry `reserve` and `ts`.
//!
//! The event set is frozen for the pilot (spec §14.2): existing events never
//! change fields; new information goes in a new event.

use anchor_lang::{
    event::EVENT_IX_TAG_LE,
    prelude::*,
    solana_program::{
        instruction::{AccountMeta, Instruction},
        program::invoke_signed,
    },
    Discriminator,
};

use crate::constants::MAX_LEGS;
use crate::hashing::{FILING_RECORD_LEN, GUARANTEE_RECORD_LEN};
use crate::state::{Caps, ExternalBounds, ProtocolConfig, VaultState};

// ---------------------------------------------------------------------------
// `ConfigUpdated` value encoding
// ---------------------------------------------------------------------------

/// Encodes a config value into `ConfigUpdated.old` / `.new`: integers
/// little-endian in the first bytes and zero-padded; `Pubkey`s and hashes as is.
pub trait FieldBytes {
    fn field_bytes(&self) -> [u8; 32];
}

macro_rules! int_field_bytes {
    ($($t:ty),*) => {$(
        impl FieldBytes for $t {
            fn field_bytes(&self) -> [u8; 32] {
                let mut out = [0u8; 32];
                let le = self.to_le_bytes();
                out[..le.len()].copy_from_slice(&le);
                out
            }
        }
    )*};
}
int_field_bytes!(u8, u16, u32, u64, i64);

impl FieldBytes for bool {
    fn field_bytes(&self) -> [u8; 32] {
        (*self as u8).field_bytes()
    }
}

impl FieldBytes for Pubkey {
    fn field_bytes(&self) -> [u8; 32] {
        self.to_bytes()
    }
}

impl FieldBytes for [u8; 32] {
    fn field_bytes(&self) -> [u8; 32] {
        *self
    }
}

/// Collects `(field, old, new)` for every config field an instruction changes,
/// writing each field in place (spec §14.2 R6). The handler emits one
/// `ConfigUpdated` per entry.
#[derive(Default)]
pub struct ConfigChanges(pub Vec<(u16, [u8; 32], [u8; 32])>);

impl ConfigChanges {
    /// Writes `new` into `slot` and records the change if the value differs.
    pub fn set<T: FieldBytes + PartialEq + Copy>(&mut self, id: u16, slot: &mut T, new: T) {
        if *slot != new {
            self.0.push((id, slot.field_bytes(), new.field_bytes()));
            *slot = new;
        }
    }
}

// ---------------------------------------------------------------------------
// Emitting
// ---------------------------------------------------------------------------

/// Emits a reserve event through the event-authority self-CPI, in the exact
/// wire format of `emit_cpi!`: this program, one readonly signer account
/// (the event authority, signed by its seeds), data = event-ix tag ++
/// discriminator ++ Borsh body. Unlike `emit_cpi!`, the CPI is built once in
/// the shared, non-inlined `emit_event_ix` instead of at every call site.
///
/// The event takes the next `ctx.accounts.state.event_seq` and is folded
/// into `event_hash` (ADR 0036 decision 14). A struct literal gets
/// `event_seq: 0` added here; any other expression must set it (to 0).
macro_rules! emit_event {
    (@send $ctx:expr, $event:expr) => {{
        let event = $event;
        $crate::events::emit_logged(
            &$ctx.accounts.event_authority,
            &mut **$ctx.accounts.state,
            event,
        )?
    }};
    ($ctx:expr, $name:ident { $($body:tt)* }) => {
        emit_event!(@send $ctx, $name { event_seq: 0, $($body)* })
    };
    ($ctx:expr, $event:expr) => {
        emit_event!(@send $ctx, $event)
    };
}

/// `emit_event!` for a protocol-level event: it takes the next
/// `ctx.accounts.protocol.config_seq`.
macro_rules! emit_protocol_event {
    (@send $ctx:expr, $event:expr) => {{
        let event = $event;
        $crate::events::emit_logged(
            &$ctx.accounts.event_authority,
            &mut **$ctx.accounts.protocol,
            event,
        )?
    }};
    ($ctx:expr, $name:ident { $($body:tt)* }) => {
        emit_protocol_event!(@send $ctx, $name { config_seq: 0, $($body)* })
    };
    ($ctx:expr, $event:expr) => {
        emit_protocol_event!(@send $ctx, $event)
    };
}

/// The account that numbers an event (ADR 0036 decision 14a): `VaultState`
/// for reserve events (`event_seq`, hashed), `ProtocolConfig` for
/// protocol-level ones (`config_seq`, not hashed).
pub trait EventLog {
    /// `seq += 1`; returns the new value.
    fn next_seq(&mut self) -> u64;
    /// Folds the emitted bytes of event `seq` into the running hash.
    fn fold(&mut self, seq: u64, data: &[u8]);
    /// Appends this log's `ConfigUpdated` body to `out`.
    fn config_updated(
        out: &mut Vec<u8>,
        account: Pubkey,
        seq: u64,
        ts: i64,
        field: u16,
        old: [u8; 32],
        new: [u8; 32],
    ) -> Result<()>;
}

impl EventLog for VaultState {
    fn next_seq(&mut self) -> u64 {
        // Overflow checks are on; 2^64 events are out of reach.
        self.event_seq += 1;
        self.event_seq
    }

    fn fold(&mut self, seq: u64, data: &[u8]) {
        self.event_hash = crate::hashing::fold_event(&self.event_hash, seq, data);
    }

    fn config_updated(
        out: &mut Vec<u8>,
        reserve: Pubkey,
        event_seq: u64,
        ts: i64,
        field: u16,
        old: [u8; 32],
        new: [u8; 32],
    ) -> Result<()> {
        out.extend_from_slice(ConfigUpdated::DISCRIMINATOR);
        ConfigUpdated {
            reserve,
            event_seq,
            ts,
            field,
            old,
            new,
        }
        .serialize(out)?;
        Ok(())
    }
}

impl EventLog for ProtocolConfig {
    fn next_seq(&mut self) -> u64 {
        self.config_seq += 1;
        self.config_seq
    }

    fn fold(&mut self, _seq: u64, _data: &[u8]) {}

    fn config_updated(
        out: &mut Vec<u8>,
        protocol: Pubkey,
        config_seq: u64,
        ts: i64,
        field: u16,
        old: [u8; 32],
        new: [u8; 32],
    ) -> Result<()> {
        out.extend_from_slice(ProtocolConfigUpdated::DISCRIMINATOR);
        ProtocolConfigUpdated {
            protocol,
            config_seq,
            ts,
            field,
            old,
            new,
        }
        .serialize(out)?;
        Ok(())
    }
}

/// An event numbered by `Log` (ADR 0036 decision 14a).
pub trait Sequenced: AnchorSerialize + Discriminator {
    type Log: EventLog;
    fn set_seq(&mut self, seq: u64);
}

macro_rules! sequenced {
    ($log:ty, $field:ident: $($e:ty),* $(,)?) => {$(
        impl Sequenced for $e {
            type Log = $log;
            fn set_seq(&mut self, seq: u64) {
                self.$field = seq;
            }
        }
    )*};
}

/// Numbers `event` from `log`, folds its bytes and sends it.
#[inline(never)]
pub fn emit_logged<E: Sequenced>(
    event_authority: &AccountInfo,
    log: &mut E::Log,
    mut event: E,
) -> Result<()> {
    let seq = log.next_seq();
    event.set_seq(seq);
    let data = event_ix_data(&event)?;
    log.fold(seq, &data);
    emit_event_ix(event_authority, data)
}

/// The self-CPI data of `event`: event-ix tag ++ discriminator ++ Borsh body,
/// the bytes `emit_cpi!` sends (`EVENT_IX_TAG_LE` ++ `Event::data`). The
/// 256-byte capacity is `Event::data`'s, so no event reallocates.
pub fn event_ix_data<E: AnchorSerialize + Discriminator>(event: &E) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(256);
    data.extend_from_slice(EVENT_IX_TAG_LE);
    data.extend_from_slice(E::DISCRIMINATOR);
    event.serialize(&mut data)?;
    Ok(data)
}

/// Serializes `event` and sends it as one event self-CPI.
#[inline(never)]
pub fn emit_event<E: AnchorSerialize + Discriminator>(
    event_authority: &AccountInfo,
    event: &E,
) -> Result<()> {
    emit_event_ix(event_authority, event_ix_data(event)?)
}

/// Sends one event self-CPI with `data` from `event_ix_data`.
#[inline(never)]
pub fn emit_event_ix(event_authority: &AccountInfo, data: Vec<u8>) -> Result<()> {
    invoke_event(event_authority, &event_ix(event_authority, data))
}

fn event_ix(event_authority: &AccountInfo, data: Vec<u8>) -> Instruction {
    Instruction {
        program_id: crate::ID,
        accounts: vec![AccountMeta::new_readonly(*event_authority.key, true)],
        data,
    }
}

/// The program's only event `invoke_signed`: the event authority signs with
/// its seeds, as in `emit_cpi!`.
fn invoke_event(event_authority: &AccountInfo, ix: &Instruction) -> Result<()> {
    let signer_seeds: &[&[u8]] = &[b"__event_authority", &[crate::EVENT_AUTHORITY_AND_BUMP.1]];
    invoke_signed(ix, std::slice::from_ref(event_authority), &[signer_seeds])?;
    Ok(())
}

/// Emits one `ConfigUpdated` (`ProtocolConfigUpdated` when `log` is the
/// `ProtocolConfig`) per recorded change through the event authority
/// self-CPI, in the same wire format as `emit_event!`, numbered and folded
/// like any other event of `log`.
///
/// A fresh instruction per event would exhaust the heap (the program's bump
/// allocator never frees), so a `set_config` touching ~40 fields ran out of
/// the 32 KiB heap. This reuses one instruction buffer; each CPI then only
/// costs the runtime's copy of the ~110-byte instruction.
pub fn emit_config_changes<L: EventLog>(
    event_authority: &AccountInfo,
    log: &mut L,
    account: Pubkey,
    ts: i64,
    changes: &ConfigChanges,
) -> Result<()> {
    if changes.0.is_empty() {
        return Ok(());
    }
    let mut ix = event_ix(event_authority, Vec::with_capacity(128));
    for &(field, old, new) in &changes.0 {
        let seq = log.next_seq();
        ix.data.clear();
        ix.data.extend_from_slice(EVENT_IX_TAG_LE);
        L::config_updated(&mut ix.data, account, seq, ts, field, old, new)?;
        log.fold(seq, &ix.data);
        invoke_event(event_authority, &ix)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Admin and roles
// ---------------------------------------------------------------------------

#[event]
pub struct ProtocolInitialized {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub admin: Pubkey,
    pub pauser: Pubkey,
    pub fee_take_bps: u16,
    pub min_coverage_ratio_bps: u16,
    pub max_cover_adjust_bps_ceiling: u16,
    pub rent_collector: Pubkey,
}

/// The whole config of a new reserve (ADR 0033), in its sandbox.
#[event]
pub struct ReserveInitialized {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub reserve_index: u32,
    pub jurisdiction: [u8; 2],
    pub status_flags: u8,
    pub operator: Pubkey,
    pub reserve_mint: Pubkey,
    pub reserve_token_program: Pubkey,
    pub share_mint: Pubkey,
    pub coverage_ratio_bps: u16,
    pub payments_account: Pubkey,
    pub treasury_account: Pubkey,
    pub mutav_capital_wallet: Pubkey,
    pub caps: Caps,
    pub product_mask: u64,
    pub risk_band_min: u8,
    pub risk_band_max: u8,
    pub close_delay_secs: i64,
    pub settle_grace_secs: i64,
    /// Shares minted to `["locked_shares", reserve]` and BRS booked at par
    /// (ADR 0038 d1).
    pub locked_shares: u64,
}

/// `promote_reserve` cleared the sandbox (ADR 0033 §7).
#[event]
pub struct ReservePromoted {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
}

/// `create_product`: every rule of the new product, in `DRAFT`.
#[event]
pub struct ProductCreated {
    pub product: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub rules: crate::instructions::admin::CreateProductArgs,
}

/// `activate_product` (`status` = `PRODUCT_ACTIVE`) or `retire_product`
/// (`PRODUCT_RETIRED`).
#[event]
pub struct ProductStatusChanged {
    pub product: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub product_id: u16,
    pub product_version: u16,
    pub status: u8,
    pub by: Pubkey,
}

/// One per changed `ReserveConfig` field (`ProtocolConfigUpdated` for
/// `ProtocolConfig`). `field` ids: `constants::field`.
#[event]
pub struct ConfigUpdated {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub field: u16,
    pub old: [u8; 32],
    pub new: [u8; 32],
}

/// `ConfigUpdated` for a `ProtocolConfig` field.
#[event]
pub struct ProtocolConfigUpdated {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub field: u16,
    pub old: [u8; 32],
    pub new: [u8; 32],
}

/// A role or admin handover was proposed (ADR 0020). `role` is
/// `ROLE_OPERATOR`, `ROLE_PAUSER` or `ROLE_ADMIN`; `key` must accept before
/// `expires_at`.
#[event]
pub struct RoleProposed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub key: Pubkey,
    pub expires_at: i64,
}

/// `RoleProposed` for a protocol role (`ROLE_PAUSER`, `ROLE_ADMIN`). `key`
/// may accept from `ready_at` (`ts` for the pauser, `ts` + 24 h for the
/// admin, ADR 0034 decision 7) until `expires_at`.
#[event]
pub struct ProtocolRoleProposed {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub key: Pubkey,
    pub ready_at: i64,
    pub expires_at: i64,
}

/// The proposed key accepted its role: `old` is replaced by `new`.
#[event]
pub struct RoleAccepted {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub old: Pubkey,
    pub new: Pubkey,
}

/// `RoleAccepted` for a protocol role.
#[event]
pub struct ProtocolRoleAccepted {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub old: Pubkey,
    pub new: Pubkey,
}

/// The admin cleared a pending handover (`cancel_pending`).
#[event]
pub struct HandoverCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub key: Pubkey,
}

/// `HandoverCancelled` for a protocol role; `by` is the admin, or the
/// pauser or a guardian vetoing a pending admin.
#[event]
pub struct ProtocolHandoverCancelled {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub role: u8,
    pub key: Pubkey,
    pub by: Pubkey,
}

/// The admin set the pause-only guardian keys (ADR 0020). Default = empty
/// slot.
#[event]
pub struct GuardiansUpdated {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub guardians: [Pubkey; 3],
}

#[event]
pub struct OperatorRevoked {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

/// The admin removed the pauser in one step (ADR 0020).
#[event]
pub struct PauserRevoked {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

/// The admin proposed a new money destination of the reserve (ADR 0034
/// decision 7): `kind` `DEST_PAYMENTS` or `DEST_TREASURY`. Anyone may
/// activate it from `effective_at` until `expires_at`; the admin, the pauser
/// or a guardian may cancel it before.
#[event]
pub struct DestinationProposed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub key: Pubkey,
    pub effective_at: i64,
    /// `effective_at` + 72 h: activation after it is refused.
    pub expires_at: i64,
}

/// A proposed destination took effect: `old` is replaced by `new`.
#[event]
pub struct DestinationActivated {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub old: Pubkey,
    pub new: Pubkey,
}

/// `by` (the admin, the pauser or a guardian) cancelled the proposed `key`.
#[event]
pub struct DestinationCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub key: Pubkey,
    pub by: Pubkey,
}

/// `DestinationProposed` for a protocol destination (`DEST_RENT_COLLECTOR`).
#[event]
pub struct ProtocolDestinationProposed {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub key: Pubkey,
    pub effective_at: i64,
    /// `effective_at` + 72 h: activation after it is refused.
    pub expires_at: i64,
}

/// `DestinationActivated` for a protocol destination.
#[event]
pub struct ProtocolDestinationActivated {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub old: Pubkey,
    pub new: Pubkey,
}

/// `DestinationCancelled` for a protocol destination.
#[event]
pub struct ProtocolDestinationCancelled {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub kind: u8,
    pub key: Pubkey,
    pub by: Pubkey,
}

#[event]
pub struct AllowlistRootUpdated {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub root: [u8; 32],
}

#[event]
pub struct Paused {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

#[event]
pub struct Unpaused {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

// ---------------------------------------------------------------------------
// Guarantees, fees, claims and payouts
// ---------------------------------------------------------------------------

/// `open_agency_book` (ADR 0036): `books_opened` is the count after it.
#[event]
pub struct AgencyBookOpened {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub books_opened: u32,
}

/// `register_guarantee` (ADR 0036): maps the opaque `guarantee_id` to the
/// record's `(agency_key, agency_seq)`. `creation_index` is the reserve's
/// `guarantees_created` before this one (plan D24). `risk_band` is
/// event-only.
#[event]
pub struct GuaranteeRegistered {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub guarantee_id: [u8; 32],
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub creation_index: u64,
    pub product_id: u16,
    pub product_version: u16,
    pub risk_band: u8,
    pub refs_root: [u8; 32],
    pub covers: [u64; MAX_LEGS],
    /// Running totals after the registration.
    pub remaining_cover_total: u64,
    pub coverage_required: u64,
    pub active_guarantees: u32,
}

/// The full record after every guarantee mutation (ADR 0036): `record` is
/// the account data after the discriminator, `state_hash` its
/// `hashing::state_hash`, `mutation_seq` the reserve's counter after it,
/// `event_seq` its place in the reserve's event sequence.
#[event]
pub struct GuaranteeState {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub record: [u8; GUARANTEE_RECORD_LEN],
    pub state_hash: [u8; 32],
    pub mutation_seq: u64,
    /// The agency book's totals after the change (ADR 0036 decision 14c).
    pub remaining_cover_sum: u64,
    pub provisions_sum: u64,
    pub guarantee_count: u32,
}

/// `finalize_cover_adjustment` raised a guarantee's covers after the lease's
/// yearly rent adjustment (ADR 0032). `refs_root` is the new commitment.
#[event]
pub struct CoverAdjusted {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub old_refs_root: [u8; 32],
    pub refs_root: [u8; 32],
    pub old_covers: [u64; MAX_LEGS],
    pub covers: [u64; MAX_LEGS],
    /// Running totals after the adjustment.
    pub remaining_cover_total: u64,
    pub coverage_required: u64,
    /// The proposal time, which dates the window this step used (up to the
    /// product's proposal lifetime before `ts`), and the anniversary anchor
    /// after the step.
    pub cover_adjusted_at: i64,
    pub cover_anniversary_at: i64,
}

/// `adjust_cover` proposed new covers (ADR 0032 decision A). Nothing moves
/// until `finalize_cover_adjustment`, from `ready_at` on.
#[event]
pub struct CoverAdjustmentProposed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    /// The proposed new commitment.
    pub refs_root: [u8; 32],
    pub old_covers: [u64; MAX_LEGS],
    pub covers: [u64; MAX_LEGS],
    pub ready_at: i64,
}

/// A pending adjustment was dropped by `cancel_cover_adjustment` (`by` is
/// the operator, the pauser or a guardian; ADR 0032 decision A).
/// `refs_root` is the dropped proposal's.
#[event]
pub struct CoverAdjustmentCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub by: Pubkey,
    pub refs_root: [u8; 32],
}

/// `record_liability_end` (ADR 0036; plan §3.3): the guarantee's liability
/// end after it (only ever moved earlier), the end of its claims tail, and
/// whether the asset is back.
#[event]
pub struct LiabilityEnded {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub reason: u8,
    pub liability_end_ts: u32,
    pub claims_tail_until: i64,
    pub returned: bool,
    pub status: u8,
}

/// `amend_refs` (ADR 0036 decision 15c): the guarantee's documents changed
/// with no cover or money effect. `reason`: `AMEND_*`.
#[event]
pub struct RefsAmended {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub old_refs_root: [u8; 32],
    pub new_refs_root: [u8; 32],
    pub reason: u8,
}

/// `reason`: `CLOSE_RELEASED` or `CLOSE_VOID` (ADR 0020); `from_status` the
/// status it was closed from (ADR 0012).
#[event]
pub struct GuaranteeClosed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub reason: u8,
    pub from_status: u8,
    pub released_cover: u64,
    /// Running totals after the close.
    pub remaining_cover_total: u64,
    pub coverage_required: u64,
    pub active_guarantees: u32,
}

#[event]
pub struct FeesContributed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub invoice_ref_hash: [u8; 32],
    pub gross: u64,
    pub take: u64,
    pub net: u64,
    /// Running totals after the contribution.
    pub fees_in_total: u64,
    pub fee_take_total: u64,
    pub brs_balance: u64,
}

/// Issuer income swept from the income inbox into the reserve (ADR 0017).
/// `inbox_after` is what stays in the inbox, untracked and outside NAV.
#[event]
pub struct IncomeSwept {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub income_ref_hash: [u8; 32],
    pub period: u32,
    pub amount: u64,
    pub inbox_after: u64,
    /// Running totals after the sweep.
    pub income_total: u64,
    pub brs_balance: u64,
}

/// `file_claim` (plan §3.4). `request_complete_ts` and `debt_calc_hash` are
/// event only.
#[event]
pub struct ClaimFiled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub leg: u8,
    pub category: u8,
    pub amount: u64,
    pub notice_ref_hash: [u8; 32],
    pub accrued_until_ts: u32,
    pub request_complete_ts: u32,
    pub debt_calc_hash: [u8; 32],
    /// `VaultState.provisions` and the cached `coverage_required` after the
    /// filing.
    pub provisions_after: u64,
    pub coverage_required_after: u64,
}

#[event]
pub struct ClaimPaid {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub leg: u8,
    pub amount: u64,
    pub notice_ref_hash: [u8; 32],
    pub payments_account: Pubkey,
    /// After the payment: provisions, the cached `coverage_required`, the
    /// claim payments of the 31-day window (this one included), the tracked
    /// BRS in `reserve`, and lifetime claim payments.
    pub provisions_after: u64,
    pub coverage_required_after: u64,
    pub window_paid: u64,
    pub brs_balance_after: u64,
    pub claims_paid_total: u64,
}

/// `pay_claim` clamped a book total at zero instead of failing (ADR 0036
/// F-T2-3 option (a)): the book had drifted below `state`. `field`:
/// `BOOK_DRIFT_COVER` (`remaining_cover_sum`) or `BOOK_DRIFT_PROVISIONS`
/// (`provisions_sum`); `book_before` is the value before, `delta` the
/// amount the payment subtracted. The governance watch alerts on it.
#[event]
pub struct AgencyBookDrift {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub field: u8,
    pub book_before: u64,
    pub delta: u64,
    pub mutation_seq: u64,
}

/// `settle_payout`: the off-chain settlement of a paid claim, committed.
#[event]
pub struct PayoutSettled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub notice_ref_hash: [u8; 32],
    pub settlement_hash: [u8; 32],
}

/// `record_late_settlement`: a settlement recorded after its filing was
/// closed (plan §3.4). Event only.
#[event]
pub struct LateSettlementRecorded {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub notice_ref_hash: [u8; 32],
    pub settlement_hash: [u8; 32],
}

/// `close_claim_filing` (ADR 0036 §6): the filing's final record (its data
/// after the discriminator), its `hashing::filing_hash`, and the reserve's
/// closed-history root and count after folding it in.
#[event]
pub struct ClaimFilingFinalized {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub notice_ref_hash: [u8; 32],
    pub record: [u8; FILING_RECORD_LEN],
    pub final_state_hash: [u8; 32],
    pub closed_history_root: [u8; 32],
    pub closed_history_count: u64,
}

/// `close_guarantee_account` (ADR 0036 §6, decision 14d): the guarantee's
/// final record, its `hashing::state_hash`, and the reserve's
/// closed-history root and count after folding it in.
#[event]
pub struct GuaranteeFinalized {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub record: [u8; GUARANTEE_RECORD_LEN],
    pub final_state_hash: [u8; 32],
    pub closed_history_root: [u8; 32],
    pub closed_history_count: u64,
}

/// `withdraw_excess_rent`: `amount` lamports above the rent-exempt minimum
/// of `account` moved to the rent collector.
#[event]
pub struct RentWithdrawn {
    pub account: Pubkey,
    pub amount: u64,
}

// ---------------------------------------------------------------------------
// Capital (async deposits and redemptions)
// ---------------------------------------------------------------------------

#[event]
pub struct DepositRequested {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
    /// The owner's price limit: the fewest shares a fill may mint.
    pub min_shares_out: u64,
}

/// `by` is the signer: the owner, or the admin (ADR 0023).
#[event]
pub struct DepositCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
    pub by: Pubkey,
}

#[event]
pub struct SharesClaimed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares: u64,
}

#[event]
pub struct DepositsFulfilled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub from_seq: u64,
    pub to_seq: u64,
    pub assets: u64,
    pub shares: u64,
    pub nav: u64,
    /// Lifetime counters after the batch.
    pub deposited_assets_total: u64,
    pub minted_shares_total: u64,
}

/// One per deposit fill, with the totals after it.
#[event]
pub struct DepositFilled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
    pub shares: u64,
    pub nav: u64,
    pub shares_outstanding_after: u64,
    pub net_assets_after: u64,
}

#[event]
pub struct RedeemRequested {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares: u64,
    /// The owner's price limit: the least BRS a fill may pay out.
    pub min_assets_out: u64,
}

/// One per fill.
#[event]
pub struct RedeemFilled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares: u64,
    pub assets: u64,
    pub nav: u64,
}

/// One per `fulfil_redeems` batch.
#[event]
pub struct RedeemsFulfilled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub from_seq: u64,
    pub to_seq: u64,
    pub shares: u64,
    pub assets: u64,
    pub nav: u64,
    pub idle_free_capital: u64,
    /// Lifetime counters after the batch.
    pub redeemed_shares_total: u64,
    pub redeemed_assets_total: u64,
}

#[event]
pub struct RedeemCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares_returned: u64,
    /// The signer: the owner, or the admin removing the request (ADR 0023).
    pub by: Pubkey,
}

#[event]
pub struct AssetsClaimed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
}

#[event]
pub struct QueueHeadsAdvanced {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub redeem_head: u64,
    pub deposit_head: u64,
}

// ---------------------------------------------------------------------------
// Reserve allocation, refresh and mode
// ---------------------------------------------------------------------------

#[event]
pub struct StateRefreshed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub stable_assets: u64,
    pub coverage_required: u64,
    pub surplus: u64,
    pub provisions: u64,
    pub nav_per_share: u64,
    pub mode: u8,
    /// The NAV-move guard's inputs (spec §7): the previous published NAV,
    /// the NAV per share verified inflows added since, and the NAV the guard
    /// compared (net of those inflows).
    pub prev_nav_per_share: u64,
    pub inflow_nav: u64,
    pub guard_nav: u64,
    pub shares_outstanding: u64,
    pub net_assets: u64,
    pub fulfil_halted: bool,
}

/// `fulfil_halted` went from clear to set: NAV per share moved beyond
/// `max_nav_move_bps` (spec §7). `source` names the instruction that
/// measured it (`HALT_SOURCE_*`).
#[event]
pub struct FulfilHaltRaised {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub prev_nav_per_share: u64,
    pub guard_nav: u64,
    pub inflow_nav: u64,
    pub max_nav_move_bps: u16,
    pub source: u8,
}

#[event]
pub struct ModeChanged {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub from: u8,
    pub to: u8,
    pub deficit: u64,
}

#[event]
pub struct ReserveFrozenDetected {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub token_account: Pubkey,
}

/// The admin cleared `fulfil_halted`; `nav_per_share` is the new baseline of
/// the NAV-move guard (ADR 0015).
#[event]
pub struct FulfilHaltCleared {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub nav_per_share: u64,
}

/// The admin removed a pending deposit from the queue (ADR 0030). Nothing
/// moved: the BRS stays in `pending_deposits`, owed to the owner, who
/// collects it with `cancel_deposit` (`DepositCancelled`).
#[event]
pub struct DepositParked {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub assets: u64,
    pub by: Pubkey,
}

/// The admin removed a pending redemption from the queue (ADR 0030).
/// Nothing moved: the shares stay in `pending_redemptions`, owed to the
/// owner, who collects them with `cancel_redeem` (`RedeemCancelled`).
#[event]
pub struct RedeemParked {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub owner: Pubkey,
    pub seq: u64,
    pub shares: u64,
    pub by: Pubkey,
}

/// The reserve admin approved `amount` for one filed claim (`approve_claim`,
/// ADR 0021): above `max_claim_per_call`, `pay_claim` pays the filing only at
/// this amount, at this `revision`. `previous_amount` is the approval it replaces (`0` = none);
/// `max_claim_per_call` is the cap at approval time.
#[event]
pub struct ClaimApproved {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub leg: u8,
    pub notice_ref_hash: [u8; 32],
    pub amount: u64,
    /// `ClaimFiling.revision` the approval is bound to.
    pub revision: u16,
    pub previous_amount: u64,
    pub max_claim_per_call: u64,
}

/// `veto_approval`: the pauser or a guardian cleared the approval of this
/// `amount`, written at `approved_at` (ADR 0039). The filing stays filed.
#[event]
pub struct ClaimApprovalVetoed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub leg: u8,
    pub notice_ref_hash: [u8; 32],
    pub amount: u64,
    pub approved_at: u32,
    /// The pauser or the guardian.
    pub by: Pubkey,
}

// ---------------------------------------------------------------------------
// ADR 0038 (layout pass step 2.12)
// ---------------------------------------------------------------------------

/// `withdraw_filing` released a filing's provision exactly (d5).
#[event]
pub struct ClaimWithdrawn {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub leg: u8,
    pub notice_ref_hash: [u8; 32],
    pub amount: u64,
    pub revision: u16,
    /// The protocol admin.
    pub by: Pubkey,
    pub provisions_after: u64,
}

/// An agency's exposure limit changed (d3).
#[event]
pub struct AgencyExposureLimitSet {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub agency_key: [u8; 16],
    pub old_limit: u64,
    pub new_limit: u64,
}

/// A loosening change of a reserve's config was proposed (d7), with its
/// full params, so the guardians can read what they may veto.
#[event]
pub struct ConfigChangeProposed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub ready_at: i64,
    pub expires_at: i64,
    pub params: Vec<crate::state::PendingParam>,
}

#[event]
pub struct ConfigChangeActivated {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
}

#[event]
pub struct ConfigChangeCancelled {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

/// `ConfigChangeProposed` for the `ProtocolConfig`.
#[event]
pub struct ProtocolConfigChangeProposed {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub ready_at: i64,
    pub expires_at: i64,
    pub params: Vec<crate::state::PendingParam>,
}

#[event]
pub struct ProtocolConfigChangeActivated {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
}

#[event]
pub struct ProtocolConfigChangeCancelled {
    pub protocol: Pubkey,
    pub config_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
}

/// `skim(account)` (ADR 0024 §2): the untracked surplus of `source`
/// (`reserve`, `pending_deposits` or `claims`) moved to `unsolicited`.
#[event]
pub struct UnsolicitedSkimmed {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    /// `SKIM_RESERVE`, `SKIM_PENDING_DEPOSITS` or `SKIM_CLAIMS`.
    pub account: u8,
    pub source: Pubkey,
    pub amount: u64,
    pub unsolicited_after: u64,
}

/// `classify_unsolicited` (ADR 0024 §3): BRS from the income inbox to
/// `unsolicited`.
#[event]
pub struct UnsolicitedClassified {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub amount: u64,
    pub inbox_after: u64,
    pub unsolicited_after: u64,
}

/// `book_unsolicited` (ADR 0024 §3): BRS from `unsolicited` into `reserve`,
/// no shares minted, no take.
#[event]
pub struct UnsolicitedBooked {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub ref_hash: [u8; 32],
    /// `INCOME_KIND_UNSOLICITED` or `INCOME_KIND_BACKSTOP`.
    pub kind: u8,
    pub amount: u64,
    /// Running totals after the booking.
    pub unsolicited_total: u64,
    pub backstop_total: u64,
    pub brs_balance: u64,
}

/// `return_unsolicited` (ADR 0024 §3). `mint` is the default key for a
/// `Lamports` return; `destination` is the default key when surplus shares
/// were burned.
#[event]
pub struct UnsolicitedReturned {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    /// `UnsolicitedSource` as `u8`: 0 `Unsolicited`, 1
    /// `PendingRedemptionsSurplus`, 2 `Foreign`, 3 `Lamports`.
    pub source: u8,
    pub from: Pubkey,
    pub mint: Pubkey,
    pub amount: u64,
    pub destination: Pubkey,
    pub ref_hash: [u8; 32],
    /// `VaultState.burned_surplus_shares_total` after the instruction
    /// (audit #5 R5P-4): moves only on a burn.
    pub burned_surplus_shares_total: u64,
}

// ---------------------------------------------------------------------------
// The external holdings slot (ADR 0043)
// ---------------------------------------------------------------------------

/// `add_external_slot`: the reserve has its external slot, inert (every
/// bound 0, value 0).
#[event]
pub struct ExternalSlotAdded {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    /// The slot account.
    pub slot: Pubkey,
    /// Its number, `1..=8`: bit `slot_index − 1` of the bitmap.
    pub slot_index: u8,
}

/// The slot's bounds changed (ADR 0043 d3): tightened at once by
/// `set_external_bounds`, or loosened by an activated config change.
#[event]
pub struct ExternalBoundsSet {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub old: ExternalBounds,
    pub new: ExternalBounds,
}

/// The slot's emergency markdown changed (ADR 0041 d9): raised at once by
/// `mark_down_external` (`by` the signer), or lowered by an activated
/// config change (`by` the protocol admin, who proposed it).
#[event]
pub struct ExternalMarkdownSet {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub by: Pubkey,
    pub old_bps: u16,
    pub new_bps: u16,
}

/// The posted value changed on an attestation (ADR 0043 d2): lowered at
/// once by `post_external_value` (equal when it only confirms the value),
/// or raised by an activated config change. `attestation_hash` is the hash
/// of the attestation document the post is based on.
#[event]
pub struct ExternalValuePosted {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub value_before: u64,
    pub value_after: u64,
    pub attestation_hash: [u8; 32],
}

/// The settlement asset moved to custody (`direction` `EXTERNAL_OUT`,
/// `move_to_custody`) or back (`EXTERNAL_BACK`, `return_from_custody`),
/// booked at the amount the program moved or measured (ADR 0043 d5).
#[event]
pub struct ExternalMoved {
    pub reserve: Pubkey,
    pub event_seq: u64,
    pub ts: i64,
    pub direction: u8,
    pub custody_account: Pubkey,
    pub amount: u64,
    /// The slot's booked value before and after. A return floors it at 0.
    pub value_before: u64,
    pub value_after: u64,
    pub brs_balance_after: u64,
}

sequenced!(
    VaultState,
    event_seq:
    ReserveInitialized,
    ReservePromoted,
    ConfigUpdated,
    RoleProposed,
    RoleAccepted,
    HandoverCancelled,
    OperatorRevoked,
    DestinationProposed,
    DestinationActivated,
    DestinationCancelled,
    AllowlistRootUpdated,
    AgencyBookOpened,
    GuaranteeRegistered,
    GuaranteeState,
    CoverAdjusted,
    CoverAdjustmentProposed,
    CoverAdjustmentCancelled,
    LiabilityEnded,
    RefsAmended,
    GuaranteeClosed,
    FeesContributed,
    IncomeSwept,
    ClaimFiled,
    ClaimPaid,
    AgencyBookDrift,
    PayoutSettled,
    LateSettlementRecorded,
    ClaimFilingFinalized,
    GuaranteeFinalized,
    DepositRequested,
    DepositCancelled,
    SharesClaimed,
    DepositsFulfilled,
    DepositFilled,
    RedeemRequested,
    RedeemFilled,
    RedeemsFulfilled,
    RedeemCancelled,
    AssetsClaimed,
    QueueHeadsAdvanced,
    StateRefreshed,
    FulfilHaltRaised,
    ModeChanged,
    ReserveFrozenDetected,
    FulfilHaltCleared,
    DepositParked,
    RedeemParked,
    ClaimApproved,
    ClaimApprovalVetoed,
    ClaimWithdrawn,
    AgencyExposureLimitSet,
    ConfigChangeProposed,
    ConfigChangeActivated,
    ConfigChangeCancelled,
    UnsolicitedSkimmed,
    UnsolicitedClassified,
    UnsolicitedBooked,
    UnsolicitedReturned,
    ExternalSlotAdded,
    ExternalBoundsSet,
    ExternalMarkdownSet,
    ExternalValuePosted,
    ExternalMoved,
);
sequenced!(
    ProtocolConfig,
    config_seq:
    ProtocolInitialized,
    ProductCreated,
    ProductStatusChanged,
    ProtocolConfigUpdated,
    ProtocolRoleProposed,
    ProtocolRoleAccepted,
    ProtocolHandoverCancelled,
    GuardiansUpdated,
    PauserRevoked,
    Paused,
    Unpaused,
    ProtocolDestinationProposed,
    ProtocolDestinationActivated,
    ProtocolDestinationCancelled,
    ProtocolConfigChangeProposed,
    ProtocolConfigChangeActivated,
    ProtocolConfigChangeCancelled,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_encode_little_endian_zero_padded() {
        let b = 0x0102u16.field_bytes();
        assert_eq!(&b[..3], &[0x02, 0x01, 0x00]);
        assert!(b[2..].iter().all(|&x| x == 0));
        let b = (-1i64).field_bytes();
        assert_eq!(&b[..8], &[0xff; 8]);
        assert!(b[8..].iter().all(|&x| x == 0));
        assert_eq!(true.field_bytes()[0], 1);
    }

    #[test]
    fn changes_record_only_real_changes() {
        let mut ch = ConfigChanges::default();
        let mut v = 5u64;
        ch.set(1, &mut v, 5);
        assert!(ch.0.is_empty());
        ch.set(1, &mut v, 7);
        assert_eq!(v, 7);
        assert_eq!(ch.0, vec![(1, 5u64.field_bytes(), 7u64.field_bytes())]);
    }
}
