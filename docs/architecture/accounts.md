# Accounts

This page lists every account the MUTAV reserve program owns or uses: its seeds, its size, who creates it and who closes it, and what it holds. It is for integrators, indexers and auditors. It is the one place these facts are kept; other pages link here.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: 14 account types, sizes from [`constants.rs`](../../programs/mutav/src/constants.rs), fields from [`state/`](../../programs/mutav/src/state/), creators and closers from the instruction handlers.

A *PDA* (program-derived address) is an address computed from fixed seeds, so anyone can derive it. Sizes include the 8-byte Anchor discriminator. The rules that keep layouts stable across upgrades (version byte, reserved bytes, append-only values) are in [specification section 14.2](../spec.md#142-padding-and-version) and are not repeated here.

## Program accounts

| Account | Seeds | Size (bytes) | Reserved bytes | Created by | Closed by |
|---|---|---:|---:|---|---|
| `ProtocolConfig` | `["protocol"]` | 624 | 177 | `initialize_protocol` | Never |
| `ReserveConfig` | `["segment", reserve_index]` (`u32` little-endian) | 1,256 | 490, plus 14 in `caps` | `init_reserve` | Never |
| `VaultState` | `["state", reserve_config]` | 1,184 | 372, plus 24 at the tail | `init_reserve` | Never |
| `Product` | `["product", product_id, product_version]` (each `u16` little-endian) | 353 | 127, plus 11 per leg | `create_product` | Never |
| `AgencyBook` | `["book", reserve_config, agency_key]` | 256 | 186 | `open_agency_book` | Never |
| `Guarantee` | `["guarantee", reserve_config, agency_key, agency_seq]` (`u32` little-endian) | 192 | 17 | `register_guarantee` | `close_guarantee_account`; rent to the rent collector |
| `ClaimFiling` | `["filing", reserve_config, agency_key, agency_seq, notice_ref_hash]` | 160 | 20 | `file_claim` | `close_claim_filing`; rent to the rent collector |
| `PendingAdjustment` | `["adjustment", guarantee]` | 142 | None | `adjust_cover` | `finalize_cover_adjustment`, `cancel_cover_adjustment` or `close_guarantee`; rent to its payer |
| `DepositRequest` | `["deposit", reserve_config, seq]` (`u64` little-endian) | 187 | 56 | `request_deposit` | `claim_shares`, or `cancel_deposit` by the owner; rent to the owner |
| `RedeemRequest` | `["redeem", reserve_config, seq]` (`u64` little-endian) | 187 | 48 | `request_redeem` | `claim_assets`, or `cancel_redeem` by the owner; rent to the owner |
| `IncomeReceipt` | `[prefix, reserve_config, ref_hash]`, prefix `"fee"`, `"income"` or `"unasked"` | 143 | 32 | `contribute_fees`, `sweep_income`, `book_unsolicited` | Never |
| `PendingConfigChange` | `["pending_config", target]` | 622 | None | `propose_config_change` | `activate_config_change` or `cancel_config_change`; rent to its payer |
| `OperatorKey` | `["operator_key", key]` | 70 | 16 | `init_reserve` and `propose_operator`, if absent | Never |
| `ExternalSlot` | `["asset_state", reserve_config, "external"]` | 384 | 157 | `add_external_slot` | Never |

Notes:

- Reserves are indexed, not one per mint. Every per-reserve PDA uses the `ReserveConfig` address as a seed.
- `Product` is protocol-wide: several reserves may back one product.
- A `Guarantee` stores neither its agency key nor its reserve. The seeds bind both.
- `IncomeReceipt` has three seed prefixes so a fee invoice, an issuer statement and a booking of unsolicited money can never share an address. Each reference books once.
- `PendingConfigChange.params` is a `Vec`, the only variable-length field in any account. Its account is allocated for the largest case (8 params of 66 bytes).
- `PendingAdjustment` and `PendingConfigChange` are short-lived, so they carry no reserved bytes.
- The generated client has a decoder for 13 of the 14 accounts. `OperatorKey` has none, because the program creates the marker by hand and no instruction declares it as a typed account. Its layout is below.

## Token accounts and other addresses of a reserve

| Address | Seeds | Holds | Tracked by |
|---|---|---|---|
| Vault authority | `["authority", reserve_config]` | No data. Owns the reserve's token accounts and is the share mint's mint and freeze authority. | n/a |
| Share mint | `["share_mint", reserve_config]` | Classic SPL Token mint, 6 decimals. | `VaultState.shares_outstanding` |
| `reserve` | `["reserve", reserve_config]` | The settlement asset that backs coverage. | `brs_balance` |
| `pending_deposits` | `["pending_deposits", reserve_config]` | Settlement asset escrowed by deposit requests. | `pending_deposits_total` |
| `pending_redemptions` | `["pending_redemptions", reserve_config]` | Shares escrowed by redeem requests. | `pending_redeem_shares` |
| `claims` | `["claims", reserve_config]` | Settlement asset owed on filled redemptions, until `claim_assets`. | `claimable_assets_total` |
| `unsolicited` | `["unsolicited", reserve_config]` | Money that arrived outside a booking path, until it is booked or returned. | Nothing; it is outside NAV |
| `locked_shares` | `["locked_shares", reserve_config]` | `LOCKED_MIN_SHARES` shares minted at `init_reserve`. The account is its own token authority, so no instruction can move, burn or redeem them. | Counted in `shares_outstanding` |
| Income inbox | The vault authority's associated token account for the reserve mint | Issuer income, until `sweep_income` books a statement. | Nothing; it is outside NAV |
| Event authority | `["__event_authority"]` | No data. Signs the event self-CPI. | n/a |

`init_reserve` creates the share mint and every token account in the table. The vault authority and the event authority are addresses with no account data; the event authority is one address for the whole program. Shares are minted in two places: `init_reserve` mints the locked minimum, and `claim_shares` mints a fulfilled deposit's shares. `fulfil_redeems` burns shares, and `return_unsolicited` can burn surplus shares.

The money destinations outside the program (the payments account, the treasury account, the rent collector and the compliance account) are stored as addresses in the config accounts. The custody account of an external slot is stored on `ExternalSlot`. See [Governance and keys](../security/governance-and-keys.md).

## Reserved and retired seed prefixes

No account may use these prefixes. A test checks that no seed, live, reserved or retired, equals or prefixes another ([`constants.rs`](../../programs/mutav/src/constants.rs)).

| Prefixes | Status |
|---|---|
| `exit_buffer`, `exit_limit`, `instant_exit`, `adapter_state`, `notice`, `extension`, `registry_tree`, `hot`, `asset_vault`, `asset_escrow` | 10 reserved for accounts that are designed and not built. |
| `agency`, `payout`, `holder`, `config` | 4 retired. Never reused, so a stale client cannot address a new account by mistake. |

## Fields

Every account starts with `version: u8` and `bump: u8`. Field names are those of the code and the generated client. Amounts are in base units of the settlement asset unless noted.

### `ProtocolConfig`

- Pause: `paused` (0 or 1), for every reserve.
- Bounds: `fee_take_bps`, `min_coverage_ratio_bps`, `max_cover_adjust_bps_ceiling`, `config_delay_secs`.
- Counters: `product_count`, `reserve_count`, `config_seq` (the protocol event sequence).
- Roles: `admin` (the protocol admin), `pauser`, `guardians` (3 slots; the default key is an empty slot).
- Pending handovers: `pending_admin` with `pending_admin_ready_at` and `pending_admin_expires_at`; `pending_pauser` with `pending_pauser_expires_at`.
- Destinations: `rent_collector` and `compliance_account`, each with a pending key, a ready time and an expiry.

### `ReserveConfig`

- Identity: `reserve_index`, `protocol`, `jurisdiction`, `authority_bump`, `status_flags` (bit 0 is the sandbox).
- Operator: `operator` (the default key means revoked), `pending_operator`, `pending_operator_expires_at`.
- Assets: `reserve_mint`, `reserve_token_program`, `reserve_decimals` (all fixed at `init_reserve`), `share_mint`, `adapter_count` and `adapter_bitmap` (the asset-slot count and bitmap: 0, or 1 and bit 0 once `add_external_slot` has run).
- Coverage and caps: `coverage_ratio_bps`, `caps` (below), `max_cover_adjust_until`, `max_held_bps` (the complement of the settlement floor) and `max_value_age_secs` (how long the cached slot totals count).
- Eligibility: `product_mask`, `risk_band_min`, `risk_band_max`, `investor_allowlist_root`.
- Destinations: `payments_account`, `treasury_account`, each with a pending key, a ready time and an expiry; `mutav_capital_wallet`.
- Record reclaim: `close_delay_secs`, `settle_grace_secs`, `disabled_ops`.
- Written zero and read by no instruction: `reserve_admin`, `kyc_attester`, `attestation_program`, `required_attestation_type`, `attester_epoch`, `agency_root` (must be zero), `feature_flags` (no supported bit).

`caps` holds `max_tvl`, `max_cover_per_guarantee`, `max_claim_per_call`, `max_claim_per_period`, `min_request`, `max_request`, `max_nav_move_bps`, `stress_buffer`, `max_queue_wait_secs`, `max_reinstate_age`, `max_cover_adjust_bps`, `max_new_cover_per_period` and `max_open_provisions`. What each one limits is in [Parameters](../reserve-framework/parameters.md).

### `VaultState`

- Link and mode: `reserve_config`, `mode`, `fulfil_halted`.
- Coverage totals: `brs_balance`, `remaining_cover_total`, `coverage_required`, `provisions`, `active_guarantees`.
- Asset slots, as last valued: `held_value_total` (at the haircut, for the coverage gate), `held_par_total` (at par, for NAV and the floor), `held_valued_at`. All 0 with no slot.
- Shares and NAV: `shares_outstanding`, `unclaimed_shares`, `nav_per_share`, `nav_guard_baseline`, `inflow_nav`, `last_refresh_ts`, `last_refresh_slot`.
- Queues: `pending_deposits_total`, `pending_redeem_shares`, `claimable_assets_total`, `next_deposit_seq`, `deposit_head`, `next_redeem_seq`, `redeem_head`.
- Lifetime totals: `fees_in_total`, `fee_take_total`, `income_total`, `claims_paid_total`, `deposited_assets_total`, `minted_shares_total`, `redeemed_shares_total`, `redeemed_assets_total`, `unsolicited_total`, `backstop_total`, `burned_surplus_shares_total`.
- 31-day windows: `claim_day_buckets` with `claim_day_anchor` (claim payments), `new_cover_day_buckets` with `new_cover_day_anchor` (new cover, in whole units).
- Registry: `books_opened`, `guarantees_created`, `mutation_seq`, `closed_history_root`, `closed_history_count`.
- Events: `event_seq`, `event_hash`.

### `Product`

- Identity: `product_id` (1 to 64), `product_version`, `kind`, `status`, `created_at`, `activated_at`.
- Legs: `legs`, 4 entries of `meaning` and `category_mask`. A `meaning` of 0 is an unused leg.
- Claim rules: `category_rules` (per claim category), `end_reason_rules` (per end reason), `claims_tail_secs`, `payment_term_secs`, `guarantor_notice_secs`.
- Cover adjustment: `adjust_enabled`, `adjust_interval_secs`, `adjust_window_secs`, `adjust_delay_secs`, `adjust_proposal_lifetime_secs`.
- Documents: `terms_hash`, `ref_schema`.

Only `status` and `activated_at` change after creation.

### `AgencyBook`

`agency_key`, `guarantee_count` (guarantees not closed), `next_agency_seq`, `remaining_cover_sum`, `provisions_sum`, `claims_filed_count`, `claims_paid_sum`, `exposure_limit` (0 is off).

### `Guarantee`

- Status: `status` (`ACTIVE`, `CLOSED`, `ENDING`, `ENDED`, `EXHAUSTED`), `prev_status`, `close_reason`, `end_reason`, `flags` (asset returned, adjustment pending).
- Counters: `open_claims`, `live_filings`, `extensions` (always 0).
- Identity: `product_id`, `product_version`, `agency_seq`.
- Legs: `legs`, 4 entries of `cover`, `paid` and `provision`. Leg id `n` is entry `n − 1`.
- Documents: `refs_root`, the root of the salted lease references.
- Times: `liability_end_ts`, `end_recorded_day`, `closed_at`, `cover_anniversary_at`, `cover_adjusted_at`.

### `ClaimFiling`

`leg`, `category`, `status` (`FILED`, `PAID`, `WITHDRAWN`, `SETTLED`), `flags`, `revision` (always 0), `provision`, `approved_amount` (0 means not approved), `approved_at`, `filed_at`, `accrued_until_ts`, `guarantee`, `notice_ref_hash`, `settlement_hash` (zero until settled).

The filing stores no payment time and no settlement time. They are in the `ClaimPaid` and `PayoutSettled` events.

### `PendingAdjustment`

`guarantee`, `covers` (the proposed cover per leg), `refs_root`, `pending_at`, `payer`.

### `DepositRequest` and `RedeemRequest`

- `DepositRequest`: `reserve_config`, `owner`, `seq`, `assets`, `shares_out`, `nav_at_fulfil`, `requested_at`, `fulfilled_at`, `status` (`PENDING`, `FULFILLED`, `CANCELLED`), `min_shares_out`.
- `RedeemRequest`: `reserve_config`, `owner`, `seq`, `shares`, `assets_out`, `nav_at_fill`, `requested_at`, `filled_at`, `status` (`PENDING`, `FILLED`, `CANCELLED`), `shares_filled`, `min_assets_out`.

`CANCELLED` marks a request the protocol admin parked. Its escrow stays owed to the owner, who collects it with `cancel_deposit` or `cancel_redeem`.

### `IncomeReceipt`

`kind` (issuer statement, fee, unsolicited or backstop), `reserve_config`, `ref_hash`, `period` (a month as `YYYYMM`; 0 unless an issuer statement), `gross`, `take` (fees only), `net`, `slot`.

### `PendingConfigChange`

`target` (the `ReserveConfig` or the `ProtocolConfig`), `ready_at`, `expires_at`, `payer`, `params` (at most 8 `PendingParam` values).

### `OperatorKey`

`key`, `first_reserve_index`, `created_at`. It marks a key that is or was the operator, or a proposed operator, of some reserve. A key with a marker can never take a protocol role.

Byte layout, for a reader without a generated decoder: discriminator (8), `version` (1), `bump` (1), `key` (32), `first_reserve_index` (`u32`, 4), `created_at` (`i64`, 8), reserved (16).

### `ExternalSlot`

- Identity: `kind` (`ASSET_KIND_EXTERNAL`), `slot` (1), `flags` (bit 0: a change that can raise the counted value is pending), `reserve_config`.
- Value: `value` (the booked value), `posted_at`, `attestation_hash` (of the document the last post is based on), `markdown_bps`.
- Bounds: `cap_bps`, `haircut_bps`, `max_age_secs`, `raise_period_secs`, `max_raise_per_period`.
- Raise window: `raise_window_start`, `raised_in_window`.
- Custody: `custody_account` (the default key is none), with a pending key, a ready time and an expiry.
- Lifetime totals: `sent_total`, `returned_total`.

Every bound starts at 0, so a new slot is inert ([ADR 0043](../decisions/0043-external-holdings-slot.md)).

## Sources

- [Specification section 3, Accounts](../spec.md#3-accounts) and [section 14.2, Padding and version](../spec.md#142-padding-and-version)
- Program: [`constants.rs`](../../programs/mutav/src/constants.rs) (seeds and sizes), [`state/`](../../programs/mutav/src/state/) (fields), [`instructions/admin/init.rs`](../../programs/mutav/src/instructions/admin/init.rs) (what `init_reserve` creates)
- Client: [`clients/js/src/pdas.ts`](../../clients/js/src/pdas.ts), [`clients/js/src/generated/accounts/`](../../clients/js/src/generated/accounts/)
