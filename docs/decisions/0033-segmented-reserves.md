# 0033 — Segmented reserves

- **Status:** Accepted (Julia, 2026-12-10). Proposed (2026-11-29, revised 2026-11-30 from "per-country reserves"). Deciders: the founders. Addresses [#122](https://github.com/mutav-finance/mutav-protocol-solana/issues/122). Acceptance gate: accepted, or replaced, **before the external audit** and before the mainnet `initialize`. Would amend ADR 0019 (one more reset of the v1 layout, see decision 9) and ADR 0020 (where the protocol admin, pauser and guardians sit). Builds on ADR 0016 (coverage floor 0.10), ADR 0018 (BRS-only pilot), ADR 0019 (opaque ids, no personal or commercial data on-chain), ADR 0031 (authority vocabulary), 0032 — The yearly rent adjustment raises a guarantee's cover (Proposed), 0034 — Role split hardening (in review) and 0035 — Products: guarantee types on-chain (Proposed). Research: [Rent adjustment and cover, §6](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs).
- **Amendment proposed by [ADR 0041](0041-multi-asset-reserves-by-default.md) (Proposed, 2026-12-15):** the config field `reserve_mint`, "the mint the reserve holds", is the reserve's settlement asset, fixed for the life of the reserve. A reserve may hold other assets in asset slots. Several reserves may still share one mint.
- **Spec:** this ADR does not change [`spec.md`](../spec.md). A Proposed ADR changes the spec only when accepted; the implementing PR then updates spec §3 (accounts and seeds), §5.1 (protocol admin and roles), §8 (caps) and §14 (layout) together with the code.
- **Revision (2026-11-30).** Founder direction: "the reserves can be per country, per agency, per product, risk, etc." The first draft seeded the reserve by `["country_reserve", country, mint]`, which hard-codes one dimension: a second dimension would be another seed change and another migration, which this ADR exists to avoid. The reserve is now addressed by an opaque index, and what it accepts is configuration. Second direction: "we need to test the market." Segments come from market data, not ahead of it; decision 8 splits what lands now from what waits. Third direction: MUTAV must accept other guarantee types, whose shared settings (coverage structure, claim types) are a product; 0035 — Products: guarantee types on-chain (Proposed) defines them, and a reserve here backs a set of products.

## Context

`VaultConfig` is seeded by `["config", reserve_mint]` (spec §3.1), so the program holds **one reserve per mint**. Every other reserve account hangs off that config: `VaultState` at `["state", config]`, the vault authority at `["authority", config]`, the share mint, the token accounts (`["reserve", config]`, `["pending_deposits", config]`, `["pending_redemptions", config]`, `["claims", config]`, `["unsolicited", config]`), guarantees at `["guarantee", config, id]`, receipts at `["fee" | "income", config, ref_hash]` and requests at `["deposit" | "redeem", config, seq]`. Claims sit under their guarantee at `["claim", guarantee, notice_ref_hash]`.

MUTAV may want more than one reserve: one per country, but also one for an agency or partner that brings its own capital, one for a guarantee type whose losses behave differently (another product, ADR 0035), or one per risk band. Two reserves on the same mint (two BRL reserves on BRS, or two on one USD stablecoin) would derive the same config address and cannot exist. Each segment also needs its own parameters: an index cap (the index is jurisdiction-specific), a coverage ratio, claim caps and an operator. Today all of them are global to the one config.

Every audited Solana program read for the research solves this the same way: **one program, a parent config, and a child account per market** (Kamino `LendingMarket` → `Reserve`, marginfi `MarginfiGroup` → `Bank`, Drift `State` → market by index, Mango `Group` → `Bank`, Orca `WhirlpoolsConfig` → `FeeTier` → `Whirlpool`). A new market is a new account, with no migration. Drift addresses its markets by a `u16` index taken from a counter in `State`, so what a market is never sits in its address. They also split authority in two tiers (global economics with a global admin, risk settings per market) and start new markets restricted (Mango's fast listing, Kamino's proposer phase).

The program is live on **devnet only**, as a disposable test deploy under a throwaway program ID (`deployments/devnet.json`), with the v1 layout frozen there (ADR 0019, spec §14.2). Mainnet is not deployed and the release program ID is not used yet (#91). Changing the seeds of the main config account is cheap now and a migration of live per-lease accounts after mainnet, which spec §14.2 says cannot be done for accounts such as pending `RedeemRequest`s.

## Proposed decision

### 1. One program, many reserves

The protocol stays **one program**, with one `ReserveConfig` account per reserve. It is not deployed once per country or segment.

- **One audit.** Auditors read one binary; every reserve runs the audited code.
- **One upgrade authority.** One upgrade multisig and one upgrade runbook (spec §14.5), instead of one per deployment.
- **One client.** One Codama client and one IDL; mutav-app decodes every reserve with the same decoders.
- **No drift.** Deployments per segment would fall out of step through upgrades missed or applied in a different order, and each would need its own verifiable build and conformance table (ADR 0031).

### 2. Address by opaque index

| Account | Seeds | Holds |
|---|---|---|
| `ProtocolConfig` (new) | `["protocol"]`, one per program | The protocol admin and its pending handover, the pauser, the guardians, the global pause, the fee take rate, the **hard bounds** every reserve must sit inside (decision 5), and `reserve_count: u32` |
| `ReserveConfig` (replaces `VaultConfig`) | `["segment", reserve_index: u32 LE]` | The reserve's attributes (decision 3), parameters and roles (decision 5), its own `reserve_index`, and `protocol: Pubkey` |
| `VaultState` | `["state", reserve_config]` | The reserve's accounting, as today, plus `reserve_config: Pubkey` |
| Vault authority, share mint, token accounts | `["authority", reserve_config]`, `["share_mint", reserve_config]`, `["reserve", reserve_config]`, `["pending_deposits", reserve_config]`, `["pending_redemptions", reserve_config]`, `["claims", reserve_config]`, `["unsolicited", reserve_config]` | One set per reserve. The seeds keep today's prefixes; only the parent changes |
| `Guarantee` | `["guarantee", reserve_config, id]` | As today, plus `reserve_config: Pubkey` and `risk_band` (decision 4); `product_id` and `product_version` come from ADR 0035 |
| `ClaimFiling` | `["filing", reserve_config, agency_key, agency_seq_le, notice_ref_hash]` (ADR 0036) | Under the reserve key. The prefix is `"filing"`, not `"claim"`: `"claim"` is a prefix of the live `"claims"` token-account seed, and the layout pass checks every pair of seeds for prefixes with no exception (implementation note, layout pass D23) |
| `IncomeReceipt`, `DepositRequest`, `RedeemRequest` | `["fee" \| "income", reserve_config, ref_hash]`, `["deposit" \| "redeem", reserve_config, seq]` | As today, plus `reserve_config: Pubkey` |

- **The index.** `init_reserve` (protocol admin only) takes `reserve_index` equal to `ProtocolConfig.reserve_count`, creates the account and increments the counter, so indexes are dense, never reused and never chosen by the caller. The index says nothing about the reserve: no country, agency, product or band is in any address. A reserve's attributes can change without moving it, and a new kind of segment needs no new seed.
- **Why `"segment"`.** The natural prefix, `"reserve"`, is taken: `RESERVE_SEED` is the reserve token account at `["reserve", config]`. PDA seeds are hashed without separators, and the layout tests (spec §14.7 item 9) refuse any seed that equals or prefixes another, so `"reserve"` is refused, and so are `"reserve_cfg"` and `"reserve_config"` (both start with `"reserve"`). `"segment"` equals and prefixes no live, reserved (`"exit_buffer"`, `"exit_limit"`, `"instant_exit"`, `"adapter_state"`, `"notice"`) or retired seed (`"agency"`, `"payout"`, `"holder"`), and no other seed prefixes it. The account keeps the name `ReserveConfig`; only its seed prefix says "segment". `"protocol"` collides with nothing either.
- **`"config"` is retired.** It joins `RETIRED_SEEDS`, so a stale client can never address an account under the old derivation. The first draft's `"country_reserve"` was never deployed and needs no retirement.
- **`has_one` everywhere.** Every instruction context checks `reserve_config.protocol == protocol`, `vault_state.reserve_config == reserve_config`, and the same for receipts. The seeds already bind each child to its parent; the stored key is defence in depth, and it lets an indexer filter one reserve's accounts with a `memcmp` on a fixed offset. *Implementation note (layout pass):* ADR 0036's `Guarantee` stores neither its reserve nor its agency key, so there is no `guarantee.reserve_config` to compare; the guarantee's seeds `["guarantee", reserve_config, agency_key, agency_seq]` bind it, and every context re-derives the address from the instruction arguments. The request accounts keep the pilot layout without a stored reserve; their seeds bind it.
- **No cross-reserve instruction.** No instruction takes two `ReserveConfig`s. Money never moves between reserves inside the program; each reserve's coverage, NAV and queues stand alone.

### 3. What a reserve is: attributes as config fields

| Field | Type | Meaning |
|---|---|---|
| `jurisdiction` | `[u8; 2]` | ISO 3166-1 alpha-2, upper-case ASCII (`b"BR"`). `init_reserve` refuses any byte outside `A`–`Z`; the program does not check the ISO list |
| `reserve_mint` | `Pubkey` | The mint the reserve holds, as today. Several reserves may share one mint |
| `product_mask` | `u64` | The set of `product_id`s the reserve backs (ADR 0035): bit `n` set means product `n` is accepted, for `product_id < 64`. A fixed bitmap, not a list: fixed size in a frozen layout, one AND per check with no account to load, and a widened set is a one-word update. 64 guarantee types is far beyond any plan; if ever exceeded, a second word is carved from `ReserveConfig` padding. Product 0 is "unset" and never accepted. A reserve backs every version of a product it accepts; the version is recorded on the guarantee by ADR 0035 |
| `risk_band_min`, `risk_band_max` | `u8`, `u8` | The accepted range of risk-band indexes, inclusive. Bands are the operator's off-chain score bands, published only as indexes: no score, no inputs, no band names on-chain |
| `agency_root` | `[u8; 32]` | Agency scope. All zero: open to every agency. Otherwise the merkle root of the opaque `agency_id`s the reserve accepts (leaves are `sha256(agency_id)`); the list itself stays with the operator. *Implementation note (layout pass D18):* the proof is not built, so `init_reserve` and `set_reserve_config` require `agency_root` to be zero and no field claims a check the binary does not run |
| `reserve_admin` | `Pubkey` | Optional; zero means the protocol admin (decision 6) |

The reserve's own parameters (decision 5) sit beside these: caps, coverage ratio, the index cap and its expiry, the new-cover budget (ADR 0034), the status bitflags including `SANDBOX`, the operator and the token accounts. Every attribute is editable by the reserve admin (`reserve_admin`, or the protocol admin while it is zero) within the protocol bounds; editing one never moves the account or its children. Narrowing an attribute (dropping a product, a band or an agency) applies to new registrations only; guarantees already registered keep their cover.

### 4. Eligibility at `register_guarantee`

The guarantee carries `product_id` and `product_version` (ADR 0035) and `risk_band: u8`, written at registration; it already carries the opaque `agency_id`. The **operator chooses the reserve off-chain**; the program enforces that the reserve accepts the guarantee. When enforced (decision 8), `register_guarantee` refuses with `NotEligible` when:

- `product_id` is 0, is 64 or more, or its bit is not set in `product_mask`;
- `risk_band` is outside `[risk_band_min, risk_band_max]`;
- `agency_root` is non-zero and the merkle proof passed as an instruction argument (depth bounded, for example ≤ 16 levels, to cap compute units) does not prove `sha256(agency_id)` against it. (Not built in the layout pass: `agency_root` must be zero, see decision 3.)

**Bytes.** The layout reset (decision 9) uses ADR 0035's sizes: `Guarantee` 768 bytes and `ClaimFiling` 512, discriminator included, under the padding floor R9 (ADR 0035 decision 4). `reserve_config: Pubkey` (32 bytes) and `risk_band: u8` (1) are named fields of the reset layout, not carves, as are ADR 0035's `product_id` and `product_version`. The byte budget, with the ADR 0012 lifecycle carve and the `amend_guarantee` room, is ADR 0035's table (decision 4b): 265 bytes stay free in `Guarantee` after every carve named today.

**Data minimization (ADR 0019).** A product id and a band index are coarse, opaque numbers: no score, no rent, no name. They are still a risk signal about one lease, grouped by the public `agency_id`; whether bands are published at all is an open question for counsel, and until it is answered the pilot writes band 0 (decision 8).

### 5. Which parameters sit at which level

| Level | Parameters |
|---|---|
| **Protocol** (`ProtocolConfig`) | Hard bounds no reserve may exceed: the coverage floor (0.10, ADR 0016; may only be raised above the compiled `MIN_COVERAGE_RATIO_BPS`), the highest index cap a reserve may set, the per-update typo guards (such as the 5,000 bps bound on a single change); the guardians; the pauser and the global pause; the fee take rate (`fee_take_bps`, program maximum 30%); `reserve_count` |
| **Product** (`Product`, ADR 0035) | Shared by every guarantee of a type, in any reserve: each leg's meaning, the allowed claim categories, and the index-adjustment rules (period, window, delay, catch-up), which ADR 0035 moves from ADR 0032's reserve settings. Immutable and versioned |
| **Reserve** (`ReserveConfig`) | Eligibility attributes (decision 3); the index cap and its valid-until date, kept here because the index is jurisdiction-specific; the coverage ratio `c`; the caps (`max_tvl`, cover per guarantee, claim caps per call and per 31 days, request sizes, `stress_buffer`, `max_nav_move_bps`, `max_queue_wait_secs`, `max_reinstate_age`); the new-cover budget per period (ADR 0034, PC-43); status bitflags (decision 7); the operator; the reserve mint, the payments and treasury token accounts, the investor allowlist root and the MUTAV capital wallet; `reserve_admin`; the reserve's own pause |
| **Guarantee** | The cover per leg (`legs: [Leg; 4]`, ADR 0035), the anniversary and the pending adjustment (ADR 0032), and its eligibility attributes: `product_id` and `product_version` (ADR 0035), `risk_band`, and the existing `agency_id` |

- **Whole-config validation.** Every reserve update, sparse or not, re-validates the whole `ReserveConfig` against the `ProtocolConfig` bounds, as `set_config` already re-validates the whole config today.
- **A tightened bound applies at once.** Gates read the effective value, the stricter of the reserve's value and the protocol bound (for example `max(c, protocol floor)`), so raising a protocol bound takes effect in every reserve without rewriting each one. A reserve update that would sit outside a bound is refused.
- **Pause.** A reserve is paused when the global pause or its own pause is set. Pause never blocks a claim payment, at either level (ADR 0008, ADR 0020). *Implementation note (layout pass D19):* the first build has the **global pause only** (`ProtocolConfig.paused`); the per-reserve pause, with ADR 0034's pause expiry, is a planned carve in `ReserveConfig._reserved`.
- **Fees.** The take rate is protocol-level, as in Kamino where fees go to the global admin. The treasury token account stays per reserve, because it holds that reserve's mint; the protocol admin sets it.

### 6. Authority

Two options, for the founders:

- **(a) One protocol admin overall.** One Squads multisig is the protocol admin of `ProtocolConfig` and of every reserve. Simplest; one signing ceremony.
- **(b) A reserve admin per reserve, under global bounds.** `ReserveConfig.reserve_admin` holds a separate multisig per reserve (Kamino's owner per market). It sets that reserve's parameters and attributes inside the protocol bounds. The protocol admin keeps the bounds, the take rate, reserve creation and promotion (decision 7), and the guardians and pauser.

**Proposed:** (a) for the pilot, with the field for (b) in the layout from the start. `reserve_admin` zero means the protocol admin, so (b) is a `set_reserve_admin` call later and never a migration. The operator is per reserve in both options. The upgrade authority stays one multisig, separate from the protocol admin (ADR 0020). The pauser and guardians are protocol-level and may act on any reserve: they only tighten (pause, set restrictive status bits), and loosening needs the protocol admin, the one-way ratchet of Kamino, marginfi, Mango and Drift. ADR 0034 may refine who holds which of these roles; this ADR fixes only the level each role sits at.

**Role distinctness (as built, audit #5 AV-P2-2, decision b1, Julia 2026-12-09):** `init_reserve` and `propose_operator` create a permanent `OperatorKey` marker (`["operator_key", key]`) for the operator or proposed key; a pauser, admin or guardian change passes only the new key's marker and refuses a key whose marker exists, at propose and again at accept. So no protocol role key was ever an operator key, and the check does not depend on the number of reserves. *Corrected:* the first build (layout pass 2.11c) read every `ReserveConfig`, and this ADR said that was bounded by the transaction account limit "(64, more with a lookup table)". Lookup tables do not raise it: a transaction locks at most 64 accounts whether they are listed inline or through a table, so that design capped the reserve count (about 60, fewer through Squads).

**Open for counsel:** whether a country's rules, or a per-agency or whitelabel arrangement, require a reserve to be controlled by a separate entity or multisig. If so, option (b) is used for that reserve.

### 7. A new reserve starts in a sandbox

`init_reserve` creates a reserve with the status bit `SANDBOX` set:

- No `register_guarantee`, so no cover is outstanding.
- Capital flows are limited by low caps set at creation (a small `max_tvl` and `max_request`).
- Claims are unaffected; with no guarantees there are none to pay.

Only the protocol admin clears `SANDBOX` (`promote_reserve`), through its time lock, after the reserve's attributes, parameters, operator, payments and treasury accounts are checked. Guardians and the pauser may set `SANDBOX` or other restrictive bits again at once; clearing them needs the protocol admin. This follows Mango's fast-listing limits and Kamino's proposer phase.

### 8. What the pilot needs now vs what waits for market data

Founder direction: "we need to test the market." Segments are cut from claims and demand data, not built ahead of it. The test for "now": cheap before mainnet, a migration after.

**Now, before mainnet:**

- the opaque-index seeds (`["segment", index]`), `ProtocolConfig` with its bounds, guardians, global pause and counter, and children under the reserve key with `has_one` checks;
- the attribute fields of decision 3 **in the layout but not enforced**. The pilot reserve is index 0: `BR`, BRS, every product, every band, open to every agency, so every eligibility check would pass trivially anyway;
- `risk_band` as a `Guarantee` field, **written at registration** (band 0 until counsel answers on publishing bands), beside ADR 0035's `product_id` and `product_version`, so the data exists from the first lease.

**When claims and demand data justify a second reserve:** enforcing eligibility (product mask, band range, agency merkle proof), the sandbox and `promote_reserve`, `set_reserve_admin` and per-reserve admins, and a shared backstop. Each is an instruction or a check in an upgrade, not a layout change.

**Signals that would justify a second reserve:**

- an agency or partner bringing its own first-loss capital (a per-agency or whitelabel reserve);
- a product (another guarantee type, ADR 0035) whose loss profile differs from the fiança's;
- a risk band whose loss rate diverges from the pool's;
- a second jurisdiction.

### 9. Migration and timing

- **Mainnet.** Nothing to migrate. The mainnet `initialize_protocol` creates `ProtocolConfig`; `init_reserve` creates reserve 0 (`BR`, BRS mint, all products, all bands, open), which is today's `["config", mint]` reserve with the ADR 0028 pilot parameters.
- **Devnet: redeploy, not re-initialise.** Proposed: a fresh deploy under a new throwaway program ID, then `initialize_protocol` and `init_reserve` for reserve 0. An upgrade of the live program with re-initialised accounts is rejected:
  - the live `VaultConfig` at `["config", mint]` and every child account stay owned by the program, under a struct whose layout the new binary no longer has, and v1 has no close instruction for them;
  - the frozen v1 layouts and their golden fixtures assert the old struct names and offsets; an in-place upgrade would have to keep decoding them, or misread them;
  - the devnet deploy is recorded as disposable, its program ID is a throwaway, and its data is demo data.
  The old program is closed (`solana program close`) once the app points at the new one. The release program ID (#91) is unaffected.
- **The v1 layout is reset once more.** ADR 0019 called itself the last pre-freeze edit. This ADR would amend that: the new account set is frozen as v1 of the new deploy, and the golden fixtures (`tests/fixtures/layout/v1/`) and offset tables (`tests/tests/layout/v1.rs`) are regenerated one last time. The rules of spec §14.2 apply unchanged from that deploy on. To reset only once, the ADR 0032 guarantee fields land in the same layout, or ADR 0032's code lands after this one. The reset also resizes the per-lease accounts under spec §14.2 R9, as ADR 0035 decides: `Guarantee` 768 bytes and `ClaimFiling` 512. Rent at 768 bytes is 4,551,680 lamports at 5,080 lamports per byte (mainnet, 2026-11-30), paid by the operator at registration.
- **Impact.**
  - **Program:** `ProtocolConfig` and `ReserveConfig` replace `VaultConfig`; `initialize` splits into `initialize_protocol` and `init_reserve`; `register_guarantee` takes `risk_band` (the product fields are ADR 0035's); `promote_reserve`, `set_reserve_admin` and the eligibility checks follow when a second reserve is justified (decision 8); every instruction context takes the protocol and reserve accounts with `has_one` checks; `"config"` is retired and `"segment"` and `"protocol"` are added to the seed tests.
  - **Client:** Codama regenerated; PDA helpers take `reserve_index`; a major version, because every instruction's accounts change.
  - **App:** reads reserve 0 by index from its cluster config; `/reserve`, `/operator` and `/admin` show it; a reserve selector only when a second reserve exists.
  - **Scripts:** `scripts/devnet/` (`deploy`, `init`, `verify`, `caps`, `roles`, `allowlist`, `dry-run`) and the `vault_config.bin` and `vault_state.bin` fixtures.
  - **Governance watch:** `governance/expected-state.devnet.json` and `scripts/governance/lib/checks.ts` check `ProtocolConfig`, the counter and each reserve's attributes; `verify-proposal` intents name the new accounts.
  - **Layout fixtures and tests:** the golden v1 fixtures and offset tables regenerated; every LiteSVM setup helper; new tests for the jurisdiction check, the counter, bound validation, the effective-value rule and the `has_one` refusals across two reserves (the sandbox and eligibility tests land with their instructions).
  - **Records and docs:** `deployments/devnet.json` (program ID, protocol and reserve addresses), spec §3, §5.1, §8 and §14, the accounts and glossary pages; mutav-app's indexer decoders and its reserve-selection rule.
- **Timing.** It **must land before the external audit**, so the audited layout is the one that ships, and before the release build with the declared program ID (#91).

### 10. One guarantee, one reserve

A guarantee belongs to exactly one reserve, fixed by its seeds. Its cover is never split across reserves, and claims are paid from that reserve only. A shared protocol-level backstop that tops up a segment under stress is **deferred** and listed as an open question: it would be the first instruction that moves money between reserves, and it reopens the contagion that isolation closes.

### 11. The trade-off: capital fragmentation

Splitting one pool into several has a cost:

- each reserve needs its own coverage (the 0.10 floor and the reserve's `c`) and its own stress buffer, so the same capital backs less total cover;
- smaller pools are more volatile: one bad agency or band moves a small reserve's NAV and coverage much more than a large one's;
- diversification across segments is lost: losses in one segment are not offset by guarantee fees from another.

In exchange: **isolation** (a segment's losses never reach another segment's capital), **tailored pricing and limits** per segment, and a **story per agency or product** that a partner can verify on-chain.

**Guidance.** The program supports many reserves; the **pilot runs one** (reserve 0: `BR`, BRS, all products, open to all agencies) until claims data justifies a split (decision 8). Per-agency reserves fit where the agency brings its own capital (first loss or whitelabel), not as a default. Risk tranching (senior and junior shares inside one reserve) is a different mechanism and out of scope here.

## Alternatives considered

- **A deployment per country or segment.** Each gets its own program ID and accounts. Rejected: one audit per deployment or an unaudited copy, one upgrade authority and runbook each, clients per program ID, and code that drifts through upgrades applied at different times. No program in the research does this for markets.
- **Keep one config per mint.** No change now. Rejected: two reserves on one stablecoin (BRS, or a USD stablecoin) could not both exist, and per-segment parameters would still be global to the mint. Fixing it after mainnet is a migration of live per-lease accounts, which spec §14.2 says cannot reach pending requests.
- **Seeds per dimension** (`["country_reserve", country, mint]`, the first draft, or `["agency_reserve", agency_id, mint]`). Rejected: each new dimension is a new seed, and every account under it a migration; a reserve that is both per country and per product has no natural seed.
- **A 32-byte hash of the attributes as the seed.** Rejected: attributes must be editable (add a product, widen a band, admit an agency) without moving the account and every child under it.
- **One pooled reserve with per-segment sub-accounting only.** Counters per agency, product or band inside one reserve. Rejected as the mechanism: isolation is weaker, since every segment's claims are paid from the same capital, so a reserve cannot be ring-fenced for a partner's first-loss capital. The pilot's single reserve with `product_id` and `risk_band` recorded gives the sub-accounting data without the promise.
- **Per-segment parameters on the guarantee only.** Each guarantee carries its own index cap, window and catch-up rule. Rejected: the operator would write the rules it is bounded by, the coverage ratio and claim caps would still be shared, and there would be no per-segment budget, pause or sandbox.

## Consequences

- **Positive.** A new segment of any kind is a new account and an edit of its attributes, with no migration. Reserves are isolated: separate coverage, NAV, queues, caps and operators. Hard bounds and the take rate stay in one place. Separate control per reserve, if counsel requires it, is a setting. The pilot records product and band from the first lease, so the data that would justify a split exists.
- **Negative.** A breaking change to every instruction's accounts, the client, the app, the scripts and the governance watch; one more reset of the v1 layout and a devnet redeploy. Two more accounts per transaction (`ProtocolConfig` and the reserve), a few more compute units for the `has_one` checks, 32 bytes more on each per-lease account (within the 768-byte `Guarantee` and 512-byte `ClaimFiling` of ADR 0035). Once split, capital is fragmented (decision 11).
- **Neutral.** No economic behaviour changes for the pilot reserve: the same gates, formulas and caps, read from `ReserveConfig` instead of `VaultConfig`, and eligibility is not enforced. The coverage gate still never blocks a claim payment.

## Open questions

- [ ] **Counsel:** does any country, or a per-agency or whitelabel arrangement, require a reserve to be ring-fenced or controlled separately (its own entity or multisig)? Decides option (a) or (b) per reserve (decision 6).
- [ ] **Counsel:** may risk bands be published on-chain as indexes on each guarantee (ADR 0019, LGPD), given that `agency_id` already groups guarantees by agency? Until answered, the pilot writes band 0.
- [ ] **Founders:** a shared protocol-level backstop that tops up a segment under stress: wanted, and funded by whom (decision 10)?
- [ ] **Founders:** confirm the "now vs later" split (decision 8) and the signals that would justify a second reserve.
- [ ] **Founders:** do reserves in one currency share a mint (BRS), or does each take its own? Both fit the seeds; sharing a mint shares the issuer risk (ADR 0018).
- [ ] **Founders:** option (a) or (b) for the pilot (decision 6), and the sandbox caps a new reserve starts with (decision 7).
- [ ] **Implementation:** read the audit reports (OtterSec, Neodyme, Zellic, OffsideLabs) for Kamino, marginfi and Drift on per-market isolation findings, and fold them into the implementing PR's tests.

## References

- Issue [#122](https://github.com/mutav-finance/mutav-protocol-solana/issues/122).
- Research: [Rent adjustment and cover, §6 One reserve per country, and role splits in production Solana programs](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs) (Kamino, marginfi, Drift, Mango, Orca, Squads, with sources).
- Spec §3 (accounts and seeds), §8 (caps), §14 (layout and upgrade rules, §14.7 item 9 seed tests).
- ADRs 0008, 0012, 0016, 0018, 0019, 0020, 0028, 0031; 0032 — The yearly rent adjustment raises a guarantee's cover (#129); 0034 — Role split hardening; 0035 — Products: guarantee types on-chain (Proposed).
- `programs/mutav/src/constants.rs` (seeds, `RESERVED_SEED_PREFIXES`, `RETIRED_SEEDS`), `programs/mutav/src/state/`, [`deployments/devnet.json`](../../deployments/devnet.json).
