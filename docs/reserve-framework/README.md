# Reserve framework

This section explains how the MUTAV reserve works: what it holds, how much it must hold, how money gets in and out, and how reserves and products are organised. It is for partners, capital providers and auditors who want the mechanics without reading the specification.

The reserve is the money that backs MUTAV's rental guarantees. MUTAV is an institutional *fiador*: it gives a paid personal guarantee of a lease (a *fiança*) through the real-estate agency that runs the lease. The `mutav` program on Solana holds the reserve, records every guarantee with its remaining cover, and pays claims from it.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The reserve is operational infrastructure. Its job is to keep the guarantees healthy and to pay claims on time. It is not a yield product, and nothing in this section is an investment offer. The rules are in the [specification](../spec.md). Undecided items are in [Open questions](../meta/open-questions.md).

## What the reserve does

| Job | How the program does it |
|---|---|
| Holds the money that backs every guarantee | A program-owned BRS token account (`reserve`), tracked by an internal balance (`brs_balance`). BRS is a BRL token on Solana |
| Knows how much it must hold | `coverage_required`, computed on chain from the remaining cover of every guarantee, the open claim provisions and a stress buffer set by the protocol admin ([Coverage model](coverage-model.md)) |
| Pays claims | `pay_claim` sends BRS to MUTAV's payments account. The coverage gate never refuses it ([Claims](../for-agencies/claims.md)) |
| Protects the backing | A coverage gate refuses new cover and redemption fills that would leave the guarantees under-backed |
| Takes in money only through booking paths | Guarantee fees, issuer income and capital deposits, plus bookings of unsolicited and backstop money by the protocol admin. Anything else stays untracked ([Assets and income](assets-and-income.md), [Unsolicited money](unsolicited-money.md)) |
| Stays recomputable by anyone | Every guarantee, provision, payment and capital movement is an account or an event. `refresh` is permissionless |

## Reserves and products

**Reserves are indexed.** The program can run several reserves side by side ([ADR 0033](../decisions/0033-segmented-reserves.md)). Each one is a `ReserveConfig` account addressed by its index, with its own settlement asset, share mint, token accounts, coverage, NAV, caps and operator. The pilot uses reserve 0.

**A reserve starts in a sandbox.** `init_reserve` creates it in a state that takes no new cover. The protocol admin opens it with `promote_reserve` once its roles, allowlist and limits are in place. The states are in [State machines](../architecture/state-machines.md#reserve).

**A product defines a guarantee type** ([ADR 0035](../decisions/0035-products-guarantee-types-on-chain.md)). It sets up to 4 legs of cover, the claim categories each leg accepts, the claims tail (how long after the lease's liability ends a claim can still be filed) and the timings of a cover adjustment. A product's rules never change after it is created: a change is a new version. A guarantee keeps the product id and version it was registered with, so later versions do not alter it. Each reserve lists the products it accepts (`product_mask`) and the tenant risk bands it takes (`risk_band_min`, `risk_band_max`).

**What is set where:**

| Set once for the whole protocol (`ProtocolConfig`) | Set per reserve (`ReserveConfig`, `VaultState`) |
|---|---|
| The protocol admin, the pauser and the guardians | The operator |
| The pause | The settlement asset and the share mint |
| MUTAV's take from each guarantee fee | The coverage ratio and every cap |
| The floor of every reserve's coverage ratio | The payments and treasury accounts |
| The ceiling of every reserve's cover-adjustment cap | The allowlist of capital providers |
| The delay of a loosening configuration change | The accepted products and risk bands |
| The rent collector and the compliance account | Balances, queues, agency books, guarantees and claim filings |
| Products | The record-closing delays and the deposit stop |

Each agency has one `AgencyBook` per reserve. It holds the agency's totals and an optional exposure limit that gates new cover.

Accounts and sizes are in [Accounts](../architecture/accounts.md). Values are in [Parameters](parameters.md).

## Principles

1. **Claims are never blocked by the coverage gate.** The gate protects the reserve from capital leaving. It never stops a claim payment.
2. **Capital leaves only from surplus.** Redemptions and new cover must fit in the free capital above `coverage_required`.
3. **Internal accounting.** The program counts the amounts it moved itself, not raw token balances. A direct transfer into a reserve account does not change the share value.
4. **Losses are recognised early.** A filed claim becomes a provision at once and lowers the share value before it is paid.
5. **Separate money flows.** Guarantee fees, MUTAV's operating take, MUTAV's own capital and issuer income each have their own instruction and their own account. They never mix.
6. **The operator and the protocol admin are separate.** The operator runs the guarantee and claim cycle. The protocol admin sets the ceilings. What a compromised operator key can take is bounded by the claim caps ([Roles and trust](../architecture/roles-and-trust.md)).
7. **No stuck money.** Every token that reaches a program account has a defined way out: booked into the reserve, paid to its owner, or sent to MUTAV's compliance account, which refunds the sender.

## Money map

```mermaid
flowchart LR
    subgraph In["Inflows"]
        F[Guarantee fees<br/>operator: contribute_fees]
        I[Issuer income<br/>issuer pays the income inbox]
        D[Capital deposits<br/>allowlisted wallets]
        U[Unsolicited transfers]
    end

    subgraph Program["Token accounts owned by the vault authority PDA"]
        R[(reserve<br/>tracked BRS)]
        INB[(income inbox<br/>untracked)]
        PD[(pending_deposits)]
        PR[(pending_redemptions<br/>shares)]
        CL[(claims<br/>owed to holders)]
        UN[(unsolicited<br/>untracked)]
    end

    T[(MUTAV treasury)]
    P[(MUTAV payments account)]
    H[Capital provider]
    A[Agency, by Pix]

    F -- net --> R
    F -- take --> T
    I --> INB
    INB -- sweep_income --> R
    INB -- classify_unsolicited --> UN
    D --> PD
    PD -- fulfil_deposits --> R
    R -- fulfil_redeems --> CL
    CL -- claim_assets --> H
    U -.-> UN
    R -- skim surplus --> UN
    UN -- book_unsolicited --> R
    UN -- return_unsolicited --> S[MUTAV compliance account]
    R -- pay_claim --> P
    P -- MUTAV pays off chain --> A
```

The dotted arrow is a transfer outside the booking paths. Unsolicited money stays untracked and outside NAV until the protocol admin books it. A MUTAV backstop is sent to `unsolicited` and booked with `book_unsolicited`, kind `BACKSTOP`. Every path, with its signer and bound, is in [Money flows](../architecture/money-flows.md).

## Accounts that hold money

Every reserve token account is owned by the vault authority, a PDA with no data. No person holds it. Splitting the money across accounts means one issuer freeze does not trap every balance.

| Account | Holds | Counts toward NAV and coverage |
|---|---|---|
| `reserve` | The liquid reserve in BRS | Yes, through the tracked `brs_balance` |
| `pending_deposits` | BRS escrowed by deposit requests | No, until a fill moves it to `reserve` |
| `pending_redemptions` | Shares escrowed by redemption requests | No (shares, not BRS) |
| `claims` | BRS owed to holders on filled redemptions | No |
| Income inbox | Issuer income waiting to be swept | No, until `sweep_income` books a statement |
| `unsolicited` | Money that arrived outside a booking path | No, until the protocol admin books it |
| `locked_shares` | The locked minimum: 10 BRS of shares minted at `init_reserve` that can never be moved or redeemed | The shares count in `shares_outstanding`. The 10 BRS that paid for them sit in `reserve` |

All of them are created by `init_reserve`. Seeds are in [Accounts](../architecture/accounts.md).

## Who acts on the reserve

The operator runs guarantees, fees, income and claims. The protocol admin sets limits, fills the capital queues, approves large claim payments and handles unsolicited money. The pauser and the guardians can pause, revoke the operator and veto. Anyone can run the permissionless instructions such as `refresh`. The full map of roles, delays and vetoes is in [Governance and keys](../security/governance-and-keys.md).

## Pages in this section

1. [Coverage model](coverage-model.md): how much the reserve must hold, the coverage gate, under-coverage and the underwater reserve.
2. [Assets and income](assets-and-income.md): the settlement asset, asset slots, guarantee fees and issuer income.
3. [Unsolicited money](unsolicited-money.md): how money that arrives outside a booking path is held, returned or booked.
4. [Parameters](parameters.md): the pilot parameter values, what each means and who sets it.

The claim flow is in [Claims](../for-agencies/claims.md). Lifecycles are in [State machines](../architecture/state-machines.md).

## Related sections

- [Documentation home](../README.md)
- [For rental agencies](../for-agencies/README.md)
- [For capital providers](../for-capital-providers/README.md)
- [Architecture](../architecture/README.md)
- [Program reference](../technical-resources/program-reference.md)

## Sources

- [Specification](../spec.md): sections 1, 2.1, 3.1, 3.3 and 3.15.
- Seeds and the locked minimum: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs).
- Reserve creation and promotion: [`programs/mutav/src/instructions/admin/init.rs`](../../programs/mutav/src/instructions/admin/init.rs).
- Config accounts: [`state/protocol.rs`](../../programs/mutav/src/state/protocol.rs), [`state/reserve.rs`](../../programs/mutav/src/state/reserve.rs).
