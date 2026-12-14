# Guarantee account space

> Moved from the founders' workspace on 2026-12-11; dated research, not a spec — decisions live in [docs/decisions/](../decisions/).

*How the MUTAV Solana program should size and extend its per-guarantee account. Research report, 2026-11-30. Read-only study: no repo file was changed.*

Scope: `mutav-protocol-solana`, PR #129 worktree (`feat+adjust-cover`), the draft ADR 0033 (`docs+adr-0033-country-reserves`), Anchor 1.2.0 and Solana SDK sources in the local cargo registry, live mainnet and devnet RPC, the SIMD repository, and public source of the programs surveyed. Claims are tagged **[V]** (read or measured this session) or **[M]** (from memory, not re-checked).

---

## 1. Executive summary

**Recommendation: grow the accounts now, in the layout reset that ADR 0033 already proposes, and keep everything per-lease in one fixed-size account.**

1. **`Guarantee`: 768 bytes** (from 377; 409 once ADR 0033 adds `reserve_config`). That leaves **about 265 bytes free after every carve that is planned or named today**, including two extra coverage legs, `amend_guarantee` state, per-guarantee index metadata and the ADR 0012 lifecycle fields.
2. **`ClaimFiling`: 512 bytes** (from 380), leaving **208 bytes free** after the ADR 0012 claim and settlement carves (114). Today it has 76.
3. **Legs become a fixed array at the reset**: `legs: [Leg; 4]`, with `Leg { cover, paid, provision, pending_cover }` (32 bytes each). Leg ids `LEG_DEFAULT = 1` and `LEG_EXIT = 2` keep their meaning and map to `legs[0]` and `legs[1]`. The claim paths already go through `Guarantee::leg()` and `leg_mut()` **[V]**, so only `register_guarantee`, `adjust_cover`, `remaining_cover` and three events change, and all of them change anyway in the ADR 0033 reset. After mainnet, legs 5 and up would be a carve or an extension account; four in-struct legs cover every guarantee type named so far.
4. **Padding policy (new spec §14.2 rule R9):** a per-lease account, which can never be migrated, must keep **at least 256 bytes and at least one third of its size free** after every carve already planned in an ADR. Singletons, which can be reallocated, keep at least 128. `padding_holds_every_planned_carve` enforces the floor, so a design that breaks it fails CI and needs an ADR choosing an extension account.
5. **Reserve an extension seed, don't build one.** Reserve the prefix `"extension"` for `["extension", guarantee, kind: u8]` and carve a 2-byte `extensions` bitmask on `Guarantee` (zero means none). Only unbounded or rarely read data goes there later, such as an amendment history. Legs never do, because `file_claim` and `pay_claim` read them.
6. **No realloc, TLV, zero-copy or compression for `Guarantee`.** Each one adds audit surface or breaks a spec §14 rule (fixed size, Borsh, claims history readable on-chain) for a problem that a 391-byte padding increase solves before mainnet.

**Key numbers.** Rent is now `(128 + data_len) × lamports_per_byte`. The 2× exemption threshold was folded into the constant by SIMD-0194, and SIMD-0437 is cutting the constant in steps. **Mainnet charges 5,080 lamports per byte today** (measured: 377 bytes cost 2,565,400 lamports). **Devnet charges 2,575.** At SOL = US$70.68 / R$390.29 (CoinGecko, 2026-11-30):

| `Guarantee` size | Rent per guarantee | 1k guarantees | 10k | 100k |
|---|---|---|---|---|
| 377 (today) | 0.00257 SOL, R$1.00 | 2.57 SOL | 25.7 SOL | 256.5 SOL (US$18.1k) |
| **768 (proposed)** | 0.00455 SOL, R$1.78 | 4.55 SOL | 45.5 SOL | 455.2 SOL (US$32.2k) |
| 1,024 | 0.00585 SOL, R$2.28 | 5.85 SOL | 58.5 SOL | 585.2 SOL (US$41.4k) |

Growing from 409 to 768 bytes costs **R$0.71 more per guarantee** at today's rent. The guarantee fee (*taxa da fiança*) is not a fixed rate. It is priced off-chain per lease and fixed at signing: **fee = band rate × the lease's monthly rent**, where the band rate is 9%, 12% or 15% by the tenant's credit score (scores below 400 are refused). MUTAV's business plan models 10%; the pilot plan uses 12% ([ADR 0028](../decisions/0028-pilot-parameters.md)). All are working parameters, not final pricing ([Brazil pilot](../pilot/brazil-pilot.md)); the program never sees the rate. On a R$2,000 rent that is R$180–300 a month. Even at a 3% stress case below every band (R$60 a month), the whole 768-byte rent is **under 3% of the first month's fee**. In the worst case (rent back at 6,960, SOL at R$1,500) it is R$9.35, about 1.3% of the first year's fee at 3%.

> **Since this research (2026-12-13):** the sizes recommended here were not adopted. [ADR 0036](../decisions/0036-lean-generic-guarantee-record-and-lifecycle.md) (accepted 2026-12-10) replaced them with a lean, closable record: `Guarantee` is 192 bytes and `ClaimFiling` 160, both accounts closed after settlement (`close_guarantee_account`, `close_claim_filing`), with history moved to events and addresses kept unique by a per-agency counter rather than by never closing. `DepositRequest` and `RedeemRequest` are 187 bytes, not 155. The pinned sizes, the padding budget and the rent rule are in [spec §14.2](../spec.md#142-padding-and-version) and `programs/mutav/src/constants.rs`. The rent math (§5) and the mechanism comparison (§3, §4) still hold; the recommendations in §6 and the "never closed" premise do not.

---

## 2. The problem in numbers

From `guarantee.rs`, `constants.rs`, spec §3.5 and §14.2, and the draft ADR 0033 **[V]**:

| Item | Bytes |
|---|---|
| `Guarantee` today (PR #129), discriminator included | 377 |
| Live fields (discriminator to `pending_at`) | 246 |
| `_reserved` | 131 |
| ADR 0012 lifecycle carve (`contract_cap_hash`, `landlord_mandate_hash`, three timestamps) | 88 |
| ADR 0033 `risk_band` | 1 |
| ADR 0035 `product_id` + `product_version` | 4 |
| **Spare after planned carves** | **38** |
| `amend_guarantee` state (count + last hash, spec §14.2 note) | 34 |
| **Spare after that** | **4** |
| ADR 0033 `reserve_config: Pubkey`, which grows the struct rather than carving it | +32 (377 → 409) |

Wanted but not budgeted: legs 3 and 4 (cover, paid and provision = 24 bytes each, plus 8 for a pending adjustment = 32), per-guarantee index metadata (about 16–32 bytes), and more lifecycle state (unknown; 64 is a reasonable allowance).

**The limit is self-imposed.** ADR 0019 froze v1 for the devnet deploy, but ADR 0033 decision 9 already proposes a fresh devnet deploy under a new program ID and "one more reset of the v1 layout" before the external audit, and it already grows every per-lease account by 32 bytes **[V]**. Mainnet is not deployed. Until the mainnet `initialize`, the size is a constant in `constants.rs` and a regenerated fixture.

**Doc drift found.** Spec §14.2's padding table and pinned sizes give `ClaimFiling._reserved` as **192**. The code (`state/claim.rs:58`), spec §3.6 and the layout test (`padding_of(CLAIM_FILING_V1) - 2`) give **190** **[V]**. Spec §14.2 also says "Rent is about 6,960 lamports per byte", which has been wrong on mainnet since SIMD-0437 step 1 (§5).

---

## 3. Mechanisms compared

| Mechanism | Complexity | Audit surface | Compute / tx cost | Rent | Failure modes | Live-account migration | Fit for MUTAV |
|---|---|---|---|---|---|---|---|
| **A. Larger fixed size now** (768 / 512) | None: one constant, a fixture regeneration | None new; the same R1–R8 rules | Borsh decode about proportional to size; a few hundred CU more **[M]** | +R$0.71 per guarantee | Padding runs out again (mitigated by R9) | Not needed: nothing on mainnet yet | **Best.** Free during the planned reset |
| **B. Anchor `realloc` / `AccountInfo::resize`** | Medium: a `migrate_*` instruction, version bump, dual-size handling | High: a payer, lamport transfers, `Migration<From, To>` | One extra ix per account; ≤ 10 KiB growth per ix | Payer tops up to the new minimum | Old binary or other ix hits a short account: `AccountDidNotDeserialize` | Lazy (on first touch) or a crank over all `Guarantee`s, with a pause | Post-mainnet fallback only |
| **C. Companion / extension PDA** (`["extension", guarantee, n]`) | Medium | Medium: seeds, `has_one`, existence rules, closing | +1 account (32 B key + lock) per ix that needs it; +1 create on registration | +(128 + len) × 5,080 per extension: the 128-byte overhead is paid twice | Missing or stale extension; non-atomic creation if done in a second tx | None: created when needed | For cold or unbounded data only |
| **D. TLV extensions inside the account** (Token-2022 style) | High: a parser, a type registry, realloc to append | High: length checks, overlapping entries, type confusion | Linear scan per read | Grows with realloc | Malformed TLV, unchecked lengths | Append via realloc | No. Breaks R2 (fixed size) and buys nothing at this scale |
| **E. zero-copy `AccountLoader`** | Medium: `repr(C)`, `Pod`, no `bool`, explicit alignment padding | Medium: alignment, `load_mut` borrow rules | Cheaper for large (> ~4 KiB) accounts; nothing gained at 768 B | Same | Layout differs from Borsh (alignment padding); a mixed codebase | Same as B | No. Worth it only for multi-KiB accounts |
| **F. Versioned type (`GuaranteeV2`, new discriminator) + migrate ix** | High | High: two types for every ix, discriminator rewrite | As B | As B | Discriminator confusion; double-migration | Explicit migration | No, unless a post-mainnet change can't be a carve |
| **G. Cold data off-chain or compressed** (events, Light ZK compression for closed guarantees) | High | High: CPI to the Light system program, proofs, an indexer (Photon) dependency | +128-byte validity proof and CPI per access **[V, docs]** | Rent-free for compressed state | History readable only through an indexer | Close and compress | No. Contradicts "claims history stays readable on-chain"; the rent saved is small (§5) |

**Notes on B, verified in source (Anchor 1.2.0, `solana-account-info` 3.1.1) [V]:**
- `AccountInfo::resize` checks growth against the account's **original length at instruction entry** (`new_len − original_data_len ≤ MAX_PERMITTED_DATA_INCREASE`, 10,240 bytes). It **always zero-fills new bytes** with `sol_memset`. The old `realloc(new_len, zero_init)` pitfall is therefore gone: shrinking and then growing inside one instruction used to expose stale bytes when `zero_init = false`.
- Anchor's `realloc` constraint rejects two reallocs of the same account in one instruction (`AccountDuplicateReallocs`). It refuses growth above 10 KiB (`AccountReallocExceedsLimit`) and tops the account up to the new rent minimum from `realloc::payer` through a System Program transfer. On a shrink it refunds the payer. `realloc::zero` is still a required attribute, but `resize` zeroes regardless.
- The maximum account size is 10 MiB (`MAX_PERMITTED_DATA_LENGTH`).
- Anchor's `#[account]` Borsh path decodes with `AnchorDeserialize::deserialize(&mut &buf[8..])`, which **ignores trailing bytes**. That makes carving from padding safe, and it means a *longer* account decodes under a *shorter* struct. A *shorter* account under a longer struct fails with `AccountDidNotDeserialize`. After a size increase on mainnet, every instruction that touches a guarantee not yet migrated would fail until it is reallocated, unless it is typed as `Migration<GuaranteeV1, Guarantee>` or handled by hand. That asymmetry is why B is a migration project, not a constraint flip.
- Spec §14.2 says realloc "cannot reach per-user accounts that are live at upgrade time". That is too strong. A permissionless crank can reach every `Guarantee` (they are enumerable with `getProgramAccounts` by discriminator), and MUTAV's operator can pay. The real costs are the two-size window, the version-guard bump and the audit of the migration instruction.

---

## 4. How audited production programs do it

Read on each repo's main branch this session (shallow clones), with older release tags compared for layout history. Sizes exclude the 8-byte discriminator unless noted.

| Program | Account | Size (B) | Padding (B) | Padding % | Extension mechanism | Findings |
|---|---|---|---|---|---|---|
| Kamino klend | `Reserve` | 8,616 | 4,928 top level (`reserve_liquidity_padding`, `reserve_collateral_padding`, `config_padding`, `padding`), ~1,936 more nested | 57% (≈80% with nested) | Fixed size; carve | None found |
| klend | `Obligation` | 3,336 | 232 (`padding_3`) + 3 | 7% (was 31%) | Carve | — |
| klend | `LendingMarket` | 4,656 | 1,952 | 42% | Carve | — |
| marginfi v2 | `MarginfiAccount` | 2,304 | ~200 in total (16 top level, 56 in `LendingAccount`, 8 per `Balance`) | ~9% (was 22%) | Carve; account-to-account migration (`migrated_from`/`migrated_to`) | — |
| marginfi | `Bank` | 3,904 (v1: 1,856) | 2,048 (`_padding_1`) + 8 | 53% | Carve, then a **permissionless, grow-only resize instruction** | None in the audit text searched |
| marginfi | `MarginfiGroup` | 9,248 (v1: 1,056) | 8,160 | 88% | Resize instruction | — |
| Drift v2 | `User` | 4,376 (with disc.) | 15 | 0.3% | Carve, then **new side accounts** (`UserStats`, `SignedMsgUserOrders`, `FuelOverflow`, …) | — |
| Drift | `PerpMarket` / `SpotMarket` / `State` | 1,216 / 776 / 992 | 24 / 40 / 8 | 2% / 5% / 1% | Carve, side accounts | — |
| Mango v4 | `MangoAccount` | 408 fixed + dynamic (~4.5 KiB typical) | 152 fixed + 64 dynamic + reserved bytes inside every position | ~5% header, ~47% with per-position reserves | Header-versioned dynamic layout; `account_expand`; `account_size_migration` | OtterSec OS-MNG-ADV-06 |
| Squads v4 | `Multisig` | 132 + 33·n (with disc.) | 0 | 0% | `realloc_if_needed`, grows 10 members at a time | OtterSec OS-SQD-ADV-01; Certora owner check |
| Token-2022 | Mint / Account | 165 base + type byte + TLV | Mint zero-padded 82 → 165 | n/a | TLV extensions; `Reallocate` instruction | — |
| Metaplex Core | Asset / Collection | Variable | 0 | 0% | Plugin header, plugin data, registry at the tail; resize on every add or remove | Not checked |

**Kamino klend [V].**
- **Where it is:** sizes are pinned in `programs/klend/src/utils/consts.rs:92-95` with `const_assert_eq` checks (`state/reserve.rs:60`, `:1681`; `state/obligation.rs:47`).
- **How it grew:** against `release/v1.1.0`, `Reserve`, `Obligation` and `LendingMarket` have **not changed size**. Every new feature was carved from padding:
  - the withdraw queue and elevation-group amounts took 36 u64 of `Reserve.padding`;
  - borrow orders and `pending_owner` took `Obligation.padding_3` from 128 down to 29 u64;
  - `ReserveConfig` grew from 648 to 952 bytes by eating 38 u64 of `Reserve.config_padding`.
- **Retiring fields:** a retired field is renamed `padding_deprecated_*`, never reused.
- **No migration code:** every account has `version: u64`, but there is no realloc or migration instruction.
- **Rule of thumb:** ship with roughly **half the account as padding** and never resize.

**marginfi v2 [V].**
- **Where it is:** sizes are pinned with `assert_struct_size!` (`type-crate/src/types/{user_account,bank,bank_config,group}.rs`).
- **`MarginfiAccount` is almost full.** At `mrgn-0.1.0` it had 504 B of padding. Emissions, the health cache, `migrated_from/to` and the liquidation record used it up, leaving 16 B.
- **When `Bank` and `Group` ran out,** marginfi shipped permissionless resize handlers (`programs/marginfi/src/instructions/marginfi_group/resize_account.rs`). Each one:
  - grows only, never shrinks;
  - checks the owner and discriminator;
  - lets the payer top up rent;
  - calls `resize()`, which zero-fills;
  - takes an `UncheckedAccount`, so an undersized v1 account can still be loaded.
- **Prefix tests:** tests pin `offset_of!(Bank, _padding_1) == Bank::V1_LEN`, so v2 is a byte-identical prefix extension of v1.
- **Zero defaults:** new fields default to zero, and `governance_admin` must be bootstrapped on legacy groups.
- **Rule of thumb:** this is exactly the "realloc later" path, and it was used for **singleton-like** accounts (banks, groups). It was not used for the user account, which is per-user.

**Drift v2 [V].**
- **Layout:** accounts are `zero_copy(unsafe)`, with sizes identical since `v2.10.0`.
- **Padding is nearly gone:** `User` went from 26 to 15 bytes, `PerpMarket` from 51 to 22, AMM from 48 to 2, `SpotMarket` from 86 to 40.
- **New features go into side accounts:** `UserStats`, `SignedMsgUserOrders`, `FuelOverflow`, `HighLeverageModeConfig`, `RevenueShare`, `AmmCache`.
- **Realloc** appears only on the new LP-pool vector accounts (grow-only).
- **Lesson:** this is what running at ~1% padding costs. Every feature since launch needed a new PDA and more accounts per transaction, which is the outcome MUTAV should avoid for `Guarantee`.

**Mango v4 [V].**
- **Layout:** a fixed 400-byte header (`reserved: [u8;152]`), then a dynamic region:
  - five length-prefixed position vectors, each entry carrying its own reserved bytes: tokens 128 of 184, perps 88 of 304;
  - `reserved_dynamic` of 64 bytes.
  - (`programs/mango-v4/src/state/mango_account.rs:37`, `:72-89`, `:249-346`.)
- **Versioning:** the header version went v1 → v2 (conditional swaps appended) → v3 (64 trailing zero bytes), and `AccountSizeMigration` moved every account to v3.
- **`account_expand`:** owner-signed and gated. It moves rent both ways, calls realloc once per instruction (so new space is zeroed), then resizes the dynamic content.
- **Audit:** OtterSec v0.19.0 **OS-MNG-ADV-06** (low), "Account Resizing Can Be Blocked". `new_rent_minimum − lamports` underflowed when someone had donated lamports to the account, a DoS. The fix is an `if current < min` branch.
- **Lesson:** dynamic layouts work, but they are a large, audited code surface built for user-chosen position counts. MUTAV has no such need.

**Squads v4 [V].**
- **Size:** `Multisig::size = 132 + 33·n`; `rent_collector` always gets 32 B "to keep the realloc logic simpler".
- **`realloc_if_needed`:**
  - grows only;
  - new size is `max(cur + 10·33, needed)`;
  - calls `realloc(new, false)`, with the optional `rent_payer` topping up.
- **Findings:**
  - OtterSec **OS-SQD-ADV-01** (low): a fixed +10-member step under-allocated when one config transaction added more members. The fix is the `max(...)`.
  - Certora asked for an owner check inside the realloc helper.
  - Neodyme 2024: `rent_collector: Option<Pubkey>` was carved from a padding byte, and zero decodes as `None`.

**Token-2022 [V].**
- **TLV after a fixed base:** extension data starts at offset 165, and a mint's 82 bytes are zero-padded so the `AccountType` byte always sits at 165. Entries are type (2), length (2), value.
- **Disambiguation:** an account exactly `Multisig::LEN` (355) long is special-cased to avoid ambiguity (`adjust_len_for_multisig`).
- **`Reallocate`:**
  - token accounts only;
  - the owner or delegate signs and the payer funds;
  - calls `resize()`.
- **Mint sizing:** mints must be sized at init.
- **Lesson:** TLV fits an *open-ended, third-party-extensible* standard. It costs a parser, a type registry and length checks, and none of that is needed for one program's own account.

**Metaplex Core [V].**
- **Layout:** a Borsh asset, then `PluginHeaderV1` (registry offset), plugin data, and `PluginRegistryV1` at the tail.
- **Adding a plugin:** the new plugin is written at the old registry offset, the registry moves to the end, and `resize_or_reallocate_account` runs, with the payer covering growth and refunded on shrink.
- **Lesson:** a plugin model for user-composable assets, the same trade-off as TLV.

**Patterns that apply to MUTAV.**
1. **Big reserved tail, pinned size, carve in place.** Kamino runs 42–57% padding and hasn't changed a size since v1.1.0. This is MUTAV's current model; it is only short on bytes.
2. **When padding runs out on singletons, use a grow-only permissionless resize** (marginfi): a `V1_LEN` prefix test, payer-funded rent, zero-filled growth, and zero as the safe default.
3. **When padding runs out on per-user accounts, use side accounts** (Drift). This is the outcome to avoid by sizing now.
4. **Rent arithmetic must tolerate donated lamports** (Mango finding), and growth steps must cover batch adds (Squads finding).
5. **Retire fields, don't reuse them** (`padding_deprecated_*`; MUTAV's R5 `_deprecated_<name>`).

**Auditor and documentation guidance.**
- **Anchor `realloc` docs:** when an account shrinks, all lamports above the new minimum go to the payer. Never shrink accounts that hold extra lamports on purpose. `init` is limited to 10,240 bytes by CPI. ([V], https://www.anchor-lang.com/docs/references/account-constraints)
- **Runtime limits:** 10,240 B growth per instruction, a 10 MiB maximum account size, and 20 MiB of new data per transaction. ([V], https://solana.com/docs/core/constants-reference)
- **The old `realloc(new_len, zero_init)`** could expose stale bytes after a shrink and then a grow in one instruction. ([V], solana-program 2.0.2 source)
- **The current `resize`** zero-extends relative to the length at entry. ([V], `solana-account-info` 3.1.1 source, §3)
- **OtterSec, "Rust, realloc, and references":** the old `realloc` could write past the reserved region, because the loader's bounds check ran only after the program exited. ([V], https://osec.io/blog/2022-12-09-rust-realloc-and-references)
- **Type cosplay, reinitialization and closing/revival:** check the discriminator, which Anchor's `Account<T>` does, and guard initialization. A versioned type with a new discriminator (option F) must keep both discriminators impossible to confuse. ([V] Solana security course; [M] sealevel-attacks, Neodyme pitfalls)
- **Zero-copy vs Borsh:** Anchor recommends `AccountLoader` above roughly 1 KB or for large arrays, because Borsh copies the data onto the 4 KiB stack and the 32 KiB heap. A 768-byte boxed `Guarantee` is under that threshold. ([V], https://www.anchor-lang.com/docs/features/zero-copy)
- **Layout drift:** a v2 binary that reads v1 bytes corrupts state unless the migration is lazy or one-shot. ([V, snippet], https://cantina.xyz/blog/solana-upgrade-patterns-security-guide-for-2026)
- **Not read:** posts by Sec3, Zellic and OffsideLabs on this topic.

---

## 5. Rent math

**Formula and constants [V].** SIMD-0194 deprecated the exemption threshold, and SIMD-0437 defines `min_balance = (128 + data_len) × lamports_per_byte`. The legacy constant was 6,960 (= 3,480 lamports per byte-year × 2 years). SIMD-0437 cuts it in five feature-gated steps: **6,333 → 5,080 → 2,575 → 1,322 → 696**. Measured with `getMinimumBalanceForRentExemption` on 2026-11-30:

- **mainnet**: 377 bytes → 2,565,400; 0 bytes → 650,240. That is **5,080 lamports per byte (step 2)**.
- **devnet**: 377 bytes → 1,300,375. That is **2,575 (step 3)**.

SIMD-0392 and SIMD-0438 (a rent-increase safeguard) exist so that rent can go **back up**. Existing accounts keep working and can withdraw down to a lower minimum, but a later `realloc` pays the rate in force at that time. Plan with 5,080 and stress-test at 6,960.

**Per guarantee and per book** (SOL = US$70.68, R$390.29; CoinGecko 2026-11-30):

| Size (bytes) | Rate | Lamports | SOL | R$ | 1k (SOL) | 10k (SOL) | 100k (SOL / US$) |
|---|---|---|---|---|---|---|---|
| 377 | 5,080 | 2,565,400 | 0.002565 | 1.00 | 2.57 | 25.7 | 256.5 / 18.1k |
| 409 | 5,080 | 2,727,960 | 0.002728 | 1.06 | 2.73 | 27.3 | 272.8 / 19.3k |
| 512 | 5,080 | 3,251,200 | 0.003251 | 1.27 | 3.25 | 32.5 | 325.1 / 23.0k |
| 640 | 5,080 | 3,901,440 | 0.003901 | 1.52 | 3.90 | 39.0 | 390.1 / 27.6k |
| **768** | 5,080 | 4,551,680 | 0.004552 | **1.78** | 4.55 | 45.5 | 455.2 / 32.2k |
| 1,024 | 5,080 | 5,852,160 | 0.005852 | 2.28 | 5.85 | 58.5 | 585.2 / 41.4k |
| 768 | 6,960 (fallback) | 6,236,160 | 0.006236 | 2.43 | 6.24 | 62.4 | 623.6 / 44.1k |
| 768 | 2,575 (step 3) | 2,307,200 | 0.002307 | 0.90 | 2.31 | 23.1 | 230.7 / 16.3k |
| 768 | 696 (step 5) | 623,616 | 0.000624 | 0.24 | 0.62 | 6.2 | 62.4 / 4.4k |

`ClaimFiling` at 512 bytes: 3,251,200 lamports (R$1.27) per claim, against 2,580,640 (R$1.01) at 380.

**Who pays and the economics.** `register_guarantee` and `file_claim` are `init` with `payer = payer`, signed by the operator side **[V]**. Accounts are never closed, so this rent is a one-off cost that stays locked, not a running cost. Assumptions: rent of R$2,000 a month; the fee varies with the tenant's score band (see §1: fee = band rate × rent, fixed at signing), so each band is shown, with the business plan's 10% and a 3% stress case below every band.

| Fee case | Fee per month | Fee in year 1 | 768-byte rent today (R$1.78) as % of month-1 fee | Worst case (R$9.35: 6,960/byte, SOL R$1,500) as % of year-1 fee |
|---|---|---|---|---|
| 3% (stress, below every band) | R$60 | R$720 | 3.0% | 1.3% |
| 9% (best score band) | R$180 | R$2,160 | 1.0% | 0.43% |
| 10% (business plan model) | R$200 | R$2,400 | 0.9% | 0.39% |
| 12% (middle band; pilot plan, ADR 0028) | R$240 | R$2,880 | 0.7% | 0.32% |
| 15% (lowest accepted score band) | R$300 | R$3,600 | 0.6% | 0.26% |

The size choice does not change the economics. The difference between 409 and 768 bytes is R$0.71 per guarantee, and **R$71k locked across 100,000 guarantees** at today's price, against roughly R$216–360M a year of fees for that book (100,000 leases × R$2,000 rent × a 9–15% band rate × 12 months). Closing closed guarantees for rent (spec §3.5, "TBD") is not worth its loss of on-chain history at these numbers. If a rent-reclaim instruction is ever wanted, it is an instruction, not a layout change.

---

## 6. Recommendation

### 6.1 Sizes and padding policy

**`Guarantee` = 768 bytes.** Bottom-up, with the leg array (§6.2) and every named want:

| Block | Bytes | Running |
|---|---|---|
| discriminator, `version`, `bump` | 10 | 10 |
| `id`, `agency_id`, `refs_hash` | 96 | 106 |
| `reserve_config` (ADR 0033) | 32 | 138 |
| `legs: [Leg; 4]` (cover, paid, provision, pending_cover) | 128 | 266 |
| `open_claims`, `status`, `registered_at`, `closed_at`, `close_reason` | 20 | 286 |
| `cover_adjusted_at`, `cover_anniversary_at`, `pending_refs_hash`, `pending_at` (ADR 0032) | 56 | 342 |
| `product_id`, `product_version` (ADR 0035), `risk_band` (ADR 0033), `extensions` bitmask | 7 | 349 |
| ADR 0012 lifecycle (planned carve) | 88 | 437 |
| `amend_guarantee` count + last hash (named) | 34 | 471 |
| per-guarantee index metadata (allowance) | 32 | 503 |
| **`_reserved` left** | **265** | **768** |

That is 34% of the account free after every want named today, which meets R9 (≥ 256 bytes and ≥ 1/3). If the legs stay named (§6.2 option B), the same total holds: 405 used with two legs, plus 64 for two carved extra legs. With only the *planned* carves (ADR 0012, 0033, 0035) and the leg array, 768 leaves about 330 bytes (43%).

Why not 512: after the leg array and the planned carves, about 76 bytes would be free, back where #129 is today. Why not 1,024: R$0.51 more per guarantee for room nobody can yet name. 768 is the smallest size that meets R9 with every want included. If the founders expect a 5th or 6th leg, 1,024 is the next step, and R9 tells you when.

**`ClaimFiling` = 512 bytes.** Used 190 + planned 114 = 304, so **208 free (41%)**. It is a per-lease account (one per claim notice, never closed) with the same no-migration constraint. Product-specific claim data (ADR 0035 claim types) is the likely next ask.

**Other per-lease accounts.** `DepositRequest` and `RedeemRequest` (155 bytes) are short-lived and closed, so pending requests can be drained before an upgrade. R9 should apply only to accounts that are **never closed** and keep their current 48–56 B. `IncomeReceipt` (143 bytes, 64 padding) holds no planned carves. Whether it is ever closed was not checked; if it isn't, it falls under R9 too (it would grow to about 400 bytes, R$0.5 more per receipt).

### 6.2 More than two legs without breaking the existing two

**Option A (recommended, at the reset):** replace the six leg fields and the two pending covers with

```rust
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Default, InitSpace)]
pub struct Leg { pub cover: u64, pub paid: u64, pub provision: u64, pub pending_cover: u64 }
pub const MAX_LEGS: usize = 4;          // leg id n ↦ legs[n - 1]; id 0 stays "no leg"
pub legs: [Leg; MAX_LEGS],
```

- `LEG_DEFAULT = 1` and `LEG_EXIT = 2` keep their values, and `ClaimFiling.leg` is unchanged. `leg()` and `leg_mut()` keep their signatures and index the array, so `file_claim` and `pay_claim` don't change.
- `remaining_cover` sums `cover − paid` over the array. A leg whose `cover == 0` is unused, which satisfies R3 (zero means off).
- `register_guarantee` and `adjust_cover` take `covers: [u64; MAX_LEGS]`. Events `GuaranteeRegistered`, `CoverAdjustmentProposed` and `CoverAdjusted` carry `[u64; MAX_LEGS]`. These IDL changes are free now, because ADR 0033 already changes every instruction's accounts. After the freeze they would need `_v2` instructions and new events (spec §14.4).
- Which legs a guarantee may use, and what they mean, belongs to the **product** (ADR 0035). `register_guarantee` rejects `cover > 0` on a leg the product doesn't define. The guarantee stores no leg names.

**Option B (if the founders want the named fields kept):** keep `default_*`/`exit_*` and add `extra_legs: [Leg; 2]` (64 bytes) at the reset, as zero, so offsets are fixed now. It costs the same bytes but keeps two code paths (named and array) in `leg()` and in the events.

**After mainnet**, a 5th leg is a carve of `[Leg; k]` from `_reserved` (32 bytes per leg) while R9 holds, or an extension account. Under option A it would extend the array (an IDL-visible change to `covers`), so `MAX_LEGS` should be set with ADR 0035's product list in hand.

### 6.3 Extension accounts: reserve, don't build

- Reserve the seed prefix **`"extension"`** in `RESERVED_SEED_PREFIXES`: `["extension", guarantee, kind: u8]`. Not `"guarantee_ext"`: `"guarantee"` would prefix it, and the seed test refuses any seed that equals or prefixes another (ADR 0033 text, spec §14.7 item 9). `"extension"` neither equals nor prefixes any live, reserved or retired seed.
- Carve `extensions: u16` on `Guarantee` now: bit *k* is set when the extension of kind *k* exists. Code that needs an extension requires it only when the bit is set, so older guarantees, with zero, work without it (R3).
- Use it for **unbounded or cold** data: an amendment history beyond the last hash, document commitments per addendum, recovery (sub-rogação) records. **Never** for anything `file_claim`, `pay_claim` or `remaining_cover` read: legs, status and lifecycle timestamps stay in the `Guarantee`.
- Closing rule, when built: an extension lives exactly as long as its guarantee (never closed, like the guarantee). It is created by the instruction that first needs it, `init` with the operator as payer, in the same transaction as the write.

### 6.4 Text to write

**ADR 0033 (decision 9, "the v1 layout is reset once more")**, add:
> The reset also resizes the per-lease accounts under the new padding rule (spec §14.2 R9): `Guarantee` 768 bytes and `ClaimFiling` 512 bytes, discriminator included. `reserve_config` and `risk_band` are named fields in the reset layout, not carves. The ADR 0012 lifecycle fields and ADR 0035's product fields fit with at least 256 bytes to spare. Rent at 768 bytes is 4,551,680 lamports at 5,080 lamports per byte (mainnet, 2026-11-30), paid by the operator at registration.

Also change the "Bytes" paragraph, whose budget arithmetic assumes the 131-byte padding, to point at the new table.

**ADR 0035 (products):**
> A product defines up to `MAX_LEGS = 4` legs (ids 1–4; 1 = default/arrears, 2 = exit, as today). `Guarantee.legs: [Leg; 4]` holds cover, paid, provision and pending cover per leg; a leg the product does not define must have zero cover at registration. `product_id: u16` and `product_version: u16` are named fields of the reset layout. A product needing more than four legs, or per-guarantee data that does not fit the R9 floor, uses the reserved `["extension", guarantee, kind]` account (spec §14.2), never a resize.

**Spec §3.5 / §3.6:** new field tables (§6.1); size 768 / 512; `_reserved` 265 (or whatever the final carve list leaves) / 208.

**Spec §14.2:**
- Add **R9**: "*Padding floor.* A per-lease account that is never closed (`Guarantee`, `ClaimFiling`) keeps at least 256 bytes **and** at least one third of its size in `_reserved` after every carve planned by an Accepted or Proposed ADR. A singleton keeps at least 128 bytes (it can be reallocated). A design that breaks the floor needs an ADR that either moves data to an extension account or accepts the shortfall."
- Replace "Rent is about 6,960 lamports per byte" with: "Rent is `(128 + size) × lamports_per_byte`: 5,080 on mainnet and 2,575 on devnet on 2026-11-30 (SIMD-0437 steps 2 and 3); budget with 6,960, the fallback value."
- Fix the `ClaimFiling._reserved` value (190, not 192) in the table and pinned sizes, or whatever the reset sets.
- Correct the **Realloc** paragraph: "Realloc can reach per-lease accounts through a crank, but a shorter account fails to decode under a longer struct (`AccountDidNotDeserialize`), so a resize after mainnet means a version bump, a `Migration<From, To>` instruction and a window in which every instruction handles both sizes. Per-lease accounts are therefore sized before mainnet (R9), and new per-lease state that does not fit goes in an `["extension", …]` account."
- Add `"extension"` to the reserved seed prefixes.

**Spec §14.4:** add the row "Growing a leg array or other fixed array in an instruction argument or event: No; add a `_v2`".

### 6.5 What the tests and idl-compat must enforce

1. `sizes_are_pinned`: `GUARANTEE_SIZE == 768` and `CLAIM_FILING_SIZE == 512`, with the static asserts (R7).
2. `padding_holds_every_planned_carve`, extended. Assert every **planned** carve by name and size: ADR 0012 = 88 on `Guarantee` and 114 on `ClaimFiling`. Then assert the **R9 floor** after them: `pad − planned ≥ max(256, SIZE / 3)`. Today the `Guarantee` assertion only checks `≥ 88`, with no spare floor, while `ClaimFiling` already has a 64-byte spare floor **[V]**. Make both use R9.
3. `MAX_LEGS == 4` and `size_of::<Leg>() == 32` pinned. A golden offset for each `legs[i].cover/paid/provision/pending_cover`. A unit test that `leg(0)` and `leg(MAX_LEGS + 1)` fail with `InvalidParameter`, and that `remaining_cover` sums every leg.
4. Regenerate the golden v1 fixtures and offset tables **once**, in the reset PR. From the new devnet deploy on, the existing freeze tests (offsets, discriminators, v1 bytes decode, padding preservation, padding zero at init) apply unchanged.
5. Seed tests: `"extension"` is in `RESERVED_SEED_PREFIXES` and collides with nothing.
6. **idl-compat** (from the first tagged release): fail on any change to an account's total size or to an existing field's offset or type. Fail on a changed length of any fixed array in instruction args or events (`covers: [u64; 4]`). Allow only fields that appear at the front of `_reserved` with `_reserved` shrinking by the same amount. Also diff the computed account size from the IDL against the committed constants, so a size change can't slip through as a "new field".
7. An `extensions` bit test: a guarantee with `extensions == 0` passes every instruction without an extension account. With a bit set and the account missing, the instruction fails.

---

## 7. Risks

- **R9 is a tripwire, not a guarantee.** After mainnet the size is fixed, and a large unplanned need still means an extension account or a migration. The floor only makes that decision visible at design time.
- **Option A changes the client and app decoders** (array instead of named legs). mutav-app's indexer and `apps/admin` read `default_cover`/`exit_cover`. Land it in the same breaking release as ADR 0033, or not at all.
- **Rent can rise again** (SIMD-0392/0438). Existing guarantees are unaffected; new registrations would cost up to R$2.43 (768 B at 6,960). Keep the operator payer funded with headroom, and never hard-code a rent constant in clients or tests; read `Rent` or the RPC.
- **Zero-means-off has to keep holding for leg arrays.** A future product where a zero-cover leg means something else would break R3. ADR 0035 should state that leg semantics are defined so that zero cover means "not offered".
- **Privacy.** More padding invites more on-chain data. The ADR 0019 data-minimization rule still governs what is carved; free bytes are not a reason to publish more.
- **Extension accounts, if ever built,** add a non-atomic edge (an extension created after the guarantee in another transaction). The rule "created in the same instruction that first writes it" and the `extensions` bitmask close it.
- **Unverified:** the CU cost difference of Borsh-decoding 768 vs 409 bytes (expected to be small; measure with the Mollusk benchmarks in the reset PR). Light Protocol's current mainnet status was not confirmed. SIMD-0437 steps 4–5 have no confirmed mainnet date.

---

## 8. Sources

Repository (read this session):
- `mutav-protocol-solana/.claude/worktrees/feat+adjust-cover/programs/mutav/src/state/guarantee.rs`, `state/claim.rs`, `constants.rs` (lines 262–268), `instructions/operator/{register_guarantee,file_claim,pay_claim,adjust_cover}.rs`
- `…/docs/spec.md` §3.5, §3.6, §14; `…/docs/decisions/0019-v1-layout-for-the-devnet-release.md`, `0032-yearly-rent-adjustment-raises-cover.md`
- `…/tests/tests/layout/main.rs` (`padding_holds_every_planned_carve`, lines 266–326)
- `mutav-protocol-solana/.claude/worktrees/docs+adr-0033-country-reserves/docs/decisions/0033-segmented-reserves.md`
- `mutav-protocol-solana/docs/pilot/brazil-pilot.md` (fee bands 9/12/15% by tenant score, business plan 10%, pilot 12%)

Runtime and framework (read this session, local cargo registry):
- `anchor-syn-1.2.0/src/codegen/accounts/constraints.rs` (`generate_constraint_realloc`)
- `anchor-lang-1.2.0/src/accounts/migration.rs` (`Migration<From, To>`)
- `anchor-attribute-account-1.2.0/src/lib.rs` (`try_deserialize_unchecked`)
- `solana-account-info-3.1.1/src/lib.rs` (`resize`, `MAX_PERMITTED_DATA_INCREASE = 10_240`)
- `solana-system-interface-3.2.0` (`MAX_PERMITTED_DATA_LENGTH = 10 MiB`)

Rent:
- SIMD-0437 — https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0437-incremental-rent-reduction.md
- SIMD-0194 — https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0194-deprecate-rent-exemption-threshold.md
- SIMD-0392 — https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0392-rent-increase-adaptations.md
- SIMD-0438 — https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0438-rent-increase-safeguard.md
- Solana upgrades page — https://solana.com/upgrades/reduced-rent
- KuCoin news, step 2 on mainnet — https://www.kucoin.com/news/flash/solana-activates-second-rent-reduction-step-unlocks-612k-sol
- Live RPC: `getMinimumBalanceForRentExemption` on https://api.mainnet-beta.solana.com and https://api.devnet.solana.com (2026-11-30)
- SOL price: https://api.coingecko.com/api/v3/simple/price?ids=solana&vs_currencies=usd,brl (2026-11-30)

Compression:
- light-sdk docs — https://docs.rs/crate/light-sdk/latest
- ZK compression concepts — https://www.mintlify.com/Lightprotocol/light-protocol/concepts/zk-compression

Production programs (main branch, read this session):
- Kamino klend — https://github.com/Kamino-Finance/klend (`programs/klend/src/utils/consts.rs`, `state/reserve.rs`, `state/obligation.rs`, `state/lending_market.rs`; tag `release/v1.1.0`)
- marginfi v2 — https://github.com/mrgnlabs/marginfi-v2 (`type-crate/src/types/`, `programs/marginfi/src/instructions/marginfi_group/resize_account.rs`; tag `mrgn-0.1.0`)
- Drift v2 — https://github.com/drift-labs/protocol-v2 (`programs/drift/src/state/`; tag `v2.10.0`)
- Mango v4 — https://github.com/blockworks-foundation/mango-v4 (`state/mango_account.rs`, `instructions/account_expand.rs`; OtterSec v0.19.0 report in `audits/`)
- Squads v4 — https://github.com/Squads-Protocol/v4 (`state/multisig.rs`; OtterSec, Certora, Neodyme reports in `audits/`)
- Token-2022 — https://github.com/solana-program/token-2022 (`interface/src/extension/mod.rs`, `program/src/extension/reallocate.rs`)
- Metaplex Core — https://github.com/metaplex-foundation/mpl-core (`plugins/plugin_registry.rs`, `utils/account.rs`)

Guidance:
- Anchor account constraints — https://www.anchor-lang.com/docs/references/account-constraints
- Anchor zero-copy — https://www.anchor-lang.com/docs/features/zero-copy
- Anchor space — https://www.anchor-lang.com/docs/references/space
- Solana constants — https://solana.com/docs/core/constants-reference
- `AccountInfo` docs — https://docs.rs/solana-account-info/latest/solana_account_info/struct.AccountInfo.html
- OtterSec, Rust realloc and references — https://osec.io/blog/2022-12-09-rust-realloc-and-references
- Solana security course: type cosplay — https://solana.com/developers/courses/program-security/type-cosplay ; reinitialization — https://solana.com/developers/courses/program-security/reinitialization-attacks ; closing accounts — https://solana.com/developers/courses/program-security/closing-accounts
- Neodyme common pitfalls — https://neodyme.io/en/blog/solana_common_pitfalls
- sealevel-attacks — https://github.com/coral-xyz/sealevel-attacks
- Cantina upgrade patterns — https://cantina.xyz/blog/solana-upgrade-patterns-security-guide-for-2026
