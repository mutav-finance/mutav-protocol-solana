# Assets and income

This page says which assets a reserve holds and how income reaches it. It is for capital providers, partners and auditors. It is the one home of the settlement asset, asset slots and the income paths.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

In short: every reserve has one **settlement asset**, the token that fees arrive in and claims are paid in. On the pilot it is BRS, a BRL token on Solana issued by Nora. The design leaves room for up to 8 more assets per reserve, called **asset slots**. One kind is built, the external slot, and it is inert until its parameters are set. The pilot reserve has no slot and holds BRS only. Money enters through four booking paths: guarantee fees, issuer income, capital deposits and bookings of unsolicited or backstop money by the protocol admin.

## The settlement asset

| Property | Value |
|---|---|
| Where it is set | `ReserveConfig.reserve_mint`, written by `init_reserve`. It never changes for the life of the reserve ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md) decision 2) |
| Pilot asset | BRS, issued by Nora. Valued at par: 1 BRS = R$1 |
| Decimals | 6. `init_reserve` refuses a mint with any other number of decimals (`InvalidMint`), so every cap keeps its meaning in R$ |
| Used for | Claim payments, redemptions, guarantee fees and MUTAV's fee take. `pay_claim` reads no other asset and no price |
| Mint and freeze authority | Held by the issuer, not by MUTAV. The issuer can freeze any BRS account. The authorities of the mainnet mint are to be confirmed with the issuer ([Open questions](../meta/open-questions.md)) |

**Mint guard.** `init_reserve` refuses a Token-2022 mint with any of these extensions: permanent delegate, transfer hook, a transfer fee or a transfer-fee authority, non-transferable, default-frozen accounts, scaled UI amount, interest-bearing or pausable ([`token_guard.rs`](../../programs/mutav/src/token_guard.rs)). Each would let the mint move, block or rescale reserve balances outside the program's accounting. A classic SPL Token mint passes.

**What one asset means.** With BRS alone the program reads no price feed. NAV moves only through fees, swept income, bookings, provisions and claim payments. The accepted cost is concentration on one issuer: a freeze, de-peg or redemption halt of BRS reaches the whole reserve ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md)). The reserve splits its money across separate token accounts, a frozen `reserve` account counts as 0 in the coverage check, and MUTAV pays claims from its own bank account while the reserve cannot ([Claims](../for-agencies/claims.md)).

Deployed mint addresses are in [`deployments/devnet.json`](../../deployments/devnet.json).

## Settlement floor

The settlement floor is the least settlement asset (liquid BRS, the token fees come in and claims go out in) a reserve keeps while an asset slot holds value. Everything else the reserve holds must fit above it ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md), [ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md) decision 5).

```text
settlement_floor = max( ceil((10_000 − max_held_bps) × (brs_balance + slot.value) / 10_000),
                        provisions + max_claim_per_period )
```

- **Stored as its complement.** `ReserveConfig.max_held_bps` is the share of total assets, at par, that may sit outside the settlement asset. 0, the starting value, means a floor of 100%. Raising it is a loosening and waits the config delay. No value is decided.
- **Where it applies.** While the external slot's booked value is above 0, each fill of `fulfil_redeems` must leave it, or the request waits; `move_to_custody` must leave it too (`SettlementFloorBreached`). Both are checked on the balance after the payment and on the slot's booked value, even when the slot counts for less ([ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md)). It is never enforced on `pay_claim`.
- **At or below the slot's cap.** `max_held_bps` stays at or below the external slot's `cap_bps`, so that no redemption fill pushes the slot over its cap. The deploy checks hold this rule, not the program.
- **Without a slot** nothing can leave BRS, so the floor has nothing to limit.
- **The second term**, `provisions + max_claim_per_period`, is confirmed as built (founder decision, 2026-12-15). The full rule is in [spec section 8](../spec.md#8-caps).

## Asset slots

Every reserve is one settlement asset plus up to 8 asset slots ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), accepted 2026-12-15). The rule is [spec section 3.9](../spec.md#39-asset-slots).

| Kind | What it is | Rules | Status |
|---|---|---|---|
| Held | A token account the reserve owns, holding another asset directly | [ADR 0042](../decisions/0042-brl-stablecoins-held-directly.md) | Accepted, not built |
| Adapter | A position reached through a pinned adapter program | [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) | Proposed, not built |
| External | Assets in custody outside the program, with a posted and attested value | [ADR 0043](../decisions/0043-external-holdings-slot.md) | Built, inert until its parameters are set |

What the current program contains:

- **Two fields.** `ReserveConfig.adapter_count` and `ReserveConfig.adapter_bitmap` hold the count and the bitmap of enabled slots. The field names are kept from an earlier design; they cover slots of any kind. Both are 0 until `add_external_slot` sets the count to 1 and bit 0 of the bitmap. `MAX_ADAPTERS = 8` is the width of the bitmap.
- **One external slot per reserve.** `add_external_slot` creates it with every bound 0. It then counts nothing and takes nothing. No instruction creates a held or an adapter slot, and none removes a slot.
- **The slot is valued at every gate that takes it.** `refresh`, `fulfil_deposits` and `fulfil_redeems` take the slot account first and refuse a missing or wrong one (`AssetSlotMismatch`). The other gates read the totals cached on `VaultState`, which count 0 once they are older than `max_value_age_secs`.
- **More than one slot fails closed.** `refresh` and both fills refuse a reserve whose `adapter_count` is above 1 (`FeatureNotSupported`). `return_unsolicited` returns no foreign token while the count or any bitmap bit is set.
- **Room reserved.** The seed prefixes `asset_vault`, `asset_escrow` and `adapter_state` are reserved for the kinds that are not built. `asset_state` is in use by the external slot ([spec section 14.2](../spec.md#142-padding-and-version)).

Another asset counts at par for NAV and at a haircut (a percentage cut for prudence) in the coverage gate (ADR 0041 decision 6).

### Held BRL stablecoins (ADR 0042)

- **What.** A second BRL stablecoin held in a token account the reserve owns. No adapter program and no price feed between two BRL assets.
- **Why.** It spreads issuer risk for NAV and coverage. Claims are still paid only in the settlement asset, so it does not keep claims paying through a BRS freeze.
- **Status.** Accepted on 2026-12-15 and not built. No coin passes the mint screen and the issuer bar. The coin, the de-peg bound and the caps are open: [ADR 0042, open questions](../decisions/0042-brl-stablecoins-held-directly.md#open-questions).

### External holdings (ADR 0043)

- **What.** Assets held in custody outside the program, with a value the protocol admin posts on chain and a third party attests. One capped slot per reserve.
- **Why.** It is a way to hold income-bearing assets before adapters exist. It is a bounded exception to the rule that NAV is computed from amounts the program moved ([ADR 0004](../decisions/0004-onchain-nav-internal-accounting.md)).
- **Moves.** The settlement asset leaves only to one pinned custody account, with `move_to_custody`, and comes back with `return_from_custody`. The amount moved is booked at once, so a move out leaves NAV where it was.
- **Value.** A lowering applies at once. A raise waits the config delay, can be vetoed and is limited per period. A post that is too old counts 0. The pauser or a guardian can mark the slot down at once.
- **Never liquid.** Claim payments and redemptions use the settlement asset only.
- **Status.** Accepted on 2026-12-15. Built, and inert until its parameters are set, each through its delay. It still needs an external audit before its cap leaves 0. What it adds to trust and the limits of the build are in [Known limitations](../security/known-limitations.md#the-external-holdings-slot). The cap, the haircut, the attester and the legal home of the assets are open: [ADR 0043, open questions](../decisions/0043-external-holdings-slot.md#open-questions).

### Adapters (ADR 0027)

[ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) is proposed and not built. It describes how a position behind an adapter program is valued, limited and moved. Tokenized Brazilian treasury bonds (TESOURO, from Etherfuse) are the first candidate, pending a BRS route in and out. ADR 0041 accepted the parts of ADR 0027 that apply to any slot kind and replaced its delay rule with the config delay of [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md); the rest stays proposed. The split is listed in [ADR 0041, section 11](../decisions/0041-multi-asset-reserves-by-default.md#11-what-changes-in-earlier-adrs). The program has no `whitelist_adapter`, `allocate` or `deallocate` instruction.

## Guarantee fees

The tenant pays the guarantee fee with the rent. The fee is set off chain: a band rate times the monthly rent, fixed at signing ([Fees](../for-agencies/fees.md)). Each agency pays MUTAV one bill a month. The operator books each paid invoice with `contribute_fees`.

```text
take = floor(amount × fee_take_bps / 10_000)   → MUTAV treasury account
net  = amount − take                           → reserve (NAV rises, no shares minted)
```

| Rule | Detail |
|---|---|
| Signer | The operator, who also signs the BRS transfer from its own token account |
| Once per invoice | An `IncomeReceipt` of kind `FEE` is created at `["fee", reserve_config, invoice_ref_hash]`. A second booking of the same invoice fails because the account exists |
| Take | `fee_take_bps` is one protocol-wide value on `ProtocolConfig`, at most 3,000 (30%, `MAX_FEE_TAKE_BPS`). The pilot value is in [Parameters](parameters.md). The take goes straight to the treasury account; the program holds no fee balance |
| Pause and coverage | Never paused, never coverage-gated |
| Locked minimum | Refused with `NoSharesOutstanding` until someone holds shares beyond the locked minimum. Fees wait with the operator until the first deposit is filled |
| Event | `FeesContributed` |

Fees never mint shares and never count as MUTAV capital. MUTAV benefits from them only through the shares it bought with its own capital, like every holder.

`contribute_fees` is not the backstop path. MUTAV recapitalizes a reserve by sending its own BRS to `unsolicited`; the protocol admin books it with `book_unsolicited`, kind `BACKSTOP`, with no take ([Unsolicited money](unsolicited-money.md#backstop-contributions)).

## Issuer income

The issuer of BRS shares part of its revenue with partners under a commercial agreement. MUTAV routes its share into the reserve ([ADR 0017](../decisions/0017-brs-income-intake.md)). BRS itself pays holders nothing. The rate is set off chain by the agreement, not by the program.

### The income inbox

`init_reserve` creates the vault authority's associated token account for the settlement asset: the **income inbox**. MUTAV gives this address to the issuer as its payee address.

- The inbox is not reserve money. Nothing in it counts toward NAV, stable assets or coverage until it is swept.
- It has two exits: `reserve`, through `sweep_income`, and the `unsolicited` account, through the protocol admin's `classify_unsolicited`, once every issuer statement for the period is swept.
- Income is never returned to a sender. Returns leave only from the `unsolicited` account.
- `reserve` is a PDA, not the associated token account, so a send to the vault authority's address lands in the inbox and never in the live reserve.

### `sweep_income`

Each month the operator sweeps the amount on the issuer's statement.

| Rule | Detail |
|---|---|
| Signer | The operator. The vault authority signs the transfer |
| Arguments | `income_ref_hash` commits to the statement; `period` is a `YYYYMM` month; `amount` is the statement's amount |
| Source | The inbox must be the vault authority's associated token account (`InvalidIncomeSource`). `amount` is at most the inbox balance (`IncomeExceedsInbox`) |
| Freeze | Refused if the inbox or `reserve` is frozen |
| Once per statement | An `IncomeReceipt` of kind `ISSUER_STATEMENT` is created at `["income", reserve_config, income_ref_hash]` |
| Check after the transfer | `reserve` rose and the inbox fell by exactly `amount` (`PostCpiCheckFailed`) |
| Take | None. The whole amount goes to `reserve`. The program has no income-take field ([ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md)) |
| Pause and coverage | Never paused, never coverage-gated, no mode check |
| Locked minimum | Refused with `NoSharesOutstanding` until someone holds shares beyond the locked minimum. The income waits in the inbox |
| Event | `IncomeSwept` |

Anything in the inbox that is not on a statement stays there, untracked, until the protocol admin classifies it as unsolicited.

Issuer income is shown as "issuer partnership revenue". It is a separate line from guarantee fees, never enters `fees_in_total`, and never counts in the coverage math. It depends on one agreement with one issuer, which can change its rate or end.

## Capital deposits

Allowlisted capital providers, including MUTAV's own capital wallet, deposit BRS through a first-in, first-out queue. The protocol admin fills requests at the on-chain NAV. The pilot reserve runs on MUTAV's own capital and is not open to public investment. See [Deposits and redemptions](../for-capital-providers/deposits-and-redemptions.md).

## Booking paths compared

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`.

| Inflow | Instruction | Signer | Mints shares | Record | Counts in `inflow_nav` |
|---|---|---|---|---|---|
| Guarantee fee (net) | `contribute_fees` | Operator | No | `IncomeReceipt` kind `FEE` (1) | Yes |
| Issuer income | `sweep_income` | Operator | No | `IncomeReceipt` kind `ISSUER_STATEMENT` (0) | Yes |
| Capital deposit | `fulfil_deposits` | Protocol admin | Yes, at NAV | `DepositRequest` | No (priced at NAV) |
| Unsolicited money | `book_unsolicited` | Protocol admin | No | `IncomeReceipt` kind `UNSOLICITED` (2) | Yes |
| MUTAV backstop | `book_unsolicited` | Protocol admin | No | `IncomeReceipt` kind `BACKSTOP` (3) | Yes |

**The locked minimum.** `init_reserve` mints 10 BRS of shares into an account that can never redeem them ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 1). Fees, issuer income and `UNSOLICITED` bookings are refused until someone holds or can claim shares beyond that minimum. A `BACKSTOP` booking is the exception: it is accepted even when only the locked minimum is left.

`inflow_nav` is the counter the NAV-move guard subtracts, so a verified inflow is not mistaken for a price shock ([Coverage model](coverage-model.md#inflows-and-the-share-value)). A reserve event carries `reserve` and `event_seq`; all but five also carry `ts`. Fields are in the [program reference](../technical-resources/program-reference.md).

## Sources

- [Specification](../spec.md): sections 2.1, 3.3, 3.9, 5.3, 5.3a and 8.
- Fees and income: [`contribute_fees.rs`](../../programs/mutav/src/instructions/operator/contribute_fees.rs), [`sweep_income.rs`](../../programs/mutav/src/instructions/operator/sweep_income.rs), [`state/income.rs`](../../programs/mutav/src/state/income.rs).
- Slots: [`state/reserve.rs`](../../programs/mutav/src/state/reserve.rs), [`instructions/capital/mod.rs`](../../programs/mutav/src/instructions/capital/mod.rs) (`split_adapter_accounts`).
- Mint guard: [`programs/mutav/src/token_guard.rs`](../../programs/mutav/src/token_guard.rs).
- Research: [Multi-asset vaults on Solana](../research/multi-asset-vaults-on-solana.md).
