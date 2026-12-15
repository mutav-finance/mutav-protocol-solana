# For capital providers

This is the entry page for wallets that hold, or may one day hold, shares of a MUTAV reserve. It says who can provide capital, what a share is, and which pages to read next.

**The pilot runs on MUTAV's own capital. It is not open to public investment. Capital can take part only through a regulated vehicle, offered to eligible investors.** Nothing in these pages is an offer of securities, or legal, tax or investment advice.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).
>
> The first mainnet phase of the pilot is planned without this program: until the audited program is deployed, its rules are enforced by MUTAV's app and the multisig members, not on chain. See [Status: path to mainnet](../status.md#path-to-mainnet).

The reserve is operational infrastructure. It backs the rental guarantees (fiança) that MUTAV gives through real-estate agencies. It is not a yield product. MUTAV sets no return target and makes no return projection.

## Read in this order

1. [Deposits and redemptions](deposits-and-redemptions.md): the two queues, fills, cancels, and exit rights.
2. [Share value](share-value.md): how NAV per share is computed, rounded and guarded.
3. [Risks](risks.md): what can lower the share value or delay an exit, and how the design bounds each risk.

Terms are defined in the [Glossary](../introduction/glossary.md). The whole system in one page is [How it works](../introduction/how-it-works.md).

## What a share is

A reserve share is a claim on a part of the reserve's net assets. The program mints shares when it fills a deposit and burns them when it fills a redemption. Every share has the same value: the NAV (net asset value) per share, which the program computes from its own records.

| A share's value goes up when | A share's value goes down when |
|---|---|
| Net guarantee fees enter the reserve | A claim is filed and its provision is booked |
| Issuer partnership income is swept into the reserve | A reserve token account is frozen (it counts as 0 BRS) |
| MUTAV recapitalises the reserve with a backstop (`book_unsolicited`, kind `BACKSTOP`) | |
| The protocol admin withdraws a filed claim (`withdraw_filing`) | |

Details are in [Share value](share-value.md) and [Risks](risks.md).

### What backs a share

**Only the settlement asset.** Every reserve has one settlement asset, fixed when the reserve is created: the asset it pays claims and redemptions in. For the pilot reserve that is BRS, a BRL stablecoin issued by Nora, and BRS is the only thing the reserve holds.

The program is designed so that a reserve can hold other assets in up to 8 **asset slots** ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)). The pilot reserve has none. One kind is built: a capped portion held in outside custody with a posted, attested value ([ADR 0043](../decisions/0043-external-holdings-slot.md)). It is inert. It counts nothing and takes nothing until the protocol admin sets its parameters, each through a delay that can be vetoed, and it needs an external audit first. A second BRL stablecoin held directly ([ADR 0042](../decisions/0042-brl-stablecoins-held-directly.md)) is accepted and not built. Each would change what a share is backed by. See [Assets and income](../reserve-framework/assets-and-income.md) and the [risks they would add](risks.md#other-assets).

## Who can provide capital

| Question | Answer for the pilot |
|---|---|
| Who may deposit? | Only wallets on the on-chain allowlist. Each deposit request carries a Merkle proof against the reserve's allowlist root (`investor_allowlist_root`). Identity checks (KYC) happen off chain, before a wallet is added. |
| Who is on the allowlist? | MUTAV's own capital wallet. Its address is recorded on chain in `ReserveConfig.mutav_capital_wallet`, so anyone can see MUTAV's position. |
| Is the reserve open to public investment? | No. |
| Does MUTAV's wallet get special treatment? | No. It uses the same queues, the same NAV and the same rules as any other holder. There is no instruction that lets MUTAV add or take capital outside the queues. |
| Can a holder leave after being removed from the allowlist? | Yes. Entry is allowlisted; exit is open to any wallet that already holds shares. See [Deposits and redemptions](deposits-and-redemptions.md#exit-rights). |
| What asset do I deposit and receive? | BRS (classic SPL Token, 6 decimals, 1 BRS = R$1). |

Outside capital is not part of the pilot. The protections that are not built, and that must exist before any outside capital, are listed in [Risks](risks.md#protections-that-must-exist-before-outside-capital).

## How MUTAV's money is kept apart

MUTAV touches the reserve in separate roles. The program keeps each flow on its own path, so a holder can see each one.

| Flow | Instruction | Destination | Mints shares? |
|---|---|---|---|
| Net guarantee fees | `contribute_fees` (operator) | `reserve` | Never |
| MUTAV's fee take | Same call, separate transfer | MUTAV's treasury account | Never; not part of the reserve |
| Issuer partnership income | `sweep_income` (operator) | `reserve` | Never |
| MUTAV as capital provider | `request_deposit` / `request_redeem` from the capital wallet | `pending_deposits`, then `reserve` | Yes, at NAV, like any holder |
| MUTAV backstop | MUTAV sends its own BRS to `unsolicited`; `book_unsolicited` (protocol admin), receipt kind `BACKSTOP`, no fee take | `unsolicited`, then `reserve` | Never |

Fees, income and backstop money raise the value of every share pro rata. MUTAV benefits from them only through the shares it bought, like every holder.

## Roles a capital provider deals with

| Role | What it does for capital |
|---|---|
| Capital provider (owner) | Requests deposits and redemptions; cancels; collects shares and BRS. Signs with its own wallet. |
| Protocol admin | A Squads multisig with a time lock. Fills the deposit and redemption queues in first-in, first-out order, inside price bounds it fixes when proposing; sets caps; can park a pending request so the queue moves on, for the owner to collect; clears a NAV halt; books unsolicited money and backstops. |
| Operator | Books guarantee fees and issuer income; files and pays claims. It cannot fill queues, mint shares or send reserve BRS anywhere but MUTAV's payments account. The most a misused operator key can pay out is bounded by the claim caps. |
| Pauser and guardians | Can pause, can revoke the operator, and can veto pending changes, such as a loosened limit or a new payments account. A pause stops new requests, fills and new guarantees. It never stops cancels, collection or claim payments. |
| Anyone | Runs the steps that need no judgment, such as `refresh` (recomputes NAV and records a NAV-move halt) and `advance_queue_head`. |

The full list of what each role may sign, with the delays and vetoes, is in [Governance and keys](../security/governance-and-keys.md).

## Pilot values a capital provider needs

Every pilot value, with its source and who can change it, is in [Parameters](../reserve-framework/parameters.md). Three matter most to a provider ([ADR 0028](../decisions/0028-pilot-parameters.md)):

- **Request size:** R$1,000 to R$100,000 per request. Below R$1,000 only an exit of the whole balance is accepted, if it is worth at least R$100.
- **Reserve ceiling (`max_tvl`):** R$1,000,000. A deposit fill that would take the reserve above it is refused. It is a ceiling, not a target and not the size of the reserve.
- **Coverage ratio:** 0.25. The reserve must hold at least a quarter of all remaining cover, and redemptions are paid only from what is above the requirement.

## Related sections

- [Documentation home](../README.md)
- [Coverage model](../reserve-framework/coverage-model.md)
- [Security](../security/README.md) and [Known limitations](../security/known-limitations.md)
- [Status](../status.md): which program runs where, and the path to mainnet
- [Decisions](../meta/decisions.md)

## Sources

- [Specification](../spec.md): [2.1 Separate MUTAV money flows](../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017), [5.5 Capital](../spec.md#55-investor-capital-async), [5.6 MUTAV capital](../spec.md#56-mutav-capital)
- [Pilot app spec](../../app/docs/spec.md) (the `/capital` route and the "not open to public investment" rule)
- Program: [`state/reserve.rs`](../../programs/mutav/src/state/reserve.rs), [`allowlist.rs`](../../programs/mutav/src/allowlist.rs), [`instructions/capital/`](../../programs/mutav/src/instructions/capital/)
