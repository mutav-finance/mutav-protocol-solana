# 0035 — Products: guarantee types on-chain

- **Status:** Accepted (Julia, 2026-12-10). Proposed (2026-11-30). Decision 4's sizes (the `Leg` struct of 4a, the byte budget of 4b, rule R9 as written in 4c and the rent paragraph of 4e) are superseded by ADR 0036. Deciders: the founders. Acceptance gate: accepted, or replaced, **before the external audit** and before the mainnet `initialize`, together with ADR 0033, because both change the layout once. Would amend ADR 0006 (the two legs become a generic array of up to four), ADR 0012 (claim categories become a generic vocabulary; the claims tail, the payment term and the optional categories move from the config to the product), 0032 — The yearly rent adjustment raises a guarantee's cover (Proposed, #129; its timing constants become product settings) and 0033 — Segmented reserves (Proposed; its reserve `product_mask` is over this ADR's `product_id`, the guarantee's `product_id` and `product_version` are defined here, and its layout reset uses this ADR's account sizes and padding rule R9, decision 4). Builds on ADR 0019 (data minimization, layout rules) and ADR 0031 (authority vocabulary).
- **Spec:** this ADR does not change [`spec.md`](../spec.md). A Proposed ADR changes the spec only when accepted; the implementing PR then updates spec §3.1, §3.5, §3.6 and §3.13 (accounts and categories), §5.2 and §5.4 (`register_guarantee`, `file_claim`, `pay_claim`, the lifecycle instructions), §8 (where the tail and term live), §9 and §10 (events and errors) and §14 (layout and seeds: the 768-byte `Guarantee`, the 512-byte `ClaimFiling`, rule R9, the rent rate and the reserved `"extension"` prefix) together with the code.

## Context

Founder direction (2026-11-30): *"Consider we're creating a protocol: it needs to be possible to apply [it] for other guarantee types; the shared settings are the product coverage and claim types."* And: test the market first. The pilot runs one product and one reserve, and the structure is built now only where it avoids a migration later.

Today the program knows one guarantee type, the residential rental fiança, and its rules are spread across three places:

- **The account layout.** `Guarantee` has two legs, `default_cover` / `exit_cover` with their `*_paid` and `provision_*` fields (spec §3.5). `LEG_DEFAULT = 1` and `LEG_EXIT = 2` are in the devnet binary.
- **The claim categories** of spec §3.13 (`CAT_RENT_ARREARS` to `CAT_OTHER`), named after Lei 8.245/91, with their legs and extra rules (accrual before the liability end; keys returned for damage and abandonment; the termination penalty off by default). They are **built later** with ADR 0012: the devnet binary has no `CAT_*` constant, no `ClaimFiling.category` field and no category check.
- **Config and program constants.** `claims_tail_secs`, `payment_term_secs` and `optional_categories` are planned `VaultConfig` carves (ADR 0012, built later). `EXONERATION_NOTICE_SECS` (120 days, LI 40 X) is a planned constant. ADR 0032 adds `COVER_ADJUST_INTERVAL_SECS` (365 days), `COVER_ADJUST_WINDOW_SECS` (30 days) and `COVER_ADJUST_DELAY_SECS` (48 hours) as constants, because the yearly index clause is a rule of Brazilian residential leases.

Off-chain, mutav-app already treats the rental guarantee and each insurance it lists as **products**, each with its own settings, and a settings change applies only to new contracts, never to signed terms. The program has no such notion. A second guarantee type (a commercial lease, a utility deposit, a supplier guarantee) would today need new constants, a new binary, and a guess at how its rules fit fields named after rent.

ADR 0033 already makes the reserve a configurable account that accepts a set of product codes. What a product **is** has no account yet.

## Proposed decision

### 1. Layering

| Layer | What it is | Where it lives | Who sets it |
|---|---|---|---|
| **Product** | A guarantee type: its coverage structure (the legs and what each covers) and its claim types, with the timing rules of its lifecycle | `Product` account (decision 2), one per product version | Protocol admin, through its time lock |
| **Reserve** | Capital that backs a set of products (ADR 0033) | `ReserveConfig` | Protocol admin (or a per-reserve `reserve_admin`, ADR 0033 decision 6) |
| **Guarantee** | One contract. It records its reserve, its product and the product version it was signed under | `Guarantee` | Operator, at registration |

**Off-chain, in mutav-app:** pricing, scoring and risk bands' meaning, the cover multiples (3 and 6 rents for the rental product), contract templates, product and category names, and the insurance add-ons. On-chain, a product is codes and numbers only (decision 2, data minimization).

The rule that a settings change applies to new contracts only becomes structural: a product version never changes once it is open for registration, a change is a new version, and every guarantee keeps the version it was registered under.

### 2. The `Product` account

**Seeds:** `["product", product_id: u16 LE, version: u16 LE]`.

- **The prefix.** `"product"` equals and prefixes no live seed (`config`, `state`, `authority`, `share_mint`, `reserve`, `pending_deposits`, `pending_redemptions`, `claims`, `deposit`, `redeem`, `fee`, `income`, `unsolicited`, `guarantee`, `claim`), no reserved prefix (`exit_buffer`, `exit_limit`, `instant_exit`, `adapter_state`, `notice`), no retired seed (`agency`, `payout`, `holder`), and neither of ADR 0033's new seeds (`segment`, `protocol`; `"product"` and `"protocol"` share `"pro"` but neither prefixes the other). No other seed prefixes it. It joins the seed test of spec §14.7 item 9.
- **No parent key in the seeds.** Products are protocol-wide: several reserves may back the same product (ADR 0033 `product_mask`), so a product does not hang off a reserve. This is the second exception, with ADR 0033's `ReserveConfig` and `ProtocolConfig`, to "every PDA includes the config key".
- **Ids.** `product_id` starts at 1 (0 is "unset" and is never accepted) and is taken from a counter, `ProtocolConfig.product_count: u16`, as ADR 0033 takes `reserve_index`: `create_product` with `version = 1` takes `product_id = product_count + 1` and increments the counter. A later version of an existing product is created with the previous version's account passed in, and `version = previous.version + 1`. Ids and versions are dense, never reused and never chosen freely.

**Fields** (fixed-size types only, spec §14.2 R2; statuses and codes are `u8` constants):

| Field | Type | Bytes | Meaning |
|---|---|---|---|
| `version`, `bump` | `u8`, `u8` | 2 | Layout version and bump (R1). `version` here is the **layout** version, as on every account |
| `product_id` | `u16` | 2 | The product, from the counter |
| `product_version` | `u16` | 2 | The version of its rules, from 1 |
| `kind` | `u8` | 1 | Opaque class of guarantee type, append-only: `1` = residential lease guarantee. The name and description stay off-chain. `0` is never accepted |
| `status` | `u8` | 1 | `DRAFT = 0`, `ACTIVE = 1`, `RETIRED = 2` (decision 2a) |
| `created_at`, `activated_at` | `i64`, `i64` | 16 | `activated_at` is `0` until first `ACTIVE` |
| `legs` | `[LegRules; 4]` | 64 | Legs 1 to 4, indexed like `Guarantee.legs` (decision 4): leg 1 is `LEG_DEFAULT`, leg 2 `LEG_EXIT` |
| — `LegRules.meaning` | `u8` | | Opaque meaning code, append-only: `1` = primary obligation (rent and charges while the contract runs), `2` = recovery and end-of-contract costs. `0` = leg unused: `register_guarantee` then requires that leg's cover to be `0` |
| — `LegRules.category_mask` | `u32` | | Bit `c` set means category `c` (decision 3) may be filed on this leg. Bit 0 is never set |
| — `LegRules._reserved` | `[u8; 11]` | | Room for a per-leg rule later (for example a sub-limit share). Each `LegRules` is 16 bytes |
| `category_rules` | `[u8; 32]` | 32 | Rule bits per category code, indexed by the code: bit 0 `RULE_ACCRUAL_WITHIN_LIABILITY` (`accrued_until_ts ≤ liability_end`), bit 1 `RULE_REQUIRES_RETURN` (the asset or keys returned, `keys_returned_ts != 0`). Other bits must be `0` (`InvalidParameter`); later rules are new bits |
| `adjust_enabled` | `u8` | 1 | `0` = `adjust_cover` refused for guarantees of this version (`CoverAdjustmentOff`); `1` = allowed under the reserve's index cap |
| `adjust_interval_secs` | `i64` | 8 | Period between anniversaries (ADR 0032: 365 days) |
| `adjust_window_secs` | `i64` | 8 | How long after each anniversary an adjustment may be proposed (30 days) |
| `adjust_delay_secs` | `i64` | 8 | Wait before `finalize_cover_adjustment`, the veto window (48 hours) |
| `adjust_proposal_lifetime_secs` | `i64` | 8 | How long a proposal may be finalized (30 days; ADR 0032 reuses the window length) |
| `claims_tail_secs` | `i64` | 8 | ADR 0012 claims tail, from the liability end. `0` = not set: the end-of-contract transitions fail with `ClaimsTailNotSet`, as ADR 0012 specifies for the config field |
| `payment_term_secs` | `i64` | 8 | ADR 0012 contractual payment term, disclosure only. `0` = not disclosed |
| `exoneration_notice_secs` | `i64` | 8 | The guarantor's exoneration notice period (LI 40 X: 120 days). `0` = `notify_exoneration` refused for this product |
| `terms_hash` | `[u8; 32]` | 32 | Commitment to the product's standard terms (the template version the instrument follows). Not per-contract and not personal: a public template can be hashed without a salt. Zero = not recorded |
| `_reserved` | `[u8; 128]` | 128 | Zeroed (R4). Room for more rule bits' parameters or sub-limits |

**Size: 345 bytes** with the discriminator (8 + 2 + 2 + 2 + 1 + 1 + 16 + 64 + 32 + 1 + 32 + 24 + 32 + 128 = 345), pinned as `PRODUCT_SIZE`. Rent 2,402,840 lamports (0.0024 SOL) per product version at the mainnet rate of 2026-11-30 (5,080 lamports per byte, decision 4e), paid once by the protocol admin. A product is not a per-lease account, so R9 does not bind it; its 128 bytes of `_reserved` meet the singleton floor.

**Bounds** checked by `create_product` (typo guards, protocol constants): `kind != 0`; at least one leg used; a used leg has a non-empty mask without bit 0; `category_rules[c] == 0` for every category in no mask; only known rule bits; every category in a mask is a known code (decision 3); when `adjust_enabled = 1`: `adjust_window_secs ≤ adjust_interval_secs`, `adjust_proposal_lifetime_secs ≤ adjust_window_secs`, and `adjust_delay_secs ≥ MIN_COVER_ADJUST_DELAY_SECS` (proposed 24 hours), so no product can remove the veto window; `claims_tail_secs ≤ MAX_CLAIMS_TAIL_SECS` (3 years, ADR 0012); `exoneration_notice_secs ≤` a typo bound (proposed 1 year).

#### 2a. Lifecycle of a product version

- **`create_product(…)`** (protocol admin, through the time lock) creates the version in `DRAFT`. Anyone can read and check its rules on-chain before it opens; `verify-proposal` decodes them.
- **`set_product_status(product_id, version, status)`**:
  - `DRAFT → ACTIVE`: protocol admin, through the time lock.
  - `ACTIVE → RETIRED`, `DRAFT → RETIRED`: protocol admin, **or the pauser or a guardian at once**, because retiring only stops new registrations (the one-way ratchet of ADR 0033 decision 6).
  - `RETIRED → ACTIVE`: protocol admin only, through the time lock.
- **Immutable once it can be referenced.** No instruction writes a product's rules after creation; only `status` and `activated_at` change. A guarantee can reference only an `ACTIVE` version, so every referenced version has the rules it had when it opened. A change of rules is a new version. A draft with a mistake is retired and a new version created; there is no edit and no delete.
- **Retiring never touches signed guarantees.** `RETIRED` blocks `register_guarantee` only. Claims, payments, adjustments, exoneration and the tail of existing guarantees keep reading their version's rules.

### 3. Claim types: one shared vocabulary

The protocol defines one list of **generic categories**. Each product picks a subset per leg (its masks) and names them off-chain. Codes are `u8`, **append-only**, never renumbered or reused, and a code this binary does not know fails closed. The rental categories map **one to one, with the same codes**, so the rental product v1 behaves exactly as spec §3.13 describes:

| Code | Generic constant | Meaning | Rental category today (spec §3.13) | Rental v1 legs | Rental v1 rule bits |
|---|---|---|---|---|---|
| `0` | `CAT_UNSPECIFIED` | Never accepted (`CategoryNotAllowed`) | `CAT_UNSPECIFIED` | none | — |
| `1` | `CAT_UNPAID_OBLIGATION` | The periodic amount the beneficiary is owed and was not paid | `CAT_RENT_ARREARS` | 1, 2 | accrual within liability |
| `2` | `CAT_CHARGES` | Charges passed to the obligor under the contract | `CAT_CHARGES` | 1, 2 | accrual within liability |
| `3` | `CAT_DAMAGE` | Damage to the asset beyond normal wear | `CAT_DAMAGE` | 2 | requires return |
| `4` | `CAT_LEGAL_COSTS` | Legal costs and fees owed by the obligor | `CAT_COURT_COSTS` | 2 | — |
| `5` | `CAT_EARLY_TERMINATION` | Early-termination penalty. **Disabled by default:** no product enables it until a founder and counsel decision | `CAT_TERMINATION_PENALTY` | **none** in v1 (spec §12 Q40) | — |
| `6` | `CAT_RECOVERY_COSTS` | Costs of recovering the asset (repossession, lock change, cleaning, removal and storage) | `CAT_ABANDONMENT` | 2 | requires return |
| `7` | `CAT_OTHER` | Other debts listed in the instrument | `CAT_OTHER` | 1, 2 | accrual within liability |

Rental product v1 masks: leg 1 `0b1000_0110` (codes 1, 2, 7), leg 2 `0b1101_1110` (codes 1, 2, 3, 4, 6, 7).

- **Renaming is free now.** No category constant is in the devnet binary or the client, so the generic names replace the rental ones in the spec when this ADR is accepted, and the rental names stay as the rental product's off-chain labels (mutav-app and the agency docs).
- **`optional_categories` is dropped.** Enabling `CAT_EARLY_TERMINATION` for rentals becomes a new product version with code 5 in leg 2's mask, which applies only to contracts signed under it. The planned `VaultConfig.optional_categories` carve and `SUPPORTED_OPTIONAL_CATEGORIES` are not built. This is stricter than a config bit, which would have changed which claims open contracts may file.
- **A new category** is a new code appended to the program (an upgrade), then picked by a new product version. The `u32` masks hold codes 1 to 31.
- `debt_calc_hash != [0; 32]` stays a rule for every category of every product (spec §3.13): a payment is always tied to a liquidated amount.

### 4. Four legs and the per-lease account sizes

Founder decision (2026-11-30): the per-lease accounts are enlarged in the layout reset ADR 0033 already plans (its decision 9), before mainnet. The evidence is in the research report [Guarantee account space](../research/guarantee-account-space.md) (2026-11-30), summarised under decision 4f.

#### 4a. Legs become a fixed array

The eight named leg fields (`default_cover`, `exit_cover`, `default_paid`, `exit_paid`, `provision_default`, `provision_exit`, `pending_default_cover`, `pending_exit_cover`) are replaced by

```rust
pub struct Leg { pub cover: u64, pub paid: u64, pub provision: u64, pub pending_cover: u64 } // 32 bytes
pub const MAX_LEGS: usize = 4;   // leg id n ↦ legs[n - 1]; id 0 stays "no leg"
pub legs: [Leg; MAX_LEGS],       // 128 bytes
```

- **Ids 1 and 2 keep their meaning.** `LEG_DEFAULT = 1` (`legs[0]`) and `LEG_EXIT = 2` (`legs[1]`) keep their values, and the rental product v1 gives them today's default and exit meaning. `ClaimFiling.leg` is already a `u8` and does not change.
- **The claim paths do not change.** `file_claim` and `pay_claim` already go through `Guarantee::leg()` and `leg_mut()`, which keep their signatures and index the array; ids 0 and above `MAX_LEGS` fail with `InvalidParameter`. `remaining_cover` sums `cover − paid` over the array.
- **What changes** is `register_guarantee` and `adjust_cover` (they take `covers: [u64; MAX_LEGS]`) and the events `GuaranteeRegistered`, `CoverAdjustmentProposed` and `CoverAdjusted` (they carry `[u64; MAX_LEGS]`). These are IDL changes that are free now, because ADR 0033 already changes every instruction's account list; after the freeze they would need `_v2` instructions and events (spec §14.4).
- **Zero means unused (R3).** A leg whose cover is `0` is not offered. Which legs a guarantee may use, and what they mean, is the product's (`LegRules.meaning`); a leg the product does not define must have cover `0` at registration. The guarantee stores no leg names. Leg semantics are always defined so that zero cover means "not offered".
- **A fifth leg after mainnet** is a carve of more `Leg`s from `_reserved` (32 bytes each) while R9 holds, or an extension account (4d). `MAX_LEGS` is set once, here, with the product list of decision 6 in hand.

#### 4b. Sizes and byte budget

`Guarantee` grows from **377 to 768 bytes** and `ClaimFiling` from **380 to 512 bytes**, discriminator included. ADR 0033's `reserve_config` and `risk_band` and this ADR's `product_id` and `product_version` are named fields of the reset layout, not carves.

**`Guarantee`, 768 bytes,** with every carve planned or named today:

| Block | Bytes | Running |
|---|---|---|
| Discriminator, `version`, `bump` | 10 | 10 |
| `id`, `agency_id`, `refs_hash` | 96 | 106 |
| `reserve_config` (ADR 0033) | 32 | 138 |
| `legs: [Leg; 4]` (cover, paid, provision, pending cover) | 128 | 266 |
| `open_claims`, `status`, `registered_at`, `closed_at`, `close_reason` | 20 | 286 |
| `cover_adjusted_at`, `cover_anniversary_at`, `pending_refs_hash`, `pending_at` (ADR 0032) | 56 | 342 |
| `product_id`, `product_version` (this ADR), `risk_band` (ADR 0033), `extensions` bitmask (4d) | 7 | 349 |
| **`_reserved` at the reset** | **419** | 768 |
| ADR 0012 lifecycle (planned carve): `contract_cap_hash`, `landlord_mandate_hash`, `exoneration_effective_ts`, `keys_returned_ts`, `claims_tail_until_ts` | 88 | 437 |
| `amend_guarantee` room (named in spec §14.2: amendment count and last hash) | 34 | 471 |
| Per-guarantee index metadata (allowance) | 32 | 503 |
| **Free after every carve named today** | **265** (34%) | 768 |

After the planned carve alone (ADR 0012), 331 bytes (43%) stay free. 512 bytes would leave about 76, where #129 is today; 1,024 would cost R$0.51 more per guarantee for room nobody can name yet. 768 is the smallest size that meets R9 with every named need included.

**`ClaimFiling`, 512 bytes:** 190 bytes of live fields, 322 of `_reserved` at the reset, and 208 (41%) free after ADR 0012's planned claim and settlement carves (114 bytes). Today it has 76. Product-specific claim data is the likely next need. See the open question on R9's 256-byte floor below.

#### 4c. Padding rule R9

The implementing PR adds rule **R9** to spec §14.2:

> **R9. Padding floor.** A per-lease account that is never closed (`Guarantee`, `ClaimFiling`) keeps at least 256 bytes **and** at least one third of its size in `_reserved` after every carve planned by an Accepted or Proposed ADR. A singleton keeps at least 128 bytes (it can be reallocated). A design that breaks the floor needs an ADR that either moves data to an extension account or accepts the shortfall.

`padding_holds_every_planned_carve` enforces it: it asserts each planned carve by name and size, then `pad − planned ≥ max(256, SIZE / 3)`. A layout that breaks the floor fails CI. `sizes_are_pinned` pins `GUARANTEE_SIZE == 768` and `CLAIM_FILING_SIZE == 512` (R7), and the layout tests pin `MAX_LEGS == 4`, `size_of::<Leg>() == 32` and the offset of every `legs[i]` field.

#### 4d. A reserved extension account, not built

- **Seed:** `"extension"` joins `RESERVED_SEED_PREFIXES`, for a future `["extension", guarantee, kind: u8]`. Not `"guarantee_ext"`: `"guarantee"` prefixes it, and the seed test (spec §14.7 item 9) refuses any seed that equals or prefixes another. `"extension"` equals and prefixes no live, reserved or retired seed, nor `"product"`, `"segment"` or `"protocol"`.
- **Bitmask now:** `Guarantee.extensions: u16`, carved in the reset. Bit *k* is set when the extension of kind *k* exists; zero means none, so a guarantee without extensions passes every instruction without one (R3).
- **Cold or unbounded data only:** an amendment history beyond the last hash, per-addendum document commitments, recovery (sub-rogação) records. **Never legs**, status or lifecycle timestamps: `file_claim`, `pay_claim` and `remaining_cover` read those, and they stay in the `Guarantee`.
- **When built** (a future ADR): created by the instruction that first writes it, in the same transaction, operator as payer; it lives as long as its guarantee.

#### 4e. Rent

Rent is `(128 + size) × lamports_per_byte`. Measured on mainnet on 2026-11-30 the rate is **5,080 lamports per byte** (SIMD-0437 step 2; devnet 2,575). It changes by feature activation, in either direction (SIMD-0392, SIMD-0438), so the program and clients read `Rent` and never hard-code it.

| Account | Bytes | Lamports at 5,080 | R$ (SOL = R$390.29) | At 6,960 (stress) |
|---|---|---|---|---|
| `Guarantee` today | 377 | 2,565,400 | R$1.00 | — |
| **`Guarantee`** | **768** | **4,551,680** | **R$1.78** | 6,236,160 (R$2.43) |
| `ClaimFiling` today | 380 | 2,580,640 | R$1.01 | — |
| **`ClaimFiling`** | **512** | **3,251,200** | **R$1.27** | — |

The operator pays at `register_guarantee` and `file_claim`. Guarantees and claim filings are kept, never closed, so the rent is a one-off amount that stays locked; it would be refunded on close if closing is ever allowed. At a guarantee fee of 3% of a R$2,000 rent (R$60 a month, the founders' low case), the 768-byte rent is about 3% of the first month's fee; at 10% to 12% it is under 1%. Across 100,000 guarantees the growth from 409 to 768 bytes locks about R$71k.

#### 4f. Evidence

From the research report [Guarantee account space](../research/guarantee-account-space.md) (2026-11-30):

- **Rent.** `getMinimumBalanceForRentExemption` on mainnet returned 2,565,400 lamports for 377 bytes and 650,240 for 0 bytes (5,080 per byte); devnet returned 1,300,375 for 377 bytes (2,575). SIMD-0194 folded the 2× exemption threshold into the constant and SIMD-0437 lowers it in feature-gated steps (6,333, 5,080, 2,575, 1,322, 696). SOL price from CoinGecko on the same day (US$70.68, R$390.29).
- **Audited programs size up front.** Kamino klend keeps 42–57% of `Reserve` and `LendingMarket` as padding and has not changed an account size since `release/v1.1.0`; every feature since was a carve. marginfi v2's per-user `MarginfiAccount` went from 504 to 16 bytes of padding; marginfi added a grow-only resize instruction only for singleton-like accounts (`Bank`, `MarginfiGroup`). Drift v2 runs at about 1% padding, and every feature since launch needed a new side account and more accounts per transaction: the outcome this sizing avoids for `Guarantee`.
- **Why a resize later is a migration.** In Anchor 1.2.0 an `#[account]` decodes with Borsh and ignores trailing bytes, so a longer account reads under a shorter struct, but a shorter account under a longer struct fails with `AccountDidNotDeserialize`. After a size increase every instruction would have to handle both sizes until each guarantee is reallocated (`anchor-lang` 1.2.0, `solana-account-info` 3.1.1 sources).

#### 4g. Rejected mechanisms

- **Two legs and an extension account for legs 3 and up** (the earlier draft of this decision). Rejected: legs are read by `file_claim` and `pay_claim`, so every claim on such a product would load a second account, and the extension's creation is a non-atomic edge. Before mainnet the bytes cost R$0.71 per guarantee.
- **Realloc** (Anchor `realloc`, `Migration<From, To>`). A crank could reach every `Guarantee`, but a shorter account fails to decode under the longer struct (4f), so it means a version bump, an audited migration instruction and a window in which every instruction handles two sizes. Kept as a post-mainnet fallback for singletons only.
- **TLV extensions inside the account** (Token-2022 style). Rejected: breaks fixed size (R2), and needs a parser, a type registry and length checks, built for third-party-extensible standards, not one program's own account.
- **Zero-copy (`AccountLoader`).** Rejected: `repr(C)`, alignment padding and a mixed Borsh and zero-copy codebase, for a gain Anchor places above about 1 KB; a boxed 768-byte account is below it.
- **Compression** (cold or closed guarantees as ZK-compressed state). Rejected: a CPI and a validity proof per access, an indexer dependency, and claims history no longer readable on-chain, to save about R$1.78 per guarantee.

### 5. Enforcement

| Instruction | New account | Checks |
|---|---|---|
| `register_guarantee` | `product` (read-only), seeds from the `product_id` and `product_version` arguments | `product.status == ACTIVE` (`ProductNotActive`); the reserve backs the product, bit `product_id − 1` of `ReserveConfig.product_mask` (`NotEligible`, ADR 0033); for each of the four legs, `meaning == 0` requires cover `0` (`InvalidParameter`). Writes `product_id` and `product_version` to the guarantee. No write to the product, so registrations never contend for its write lock |
| `file_claim` | `product` (read-only), seeds from the guarantee's `product_id` and `product_version` | `category` bit set in the leg's `category_mask` (`CategoryNotAllowed`); the category's rule bits: `RULE_ACCRUAL_WITHIN_LIABILITY` → `accrued_until_ts ≤ liability_end` (`AccruedAfterLiabilityEnd`), `RULE_REQUIRES_RETURN` → `keys_returned_ts != 0` (`KeysNotReturned`). Status of the product is **not** checked: a retired product's guarantees still file |
| `pay_claim` | none | Unchanged. The category was checked at filing; `pay_claim` keeps its rule that nothing but its caps refuses it, and the coverage gate never blocks it |
| `adjust_cover`, `finalize_cover_adjustment` | `product` (read-only) | `adjust_enabled == 1` (`CoverAdjustmentOff`); the interval, window, delay and proposal lifetime come from the product instead of ADR 0032's constants. The **index cap and its expiry stay on the reserve** (`max_cover_adjust_bps`, `max_cover_adjust_until`), and `MAX_COVER_ADJUST_BPS` stays a protocol typo guard |
| `notify_exoneration`, `record_keys_returned` | `product` (read-only) | `claims_tail_secs` and `exoneration_notice_secs` come from the guarantee's product version, not the config. The tail is therefore fixed at **registration** (the version signed), stricter than ADR 0012's "fixed at the transition from the config value then" |

The product is checked by its seeds against the guarantee's stored id and version, so the operator cannot pass a more permissive version. The cost is one more read-only account and a few hundred compute units on these instructions.

ADR 0012's planned `VaultConfig` carves `claims_tail_secs`, `payment_term_secs` and `optional_categories` (17 bytes) are not built; `backstop_amount` and `backstop_commitment_hash` stay on the reserve. The constant `EXONERATION_NOTICE_SECS` is not built. ADR 0032's `COVER_ADJUST_INTERVAL_SECS`, `COVER_ADJUST_WINDOW_SECS` and `COVER_ADJUST_DELAY_SECS` become the rental product v1's values; if #129's code lands before this ADR's, the constants are replaced in the same layout reset.

### 6. Pilot cut: test the market

- **One product:** `product_id = 1`, `product_version = 1`, `kind = 1`, named "rental guarantee v1" in mutav-app. Its rules are exactly what the spec and the current program hard-code: the masks and rule bits of decision 3, code 5 off, legs 1 and 2 used (meaning 1 and meaning 2), legs 3 and 4 unused (meaning 0, cover 0), adjustment on with 365 days, 30 days, 48 hours and 30 days, `exoneration_notice_secs` 120 days, and `claims_tail_secs` and `payment_term_secs` at their ADR 0012 values once spec §12 Q35 and Q36 are settled (`0` until then, which keeps ADR 0012's fail-closed behaviour).
- **One reserve:** ADR 0033's reserve 0, with `product_mask = 0b1`.
- **Built before mainnet:** the `Product` account and its two instructions, `ProtocolConfig.product_count`, the 768-byte `Guarantee` with its four-leg array, the `product_id` and `product_version` written at registration, the 512-byte `ClaimFiling`, rule R9 in the layout test, the `extensions` bitmask and the reserved `"extension"` seed, and every instruction in decision 5 reading its rules from the product. These are layout and account-list changes, which are cheap now and a migration of live per-lease accounts later.
- **Not built until a second guarantee type is sold:** any second product, new category codes, new rule bits, any extension account (only its seed is reserved), and any product-specific UI in the pilot app.
- **Candidate future types,** named generically and not committed to: commercial lease guarantee; utility or service deposit guarantee; B2B supplier or trade-credit guarantee; the insurance add-ons mutav-app already lists, if they ever live on-chain at all (open question below).

### 7. Migration and devnet

- **One layout pass with ADR 0033.** Both ADRs reset the v1 layout once more (ADR 0033 decision 9). This ADR adds its changes to the same pass: the `Product` account, `product_count` in `ProtocolConfig`, the new `Guarantee` (768 bytes, `legs: [Leg; 4]`) and `ClaimFiling` (512 bytes) sizes, the `covers: [u64; 4]` arguments and events, and the new account on the instructions of decision 5. The golden fixtures (`tests/fixtures/layout/v1/`) and offset tables (`tests/tests/layout/v1.rs`) are regenerated once, with ADR 0032's fields in the same layout.
- **Devnet: redeploy under a new throwaway program ID**, as ADR 0033 proposes, then `initialize_protocol`, `create_product(1, 1)` and its activation, then `init_reserve(0)`. The current devnet deploy is demo data and is closed once the app points at the new program.
- **Mainnet:** nothing to migrate; the same sequence on the release program ID (#91).
- **Timing:** before the external audit, so the audited layout is the one that ships.
- **Impact.** Program: the account, two instructions, the checks of decision 5, the category constants and rule bits, one appended error (`ProductNotActive`; the category, eligibility and adjustment errors are reused), two events (`ProductCreated`, `ProductStatusChanged`). Client: Codama regenerated; a PDA helper for products; `register_guarantee` takes `product_id`, `product_version` and `covers: [u64; 4]`, and decoders read `legs[i]` instead of `default_cover` / `exit_cover` (mutav-app's indexer and admin app included, in the same breaking release). App: `/reserve` shows each guarantee's product and version, and a product page decodes the rules. Scripts and governance watch: the expected state lists the pilot product's rules, and `verify-proposal` decodes `create_product` and `set_product_status`. mutav-app: each product version it sells maps to one `(product_id, product_version)`, and a settings change that touches on-chain rules means a new version.

## Amended 2026-12-15 (audit, founder): create_product requires a claims tail and a defined end reason

Audit finding 2. `create_product` used to accept `claims_tail_secs = 0` and an `end_reason_rules` with no `END_DEFINED` slot. `record_liability_end` refuses every guarantee of such a product (`ClaimsTailNotSet`, or no defined reason), so its cover would stay in required coverage until a `VOID` close, which is only open while nothing was paid. `create_product` now refuses both (`InvalidParameter`): `1 ≤ claims_tail_secs ≤ 3 years`, and at least one end reason has `END_DEFINED`. The `ClaimsTailNotSet` check in `record_liability_end` stays as a second line. Product 1 v1 (365-day tail, reasons 1 and 2) is unaffected. The founder accepted on 2026-12-15 that no product version can be created for the real pilot or mainnet until counsel answers spec Q35 (the tail length); devnet and the demo use 365 days as a working value. No change to NAV, coverage or free capital, the gates or the caps.

## Alternatives considered

- **Keep the rental rules as program constants.** No new account. Rejected: a second guarantee type would need a new binary and an audit of rules that could have been data, and every rule change would apply to open contracts at once, against "new contracts only".
- **Rules on the reserve (`ReserveConfig`).** Rejected: a reserve backs several products (ADR 0033), and a reserve parameter change would reach every open guarantee. A product is a contract type; a reserve is capital.
- **Rules copied into each `Guarantee`.** Every guarantee carries its own masks and timings. Rejected: about 80 bytes per lease, a third of the free padding, and the operator would write the rules it is bounded by.
- **Mutable products with a reference counter.** `register_guarantee` increments a count, and edits are allowed while it is `0`. Rejected: every registration would write the product account (write-lock contention), and "draft, then frozen on activation" gives the same guarantee without a counter.
- **Per-product category codes** (each product defines its own list). Rejected: indexers, the transparency page and mutav-app would need a table per product to read a claim, and the same debt would have different codes. One shared vocabulary with per-product masks keeps claims comparable across products.
- **Two legs now, more through an extension account later; realloc; TLV; zero-copy; compression.** Rejected; see decision 4g.
- **1,024-byte `Guarantee`.** Rejected: R$0.51 more per guarantee for room nobody can name yet. R9 shows when a fifth or sixth leg would need it.
- **A bare `product_code: u8` with no version** (an early draft of ADR 0033). Rejected: without a version on the guarantee, a rule change could not be scoped to new contracts.

## Consequences

- **Positive.** The protocol can carry another guarantee type by creating an account, not by a new binary. "A settings change applies to new contracts only" is enforced by the program, not only by mutav-app. Claims share one vocabulary across products. A product can define up to four legs without loading a second account, and `Guarantee` keeps 265 bytes free after every carve named today. The pilot's behaviour is unchanged: product 1 v1 holds today's rules.
- **Negative.** One more account type to audit, two instructions, and one more read-only account on five instructions. Rent per guarantee goes from R$1.00 (377 bytes) to R$1.78 (768 bytes) and per claim filing from R$1.01 to R$1.27 at today's rate, locked while the account lives. The leg array is a breaking change for every decoder (client, pilot app, mutav-app), so it lands in ADR 0033's breaking release or not at all. R9 is a tripwire, not a guarantee: after mainnet the size is fixed, and an unplanned large need still means an extension account or a migration. Retiring the config-level tail and optional categories means a tail value is fixed per product version, and changing it for future contracts needs a new version and its activation.
- **Neutral.** No change to NAV, coverage or free capital, the gates or the caps; pricing stays off-chain. The coverage gate still never blocks a claim payment.
- **Data minimization (ADR 0019).** A product is codes, bit masks and durations; `terms_hash` commits to a public template, never to a contract. `product_id` and `product_version` on a guarantee are coarse, opaque numbers, like ADR 0033's `risk_band`.

## Open questions

- [ ] **Counsel (SUSEP):** do the insurance add-ons mutav-app lists ever live on-chain as products, or do they stay off-chain products? If on-chain, the vocabulary rules of this repo (no insurance terms for the fiança) must still keep the two apart.
- [ ] **Counsel:** which non-rental guarantee types fit a fiança onerosa (commercial lease, utility deposit, supplier guarantee), and what each needs in its instrument.
- [ ] **Founders:** cap the number of products? ADR 0033's `product_mask: u64` already limits a reserve to product ids 1 to 64; a 65th product needs a wider mask (a `ReserveConfig` carve).
- [ ] **Founders:** may one product be backed by reserves in several jurisdictions, or is a product jurisdiction-bound (its exoneration period and adjustment interval are Brazilian rules)?
- [ ] **Founders:** may the pauser and guardians retire a product at once (decision 2a), or only the protocol admin?
- [ ] **Founders:** `ClaimFiling` at 512 bytes leaves 208 bytes after ADR 0012's planned carve: a third of the account, but under R9's 256-byte floor. Either raise it to 560 bytes (the smallest size that meets both parts, 3,495,040 lamports or R$1.36 per claim) or state in R9 that `ClaimFiling` keeps only the one-third part.
- [ ] **Founders:** the protocol bounds on product timings (`MIN_COVER_ADJUST_DELAY_SECS` 24 hours, exoneration notice at most 1 year).

## References

- Research report [Guarantee account space](../research/guarantee-account-space.md) (2026-11-30); key evidence in decision 4f.
- Spec §3.5 (`Guarantee`), §3.5.1 (lifecycle), §3.6 (`ClaimFiling`), §3.13 (claim categories), §5.2 and §5.4 (`register_guarantee`, `file_claim`, `pay_claim`), §8 (caps and constants), §14.2 and §14.7 (layout, seeds).
- ADRs 0006, 0012, 0019, 0020, 0031; 0032 — The yearly rent adjustment raises a guarantee's cover (#129); 0033 — Segmented reserves (Proposed).
- `programs/mutav/src/constants.rs` (`LEG_*`, seeds, `RESERVED_SEED_PREFIXES`, `RETIRED_SEEDS`), `programs/mutav/src/state/guarantee.rs`, `programs/mutav/src/state/claim.rs`.
