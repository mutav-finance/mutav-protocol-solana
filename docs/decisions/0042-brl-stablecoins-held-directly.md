# 0042 — BRL stablecoins held directly

- **Status:** Accepted (2026-12-15), decided by Julia (founder). Not built: building waits for a BRL stablecoin that passes the mint screen and the issuer bar. Proposed (2026-12-15). The questions under *Open questions* (which coin, the de-peg bound, the caps and the rest of F3 to F11) stay open, to be set before anything is built or enabled. Builds on ADR 0041 (the settlement asset, asset slots of kind *held*, the settlement floor, the reserved seeds and earmarks) and on the parts of ADR 0027 accepted through it (decisions 1 to 4 and 8, A1, A2, A7). Takes up ADR 0027 A8 (in-transit accounting), A9 (a price bound that is never a pool's spot price) and A11 (a second BRL stablecoin as the first diversifier). When built, amends ADR 0023 (redemptions pay in the settlement asset only and may wait for a rebalance), ADR 0024 (`skim` and unsolicited money per asset) and ADR 0017 (issuer income stays in the settlement asset). Uses ADR 0034 decision 7 (destination delay) and ADR 0038 decision 7 (config delay with veto).
- **Spec.** Acceptance builds nothing, so [`spec.md`](../spec.md) is not edited for this ADR until the PR that builds it. The sections that change are listed under *Consequences*.

## Context

ADR 0041 makes every reserve one settlement asset plus up to 8 asset slots, and names the *held* kind: a token account the reserve owns, holding another asset directly. This ADR sets the rules for a held BRL stablecoin. A held asset needs no adapter program and no CPI into a venue. Both assets are BRL, so no FX price is involved (ADR 0027 A11).

- **Why hold a second BRL stablecoin.** Every real in the pilot reserve is BRS, so a BRS freeze, de-peg or redemption halt hits the whole reserve (ADR 0018). On 2026-11-29 BRS's mint authority was a 1-of-2 SPL multisig and its freeze authority a single wallet (ADR 0027, *Since* note). A second issuer spreads that risk without duration, rate or KYC-redemption risk.
- **What it does not do.** Claims are paid only in the settlement asset, and `pay_claim` refuses a frozen settlement account (`ReserveFrozen`). A second coin protects NAV and coverage. It does not keep claims paying through a BRS freeze.
- **No coin qualifies today.** See decision 14. That is why this ADR is written now and built later: the layout it needs is reserved by ADR 0041, and the auditor can read it as a design.
- **The market is thin.** BRS has one venue, a Meteora DLMM BRS/USDC pool of about US$18.5k (2026-11-29). Size has to move through issuers, which is asynchronous and KYB-gated (ADR 0027 amendment).

Terms used below, each once: an asset's **haircut** is a percentage cut applied to its value for prudence; a **de-peg** is the asset trading away from R$1; **in transit** is value that has left the reserve for an issuer and has not yet come back as the settlement asset.

## Decision

### 1. The trigger and the issuer bar

Nothing here is built until one BRL stablecoin meets both tests, and MUTAV re-reads it on chain at that time.

- **The mint screen** (ADR 0027 A2), at listing **and at every use**. The program refuses a mint with a permanent delegate, a transfer hook (even with a null program), a transfer fee or a transfer-fee authority, `Pausable`, `NonTransferable` or `DefaultAccountState = Frozen`. For an asset valued at par from raw units it also refuses `InterestBearingConfig` and `ScaledUiAmount`, for the reason `check_reserve_mint` does (an inference: A2 states the exception only for assets valued by their own price). It pins the mint by address and its token program, and records the freeze authority.
- **The issuer bar** (off-chain, recommended): a multisig freeze authority; published, attested reserves; a written redemption route to a Squads vault or a program-owned account, with timing; and a re-read of the mint's authorities before every cap raise (ADR 0027 A1).
- The bar is stricter than what BRS met on 2026-11-29 (a single-wallet freeze authority). Whether the bar is the screen alone or the screen plus written terms is the founders' call (F4).

### 2. One `AssetState` and two token accounts per asset

- **`AssetState`** at `["asset_state", reserve_config, mint]`, about 260 bytes (design-pass estimate; the size is pinned by the upgrade that builds it):
  - identity: `version`, `bump`, `slot`, `kind` (held), `flags` (`INPUTS_DISABLED`, `IMPAIRED`);
  - mint: `mint`, `token_program`, `decimals`, and the freeze authority recorded at listing;
  - tracked balances: `units` and `escrow_units`;
  - limits: `cap_units`, `max_share_bps`, `haircut_bps`;
  - price bound: `price_source`, `depeg_band_bps`, `max_staleness_secs`, `last_price`, `last_price_ts`;
  - rebalancing: `in_transit`, `in_transit_since`, `max_in_transit`, `max_slippage_bps`;
  - `_reserved: [u8; 64]`.
- **`asset_vault`** at `["asset_vault", reserve_config, mint]` holds the asset. **`asset_escrow`** at `["asset_escrow", reserve_config, mint]` holds its pending deposits. Both are owned by the vault authority.
- The slot shares the bitmap of ADR 0041 with every other kind, so a reserve has at most 8 slots. **Suggested working limit: 4 assets** (the settlement asset plus 3), pending a Mollusk benchmark (see *Consequences*).
- `claims`, `pending_redemptions`, treasury, payments, the income inbox and `unsolicited` stay settlement-only.

### 3. Deposits in any enabled asset

- `request_deposit` takes an `asset_slot` and that slot's `AssetState`. It requires `source.mint == slot.mint` (re-checked by the mint screen), refuses a slot with `INPUTS_DISABLED` or `IMPAIRED`, moves the tokens into that asset's escrow and adds to `escrow_units`.
- `cancel_deposit` refunds from the request's own escrow to the owner's associated token account of that mint.
- `fulfil_deposits` takes one `asset_slot` and that slot's accounts. It values each request at par for the shares it mints (decision 5), checks `cap_units`, `max_share_bps` and `max_tvl`, moves the units from escrow to `asset_vault`, and updates `units` and the cached totals. Whether the share check uses the par or the haircut value is set when the spec is written.
- A deposit in the settlement asset is `asset_slot = 0` and works as today.
- The allowlist and the demo banner rules do not change: the pilot is not open to public investment.

### 4. One FIFO queue, with `asset_slot` on the request

- The deposit queue stays a **single FIFO** under today's seeds. `DepositRequest` gains `asset_slot: u8`, carved from `_reserved` (ADR 0041; 0 = settlement asset).
- **A fill batch is single-asset.** It stops when the next request's slot differs. This avoids per-asset queues and new request seeds.
- **Known cost.** A request in asset X at the head blocks settlement-asset fills behind it until the protocol admin fills X. That needs a runbook entry.
- **Redemptions pay in the settlement asset only.** `RedeemRequest` does not change. `fulfil_redeems` uses `liquid_budget = settlement balance − settlement_floor` while any slot holds value, so a redemption may wait for a rebalance (ADR 0027 decision 2, decided 2026-10-10).
- **Claims, guarantee fees, the fee take and issuer income** stay in the settlement asset. `pay_claim` has **no diff**: it reads only the settlement balance and `coverage_required`, never an `AssetState` or a price. `contribute_fees` and `sweep_income` do not change.

### 5. Valuation

An asset's value is never above par, is rounded down, and is normalised to the settlement asset's decimals.

```text
coverage value of slot i = floor( units_i × min(p_i, 1) × (10_000 − haircut_i) / 10_000 )
held_value               = Σ over enabled slots
```

- `p_i` is the bounded price of decision 6. With no price source set, `p_i = 1`.
- **NAV value.** NAV counts the asset at par, `floor(units_i × min(p_i, 1))`, without the haircut; the coverage gate uses the formula above (ADR 0041 decision 6, decided by Julia (founder), 2026-12-15). A 1:1 deposit mints shares on the par value and does not move NAV per share. The program report drafted the haircut in both; its fill and cache text is read with this change.
- **An impaired asset is marked down for NAV too.** Once `IMPAIRED` is set, the haircut applies to NAV, coverage and fills from the next call, so no one enters or leaves at a stale value (ADR 0027 decision 8; ADR 0041 decision 6).
- **Coverage counts every asset at its haircut** (decided 2026-12-15). Liquidity for claims is protected by the settlement floor, not by the coverage gate.
- **The cached value.** `refresh` receives every enabled slot's `AssetState` and `asset_vault`, in bitmap order, and refuses a missing or extra account. It writes two totals and their time in `VaultState`: the haircut total (`held_value_total`) for the coverage gate, the par total for NAV, and `held_valued_at` (24 bytes, ADR 0041 decision 8). `register_guarantee`, `adjust_cover`, `request_redeem` and `clear_fulfil_halt` read that cache through `coverage_snapshot`, so they need no extra accounts. If the cache is older than `max_value_age_secs` they count both totals as 0 (fail closed).
- **Math.** `u128`, multiply before divide, explicit rounding in the reserve's favour: one `mul_div` haircut helper in `math.rs` and a `bounded_par_price()` in `pricing.rs`.

### 6. The de-peg guard

- **Automatic bound, when a price source is set.** If `|p_i − 1| > depeg_band_bps`, or the price is older than `max_staleness_secs`, the slot counts 0 for the gates and NAV, and its deposit fills are refused (`PriceOutOfBounds`, `StalePrice`). A frozen `asset_vault` also counts 0. Neither makes the other assets' valuation revert.
- **No pool spot price, ever** (ADR 0027 A9). No deep on-chain price for a BRL stablecoin is known today (**uncertain**). If a feed appears it is used with a cross-check, as ADR 0027 decision 6 does for TESOURO.
- **Recommended at first: no price source.** The asset is valued at par, capped, with a static `haircut_bps`. A de-peg is handled by people: guardians, the pauser or the protocol admin call `disable_asset_inputs` and `impair_asset` at once, and an off-chain watch alerts at roughly 50 to 100 bps off par. The governance watch has no price source today, so that alert needs one.
- **The NAV guard is unchanged.** A markdown from a de-peg or an impairment that moves NAV beyond `max_nav_move_bps` halts fills, which is the fail-closed outcome.

### 7. Per-asset caps start at 0

- `add_asset` creates the slot with `cap_units = 0`, `max_share_bps = 0` and `INPUTS_DISABLED` set. Listing an asset moves nothing and allows nothing.
- Three limits apply to every inflow: the absolute `cap_units`, the share `max_share_bps` of stable assets, and the reserve's `max_tvl`.
- **First values are the founders' call** (F9). Suggested in the design pass: a maximum share of 20 to 30% per asset and a settlement floor of 70%. The live values go in an ADR 0028 amendment when the first asset goes live.

### 8. The settlement floor

The floor of ADR 0041 decision 5 is enforced in `fulfil_redeems` and, in its share form, in `fulfil_deposits` for any slot other than the settlement asset. A rebalance only adds the settlement asset, so the floor never blocks it. `pay_claim` never reads the floor.

### 9. Rebalancing: the protocol admin, in two phases

Only one direction exists: from a held asset into the settlement asset. The protocol admin executes it through the Squads time lock (ADR 0027 decision 4).

1. **`begin_rebalance(slot, units)`** sends `units` from `asset_vault` to that asset's pinned **issuer destination**: MUTAV's KYB account at the issuer, a new destination kind in `propose_destination`, changed only after the 48 h destination delay with veto (ADR 0034 decision 7). It requires `in_transit + units ≤ max_in_transit`, runs the mint screen again, and books the amount as in transit **at the haircut**, never at par.
2. Off-chain, the issuer redeems the asset and the settlement asset is minted or bought and sent back.
3. **`complete_rebalance(slot, brs_in)`** books the **measured** arrival of the settlement asset. It requires at least `in_transit × (1 − max_slippage_bps)`. A partial arrival reduces the entry. A surplus above the expected amount goes to the unsolicited path (ADR 0024). An entry still open at its deadline is written down to its haircut until the protocol admin closes it (`InTransitExpired`).

- **Where the arrival lands is to confirm.** The program report books untracked settlement asset on `reserve`. ADR 0027 A8 requires a dedicated receiving account per mint, so the permissionless `skim` of ADR 0024 cannot race the close. This draft follows A8.
- **Loss bound.** A rebalance may lower NAV by at most `max_slippage_bps` of the amount and at most `free_capital`. Under coverage stress it may not lower stable assets (spec §5.7).
- **Swaps are not in this ADR.** One pinned pool under a `SwapBudget` (ADR 0027 A3, A4, A6), sized to pool depth (about 10,000 BRS per swap on 2026-11-29), is for small moves and comes later by amendment. The decisions report groups A3, A4 and A6 under this ADR; the program report defers them, and so do the seven instructions below.

### 10. Seven new instructions

| Instruction | Signer | Rule |
|---|---|---|
| `add_asset(mint, …)` | Protocol admin | Runs the mint screen and records the freeze authority; needs a free bit; creates `AssetState`, `asset_vault` and `asset_escrow` with caps 0 and `INPUTS_DISABLED` |
| `set_asset_caps` | Protocol admin | A raise is a loosening and waits the config delay; a cut applies at once |
| `disable_asset_inputs` | Protocol admin, a guardian or the pauser | At once. Re-enabling is delayed |
| `impair_asset(haircut_bps)` | Protocol admin, a guardian or the pauser | At once. The haircut can only rise (`HaircutDecrease`) |
| `remove_asset` | Protocol admin | Requires `units == escrow_units == in_transit == 0`; clears the bit and closes the accounts |
| `begin_rebalance(slot, units)` | Protocol admin | Decision 9, phase one |
| `complete_rebalance(slot, brs_in)` | Protocol admin | Decision 9, phase three |

About 14 existing instructions change: `request_deposit`, `cancel_deposit`, `fulfil_deposits`, `fulfil_redeems`, `refresh`, `skim`, `return_unsolicited`, `set_config` and `validate_config`, `propose_destination`, and the four readers of the cached value.

### 11. What is a loosening

Under ADR 0038 decision 7, a loosening waits `config_delay_secs` (48 h at L1) and the pauser, a guardian or the protocol admin may cancel it.

- **Loosenings:** raising `cap_units`, `max_share_bps` or `max_in_transit`; lowering `haircut_bps` or `min_settlement_bps`; widening `depeg_band_bps`, `max_staleness_secs` or `max_slippage_bps`; re-enabling inputs; re-approving a changed freeze authority. A new rebalance destination waits the destination delay.
- **At once:** `add_asset` (inert), `disable_asset_inputs`, `impair_asset`, cap cuts, `remove_asset`.
- `PendingParam` gains an `Asset{slot, …}` variant, appended. It fits the 66 bytes per param (spec §5.1).
- `max_slippage_bps` is on the loosening list by ADR 0027 decision 5; the program report's list omits it.

### 12. Unsolicited money and `skim`

- `skim` gains a per-asset target: the untracked amount is `asset_vault.amount − units`.
- `classify_unsolicited` and `book_unsolicited` stay settlement-only.
- `return_unsolicited` refuses any mint that is an enabled slot and every `asset_*` account (ADR 0041 decision 10). The check ships in the same upgrade as `add_asset`.

### 13. Invariants

- **M1.** Claim payments, redemptions and the fee take pay only from settlement accounts. `pay_claim` reads no other asset, price or floor.
- **M2.** `stable_assets = settlement + Σ tracked_units (normalised decimals) × value`. A frozen or impaired asset counts 0 and never makes the others revert.
- **M3.** Every gate receives every slot's state (their number equals the count).
- **M4.** The settlement floor holds after every rebalance and every redeem fill while another asset holds value. `pay_claim` may breach it.
- **M5.** A rebalance's NAV loss is at most `max_slippage` and at most `free_capital`; under coverage stress it may not lower stable assets. "NAV never decreases" holds only for issuer 1:1 legs.
- **M6.** Per asset, token balance ≥ tracked amount (generalises spec invariants 4 and 25).
- **M7.** After any inflow, an asset's value is ≤ `cap` and ≤ `max_share_bps`.
- **M8.** Risk-adding asset changes wait the config delay and can be vetoed; risk-reducing changes apply at once.
- **M9.** For risk-adding moves, the mint screen passes and the freeze authority is unchanged since listing.

M2 says an impaired asset counts 0; decision 5 counts it at its raised haircut, which is 0 only at a 100% haircut. The wording is to settle when the spec is written.

### 14. Candidate coins, and why each fails today

Facts are dated. **Re-read every mint on chain before acting**: most rows are from 2026-10-01 and issuer authorities have changed within weeks before (ADR 0027 A1). Mints are pinned by address, never by symbol; tokens reusing the BRZ, BRLA and BRL1 tickers exist.

| Coin | Read | Mint screen | Why it fails today |
|---|---|---|---|
| **BRZ, new mint** (Transfero; `BRZbFNQDcWLfcdHmAkqEVnLHCAWKTRf6eHyEaWdZp3JN`, Token-2022, 6 decimals, supply 433,345.01) | 2026-10-01; screen 2026-11-29 | **Fails** | Permanent delegate, freeze and close authority under one account; a transfer hook with a null program; `defaultAccountState` |
| **BRZ, legacy mint** (Transfero; `FtgGSFADXBtroxq8VCausXRr2of47QBf5AS1NtZCu4GD`, classic SPL, 4 decimals, supply 200,009,925.55) | 2026-10-01 | Passes | Effectively stranded: single-keypair mint authority, no clear redemption route, not tradable on Jupiter, 4 decimals against the settlement asset's 6 |
| **BRD** (BRD Digital; `GNzvFdZu…eBZj`, Token-2022 with metadata only, supply 757,354.12) | 2026-10-01 | Passes | One key holds mint and freeze; its licensing claims conflict; about US$4.7k of liquidity and no volume. Its reserves were attested at R$760,409 on 2026-08-19 |
| **BRLA** (Avenia) | 2026-10-01 | n/a | Not on Solana (EVM chains only). Not re-checked |
| **BRLV** (Crown) | 2026-10-01 | n/a | Not on Solana (Base). Not re-checked |
| **BRL1** | 2026-10-01 | n/a | Not on Solana (Polygon only). Not re-checked |
| **BBRL** | 2026-10-01 | n/a | Not on Solana (XRP Ledger). Not re-checked |

BRLP and fxBRL have no identified issuer and are excluded. Preferred candidates on public facts are BRLA and BRLV, once issued natively on Solana (ADR 0027 A11).

## Consequences

- **Positive.** Issuer risk on the reserve's value is spread without a venue, an adapter or an FX price. Each asset's worst case is a number set in advance: its cap, its share and its in-transit limit. Listing is inert; adding risk is slow and vetoable; removing it is instant. `pay_claim` is untouched.
- **Negative.** A redemption can wait for a rebalance when the settlement balance sits at the floor. Rebalancing is slow: the Squads time lock, then the issuer's settlement. More parameters per asset for the protocol admin to keep current. Without a price source, de-peg protection depends on people acting on an off-chain alert. A request at the head of the queue in one asset blocks the others.
- **The liquid and stable split is the main correctness risk.** Coverage uses the summed value; redemption and claim budgets use the settlement asset only. Any screen, preview or client helper that treats `stable_assets` as payable misleads.
- **Program** (rough, from the design pass): about 500 lines changed and 1,800 to 2,500 added, with tests about twice that. New events: `AssetAdded`, `AssetCapsSet`, `AssetInputsDisabled`, `AssetImpaired`, `AssetRemoved`, `RebalanceStarted`, `RebalanceCompleted`, `SettlementFloorBreached` (a warning; an error of the same name also exists). `DepositRequested`, `DepositFulfilled` and the cancel events gain `asset_slot` and `mint`; `StateRefreshed` gains `held_value`; `ReserveFrozenDetected` covers asset vaults. Whether those field additions meet the event rule of spec §14.4 is **not checked**. New errors, appended: `AssetNotEnabled`, `AssetInputsDisabled`, `AssetCapExceeded`, `AssetShareExceeded`, `SettlementFloorBreached`, `PriceOutOfBounds`, `StalePrice`, `AssetAccountsMismatch`, `AssetNotEmpty`, `HaircutDecrease`, `InTransitExceeded`, `InTransitExpired`, `FreezeAuthorityChanged`.
- **Compute and accounts** (estimates, **not measured**): `refresh` adds 2 accounts per slot, 3 with a price feed, and about 3,000 to 8,000 compute units per slot. `fulfil_deposits` adds 3 accounts per batch. Other gates stay flat because they read the cache.
- **Client, app and scripts.** `computeCoverage` takes holdings while `liquidBudget` stays settlement-only; `/capital` gets an asset picker; `/reserve` shows each asset's issuer, mint, units, valuation basis, haircut, status and share against its cap, and the floor against the actual balance; `/admin` exports the new proposals; `verify-proposal` and the governance watch learn the new instructions, a floor breach and per-asset balances. The app assumes 6 decimals in many places, and a non-6-decimal coin breaks figures silently. Rough size: about 3.7k to 5.7k lines beyond level 1.
- **Spec, when built.** §2 (guardian scope), §3 (`AssetState`, the per-asset vault, escrow and receiving accounts), §3.8 (the request carve), §5.1 (`add_asset`, `set_asset_caps`, `disable_asset_inputs`, `impair_asset`, `remove_asset`, the destination kind), §5.3b (`skim` per asset; `return_unsolicited`), §5.5 (deposits in any asset; fills), §5.7 (rebalance and in-transit), §5.8 (`refresh` with every slot), §6 (the rule for moving back under coverage stress), §7 (the de-peg guard), §8 (per-asset caps), §9 to §11 (events, errors, PC-27 pinning), §14 (layout). The design-pass list uses its working names (`whitelist_asset`, `disable_asset`) and also lists `SwapBudget` and `PegBand`, which this draft defers.
- **Docs and runbooks.** Capital-provider, reserve-framework, agency, transparency, architecture and technical-reference pages; the incident runbook (de-peg, impair), the governance watch (mint authorities of every listed asset), `verify-proposal`, the baseline's conformance rows per issuer, and the threat model (secondary issuers; de-peg; a frozen secondary vault; a fake-asset listing; a mint authority changing after listing; donations to per-asset vaults; decimal rounding).
- **Tests.** Property tests with capped threads: the valuation sum against a reference across assets and mixed decimals; the floor after random rebalance and fill sequences; haircut only rises; a frozen asset counts 0 without reverting the others; **the coverage gate never blocks `pay_claim` with several assets**, impaired or frozen ones included; the loss bound on every rebalance. The mint screen at listing and at use, with an authority change between the two.
- **Audit and timing.** Audited later as a delta on a new tag, after an internal audit. Estimate (**uncertain**): 4 to 5 months from the trigger with one engineer, so about May 2027 at the earliest if the trigger lands in January 2027.

## Alternatives considered

- **One reserve per stablecoin (ADR 0033).** No program change. Capital is split into pools that cannot cover each other's claims. Kept as the fallback if this ADR is never built.
- **Redemptions paid in the asset deposited.** It needs a per-asset claims escrow, a payout slot on `RedeemRequest`, per-asset liquid budgets and in-kind pricing at `max(p, 1)`: about 600 more lines (estimate). Rejected for now.
- **One queue per asset.** Removes head-of-queue blocking across assets, at the cost of new request seeds and a rule for ordering between queues. Rejected for the single FIFO.
- **Coverage from the settlement asset only.** Simpler, but capital held in other assets then backs no cover. Rejected in ADR 0041 (decided 2026-12-15).
- **A DEX spot price as the de-peg source.** A thin pool can be moved for one slot. Rejected (ADR 0027 A9).
- **A swap as the main rebalancing path.** The only pool is about US$18.5k deep. Rejected for issuer legs; a capped swap may follow.
- **An allocator key or a permissionless crank.** Rejected in ADR 0027 decision 4: the protocol admin moves assets.

## Open questions

Accepted on 2026-12-15 with every question below still open. Each is set before anything is built or enabled; until then no held slot can exist.

- [ ] **F3.** Which coin: BRD, legacy BRZ, or wait for BRLA or BRLV on Solana? Recommended: wait. None passes the screen and the issuer bar.
- [ ] **F4.** The issuer bar: the screen alone, or the screen plus the written terms of decision 1? Recommended: both.
- [ ] **F5.** The de-peg source and bound. Recommended: par, capped, with human-triggered impairment and an off-chain alert at roughly 50 to 100 bps.
- [ ] **F7.** Deposit and redemption assets. Recommended: any enabled, un-impaired asset in; redemptions, claims and the fee take in the settlement asset only.
- [ ] **F8.** Who rebalances, and how. Recommended: the protocol admin, through issuers in two phases; a capped swap later.
- [ ] **F9.** The first cap, share and floor values. Suggested: a share of 20 to 30% per asset and a floor of 70%. The founders' call.
- [ ] **F11.** Transparency: everything in *Consequences* public, with custody and signer detail kept to the due-diligence pack?
- [ ] The trigger: has a coin qualified, and have the issuers answered in writing whether they mint to and redeem from a Squads vault or a program-owned account, and how fast?
- [ ] Implementer: the receiving account (decision 9), the impaired-asset wording (M2), the event rule of §14.4, the working limit of 4 assets after a Mollusk benchmark, and whether a real second BRL stablecoin exists on devnet for the fork test (**uncertain**).

## References

- ADR 0041 — Multi-asset reserves by default (Accepted).
- ADR 0017, ADR 0018, ADR 0023, ADR 0024, ADR 0027 (decisions 2, 4, 5 and 8; A1, A2, A3, A4, A6, A7, A8, A9, A11), ADR 0028, ADR 0033, ADR 0034 decision 7, ADR 0038 decision 7.
- Research: [BRL currencies on Solana](../research/brl-currencies-on-solana.md) (2026-10-01), [Solana vault swap paths](../research/solana-vault-swap-paths.md) (2026-11-29), [Keep claims liquid, price TESOURO at source](../research/multi-asset-vaults-on-solana.md).
- The multi-asset design pass of 2026-12-15, read at `main` `387015f`. Working notes, not part of the repository.
- Spec §2, §3, §3.8, §5.1, §5.3b, §5.5, §5.7, §5.8, §6, §7, §8, §9 to §11, §14.
