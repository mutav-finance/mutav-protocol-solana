# 0033 — Per-country reserves

- **Status:** Proposed (2026-11-29), draft for founder review. Deciders: the founders. Addresses [#122](https://github.com/mutav-finance/mutav-protocol-solana/issues/122). Acceptance gate: accepted, or replaced, **before the external audit** and before the mainnet `initialize`. Would amend ADR 0019 (one more reset of the v1 layout, see decision 7) and ADR 0020 (where the protocol admin, pauser and guardians sit). Builds on ADR 0016 (coverage floor 0.10), ADR 0018 (BRS-only pilot), ADR 0031 (authority vocabulary), 0032 — The yearly rent adjustment raises a guarantee's cover (Proposed) and 0034 — Role split hardening (in review). Research: [Rent adjustment and cover, §6](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs).
- **Spec:** this ADR does not change [`spec.md`](../spec.md). A Proposed ADR changes the spec only when accepted; the implementing PR then updates spec §3 (accounts and seeds), §5.1 (protocol admin and roles), §8 (caps) and §14 (layout) together with the code.

## Context

`VaultConfig` is seeded by `["config", reserve_mint]` (spec §3.1), so the program holds **one reserve per mint**. Every other reserve account hangs off that config: `VaultState` at `["state", config]`, the vault authority at `["authority", config]`, the share mint, the token accounts (`["reserve", config]`, `["pending_deposits", config]`, `["pending_redemptions", config]`, `["claims", config]`, `["unsolicited", config]`), guarantees at `["guarantee", config, id]`, receipts at `["fee" | "income", config, ref_hash]` and requests at `["deposit" | "redeem", config, seq]`. Claims sit under their guarantee at `["claim", guarantee, notice_ref_hash]`.

MUTAV plans to run outside Brazil. A second country on the same mint (for example a second BRL reserve on BRS, or two reserves on one USD stablecoin) would derive the same config address as the first and cannot exist. Each country also needs its own parameters: an index cap (IPCA or IGP-M, ICL, IRAV), an adjustment period and window (yearly in Brazil, every three or four months in Argentina, ADR 0032), a coverage ratio, claim caps and an operator. Today all of them are global to the one config.

Every audited Solana program read for the research solves this the same way: **one program, a parent config, and a child account per context** (Kamino `LendingMarket` → `Reserve`, marginfi `MarginfiGroup` → `Bank`, Drift `State` → market by index, Mango `Group` → `Bank`, Orca `WhirlpoolsConfig` → `FeeTier` → `Whirlpool`). A new context is a new account, with no migration. They also split authority in two tiers (global economics with a global admin, risk settings per market) and start new markets restricted (Mango's fast listing, Kamino's proposer phase).

The program is live on **devnet only**, as a disposable test deploy under a throwaway program ID (`deployments/devnet.json`), with the v1 layout frozen there (ADR 0019, spec §14.2). Mainnet is not deployed and the release program ID is not used yet (#91). Changing the seeds of the main config account is cheap now and a migration of live per-lease accounts after mainnet, which spec §14.2 says cannot be done for accounts such as pending `RedeemRequest`s.

## Proposed decision

### 1. One program, one account per country reserve

The protocol stays **one program**, with one reserve account per country and mint. It is not deployed once per country.

- **One audit.** Auditors read one binary; every country runs the audited code.
- **One upgrade authority.** One upgrade multisig and one upgrade runbook (spec §14.5), instead of one per deployment.
- **One client.** One Codama client and one IDL; mutav-app decodes every country with the same decoders.
- **No drift.** Deployments per country would fall out of step through upgrades missed or applied in a different order, and each would need its own verifiable build and conformance table (ADR 0031).

### 2. Account hierarchy and seeds

| Account | Seeds | Holds |
|---|---|---|
| `ProtocolConfig` (new) | `["protocol"]`, one per program | The protocol admin and its pending handover, the pauser, the guardians, the global pause, the fee take rate, and the **hard bounds** every reserve must sit inside (decision 3) |
| `ReserveConfig` (replaces `VaultConfig`) | `["country_reserve", country, reserve_mint]` | The country reserve's parameters and roles (decision 3), with `protocol: Pubkey` |
| `VaultState` | `["state", reserve_config]` | The reserve's accounting, as today, plus `reserve_config: Pubkey` |
| Vault authority, share mint, token accounts | `["authority", reserve_config]`, `["share_mint", reserve_config]`, `["reserve", reserve_config]`, `["pending_deposits", reserve_config]`, `["pending_redemptions", reserve_config]`, `["claims", reserve_config]`, `["unsolicited", reserve_config]` | One set per reserve. The seeds keep today's prefixes; only the parent changes |
| `Guarantee` | `["guarantee", reserve_config, id]` | As today, plus `reserve_config: Pubkey` |
| `ClaimFiling` | `["claim", guarantee, notice_ref_hash]` | Unchanged seeds; reaches its reserve through the guarantee |
| `IncomeReceipt`, `DepositRequest`, `RedeemRequest` | `["fee" \| "income", reserve_config, ref_hash]`, `["deposit" \| "redeem", reserve_config, seq]` | As today, plus `reserve_config: Pubkey` |

- **`country`** is the ISO 3166-1 alpha-2 code as `[u8; 2]` of upper-case ASCII (`b"BR"` for Brazil). `init_reserve` refuses any byte outside `A`–`Z`. The program does not check the code against the ISO list; the protocol admin creates every reserve (decision 5).
- **Why `"country_reserve"` and not `"reserve_config"`.** `"reserve"` is a prefix of `"reserve_config"`. PDA seeds are hashed without separators, and the layout tests (spec §14.7 item 9) already refuse any seed that equals or prefixes another; a non-prefixed name keeps that rule simple. `"protocol"` collides with no live, reserved or retired seed.
- **`"config"` is retired.** It joins `RETIRED_SEEDS` (`"agency"`, `"payout"`, `"holder"`), so a stale client can never address an account under the old derivation.
- **`has_one` everywhere.** Every instruction context checks `reserve_config.protocol == protocol`, `vault_state.reserve_config == reserve_config`, `guarantee.reserve_config == reserve_config` (and the filing's `guarantee`), and the same for receipts and requests. The seeds already bind each child to its parent; the stored key is defence in depth, and it lets an indexer filter one country's accounts with a `memcmp` on a fixed offset.
- **No cross-reserve instruction.** No instruction takes two `ReserveConfig`s. Money never moves between country reserves inside the program; each reserve's coverage, NAV and queues stand alone.

### 3. Which parameters sit at which level

| Level | Parameters |
|---|---|
| **Protocol** (`ProtocolConfig`) | Hard bounds no reserve may exceed: the coverage floor (0.10, ADR 0016; may only be raised above the compiled `MIN_COVERAGE_RATIO_BPS`), the highest index cap a reserve may set, the per-update typo guards (such as the 5,000 bps bound on a single change); the guardians; the pauser and the global pause; the fee take rate (`fee_take_bps`, program maximum 30%) |
| **Country reserve** (`ReserveConfig`) | The index cap and its valid-until date; the adjustment period, window and catch-up rule (ADR 0032); the coverage ratio `c`; the caps (`max_tvl`, cover per guarantee, claim caps per call and per 31 days, request sizes, `stress_buffer`, `max_nav_move_bps`, `max_queue_wait_secs`, `max_reinstate_age`); a budget for new cover per period (PC-43); status bitflags (decision 5); the operator; the reserve mint, the payments and treasury token accounts, the investor allowlist root and the MUTAV capital wallet; the reserve's own pause |
| **Guarantee** | The cover (`default_cover`, `exit_cover`), the anniversary, and the pending adjustment (ADR 0032) |

- **Whole-config validation.** Every reserve update, sparse or not, re-validates the whole `ReserveConfig` against the `ProtocolConfig` bounds, as `set_config` already re-validates the whole config today.
- **A tightened bound applies at once.** Gates read the effective value, the stricter of the reserve's value and the protocol bound (for example `max(c, protocol floor)`), so raising a protocol bound takes effect in every reserve without rewriting each one. A reserve update that would sit outside a bound is refused.
- **Pause.** A reserve is paused when the global pause or its own pause is set. Pause never blocks a claim payment, at either level (ADR 0008, ADR 0020).
- **Fees.** The take rate is protocol-level, as in Kamino where fees go to the global admin. The treasury token account stays per reserve, because it holds that reserve's mint; the protocol admin sets it.

### 4. Authority

Two options, for the founders:

- **(a) One protocol admin overall.** One Squads multisig is the protocol admin of `ProtocolConfig` and of every reserve. Simplest; one signing ceremony.
- **(b) A protocol admin per reserve, under global bounds.** `ReserveConfig.reserve_admin` holds a separate multisig per country (Kamino's owner per market). It sets that reserve's parameters inside the protocol bounds. The protocol admin keeps the bounds, the take rate, reserve creation and promotion (decision 5), and the guardians and pauser.

**Proposed:** (a) for the pilot, with the field for (b) in the layout from the start. `reserve_admin` zero means the protocol admin, so (b) is a `set_reserve_admin` call later and never a migration. The operator is per reserve in both options. The upgrade authority stays one multisig, separate from the protocol admin (ADR 0020). The pauser and guardians are protocol-level and may act on any reserve: they only tighten (pause, set restrictive status bits), and loosening needs the protocol admin, the one-way ratchet of Kamino, marginfi, Mango and Drift. ADR 0034 may refine who holds which of these roles; this ADR fixes only the level each role sits at.

**Open for counsel:** whether a country's rules require that country's reserve to be controlled by a separate entity or multisig. If they do, option (b) is used for that reserve.

### 5. A new reserve starts in a sandbox

`init_reserve` (protocol admin only) creates a reserve with the status bit `SANDBOX` set:

- No `register_guarantee`, so no cover is outstanding.
- Capital flows are limited by low caps set at creation (a small `max_tvl` and `max_request`).
- Claims are unaffected; with no guarantees there are none to pay.

Only the protocol admin clears `SANDBOX` (`promote_reserve`), through its time lock, after the reserve's parameters, operator, payments and treasury accounts are checked. Guardians and the pauser may set `SANDBOX` or other restrictive bits again at once; clearing them needs the protocol admin. This follows Mango's fast-listing limits and Kamino's proposer phase, where a reserve may be configured freely only before it holds deposits.

### 6. Rent adjustment per reserve

The ADR 0032 settings (index cap and valid-until date, period, window, catch-up rule) live on `ReserveConfig`, not on `ProtocolConfig`. The protocol bound caps the highest index cap any reserve may set. The new-cover budget per period (PC-43) is per reserve, because it bounds what one operator can add to one reserve's cover.

### 7. Migration and timing

- **Mainnet.** Nothing to migrate. The mainnet `initialize` creates `ProtocolConfig` and the Brazil reserve at `["country_reserve", b"BR", BRS mint]`. Today's `["config", mint]` reserve becomes that Brazil reserve, with the ADR 0028 pilot parameters.
- **Devnet: redeploy, not re-initialise.** Proposed: a fresh deploy under a new throwaway program ID, then `initialize_protocol` and `init_reserve` for `BR`. An upgrade of the live program with re-initialised accounts is rejected:
  - the live `VaultConfig` at `["config", mint]` and every child account stay owned by the program, under a struct whose layout the new binary no longer has, and v1 has no close instruction for them;
  - the frozen v1 layouts and their golden fixtures assert the old struct names and offsets; an in-place upgrade would have to keep decoding them, or misread them;
  - the devnet deploy is recorded as disposable, its program ID is a throwaway, and its data is demo data.
  The old program is closed (`solana program close`) once the app points at the new one. The release program ID (#91) is unaffected.
- **The v1 layout is reset once more.** ADR 0019 called itself the last pre-freeze edit. This ADR would amend that: the new account set is frozen as v1 of the new deploy, and the golden fixtures (`tests/fixtures/layout/v1/`) and offset tables (`tests/tests/layout/v1.rs`) are regenerated one last time. The rules of spec §14.2 apply unchanged from that deploy on. To reset only once, the ADR 0032 guarantee fields land in the same layout, or ADR 0032's code lands after this one.
- **Impact.**
  - **Program:** `ProtocolConfig` and `ReserveConfig` replace `VaultConfig`; `initialize` splits into `initialize_protocol` and `init_reserve`; `promote_reserve` and `set_reserve_admin` are added; every instruction context takes the protocol and reserve accounts with `has_one` checks; `"config"` is retired.
  - **Client:** Codama regenerated; PDA helpers take `(country, mint)`; a major version, because every instruction's accounts change.
  - **App:** reads one reserve by `(country, mint)` from its cluster config; `/reserve`, `/operator` and `/admin` show the Brazil reserve; a country selector only when a second reserve exists.
  - **Scripts:** `scripts/devnet/` (`deploy`, `init`, `verify`, `caps`, `roles`, `allowlist`, `dry-run`) and the `vault_config.bin` and `vault_state.bin` fixtures.
  - **Governance watch:** `governance/expected-state.devnet.json` and `scripts/governance/lib/checks.ts` check `ProtocolConfig` and each reserve; `verify-proposal` intents name the new accounts.
  - **Layout fixtures and tests:** the golden v1 fixtures and offset tables regenerated; every LiteSVM setup helper; new tests for the country-code check, bound validation, the effective-value rule, the sandbox and the `has_one` refusals across two reserves.
  - **Records and docs:** `deployments/devnet.json` (program ID, protocol and reserve addresses), spec §3, §5.1, §8 and §14, the accounts and glossary pages; mutav-app's indexer decoders.
- **Timing.** It **must land before the external audit**, so the audited layout is the one that ships, and before the release build with the declared program ID (#91).

## Alternatives considered

- **A deployment per country.** Each country gets its own program ID and accounts. Rejected: one audit per deployment or an unaudited copy, one upgrade authority and runbook per country, clients per program ID, and code that drifts between countries through upgrades applied at different times. No program in the research does this for markets.
- **Keep one config per mint, and accept one country per mint.** No change now. Rejected: two countries on one stablecoin (BRS, or a USD stablecoin) could not both exist, and per-country parameters would still be global to the mint. Fixing it after mainnet is a migration of live per-lease accounts, which spec §14.2 says cannot reach pending requests.
- **Per-country parameters on the guarantee only.** Each guarantee carries its own index cap, window and catch-up rule. Rejected: the operator would write the rules it is bounded by, the coverage ratio and claim caps would still be shared across countries, and there would be no per-country budget, pause or sandbox.

## Consequences

- **Positive.** A new country is a new account, with no migration. Countries are isolated: separate coverage, NAV, queues, caps and operators. Hard bounds and the take rate stay in one place. Separate control per country, if counsel requires it, is a setting.
- **Negative.** A breaking change to every instruction's accounts, the client, the app, the scripts and the governance watch; one more reset of the v1 layout and a devnet redeploy. Two more accounts per transaction (`ProtocolConfig` and the reserve), a few more compute units for the `has_one` checks, and 32 bytes more on each per-lease account.
- **Neutral.** No economic behaviour changes for the Brazil reserve: the same gates, formulas and caps, read from `ReserveConfig` instead of `VaultConfig`. The coverage gate still never blocks a claim payment.

## Open questions

- [ ] **Counsel:** does any country require separate control of its reserve (its own entity or multisig)? Decides option (a) or (b) per reserve (decision 4).
- [ ] **Founders:** do the per-country BRL reserves share a mint (BRS), or does each take its own? Both fit the seeds; sharing a mint shares the issuer risk (ADR 0018).
- [ ] **Founders:** option (a) or (b) for the pilot (decision 4), and the sandbox caps a new reserve starts with (decision 5).
- [ ] **Implementation:** read the audit reports (OtterSec, Neodyme, Zellic, OffsideLabs) for Kamino, marginfi and Drift on per-market isolation findings, and fold them into the implementing PR's tests.

## References

- Issue [#122](https://github.com/mutav-finance/mutav-protocol-solana/issues/122).
- Research: [Rent adjustment and cover, §6 One reserve per country, and role splits in production Solana programs](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs) (Kamino, marginfi, Drift, Mango, Orca, Squads, with sources).
- Spec §3 (accounts and seeds), §8 (caps), §14 (layout and upgrade rules).
- ADRs 0008, 0016, 0018, 0019, 0020, 0028, 0031; 0032 — The yearly rent adjustment raises a guarantee's cover; 0034 — Role split hardening.
- `programs/mutav/src/constants.rs` (seeds), `programs/mutav/src/state/`, [`deployments/devnet.json`](../../deployments/devnet.json).
