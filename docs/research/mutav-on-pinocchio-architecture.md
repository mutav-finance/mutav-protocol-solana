# MUTAV on Pinocchio: what the reserve program would look like

> Moved from the founders' workspace on 2026-12-11; dated research, not a spec — decisions live in [docs/decisions/](../decisions/).

*Design study, 3 December 2026. Companion to *Solana program frameworks for MUTAV* (founders' workspace, not in this repository), which recommends staying on Anchor 1.2.x through the layout reset and the external audit. This study does not reopen that decision. It answers a narrower question: if MUTAV were ever built on Pinocchio, what shape should the program take so that it stays auditable, keeps its clients and governance tooling working, and keeps its frozen-layout discipline? Scope: `mutav-protocol-solana` at `origin/main` `d196e12` (37 instructions, Anchor 1.2.2) and branch `feat/layout-pass` `187af47` (ADR 0033 protocol and reserve configs, ADR 0035 products, ADR 0036 lean guarantee and agency books; 43 handlers so far). Read-only: nothing was built or run. Pinocchio API names were checked on docs.rs and crates.io on 3 December 2026; where a name could not be confirmed the text says so. Rust sketches are illustrations, not compiled code.*

> **Since this research (2026-12-13):** [ADR 0037](../decisions/0037-program-framework-stays-on-anchor.md) (accepted 2026-12-10) keeps the program on Anchor through the layout reset and the external audit; this page stays a fallback design. The layout pass has since landed, so several figures below are from `feat/layout-pass` at `187af47` and have moved. Pinned sizes are now `ProtocolConfig` 624, `VaultState` 1,184, `PendingAdjustment` 142 and `IncomeReceipt` 143 (the other reset sizes are unchanged), plus two new records, `PendingConfig` 622 and `OperatorKey` 70 (`programs/mutav/src/constants.rs`). The program has 63 instructions, 75 events and 95 `MutavError` codes. `tighten` was not built: per [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) d7, `set_protocol_config` / `set_reserve_config` apply tightenings at once and loosenings go through `propose_config_change` / `activate_config_change`, with a veto. `set_payments_account` and `set_treasury_account` became `propose_destination` / `activate_pending_destination` (ADR 0034). Measured CU per instruction after ADR 0038 runs from 17,199 (`revoke_pauser`) to 85,833 (`fulfil_redeems`), single fixture, `opt-level = "z"` ([compute units](../technical-resources/compute-units.md)).

## Summary

A Pinocchio MUTAV is the same program with the framework's work moved into a small house library. Five design choices carry it:

1. **Keep the wire format byte-identical.** Instructions keep Anchor's 8-byte `sha256("global:<name>")[..8]` discriminators, accounts keep `sha256("account:<Name>")[..8]`, events keep the `EVENT_IX_TAG ‖ sha256("event:<Name>")[..8] ‖ body` self-CPI, and errors keep `6000 + index`. The Codama client, the pilot app, `verify-proposal`, the governance watch and the golden layout tests then see no difference.
2. **Keep the ADR 0036 packed layouts (option A).** Model every multi-byte field as an alignment-1 little-endian wrapper (`U16`, `U64`, …) inside a `#[repr(C)]` `Pod` struct. That is zero-copy, safe in `bytemuck`, and bit-for-bit the Borsh layout the ADRs already specify. Realigning to natural `repr(C)` (option B) buys little and splits the single trailing `_reserved` that spec §14.2's carve-from-padding rule depends on.
3. **Replace 163 constraint attributes with typed loaders plus a per-instruction context struct.** A handler can only receive `Signer`, `Loaded<T>`, `TokenAccount` or `Program` wrappers whose constructors run the type-level checks (signer, owner, discriminator, size, version). The relational checks (seeds, `has_one`, roles, duplicates) run in one `load()` per context, in a fixed account order that a const table also declares.
4. **Make the checks testable as data.** The account tables and a role table (`const WHO: &[Role]`) drive a generated **account-substitution matrix** (every slot × wrong owner, wrong PDA, other reserve, non-signer, duplicate) and a **role matrix** test. That is the evidence that replaces "Anchor generates it", and it targets the classic Pinocchio audit finding: a check present in one handler and missing from a near-identical one.
5. **Freeze the IDL as a contract at the reset.** The last `anchor idl build` output becomes a committed, hand-maintained `idl/mutav.json` in today's Anchor format. A conformance test proves the program matches it, so `generate-client.ts`, `idl-compat`, the Program Metadata write and Crucible keep working unchanged. codama-rs macros can replace the hand-kept JSON later, once they reproduce it.

The pure core (`math.rs`, `pricing.rs`, `coverage.rs`, `allowlist.rs`, `constants.rs`, about 1,560 LOC) and the "guarantee core" methods port unchanged. If a port were ever chosen, the only sensible window is the pre-mainnet layout reset, done as a **differential port**: the same 438 LiteSVM tests run against the Anchor `.so` and the Pinocchio `.so`, which share bytes. The estimate stays at 12–20 person-weeks; the gain stays at about 2.5–3 SOL of refundable ProgramData rent and compute units MUTAV does not pay for.

## 1. Program skeleton

### Crates

| Crate | Version (crates.io, 3 Dec 2026) | Used for |
|---|---|---|
| `pinocchio` | 0.12.0 (2026-10-28) | Entrypoint, `AccountView`, `Address`, CPI, sysvars |
| `pinocchio-token` | 0.8.0 (2026-10-30) | `TransferChecked`, `MintTo`, `Burn`, `InitializeAccount3`, `InitializeMint2`, `CloseAccount`, `state::{Account, Mint}` |
| `pinocchio-token-2022` | 0.5.1 (2026-11-20) | Same instructions for Token-2022 (`Token2022Program`), `state::{StateWithExtensions, ExtensionType}` for the mint guard |
| `pinocchio-system` | 0.7.1 (2026-11-20) | `CreateAccount`, `CreateAccountAllowPrefund`, `create_account_with_minimum_balance_signed`, `Transfer` |
| `pinocchio-associated-token-account` | 0.5.0 (2026-10-29) | Idempotent ATA creation in `cancel_deposit` / `cancel_redeem` |
| `solana-address` | 2.9.1 | `Address::derive_address` (sha256, no `create_program_address` syscall), `find_program_address` |
| `bytemuck` | 1.x | `Pod` / `Zeroable` casts of account data and fixed-size arguments |

The token crates no longer depend on `pinocchio` directly; they build on `solana-account-view`, `solana-address` and `solana-instruction-view` (crates.io dependency list of `pinocchio-token` 0.8.0), which `pinocchio` 0.12 re-exports.

### Entrypoint

Pinocchio 0.12 offers `entrypoint!` (which expands to `program_entrypoint!`, `default_allocator!` and `default_panic_handler!`), `lazy_program_entrypoint!` (parses accounts on demand through `InstructionContext::next_account()`), the allocator and panic macros `no_allocator!` and `nostd_panic_handler!`, and the new `program_entrypoint_with_r2!` / `entrypoint_with_r2!` ([docs.rs pinocchio 0.12.0](https://docs.rs/pinocchio/0.12.0/pinocchio/)).

The `_with_r2` variants read the per-account pointer array that **SIMD-0449** appends to the program input, so the entrypoint no longer walks every earlier account to find a later one. The SIMD's benchmark puts the entrypoint at 17 CU for 1 account to 504 CU for 64, against a flat 11 CU with SIMD-0449. Solana Compass reports activation on mainnet at epoch 1102 on 1 December 2026; Pinocchio's own 0.12.0 release notes, written in October, still said the feature was "not currently active on mainnet" ([Solana Compass](https://solanacompass.com/news/simd-0449-is-live-on-solana-mainnet-giving-programs-direct-account-pointers-from-epoch-1102); [pinocchio 0.12.0 release](https://github.com/anza-xyz/pinocchio/releases/tag/pinocchio%40v0.12.0)). Activation rests on that single news source, and I did not confirm the exact arguments of the `_with_r2` macros.

**Choice:** `program_entrypoint!` with `no_allocator!` and `nostd_panic_handler!`, which makes the program `no_std` with no heap (section 5 shows why MUTAV needs none). MUTAV instructions take 6 to 16 accounts, so SIMD-0449 saves roughly 30–130 CU per call: switching to `program_entrypoint_with_r2!` is a one-line change once activation is confirmed, and nothing depends on it. `lazy_program_entrypoint!` suits programs with a handful of instructions and one hot path; MUTAV has 37–43 instructions with different account lists, and the eager parse is simpler to audit.

### Dispatch: keep the 8-byte Anchor discriminators

A 1-byte discriminator would save 7 bytes per transaction and a few CU. It would also break every instruction builder in the Codama client, the instruction decoders in `verify-proposal` and the governance watch, `idl-compat` and the on-chain IDL. The 8-byte values are plain constants, so keeping them costs nothing at runtime: matching on a `[u8; 8]` compiles to a few compares.

```rust
#![no_std]
use pinocchio::{account::AccountView, address::Address, ProgramResult};
use pinocchio::{no_allocator, nostd_panic_handler, program_entrypoint};

program_entrypoint!(process_instruction);
no_allocator!();
nostd_panic_handler!();

pub fn process_instruction(
    program_id: &Address,
    accounts: &mut [AccountView], // unsure: & or &mut in 0.12; AccountView's mutators take &mut self
    data: &[u8],
) -> ProgramResult {
    let (disc, args) = data
        .split_first_chunk::<8>()
        .ok_or(FrameworkError::InstructionFallbackNotFound)?;
    match *disc {
        // Anchor's event self-CPI lands here: accept it only from our own event authority.
        events::EVENT_IX_TAG_LE => events::accept_self_cpi(accounts),
        disc::PAY_CLAIM => operator::pay_claim::process(program_id, accounts, args),
        disc::REGISTER_GUARANTEE => operator::register_guarantee::process(program_id, accounts, args),
        // … one arm per instruction, generated from one table …
        _ => Err(FrameworkError::InstructionFallbackNotFound.into()),
    }
}
```

`disc.rs` holds one `pub const NAME: [u8; 8]` per instruction. A unit test recomputes `sha256("global:<name>")[..8]` for each one and compares it with the frozen IDL (section 7), so a renamed handler cannot silently change its wire identity.

**Do not drop the event-tag arm.** Anchor's dispatcher recognises `EVENT_IX_TAG_LE`, checks that the first account is the `__event_authority` PDA and a signer, and returns `Ok`. Without that arm every `emit_event` self-CPI fails as an unknown instruction. With a missing signer check, anyone could make the program appear to emit events.

### Module layout

The current role grouping stays, and so do the file and handler names. Keeping `instructions/operator/pay_claim.rs` with a function named for the handler keeps most keys of the rounding-site registry `(file, function, token)` valid (section 6).

```
programs/mutav/src/
  lib.rs                 entrypoint + dispatch table (thin)
  disc.rs                instruction discriminators (frozen consts)
  kit/                   house validation library (section 3)
    signer.rs loaded.rs token.rs program.rs pda.rs roles.rs dup.rs
  state/                 Pod account structs, LE wrappers, sizes, discriminators
  instructions/
    admin/               protocol-admin, pauser and guardian instructions
    operator/            guarantee lifecycle and claim payments (operator key)
    capital/             deposit and redeem queue (investors, protocol admin fills)
    public/              refresh, advance_queue_head, finalize_cover_adjustment
    mod.rs               vault_transfer, mint/burn helpers (section 4)
  events.rs errors.rs    wire-stable events and codes (section 5)
  math.rs pricing.rs coverage.rs allowlist.rs constants.rs token_guard.rs   (unchanged logic)
```

Each instruction file holds four things: an `Args` type (Pod for fixed-size arguments), a context struct with `const ACCOUNTS` and `const WHO`, `load()`, and `process()` (which calls `load()` then the handler body, ported almost line for line).

## 2. Account model

### What exists

On `main`, seven Borsh accounts: `VaultConfig` 1,181 B, `VaultState` 688, `Guarantee` 377, `ClaimFiling` 380, `IncomeReceipt` 143, `DepositRequest` and `RedeemRequest` 155 each. On `feat/layout-pass` the reset set is `ProtocolConfig` 544, `ReserveConfig` 1,256, `VaultState` 1,120, `Product` 353, `AgencyBook` 256, `Guarantee` 192, `ClaimFiling` 160, `PendingAdjustment` 110, `DepositRequest` and `RedeemRequest` 187 each, and `IncomeReceipt` 367 (`programs/mutav/src/constants.rs` L407-417 on that branch). Rules R1–R8 (spec §14.2) ban `Option`, `Vec`, `String` and enums with data in accounts, so **every account's Borsh bytes already equal a packed little-endian struct**. That is the property that makes a zero-copy port bit-compatible.

Fields are unaligned throughout. In the ADR 0036 `Guarantee`, counting the 8-byte discriminator, `open_claims: u16` sits at offset 15, `agency_seq: u32` at 25 and the four 24-byte `legs` at 29. `ProtocolConfig` puts `fee_take_bps: u16` at 11. Only the new `ClaimFiling` happens to be naturally aligned (`revision` at 14, `provision` at 16, `guarantee` at 40). `VaultState` carries `fulfil_halted: bool`, which `bytemuck::Pod` refuses: a `bool` with any byte other than 0 or 1 is undefined behaviour. It becomes a `u8`, which is the same byte.

### Option A (recommended): byte-identical packed layouts, zero-copy through alignment-1 wrappers

```rust
use bytemuck::{Pod, Zeroable};

/// A little-endian u16 with alignment 1: same bytes as Borsh, any offset.
#[repr(transparent)]
#[derive(Clone, Copy, Pod, Zeroable, Default, PartialEq, Eq)]
pub struct U16([u8; 2]);
impl U16 {
    #[inline] pub fn get(self) -> u16 { u16::from_le_bytes(self.0) }
    #[inline] pub fn set(&mut self, v: u16) { self.0 = v.to_le_bytes() }
}
// U32, U64 and I64 likewise (or reuse spl-pod's PodU16/PodU64 if the dependency is acceptable).

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Leg { pub cover: U64, pub paid: U64, pub provision: U64 } // 24 B

/// ADR 0036 `Guarantee`, 192 bytes, offsets include the discriminator.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Guarantee {
    pub disc: [u8; 8],             //   0
    pub version: u8,               //   8
    pub bump: u8,                  //   9
    pub status: u8,                //  10
    pub prev_status: u8,           //  11
    pub close_reason: u8,          //  12
    pub end_reason: u8,            //  13
    pub flags: u8,                 //  14
    pub open_claims: U16,          //  15  unaligned, exactly as ADR 0036
    pub live_filings: U16,         //  17
    pub product_id: U16,           //  19
    pub product_version: U16,      //  21
    pub extensions: U16,           //  23
    pub agency_seq: U32,           //  25
    pub legs: [Leg; MAX_LEGS],     //  29  (4 × 24)
    pub refs_root: [u8; 32],       // 125
    pub liability_end_ts: U32,     // 157
    pub closed_at: U32,            // 161
    pub cover_anniversary_at: U32, // 165
    pub cover_adjusted_at: U32,    // 169
    pub _reserved: [u8; 19],       // 173..192, last byte earmarked for payer_slot
}
const _: () = assert!(core::mem::size_of::<Guarantee>() == GUARANTEE_SIZE);
const _: () = assert!(core::mem::offset_of!(Guarantee, open_claims) == 15);
const _: () = assert!(core::mem::align_of::<Guarantee>() == 1);

impl Record for Guarantee {
    const DISC: [u8; 8] = disc::account::GUARANTEE; // sha256("account:Guarantee")[..8]
    const SIZE: usize = GUARANTEE_SIZE;
    fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.status <= GUARANTEE_EXHAUSTED
    }
}
```

Why A:

- **Bytes do not move.** The ADR 0036 offsets, the golden vectors already committed on `feat/layout-pass` ("record hashes and golden vectors", `4972c74`), the Codama account decoders and indexer `memcmp` filters (ADR 0033 relies on a fixed offset for `reserve_config`) all stay valid. The struct is the layout table.
- **Alignment 1 is safe everywhere.** `bytemuck::from_bytes` never fails on alignment, on SBF or in host-side tests that copy account data into an unaligned `Vec<u8>`. The `const` asserts replace `8 + T::INIT_SPACE == T_SIZE` (R7) and add per-field offset asserts.
- **The cost is ergonomics.** `g.open_claims.get()` instead of `g.open_claims`. On SBF an unaligned `u64` read compiles to byte loads and shifts, a few extra instructions per access; MUTAV touches a few dozen fields per instruction.
- **The layout stays framework-independent.** The same bytes are readable by today's Anchor structs, so the port is reversible and the two builds can be tested against each other (section 10).

### Option B: realign at the layout reset

Natural `#[repr(C)]` with plain `u16`/`u32`/`u64` gives direct field access, and bytemuck's `Pod` derive refuses any struct with implicit padding, so every hole must be declared. The ADR 0036 `Guarantee` realigned within the same 192 bytes:

| Offset | Field | Note |
|---|---|---|
| 0 | `disc: [u8; 8]` | |
| 8–14 | `version`, `bump`, `status`, `prev_status`, `close_reason`, `end_reason`, `flags` | `u8` |
| 15 | `payer_slot: u8` | earmarked byte moved forward to fill the hole |
| 16, 18, 20, 22, 24 | `open_claims`, `live_filings`, `product_id`, `product_version`, `extensions` | `u16`, aligned |
| 26 | `_pad0: [u8; 2]` | explicit hole |
| 28 | `agency_seq: u32` | aligned |
| 32 | `legs: [Leg; 4]` | 8-aligned, 96 B |
| 128 | `refs_root: [u8; 32]` | |
| 160–172 | `liability_end_ts`, `closed_at`, `cover_anniversary_at`, `cover_adjusted_at` | `u32` |
| 176 | `_reserved: [u8; 16]` | |

The reserved budget is unchanged (1 + 2 + 16 = 19 bytes), but it now sits in three places, and spec §14.2's rule "carve new fields from the front of the trailing `_reserved`" no longer covers all of it. Direct `&u64` access also needs 8-aligned account data. The runtime serialises account data at 8-byte alignment, so on-chain this holds, but host-side tests then need aligned buffers or `pod_read_unaligned`. And `u128` must never appear in a Pod account: its alignment is 8 on SBF but 16 on x86-64 since Rust 1.77, so the host-side tests would compute a different layout from the program. **B is acceptable only inside the reset, and it buys only nicer field syntax.** A keeps the work the ADRs already did.

### Discriminator, version, reserved

- **Discriminator:** an 8-byte `disc` field at offset 0, value `sha256("account:<Name>")[..8]` as a const per type. R5 ("never rename an account struct") becomes "never change `DISC`", tested against the frozen IDL.
- **Version guard (R1b):** each `Record::is_supported()` is the existing method, ported unchanged. `Loaded::load` calls it on every load, as the `constraint = x.is_supported()` attributes do today, but it can no longer be forgotten.
- **Trailing bytes:** spec §14.1 relies on "Anchor 1.2 decodes `#[account]` structs with Borsh and ignores trailing bytes". The loader keeps this rule: require `data_len() >= T::SIZE` and cast `&data[..T::SIZE]`.

### Creating and closing records

Creating an account: `pinocchio_system`'s `create_account_with_minimum_balance_signed` with the PDA's seeds, then write `disc`, `version` and `bump`. Guarantee addresses are predictable from `AgencyBook.next_agency_seq` (ADR 0036). Anyone can therefore send lamports to the next address first, and a plain `CreateAccount` then fails, which blocks registration (the "pre-funded PDA" denial of service that Anchor's `init` handles with transfer + allocate + assign). Use `CreateAccountAllowPrefund` for every PDA whose address is predictable. The crate lists it; I did not read its exact semantics.

Closing (ADR 0036 closable `Guarantee`, `ClaimFiling`, `PendingAdjustment`, and the capital requests): one helper, used everywhere.

```rust
/// Close `acct` to `dest`: refuse self-close (Anchor 1.2.2 behaviour),
/// move all lamports, then let the runtime reclaim it.
pub fn close(acct: &mut AccountView, dest: &mut AccountView) -> ProgramResult {
    if acct.address() == dest.address() {
        return Err(FrameworkError::ConstraintClose.into());
    }
    dest.set_lamports(dest.lamports().checked_add(acct.lamports()).ok_or(MutavError::MathOverflow)?);
    acct.set_lamports(0);
    acct.close() // 0.12: AccountView::close() -> Result<(), ProgramError>; verify it zeroes data and resets the owner
}
```

`AccountView::close()` exists in 0.12; I did not read its body to confirm that it clears the data and reassigns the owner, and the helper's test must assert both. ADR 0036's rent destination (`rent_collector` in `ProtocolConfig`, or the stored `payer` of a `PendingAdjustment`) is a relational check in each context, not part of the helper.

## 3. Validation layer

### What Anchor does today

On `main`, 41 `Accounts` contexts carry 163 `#[account(...)]` attributes: 106 `seeds =`, 100 `constraint =`, 2 `has_one`, 14 `init`, 2 `close =`, 52 `InterfaceAccount`, 36 `Signer`, 21 `Program`, plus implicit owner, discriminator, duplicate-mutable-account and `Program<System>` checks. ADR 0033 adds `has_one` to every context. Pinocchio gives "no framework-provided owner check, signer check, discriminator validation, or writable assertion" ([Chainstack](https://docs.chainstack.com/docs/solana-pinocchio-vs-quasar)). Accretion, which sells Pinocchio audits, reports finding "more bugs in Pinocchio programs than in equivalent Anchor ones", typically a check present in one handler and missing from a near-identical one ([Accretion](https://accretion.xyz/services/pinocchio-audits)). The design goal is that a missing check fails to compile or fails a generated test.

### The house kit

Two layers. **Type-level checks** sit in constructors, so a handler cannot hold the type without them. **Relational checks** sit in each context's `load()`.

| Anchor construct | Kit replacement | Checked in |
|---|---|---|
| `Signer<'info>` | `Signer::load(a)`: `is_signer()` | constructor |
| `Account<'info, T>` (owner, discriminator, decode) | `Loaded::<T>::load(a, program_id)`: `owned_by(program_id)`, `data_len() >= SIZE`, `disc == T::DISC`, `is_supported()` | constructor |
| `mut` | `LoadedMut::<T>`, adding `is_writable()` | constructor |
| `seeds = […], bump = x.bump` | `pda::expect(a, &[SEED, parent, id], bump)` using `Address::derive_address` (sha256, no syscall) | `load()` |
| `seeds = […], bump` (no stored bump) | Store the bump. Carve `bumps: [u8; 8]` into `ReserveConfig` for the token-account PDAs at the reset; `find_program_address` only in `init_reserve` | `load()` |
| `has_one = protocol` (ADR 0033) | `expect_eq(rc.protocol, protocol.address())` | `load()` |
| `address = config.reserve_mint` | `expect_eq(a.address(), &rc.reserve_mint)` | `load()` |
| `constraint = config.is_operator(..)` | `roles::authorize(&signer, Self::WHO, &p, Some(&rc))` (below) | `load()` |
| `Program<'info, System>` (CVE-2026-45137 class) | `Program::<System>::load(a)`: `address() == SYSTEM_ID` and executable | constructor |
| `Interface<'info, TokenInterface>` | `TokenProgram::load(a, &rc.reserve_token_program)`: exact stored ID | constructor + `load()` |
| `InterfaceAccount<'info, TokenAccount>` | `TokenAccount::load(a, token_program)`: owner is that token program, length ≥ 165, initialised, Token-2022 account-type byte when longer; exposes `mint()`, `owner()`, `amount()`, `is_frozen()` | constructor |
| `InterfaceAccount<'info, Mint>` | `Mint::load(a, token_program)` plus `token_guard::check_reserve_mint` where needed | constructor |
| `init` / `close =` | `create_pda(…)` and `close(…)` helpers (section 2) | handler |
| Duplicate mutable accounts (Anchor 1.x automatic) | `dup::distinct(&[&a, &b, …])` over every writable slot | `load()` |
| `remaining_accounts` | Same loaders in a loop, plus a seq or PDA check per item and `distinct` over the batch | handler |
| `UncheckedAccount` with `/// CHECK:` | `&AccountView` with the check written in `load()` and a comment, the same discipline | `load()` |

Token accounts and mints are parsed through `pinocchio_token::state::{Account, Mint}` for classic SPL Token. For Token-2022, the account-type byte at offset 165 and the TLV extensions follow. `pinocchio-token-2022` 0.5.1 lists `StateWithExtensions`, `ExtensionType` and per-extension structs such as `PermanentDelegateExtension`, but its index shows no mint-side `TransferFeeConfig` reader. `token_guard::check_reserve_mint` checks both fee epochs and the fee authority, so either that type is found in the crate or a short TLV walker (type `u16`, length `u16`, value) is written and tested against mints built with `spl-token-2022` in LiteSVM. The pilot mint (BRS) is classic SPL Token, so Token-2022 is defence, not a hot path.

### Per-instruction context

```rust
pub struct PayClaim<'a> {
    pub operator: Signer<'a>,
    pub protocol: Loaded<'a, ProtocolConfig>,
    pub reserve_config: Loaded<'a, ReserveConfig>,
    pub state: LoadedMut<'a, VaultState>,
    pub guarantee: LoadedMut<'a, Guarantee>,
    pub claim_filing: &'a mut AccountView, // decoded in the handler: a missing filing is ClaimNotFiled (spec §5.4 rule 1)
    pub reserve: TokenAccount<'a>,
    pub payments_account: TokenAccount<'a>,
    pub vault_authority: &'a AccountView,
    pub reserve_mint: Mint<'a>,
    pub token_program: TokenProgram<'a>,
    pub event_authority: EventAuthority<'a>,
    pub program: SelfProgram<'a>,
}

impl<'a> PayClaim<'a> {
    /// Account order and flags, the same order the frozen IDL declares.
    /// Drives the IDL conformance test and the substitution matrix.
    pub const ACCOUNTS: &'static [Meta] = &[
        Meta::signer("operator"), Meta::ro("protocol"), Meta::ro("reserve_config"),
        Meta::w("state"), Meta::w("guarantee"), Meta::w("claim_filing"),
        Meta::w("reserve"), Meta::w("payments_account"), Meta::ro("vault_authority"),
        Meta::ro("reserve_mint"), Meta::ro("token_program"),
        Meta::ro("event_authority"), Meta::ro("program"),
    ];
    /// Who may call: never paused, never coverage-gated, operator only (spec §5.4).
    pub const WHO: &'static [Role] = &[Role::Operator];

    pub fn load(id: &Address, accounts: &'a mut [AccountView], notice: &[u8; 32]) -> Result<Self, ProgramError> {
        let [operator, protocol, rc, state, g, filing, reserve, payments, auth, mint, tp, ea, prog, ..] = accounts
        else { return Err(ProgramError::NotEnoughAccountKeys) };

        let operator = Signer::load(operator)?;
        let protocol = Loaded::<ProtocolConfig>::load(protocol, id)?;
        pda::expect(&protocol, &[PROTOCOL_SEED], protocol.get().bump)?;
        let rc = Loaded::<ReserveConfig>::load(rc, id)?;
        expect_eq(&rc.get().protocol, protocol.address(), MutavError::WrongProtocol)?; // has_one (ADR 0033)
        roles::authorize(&operator, Self::WHO, &protocol.get(), Some(&rc.get()))?;

        let state = LoadedMut::<VaultState>::load(state, id)?;
        pda::expect(&state, &[STATE_SEED, rc.address().as_ref()], state.get().bump)?;
        let g = LoadedMut::<Guarantee>::load(g, id)?;
        // Guarantee seeds bind the reserve: ["guarantee", reserve_config, agency_key, agency_seq LE].
        // agency_key comes from the args or the AgencyBook; the check is a derive_address compare.

        pda::expect_raw(filing, &[FILING_SEED, g.address().as_ref(), notice], None /* bump read from the filing */)?;
        let tp = TokenProgram::load(tp, &rc.get().reserve_token_program)?;
        let reserve = TokenAccount::load(reserve, &tp)?;
        pda::expect(&reserve, &[RESERVE_SEED, rc.address().as_ref()], rc.get().bumps[BUMP_RESERVE])?;
        let payments = TokenAccount::load(payments, &tp)?;
        expect_eq(payments.address(), &rc.get().payments_account, MutavError::InvalidPaymentsAccount)?;
        pda::expect_raw(auth, &[AUTHORITY_SEED, rc.address().as_ref()], Some(rc.get().authority_bump))?;
        let mint = Mint::load(mint, &tp)?;
        expect_eq(mint.address(), &rc.get().reserve_mint, MutavError::InvalidMint)?;
        dup::distinct(&[state.view(), g.view(), filing, reserve.view(), payments.view()])?;

        Ok(Self { /* … */ })
    }
}
```

The handler body (rules 1–8 of `pay_claim`) ports almost unchanged; only field access changes (`g.leg(leg)?.paid.get()`).

### Making "forgot one check" a test failure

1. **Types.** A handler cannot read a `Guarantee` except through `Loaded<Guarantee>`, which has already run owner, discriminator, size and version checks. There is no `Loaded::new_unchecked`.
2. **Account-substitution matrix (new test).** For every instruction, walk `ACCOUNTS` and build a passing transaction from the happy-path fixture. Then, slot by slot, substitute: an account of the right type owned by another program; the same type from **another reserve** (ADR 0033's isolation); a wrong-seed PDA; a non-signer for a signer slot; a read-only for a writable slot; a duplicate of another writable slot; for program slots, a look-alike program. Every substitution must fail, and the test records which error. This turns the 163 implicit guarantees into one generated table an auditor can read, and it would have caught the "missing in one of N similar handlers" class. It also runs unchanged against today's Anchor build, so it can land first and serve as the oracle.
3. **Check-site registry.** Reuse the rounding-site registry pattern (`tests/tests/rounding_sites.rs` on `test/spec4-properties`): a source scan that lists every `pda::expect`, `expect_eq`, `authorize` and `distinct` call per context and fails when one appears, moves or disappears without the registry changing. Review then sees check changes as a diff of one file.

### Roles (ADR 0020, 0033, 0034)

The role model becomes a closed enum and one function. Each instruction states its callers as data.

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role { ProtocolAdmin, ReserveAdmin, Operator, Pauser, Guardian }

/// The first role in `allowed` that `signer` holds, or Unauthorized.
pub fn authorize(s: &Signer, allowed: &[Role], p: &ProtocolConfig, r: Option<&ReserveConfig>) -> Result<Role, ProgramError> {
    let k = s.address();
    allowed.iter().copied().find(|role| match role {
        Role::ProtocolAdmin => *k == p.admin,
        // ADR 0033 decision 6: a zero reserve_admin means the protocol admin.
        Role::ReserveAdmin  => r.is_some_and(|r| *k == if r.reserve_admin == ZERO { p.admin } else { r.reserve_admin }),
        Role::Operator      => r.is_some_and(|r| r.is_operator(k)),       // per reserve; zero when revoked
        Role::Pauser        => p.pauser != ZERO && *k == p.pauser,
        Role::Guardian      => p.is_guardian(k),                          // never matches the zero key
    }).ok_or(MutavError::Unauthorized.into())
}
```

| Instruction (examples) | `WHO` |
|---|---|
| `pay_claim`, `file_claim`, `register_guarantee`, `contribute_fees`, `sweep_income` | `[Operator]` |
| `pause` | `[Pauser, ProtocolAdmin, Guardian]` |
| `tighten` (ADR 0034 decision 1) | `[Pauser, Guardian, ProtocolAdmin]`, plus the strictly-tighter check per param |
| `cancel_cover_adjustment` | `[Operator, Pauser, Guardian]` |
| `unpause`, `set_protocol_config`, `promote_reserve` | `[ProtocolAdmin]` |
| `set_reserve_config`, `fulfil_deposits`, `fulfil_redeems`, `approve_claim` | `[ReserveAdmin]` |
| `revoke_operator` | `[Pauser, ProtocolAdmin]` |
| `finalize_cover_adjustment`, `refresh`, `advance_queue_head` | `[]` (permissionless; no signer slot) |

Two properties come out of this shape. A **role-matrix test** iterates every instruction's `WHO` against the authority table in `docs/security/baseline.md` and fails on any divergence. Events that record `by` take the returned `Role`. **Distinctness** (operator, protocol admin, pauser and guardians are different keys) stays in the pure `validate_roles` / `validate_role_key`, ported unchanged and called on every propose and accept, as today. The protocol admin is a Squads v4 vault: from the program's side it is a signer account like any other, so the Squads execute path needs nothing new.

### Upgrade-authority check (`initialize_protocol`)

Anchor's `Program<'info, Mutav>` plus `ProgramData` constraint becomes hand parsing. The ProgramData address must equal `find_program_address([program_id], BPF_LOADER_UPGRADEABLE)`, its owner must be the upgradeable loader, the bincode tag `u32` at offset 0 must be 3 (`ProgramData`), and the `Option<Pubkey>` upgrade authority at offset 12 (tag byte, then 32 bytes) must equal the signer. This is about 20 lines; the existing `AccountNotProgramData` test covers it.

## 4. CPIs

| Today (`anchor_spl::token_interface`) | Pinocchio | Signing |
|---|---|---|
| `transfer_checked` out of a reserve token account (`vault_transfer`, 10 sites) | `pinocchio_token::instructions::TransferChecked::new(from, mint, to, authority, amount, decimals)` | vault authority PDA `["authority", reserve_config, bump]` |
| `transfer_checked` from an investor or the operator into the reserve | same, `.invoke()` | the user's own signature, no seeds |
| `mint_to` / `burn` of shares | `MintTo`, `Burn` (share mint authority = vault authority) | PDA |
| `init` of reserve token accounts and the share mint | `CreateAccount` + `InitializeAccount3` / `InitializeMint2` | PDA seeds for the new accounts |
| `create_owner_ata` in `cancel_deposit` / `cancel_redeem` | `pinocchio-associated-token-account` idempotent create; the ATA program itself rejects a wrong address | payer signs |
| `init` of MUTAV records | `pinocchio_system::create_account_with_minimum_balance_signed` / `CreateAccountAllowPrefund` | record PDA seeds |

```rust
/// The one signed transfer out of a reserve-owned token account.
pub(crate) fn vault_transfer(c: &VaultCpi, amount: u64) -> ProgramResult {
    let bump = [c.authority_bump];
    let seeds = [Seed::from(AUTHORITY_SEED), Seed::from(c.reserve_config.as_ref()), Seed::from(&bump)];
    let signer = Signer::from(&seeds); // pinocchio::cpi::{Seed, Signer}; a seeds! macro also exists
    let ix = TransferChecked::new(c.from, c.mint, c.to, c.authority, amount, c.decimals);
    // token_program was already checked equal to reserve_config.reserve_token_program in load().
    if c.token_program == &pinocchio_token::ID {
        ix.invoke_signed(&[signer])
    } else {
        // Token-2022: its own TransferChecked alias, or the *_with_program variants (see below).
        pinocchio_token_2022::instructions::TransferChecked::new(/* … */).invoke_signed(&[signer])
    }
}
```

`pinocchio-token` 0.8.0's `TransferChecked` is generic over `Program: TokenInterface` and offers `invoke`, `invoke_signed`, `invoke_signed_with_program(signers, program)` (which checks the address through `TokenInterface::verify`) and `invoke_signed_with_unverified_program` ([docs.rs](https://docs.rs/pinocchio-token/0.8.0/pinocchio_token/instructions/transfer_checked/struct.TransferChecked.html)). Whether one call site can target Token-2022 through `*_with_program`, or must use `pinocchio_token_2022`'s own type as sketched, is **not confirmed**: `TokenInterface`'s docs say other addresses may be accepted when "a compatible program can process the same instruction layout" but do not name Token-2022. The exact `Seed` / `Signer` constructors in 0.12 are also not confirmed; `cpi::Seed`, `cpi::Signer`, `cpi::invoke_signed` and the `seeds` macro exist in `solana-instruction-view`.

With p-token live, the callee side of a token transfer costs about 80 CU for any framework; the `invoke` syscall (about 1,000 CU) dominates either way (framework report, performance notes).

**Squads stays outside.** The protocol admin signs through a Squads v4 vault, and the upgrade authority is a separate multisig. MUTAV never CPIs into Squads; Squads CPIs into MUTAV with the vault PDA as a signer. The Squads execute overhead (about 25k–60k CU per execute, `docs/technical-resources/compute-units.md`) is unchanged by the framework.

## 5. Events and errors

### Events: same self-CPI, no heap

The existing `emit_event!` already bypasses `emit_cpi!` and sends `EVENT_IX_TAG_LE ‖ E::DISCRIMINATOR ‖ Borsh(body)` from the `__event_authority` PDA through one shared `#[inline(never)]` function (`programs/mutav/src/events.rs`). Every one of the 42 events is fixed-size (no `Vec`, `Option` or `String` in `events.rs`), so the body is again packed little-endian bytes. The port keeps the same wire bytes and drops the heap:

```rust
pub trait Event { const DISC: [u8; 8]; fn write(&self, out: &mut [u8]) -> usize; } // packed LE == Borsh for fixed-size events

#[inline(never)]
pub fn emit<E: Event>(ea: &EventAuthority, program: &SelfProgram, e: &E) -> ProgramResult {
    let mut buf = [0u8; 256];                       // Anchor's own capacity for Event::data
    buf[..8].copy_from_slice(&EVENT_IX_TAG_LE);
    buf[8..16].copy_from_slice(&E::DISC);           // sha256("event:<Name>")[..8]
    let n = 16 + e.write(&mut buf[16..]);
    let metas = [InstructionAccount::readonly_signer(ea.address())]; // constructor name unsure
    let ix = InstructionView { program_id: &crate::ID, accounts: &metas, data: &buf[..n] };
    let bump = [EVENT_AUTHORITY_BUMP];
    invoke_signed(&ix, &[ea.view()], &[Signer::from(&[Seed::from(b"__event_authority"), Seed::from(&bump)])])
}
```

`emit_config_changes` exists today because "a `set_config` touching ~40 fields ran out of the 32 KiB heap". With a stack buffer reused per event, and `ConfigChanges` as a fixed array of at most 64 entries, the heap limit disappears. Writing `Event::write` by hand for 42 events is mechanical; a `macro_rules!` over the field list keeps it short. `tests/tests/event_wire.rs` already asserts the bytes, and it is the acceptance test. The incoming side (the dispatch arm in section 1) is the other half of the contract.

### Errors: same numbers

```rust
#[repr(u32)]
pub enum MutavError { Unauthorized = 6000, RolesNotDistinct, Paused, InvalidParameter, /* … append-only … */ }
impl From<MutavError> for ProgramError { fn from(e: MutavError) -> Self { ProgramError::Custom(e as u32) } }
```

The 55 `MutavError` codes keep `6000 + index`, so the 458 test assertions and the client's error decoding (43 references in `app/` and `scripts/`) keep working. Anchor framework failures that tests and tooling assert on (`ConstraintSeeds` 2006, `AccountNotInitialized` 3012, `AccountOwnedByWrongProgram`, `ConstraintDuplicateMutableAccount`, `AccountNotProgramData`) get a small `FrameworkError` enum that **reuses Anchor's numbers** on purpose, documented as such. That keeps about 15 test assertions and any alert keyed on them stable. Anchor also logs `AnchorError occurred. Error Code: …`; nothing in `scripts/` parses that text, so a short `msg`-style log is enough.

### Arguments

Every instruction argument except `set_config`'s `Vec<ConfigParam>` is fixed-size, so its Borsh bytes equal a packed Pod struct read with `bytemuck::try_from_bytes` (exact length). The `ConfigParam` list (at most 16, a 1-byte variant tag and a fixed payload per variant) gets a hand decoder of about 40 lines, tested against `clients/js` encodings in `tests/fixtures/client/vectors.json`. One deliberate difference: Anchor tolerates trailing argument bytes, while the port requires exact length. The Codama client always sends exact data.

## 6. Math, coverage, pricing and the rounding registry

**Unchanged:** `math.rs` (u128 math with explicit rounding in the reserve's favour), `pricing.rs`, `coverage.rs` (the coverage gate, and the rule that it never blocks a claim payment), `allowlist.rs` (Merkle proofs; `Pubkey` becomes `Address`), `constants.rs` (seeds, sizes, `RESERVED_SEED_PREFIXES`, `RETIRED_SEEDS` and the seed-prefix tests), the pure `validate_config` / `validate_roles`, and the ADR 0036 "guarantee core" methods (`can_file`, `close_allowed`, `remaining_cover`, `tail_until`). Their only edits are mechanical: `Result<T>` becomes `Result<T, ProgramError>`, `err!(MutavError::X)` becomes `Err(MutavError::X.into())`, `require!` becomes a three-line local macro, and Pod fields need `.get()`. `overflow-checks = true` stays in the release profile.

**Rounding registry:** the source scan is keyed by `(file, function, token)`. Keeping file paths and handler function names identical (section 1) keeps most keys; the moved sites show up as an intentional registry diff in the port PR. The oracle and property tests stay valid because the math is pure. `tests/tests/client_vectors.rs` keeps proving parity between the Rust math and `clients/js/src/math.ts`.

## 7. IDL and client

Everything off-chain hangs off the Anchor IDL. `scripts/generate-client.ts` runs `rootNodeFromAnchor(idl)` and CI fails on any client diff. `scripts/idl-compat.ts` diffs against the last released `mutav.json` and parses Anchor-IDL shapes. `release.yml` runs `anchor idl build` for the Program Metadata write, which the Squads proposal carries and `verify-proposal` pins by hash. The generated client has about 31k LOC: 37 instructions, 14 PDAs, 41 events, 7 accounts.

Three ways to produce the IDL without Anchor:

| Option | State, Dec 2026 | Fit |
|---|---|---|
| **Frozen Anchor-format IDL as the contract** (recommended bridge) | The last `anchor idl build` output at the reset, committed as `idl/mutav.json` and edited by hand after that | Zero change to `generate-client.ts`, `idl-compat`, release, Program Metadata, Crucible. Correctness comes from a conformance test, not generation |
| codama-rs macros (`CodamaAccount`, `CodamaInstruction`, `CodamaPda`, `CodamaEvent`) | `codama` 1.0.0 (2026-11-05), 2.0.0-rc.0 (2026-11-28); the README called the extraction macros "still in progress" | The long-term source. Produces a Codama root node, so `generate-client.ts` swaps `rootNodeFromAnchor` for the root node and `idl-compat` is rewritten for Codama nodes. PDA-seed and event fidelity untested for MUTAV |
| Shank (`shank` 0.4.9, Metaplex) | Pre-1.0, quiet since September | Emits a legacy Anchor-like IDL; whether `nodes-from-anchor` reads it with full PDA and event metadata is unverified |

**Recommendation:** freeze the IDL at the reset and prove the program against it.

- **Conformance test (Rust, runs in CI):** for every IDL instruction, check its discriminator against `disc.rs`, its account names, order, `writable` and `signer` against the context's `ACCOUNTS`, and its argument layout against `size_of::<Args>()` plus round-trips of sample encodings. For every account type, check the discriminator and every field offset and size against `offset_of!` on the Pod struct. For every event, check the discriminator and field layout against `Event::write`. Then the IDL cannot drift from the program, in either direction.
- **The client API stays stable** because the IDL is the same file; the CI diff gate stays green by construction.
- **Later**, generate the same JSON from codama-rs annotations and let the CI diff prove equivalence before switching sources.
- **Squads display and Program Metadata:** the IDL written to Program Metadata is the same JSON, so whatever reads it today reads it tomorrow. I did not verify which IDL formats the Squads app itself decodes.

## 8. Testing and audit

**LiteSVM suite (about 20k LOC, 438 tests):** it drives the compiled `.so`, so the assertions survive. What changes:

- 98 builder references (`mutav::instruction::*`, `mutav::accounts::*`) in 5 files become a small `mutav::client` module (behind a `client` feature) that builds instructions from `disc.rs`, each context's `ACCOUNTS` and the Pod args.
- 10 `AccountDeserialize` uses become `bytemuck` reads of the Pod structs.
- About 15 Anchor framework-error assertions keep their numbers (section 5).
- The golden layout tests (`tests/tests/layout/`) keep their fixtures. The decode side switches from Borsh to Pod casts, and both decoders can run side by side during the port.

**Mollusk CU benches:** CLAUDE.md names Mollusk for compute benchmarks, but `tests/tests/compute.rs` measures in LiteSVM. A port is the natural moment to add per-instruction Mollusk benches that run against both builds, and the 30%-of-1.4M ceiling test stays.

**Fuzzing:** Crucible runs on the compiled program and accepts Anchor, Codama or Shank IDLs ([Crucible](https://github.com/asymmetric-research/crucible)), so the frozen IDL keeps typed fuzzing available. Trident is stuck on Agave 2.x for Anchor and Pinocchio alike. Anchor 2.0's built-in `anchor fuzz` would not apply.

**What the auditor needs to see** (on top of today's spec, ADRs and tests):

1. The kit (section 3) as a small, separately reviewed module with its own unit tests: every constructor, `pda::expect`, `close`, `distinct`, `authorize`.
2. The account-substitution matrix output: instruction × slot × substitution × error.
3. The role matrix against `docs/security/baseline.md`.
4. An `unsafe` inventory. The target is zero `unsafe` in MUTAV code (bytemuck casts and `try_borrow*` only, no `borrow_unchecked`), with the pinned Pinocchio version and its audits listed (Zellic and Neodyme, 2025: 1 critical and 3 high, all in the library).
5. The IDL conformance test and the event-wire test.
6. A mapping from each Anchor constraint in the last Anchor build to the line that replaced it, generated from the check-site registry diff.

## 9. Architecture

<!-- SVG-DIAGRAM -->
```text
 Off-chain                                         On-chain: MUTAV program (Pinocchio, no_std, no heap)
 ─────────                                         ────────────────────────────────────────────────────
 idl/mutav.json (frozen) ─► Codama ─► clients/js ─► tx ─► program_entrypoint! ─► dispatch (8-byte disc)
   ▲ conformance test         ▲                                                   │      └─ EVENT_IX_TAG → accept_self_cpi
   │                          │                                                   ▼
 app/ · verify-proposal · governance watch · Squads    instructions/{admin,operator,capital,public}
                                                          Context::load()  ◄─ kit: Signer, Loaded<T>, TokenAccount,
                                                          │                       Program, pda, roles::authorize, distinct
                                                          ▼
                                                        handler ─► pure core: math, coverage, pricing, allowlist,
                                                          │                    guarantee core, validate_config
                                                          ├─► state/ Pod records (ProtocolConfig, ReserveConfig,
                                                          │        VaultState, Product, AgencyBook, Guarantee, …)
                                                          ├─► CPI: pinocchio-token / -token-2022 / -system / -ata
                                                          └─► events::emit ─► self-CPI (event authority) ─► indexers
```

### Instruction groups and their Pinocchio shape

| Group (instructions) | Accounts and checks | CPIs | Special in Pinocchio |
|---|---|---|---|
| **Protocol admin: set-up** (`initialize_protocol`, `init_reserve`, `promote_reserve`) | Upgrade authority via hand-parsed ProgramData; `WHO = [ProtocolAdmin]` after set-up; `token_guard` on the reserve mint | System `CreateAccount` (allow-prefund) ×N; `InitializeMint2`, `InitializeAccount3` | `find_program_address` only here; store every bump (`bumps` carve in `ReserveConfig`). Largest context, ported last |
| **Protocol admin: roles** (`propose_*`, `accept_*`, `cancel_pending*`, `set_guardians`, `revoke_pauser`, `revoke_operator`) | `Signer`, `LoadedMut<ProtocolConfig>` or `ReserveConfig`; `authorize`; pure `validate_role_key` | none | 72 h expiry from `Clock`; the operator is per reserve (ADR 0033) |
| **Protocol admin: config** (`set_protocol_config`, `set_reserve_config`, `tighten` per ADR 0034, `set_payments_account`, `set_treasury_account`, `set_allowlist_root`, `clear_fulfil_halt`, `pause`, `unpause`) | As above; `WHO` per ADR 0034 ratchet table | none | Hand-decoded `ConfigParam` list (≤ 16); stack `ConfigChanges`; one `ConfigUpdated` per field from one buffer |
| **Operator: guarantee lifecycle** (`register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`, `close_guarantee`, ADR 0036 account close) | `WHO = [Operator]` (finalize permissionless; cancel adds pauser and guardians); `AgencyBook` seq; `Product` version; coverage gate (pure) | System create; lamport close to `rent_collector` / `payer` | Predictable PDA → allow-prefund create; `close()` helper with self-close refusal; `distinct` over book, guarantee and state |
| **Operator: money** (`contribute_fees`, `sweep_income`, `file_claim`, `pay_claim`, `settle_payout`; `approve_claim` by the reserve admin) | Token-account loaders bound to stored addresses; `pay_claim` never paused, never coverage-gated | `TransferChecked` (signed out of the reserve; operator-signed in) | `pay_claim` keeps its 2× CU limit in the composer; its property test (the gate never blocks a claim payment) runs unchanged |
| **Capital** (`request_deposit`, `request_redeem`, `cancel_*`, `fulfil_deposits`, `fulfil_redeems`, `claim_shares`, `claim_assets`) | Investor `Signer` + Merkle allowlist (pure); fills `WHO = [ReserveAdmin]`; requests through `remaining_accounts` | `TransferChecked`, `MintTo`, `Burn`; ATA idempotent create | Loop with `Loaded<DepositRequest>` per item, seq check, `distinct` over the batch; close to owner |
| **Public** (`refresh`, `advance_queue_head`) | No signer; adapter or request accounts in `remaining_accounts` | none | Permissionless: every input account fully loaded and seed-checked |
| **Event stub** (`EVENT_IX_TAG`) | `event_authority` is the PDA and a signer | n/a | Must exist, or every event fails |

## 10. Migration path, cost and Anchor 2.0

### If it were ever chosen

Only during the ADR 0033/0035/0036 layout reset, before the external audit and mainnet `initialize`. After mainnet, per-lease layouts and event fields are frozen (spec §14.2, §14.4), so a later port would be a bit-compatibility exercise forever.

1. **Spike (about 1–1.5 pw).** Port `register_guarantee` (create + seeds + coverage gate) and `pay_claim` (signed CPI + event) behind the kit. Decode the golden fixtures, diff the event bytes, and measure CU in Mollusk and binary size. This calibrates every estimate below.
2. **Land the reset on Anchor first**, as planned. Freeze `idl/mutav.json` and the golden fixtures from that build.
3. **Land the new tests on Anchor:** the substitution matrix, the role matrix, IDL conformance (against the Anchor build) and the check-site registry. They pass on Anchor and become the oracle.
4. **Build the kit, events, errors and Pod state** with their own unit tests.
5. **Port by group, public → operator → capital → protocol admin, set-up last.** Run the whole suite against both `.so` files in CI (**differential port**). Because layout, discriminators, events and error numbers are identical, every one of the 438 tests is a differential check.
6. **Internal audit of the port**, then hand the frozen IDL, the matrices and the registry to the external auditor.

Effort stays at the framework report's **12–20 person-weeks** (program 6–10, IDL and tooling 2–3, tests 2–4, re-audit 2–3). This design moves weight from "IDL and tooling" (the frozen IDL removes most of it) to "tests" (the matrices), and it does not change the total much. These are inferences, not measurements.

### Estimated deltas

| Metric | Anchor 1.2.2 today | Pinocchio estimate | Basis |
|---|---|---|---|
| Typical instruction CU | 21,515 (`revoke_pauser`) to 66,549 (`fulfil_redeems`) at `opt-level = "z"` | Lower; plausibly 30–60% on simple instructions, less on CPI-heavy ones. **Unmeasured** | Fixed Anchor overhead about 450 CU per instruction after 1.2.0; Borsh decode of the 1.2 KB config avoided; syscalls unchanged: `create_program_address` about 1,500, `invoke` about 1,000, each event self-CPI at least about 1,000 (performance notes; `docs/technical-resources/compute-units.md`) |
| PDA verification | `create_program_address` syscall, about 1,500 CU each with stored bumps | `derive_address` (sha256), cheaper; exact cost unmeasured | [solana-address docs](https://docs.rs/solana-address/latest/solana_address/struct.Address.html) |
| Entrypoint | n/a | 11 CU flat with SIMD-0449, 45–143 CU otherwise for 4–16 accounts | SIMD-0449 benchmark via Solana Compass |
| Binary | 724,472 B (`opt-level = "z"`) | about 145–240 KB, assuming a 3–5× shrink | Extrapolated from Anchor v2's multisig example (4.5× smaller), not measured |
| ProgramData rent | about 3.68 SOL ≈ R$1,440 at 5,080 lamports/byte | about 2.5–3 SOL freed, once, refundable (≈ R$980–1,170) | Framework report |
| Fees | 5,000 lamports per signature; no CU price set | Same | CU does not change fees at pilot volume |

A smaller binary would also let MUTAV return to `opt-level = 3`, which the project gave up for 1.16 SOL of binary rent.

### Anchor 2.0 (rc.4) against hand-rolled Pinocchio

| Concern | Anchor 2.0 rc.4 gives | Hand-rolled Pinocchio (this design) |
|---|---|---|
| Owner, signer, discriminator, seeds, `has_one`, init and close checks | Generated from derive attributes, on a Pinocchio substrate | Written once in the kit, proven by the substitution matrix |
| Account layout | `Account<T>` is zero-copy by default (`Pod`), so MUTAV's unaligned fields need reordering or wrappers; `BorshAccount<T>` for the rest | Alignment-1 wrappers keep ADR 0036 bytes exactly |
| Serialisation | Wincode replaces Borsh; identical bytes for fixed-size primitives is plausible but **untested** | Packed LE by construction, tested by the golden fixtures |
| Discriminators and event wire format | Custom `Discriminator` allowed; whether the **defaults** stay v1 and whether events keep v1's self-CPI is **unverified** | Hard-coded v1 values |
| IDL and client | Generated IDL; Kit-native TS client; Program Metadata | Frozen Anchor-format IDL plus conformance test; codama-rs later |
| Fuzzing and tests | Built-in Crucible (`anchor fuzz`); LiteSVM via `anchor_v2_testing` (git-only dependency) | Crucible from the IDL; LiteSVM and Mollusk as today |
| Errors | `ProgramError`; the `error!` shim does not build v1's `AnchorError` | Same numbers as today by design |
| Audit status | Internally reviewed by OtterSec (the maintainer); no independent audit; no stable date | Pinocchio audited (2025); MUTAV's kit is new code an auditor must read |
| Effort | Lower on validation, higher on verifying wire compatibility | All validation by hand; wire compatibility free |

Anchor 2.0 would give the validation layer for free, which is the part this study spends most of its design on. Hand-rolled Pinocchio gives exact control of the wire format, which is the part MUTAV's frozen-layout discipline cares about most. If MUTAV ever leaves Anchor 1.x, the better path is probably Anchor 2.0 once it is stable and independently audited, with the layout kept through custom discriminators and alignment-1 wrappers. The one-instruction spike the framework report proposes (port `register_guarantee` to rc.4, diff the golden fixtures) answers that. This document is the fallback plan if 2.0's defaults turn out incompatible.

## What could not be verified

- Exact 0.12 signatures: whether the entrypoint hands `&[AccountView]` or `&mut [AccountView]`, the `Seed` / `Signer` constructors and `seeds` macro usage, `InstructionAccount` constructor names, and the arguments of the `_with_r2` macros.
- SIMD-0449 mainnet activation rests on one news report (Solana Compass, 1 December 2026); Pinocchio's own release notes predate it.
- Whether `pinocchio-token`'s `*_with_program` variants accept Token-2022, and whether `pinocchio-token-2022` exposes the mint `TransferFeeConfig` extension the mint guard reads.
- What `AccountView::close()` does exactly (data zeroing, owner reset), and the semantics of `CreateAccountAllowPrefund`.
- Which IDL formats the Squads app decodes for display; whether codama-rs or Shank can reproduce MUTAV's 14 PDAs and 41 events.
- Every CU and binary figure for the port: none was measured, and nothing in `mutav-protocol-solana` was built or run.
