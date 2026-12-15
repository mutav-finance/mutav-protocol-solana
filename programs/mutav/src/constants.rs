//! PDA seeds, program constants and the `ConfigUpdated` field-id table.
//!
//! Seeds and field ids are append-only (spec §14.2): never renumber or reuse
//! one.

// ---------------------------------------------------------------------------
// PDA seeds (spec §3). Every per-reserve PDA includes the `ReserveConfig` key.
// ---------------------------------------------------------------------------

/// `ProtocolConfig`: `["protocol"]` (ADR 0033).
pub const PROTOCOL_SEED: &[u8] = b"protocol";
/// `ReserveConfig`: `["segment", reserve_index u32 LE]` (ADR 0033).
pub const SEGMENT_SEED: &[u8] = b"segment";
/// `Product`: `["product", product_id u16 LE, product_version u16 LE]`
/// (ADR 0035).
pub const PRODUCT_SEED: &[u8] = b"product";
/// `AgencyBook`: `["book", reserve_config, agency_key]` (ADR 0036). Not
/// `"agency_book"`: `"agency"` is retired.
pub const BOOK_SEED: &[u8] = b"book";
/// `ClaimFiling` of the layout pass: `["filing", reserve_config, agency_key,
/// agency_seq u32 LE, notice_ref_hash]` (ADR 0036). Not `"claim"`, which
/// prefixes the live `"claims"` (spec §14.7 item 9).
pub const FILING_SEED: &[u8] = b"filing";
/// `PendingAdjustment`: `["adjustment", guarantee]` (ADR 0036). Not
/// `"pending"`, which prefixes `"pending_deposits"` and
/// `"pending_redemptions"`.
pub const ADJUSTMENT_SEED: &[u8] = b"adjustment";
/// `VaultState`: `["state", config]`.
pub const STATE_SEED: &[u8] = b"state";
/// Vault authority (no data): `["authority", config]`. Owns every reserve
/// token account and is the share mint's mint and freeze authority.
pub const AUTHORITY_SEED: &[u8] = b"authority";
/// Share mint: `["share_mint", config]`.
pub const SHARE_MINT_SEED: &[u8] = b"share_mint";
/// Liquid reserve (BRS): `["reserve", config]`.
pub const RESERVE_SEED: &[u8] = b"reserve";
/// Escrowed deposit requests (BRS): `["pending_deposits", config]`.
pub const PENDING_DEPOSITS_SEED: &[u8] = b"pending_deposits";
/// Escrowed redeem requests (shares): `["pending_redemptions", config]`.
pub const PENDING_REDEMPTIONS_SEED: &[u8] = b"pending_redemptions";
/// Assets owed on fulfilled redemptions (BRS): `["claims", config]`.
pub const CLAIMS_SEED: &[u8] = b"claims";

/// `Guarantee`: `["guarantee", config, id]` (spec §3.5).
pub const GUARANTEE_SEED: &[u8] = b"guarantee";
// `"agency"` was the seed of `AgencyExposure`, retired with the per-agency
// cap before the freeze (ADR 0019). Never reuse it: see `RETIRED_SEEDS`.

/// `IncomeReceipt` of a guarantee fee: `["fee", config, invoice_ref_hash]`
/// (spec §3.14, ADR 0019).
pub const FEE_SEED: &[u8] = b"fee";
/// `IncomeReceipt` of an issuer statement: `["income", config,
/// income_ref_hash]` (spec §3.14, ADR 0017).
pub const INCOME_SEED: &[u8] = b"income";

// `"payout"` was the seed of `Payout`, merged into `ClaimFiling` before the
// freeze (ADR 0019). Never reuse it: see `RETIRED_SEEDS`.

/// The `unsolicited` token account (BRS): `["unsolicited", config]`
/// (ADR 0019, ADR 0024). Holds money sent to the reserve unasked until the
/// reserve admin books or returns it. Created by `initialize`; `skim`,
/// `classify_unsolicited`, `book_unsolicited` and `return_unsolicited` move
/// money in and out of it (layout pass 2.13).
pub const UNSOLICITED_SEED: &[u8] = b"unsolicited";
/// `IncomeReceipt` of a `book_unsolicited` booking: `["unasked", config,
/// ref_hash]` (audit #5 R5P-7). Its own namespace, so a booking can never
/// take an issuer statement's `["income", ..]` receipt address, nor the
/// reverse. Not `"unsolicited…"`: seeds stay prefix-free (spec §14.7).
pub const UNASKED_SEED: &[u8] = b"unasked";

/// `OperatorKey`: `["operator_key", key]` (audit #5 AV-P2-2). Marks a key
/// that has been some reserve's operator or proposed operator, for good.
pub const OPERATOR_KEY_SEED: &[u8] = b"operator_key";

/// The locked minimum shares' token account: `["locked_shares",
/// reserve_config]` (ADR 0038 d1). Its token authority is itself.
pub const LOCKED_SHARES_SEED: &[u8] = b"locked_shares";

/// `PendingConfigChange`: `["pending_config", target]` (ADR 0038 d7),
/// `target` the `ReserveConfig` or the `ProtocolConfig`.
pub const PENDING_CONFIG_SEED: &[u8] = b"pending_config";

/// The state account of an asset slot (ADR 0041). The external slot
/// (ADR 0043) is `["asset_state", reserve_config, "external"]`; a held slot
/// (ADR 0042, not built) is `["asset_state", reserve_config, mint]`.
pub const ASSET_STATE_SEED: &[u8] = b"asset_state";
/// Third seed of the external slot: 8 bytes, never a 32-byte mint key.
pub const EXTERNAL_SEED: &[u8] = b"external";

/// `DepositRequest`: `["deposit", reserve_config, seq]`, `seq` as `u64` LE (spec §3.8).
pub const DEPOSIT_SEED: &[u8] = b"deposit";
/// `RedeemRequest`: `["redeem", reserve_config, seq]`, `seq` as `u64` LE (spec §3.8).
pub const REDEEM_SEED: &[u8] = b"redeem";
// `"holder"` was the seed of `HolderState`, retired before the freeze
// (ADR 0019). Never reuse it: see `RETIRED_SEEDS`.

/// Seed prefixes reserved for later PDAs (spec §14.2). No pilot PDA may use
/// them: phase 2's instant exit, the per-adapter `AdapterState` at
/// `["adapter_state", config, adapter_program_id]` (ADR 0018), built with the
/// first adapter upgrade, and the claim notice (`["notice", guarantee,
/// notice_ref_hash]`), built with the claim-notice gate. ADR 0036 adds the
/// guarantee extension (`["extension", reserve_config, agency_key,
/// agency_seq, k]`), the compressed registry tree and the hot record.
/// ADR 0041 adds the token account and the pending deposits of a held asset
/// slot, each at `[prefix, reserve_config, mint]` (its state account,
/// `"asset_state"`, is live since ADR 0043). Never reserve a bare `"asset"`:
/// it prefixes all three.
pub const RESERVED_SEED_PREFIXES: [&[u8]; 10] = [
    b"exit_buffer",
    b"exit_limit",
    b"instant_exit",
    b"adapter_state",
    b"notice",
    b"extension",
    b"registry_tree",
    b"hot",
    b"asset_vault",
    b"asset_escrow",
];

/// Seeds of PDAs retired (ADR 0019; `"config"` by ADR 0033). No PDA may ever
/// use them again, so a stale client can never address a new account by
/// mistake.
pub const RETIRED_SEEDS: [&[u8]; 4] = [b"agency", b"payout", b"holder", b"config"];

// ---------------------------------------------------------------------------
// Program constants (spec §8, §14).
// ---------------------------------------------------------------------------

/// Layout version written by `init` and accepted by this binary (spec §14.2 R1b).
pub const PROGRAM_LAYOUT_VERSION: u8 = 1;

/// Most asset slots one reserve may enable beside its settlement asset: the
/// width of `ReserveConfig.adapter_bitmap` (ADR 0018, ADR 0019, ADR 0041).
pub const MAX_ADAPTERS: u8 = 8;

/// `ExternalSlot.kind` (ADR 0041 d4): `0` names no kind. `HELD = 1` and
/// `ADAPTER = 2` are not built.
pub const ASSET_KIND_EXTERNAL: u8 = 3;
/// `ExternalSlot.flags` bit 0: a change that can raise the value NAV counts is
/// pending (ADR 0043). Deposit fills are refused while it is set.
pub const EXTERNAL_RAISE_PENDING: u8 = 1 << 0;
/// `ExternalMoved.direction` (ADR 0043 d5).
pub const EXTERNAL_OUT: u8 = 1;
pub const EXTERNAL_BACK: u8 = 2;

/// `10_000` basis points = 100%.
pub const BPS_DENOMINATOR: u16 = 10_000;

/// Program maximum for `fee_take_bps` (30%).
pub const MAX_FEE_TAKE_BPS: u16 = 3_000;

/// Program minimum for `coverage_ratio_bps` (c ≥ 0.10; ADR 0016).
pub const MIN_COVERAGE_RATIO_BPS: u16 = 1_000;
/// Program maximum for `coverage_ratio_bps` (c ≤ 1.0; ADR 0022, ADR 0026).
pub const MAX_COVERAGE_RATIO_BPS: u16 = 10_000;

/// Reserve mint decimals: BRS has 6 (spec Conventions). `initialize` refuses
/// any other mint, so every cap keeps its meaning in R$.
pub const RESERVE_DECIMALS: u8 = 6;

/// Highest `caps.max_cover_adjust_bps` (ADR 0032): a typo guard above the
/// 2021 IGP-M peak (about 37%).
pub const MAX_COVER_ADJUST_BPS: u16 = 5_000;

/// How long after a cover adjustment's proposal (`cover_adjusted_at`) a claim
/// filing needs the protocol admin's exact approval before `pay_claim` pays
/// it, whatever its amount (ADR 0032, audit #3 NEW-R1-1). A finalize lands
/// before the product's `adjust_proposal_lifetime_secs`, which
/// `create_product` keeps at most this minus 30 days, so this runs at least
/// 30 days past any finalize (plan D15).
pub const COVER_ADJUST_CLAIM_COOLDOWN_SECS: i64 = 60 * 86_400;

/// The furthest ahead the protocol admin may date the cover adjustment cap
/// (`max_cover_adjust_until`, ADR 0032 decision C): an index older than this
/// must be posted again. Never lower it without first migrating
/// `max_cover_adjust_until`: `validate_config` checks the stored date on every
/// `set_config`, so a stored date beyond a lowered bound would refuse every
/// unrelated change until it fits (audit #3 L-R1-5).
pub const MAX_COVER_ADJUST_VALIDITY_SECS: i64 = 45 * 86_400;

/// Most `ReserveParam`s one `set_reserve_config` call may carry (ADR 0033):
/// 25 variants today, append-only.
pub const MAX_CONFIG_PARAMS: usize = 26;

/// How long a proposed role or admin key may be accepted, from the proposal
/// (ADR 0020): 72 hours. After that `accept_role` / `accept_admin` fail and the
/// admin proposes again.
pub const HANDOVER_WINDOW_SECS: i64 = 72 * 3_600;

/// Share mint decimals (spec Conventions).
pub const SHARE_DECIMALS: u8 = 6;

/// Exponent `k` of the share-conversion virtual offset `V = 10^k` (spec §4).
/// Decided 2026-10-06 (spec §12 Q20): `k = 0`, so one share is worth 1 BRS at
/// launch (both mints have 6 decimals). No seed deposit is minted at
/// `initialize`; ADR 0038 d1 locks `LOCKED_MIN_SHARES` instead.
pub const VIRTUAL_OFFSET_EXP: u32 = 0;
/// The virtual offset `V = 10^k` (spec §4).
pub const VIRTUAL_OFFSET: u64 = 10u64.pow(VIRTUAL_OFFSET_EXP);

/// Shares minted at `init_reserve` to `["locked_shares", reserve_config]`,
/// never moved, burned or redeemed, paid at par by the `init_reserve` payer
/// (ADR 0038 d1; 10 BRS, founder decision 2026-12-08). `shares_outstanding
/// >= LOCKED_MIN_SHARES` always; inflows are refused while it is equal.
pub const LOCKED_MIN_SHARES: u64 = 10_000_000;

/// Scale of `nav_per_share`, `nav_at_fulfil` and `nav_at_fill`: BRS base units per share base
/// unit, times `10^9`, so `NAV_SCALE` is NAV 1.0 (spec §8, decided 2026-10-06).
pub const NAV_SCALE: u64 = 1_000_000_000;

/// Length of the claim-payment window in days (ADR 0019): `pay_claim` sums
/// the payments of the last `CLAIM_WINDOW_DAYS` UTC days, one bucket per day.
/// A payment that takes the sum over `caps.max_claim_per_period` needs the
/// protocol admin's approval and waits the config delay (ADR 0039).
pub const CLAIM_WINDOW_DAYS: usize = 31;
/// Seconds per day of the claim window.
pub const SECONDS_PER_DAY: i64 = 86_400;

/// Most `RedeemRequest` accounts one `fulfil_redeems` call may fill (spec §8).
// TODO(plan: Task 10 — pin from a Mollusk benchmark of `fulfil_redeems`
// through a Squads vault transaction; skipped for the hackathon build).
// Conservative until then; `tests/tests/compute.rs` checks that a full batch
// of whole fills fits the default 200k CU in LiteSVM.
pub const MAX_FULFIL_BATCH: u8 = 8;

/// A redemption below `caps.min_request` (an exit of the balance, ADR 0029)
/// must still be worth at least `min_request / SUB_MINIMUM_EXIT_FLOOR_DIVISOR`
/// (at least 1 base unit): R$100 at the devnet R$1,000 minimum. A floor in
/// the manner of the SF vault's `MinRedemption` threshold; the value is
/// MUTAV's, the references are silent on it (ADR 0029).
pub const SUB_MINIMUM_EXIT_FLOOR_DIVISOR: u64 = 10;

/// Deepest allowlist Merkle proof accepted (2^32 leaves).
pub const MAX_ALLOWLIST_PROOF_LEN: usize = 32;

/// `feature_flags` bit 0: phase-2 instant exit (spec §14.3).
pub const INSTANT_EXIT: u64 = 1 << 0;
/// Feature bits this binary supports. The pilot supports none.
pub const SUPPORTED_FEATURES: u64 = 0;

// Statuses, legs and modes are `u8` constants, never Borsh enums (spec §14.2
// R2). A value this binary does not know fails closed with `UnsupportedVersion`.

/// `VaultState.mode` (spec §3.2, §6).
pub const MODE_NORMAL: u8 = 0;
pub const MODE_UNDER_COVERED: u8 = 1;

/// `Guarantee.status` (spec §3.5; ADR 0036 adds the lifecycle of ADR 0012).
pub const GUARANTEE_ACTIVE: u8 = 0;
pub const GUARANTEE_CLOSED: u8 = 1;
/// Liability end recorded, still in the future.
pub const GUARANTEE_ENDING: u8 = 2;
/// Liability ended; claims may be filed until the claims tail runs out.
pub const GUARANTEE_ENDED: u8 = 3;
/// Every leg paid in full.
pub const GUARANTEE_EXHAUSTED: u8 = 4;

/// `Guarantee.flags` (ADR 0036): the asset (keys) was returned.
pub const G_FLAG_RETURNED: u8 = 1 << 0;
/// `Guarantee.flags`: a `PendingAdjustment` exists for this guarantee.
pub const G_FLAG_PENDING_ADJ: u8 = 1 << 1;

/// Legs per guarantee (ADR 0035). Leg ids are `1..=MAX_LEGS`.
pub const MAX_LEGS: usize = 4;

// `u8` selectors taken as instruction arguments start at 1: a zero (an
// unset or defaulted field in a client) is never a meaningful choice and
// fails with `InvalidParameter`. Append-only.

/// `close_guarantee` reasons (ADR 0020), stored in `Guarantee.close_reason`
/// (`0` = closed before the reason was recorded, or still active).
/// `RELEASED`: no open claim (pilot: the guarantee is `ACTIVE`).
pub const CLOSE_RELEASED: u8 = 1;
/// `VOID`: the reversal of a registration: `ACTIVE`, nothing paid on either
/// leg, no open claim.
pub const CLOSE_VOID: u8 = 2;

/// Roles with a two-step handover (ADR 0020). `propose_role` /
/// `accept_role` take `ROLE_PAUSER` only; `cancel_pending` takes `ROLE_PAUSER`
/// or `ROLE_ADMIN`. The operator, one per reserve, has its own instructions
/// (`propose_operator`, ADR 0033); `ROLE_OPERATOR` names it in role events.
pub const ROLE_OPERATOR: u8 = 1;
pub const ROLE_PAUSER: u8 = 2;
pub const ROLE_ADMIN: u8 = 3;

/// `FulfilHaltRaised.source`: the instruction that measured the move.
/// `refresh` today; values 2 and 3 are reserved for the inline guard in the
/// fills (a later change), with no constant yet.
pub const HALT_SOURCE_REFRESH: u8 = 1;

/// Queues of `advance_queue_head` (spec §5.8).
pub const QUEUE_DEPOSIT: u8 = 1;
pub const QUEUE_REDEEM: u8 = 2;

/// `ClaimFiling.leg` (spec §3.6). Ids start at 1 so a zeroed field never
/// names a leg; 0 and any other value are `InvalidParameter`. The layout
/// pass makes leg ids generic, `1..=MAX_LEGS`; these two are the rental
/// product's meanings.
pub const LEG_DEFAULT: u8 = 1;
pub const LEG_EXIT: u8 = 2;

/// `ClaimFiling.status` (spec §3.6).
pub const CLAIM_FILED: u8 = 0;
pub const CLAIM_PAID: u8 = 1;
/// Released by the protocol admin's `withdraw_filing` (ADR 0038 d5): the
/// provision is gone, nothing was paid. Terminal; reclaimable.
pub const CLAIM_WITHDRAWN: u8 = 2;
/// Paid and settled by PIX (`settle_payout`). Terminal.
pub const CLAIM_SETTLED: u8 = 3;

/// `ClaimFiling.flags` (ADR 0036): paid on the protocol admin's approval.
pub const PAYOUT_ADMIN_PATH: u8 = 1 << 0;
/// Reserved: a payout that reimburses the backstop. Not written yet.
pub const PAYOUT_BACKSTOP_REIMBURSEMENT: u8 = 1 << 1;

/// `AgencyBookDrift.field` (ADR 0036 F-T2-3): which book total `pay_claim`
/// clamped at zero.
pub const BOOK_DRIFT_COVER: u8 = 1;
pub const BOOK_DRIFT_PROVISIONS: u8 = 2;

/// `Product.status` (ADR 0035).
pub const PRODUCT_DRAFT: u8 = 0;
pub const PRODUCT_ACTIVE: u8 = 1;
pub const PRODUCT_RETIRED: u8 = 2;
/// Product ids are `1..=MAX_PRODUCTS`, bit `id − 1` of
/// `ReserveConfig.product_mask` (ADR 0033, ADR 0035).
pub const MAX_PRODUCTS: u16 = 64;
/// `Product.kind`: the residential lease guarantee.
pub const PRODUCT_KIND_RESIDENTIAL_LEASE: u8 = 1;

/// Claim categories (ADR 0035), the bit index in a leg's `category_mask`.
/// Category 0 is never valid.
pub const CAT_UNPAID_OBLIGATION: u8 = 1;
pub const CAT_CHARGES: u8 = 2;
pub const CAT_DAMAGE: u8 = 3;
pub const CAT_LEGAL_COSTS: u8 = 4;
pub const CAT_EARLY_TERMINATION: u8 = 5;
pub const CAT_RECOVERY_COSTS: u8 = 6;
pub const CAT_OTHER: u8 = 7;
pub const KNOWN_CATEGORIES: u32 = 0b1111_1110;

/// `Product.category_rules` bits (ADR 0035).
pub const RULE_ACCRUAL_WITHIN_LIABILITY: u8 = 1 << 0;
pub const RULE_REQUIRES_RETURN: u8 = 1 << 1;
pub const KNOWN_RULES: u8 = 0b11;

/// `Product.end_reason_rules` bits (ADR 0036).
pub const END_RETURNS_ASSET: u8 = 1 << 0;
pub const END_BY_GUARANTOR_NOTICE: u8 = 1 << 1;
pub const END_DEFINED: u8 = 1 << 7;
pub const KNOWN_END_BITS: u8 = 0b1000_0011;

/// `Product.ref_schema` (ADR 0036 decision 15b): the leaf format of the
/// guarantees' `refs_root`. The program never reads leaves; it only refuses
/// a schema it does not know. Version 1 is frozen before the first mainnet
/// registration.
pub const REF_SCHEMA_V1: u8 = 1;

/// `amend_refs` reasons (ADR 0036 decision 15c).
pub const AMEND_ADDENDUM: u8 = 1;
pub const AMEND_CORRECTION: u8 = 2;
pub const AMEND_BENEFICIARY_CHANGE: u8 = 3;
pub const AMEND_OTHER: u8 = 4;

/// `ReserveConfig.status_flags` bit 0 (ADR 0033): set by `init_reserve`,
/// cleared by `promote_reserve`.
pub const RESERVE_SANDBOX: u8 = 1 << 0;
/// `ReserveConfig.disabled_ops` bit 2 (ADR 0036): stops the reclaim
/// instructions.
pub const DISABLED_OP_RECLAIM: u8 = 1 << 2;
/// `ReserveConfig.disabled_ops` bit 0 (audit #5 AV-P2-3): the per-reserve
/// deposit stop. `request_deposit` and `fulfil_deposits` refuse while set;
/// cancels still run. Setting it tightens (immediate); clearing waits the
/// config delay.
pub const DISABLED_OP_DEPOSITS: u8 = 1 << 0;
/// Every `disabled_ops` bit a config may set: deposits and reclaim. Bit 1
/// (`DISABLED_OP_REDEEMS`) is refused until a redemption stop is designed:
/// it would look like a stop and stop nothing (audit #5 AV-P2-3).
pub const KNOWN_DISABLED_OPS: u8 = DISABLED_OP_DEPOSITS | DISABLED_OP_RECLAIM;

/// Product timing bounds (ADR 0035, audit #3).
pub const MIN_COVER_ADJUST_DELAY_SECS: i64 = 24 * 3_600;
pub const MAX_CLAIMS_TAIL_SECS: i64 = 3 * 365 * 86_400;
pub const MAX_GUARANTOR_NOTICE_SECS: i64 = 365 * 86_400;
pub const MAX_PAYMENT_TERM_SECS: i64 = 365 * 86_400;

/// Reclaim bounds per reserve (ADR 0036): `close_delay_secs` is 0 (off) or
/// in `[max(MIN_CLOSE_DELAY_SECS, max_reinstate_age), MAX_CLOSE_DELAY_SECS]`.
pub const MIN_CLOSE_DELAY_SECS: i64 = 30 * 86_400;
pub const MAX_CLOSE_DELAY_SECS: i64 = 365 * 86_400;
pub const MIN_SETTLE_GRACE_SECS: i64 = 7 * 86_400;
pub const MAX_SETTLE_GRACE_SECS: i64 = 365 * 86_400;

/// Program floor of `ProtocolConfig.config_delay_secs` (ADR 0038 d7): a
/// loosening config change waits at least this long.
#[cfg(not(feature = "short-delays"))]
pub const MIN_CONFIG_DELAY_SECS: i64 = 24 * 3_600;
/// `config_delay_secs` written by `initialize_protocol` (ADR 0038 d7).
#[cfg(not(feature = "short-delays"))]
pub const DEFAULT_CONFIG_DELAY_SECS: i64 = 48 * 3_600;
/// Localnet/devnet test builds (`--features short-delays`): a loosening
/// waits 60 s, so a seeded localnet can loosen its caps. Never mainnet.
#[cfg(feature = "short-delays")]
pub const MIN_CONFIG_DELAY_SECS: i64 = 60;
#[cfg(feature = "short-delays")]
pub const DEFAULT_CONFIG_DELAY_SECS: i64 = 60;
/// Upper bound of `config_delay_secs`: a typo guard, so a mistaken value
/// cannot lock loosening changes out for months.
pub const MAX_CONFIG_DELAY_SECS: i64 = 30 * 86_400;
/// Most params one pending config change carries (ADR 0038 d7).
pub const MAX_PENDING_PARAMS: usize = 8;
/// `ReserveConfig.disabled_ops` bit 1: redemptions. Read by nothing, and
/// refused by `validate_reserve_config` (not in `KNOWN_DISABLED_OPS`).
pub const DISABLED_OP_REDEEMS: u8 = 1 << 1;

/// Destination delay with veto (ADR 0034 decision 7).
#[cfg(not(feature = "short-delays"))]
pub const DESTINATION_DELAY_SECS: i64 = 48 * 3_600;
/// Delay before a proposed admin may accept (ADR 0034 decision 7).
#[cfg(not(feature = "short-delays"))]
pub const ADMIN_HANDOVER_DELAY_SECS: i64 = 24 * 3_600;
/// Localnet/devnet test builds (`--features short-delays`): both wait 60 s,
/// so a devnet round and a local rehearsal can install the compliance
/// account and promote in minutes (founder, 2026-12-15). Never mainnet.
#[cfg(feature = "short-delays")]
pub const DESTINATION_DELAY_SECS: i64 = 60;
#[cfg(feature = "short-delays")]
pub const ADMIN_HANDOVER_DELAY_SECS: i64 = 60;

/// `propose_destination` kinds (ADR 0034 decision 7).
pub const DEST_PAYMENTS: u8 = 1;
pub const DEST_TREASURY: u8 = 2;
pub const DEST_RENT_COLLECTOR: u8 = 3;
/// MUTAV's compliance account on `ProtocolConfig`, where unsolicited money
/// is returned (audit #5 R5T-2, design B).
pub const DEST_COMPLIANCE: u8 = 4;
/// The custody account of the reserve's external slot (ADR 0043 d5), on
/// `ExternalSlot`: where `move_to_custody` sends the settlement asset.
pub const DEST_CUSTODY: u8 = 5;

/// Domain tags of the record hashes (ADR 0036 decision 9).
pub const AGENCY_KEY_TAG: &[u8] = b"mutav:agency_key:v1";
pub const GUARANTEE_HASH_TAG: &[u8] = b"mutav:guarantee:v1";
pub const FILING_HASH_TAG: &[u8] = b"mutav:filing:v1";
pub const CLOSED_HISTORY_TAG: &[u8] = b"mutav:closed-history:v1";
pub const EVENTS_HASH_TAG: &[u8] = b"mutav:events:v1";

/// `IncomeReceipt.kind` (ADR 0019).
pub const INCOME_KIND_ISSUER_STATEMENT: u8 = 0;
pub const INCOME_KIND_FEE: u8 = 1;
/// Unsolicited money booked by `book_unsolicited` (ADR 0024).
pub const INCOME_KIND_UNSOLICITED: u8 = 2;
/// A MUTAV backstop booked by `book_unsolicited` (ADR 0022, ADR 0024).
pub const INCOME_KIND_BACKSTOP: u8 = 3;

/// `skim(account)`: the reserve token account whose untracked surplus moves
/// to `unsolicited` (ADR 0024 §2).
pub const SKIM_RESERVE: u8 = 0;
pub const SKIM_PENDING_DEPOSITS: u8 = 1;
pub const SKIM_CLAIMS: u8 = 2;

/// `DepositRequest.status` (spec §3.8).
pub const DEPOSIT_PENDING: u8 = 0;
pub const DEPOSIT_FULFILLED: u8 = 1;
/// Removed from the queue by the admin (ADR 0030): the BRS stays in
/// `pending_deposits`, owed to the owner, who alone collects it with
/// `cancel_deposit`. Dead for the queue; never filled or claimed.
pub const DEPOSIT_CANCELLED: u8 = 2;

/// `RedeemRequest.status` (spec §3.8).
pub const REDEEM_PENDING: u8 = 0;
pub const REDEEM_FILLED: u8 = 1;
/// Removed from the queue by the admin (ADR 0030): the shares stay in
/// `pending_redemptions`, owed to the owner, who alone collects them with
/// `cancel_redeem`. Dead for the queue; never filled or claimed.
pub const REDEEM_CANCELLED: u8 = 2;

// ---------------------------------------------------------------------------
// Pinned account sizes, discriminator included (spec §14.2 R7). Asserted
// against `8 + INIT_SPACE` in `state/`.
// ---------------------------------------------------------------------------

// The layout pass (ADR 0033 to 0036; R9 as amended by ADR 0036).
pub const PROTOCOL_CONFIG_SIZE: usize = 624;
pub const RESERVE_CONFIG_SIZE: usize = 1_256;
pub const VAULT_STATE_SIZE: usize = 1_184;
pub const PRODUCT_SIZE: usize = 353;
pub const AGENCY_BOOK_SIZE: usize = 256;
pub const GUARANTEE_SIZE: usize = 192;
pub const CLAIM_FILING_SIZE: usize = 160;
pub const PENDING_ADJUSTMENT_SIZE: usize = 142;
pub const DEPOSIT_REQUEST_SIZE: usize = 187;
pub const REDEEM_REQUEST_SIZE: usize = 187;
pub const INCOME_RECEIPT_SIZE: usize = 143;
/// Transient (ADR 0038 d7): no `_reserved`.
pub const PENDING_CONFIG_SIZE: usize = 622;
/// `OperatorKey` (audit #5 AV-P2-2): 8 + 1 + 1 + 32 + 4 + 8 + 16.
pub const OPERATOR_KEY_SIZE: usize = 70;
/// `ExternalSlot` (ADR 0043): 227 used, 157 reserved (R9: never closed).
pub const EXTERNAL_SLOT_SIZE: usize = 384;

// ---------------------------------------------------------------------------
// `ConfigUpdated.field` ids (spec §9). Append-only. Top-level fields use
// 1..99 and `Caps` 100..199, so fields carved later from each `_reserved` get
// ids in their own range. `version`, `bump`, `authority_bump` and `_reserved`
// are bookkeeping, not configuration, and have no id. Retired ids are listed
// in `RETIRED_FIELD_IDS` and are never reused.
// ---------------------------------------------------------------------------

pub mod field {
    /// Changed by `accept_admin` (ADR 0020).
    pub const ADMIN: u16 = 1;
    pub const OPERATOR: u16 = 2;
    pub const PAUSER: u16 = 3;
    pub const RESERVE_MINT: u16 = 4;
    pub const RESERVE_TOKEN_PROGRAM: u16 = 5;
    pub const RESERVE_DECIMALS: u16 = 6;
    pub const SHARE_MINT: u16 = 7;
    pub const COVERAGE_RATIO_BPS: u16 = 8;
    pub const FEE_TAKE_BPS: u16 = 9;
    pub const PAYMENTS_ACCOUNT: u16 = 10;
    pub const TREASURY_ACCOUNT: u16 = 11;
    pub const INVESTOR_ALLOWLIST_ROOT: u16 = 12;
    pub const PAUSED: u16 = 14;
    pub const FEATURE_FLAGS: u16 = 15;
    pub const MUTAV_CAPITAL_WALLET: u16 = 16;
    // ADR 0019 carves, written by the role instructions (ADR 0020). The
    // pending keys' expiry times are bookkeeping of the handover, announced
    // by `RoleProposed`, and have no id.
    pub const PENDING_ADMIN: u16 = 18;
    pub const PENDING_OPERATOR: u16 = 19;
    pub const PENDING_PAUSER: u16 = 20;
    pub const GUARDIAN_0: u16 = 21;
    pub const GUARDIAN_1: u16 = 22;
    pub const GUARDIAN_2: u16 = 23;
    // Layout pass (ADR 0033, ADR 0034, ADR 0036).
    pub const MIN_COVERAGE_RATIO_BPS: u16 = 24;
    pub const MAX_COVER_ADJUST_BPS_CEILING: u16 = 25;
    pub const RENT_COLLECTOR: u16 = 26;
    pub const PENDING_RENT_COLLECTOR: u16 = 27;
    /// ADR 0038 d7.
    pub const CONFIG_DELAY_SECS: u16 = 28;
    /// Audit #5 R5T-2 (design B).
    pub const COMPLIANCE_ACCOUNT: u16 = 29;
    pub const PENDING_COMPLIANCE: u16 = 30;

    pub const CAPS_MAX_TVL: u16 = 100;
    pub const CAPS_MAX_COVER_PER_GUARANTEE: u16 = 101;
    pub const CAPS_MAX_CLAIM_PER_CALL: u16 = 103;
    pub const CAPS_MAX_CLAIM_PER_PERIOD: u16 = 104;
    pub const CAPS_MIN_REQUEST: u16 = 107;
    pub const CAPS_MAX_REQUEST: u16 = 108;
    // ADR 0019 carves in `Caps`, set by `set_config` (ADR 0026).
    pub const CAPS_STRESS_BUFFER: u16 = 110;
    pub const CAPS_MAX_QUEUE_WAIT_SECS: u16 = 111;
    pub const CAPS_MAX_REINSTATE_AGE: u16 = 112;
    /// ADR 0032 carve.
    pub const CAPS_MAX_COVER_ADJUST_BPS: u16 = 113;
    /// ADR 0032 decision C. A `ReserveConfig` field, not in `Caps`; the id
    /// follows 113 so the two cover-adjustment fields sit together.
    pub const MAX_COVER_ADJUST_UNTIL: u16 = 114;
    // `ReserveConfig` fields of the layout pass (ADR 0033 to 0036).
    pub const PRODUCT_MASK: u16 = 115;
    pub const RISK_BAND_MIN: u16 = 116;
    pub const RISK_BAND_MAX: u16 = 117;
    pub const CLOSE_DELAY_SECS: u16 = 118;
    pub const SETTLE_GRACE_SECS: u16 = 119;
    pub const DISABLED_OPS: u16 = 120;
    pub const STATUS_FLAGS: u16 = 121;
    pub const PENDING_PAYMENTS: u16 = 122;
    pub const PENDING_TREASURY: u16 = 123;
    /// ADR 0038 d2 and d5 carves in `Caps`.
    pub const CAPS_MAX_NEW_COVER_PER_PERIOD: u16 = 124;
    pub const CAPS_MAX_OPEN_PROVISIONS: u16 = 125;
    /// ADR 0041 carves: the settlement floor as its complement, and the
    /// maximum age of the cached slot totals.
    pub const MAX_HELD_BPS: u16 = 126;
    pub const MAX_VALUE_AGE_SECS: u16 = 127;
    /// ADR 0043: the custody destination of the external slot. Fields of
    /// `ExternalSlot`, so not rows of `CONFIG_FIELDS`.
    pub const CUSTODY_ACCOUNT: u16 = 128;
    pub const PENDING_CUSTODY: u16 = 129;

    /// `caps.max_nav_move_bps`. Keeps the id it had as
    /// `price.max_nav_move_bps` before the price parameters were retired
    /// (ADR 0019): same field, same meaning.
    pub const MAX_NAV_MOVE_BPS: u16 = 206;
}

/// `ConfigUpdated` field ids of fields retired before the freeze (ADR 0019).
/// No field may ever take one of them: 13 `payout_sla_secs`, 17
/// `income_take_bps`, 102 `caps.max_cover_per_agency`, 106
/// `caps.min_settlement_bps`, 105 `caps.claim_period_secs`, 109
/// `caps.min_fill_assets`, 200–205 the TESOURO
/// price parameters, 300–319 the phase-2 exit parameters.
pub const RETIRED_FIELD_IDS: &[u16] = &[
    13, 17, 102, 105, 106, 109, 200, 201, 202, 203, 204, 205, 300, 301, 302, 303, 304, 305, 306,
    307, 308, 309, 310, 311, 312, 313, 314, 315, 316, 317, 318, 319,
];

/// One row of the field-id table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigField {
    pub id: u16,
    pub name: &'static str,
    /// `false` for fields no instruction can change (fixed at `initialize`).
    pub mutable: bool,
}

const fn f(id: u16, name: &'static str) -> ConfigField {
    ConfigField {
        id,
        name,
        mutable: true,
    }
}

const fn fixed(id: u16, name: &'static str) -> ConfigField {
    ConfigField {
        id,
        name,
        mutable: false,
    }
}

/// Every `ProtocolConfig` and `ReserveConfig` field with a `ConfigUpdated` id. Tests walk this table
/// and assert each mutable field has an event path.
pub const CONFIG_FIELDS: &[ConfigField] = &[
    // `admin` is the Squads vault address; it changes only through the
    // two-step `propose_admin` / `accept_admin` (ADR 0020).
    f(field::ADMIN, "admin"),
    f(field::OPERATOR, "operator"),
    f(field::PAUSER, "pauser"),
    fixed(field::RESERVE_MINT, "reserve_mint"),
    fixed(field::RESERVE_TOKEN_PROGRAM, "reserve_token_program"),
    fixed(field::RESERVE_DECIMALS, "reserve_decimals"),
    fixed(field::SHARE_MINT, "share_mint"),
    f(field::COVERAGE_RATIO_BPS, "coverage_ratio_bps"),
    f(field::FEE_TAKE_BPS, "fee_take_bps"),
    f(field::PAYMENTS_ACCOUNT, "payments_account"),
    f(field::TREASURY_ACCOUNT, "treasury_account"),
    f(field::INVESTOR_ALLOWLIST_ROOT, "investor_allowlist_root"),
    f(field::PAUSED, "paused"),
    f(field::FEATURE_FLAGS, "feature_flags"),
    f(field::MUTAV_CAPITAL_WALLET, "mutav_capital_wallet"),
    f(field::CAPS_MAX_TVL, "caps.max_tvl"),
    f(
        field::CAPS_MAX_COVER_PER_GUARANTEE,
        "caps.max_cover_per_guarantee",
    ),
    f(field::CAPS_MAX_CLAIM_PER_CALL, "caps.max_claim_per_call"),
    f(
        field::CAPS_MAX_CLAIM_PER_PERIOD,
        "caps.max_claim_per_period",
    ),
    f(field::CAPS_MIN_REQUEST, "caps.min_request"),
    f(field::CAPS_MAX_REQUEST, "caps.max_request"),
    f(field::MAX_NAV_MOVE_BPS, "caps.max_nav_move_bps"),
    f(field::PENDING_ADMIN, "pending_admin"),
    f(field::PENDING_OPERATOR, "pending_operator"),
    f(field::PENDING_PAUSER, "pending_pauser"),
    f(field::GUARDIAN_0, "guardians[0]"),
    f(field::GUARDIAN_1, "guardians[1]"),
    f(field::GUARDIAN_2, "guardians[2]"),
    f(field::CAPS_STRESS_BUFFER, "caps.stress_buffer"),
    f(field::CAPS_MAX_QUEUE_WAIT_SECS, "caps.max_queue_wait_secs"),
    f(field::CAPS_MAX_REINSTATE_AGE, "caps.max_reinstate_age"),
    f(
        field::CAPS_MAX_COVER_ADJUST_BPS,
        "caps.max_cover_adjust_bps",
    ),
    f(field::MAX_COVER_ADJUST_UNTIL, "max_cover_adjust_until"),
    f(field::MIN_COVERAGE_RATIO_BPS, "min_coverage_ratio_bps"),
    f(
        field::MAX_COVER_ADJUST_BPS_CEILING,
        "max_cover_adjust_bps_ceiling",
    ),
    f(field::RENT_COLLECTOR, "rent_collector"),
    f(field::PENDING_RENT_COLLECTOR, "pending_rent_collector"),
    f(field::PRODUCT_MASK, "product_mask"),
    f(field::RISK_BAND_MIN, "risk_band_min"),
    f(field::RISK_BAND_MAX, "risk_band_max"),
    f(field::CLOSE_DELAY_SECS, "close_delay_secs"),
    f(field::SETTLE_GRACE_SECS, "settle_grace_secs"),
    f(field::DISABLED_OPS, "disabled_ops"),
    f(field::STATUS_FLAGS, "status_flags"),
    f(field::PENDING_PAYMENTS, "pending_payments_account"),
    f(field::PENDING_TREASURY, "pending_treasury_account"),
    f(field::CONFIG_DELAY_SECS, "config_delay_secs"),
    f(
        field::CAPS_MAX_NEW_COVER_PER_PERIOD,
        "caps.max_new_cover_per_period",
    ),
    f(field::CAPS_MAX_OPEN_PROVISIONS, "caps.max_open_provisions"),
    f(field::COMPLIANCE_ACCOUNT, "compliance_account"),
    f(field::PENDING_COMPLIANCE, "pending_compliance_account"),
    f(field::MAX_HELD_BPS, "max_held_bps"),
    f(field::MAX_VALUE_AGE_SECS, "max_value_age_secs"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_ids_are_unique() {
        for (i, a) in CONFIG_FIELDS.iter().enumerate() {
            for b in &CONFIG_FIELDS[i + 1..] {
                assert_ne!(a.id, b.id, "{} and {} share an id", a.name, b.name);
            }
        }
    }

    #[test]
    fn retired_field_ids_are_never_reused() {
        for f in CONFIG_FIELDS {
            assert!(
                !RETIRED_FIELD_IDS.contains(&f.id),
                "{} reuses a retired id",
                f.name
            );
        }
    }

    /// The seeds of the layout pass (ADR 0033 to 0036), every PDA of the new
    /// deploy. The pilot's `"claim"` is not listed: it prefixes `"claims"`,
    /// which is why `FILING_SEED` replaced it.
    const LIVE_SEEDS: [&[u8]; 24] = [
        PROTOCOL_SEED,
        SEGMENT_SEED,
        STATE_SEED,
        AUTHORITY_SEED,
        SHARE_MINT_SEED,
        RESERVE_SEED,
        PENDING_DEPOSITS_SEED,
        PENDING_REDEMPTIONS_SEED,
        CLAIMS_SEED,
        UNSOLICITED_SEED,
        DEPOSIT_SEED,
        REDEEM_SEED,
        FEE_SEED,
        INCOME_SEED,
        PRODUCT_SEED,
        BOOK_SEED,
        GUARANTEE_SEED,
        FILING_SEED,
        ADJUSTMENT_SEED,
        LOCKED_SHARES_SEED,
        PENDING_CONFIG_SEED,
        UNASKED_SEED,
        OPERATOR_KEY_SEED,
        ASSET_STATE_SEED,
    ];

    /// Spec §14.7 item 9: across every pair of live, reserved and retired
    /// seeds (live × live included), no seed equals or prefixes another, so
    /// two PDA kinds can never derive the same address from different args.
    #[test]
    fn seeds_are_prefix_free() {
        let all: Vec<&[u8]> = LIVE_SEEDS
            .iter()
            .chain(RESERVED_SEED_PREFIXES.iter())
            .chain(RETIRED_SEEDS.iter())
            .copied()
            .collect();
        assert_eq!(all.len(), 24 + 10 + 4);
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(
                    !a.starts_with(b) && !b.starts_with(a),
                    "{:?} and {:?} collide",
                    std::str::from_utf8(a),
                    std::str::from_utf8(b)
                );
            }
        }
    }

    /// The seed strings are part of the address of every account: pinned.
    #[test]
    fn seed_sets_are_pinned() {
        let s = |v: &[&[u8]]| -> Vec<String> {
            v.iter()
                .map(|x| String::from_utf8(x.to_vec()).unwrap())
                .collect()
        };
        assert_eq!(
            s(&LIVE_SEEDS),
            [
                "protocol",
                "segment",
                "state",
                "authority",
                "share_mint",
                "reserve",
                "pending_deposits",
                "pending_redemptions",
                "claims",
                "unsolicited",
                "deposit",
                "redeem",
                "fee",
                "income",
                "product",
                "book",
                "guarantee",
                "filing",
                "adjustment",
                "locked_shares",
                "pending_config",
                "unasked",
                "operator_key",
                "asset_state",
            ]
        );
        assert_eq!(
            s(&RESERVED_SEED_PREFIXES),
            [
                "exit_buffer",
                "exit_limit",
                "instant_exit",
                "adapter_state",
                "notice",
                "extension",
                "registry_tree",
                "hot",
                "asset_vault",
                "asset_escrow",
            ]
        );
        assert_eq!(s(&RETIRED_SEEDS), ["agency", "payout", "holder", "config"]);
    }

    /// The external slot's third seed can never be a held slot's mint key
    /// (32 bytes), so the two kinds never share an address under
    /// `"asset_state"` (ADR 0043 d1).
    #[test]
    fn the_external_seed_is_never_a_mint_key() {
        assert_eq!(EXTERNAL_SEED, b"external");
        assert_ne!(EXTERNAL_SEED.len(), 32);
        assert_ne!(ASSET_KIND_EXTERNAL, 0, "a zeroed byte names no kind");
    }

    /// A negative control for the prefix check: the legacy `"claim"` seed
    /// would collide with `"claims"` (the reason for `FILING_SEED`).
    #[test]
    fn the_legacy_claim_seed_would_collide() {
        assert!(CLAIMS_SEED.starts_with(b"claim"));
        assert!(PENDING_DEPOSITS_SEED.starts_with(b"pending"));
    }

    #[test]
    fn layout_pass_bounds_are_consistent() {
        // ADR 0035: the product's delay floor stays below the program's
        // cooldown, and the cooldown runs >= 30 days past any proposal
        // lifetime a product may set (D15).
        assert!(MIN_COVER_ADJUST_DELAY_SECS < COVER_ADJUST_CLAIM_COOLDOWN_SECS - 30 * 86_400);
        assert!(MIN_CLOSE_DELAY_SECS <= MAX_CLOSE_DELAY_SECS);
        assert!(MIN_SETTLE_GRACE_SECS <= MAX_SETTLE_GRACE_SECS);
        assert_eq!(KNOWN_CATEGORIES & 1, 0, "category 0 is never valid");
        assert_eq!(
            KNOWN_CATEGORIES,
            [
                CAT_UNPAID_OBLIGATION,
                CAT_CHARGES,
                CAT_DAMAGE,
                CAT_LEGAL_COSTS,
                CAT_EARLY_TERMINATION,
                CAT_RECOVERY_COSTS,
                CAT_OTHER
            ]
            .iter()
            .fold(0u32, |m, c| m | 1 << c)
        );
        assert_eq!(
            KNOWN_RULES,
            RULE_ACCRUAL_WITHIN_LIABILITY | RULE_REQUIRES_RETURN
        );
        assert_eq!(
            KNOWN_END_BITS,
            END_RETURNS_ASSET | END_BY_GUARANTOR_NOTICE | END_DEFINED
        );
        assert_eq!(MAX_PRODUCTS, 64, "one bit of a u64 product_mask each");
        assert!(MAX_CONFIG_PARAMS >= 25);
        assert!(MIN_CONFIG_DELAY_SECS <= DEFAULT_CONFIG_DELAY_SECS);
        assert!(DEFAULT_CONFIG_DELAY_SECS <= MAX_CONFIG_DELAY_SECS);
    }

    #[cfg(not(feature = "short-delays"))]
    #[test]
    fn config_delay_floor_is_24h_by_default() {
        assert_eq!(MIN_CONFIG_DELAY_SECS, 24 * 3_600);
        assert_eq!(DEFAULT_CONFIG_DELAY_SECS, 48 * 3_600);
    }

    #[cfg(feature = "short-delays")]
    #[test]
    fn short_delays_drops_the_config_delay_floor_to_60s() {
        assert_eq!(MIN_CONFIG_DELAY_SECS, 60);
        assert_eq!(DEFAULT_CONFIG_DELAY_SECS, 60);
    }

    #[cfg(not(feature = "short-delays"))]
    #[test]
    fn destination_and_admin_handover_delays_are_48h_and_24h_by_default() {
        assert_eq!(DESTINATION_DELAY_SECS, 48 * 3_600);
        assert_eq!(ADMIN_HANDOVER_DELAY_SECS, 24 * 3_600);
    }

    #[cfg(feature = "short-delays")]
    #[test]
    fn short_delays_drops_the_destination_and_admin_handover_delays_to_60s() {
        assert_eq!(DESTINATION_DELAY_SECS, 60);
        assert_eq!(ADMIN_HANDOVER_DELAY_SECS, 60);
    }

    /// #188: the string the tooling scans a binary for. A default build has
    /// no such item (CI greps its `.so`).
    #[cfg(feature = "short-delays")]
    #[test]
    fn short_delays_embeds_the_build_flavour_marker() {
        assert_eq!(
            crate::MUTAV_BUILD_FLAVOUR,
            "MUTAV_BUILD_FLAVOUR=short-delays\0"
        );
    }

    #[test]
    fn instant_exit_is_not_supported_in_the_pilot() {
        assert_eq!(SUPPORTED_FEATURES & INSTANT_EXIT, 0);
    }
}
