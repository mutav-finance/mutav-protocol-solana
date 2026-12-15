# Program reference

This page lists every instruction, event and error of the MUTAV reserve program on Solana. It is for integrators and auditors who need the exact arguments, signer, checks and effects of a call. The rules themselves live in the [specification](../spec.md); each entry links to its section and names the checks that matter.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: 70 instructions ([`lib.rs`](../../programs/mutav/src/lib.rs)), 81 events ([`events.rs`](../../programs/mutav/src/events.rs)), 106 errors, codes 6000 to 6105 ([`errors.rs`](../../programs/mutav/src/errors.rs)). Each entry was checked against the handler under [`instructions/`](../../programs/mutav/src/instructions/), not against the doc comments in `lib.rs`. The signer of `revoke_operator` is that of [#213](https://github.com/mutav-finance/mutav-protocol-solana/pull/213).

Accounts, seeds and sizes are in [Accounts](../architecture/accounts.md). Constants, enum values and settable parameters are in [Configuration and reference](configuration-and-reference.md). Roles and who may veto what are explained in [Governance and keys](../security/governance-and-keys.md).

## Common rules

- **Roles.** The *upgrade authority* is the key that may upgrade the program. The *protocol admin* is `ProtocolConfig.admin`. The *operator* is `ReserveConfig.operator`, one per reserve. The *pauser* is `ProtocolConfig.pauser`. The *guardians* are up to three keys in `ProtocolConfig.guardians`. The *owner* is the capital provider who made a deposit or redeem request.
- **Accounts.** There is one `ProtocolConfig` and one `ReserveConfig` per reserve. A reserve instruction takes the `ReserveConfig` and its `VaultState`, both checked by seeds.
- **Version guard.** An account with a newer layout version or an unknown status fails with `UnsupportedVersion`.
- **Selectors.** A `u8` selector argument (role, kind, queue, reason, leg) starts at 1. Zero or an unknown value fails with `InvalidParameter`. The `skim` account selector is the one exception: it starts at 0.
- **Pause.** One flag on `ProtocolConfig` pauses every reserve. Eight instructions check it: `request_deposit`, `request_redeem`, `fulfil_deposits`, `fulfil_redeems`, `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment` and `move_to_custody`. Nothing else does. `pay_claim` is never paused.
- **Coverage gate.** Four instructions need the reserve in normal mode and covered: `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment` and `fulfil_redeems`. `move_to_custody` checks after the move that the reserve still holds its required coverage. The formulas are in the [Math reference](math-reference.md).
- **Durable nonces.** An instruction signed by the protocol admin refuses a transaction that advances a durable nonce (`DurableNonceRefused`), so a signature cannot be collected and replayed later. `initialize_protocol`, `pause`, `revoke_operator`, `cancel_config_change`, `accept_role`, `accept_operator` and the vetoes by the pauser or a guardian have no such check. `accept_admin` has it.
- **Program delays.** A change that increases risk waits inside the program: the config delay (`ProtocolConfig.config_delay_secs`), the destination delay or the handover delay. The values are in [Configuration and reference](configuration-and-reference.md#delays-and-windows). The protocol admin is a Squads multisig with its own time lock, which is outside the program and not listed here.
- **Rent payers.** `open_agency_book`, `register_guarantee`, `adjust_cover` and `file_claim` take a separate `payer` that must not be the operator key (`InvalidParameter`).
- **Frozen token accounts.** An instruction that moves the settlement asset refuses a frozen source or destination with `ReserveFrozen`. A frozen `reserve` account counts as 0 in the coverage figures.
- **Events.** Events are emitted by a self-CPI signed by the event authority PDA. A reserve event carries `reserve` and `event_seq`. A protocol event carries `protocol` (or `product`) and `config_seq`. See [Events](#events).
- **Errors.** Each entry names the errors particular to the instruction. `Unauthorized`, `UnsupportedVersion`, `MathOverflow` and Anchor's own account errors (wrong seeds, account already in use) can occur on any of them.
- **The external slot.** On a reserve that has one, `refresh`, `fulfil_deposits` and `fulfil_redeems` take the slot account as their first remaining account. A config change that holds an external-slot param, and the three destination instructions with kind 5, take it writable as a remaining account. A missing or wrong account fails with `AssetSlotMismatch`.
- **Corrections.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

## Signer matrix

One row per instruction, in the order of `lib.rs`. "Paused" says whether the instruction runs while the protocol is paused. "Gate" says whether the coverage gate applies.

| # | Instruction | Signer | Paused | Gate | Program delay and veto |
|---:|---|---|---|---|---|
| 1 | `initialize_protocol` | Upgrade authority | Runs | No | None. Runs once. |
| 2 | `init_reserve` | Protocol admin | Runs | No | None. The reserve starts in its sandbox. |
| 3 | `promote_reserve` | Protocol admin | Runs | No | None |
| 4 | `create_product` | Protocol admin | Runs | No | None. The product starts in `DRAFT`. |
| 5 | `activate_product` | Protocol admin | Runs | No | Config delay from the product's creation. Veto: `retire_product`. |
| 6 | `retire_product` | Protocol admin, pauser or a guardian | Runs | No | None |
| 7 | `set_protocol_config` | Protocol admin | Runs | No | None. Tightening only. |
| 8 | `set_reserve_config` | Protocol admin | Runs | No | None. Tightening only. |
| 9 | `propose_operator` | Protocol admin | Runs | No | Starts the config delay. |
| 10 | `accept_operator` | The proposed operator | Runs | No | After the config delay, then within 72 h. Veto: `cancel_pending_operator`, or `revoke_operator`. |
| 11 | `cancel_pending_operator` | Protocol admin or a guardian | Runs | No | None |
| 12 | `propose_role` | Protocol admin | Runs | No | None. Only when no pauser is set. |
| 13 | `accept_role` | The proposed pauser | Runs | No | Within 72 h of the proposal. The protocol admin can cancel with `cancel_pending`. |
| 14 | `propose_admin` | Protocol admin | Runs | No | Starts the 24 h handover delay. |
| 15 | `accept_admin` | The proposed protocol admin | Runs | No | After 24 h, then within 72 h. Veto: `cancel_pending` by the pauser or a guardian. |
| 16 | `cancel_pending` | Protocol admin; the pauser or a guardian for a pending protocol admin | Runs | No | None |
| 17 | `set_guardians` | Protocol admin | Runs | No | None. Fills empty slots only. |
| 18 | `revoke_pauser` | Protocol admin | Runs | No | None. Clears a pending pauser only. |
| 19 | `propose_destination` | Protocol admin | Runs | No | Starts the 48 h destination delay. |
| 20 | `activate_pending_destination` | Anyone | Runs | No | After 48 h, then within 72 h. Veto: `cancel_pending_destination`. |
| 21 | `cancel_pending_destination` | Protocol admin, pauser or a guardian | Runs | No | None |
| 22 | `set_allowlist_root` | Protocol admin | Runs | No | None |
| 23 | `clear_fulfil_halt` | Protocol admin | Runs | No | None |
| 24 | `pause` | Pauser, protocol admin or a guardian | Runs | No | None |
| 25 | `unpause` | Protocol admin | Runs | No | None |
| 26 | `revoke_operator` | Pauser, protocol admin or a guardian | Runs | No | None |
| 27 | `approve_claim` | Protocol admin | Runs | No | None for the approval. An approved payment over the period cap waits the config delay (see `pay_claim`). Veto: `veto_approval`. |
| 28 | `open_agency_book` | Operator | Runs | No | None |
| 29 | `register_guarantee` | Operator | Refused | Yes | None |
| 30 | `adjust_cover` | Operator | Refused | Yes | Starts the product's `adjust_delay_secs`. |
| 31 | `finalize_cover_adjustment` | Anyone | Refused | Yes | After `adjust_delay_secs`, before the proposal's lifetime ends. Veto: `cancel_cover_adjustment`. |
| 32 | `cancel_cover_adjustment` | Operator, pauser or a guardian | Runs | No | None |
| 33 | `record_liability_end` | Operator | Runs | No | None |
| 34 | `amend_refs` | Operator | Runs | No | None |
| 35 | `close_guarantee` | Operator | Runs | No | None |
| 36 | `contribute_fees` | Operator | Runs | No | None |
| 37 | `sweep_income` | Operator | Runs | No | None |
| 38 | `file_claim` | Operator | Runs | No | None |
| 39 | `pay_claim` | Operator | Runs | No | An approved payment that does not fit the period cap waits the config delay from its approval. Veto: `veto_approval`. |
| 40 | `settle_payout` | Operator | Runs | No | None |
| 41 | `record_late_settlement` | Operator | Runs | No | None |
| 42 | `request_deposit` | Owner | Refused | No | None |
| 43 | `cancel_deposit` | Owner or protocol admin | Runs | No | None |
| 44 | `fulfil_deposits` | Protocol admin | Refused | No | None |
| 45 | `claim_shares` | Owner | Runs | No | None |
| 46 | `request_redeem` | Owner | Refused | No | None |
| 47 | `cancel_redeem` | Owner or protocol admin | Runs | No | None |
| 48 | `fulfil_redeems` | Protocol admin | Refused | Yes | None |
| 49 | `claim_assets` | Owner | Runs | No | None |
| 50 | `advance_queue_head` | Anyone | Runs | No | None |
| 51 | `refresh` | Anyone | Runs | No | None |
| 52 | `close_claim_filing` | Anyone | Runs | No | After the reserve's `close_delay_secs` from the guarantee's close. A paid, unsettled filing also waits `settle_grace_secs`. |
| 53 | `close_guarantee_account` | Anyone | Runs | No | After `close_delay_secs` from the guarantee's close. |
| 54 | `withdraw_excess_rent` | Anyone | Runs | No | None |
| 55 | `veto_approval` | Pauser or a guardian | Runs | No | None |
| 56 | `withdraw_filing` | Protocol admin | Runs | No | None |
| 57 | `set_agency_exposure_limit` | Protocol admin | Runs | No | None. Tightening only. |
| 58 | `propose_config_change` | Protocol admin | Runs | No | Starts the config delay. |
| 59 | `activate_config_change` | Anyone | Runs | No | After the config delay, then within 72 h. Veto: `cancel_config_change`. |
| 60 | `cancel_config_change` | Protocol admin, pauser or a guardian; anyone once it has expired | Runs | No | None |
| 61 | `skim` | Anyone | Runs | No | None |
| 62 | `classify_unsolicited` | Protocol admin | Runs | No | None |
| 63 | `book_unsolicited` | Protocol admin | Runs | No | None |
| 64 | `return_unsolicited` | Protocol admin | Runs | No | None |
| 65 | `add_external_slot` | Protocol admin | Runs | No | None. The slot starts inert. |
| 66 | `set_external_bounds` | Protocol admin | Runs | No | None. Tightening only. |
| 67 | `move_to_custody` | Protocol admin | Refused | Checked after the move | None. The custody account itself waits the destination delay. |
| 68 | `return_from_custody` | The custody account's token authority | Runs | No | None |
| 69 | `post_external_value` | Protocol admin | Runs | No | None. Lowers or confirms the value; a raise is a config change. |
| 70 | `mark_down_external` | Protocol admin, pauser or a guardian | Runs | No | None. Raises the markdown only. |

## Instructions

### `initialize_protocol`

- **Arguments:** `args: InitializeProtocolArgs { admin, pauser, fee_take_bps, min_coverage_ratio_bps, max_cover_adjust_bps_ceiling, rent_collector }`.
- **Signer:** the program's upgrade authority, read from the program's `ProgramData` account, plus a payer.
- **Rules:** [spec 5.1][s51]. `admin` and `pauser` are set and differ. The bounds of `ProtocolConfig` hold (fee take at most 3,000 bps, coverage floor in 1,000 to 10,000 bps, adjustment ceiling at most 5,000 bps). `rent_collector` may be the default key, which leaves record reclaim off.
- **Effects:** creates `ProtocolConfig`. `config_delay_secs` is set to `DEFAULT_CONFIG_DELAY_SECS`. A second call fails because the account exists.
- **Errors:** `Unauthorized`, `InvalidParameter`, `RolesNotDistinct`.
- **Event:** `ProtocolInitialized`.

### `init_reserve`

- **Arguments:** `args: InitReserveArgs { reserve_index, jurisdiction, operator, mutav_capital_wallet, coverage_ratio_bps, caps: CapsInput, product_mask, risk_band_min, risk_band_max, settle_grace_secs }`.
- **Signer:** protocol admin, plus a payer. The payer also pays `LOCKED_MIN_SHARES` base units of the settlement asset from its own token account.
- **Rules:** [spec 5.1][s51]. `reserve_index` equals `ProtocolConfig.reserve_count`. The reserve mint has 6 decimals and passes the mint guard. `jurisdiction` is two uppercase letters. The operator differs from the protocol admin, the pauser and every guardian. The treasury and payments accounts meet the money-account rules ([spec 2.1][s21]). The whole config passes `validate_reserve_config` ([spec 8][s8]).
- **Effects:** creates the `ReserveConfig` with the sandbox flag set, the `VaultState`, the share mint, the token accounts `reserve`, `pending_deposits`, `pending_redemptions`, `claims` and `unsolicited`, the income inbox, and the `locked_shares` account with `LOCKED_MIN_SHARES` minted into it. Creates the operator's `OperatorKey` marker if absent. `close_delay_secs`, `max_cover_adjust_bps`, `max_new_cover_per_period` and `max_open_provisions` start at 0 because the arguments have no field for them.
- **Errors:** `InvalidParameter`, `InvalidMint`, `UnsupportedMintExtension`, `RolesNotDistinct`, `InvalidTreasuryAccount`, `InvalidPaymentsAccount`, `InvalidIncomeSource`, `DurableNonceRefused`.
- **Event:** `ReserveInitialized`.

### `promote_reserve`

- **Arguments:** none.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. The reserve is in its sandbox, its operator is set, and the config passes `validate_reserve_config` again.
- **Effects:** clears the sandbox flag, so `register_guarantee` and cover adjustments are allowed.
- **Errors:** `InvalidParameter`, `DurableNonceRefused`.
- **Events:** `ConfigUpdated` (field `status_flags`), `ReservePromoted`.

### `create_product`

- **Arguments:** `args: CreateProductArgs { product_id, version, kind, legs: [LegRulesInput; 4], category_rules, adjust_enabled, adjust_interval_secs, adjust_window_secs, adjust_delay_secs, adjust_proposal_lifetime_secs, claims_tail_secs, payment_term_secs, guarantor_notice_secs, terms_hash, end_reason_rules, ref_schema }`.
- **Signer:** protocol admin, plus a payer.
- **Rules:** [spec 5.1][s51] and [spec 3.15][s315]. Version 1 takes the next product id (`product_count + 1`, at most 64). A later version passes the previous version's account. The leg, category, timing and end-reason rules are checked on the arguments.
- **Effects:** creates the `Product` in `DRAFT`. A product is immutable except for its status.
- **Errors:** `ProductLimitReached`, `InvalidParameter`, `DurableNonceRefused`.
- **Event:** `ProductCreated`, which carries the full rules.

### `activate_product`

- **Arguments:** `product_id: u16`, `version: u16`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. The product is in `DRAFT`. The config delay has passed since the product was created.
- **Effects:** status `ACTIVE`; `activated_at` is set.
- **Errors:** `ProductNotActive`, `LooseningNeedsDelay`, `DurableNonceRefused`.
- **Event:** `ProductStatusChanged`.

### `retire_product`

- **Arguments:** `product_id: u16`, `version: u16`.
- **Signer:** protocol admin, pauser or a guardian.
- **Rules:** [spec 5.1][s51]. The product is not already `RETIRED`. Retiring a `DRAFT` product is the veto of its activation. No instruction moves a product from `RETIRED` back to `ACTIVE`.
- **Effects:** status `RETIRED`. No new guarantee may use the product. Existing guarantees keep filing and paying.
- **Errors:** `InvalidParameter`, `DurableNonceRefused` (protocol admin only).
- **Event:** `ProductStatusChanged`.

### `set_protocol_config`

- **Arguments:** `params: Vec<ProtocolParam>`, 1 to 4 values, each field at most once.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. No param may loosen (see [settable parameters](configuration-and-reference.md#settable-parameters)). The whole resulting config is validated.
- **Effects:** applies the params at once.
- **Errors:** `LooseningNeedsDelay`, `DuplicateParam`, `InvalidParameter`, `DurableNonceRefused`.
- **Event:** one `ProtocolConfigUpdated` per changed field.

### `set_reserve_config`

- **Arguments:** `params: Vec<ReserveParam>`, 1 to 26 values (`MAX_CONFIG_PARAMS`), each field at most once.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51] and [spec 8][s8]. No param may loosen. The whole resulting config is validated, with the money-account owner rules. A change of `coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer` or `max_value_age_secs` needs a `refresh` in the same slot first.
- **Effects:** applies the params at once and recomputes the cached `coverage_required`.
- **Errors:** `LooseningNeedsDelay`, `DuplicateParam`, `InvalidParameter`, `FeatureNotSupported`, `RefreshRequired`, `InvalidTreasuryAccount`, `InvalidPaymentsAccount`, `DurableNonceRefused`.
- **Event:** one `ConfigUpdated` per changed field.

### `propose_operator`

- **Arguments:** `key: Pubkey`.
- **Signer:** protocol admin, plus a payer for the marker's rent.
- **Rules:** [spec 5.1][s51], [ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md). The key is set and differs from the protocol admin, the pauser and every guardian. No live proposal is pending.
- **Effects:** records the pending operator. It may accept after the config delay, for 72 h. Creates the key's `OperatorKey` marker if absent.
- **Errors:** `InvalidParameter`, `RolesNotDistinct`, `HandoverPending`, `DurableNonceRefused`.
- **Events:** `ConfigUpdated` (field `pending_operator`), `RoleProposed`.

### `accept_operator`

- **Arguments:** none.
- **Signer:** the pending operator.
- **Rules:** [spec 5.1][s51]. The config delay counted at `propose_operator` has passed and the 72 h window is open. The key is still distinct from the protocol roles and owns neither the treasury nor the payments account.
- **Effects:** the key becomes `ReserveConfig.operator`; the pending key is cleared.
- **Errors:** `NoPendingHandover`, `HandoverNotReady`, `HandoverExpired`, `RolesNotDistinct`, `InvalidTreasuryAccount`, `InvalidPaymentsAccount`.
- **Events:** `ConfigUpdated`, `RoleAccepted`.

### `cancel_pending_operator`

- **Arguments:** none.
- **Signer:** protocol admin, or a guardian as a veto. The pauser may not; it clears a pending operator with `revoke_operator`.
- **Rules:** [spec 5.1][s51]. A pending operator exists.
- **Effects:** clears the pending operator.
- **Errors:** `NoPendingHandover`, `DurableNonceRefused` (protocol admin only).
- **Events:** `ConfigUpdated`, `HandoverCancelled`.

### `propose_role`

- **Arguments:** `role: u8`, `key: Pubkey`. The only accepted role is `ROLE_PAUSER` (2).
- **Signer:** protocol admin. Remaining account: the key's `OperatorKey` marker address, which must not exist.
- **Rules:** [spec 5.1][s51]. No pauser is set: proposing over a set pauser is a loosening, and the set pauser is first removed with `propose_config_change` (`RevokePauser`). The key differs from the protocol admin and the guardians and has never been an operator key. No live proposal is pending.
- **Effects:** records the pending pauser. It may accept at once, for 72 h.
- **Errors:** `InvalidParameter`, `LooseningNeedsDelay`, `RolesNotDistinct`, `HandoverPending`, `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated`, `ProtocolRoleProposed`.

### `accept_role`

- **Arguments:** `role: u8`, `ROLE_PAUSER` (2) only.
- **Signer:** the pending pauser. Remaining account: its `OperatorKey` marker address.
- **Rules:** [spec 5.1][s51]. The 72 h window is open and the key rules of `propose_role` still hold.
- **Effects:** the key becomes `ProtocolConfig.pauser`.
- **Errors:** `InvalidParameter`, `NoPendingHandover`, `HandoverExpired`, `RolesNotDistinct`.
- **Events:** `ProtocolConfigUpdated`, `ProtocolRoleAccepted`.

### `propose_admin`

- **Arguments:** `key: Pubkey`.
- **Signer:** protocol admin. Remaining account: the key's `OperatorKey` marker address.
- **Rules:** [spec 5.1][s51]. The key is set, differs from the pauser and the guardians and has never been an operator key. No live proposal is pending.
- **Effects:** records the pending protocol admin. It may accept from 24 h later (`ADMIN_HANDOVER_DELAY_SECS`), for 72 h.
- **Errors:** `InvalidParameter`, `RolesNotDistinct`, `HandoverPending`, `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated`, `ProtocolRoleProposed` (with `ready_at` and `expires_at`).

### `accept_admin`

- **Arguments:** none.
- **Signer:** the pending protocol admin. Remaining account: its `OperatorKey` marker address.
- **Rules:** [spec 5.1][s51]. The 24 h wait has passed and the 72 h window is open. The key rules of `propose_admin` still hold.
- **Effects:** the key becomes `ProtocolConfig.admin`. A pending pauser is cleared. A reserve's pending operator is not.
- **Errors:** `NoPendingHandover`, `HandoverNotReady`, `HandoverExpired`, `RolesNotDistinct`, `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated`, `ProtocolRoleAccepted`.

### `cancel_pending`

- **Arguments:** `role: u8`, `ROLE_PAUSER` (2) or `ROLE_ADMIN` (3). It does not take the operator; use `cancel_pending_operator`.
- **Signer:** protocol admin for either role. The pauser or a guardian for `ROLE_ADMIN` only, as a veto.
- **Rules:** [spec 5.1][s51]. A handover of that role is pending.
- **Effects:** clears the pending key.
- **Errors:** `InvalidParameter`, `NoPendingHandover`, `DurableNonceRefused` (protocol admin only).
- **Events:** `ProtocolConfigUpdated`, `ProtocolHandoverCancelled`.

### `set_guardians`

- **Arguments:** `guardians: [Pubkey; 3]`. The default key is an empty slot.
- **Signer:** protocol admin. Remaining accounts: the `OperatorKey` marker address of each set guardian.
- **Rules:** [spec 5.1][s51]. It only fills empty slots: a slot that holds a key must keep it. Removing or replacing a guardian goes through `propose_config_change` (`Guardian`). Guardians differ from each other, the protocol admin and the pauser, and have never been operator keys.
- **Effects:** writes the three slots.
- **Errors:** `LooseningNeedsDelay`, `RolesNotDistinct`, `InvalidParameter`, `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated` per changed slot, `GuardiansUpdated`.

### `revoke_pauser`

- **Arguments:** none.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. It refuses while a pauser is set: removing a set pauser goes through `propose_config_change` (`RevokePauser`).
- **Effects:** clears a pending pauser.
- **Errors:** `LooseningNeedsDelay`, `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated` (if a pending pauser was cleared), `PauserRevoked`.

### `propose_destination`

- **Arguments:** `kind: u8`: `DEST_PAYMENTS` (1), `DEST_TREASURY` (2), `DEST_RENT_COLLECTOR` (3), `DEST_COMPLIANCE` (4) or `DEST_CUSTODY` (5). The new key is the `new_account` account. Kind 5 takes the external slot as a remaining account.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. Kinds 1 and 2: a plain token account of the settlement asset (no delegate, no close authority, not frozen), not owned by the vault authority, the capital wallet or the operator, and not the other money account. Kinds 3 and 4: not the default key and not an account of this program. Kind 4 also: owned by the system program and never an operator key. Kind 5: a plain token account of the settlement asset, not owned by the vault authority, the operator, the capital wallet, the protocol admin, the pauser or a guardian, and not the payments or treasury account. No live proposal of that kind is pending.
- **Effects:** records the pending key. It may be activated 48 h later (`DESTINATION_DELAY_SECS`), for 72 h. Until then every flow keeps the current account.
- **Errors:** `InvalidParameter`, `InvalidPaymentsAccount`, `InvalidTreasuryAccount`, `InvalidCustodyAccount`, `InvalidMint`, `AssetSlotMismatch`, `RolesNotDistinct`, `DestinationPending`, `DurableNonceRefused`.
- **Events:** kinds 1, 2 and 5: `ConfigUpdated`, `DestinationProposed`. Kinds 3 and 4: `ProtocolConfigUpdated`, `ProtocolDestinationProposed`.

### `activate_pending_destination`

- **Arguments:** `kind: u8`. Kind 5 takes the external slot as a remaining account.
- **Signer:** anyone.
- **Rules:** [spec 5.1][s51]. A destination of that kind is pending, `new_account` is the pending key, the delay has passed and the 72 h window is open. The checks of `propose_destination` run again on the current state.
- **Effects:** installs the key and clears the pending one.
- **Errors:** `NoPendingDestination`, `DestinationNotReady`, `HandoverExpired`, `InvalidParameter`, and the account errors of `propose_destination`.
- **Events:** `ConfigUpdated`, `DestinationActivated`, or `ProtocolConfigUpdated`, `ProtocolDestinationActivated`.

### `cancel_pending_destination`

- **Arguments:** `kind: u8`. Kind 5 takes the external slot as a remaining account.
- **Signer:** protocol admin, pauser or a guardian.
- **Rules:** [spec 5.1][s51]. A destination of that kind is pending.
- **Effects:** clears the pending key.
- **Errors:** `NoPendingDestination`, `InvalidParameter`, `AssetSlotMismatch`, `DurableNonceRefused` (protocol admin only).
- **Events:** `ConfigUpdated`, `DestinationCancelled`, or `ProtocolConfigUpdated`, `ProtocolDestinationCancelled`.

### `set_allowlist_root`

- **Arguments:** `root: [u8; 32]`, the Merkle root of the wallets allowed to request deposits.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. A zero root allows nobody.
- **Effects:** writes `investor_allowlist_root` at once.
- **Errors:** `DurableNonceRefused`.
- **Events:** `ConfigUpdated`, `AllowlistRootUpdated`.

### `clear_fulfil_halt`

- **Arguments:** `nav_bounds: NavBounds { min, max }`, NAV per share at scale `10^9`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. `min <= max`. A halt is set. The `reserve` account is not frozen. The published NAV lies within the bounds.
- **Effects:** clears `fulfil_halted`, sets `nav_per_share` and the guard's baseline to the current NAV and resets `inflow_nav` to 0.
- **Errors:** `InvalidParameter`, `ReserveFrozen`, `NavOutOfBounds`, `DurableNonceRefused`.
- **Event:** `FulfilHaltCleared`.

### `pause`

- **Arguments:** none.
- **Signer:** pauser, protocol admin or a guardian.
- **Rules:** [spec 5.1][s51]. No delay and no nonce check.
- **Effects:** sets the protocol-wide pause flag.
- **Errors:** none beyond the common ones.
- **Events:** `ProtocolConfigUpdated` (field `paused`), `Paused`.

### `unpause`

- **Arguments:** none.
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51].
- **Effects:** clears the pause flag.
- **Errors:** `DurableNonceRefused`.
- **Events:** `ProtocolConfigUpdated`, `Unpaused`.

### `revoke_operator`

- **Arguments:** none.
- **Signer:** pauser, protocol admin or a guardian ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)).
- **Rules:** [spec 5.1][s51]. No delay and no nonce check.
- **Effects:** sets the reserve's operator to the default key and clears its pending operator. Operator instructions fail until a new operator is appointed with `propose_operator` and `accept_operator`. A pending pauser is left alone.
- **Errors:** none beyond the common ones.
- **Events:** `ConfigUpdated`, `OperatorRevoked`.

### `approve_claim`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`, `amount: u64`, `expected_revision: u16`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.4][s54], [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md). The filing is `FILED`. `amount` is positive and equals the filing's provision. `expected_revision` equals the filing's revision, which is always 0 in this program.
- **Effects:** writes `approved_amount` and `approved_at`. A second approval restarts the clock. Moves no tokens and reads no cap.
- **Errors:** `ClaimNotFiled`, `InvalidParameter`, `ExpectedAmountMismatch`, `ClaimRevisionMismatch`, `DurableNonceRefused`.
- **Event:** `ClaimApproved { agency_key, agency_seq, leg, notice_ref_hash, amount, revision, previous_amount, max_claim_per_call }`.

### `open_agency_book`

- **Arguments:** `agency_key: [u8; 16]`.
- **Signer:** operator, plus a payer.
- **Rules:** [spec 5.2][s52]. The key is not all zeros. One book per agency and reserve: a second open fails because the account exists.
- **Effects:** creates the `AgencyBook`; `VaultState.books_opened` rises by one.
- **Errors:** `InvalidParameter`.
- **Event:** `AgencyBookOpened`.

### `register_guarantee`

- **Arguments:** `args: RegisterGuaranteeArgs { agency_key, agency_seq, guarantee_id, product_id, product_version, risk_band, refs_root, covers: [u64; 4] }`.
- **Signer:** operator, plus a payer. Accounts include the protocol config, the agency book and the product.
- **Rules:** [spec 5.2][s52]. `agency_seq` is the book's next sequence. Not paused, not in the sandbox, normal mode and covered, `reserve` not frozen. The product is `ACTIVE`, its bit is in the reserve's `product_mask`, and `risk_band` lies in the reserve's band range. An unused leg has no cover and the total is positive. The total fits `max_cover_per_guarantee`. Required coverage after the registration fits the stable assets. The agency's exposure limit and the reserve's 31-day new-cover budget hold when set.
- **Effects:** creates the `Guarantee` in `ACTIVE`, updates the book and the state, and starts the 60-day approval rule of `pay_claim` from the registration.
- **Errors:** `AgencySeqMismatch`, `Paused`, `ReserveSandboxed`, `UnderCovered`, `ReserveFrozen`, `ProductNotActive`, `NotEligible`, `InvalidParameter`, `GuaranteeCapExceeded`, `InsufficientFreeCapital`, `AgencyExposureLimitExceeded`, `NewCoverBudgetExceeded`.
- **Events:** `GuaranteeRegistered`, `GuaranteeState`.

### `adjust_cover`

- **Arguments:** `args: AdjustCoverArgs { agency_key, agency_seq, covers: [u64; 4], refs_root }`. The covers are the new absolute values.
- **Signer:** operator, plus a payer.
- **Rules:** [spec 5.2][s52], [ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md). No adjustment is pending. The product allows adjustments. After the first adjustment, the call falls in the product's anniversary window, once per window. The entry checks of `register_guarantee` hold. The guarantee is `ACTIVE` with no open claim and nothing paid. The effective cap (the lower of the reserve's `max_cover_adjust_bps` and the protocol ceiling) is above 0 and still dated. Each leg rises by at most the cap, none falls and the total rises. The per-guarantee cap and the coverage post-condition hold.
- **Effects:** creates the `PendingAdjustment`. The covers do not move yet.
- **Errors:** `AdjustmentPending`, `CoverAdjustmentOff`, `CoverAdjustTooSoon`, `CoverAdjustmentCapExpired`, `CoverAdjustmentOutOfBounds`, `GuaranteeNotActive`, `OpenClaims`, `GuaranteeHasPayments`, `GuaranteeCapExceeded`, `InsufficientFreeCapital`, and the entry errors of `register_guarantee`.
- **Events:** `CoverAdjustmentProposed`, `GuaranteeState`.

### `finalize_cover_adjustment`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`.
- **Signer:** anyone.
- **Rules:** [spec 5.2][s52]. The product's `adjust_delay_secs` has passed since the proposal and its `adjust_proposal_lifetime_secs` has not. Every rule of `adjust_cover` except the window is checked again on the current state. The agency's exposure limit and the new-cover budget count the increase.
- **Effects:** writes the new covers and `refs_root`, updates the book and the state, and closes the `PendingAdjustment` to its payer.
- **Errors:** `AdjustmentNotReady`, `AdjustmentExpired`, `AgencyExposureLimitExceeded`, `NewCoverBudgetExceeded`, and the errors of `adjust_cover`.
- **Events:** `CoverAdjusted`, `GuaranteeState`.

### `cancel_cover_adjustment`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`.
- **Signer:** operator, pauser or a guardian.
- **Rules:** [spec 5.2][s52]. An adjustment is pending.
- **Effects:** drops the proposal and closes the `PendingAdjustment` to its payer. It can be proposed again in the same window.
- **Errors:** `AdjustmentNotReady`.
- **Events:** `CoverAdjustmentCancelled`, `GuaranteeState`.

### `record_liability_end`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `reason: u8`, `ts: u32`.
- **Signer:** operator.
- **Rules:** [spec 5.2][s52]. The guarantee is `ACTIVE`, `ENDING` or `ENDED`. `reason` (1 to 7) is defined by the product. For a guarantor-notice reason the end is now plus the product's notice period and `ts` is ignored. Otherwise `ts` is in the past. The end only moves earlier.
- **Effects:** writes the liability end and its reason, marks the asset as returned when the reason says so, and sets the status to `ENDING` (end in the future) or `ENDED`. The claims tail starts.
- **Errors:** `GuaranteeNotActive`, `InvalidParameter`, `ClaimsTailNotSet`.
- **Events:** `LiabilityEnded`, `GuaranteeState`.

### `amend_refs`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `expected_refs_root: [u8; 32]`, `new_refs_root: [u8; 32]`, `reason: u8` (1 to 4).
- **Signer:** operator.
- **Rules:** [spec 5.2][s52]. The guarantee is not `CLOSED`, no cover adjustment is pending, and `expected_refs_root` is the current root.
- **Effects:** replaces the guarantee's `refs_root`. No cover and no money moves.
- **Errors:** `InvalidParameter`, `InvalidGuaranteeStatus`, `AdjustmentPending`, `RefsRootMismatch`.
- **Events:** `RefsAmended`, `GuaranteeState`.

### `close_guarantee`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `reason: u8`: `CLOSE_RELEASED` (1) or `CLOSE_VOID` (2).
- **Signer:** operator.
- **Rules:** [spec 5.2][s52]. No claim is open. `VOID` only from `ACTIVE` with nothing paid. `RELEASED` from `EXHAUSTED`, or from `ENDING` or `ENDED` once the claims tail has ended. `ACTIVE` to `RELEASED` is refused. A pending cover adjustment is passed and dropped with the close.
- **Effects:** status `CLOSED`; releases the remaining cover from the book and the state. A close is final.
- **Errors:** `InvalidParameter`, `OpenClaims`, `GuaranteeHasPayments`, `ClaimsTailOpen`, `InvalidGuaranteeStatus`, `AdjustmentPending`.
- **Events:** `CoverAdjustmentCancelled` (if one was pending), `GuaranteeClosed`, `GuaranteeState`.

### `contribute_fees`

- **Arguments:** `invoice_ref_hash: [u8; 32]`, `amount: u64`.
- **Signer:** operator, who owns the source token account, plus a payer.
- **Rules:** [spec 5.3][s53]. `amount` is positive. Shares exist beyond the locked minimum. One receipt per invoice: a second contribution of the same reference fails because the account exists.
- **Effects:** sends the take, `floor(amount × fee_take_bps / 10,000)`, to the treasury account and the rest to `reserve`. NAV rises and no shares are minted. Creates an `IncomeReceipt` of kind `FEE`.
- **Errors:** `InvalidParameter`, `NoSharesOutstanding`, `InvalidMint`, `InvalidTreasuryAccount`, `InvalidTokenProgram`.
- **Event:** `FeesContributed`.

### `sweep_income`

- **Arguments:** `income_ref_hash: [u8; 32]`, `period: u32` (a month as `YYYYMM`), `amount: u64`.
- **Signer:** operator, plus a payer.
- **Rules:** [spec 5.3a][s53a]. `amount` is positive and at most the income inbox balance. `period` is a valid month. Shares exist beyond the locked minimum. The inbox is the vault authority's associated token account and is not frozen. One receipt per reference.
- **Effects:** moves `amount` from the income inbox to `reserve` with no take. NAV rises. Creates an `IncomeReceipt` of kind `ISSUER_STATEMENT`.
- **Errors:** `InvalidParameter`, `NoSharesOutstanding`, `InvalidIncomeSource`, `IncomeExceedsInbox`, `ReserveFrozen`, `PostCpiCheckFailed`.
- **Event:** `IncomeSwept`.

### `file_claim`

- **Arguments:** `args: FileClaimArgs { agency_key, agency_seq, leg, category, amount, notice_ref_hash, accrued_until_ts, request_complete_ts, debt_calc_hash }`.
- **Signer:** operator, plus a payer.
- **Rules:** [spec 5.4][s54]. The guarantee is `ACTIVE`, or `ENDING` or `ENDED` within its claims tail. `leg` is 1 to 4. The product allows `category` on that leg. `amount` is positive, `debt_calc_hash` is not zero and `accrued_until_ts` is set. The product's accrual and asset-return rules for the category hold. `amount` fits the leg's cover that is neither paid nor provisioned. The reserve's `max_open_provisions` holds when set.
- **Effects:** creates the `ClaimFiling` in `FILED` and books the provision on the leg, the book and the state. NAV falls by the provision at once.
- **Errors:** `GuaranteeNotActive`, `InvalidParameter`, `CategoryNotAllowed`, `ClaimsTailEnded`, `AccruedAfterLiabilityEnd`, `AssetNotReturned`, `ExceedsRemainingCover`, `OpenProvisionsCapExceeded`.
- **Events:** `ClaimFiled`, `GuaranteeState`.

### `pay_claim`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`, `expected_amount: u64`.
- **Signer:** operator.
- **Rules:** [spec 5.4][s54], [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md). The filing is `FILED` and `expected_amount` equals its provision. Above `max_claim_per_call` the filing needs an approval of that exact amount. A filing made within 60 days of the registration, or of the proposal of the last cover adjustment, needs an approval at any amount. A payment that keeps the last 31 UTC days within `max_claim_per_period` pays. One that does not fit needs an approval and pays only once the config delay has passed since `approved_at`. The destination is the reserve's payments account. The tracked balance covers the amount. No pause, mode or coverage check.
- **Effects:** transfers the provision to the payments account, marks the filing `PAID`, releases the provision and adds the payment to the 31-day window. The guarantee becomes `EXHAUSTED` when every leg is paid in full. The agency book is lowered without ever refusing the payment.
- **Errors:** `ClaimNotFiled`, `ExpectedAmountMismatch`, `ExceedsRemainingCover`, `ClaimCallCapExceeded`, `ClaimNeedsApproval`, `ClaimPeriodCapExceeded`, `ApprovalNotReady`, `InvalidPaymentsAccount`, `InsufficientLiquidBalance`, `ReserveFrozen`.
- **Events:** `ClaimPaid`, `AgencyBookDrift` (only if a book total was clamped), `GuaranteeState`.

### `settle_payout`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`, `settlement_hash: [u8; 32]`.
- **Signer:** operator.
- **Rules:** [spec 5.4][s54]. The filing is `PAID`. `settlement_hash` is not zero.
- **Effects:** status `SETTLED`; stores the hash. The program sets no deadline.
- **Errors:** `PayoutAlreadySettled`, `ClaimNotPaid`, `InvalidParameter`.
- **Event:** `PayoutSettled`.

### `record_late_settlement`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`, `settlement_hash: [u8; 32]`.
- **Signer:** operator.
- **Rules:** [spec 5.4][s54]. The filing's address holds no account, so a live filing settles through `settle_payout` only. `settlement_hash` is not zero.
- **Effects:** none beyond the event.
- **Errors:** `FilingStillOpen`, `InvalidParameter`.
- **Event:** `LateSettlementRecorded`.

### `request_deposit`

- **Arguments:** `assets: u64`, `min_shares_out: u64` (the owner's price limit, 0 for none), `eligibility: Eligibility` (`Merkle { proof }`).
- **Signer:** the owner, who also owns the source token account and pays the request's rent.
- **Rules:** [spec 5.5][s55]. Not paused. Deposits are not stopped on the reserve. The owner is on the allowlist. `assets` lies between `min_request` and `max_request`.
- **Effects:** moves `assets` into `pending_deposits` and creates the `DepositRequest` at the next queue sequence.
- **Errors:** `Paused`, `DepositsStopped`, `NotAllowlisted`, `RequestTooSmall`, `RequestTooLarge`, `InvalidMint`.
- **Event:** `DepositRequested`.

### `cancel_deposit`

- **Arguments:** none.
- **Signer:** the owner, or the protocol admin.
- **Rules:** [spec 5.5][s55]. The owner cancels a pending request or collects a parked one. The protocol admin parks a pending request: status `CANCELLED`, nothing moves.
- **Effects:** owner: refunds the escrow to the owner's associated token account and closes the request. Protocol admin: the escrow stays owed to the owner, who alone collects it.
- **Errors:** `InvalidRequestStatus`, `DurableNonceRefused` (protocol admin only).
- **Event:** `DepositCancelled` (owner) or `DepositParked` (protocol admin).

### `fulfil_deposits`

- **Arguments:** `count: u8` (1 to 8), `nav_bounds: NavBounds { min, max }`. Remaining accounts: the external slot if the reserve has one, then the request PDAs from the queue head, in order.
- **Signer:** protocol admin.
- **Rules:** [spec 5.5][s55]. Not paused. Deposits not stopped. No halt, the reserve not underwater, and no NAV move beyond the guard's bound. Each fill's conversion NAV lies within `nav_bounds`. The batch stops at a request that would mint no shares or that misses its price limit. Total assets at par plus the batch stay within `max_tvl`. Allowed while the reserve is under-covered. On a reserve with an external slot: no change that can raise its counted value is pending (`ExternalRaisePending`), and its whole booked value counts at par (`ExternalValueStale`, `ExternalMarkedDown`, `ExternalCapExceeded`).
- **Effects:** marks requests `FULFILLED` in strict queue order, moves their escrow into `reserve`, raises `shares_outstanding` and re-anchors the NAV-move guard.
- **Errors:** `InvalidParameter`, `Paused`, `DepositsStopped`, `FulfilHalted`, `ReserveUnderwater`, `NavOutOfBounds`, `RequestTooSmall`, `PriceLimitNotMet`, `TvlCapExceeded`, `QueueOrderViolation`, `ReserveFrozen`, `AssetSlotMismatch`, `ExternalRaisePending`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalCapExceeded`, `FeatureNotSupported`, `DurableNonceRefused`.
- **Events:** `DepositFilled` per fill, `DepositsFulfilled`.

### `claim_shares`

- **Arguments:** none.
- **Signer:** the owner.
- **Rules:** [spec 5.5][s55]. The request is `FULFILLED`.
- **Effects:** mints the request's shares to the owner's associated token account and closes the request, with the rent going to the owner.
- **Errors:** `InvalidRequestStatus`.
- **Event:** `SharesClaimed`.

### `request_redeem`

- **Arguments:** `shares: u64`, `min_assets_out: u64` (the owner's price limit, 0 for none), `eligibility: Eligibility`.
- **Signer:** the owner, who also owns the share account. A delegate is refused.
- **Rules:** [spec 5.5][s55]. Not paused. A wallet that holds shares is not checked against the allowlist. The value at the current NAV lies between `min_request` and `max_request`. Below the minimum, only an exit of the balance is accepted ([Math reference](math-reference.md#caps)).
- **Effects:** moves `shares` into `pending_redemptions` and creates the `RedeemRequest` at the next queue sequence.
- **Errors:** `Paused`, `NotAllowlisted`, `InvalidParameter`, `RequestTooSmall`, `RequestTooLarge`, `InvalidMint`.
- **Event:** `RedeemRequested`.

### `cancel_redeem`

- **Arguments:** none.
- **Signer:** the owner, or the protocol admin.
- **Rules:** [spec 5.5][s55]. The owner cancels a pending request or collects a parked one. The protocol admin parks a pending request: status `CANCELLED`, nothing moves.
- **Effects:** owner: returns the escrowed shares to the owner's associated token account and closes the request. Protocol admin: the shares stay owed to the owner.
- **Errors:** `InvalidRequestStatus`, `DurableNonceRefused` (protocol admin only).
- **Event:** `RedeemCancelled` (owner) or `RedeemParked` (protocol admin).

### `fulfil_redeems`

- **Arguments:** `count: u8` (1 to 8), `max_assets: u64`, `nav_bounds: NavBounds { min, max }`. Remaining accounts: the external slot if the reserve has one, then the request PDAs from the queue head, in order.
- **Signer:** protocol admin.
- **Rules:** [spec 5.5][s55]. Not paused. Normal mode and covered. No halt, not underwater, no NAV move beyond the guard's bound. Whole fills only, each at its own NAV within `nav_bounds`. Each fill fits the smallest of what is left of `max_assets`, the free capital and the liquid budget. While the external slot has a booked value, the liquid budget keeps the settlement floor back ([Math reference](math-reference.md#settlement-floor)). The batch stops at a head worth nothing or one that misses its price limit. A call that fills nothing fails.
- **Effects:** marks requests `FILLED` in strict queue order, burns their shares, moves the assets from `reserve` to `claims` and re-anchors the NAV-move guard.
- **Errors:** `InvalidParameter`, `Paused`, `UnderCovered`, `FulfilHalted`, `ReserveUnderwater`, `NavOutOfBounds`, `RequestTooSmall`, `InsufficientFreeCapital`, `InsufficientLiquidBalance`, `PriceLimitNotMet`, `QueueOrderViolation`, `ReserveFrozen`, `AssetSlotMismatch`, `FeatureNotSupported`, `DurableNonceRefused`.
- **Events:** `RedeemFilled` per fill, `RedeemsFulfilled`.

### `claim_assets`

- **Arguments:** none.
- **Signer:** the owner.
- **Rules:** [spec 5.5][s55]. The request is `FILLED`.
- **Effects:** pays the request's assets from `claims` to the owner's associated token account and closes the request.
- **Errors:** `InvalidRequestStatus`.
- **Event:** `AssetsClaimed`.

### `advance_queue_head`

- **Arguments:** `queue: u8`: `QUEUE_DEPOSIT` (1) or `QUEUE_REDEEM` (2). `max: u8`, the most remaining accounts to read.
- **Signer:** anyone.
- **Rules:** [spec 5.8][s58]. The head moves over a request that is closed or no longer pending. It stops at the first pending request.
- **Effects:** moves the head of one queue. Moves no tokens.
- **Errors:** `InvalidParameter`, `QueueOrderViolation`.
- **Event:** `QueueHeadsAdvanced`.

### `refresh`

- **Arguments:** none.
- **Signer:** anyone.
- **Rules:** [spec 5.8][s58], [spec 6][s6], [spec 7][s7]. On a reserve with an external slot, that account comes first in the remaining accounts. A reserve with more than one slot fails closed.
- **Effects:** values the external slot into the cached totals, reports frozen reserve token accounts, recomputes and stores `coverage_required`, `nav_per_share` and `mode`, and runs the NAV-move guard against its baseline. A move beyond the bound sets `fulfil_halted`. It never moves the baseline.
- **Errors:** `AssetSlotMismatch`, `FeatureNotSupported`.
- **Events:** `ReserveFrozenDetected` per frozen account, `FulfilHaltRaised`, `ModeChanged`, `StateRefreshed`.

### `close_claim_filing`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`. The filing is found by its stored notice reference.
- **Signer:** anyone. The caller earns nothing.
- **Rules:** [spec 5.9][s59]. The rent collector is set. Reclaim is on for the reserve (`close_delay_secs` not 0, the reclaim bit of `disabled_ops` clear). The guarantee is `CLOSED` for longer than `close_delay_secs`. The filing is `SETTLED` or `WITHDRAWN`, or `PAID` with `settle_grace_secs` also passed.
- **Effects:** closes the filing, sends its rent to the rent collector and folds its final hash into `closed_history_root`.
- **Errors:** `RentCollectorNotSet`, `ReclaimDisabled`, `GuaranteeNotClosed`, `CloseDelayNotElapsed`, `FilingNotClosable`.
- **Events:** `ClaimFilingFinalized`, `GuaranteeState`.

### `close_guarantee_account`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`.
- **Signer:** anyone.
- **Rules:** [spec 5.9][s59]. The reclaim rules of `close_claim_filing` hold. No filing of the guarantee is left and no cover adjustment is pending.
- **Effects:** closes the guarantee, sends its rent to the rent collector and folds its final hash into `closed_history_root`.
- **Errors:** `RentCollectorNotSet`, `ReclaimDisabled`, `GuaranteeNotClosed`, `CloseDelayNotElapsed`, `LiveFilings`, `AdjustmentPending`, `InvalidParameter`.
- **Event:** `GuaranteeFinalized`.

### `withdraw_excess_rent`

- **Arguments:** none. The account to sweep is the `target` account.
- **Signer:** anyone.
- **Rules:** [spec 5.9][s59]. The rent collector is set. The target is a `ProtocolConfig`, `ReserveConfig`, `VaultState`, `Product`, `AgencyBook`, `IncomeReceipt`, `Guarantee`, `ClaimFiling`, `ExternalSlot` or `OperatorKey` of this program that holds lamports above its rent-exempt minimum.
- **Effects:** moves the excess lamports to the rent collector.
- **Errors:** `RentCollectorNotSet`, `InvalidParameter`.
- **Event:** `RentWithdrawn`, the one event with no sequence number.

### `veto_approval`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`.
- **Signer:** pauser or a guardian. The protocol admin may not.
- **Rules:** [spec 5.4][s54], [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md). The filing is `FILED` and holds an approval. No nonce check.
- **Effects:** clears `approved_amount` and `approved_at`. The filing stays `FILED` with its provision. The protocol admin may approve it again, which restarts the delay.
- **Errors:** `ClaimNotFiled`, `ClaimNotApproved`.
- **Event:** `ClaimApprovalVetoed`.

### `withdraw_filing`

- **Arguments:** `agency_key: [u8; 16]`, `agency_seq: u32`, `notice_ref_hash: [u8; 32]`, `amount: u64`, `expected_revision: u16`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.4][s54]. The checks of `approve_claim`: the filing is `FILED`, `amount` equals its provision and `expected_revision` its revision.
- **Effects:** status `WITHDRAWN`; releases exactly the provision from the leg, the book and the state. Nothing is paid and no tokens move.
- **Errors:** `ClaimNotFiled`, `InvalidParameter`, `ExpectedAmountMismatch`, `ClaimRevisionMismatch`, `DurableNonceRefused`.
- **Events:** `ClaimWithdrawn`, `GuaranteeState`.

### `set_agency_exposure_limit`

- **Arguments:** `agency_key: [u8; 16]`, `limit: u64` (0 is off).
- **Signer:** protocol admin.
- **Rules:** [spec 5.1][s51]. A first limit or a lower one applies at once, even below the agency's current exposure. Raising a limit or turning it off goes through `propose_config_change` (`AgencyExposureLimit`).
- **Effects:** writes `AgencyBook.exposure_limit`. Existing guarantees are not touched.
- **Errors:** `LooseningNeedsDelay`, `DurableNonceRefused`.
- **Event:** `AgencyExposureLimitSet`.

### `propose_config_change`

- **Arguments:** `target: Pubkey` (the `ReserveConfig` or the `ProtocolConfig`), `params: Vec<PendingParam>`, 1 to 8 values (`MAX_PENDING_PARAMS`).
- **Signer:** protocol admin, plus a payer who gets the rent back.
- **Rules:** [spec 5.1][s51]. A reserve target takes `Reserve` params, one `AgencyExposureLimit` and at most one each of `ExternalGain`, `ExternalBounds` and `ExternalMarkdown`; with any of those three the external slot is the one remaining account. A protocol target takes `Protocol`, `Guardian` and `RevokePauser` params. A `Guardian` or `RevokePauser` param stands alone in its proposal. The change is validated on a copy of the config. One change per target can be pending.
- **Effects:** creates the `PendingConfigChange`. It may be activated after the config delay, for 72 h. A change that can raise the external slot's counted value sets its pending-raise flag, which stops deposit fills.
- **Errors:** `InvalidParameter`, `DuplicateParam`, `VetoerChangeMustStandAlone`, `StaleRoleTarget`, `RolesNotDistinct`, `AssetSlotMismatch`, `ExternalRaiseLimitExceeded`, `ExternalMarkdownChanged`, `DurableNonceRefused`.
- **Event:** `ConfigChangeProposed` or `ProtocolConfigChangeProposed`, which carry the params.

### `activate_config_change`

- **Arguments:** none. Accounts include the agency book for an `AgencyExposureLimit` param and, as a remaining account, the new key's `OperatorKey` marker address for a `Guardian` param or the external slot for an external-slot param.
- **Signer:** anyone.
- **Rules:** [spec 5.1][s51]. The delay has passed and the 72 h window is open. Every check of `set_reserve_config` or `set_protocol_config` runs again. A role param still finds the key it removes in place.
- **Effects:** applies the change and closes the `PendingConfigChange` to its payer. With an external-slot param it also clears the pending-raise flag and values the slot again.
- **Errors:** `ConfigChangeNotReady`, `HandoverExpired`, `StaleRoleTarget`, `RolesNotDistinct`, `RefreshRequired`, `AssetSlotMismatch`, `ExternalRaiseLimitExceeded`, `ExternalMarkdownChanged`, and the errors of the two setters.
- **Events:** `ConfigUpdated` or `ProtocolConfigUpdated` per changed field; `AgencyExposureLimitSet`, `PauserRevoked`, `GuardiansUpdated`, `ExternalValuePosted`, `ExternalBoundsSet` or `ExternalMarkdownSet` where they apply; then `ConfigChangeActivated` or `ProtocolConfigChangeActivated`.

### `cancel_config_change`

- **Arguments:** none.
- **Signer:** protocol admin, pauser or a guardian. Anyone once the change has expired.
- **Rules:** [spec 5.1][s51]. A pauser or guardian that the change removes may not cancel it; the others may.
- **Effects:** closes the `PendingConfigChange` to its payer. If it holds an external-slot param, the slot is the one remaining account and its pending-raise flag is cleared.
- **Errors:** `CannotVetoOwnRemoval`, `AssetSlotMismatch`.
- **Event:** `ConfigChangeCancelled` or `ProtocolConfigChangeCancelled`.

### `skim`

- **Arguments:** `account: u8`: `SKIM_RESERVE` (0), `SKIM_PENDING_DEPOSITS` (1) or `SKIM_CLAIMS` (2).
- **Signer:** anyone.
- **Rules:** [spec 5.3b][s53b]. The named account holds more than its tracked total. Neither it nor `unsolicited` is frozen.
- **Effects:** moves the untracked surplus into `unsolicited`. No tracked total changes.
- **Errors:** `InvalidParameter`, `NothingToSkim`, `ReserveFrozen`, `PostCpiCheckFailed`.
- **Event:** `UnsolicitedSkimmed`.

### `classify_unsolicited`

- **Arguments:** `amount: u64`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.3b][s53b]. `amount` is positive and at most the income inbox balance. The program cannot see issuer statements, so sweeping them first is an operating rule.
- **Effects:** moves `amount` from the income inbox to `unsolicited`.
- **Errors:** `InvalidParameter`, `InvalidIncomeSource`, `IncomeExceedsInbox`, `ReserveFrozen`, `PostCpiCheckFailed`, `DurableNonceRefused`.
- **Event:** `UnsolicitedClassified`.

### `book_unsolicited`

- **Arguments:** `amount: u64`, `ref_hash: [u8; 32]`, `kind: u8`: `INCOME_KIND_UNSOLICITED` (2) or `INCOME_KIND_BACKSTOP` (3).
- **Signer:** protocol admin, plus a payer.
- **Rules:** [spec 5.3b][s53b]. `amount` is positive and at most the `unsolicited` balance. An `UNSOLICITED` booking needs shares beyond the locked minimum. A `BACKSTOP` booking is accepted at the locked minimum. One receipt per reference.
- **Effects:** moves `amount` from `unsolicited` into `reserve` as a verified inflow: no take, no shares. Creates an `IncomeReceipt` at the `"unasked"` seed.
- **Errors:** `InvalidIncomeKind`, `InvalidParameter`, `NoSharesOutstanding`, `UnsolicitedExceedsBalance`, `ReserveFrozen`, `PostCpiCheckFailed`, `DurableNonceRefused`.
- **Event:** `UnsolicitedBooked`.

### `return_unsolicited`

- **Arguments:** `source: UnsolicitedSource` (`Unsolicited`, `PendingRedemptionsSurplus`, `Foreign` or `Lamports`), `amount: u64`, `ref_hash: [u8; 32]` (names the original transfer). There is no destination argument.
- **Signer:** protocol admin.
- **Rules:** [spec 5.3b][s53b]. Money goes only to `ProtocolConfig.compliance_account`, or to a token account it owns. The `to` account is left out only to burn surplus shares, with source `PendingRedemptionsSurplus`. `amount` is at most the source's untracked balance. A `Foreign` mint is a classic SPL Token mint that is neither the settlement asset nor the share mint, and none is returned while the reserve has an asset slot (`FeatureNotSupported`). Never from `reserve` or the income inbox. A burn needs a `refresh` in the same slot and leaves at least `LOCKED_MIN_SHARES` outstanding.
- **Effects:** transfers the tokens or lamports, or burns the shares. A burn lowers `shares_outstanding` and credits the NAV-move guard.
- **Errors:** `InvalidParameter`, `ComplianceAccountNotSet`, `InvalidReturnSource`, `InvalidMint`, `InvalidTokenProgram`, `UnsolicitedExceedsBalance`, `ReserveFrozen`, `FeatureNotSupported`, `RefreshRequired`, `DurableNonceRefused`.
- **Event:** `UnsolicitedReturned { source, from, mint, amount, destination, ref_hash, burned_surplus_shares_total }`.

### `add_external_slot`

The six instructions below are the external holdings slot ([ADR 0043](../decisions/0043-external-holdings-slot.md)): assets in custody outside the program, counted at a value the protocol admin posts and a third party attests. The slot is built and inert until its parameters are set. No value is decided, the pilot reserve has no slot, and the slot needs an external audit before its cap leaves 0.

- **Arguments:** none.
- **Signer:** protocol admin, plus a payer for the rent.
- **Rules:** [spec 5.7][s57]. The reserve has no slot yet.
- **Effects:** creates the `ExternalSlot` with every bound 0, value 0 and no custody account. Sets `adapter_count` to 1 and bit 0 of `adapter_bitmap`. It moves nothing and counts nothing.
- **Errors:** `FeatureNotSupported`, `DurableNonceRefused`.
- **Event:** `ExternalSlotAdded`.

### `set_external_bounds`

- **Arguments:** `bounds: ExternalBounds { cap_bps, haircut_bps, max_age_secs, raise_period_secs, max_raise_per_period }`, written whole.
- **Signer:** protocol admin.
- **Rules:** [spec 5.7][s57]. Tightening only; a loosening goes through `propose_config_change` (`ExternalBounds`). The bounds and the loosening directions are in [Configuration and reference](configuration-and-reference.md#external-slot-bounds).
- **Effects:** writes the bounds and values the slot again, so a lower cap or a higher haircut counts at once.
- **Errors:** `LooseningNeedsDelay`, `InvalidParameter`, `DurableNonceRefused`.
- **Event:** `ExternalBoundsSet`.

### `move_to_custody`

- **Arguments:** `amount: u64`.
- **Signer:** protocol admin.
- **Rules:** [spec 5.7][s57]. Not paused. `reserve` is not frozen and `amount` is at most the tracked balance. The destination is the slot's pinned custody account, and the checks of `propose_destination` kind 5 run again on it. After the move: the post is fresh, the slot is not marked down, the whole booked value is within the cap, the settlement balance is at or above the settlement floor, and the reserve holds its required coverage with the external portion at its haircut.
- **Effects:** sends `amount` from `reserve` to the custody account and books it as external value at once. NAV does not move.
- **Errors:** `InvalidParameter`, `Paused`, `InvalidCustodyAccount`, `InvalidMint`, `UnsupportedMintExtension`, `InvalidTokenProgram`, `ReserveFrozen`, `InsufficientLiquidBalance`, `PostCpiCheckFailed`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalCapExceeded`, `SettlementFloorBreached`, `UnderCovered`, `DurableNonceRefused`.
- **Event:** `ExternalMoved` (`direction` 1).

### `return_from_custody`

- **Arguments:** `amount: u64`.
- **Signer:** the custody account's own token authority. Not a protocol role.
- **Rules:** [spec 5.7][s57]. Only from the slot's pinned custody account. Never refused for pause, cap, floor, age or markdown.
- **Effects:** sends `amount` back to `reserve`. The amount measured on arrival is booked, and the booked value falls by it, floored at 0. A return above the booked value raises NAV, and the NAV-move guard measures it.
- **Errors:** `InvalidParameter`, `InvalidCustodyAccount`, `InvalidMint`, `InvalidTokenProgram`, `PostCpiCheckFailed`.
- **Event:** `ExternalMoved` (`direction` 2).

### `post_external_value`

- **Arguments:** `loss: u64`, `attestation_hash: [u8; 32]` (the hash of the attestation document the post is based on).
- **Signer:** protocol admin.
- **Rules:** [spec 5.7][s57]. A lowering is never refused. A raise is never posted here: it is a pending `ExternalGain`.
- **Effects:** lowers the booked value by `loss`, floored at 0, restarts the age of the post and stores the hash. `loss` 0 confirms the value, and on a stale value makes it count again at once. The program cannot check the document.
- **Errors:** `DurableNonceRefused`.
- **Event:** `ExternalValuePosted`.

### `mark_down_external`

- **Arguments:** `markdown_bps: u16`.
- **Signer:** protocol admin, pauser or a guardian.
- **Rules:** [spec 5.7][s57]. Strictly higher than the markdown in place and at most 10,000. Lowering it is a pending `ExternalMarkdown`. No nonce check.
- **Effects:** cuts the slot's value in NAV and in the coverage gate at once. While the markdown is not 0, nothing more goes to custody, and no deposit is filled while the slot has a booked value.
- **Errors:** `InvalidParameter`.
- **Event:** `ExternalMarkdownSet`.

## Events

81 events, in the order of `events.rs`. The "Log" column says which sequence numbers the event:

- **Reserve:** the event carries `reserve` and `event_seq`. `VaultState.event_seq` counts the reserve's events with no gap, and `VaultState.event_hash` folds every one of them, so a reader can prove it saw them all ([Client SDK](client-sdk.md#reading-events)).
- **Protocol:** the event carries `protocol` (or `product`) and `config_seq`, counted on `ProtocolConfig.config_seq`. Protocol events are numbered and not hashed.
- **None:** `RentWithdrawn` has no sequence number.

The "Fields" column leaves out `reserve`, `protocol`, `event_seq`, `config_seq` and `ts`. Five reserve events carry no `ts`; the column says so.

| # | Event | Log | Emitted by | Fields |
|---:|---|---|---|---|
| 1 | `ProtocolInitialized` | Protocol | `initialize_protocol` | `admin`, `pauser`, `fee_take_bps`, `min_coverage_ratio_bps`, `max_cover_adjust_bps_ceiling`, `rent_collector` |
| 2 | `ReserveInitialized` | Reserve | `init_reserve` | `reserve_index`, `jurisdiction`, `status_flags`, `operator`, `reserve_mint`, `reserve_token_program`, `share_mint`, `coverage_ratio_bps`, `payments_account`, `treasury_account`, `mutav_capital_wallet`, `caps`, `product_mask`, `risk_band_min`, `risk_band_max`, `close_delay_secs`, `settle_grace_secs`, `locked_shares` |
| 3 | `ReservePromoted` | Reserve | `promote_reserve` | none |
| 4 | `ProductCreated` | Protocol | `create_product` | `product`, `rules` |
| 5 | `ProductStatusChanged` | Protocol | `activate_product`, `retire_product` | `product`, `product_id`, `product_version`, `status`, `by` |
| 6 | `ConfigUpdated` | Reserve | Any instruction that changes a `ReserveConfig` field, once per field | `field`, `old`, `new` |
| 7 | `ProtocolConfigUpdated` | Protocol | Any instruction that changes a `ProtocolConfig` field, once per field | `field`, `old`, `new` |
| 8 | `RoleProposed` | Reserve | `propose_operator` | `role`, `key`, `expires_at` |
| 9 | `ProtocolRoleProposed` | Protocol | `propose_role`, `propose_admin` | `role`, `key`, `ready_at`, `expires_at` |
| 10 | `RoleAccepted` | Reserve | `accept_operator` | `role`, `old`, `new` |
| 11 | `ProtocolRoleAccepted` | Protocol | `accept_role`, `accept_admin` | `role`, `old`, `new` |
| 12 | `HandoverCancelled` | Reserve | `cancel_pending_operator` | `role`, `key` |
| 13 | `ProtocolHandoverCancelled` | Protocol | `cancel_pending` | `role`, `key`, `by` |
| 14 | `GuardiansUpdated` | Protocol | `set_guardians`, `activate_config_change` | `guardians` |
| 15 | `OperatorRevoked` | Reserve | `revoke_operator` | `by` |
| 16 | `PauserRevoked` | Protocol | `revoke_pauser`, `activate_config_change` | `by` |
| 17 | `DestinationProposed` | Reserve | `propose_destination` (kinds 1, 2) | `kind`, `key`, `effective_at`, `expires_at` |
| 18 | `DestinationActivated` | Reserve | `activate_pending_destination` (kinds 1, 2) | `kind`, `old`, `new` |
| 19 | `DestinationCancelled` | Reserve | `cancel_pending_destination` (kinds 1, 2) | `kind`, `key`, `by` |
| 20 | `ProtocolDestinationProposed` | Protocol | `propose_destination` (kinds 3, 4) | `kind`, `key`, `effective_at`, `expires_at` |
| 21 | `ProtocolDestinationActivated` | Protocol | `activate_pending_destination` (kinds 3, 4) | `kind`, `old`, `new` |
| 22 | `ProtocolDestinationCancelled` | Protocol | `cancel_pending_destination` (kinds 3, 4) | `kind`, `key`, `by` |
| 23 | `AllowlistRootUpdated` | Reserve | `set_allowlist_root` | `root` |
| 24 | `Paused` | Protocol | `pause` | `by` |
| 25 | `Unpaused` | Protocol | `unpause` | `by` |
| 26 | `AgencyBookOpened` | Reserve | `open_agency_book` | `agency_key`, `books_opened` |
| 27 | `GuaranteeRegistered` | Reserve | `register_guarantee` | `guarantee_id`, `agency_key`, `agency_seq`, `creation_index`, `product_id`, `product_version`, `risk_band`, `refs_root`, `covers`, `remaining_cover_total`, `coverage_required`, `active_guarantees` |
| 28 | `GuaranteeState` | Reserve | Every change of a guarantee: `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`, `record_liability_end`, `amend_refs`, `close_guarantee`, `file_claim`, `pay_claim`, `withdraw_filing`, `close_claim_filing` | `agency_key`, `agency_seq`, `record`, `state_hash`, `mutation_seq`, `remaining_cover_sum`, `provisions_sum`, `guarantee_count`. No `ts`. |
| 29 | `CoverAdjusted` | Reserve | `finalize_cover_adjustment` | `agency_key`, `agency_seq`, `old_refs_root`, `refs_root`, `old_covers`, `covers`, `remaining_cover_total`, `coverage_required`, `cover_adjusted_at`, `cover_anniversary_at` |
| 30 | `CoverAdjustmentProposed` | Reserve | `adjust_cover` | `agency_key`, `agency_seq`, `refs_root`, `old_covers`, `covers`, `ready_at` |
| 31 | `CoverAdjustmentCancelled` | Reserve | `cancel_cover_adjustment`, `close_guarantee` | `agency_key`, `agency_seq`, `by`, `refs_root` |
| 32 | `LiabilityEnded` | Reserve | `record_liability_end` | `agency_key`, `agency_seq`, `reason`, `liability_end_ts`, `claims_tail_until`, `returned`, `status` |
| 33 | `RefsAmended` | Reserve | `amend_refs` | `agency_key`, `agency_seq`, `old_refs_root`, `new_refs_root`, `reason`. No `ts`. |
| 34 | `GuaranteeClosed` | Reserve | `close_guarantee` | `agency_key`, `agency_seq`, `reason`, `from_status`, `released_cover`, `remaining_cover_total`, `coverage_required`, `active_guarantees` |
| 35 | `FeesContributed` | Reserve | `contribute_fees` | `invoice_ref_hash`, `gross`, `take`, `net`, `fees_in_total`, `fee_take_total`, `brs_balance` |
| 36 | `IncomeSwept` | Reserve | `sweep_income` | `income_ref_hash`, `period`, `amount`, `inbox_after`, `income_total`, `brs_balance` |
| 37 | `ClaimFiled` | Reserve | `file_claim` | `agency_key`, `agency_seq`, `leg`, `category`, `amount`, `notice_ref_hash`, `accrued_until_ts`, `request_complete_ts`, `debt_calc_hash`, `provisions_after`, `coverage_required_after` |
| 38 | `ClaimPaid` | Reserve | `pay_claim` | `agency_key`, `agency_seq`, `leg`, `amount`, `notice_ref_hash`, `payments_account`, `provisions_after`, `coverage_required_after`, `window_paid`, `brs_balance_after`, `claims_paid_total` |
| 39 | `AgencyBookDrift` | Reserve | `pay_claim`, when a book total was clamped at zero | `agency_key`, `agency_seq`, `field`, `book_before`, `delta`, `mutation_seq`. No `ts`. |
| 40 | `PayoutSettled` | Reserve | `settle_payout` | `agency_key`, `agency_seq`, `notice_ref_hash`, `settlement_hash` |
| 41 | `LateSettlementRecorded` | Reserve | `record_late_settlement` | `agency_key`, `agency_seq`, `notice_ref_hash`, `settlement_hash` |
| 42 | `ClaimFilingFinalized` | Reserve | `close_claim_filing` | `agency_key`, `agency_seq`, `notice_ref_hash`, `record`, `final_state_hash`, `closed_history_root`, `closed_history_count`. No `ts`. |
| 43 | `GuaranteeFinalized` | Reserve | `close_guarantee_account` | `agency_key`, `agency_seq`, `record`, `final_state_hash`, `closed_history_root`, `closed_history_count`. No `ts`. |
| 44 | `RentWithdrawn` | None | `withdraw_excess_rent` | `account`, `amount` |
| 45 | `DepositRequested` | Reserve | `request_deposit` | `owner`, `seq`, `assets`, `min_shares_out` |
| 46 | `DepositCancelled` | Reserve | `cancel_deposit` by the owner | `owner`, `seq`, `assets`, `by` |
| 47 | `SharesClaimed` | Reserve | `claim_shares` | `owner`, `seq`, `shares` |
| 48 | `DepositsFulfilled` | Reserve | `fulfil_deposits`, once per batch | `from_seq`, `to_seq`, `assets`, `shares`, `nav`, `deposited_assets_total`, `minted_shares_total` |
| 49 | `DepositFilled` | Reserve | `fulfil_deposits`, once per fill | `owner`, `seq`, `assets`, `shares`, `nav`, `shares_outstanding_after`, `net_assets_after` |
| 50 | `RedeemRequested` | Reserve | `request_redeem` | `owner`, `seq`, `shares`, `min_assets_out` |
| 51 | `RedeemFilled` | Reserve | `fulfil_redeems`, once per fill | `owner`, `seq`, `shares`, `assets`, `nav` |
| 52 | `RedeemsFulfilled` | Reserve | `fulfil_redeems`, once per batch | `from_seq`, `to_seq`, `shares`, `assets`, `nav`, `idle_free_capital`, `redeemed_shares_total`, `redeemed_assets_total` |
| 53 | `RedeemCancelled` | Reserve | `cancel_redeem` by the owner | `owner`, `seq`, `shares_returned`, `by` |
| 54 | `AssetsClaimed` | Reserve | `claim_assets` | `owner`, `seq`, `assets` |
| 55 | `QueueHeadsAdvanced` | Reserve | `advance_queue_head` | `redeem_head`, `deposit_head` |
| 56 | `StateRefreshed` | Reserve | `refresh` | `stable_assets`, `coverage_required`, `surplus`, `provisions`, `nav_per_share`, `mode`, `prev_nav_per_share`, `inflow_nav`, `guard_nav`, `shares_outstanding`, `net_assets`, `fulfil_halted` |
| 57 | `FulfilHaltRaised` | Reserve | `refresh`, when the guard raises the halt | `prev_nav_per_share`, `guard_nav`, `inflow_nav`, `max_nav_move_bps`, `source` |
| 58 | `ModeChanged` | Reserve | `refresh`, when the mode changes | `from`, `to`, `deficit` |
| 59 | `ReserveFrozenDetected` | Reserve | `refresh`, once per frozen account | `token_account` |
| 60 | `FulfilHaltCleared` | Reserve | `clear_fulfil_halt` | `nav_per_share` |
| 61 | `DepositParked` | Reserve | `cancel_deposit` by the protocol admin | `owner`, `seq`, `assets`, `by` |
| 62 | `RedeemParked` | Reserve | `cancel_redeem` by the protocol admin | `owner`, `seq`, `shares`, `by` |
| 63 | `ClaimApproved` | Reserve | `approve_claim` | `agency_key`, `agency_seq`, `leg`, `notice_ref_hash`, `amount`, `revision`, `previous_amount`, `max_claim_per_call` |
| 64 | `ClaimApprovalVetoed` | Reserve | `veto_approval` | `agency_key`, `agency_seq`, `leg`, `notice_ref_hash`, `amount`, `approved_at`, `by` |
| 65 | `ClaimWithdrawn` | Reserve | `withdraw_filing` | `agency_key`, `agency_seq`, `leg`, `notice_ref_hash`, `amount`, `revision`, `by`, `provisions_after` |
| 66 | `AgencyExposureLimitSet` | Reserve | `set_agency_exposure_limit`, `activate_config_change` | `agency_key`, `old_limit`, `new_limit` |
| 67 | `ConfigChangeProposed` | Reserve | `propose_config_change` (reserve target) | `ready_at`, `expires_at`, `params` |
| 68 | `ConfigChangeActivated` | Reserve | `activate_config_change` (reserve target) | none |
| 69 | `ConfigChangeCancelled` | Reserve | `cancel_config_change` (reserve target) | `by` |
| 70 | `ProtocolConfigChangeProposed` | Protocol | `propose_config_change` (protocol target) | `ready_at`, `expires_at`, `params` |
| 71 | `ProtocolConfigChangeActivated` | Protocol | `activate_config_change` (protocol target) | none |
| 72 | `ProtocolConfigChangeCancelled` | Protocol | `cancel_config_change` (protocol target) | `by` |
| 73 | `UnsolicitedSkimmed` | Reserve | `skim` | `account`, `source`, `amount`, `unsolicited_after` |
| 74 | `UnsolicitedClassified` | Reserve | `classify_unsolicited` | `amount`, `inbox_after`, `unsolicited_after` |
| 75 | `UnsolicitedBooked` | Reserve | `book_unsolicited` | `ref_hash`, `kind`, `amount`, `unsolicited_total`, `backstop_total`, `brs_balance` |
| 76 | `UnsolicitedReturned` | Reserve | `return_unsolicited` | `source`, `from`, `mint`, `amount`, `destination`, `ref_hash`, `burned_surplus_shares_total` |
| 77 | `ExternalSlotAdded` | Reserve | `add_external_slot` | `slot`, `slot_index` |
| 78 | `ExternalBoundsSet` | Reserve | `set_external_bounds`, `activate_config_change` | `old`, `new` |
| 79 | `ExternalMarkdownSet` | Reserve | `mark_down_external`, `activate_config_change` | `by`, `old_bps`, `new_bps` |
| 80 | `ExternalValuePosted` | Reserve | `post_external_value`, `activate_config_change` | `value_before`, `value_after`, `attestation_hash` |
| 81 | `ExternalMoved` | Reserve | `move_to_custody`, `return_from_custody` | `direction`, `custody_account`, `amount`, `value_before`, `value_after`, `brs_balance_after` |

## Errors

106 errors, in enum order. The list is append-only, so a code never changes. The Message column is the program's own text. `EndBeforeRegistration` (6084) is kept only to hold its number: no instruction raises it.

| Code | Name | Message |
|---:|---|---|
| 6000 | `Unauthorized` | Signer is not authorized for this instruction |
| 6001 | `RolesNotDistinct` | Roles must be distinct keys |
| 6002 | `Paused` | The reserve is paused |
| 6003 | `InvalidParameter` | Invalid parameter |
| 6004 | `InvalidMint` | Invalid mint |
| 6005 | `UnsupportedMintExtension` | Mint has an unsupported Token-2022 extension |
| 6006 | `ReserveFrozen` | A reserve token account is frozen |
| 6007 | `UnderCovered` | The reserve is under-covered |
| 6008 | `InsufficientFreeCapital` | Insufficient free capital |
| 6009 | `InsufficientLiquidBalance` | Insufficient liquid balance |
| 6010 | `FulfilHalted` | Fulfilment is halted by the NAV-move guard |
| 6011 | `TvlCapExceeded` | TVL cap exceeded |
| 6012 | `GuaranteeCapExceeded` | Per-guarantee cap exceeded |
| 6013 | `GuaranteeNotActive` | Guarantee is not active |
| 6014 | `OpenClaims` | Guarantee has open claims |
| 6015 | `ExceedsRemainingCover` | Amount exceeds the remaining cover |
| 6016 | `ClaimNotFiled` | Claim has not been filed |
| 6017 | `ClaimCallCapExceeded` | Above the per-call claim cap without a matching approval |
| 6018 | `ClaimPeriodCapExceeded` | Per-period claim payment cap exceeded |
| 6019 | `InvalidPaymentsAccount` | Invalid payments account |
| 6020 | `PayoutAlreadySettled` | Payout already settled |
| 6021 | `NotAllowlisted` | Wallet is not allowlisted |
| 6022 | `RequestTooSmall` | Request is below the minimum |
| 6023 | `RequestTooLarge` | Request is above the maximum |
| 6024 | `InvalidRequestStatus` | Invalid request status |
| 6025 | `QueueOrderViolation` | Queue order violation |
| 6026 | `PostCpiCheckFailed` | Post-CPI check failed |
| 6027 | `MathOverflow` | Math overflow |
| 6028 | `FeatureNotSupported` | Feature not supported by this program version |
| 6029 | `InvalidTreasuryAccount` | Invalid treasury account |
| 6030 | `UnsupportedVersion` | Unsupported account version or status |
| 6031 | `InvalidIncomeSource` | Income source is not the reserve's income inbox |
| 6032 | `IncomeExceedsInbox` | Amount exceeds the income inbox balance |
| 6033 | `InvalidTokenProgram` | Token program is not the reserve's token program |
| 6034 | `ClaimNotPaid` | Claim has not been paid |
| 6035 | `DuplicateParam` | A config parameter appears more than once |
| 6036 | `ExpectedAmountMismatch` | Expected amount does not match the claim's provision |
| 6037 | `NavOutOfBounds` | NAV per share is outside the given bounds |
| 6038 | `NoPendingHandover` | No handover is pending for this role |
| 6039 | `HandoverExpired` | The pending handover has expired |
| 6040 | `GuaranteeHasPayments` | Guarantee has claim payments |
| 6041 | `HandoverPending` | A handover is already pending for this role |
| 6042 | `RefreshRequired` | Refresh the reserve in the same slot first |
| 6043 | `PriceLimitNotMet` | The head request's price limit is not met |
| 6044 | `ReserveUnderwater` | NAV per share is below the smallest published unit while shares are outstanding |
| 6045 | `NoSharesOutstanding` | No shares are outstanding beyond the locked minimum |
| 6046 | `ClaimRevisionMismatch` | The claim filing changed since the approval was proposed |
| 6047 | `CoverAdjustmentOff` | Cover adjustments are off |
| 6048 | `CoverAdjustTooSoon` | Outside the guarantee's cover anniversary window, or already adjusted in it |
| 6049 | `CoverAdjustmentOutOfBounds` | New cover is below the current cover or above the adjustment cap |
| 6050 | `AdjustmentPending` | A cover adjustment is already pending on this guarantee |
| 6051 | `AdjustmentNotReady` | No pending cover adjustment, or its delay has not passed |
| 6052 | `CoverAdjustmentCapExpired` | The cover adjustment cap is undated or its date has passed |
| 6053 | `AdjustmentExpired` | The pending cover adjustment is older than its 30-day lifetime; cancel it |
| 6054 | `ClaimNeedsApproval` | A claim filed soon after a cover adjustment needs the protocol admin's approval |
| 6055 | `ProductNotActive` | The product is not in the status this needs |
| 6056 | `ProductLimitReached` | Every product id is taken |
| 6057 | `NotEligible` | The product or risk band is not eligible on this reserve |
| 6058 | `ReserveSandboxed` | The reserve is in its sandbox: no new cover |
| 6059 | `CategoryNotAllowed` | The claim category is not allowed on this leg of the product |
| 6060 | `AccruedAfterLiabilityEnd` | The claim accrues past the guarantee's liability end |
| 6061 | `AssetNotReturned` | This claim category needs the asset returned first |
| 6062 | `ClaimsTailNotSet` | The product has no claims tail, so an ended guarantee could never be released |
| 6063 | `ClaimsTailEnded` | The claims tail of this guarantee has ended |
| 6064 | `ClaimsTailOpen` | The claims tail of this guarantee is still open |
| 6065 | `InvalidGuaranteeStatus` | The guarantee's status does not allow this |
| 6066 | `AgencySeqMismatch` | agency_seq is not the agency book's next sequence |
| 6067 | `GuaranteeNotClosed` | The guarantee is not closed |
| 6068 | `ReclaimDisabled` | Record reclaim is off on this reserve |
| 6069 | `RentCollectorNotSet` | The rent collector is not set |
| 6070 | `CloseDelayNotElapsed` | The reserve's close delay has not passed since the guarantee closed |
| 6071 | `LiveFilings` | The guarantee still has claim filings |
| 6072 | `FilingNotClosable` | The claim filing is not settled, or its settle grace has not passed |
| 6073 | `DurableNonceRefused` | An admin instruction may not run in a durable-nonce transaction |
| 6074 | `DestinationPending` | A destination of this kind is already pending |
| 6075 | `NoPendingDestination` | No destination of this kind is pending |
| 6076 | `DestinationNotReady` | The destination delay has not passed |
| 6077 | `HandoverNotReady` | The proposed key may not accept before its delay has passed |
| 6078 | `RefsRootMismatch` | The guarantee's refs_root is not the expected one |
| 6079 | `NewCoverBudgetExceeded` | New cover in the last 31 days would exceed the reserve's budget |
| 6080 | `AgencyExposureLimitExceeded` | The agency's exposure limit would be exceeded |
| 6081 | `OpenProvisionsCapExceeded` | Open claim provisions would exceed the reserve's cap |
| 6082 | `LooseningNeedsDelay` | This change increases risk: propose it with propose_config_change |
| 6083 | `ConfigChangeNotReady` | The pending config change's delay has not passed |
| 6084 | `EndBeforeRegistration` | Unused (was: liability end before registration) |
| 6085 | `StaleRoleTarget` | The key this change removes is no longer in place |
| 6086 | `CannotVetoOwnRemoval` | A vetoer may not veto its own removal |
| 6087 | `NothingToSkim` | The account holds nothing above its tracked total |
| 6088 | `InvalidIncomeKind` | Only UNSOLICITED or BACKSTOP may be booked |
| 6089 | `UnsolicitedExceedsBalance` | The amount exceeds the source's untracked balance |
| 6090 | `InvalidReturnSource` | This account may not be the source of a return |
| 6091 | `VetoerChangeMustStandAlone` | A vetoer's removal or replacement must be the only param of its change |
| 6092 | `FilingStillOpen` | The claim filing is still open: settle it with settle_payout |
| 6093 | `DepositsStopped` | Deposits are stopped on this reserve (disabled_ops bit 0) |
| 6094 | `ComplianceAccountNotSet` | No compliance account is set: propose one with propose_destination(4) |
| 6095 | `ApprovalNotReady` | An approved claim payment over the period cap waits the config delay from its approval |
| 6096 | `ClaimNotApproved` | The claim filing holds no approval |
| 6097 | `AssetSlotMismatch` | The reserve's asset slot account is missing or is not the expected one |
| 6098 | `ExternalCapExceeded` | The external portion is above its cap |
| 6099 | `SettlementFloorBreached` | The settlement balance would fall below the settlement floor |
| 6100 | `ExternalValueStale` | The posted external value is older than its maximum age |
| 6101 | `ExternalMarkedDown` | The external slot is marked down: nothing is sent to custody and no deposit is filled |
| 6102 | `ExternalRaisePending` | A change that can raise the external value is pending: deposit fills wait for it |
| 6103 | `ExternalRaiseLimitExceeded` | The raise would exceed the external slot's limit for the period |
| 6104 | `ExternalMarkdownChanged` | The markdown changed since this lowering was proposed |
| 6105 | `InvalidCustodyAccount` | Invalid custody account |

## Sources

- [Specification section 5, Instructions](../spec.md#5-instructions), [section 9, Events](../spec.md#9-events), [section 10, Errors](../spec.md#10-errors)
- Program: [`lib.rs`](../../programs/mutav/src/lib.rs), [`instructions/`](../../programs/mutav/src/instructions/), [`events.rs`](../../programs/mutav/src/events.rs), [`errors.rs`](../../programs/mutav/src/errors.rs)
- Generated client, which mirrors the IDL: [`clients/js/src/generated/`](../../clients/js/src/generated/)

[s21]: ../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017
[s315]: ../spec.md#315-product
[s51]: ../spec.md#51-protocol-reserves-products-and-roles
[s52]: ../spec.md#52-guarantees-operator
[s53]: ../spec.md#53-guarantee-fees-operator
[s53a]: ../spec.md#53a-issuer-income-operator
[s53b]: ../spec.md#53b-unsolicited-money-and-backstops-adr-0024
[s54]: ../spec.md#54-claims-and-payouts-operator
[s55]: ../spec.md#55-investor-capital-async
[s57]: ../spec.md#57-reserve-allocation-protocol-admin-through-adapters
[s58]: ../spec.md#58-public
[s59]: ../spec.md#59-record-reclaim-permissionless
[s6]: ../spec.md#6-under-coverage-mode
[s7]: ../spec.md#7-price-safety
[s8]: ../spec.md#8-caps
