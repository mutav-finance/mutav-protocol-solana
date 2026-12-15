# Configuration and reference

This page lists the constants compiled into the MUTAV reserve program, the values its status fields can take, and every parameter the protocol admin can set, with its bounds and the direction that counts as a loosening. It is for integrators and auditors. It is the one place these facts are kept; other pages link here.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: [`constants.rs`](../../programs/mutav/src/constants.rs), [`instructions/admin/set_config.rs`](../../programs/mutav/src/instructions/admin/set_config.rs), [`instructions/admin/mod.rs`](../../programs/mutav/src/instructions/admin/mod.rs) (the bounds) [`state/pending_config.rs`](../../programs/mutav/src/state/pending_config.rs) and [`state/external.rs`](../../programs/mutav/src/state/external.rs).

What this page does not hold:

- Accounts, seeds and sizes: [Accounts](../architecture/accounts.md).
- The values chosen for the pilot: [Parameters](../reserve-framework/parameters.md).
- Roles and who may veto what: [Governance and keys](../security/governance-and-keys.md).

<a id="devnet-parameters"></a>

## Deployed addresses and values

This page lists no address and no deployed value. The record of a deployment is [`deployments/devnet.json`](../../deployments/devnet.json), and [`governance/expected-state.devnet.json`](../../governance/expected-state.devnet.json) is what the governance watcher expects to find. [Status](../status.md#what-runs-where) says which program those files describe.

The program ID declared in [`lib.rs`](../../programs/mutav/src/lib.rs) is `8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9`. It is kept for the verified release build and is not deployed. Every PDA depends on the program ID, so derive addresses under the ID of the deployment you target.

The two Squads multisigs (upgrade authority and protocol admin) have their own time locks, which are outside the program. Their floors, set by [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md), are in [Governance and keys](../security/governance-and-keys.md#the-two-multisigs). What a given deployment runs is on the [Status](../status.md#what-runs-where) page.

## Program constants

A constant changes only with a program upgrade.

| Constant | Value | Meaning |
|---|---:|---|
| `PROGRAM_LAYOUT_VERSION` | 1 | Written to every account. A higher version is refused. |
| `BPS_DENOMINATOR` | 10,000 | 100% in basis points. |
| `NAV_SCALE` | 10^9 | Scale of NAV per share. `NAV_SCALE` is a NAV of 1.0. |
| `VIRTUAL_OFFSET` | 1 | The share-conversion offset ([Math reference](math-reference.md#nav-and-share-pricing)). |
| `RESERVE_DECIMALS`, `SHARE_DECIMALS` | 6 | `init_reserve` refuses a settlement mint with other decimals. |
| `LOCKED_MIN_SHARES` | 10,000,000 | Shares minted at `init_reserve` and never moved (10 shares at 6 decimals). |
| `MIN_COVERAGE_RATIO_BPS` | 1,000 | Lowest coverage ratio (0.10). |
| `MAX_COVERAGE_RATIO_BPS` | 10,000 | Highest coverage ratio (1.0). |
| `MAX_FEE_TAKE_BPS` | 3,000 | Highest fee take (30%). |
| `MAX_COVER_ADJUST_BPS` | 5,000 | Highest cover-adjustment cap (50% per adjustment). |
| `MAX_CONFIG_PARAMS` | 26 | Most params in one `set_reserve_config` call. `ReserveParam` has 25 variants. |
| `MAX_PENDING_PARAMS` | 8 | Most params in one pending config change. |
| `MAX_LEGS` | 4 | Legs per guarantee. Leg ids are 1 to 4. |
| `MAX_PRODUCTS` | 64 | Product ids are 1 to 64, one bit each in `product_mask`. |
| `MAX_ADAPTERS` | 8 | Most asset slots beside the settlement asset. The program can enable one, the external slot. |
| `MAX_FULFIL_BATCH` | 8 | Most requests one fill call may fill. |
| `CLAIM_WINDOW_DAYS` | 31 | Days in the claim-payment window and in the new-cover window. |
| `SUB_MINIMUM_EXIT_FLOOR_DIVISOR` | 10 | An exit of the balance below `min_request` is worth at least `min_request / 10`. |
| `MAX_ALLOWLIST_PROOF_LEN` | 32 | Deepest allowlist Merkle proof. |
| `SUPPORTED_FEATURES` | 0 | No feature flag can be set. |
| Guardian slots | 3 | The length of `ProtocolConfig.guardians`. |

## Delays and windows

The `short-delays` build is a test build for localnet and devnet only. It changes the four constants marked below and no other rule; it also embeds a build-flavour marker in the binary ([Status](../status.md#what-runs-where)).

| Constant | Default build | `short-delays` build | Meaning |
|---|---:|---:|---|
| `MIN_CONFIG_DELAY_SECS` | 24 h | 60 s | Floor of `config_delay_secs`. |
| `DEFAULT_CONFIG_DELAY_SECS` | 48 h | 60 s | `config_delay_secs` written by `initialize_protocol`. |
| `MAX_CONFIG_DELAY_SECS` | 30 days | Same | Ceiling of `config_delay_secs`. |
| `DESTINATION_DELAY_SECS` | 48 h | 60 s | Wait before a proposed destination can be activated. |
| `ADMIN_HANDOVER_DELAY_SECS` | 24 h | 60 s | Wait before a proposed protocol admin can accept. |
| `HANDOVER_WINDOW_SECS` | 72 h | Same | How long a proposal stays open once it is ready: a role handover, a destination, a config change. |
| `COVER_ADJUST_CLAIM_COOLDOWN_SECS` | 60 days | Same | A claim filed this soon after registration, or after a cover adjustment's proposal, needs an approval to be paid. |
| `MAX_COVER_ADJUST_VALIDITY_SECS` | 45 days | Same | The furthest ahead `max_cover_adjust_until` may be dated. |
| `MIN_COVER_ADJUST_DELAY_SECS` | 24 h | Same | Floor of a product's `adjust_delay_secs`. |
| `MAX_CLAIMS_TAIL_SECS` | 3 years (3 × 365 days) | Same | Ceiling of a product's `claims_tail_secs`. |
| `MAX_GUARANTOR_NOTICE_SECS`, `MAX_PAYMENT_TERM_SECS` | 365 days | Same | Ceilings of two product timings. |
| `MIN_CLOSE_DELAY_SECS`, `MAX_CLOSE_DELAY_SECS` | 30 days, 365 days | Same | Range of `close_delay_secs` when record reclaim is on. |
| `MIN_SETTLE_GRACE_SECS`, `MAX_SETTLE_GRACE_SECS` | 7 days, 365 days | Same | Range of `settle_grace_secs`. |

The config delay is used in four places: a loosening config change, the activation of a product, a new operator's acceptance, and an approved claim payment that does not fit the period cap. Each uses `max(config_delay_secs, MIN_CONFIG_DELAY_SECS)`.

## Status and selector values

Statuses, kinds and selectors are `u8` values, never Borsh enums. They are append-only. An unknown stored value fails with `UnsupportedVersion`; an unknown argument fails with `InvalidParameter`.

| Field or argument | Values |
|---|---|
| `VaultState.mode` | `MODE_NORMAL` 0, `MODE_UNDER_COVERED` 1 |
| `Guarantee.status` | `ACTIVE` 0, `CLOSED` 1, `ENDING` 2 (liability end recorded, still in the future), `ENDED` 3 (liability ended, claims tail running), `EXHAUSTED` 4 (every leg paid in full) |
| `Guarantee.flags` | bit 0 `G_FLAG_RETURNED` (the asset was returned), bit 1 `G_FLAG_PENDING_ADJ` (a cover adjustment is pending) |
| `close_guarantee` reason, `Guarantee.close_reason` | `CLOSE_RELEASED` 1, `CLOSE_VOID` 2. 0 while not closed. |
| `ClaimFiling.status` | `FILED` 0, `PAID` 1, `WITHDRAWN` 2 (written by `withdraw_filing`), `SETTLED` 3 (written by `settle_payout`) |
| `ClaimFiling.flags` | bit 0 `PAYOUT_ADMIN_PATH` (paid on an approval). Bit 1 is reserved and never written. |
| Leg id | 1 to 4. For the rental product, `LEG_DEFAULT` 1 and `LEG_EXIT` 2. |
| `DepositRequest.status` | `PENDING` 0, `FULFILLED` 1, `CANCELLED` 2 (parked by the protocol admin) |
| `RedeemRequest.status` | `PENDING` 0, `FILLED` 1, `CANCELLED` 2 (parked by the protocol admin) |
| `Product.status` | `DRAFT` 0, `ACTIVE` 1, `RETIRED` 2 |
| `Product.kind` | `PRODUCT_KIND_RESIDENTIAL_LEASE` 1 |
| Claim category | `CAT_UNPAID_OBLIGATION` 1, `CAT_CHARGES` 2, `CAT_DAMAGE` 3, `CAT_LEGAL_COSTS` 4, `CAT_EARLY_TERMINATION` 5, `CAT_RECOVERY_COSTS` 6, `CAT_OTHER` 7. A leg's `category_mask` has bit `c` set for each category `c` it takes. |
| `Product.category_rules` bits | bit 0 `RULE_ACCRUAL_WITHIN_LIABILITY`, bit 1 `RULE_REQUIRES_RETURN` |
| End reason | 1 to 7, defined per product in `end_reason_rules`. Bits: bit 7 `END_DEFINED`, bit 0 `END_RETURNS_ASSET`, bit 1 `END_BY_GUARANTOR_NOTICE`. |
| `amend_refs` reason | `AMEND_ADDENDUM` 1, `AMEND_CORRECTION` 2, `AMEND_BENEFICIARY_CHANGE` 3, `AMEND_OTHER` 4 |
| `Product.ref_schema` | `REF_SCHEMA_V1` 1 |
| Destination kind | `DEST_PAYMENTS` 1, `DEST_TREASURY` 2, `DEST_RENT_COLLECTOR` 3, `DEST_COMPLIANCE` 4, `DEST_CUSTODY` 5 (the external slot's custody account) |
| Role | `ROLE_OPERATOR` 1, `ROLE_PAUSER` 2, `ROLE_ADMIN` 3. `propose_role` and `accept_role` take `ROLE_PAUSER` only. `cancel_pending` takes `ROLE_PAUSER` or `ROLE_ADMIN`. `ROLE_OPERATOR` appears only in role events. |
| `IncomeReceipt.kind` | `ISSUER_STATEMENT` 0 (seed `"income"`), `FEE` 1 (seed `"fee"`), `UNSOLICITED` 2 and `BACKSTOP` 3 (both at seed `"unasked"`) |
| `skim` account | `SKIM_RESERVE` 0, `SKIM_PENDING_DEPOSITS` 1, `SKIM_CLAIMS` 2 |
| `advance_queue_head` queue | `QUEUE_DEPOSIT` 1, `QUEUE_REDEEM` 2 |
| `FulfilHaltRaised.source` | `HALT_SOURCE_REFRESH` 1 |
| `AgencyBookDrift.field` | `BOOK_DRIFT_COVER` 1, `BOOK_DRIFT_PROVISIONS` 2 |
| `ExternalSlot.kind` | `ASSET_KIND_EXTERNAL` 3. 0 names no kind. 1 and 2 are meant for held and adapter slots, which are not built. |
| `ExternalSlot.flags` | bit 0 `EXTERNAL_RAISE_PENDING` (a change that can raise the counted value is pending). Any other bit is refused. |
| `ExternalMoved.direction` | `EXTERNAL_OUT` 1, `EXTERNAL_BACK` 2 |
| `ReserveConfig.status_flags` | bit 0 `RESERVE_SANDBOX`. Any other bit is refused. |
| `ReserveConfig.disabled_ops` | bit 0 `DISABLED_OP_DEPOSITS` (stops `request_deposit` and `fulfil_deposits`), bit 2 `DISABLED_OP_RECLAIM` (stops record reclaim). Bit 1 is refused: no redemption stop exists. |
| `feature_flags` | bit 0 `INSTANT_EXIT`, not supported. The field must be 0. |

Arguments that are Borsh enums, also append-only:

| Enum | Variants, in order |
|---|---|
| `Eligibility` | `Merkle { proof }` |
| `UnsolicitedSource` | `Unsolicited`, `PendingRedemptionsSurplus`, `Foreign`, `Lamports` |
| `ReserveParam` | 25 variants, below |
| `ProtocolParam` | 4 variants, below |
| `PendingParam` | 8 variants, below |

## Settable parameters

A *tightening* lowers risk and a *loosening* raises it. `set_reserve_config` and `set_protocol_config` apply a tightening at once and refuse a call that holds any loosening (`LooseningNeedsDelay`). A loosening goes through `propose_config_change`, waits the config delay and is applied by `activate_config_change`, unless it is vetoed first. Every change is validated against the whole resulting config. The client mirrors the direction rules in `reserveParamLoosens` and `protocolParamLoosens`.

### `ReserveParam` (25 variants)

In variant order. The "Field id" is the `field` of the `ConfigUpdated` event.

| # | Variant | Field | Field id | Bounds | A loosening is |
|---:|---|---|---:|---|---|
| 0 | `CoverageRatioBps(u16)` | `coverage_ratio_bps` | 8 | From the protocol's `min_coverage_ratio_bps` (at least 1,000) to 10,000. Needs a `refresh` in the same slot. | Lower |
| 1 | `FeatureFlags(u64)` | `feature_flags` | 15 | Must be 0. | Any change |
| 2 | `MutavCapitalWallet(Pubkey)` | `mutav_capital_wallet` | 16 | Not the default key. Owns neither money account. | Any change |
| 3 | `MaxTvl(u64)` | `caps.max_tvl` | 100 | Above 0, and at least `stress_buffer`. | Higher |
| 4 | `MaxCoverPerGuarantee(u64)` | `caps.max_cover_per_guarantee` | 101 | Above 0. | Higher |
| 5 | `MaxClaimPerCall(u64)` | `caps.max_claim_per_call` | 103 | Above 0, at most `max_claim_per_period`. | Higher |
| 6 | `MaxClaimPerPeriod(u64)` | `caps.max_claim_per_period` | 104 | At least `max_claim_per_call`. | Higher |
| 7 | `MinRequest(u64)` | `caps.min_request` | 107 | Above 0, at most `max_request`. | Lower |
| 8 | `MaxRequest(u64)` | `caps.max_request` | 108 | At least `min_request`. | Higher |
| 9 | `MaxNavMoveBps(u16)` | `caps.max_nav_move_bps` | 206 | At most 10,000. Needs a `refresh` in the same slot. | Higher |
| 10 | `StressBuffer(u64)` | `caps.stress_buffer` | 110 | At most `max_tvl`. 0 is off. Needs a `refresh` in the same slot. | Lower |
| 11 | `MaxQueueWaitSecs(i64)` | `caps.max_queue_wait_secs` | 111 | 0 or more. Read by no instruction. | Any change |
| 12 | `MaxReinstateAge(i64)` | `caps.max_reinstate_age` | 112 | 0 or more. Read only as a floor of `close_delay_secs`. | Any change |
| 13 | `MaxCoverAdjustBps(u16)` | `caps.max_cover_adjust_bps` | 113 | At most the protocol's `max_cover_adjust_bps_ceiling` and 5,000. 0 is off. | Higher |
| 14 | `MaxCoverAdjustUntil(i64)` | `max_cover_adjust_until` | 114 | From 0 to now plus 45 days. | Later |
| 15 | `ProductMask(u64)` | `product_mask` | 115 | Only bits of products that exist. | Adding a bit |
| 16 | `RiskBandMin(u8)` | `risk_band_min` | 116 | At most `risk_band_max`. | Lower |
| 17 | `RiskBandMax(u8)` | `risk_band_max` | 117 | At least `risk_band_min`. | Higher |
| 18 | `CloseDelaySecs(i64)` | `close_delay_secs` | 118 | 0 (reclaim off), or from the larger of 30 days and `max_reinstate_age` to 365 days. | Any change |
| 19 | `SettleGraceSecs(i64)` | `settle_grace_secs` | 119 | From 7 to 365 days. | Any change |
| 20 | `DisabledOps(u8)` | `disabled_ops` | 120 | Bits 0 and 2 only. | Clearing a bit |
| 21 | `MaxNewCoverPerPeriod(u64)` | `caps.max_new_cover_per_period` | 124 | Any value. 0 is off. | Raising it, or turning it off |
| 22 | `MaxOpenProvisions(u64)` | `caps.max_open_provisions` | 125 | Any value. 0 is off. | Raising it, or turning it off |
| 23 | `MaxHeldBps(u16)` | `max_held_bps` | 126 | At most 10,000. 0 is a settlement floor of 100%. | Higher |
| 24 | `MaxValueAgeSecs(u32)` | `max_value_age_secs` | 127 | Any value. 0: the cached slot totals never count. Needs a `refresh` in the same slot. | Higher |

For the two caps whose 0 means off, a first value set from 0 is a tightening.

### `ProtocolParam` (4 variants)

One `set_protocol_config` call holds at most 4 params. The field id is the `field` of the `ProtocolConfigUpdated` event.

| # | Variant | Field | Field id | Bounds | A loosening is |
|---:|---|---|---:|---|---|
| 0 | `FeeTakeBps(u16)` | `fee_take_bps` | 9 | At most 3,000. | Higher |
| 1 | `MinCoverageRatioBps(u16)` | `min_coverage_ratio_bps` | 24 | From 1,000 to 10,000. | Lower |
| 2 | `MaxCoverAdjustBpsCeiling(u16)` | `max_cover_adjust_bps_ceiling` | 25 | At most 5,000. | Higher |
| 3 | `ConfigDelaySecs(i64)` | `config_delay_secs` | 28 | From `MIN_CONFIG_DELAY_SECS` to 30 days. | Lower |

### `PendingParam` (8 variants)

What one pending config change may hold. A change targets either one `ReserveConfig` or the `ProtocolConfig`.

| # | Variant | Target | Meaning |
|---:|---|---|---|
| 0 | `Reserve(ReserveParam)` | Reserve | One reserve param, tightening or loosening. |
| 1 | `Protocol(ProtocolParam)` | Protocol | One protocol param. |
| 2 | `AgencyExposureLimit { agency_key, limit }` | Reserve | Sets `AgencyBook.exposure_limit`. At most one per change. Raising a limit or turning it off must come this way; a first or lower limit can also be set at once with `set_agency_exposure_limit`. |
| 3 | `Guardian { slot, key, old }` | Protocol | Sets guardian slot 0 to 2 from `old` to `key`. The default key empties the slot. Must be the only param of its change. |
| 4 | `RevokePauser { old }` | Protocol | Clears the pauser `old` and any pending pauser. Must be the only param of its change. |
| 5 | `ExternalGain { amount, attestation_hash }` | Reserve | Raises the external slot's booked value by `amount`, within `max_raise_per_period`. Stores the hash of the attestation document. |
| 6 | `ExternalBounds(ExternalBounds)` | Reserve | Writes the external slot's five bounds whole ([below](#external-slot-bounds)). |
| 7 | `ExternalMarkdown { from, to }` | Reserve | Lowers the external slot's markdown from `from` to `to`. Fails at activation if the markdown is no longer `from` (`ExternalMarkdownChanged`). |

A `Guardian` or `RevokePauser` change fails at activation if `old` is no longer in place (`StaleRoleTarget`), and `old` itself may not cancel it (`CannotVetoOwnRemoval`).

One change holds at most one of each external-slot param, and it then takes the slot as its one remaining account. While a change that can raise the counted value is pending (a gain, a lower markdown, a higher `cap_bps` or `max_age_secs`), deposit fills are refused (`ExternalRaisePending`).

### External slot bounds

The five fields of `ExternalBounds`, stored on `ExternalSlot` ([ADR 0043](../decisions/0043-external-holdings-slot.md)). All start at 0, which makes the slot inert. No value is decided. `set_external_bounds` applies a tightening at once and refuses a loosening; a loosening is a pending `ExternalBounds`.

| Field | Meaning | Bounds | A loosening is |
|---|---|---|---|
| `cap_bps` | The value counts up to this share of total assets at par. | At most 10,000. | Higher |
| `haircut_bps` | Cut from the counted value in the coverage gate only. | At most 10,000. | Lower |
| `max_age_secs` | A post older than this counts 0. 0: it never counts. | Any value. | Higher |
| `raise_period_secs` | The fixed window of `max_raise_per_period`. | Above 0 when `max_raise_per_period` is not 0. | Lower |
| `max_raise_per_period` | The most the booked value may be raised in one window, in base units. 0: no raise. | Any value. | Higher |

### Parameters set by other instructions

| Field | Set by | Delay |
|---|---|---|
| `payments_account`, `treasury_account`, `rent_collector`, `compliance_account` | `propose_destination`, then `activate_pending_destination` | 48 h, with a veto |
| `ExternalSlot.custody_account` | `propose_destination` (kind 5), then `activate_pending_destination` | 48 h, with a veto |
| `ExternalSlot.markdown_bps` | `mark_down_external` (higher only). Lowering it is a pending `ExternalMarkdown` | None to raise it |
| `operator` | `propose_operator`, then `accept_operator` | The config delay, with a veto |
| `admin` (the protocol admin) | `propose_admin`, then `accept_admin` | 24 h, with a veto |
| `pauser` | `propose_role`, then `accept_role`, when no pauser is set | None |
| `guardians` | `set_guardians` for an empty slot | None |
| `investor_allowlist_root` | `set_allowlist_root` | None |
| `paused` | `pause`, `unpause` | None |
| `status_flags` (the sandbox) | `promote_reserve` | None |
| `AgencyBook.exposure_limit` | `set_agency_exposure_limit` (tightening) | None |

`max_cover_adjust_bps`, `max_new_cover_per_period`, `max_open_provisions` and `close_delay_secs` have no field in the arguments of `init_reserve`. They start at 0 and are set afterwards.

### Settlement floor

| Parameter | Field | Value | Notes |
|---|---|---|---|
| Settlement floor | `max_held_bps`, its complement | Not decided. Starts at 0, a floor of 100% | Checked after each fill of `fulfil_redeems` while the external slot holds value, and after `move_to_custody`. Never `pay_claim`. Kept at or below the slot's `cap_bps` by the deploy checks, not by the program ([ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md)). The formula is in the [Math reference](math-reference.md#settlement-floor), the rule in [specification section 8](../spec.md#8-caps). Its second term is confirmed as built (founder decision, 2026-12-15; [ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)). |

## `ConfigUpdated` field ids

`ConfigUpdated` (reserve) and `ProtocolConfigUpdated` (protocol) carry a `field` id with the old and new value. Integers are little-endian in the first bytes of the 32-byte value and zero-padded; keys and hashes are stored as they are. Ids are append-only. 55 ids are in use.

| Field id | Field | Can change |
|---:|---|---|
| 1 | `admin` | Yes |
| 2 | `operator` | Yes |
| 3 | `pauser` | Yes |
| 4 | `reserve_mint` | No, fixed at `init_reserve` |
| 5 | `reserve_token_program` | No, fixed at `init_reserve` |
| 6 | `reserve_decimals` | No, fixed at `init_reserve` |
| 7 | `share_mint` | No, fixed at `init_reserve` |
| 8 | `coverage_ratio_bps` | Yes |
| 9 | `fee_take_bps` | Yes |
| 10 | `payments_account` | Yes |
| 11 | `treasury_account` | Yes |
| 12 | `investor_allowlist_root` | Yes |
| 14 | `paused` | Yes |
| 15 | `feature_flags` | Yes |
| 16 | `mutav_capital_wallet` | Yes |
| 18 | `pending_admin` | Yes |
| 19 | `pending_operator` | Yes |
| 20 | `pending_pauser` | Yes |
| 21 | `guardians[0]` | Yes |
| 22 | `guardians[1]` | Yes |
| 23 | `guardians[2]` | Yes |
| 24 | `min_coverage_ratio_bps` | Yes |
| 25 | `max_cover_adjust_bps_ceiling` | Yes |
| 26 | `rent_collector` | Yes |
| 27 | `pending_rent_collector` | Yes |
| 28 | `config_delay_secs` | Yes |
| 29 | `compliance_account` | Yes |
| 30 | `pending_compliance_account` | Yes |
| 100 | `caps.max_tvl` | Yes |
| 101 | `caps.max_cover_per_guarantee` | Yes |
| 103 | `caps.max_claim_per_call` | Yes |
| 104 | `caps.max_claim_per_period` | Yes |
| 107 | `caps.min_request` | Yes |
| 108 | `caps.max_request` | Yes |
| 110 | `caps.stress_buffer` | Yes |
| 111 | `caps.max_queue_wait_secs` | Yes |
| 112 | `caps.max_reinstate_age` | Yes |
| 113 | `caps.max_cover_adjust_bps` | Yes |
| 114 | `max_cover_adjust_until` | Yes |
| 115 | `product_mask` | Yes |
| 116 | `risk_band_min` | Yes |
| 117 | `risk_band_max` | Yes |
| 118 | `close_delay_secs` | Yes |
| 119 | `settle_grace_secs` | Yes |
| 120 | `disabled_ops` | Yes |
| 121 | `status_flags` | Yes |
| 122 | `pending_payments_account` | Yes |
| 123 | `pending_treasury_account` | Yes |
| 124 | `caps.max_new_cover_per_period` | Yes |
| 125 | `caps.max_open_provisions` | Yes |
| 126 | `max_held_bps` | Yes |
| 127 | `max_value_age_secs` | Yes |
| 128 | `ExternalSlot.custody_account` | Yes |
| 129 | `ExternalSlot.pending_custody_account` | Yes |
| 206 | `caps.max_nav_move_bps` | Yes |

Retired ids, never reused: 13, 17, 102, 105, 106, 109, 200 to 205 and 300 to 319.

## Sources

- [Specification section 8, Caps](../spec.md#8-caps), [section 5.1](../spec.md#51-protocol-reserves-products-and-roles) and [section 14.2](../spec.md#142-padding-and-version)
- Program: [`constants.rs`](../../programs/mutav/src/constants.rs), [`instructions/admin/set_config.rs`](../../programs/mutav/src/instructions/admin/set_config.rs), [`instructions/admin/mod.rs`](../../programs/mutav/src/instructions/admin/mod.rs), [`state/pending_config.rs`](../../programs/mutav/src/state/pending_config.rs)
- Client mirror of the direction rules: [`clients/js/src/config.ts`](../../clients/js/src/config.ts)
