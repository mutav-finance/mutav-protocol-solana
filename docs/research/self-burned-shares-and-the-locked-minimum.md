---
title: Self-burned shares and the locked minimum
---

> Moved from the founders' workspace on 2026-12-11; dated research, not a spec — decisions live in [docs/decisions/](../decisions/).

*Benchmark study for internal audit #5, finding F-P2-1. 2026-12-09. Code read at `feat/layout-pass` (worktree `feat+layout-pass`); ADR 0038 decision 1 read on `docs/adr-pre-audit-hardening`. Read-only: no code was changed.*

> **Since this research (2026-12-13):** option (a′) was adopted in [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) d1. `VaultState.unclaimed_shares` exists (spec §3), the three inflow guards read `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES` with `BACKSTOP` exempt, and spec invariant 5 now says `≤`. File and line references below are to the `feat/layout-pass` code read at the time and have moved (for example `LOCKED_MIN_SHARES` is now at `constants.rs:183`).

## Summary

- **The finding holds.** Any holder can burn shares with a plain SPL Token `Burn`. `shares_outstanding` does not drop. After every real holder redeems, the inflow guard (`shares_outstanding > LOCKED_MIN_SHARES`) still passes, and fees accrue to the locked shares and to shares that no longer exist.
- **The proposed fix has the wrong sign.** MUTAV mints shares *late*: `fulfil_deposits` adds them to `shares_outstanding`, but the tokens are minted only at `claim_shares`. So the mint's supply is normally *below* `shares_outstanding`, not above it. Spec invariant 5 says it: `share_mint.supply + Σ shares_out of fulfilled, unclaimed deposits = shares_outstanding`. The live count is "mint supply **plus** unclaimed shares", not "minus escrow". Shares in `pending_redemptions` are minted and belong to real redeemers, so they already count in the supply and must stay counted.
- **No running total of unclaimed shares exists.** `VaultState` has `claimable_assets_total` but nothing for shares. Without one, the program cannot tell a self-burn from an unclaimed fill.
- **Most benchmarks accept stranded burns.** Solend/Save, Kamino kVaults and Meteora's tracked-supply vaults keep an internal counter, as MUTAV does. A holder burn strands value there and nobody guards against it. The SPL stake pool and Sanctum reconcile to the mint, so a burn becomes a gift to the other holders. No benchmark refuses inflows based on who holds shares. They rely on dead or virtual shares, which MUTAV already has.
- **Recommendation: option (a), corrected.** Add an 8-byte `unclaimed_shares` counter now, before the layout freeze. Make the three inflow guards read `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES`. Leave pricing on `shares_outstanding`. Fix invariant 5 to say "≤", with the gap being holder burns. About half a day to a day of work. The audit surface is small: one read-only account on three instructions, two counter writes, one comparison.

## 1. What MUTAV does today

| Fact | Where |
|---|---|
| The share mint is a classic SPL Token mint. Its mint and freeze authority is `vault_authority`. | `instructions/admin/init.rs:197-200` |
| `init_reserve` mints `LOCKED_MIN_SHARES = 10^7` (10 shares) into `["locked_shares", reserve_config]`. That account is its own token authority, so it can never be moved or burned. | `init.rs:593-660`, `constants.rs:174` |
| `fulfil_deposits` sets `shares_out` and adds it to `shares_outstanding`. It mints nothing. | `capital/fulfil_deposits.rs` |
| `claim_shares` mints `shares_out` to the owner's associated token account later. "The shares already count in `shares_outstanding`." | `capital/claim_shares.rs:75-110` |
| `request_redeem` moves shares into `pending_redemptions`. `fulfil_redeems` burns them and lowers `shares_outstanding`. | `capital/request_redeem.rs`, `capital/fulfil_redeems.rs:245-297` |
| `return_unsolicited` can burn *surplus* shares sitting in `pending_redemptions` (shares sent there with no request), and lowers `shares_outstanding` with an `inflow_nav` credit. | `admin/unsolicited.rs:500-560` |
| `contribute_fees`, `sweep_income` and `book_unsolicited(UNSOLICITED)` refuse with `NoSharesOutstanding` while `shares_outstanding ≤ LOCKED_MIN_SHARES`. `BACKSTOP` is exempt. | `contribute_fees.rs:99`, `sweep_income.rs:105`, `unsolicited.rs:238` |
| Pricing reads `shares_outstanding` with virtual offset `V = 1`. | `math.rs:46-80`, `pricing.rs` |
| None of the three inflow instructions takes the share mint as an account today. | the three `Accounts` structs |

So there are three share numbers:

- `shares_outstanding`: the program's counter, used for pricing.
- `share_mint.supply`: the tokens that exist.
- Unclaimed fills: owed to depositors, not minted yet, and not tracked as a total.

A holder burn breaks invariant 5. Afterwards, `shares_outstanding − supply − unclaimed` is exactly the burned amount.

## 2. What a self-burn does in MUTAV

1. **It strands value; it is not a gift.** The price is `net_assets / (shares_outstanding + V)`. The burned shares stay in the denominator, so their slice of the reserve belongs to nobody. Other holders get exactly what they would get if the burner had simply never redeemed. The stranded BRS stays in `reserve`. It counts in `brs_balance` and keeps backing guarantees, so the protocol loses nothing. It just becomes permanent capital, like the locked shares.
2. **It keeps the inflow gate open.** This is F-P2-1. After the last real exit, fees and income are accepted and accrue to the locked shares plus the phantom shares.
3. **It does not move the published NAV.** Pricing uses the counter, so a burn cannot trip the NAV-move guard or halt fills. This is a property worth keeping.

How much it matters:

- **Equivalent cases already pass the gate.** A holder who lost their keys, or a dust holder who never redeems, keeps it open in the same way. With one dust unit outstanding, a fee goes `1/(10^7+1)` to the dust holder and the rest to the locked shares. The gate can only catch shares that *provably* no longer exist, and the fix only closes that provable case.
- **The coverage gate limits the scenario.** While guarantees are active, redemptions cannot take the reserve below required coverage. For every real holder to exit while fees still flow, the locked shares plus the phantom slice must cover the book on their own. That needs a large burn, which is a gift of the burner's own money.
- **The money at stake is MUTAV's own.** All three inflows are signed by the operator or the protocol admin. They are the only ones who send money into a stranded reserve, and they can see the state before they do.

The audit's Low rating is right. This is about keeping a stated rule true, not about a theft path.

## 3. Benchmarks

### 3.1 EVM vaults

On EVM the share token is the contract, so `totalSupply` is authoritative almost everywhere. None of these has a public `burn`. OpenZeppelin ERC20 v5 reverts a transfer to `address(0)` ([ERC20.sol L159-167](https://github.com/OpenZeppelin/openzeppelin-contracts/blob/cab19933c33c2ad1d4c7a84864a3601dddfd16f3/contracts/token/ERC20/ERC20.sol#L159-L167)). But anyone can send shares to a dead address. `totalSupply` does not drop, so the value is **stranded**, exactly as in MUTAV. None of these protocols guards against that.

| Protocol | Authoritative count | Holder self-burn | Empty-pool protection |
|---|---|---|---|
| OpenZeppelin ERC4626 v5 | `totalSupply()`; no separate counter | No public burn; `address(0)` reverts; dead address strands | Virtual shares and assets: `totalSupply() + 10**_decimalsOffset()`, `totalAssets() + 1` ([ERC4626.sol L25-45](https://github.com/OpenZeppelin/openzeppelin-contracts/blob/cab19933c33c2ad1d4c7a84864a3601dddfd16f3/contracts/token/ERC20/extensions/ERC4626.sol#L25-L45), [L238-245](https://github.com/OpenZeppelin/openzeppelin-contracts/blob/cab19933c33c2ad1d4c7a84864a3601dddfd16f3/contracts/token/ERC20/extensions/ERC4626.sol#L238-L245)) |
| Uniswap v2 | `UniswapV2ERC20.totalSupply` | `_transfer` has no zero-address check, so LP sent to `address(0)` is stranded ([ERC20 L57-61](https://github.com/Uniswap/v2-core/blob/6a9e7c97860676e0992f22a49665760444c1cdf5/contracts/UniswapV2ERC20.sol#L57-L61)) | `MINIMUM_LIQUIDITY = 1000` minted to `address(0)`: "permanently lock the first MINIMUM_LIQUIDITY tokens" ([Pair L15](https://github.com/Uniswap/v2-core/blob/6a9e7c97860676e0992f22a49665760444c1cdf5/contracts/UniswapV2Pair.sol#L15), [L120-121](https://github.com/Uniswap/v2-core/blob/6a9e7c97860676e0992f22a49665760444c1cdf5/contracts/UniswapV2Pair.sol#L120-L121)). The locked units sit inside `totalSupply`, like MUTAV's locked shares. |
| Yearn v3 `VaultV3.vy` | `total_supply` storage; public `totalSupply()` subtracts unlocked profit shares the vault holds itself | No public burn; `transfer` asserts the receiver is neither the vault nor `empty(address)` ([L416-456](https://github.com/yearn/yearn-vaults-v3/blob/f449264ff4f8bebe9a6bf72e43095304fdf101b8/contracts/VaultV3.vy#L416-L448)) | Internal `total_idle + total_debt`, so donations count only after `process_report`. No dead shares and no offset. Zero deposits are refused ([L1167-1190](https://github.com/yearn/yearn-vaults-v3/blob/f449264ff4f8bebe9a6bf72e43095304fdf101b8/contracts/VaultV3.vy#L1167-L1190)). |
| Morpho MetaMorpho v1 / v1.1 | OpenZeppelin ERC4626 `totalSupply()` | As OpenZeppelin | `DECIMALS_OFFSET = 18 − asset decimals` ([v1.0 L128](https://github.com/morpho-org/metamorpho/blob/4669ba372a395456b9a17c95256b8c0f1a9a4b2a/src/v1.0/MetaMorpho.sol#L128)). A dead deposit is recommended to curators ([docs](https://docs.morpho.org/curate/concepts/security-considerations/), [dead deposit](https://docs.morpho.org/curate/tutorials-v2/dead-deposit/)). The thresholds come from a search excerpt [unverified]. |
| Aave stkAAVE (StakedTokenV3) | `totalSupply()`, with a stored exchange rate | No public burn; `to != address(0)` | The stored rate ignores donations. `LOWER_BOUND = 10**decimals` on `returnFunds` and slashing ([L285-320](https://github.com/bgd-labs/aave-stk-gov-v3/blob/0c4cb0b71566cf91a62816e06199fdb3606608bc/src/contracts/StakedTokenV3.sol#L285-L320)) |
| Aave Umbrella StakeToken | ERC20 `totalSupply()` plus an internal `_totalAssets` | No public burn; `address(0)` reverts | Internal assets "protect for any type of donation attack" ([README L37](https://github.com/aave-dao/aave-umbrella/blob/c279bf145eb58e013fd24f97b10e4bf6058236a1/src/contracts/stakeToken/README.md?plain=1#L37)). `MIN_ASSETS_REMAINING = 1e6` caps slashing ([L351-353](https://github.com/aave-dao/aave-umbrella/blob/c279bf145eb58e013fd24f97b10e4bf6058236a1/src/contracts/stakeToken/extension/ERC4626StakeTokenUpgradeable.sol#L351-L353)). A `totalSupply ≥ 1e6` rule is listed in its [operating conditions](https://github.com/aave-dao/aave-umbrella/blob/c279bf145eb58e013fd24f97b10e4bf6058236a1/assets/operating_conditions.md?plain=1#L7-L11), but no code enforcing it was found [unverified]. |
| Euler v2 EVault | `totalShares` storage | No public burn; `E_BadSharesReceiver` on `address(0)` | `VIRTUAL_DEPOSIT_AMOUNT = 1e6` added to both shares and assets ([ConversionHelpers L12-24](https://github.com/euler-xyz/euler-vault-kit/blob/93a1de491531e54cbbcf0e5c8cacfe558f924867/src/EVault/shared/lib/ConversionHelpers.sol#L12-L24)). Donations wait for `skim()`. |

### 3.2 Solana programs

On Solana the share mint is owned by the token program, not by the protocol. **Any holder can always `Burn`.** Programs split into two groups: those that read the mint supply, where a burn becomes a gift to the other holders, and those that keep a counter, where a burn strands value.

| Protocol | Authoritative count | Holder self-burn | Empty-pool protection |
|---|---|---|---|
| SPL stake pool | Internal `pool_token_supply` for the math, **reset from the mint** by `UpdateStakePoolBalance`: `stake_pool.pool_token_supply = pool_mint.base.supply`. Deposits and withdrawals fail until the pool is updated for the epoch. ([processor.rs](https://github.com/solana-program/stake-pool/blob/main/program/src/processor.rs), around L2280; [state.rs](https://github.com/solana-program/stake-pool/blob/main/program/src/state.rs)) | Gift: the counter is stale until the next update, then the value goes to the remaining holders | Init requires mint supply 0 and mints the reserve's spare lamports to the manager fee account |
| Sanctum LSTs (stake pool fork) | Same reconcile line ([processor.rs, `sanctum-spl-pool-deploy`](https://github.com/igneous-labs/sanctum-spl-stake-pool/blob/sanctum-spl-pool-deploy/stake-pool/program/src/processor.rs)) | Gift | As the stake pool [details unverified] |
| Sanctum Infinity | Reads the mint on each call: `mint_supply(lp_token_mint)` ([add_liquidity.rs](https://github.com/igneous-labs/S/blob/master/programs/s-controller/src/processor/add_liquidity.rs)) | Gift | None: with supply 0 the depositor receives the whole pool's value ([calc.rs](https://github.com/igneous-labs/S/blob/master/libs/s-controller-lib/src/calc.rs)) |
| Solend / Save | Internal `collateral.mint_total_supply`, changed only on mint and burn; no reconcile found ([reserve.rs](https://github.com/solendprotocol/solana-program-library/blob/master/token-lending/program/src/state/reserve.rs)) | **Stranded**: the exchange rate does not change and the liquidity is never claimable | `InitReserve` refuses a zero first deposit ([processor.rs](https://github.com/solendprotocol/solana-program-library/blob/master/token-lending/program/src/processor.rs)) |
| Kamino kVaults | Internal `shares_issued`; a deposit asserts the counter grew by the minted amount ([vault_state.rs](https://github.com/Kamino-Finance/kvault/blob/master/programs/kvault/src/state/vault_state.rs), [handler_deposit.rs](https://github.com/Kamino-Finance/kvault/blob/master/programs/kvault/src/handlers/handler_deposit.rs)) | **Stranded** | Init deposits `INITIAL_DEPOSIT_AMOUNT = 1000` *without minting a token*: virtual dead shares inside the counter ([consts.rs](https://github.com/Kamino-Finance/kvault/blob/master/programs/kvault/src/utils/consts.rs), [handler_init_vault.rs](https://github.com/Kamino-Finance/kvault/blob/master/programs/kvault/src/handlers/handler_init_vault.rs)). A minimum deposit, and `VaultAUMZero` |
| Drift insurance fund | Internal `total_shares` / `user_shares`; stakes live in per-user `InsuranceFundStake` PDAs, with no token ([insurance_fund_stake.rs](https://github.com/drift-labs/protocol-v2/blob/master/programs/drift/src/state/insurance_fund_stake.rs)) | Not possible: no token | Rebase when the vault balance falls below `total_shares`. If `total_shares == 0` with funds in the vault, shares are set to the balance ([controller/insurance.rs](https://github.com/drift-labs/protocol-v2/blob/master/programs/drift/src/controller/insurance.rs)) |
| Jupiter Perps JLP | AUM / `jlpMint.supply` in the examples; the pool has no supply field ([community IDL examples](https://github.com/julianfssen/jupiter-perps-anchor-idl-parsing)) [program closed-source, unverified] | Gift [inferred] | [unverified] |
| marginfi | Internal `total_asset_shares` and a stored `asset_share_value` accumulator; no share token ([bank.rs](https://github.com/0dotxyz/marginfi-v2/blob/main/programs/marginfi/src/state/bank.rs)) | Not possible | A donation does not move share value |
| Meteora dynamic vault | Version 1: internal `total_lp_supply`, which must be `≥ lp_mint.supply`. Legacy vaults read the mint ([state.rs](https://github.com/MeteoraAg/vault-sdk/blob/main/programs/vault/src/state.rs)) | v1 **stranded** (the check tolerates supply below the counter); legacy gift | Profit drips in over 6 hours; init not public [unverified] |

The Meteora v1 check is the one closest to MUTAV's situation. It accepts `mint supply ≤ counter` and treats the gap as burned. That is the corrected form of invariant 5 proposed below.

### 3.3 Can a mint forbid holder burns?

| Mechanism | Blocks a holder burn? | Cost | Source |
|---|---|---|---|
| Classic SPL Token, account frozen | Yes: `Burn` fails with `AccountFrozen` | Also blocks transfers | [token processor.rs](https://github.com/solana-program/token/blob/main/program/src/processor.rs) |
| Token-2022 `DefaultAccountState = Frozen` | Yes, until the account is thawed | Every account starts frozen; the program must thaw around every move | [Token-2022 extensions](https://www.solana-program.com/docs/token-2022/extensions) |
| Token-2022 `NonTransferable` | **No**: it "allows the owner to burn and close the account" | n/a | same |
| Token-2022 `PermanentDelegate` | **No**: it adds a second burn authority | n/a | same; [token-2022 processor.rs](https://github.com/solana-program/token-2022/blob/main/program/src/processor.rs) `process_burn` |
| Token-2022 `TransferHook` | **No**: the hook does not fire on burn | n/a | same |
| Token-2022 `Pausable` | Yes, but it also stops mint and transfer | Unusable while live | same |
| Token-2022 `PermissionedBurn` (new) | Yes: a plain `Burn` fails while a burn authority is set; burns need its co-signature | Moves the share mint to Token-2022. Mainnet availability [unverified] | token-2022 `process_burn` |

## 4. Options for MUTAV

| Option | What it closes | Bytes / accounts | Build before freeze | Audit surface | Verdict |
|---|---|---|---|---|---|
| **(a) as proposed**: supply minus escrow | Nothing correctly. It undercounts unclaimed fills, so it refuses fees after a fill until someone claims. | 0 bytes; share mint on 3 instructions | Hours | Small | Reject as written |
| **(a′) supply + unclaimed counter** | Provable phantoms after a full exit. Makes invariant 5 checkable on-chain. | 8 of `VaultState`'s 404 reserved bytes; read-only `share_mint` on 3 instructions | ½–1 day | Small: 2 counter writes, 1 comparison, 3 address constraints. Pricing untouched. | **Recommended** |
| **(b) accept and document** | Nothing. A burn stays a stranding, as in Solend, Kamino and Meteora v1. | 0 | Spec text only | None | Acceptable, but the counter cannot be added later without backfilling existing unclaimed fills |
| **(c1) Token-2022 `PermissionedBurn` share mint** | Every holder burn | Share mint and every share CPI move to Token-2022 | Days | Large: new token program for shares, every capital instruction, the clients, and the locked-shares account | Reject: too wide for a Low |
| **(c2) frozen holder accounts** (the classic freeze authority already exists) | Every holder burn | Freeze after `claim_shares`, thaw/refreeze in redeem and cancel | 1–2 days | Medium. **Product change: shares stop being transferable** (custody moves, Ledger moves) | Reject unless non-transferable shares are wanted anyway |
| **(d) reconcile `shares_outstanding` in `refresh`** (stake-pool style) | Turns burns into gifts to the other holders | Needs (a′)'s counter, the share mint in `refresh`, and an `inflow_nav` credit like `return_unsolicited` (otherwise a large burn halts fills), plus a new burned-shares total for the reconciliation invariant | 1–2 days | Medium: changes the pricing denominator inside a permissionless instruction | Not now. (a′)'s counter keeps it open for later with no layout change |
| **(e) Kamino-style unminted locked shares** | Nothing new: MUTAV's locked shares already serve as dead shares | — | — | — | Already covered by ADR 0038 d1 |

## 5. Recommendation

**Adopt (a′) before the layout freeze.**

1. `VaultState.unclaimed_shares: u64`, carved from `_reserved` (404 → 396). `fulfil_deposits` adds each `shares_out`. `claim_shares` subtracts it. `claim_shares` already takes `state` as `mut`.
2. `contribute_fees`, `sweep_income` and `book_unsolicited` take `share_mint` read-only, with `address = reserve_config.share_mint`. The guard becomes `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES` (`NoSharesOutstanding`). `BACKSTOP` stays exempt.
3. Pricing, `inflow_nav` and the NAV guard keep using `shares_outstanding`. A burn still never moves NAV.
4. Spec: invariant 5 becomes `share_mint.supply + unclaimed_shares ≤ shares_outstanding`, with the difference equal to holder burns. §5.6 and §5.7 restate the guard. `known-limitations.md` notes that the gate cannot detect lost keys or dust holders who never redeem.
5. Tests: the self-burn repro is refused after the last exit. A reserve whose only holder has a filled but unclaimed deposit still accepts fees. A property test keeps `supply + unclaimed_shares + burned_by_holders == shares_outstanding` across random sequences that include `Burn` CPIs.

**Why this one.**

- It closes the only case the gate can prove.
- It follows the benchmarks' common pattern: a counter is fine as long as the mint is consulted where it matters. Meteora v1 checks counter ≥ supply, and the stake pool reconciles to the mint.
- It does not touch pricing.
- The 8 bytes are the only part that gets expensive after the freeze. Adding the counter later would need a backfill of every fulfilled, unclaimed deposit.

**Remaining gaps, accepted:**

- Shares donated into `pending_redemptions` count in the supply. The protocol admin can burn them with `return_unsolicited`.
- A dust holder or a lost key keeps the gate open, as it does in every benchmark.

**If the freeze budget is too tight:** take (b) and correct invariant 5's text. Adding the counter later is still possible, but it would need a protocol-admin backfill instruction.

## Unverified

- Jupiter JLP reads the mint supply: true in community examples only; the program is closed-source.
- Meteora vault init and deposit logic, and any dead LP: not public.
- Sanctum LST empty-pool details beyond the shared reconcile line.
- Umbrella's `totalSupply ≥ 1e6`: documented, but no enforcing code found.
- Morpho's dead-deposit thresholds: taken from a search excerpt.
- Token-2022 `PermissionedBurn`: present in source; mainnet deployment not checked.
- Line numbers point at default-branch tips (OpenZeppelin is pinned to v5.7.0) and may differ from deployed versions.
