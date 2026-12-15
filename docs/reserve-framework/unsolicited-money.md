# Unsolicited money

This page explains what the program does with money nobody booked, and how MUTAV adds its own money as a backstop. It is for auditors and for the people who operate the reserve.

Unsolicited money is any token that reaches a program account outside a booking path: BRS sent straight to a reserve account, BRS in the income inbox that is not on an issuer statement, other tokens, or extra SOL. The program never counts it toward NAV or coverage on arrival. It holds it apart until the protocol admin books it into the reserve or returns it.

> This page describes the program on `main`. Devnet still runs an older program. See [Status](../status.md).

Every instruction on this page is built ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)). Two rules frame the design:

- **No stuck money.** Every unsolicited balance has a way out.
- **Unsolicited money is the protocol admin's responsibility.** The operator never books or returns it.

## The `unsolicited` account

A dedicated token account for the settlement asset, a PDA at `["unsolicited", reserve_config]`, owned by the vault authority and created by `init_reserve`. It is separate from the income inbox.

- It is the only BRS account from which money can be returned. A return never leaves from the income inbox or from `reserve`, so issuer income can never be "returned".
- Its balance is untracked: it moves neither NAV nor `coverage_required`.

## Flow

```mermaid
flowchart TD
    A[BRS sent directly to reserve,<br/>pending_deposits or claims] -->|skim, anyone| U[(unsolicited)]
    B[BRS in the income inbox<br/>not on a statement] -->|classify_unsolicited, protocol admin| U
    C[MUTAV backstop BRS] --> U
    U -->|book_unsolicited, protocol admin<br/>kind UNSOLICITED or BACKSTOP| R[(reserve)]
    U -->|return_unsolicited, protocol admin<br/>source Unsolicited| S[MUTAV compliance account only]
    P[Surplus shares in<br/>pending_redemptions] -->|return_unsolicited,<br/>source PendingRedemptionsSurplus| S
    P -->|the same instruction,<br/>with no destination| X[Burned]
    F[Foreign classic SPL tokens<br/>or SOL above rent-exempt] -->|return_unsolicited, protocol admin<br/>source Foreign or Lamports| S
```

## Instructions

Checked against `main` at `c02bc72`.

| Instruction | Signer | What it does |
|---|---|---|
| `skim(account)` | Anyone | Moves the untracked surplus (`balance − tracked total`) of `reserve`, `pending_deposits` or `claims` into `unsolicited`. It books nothing and moves no tracked money. Refuses frozen accounts. Emits `UnsolicitedSkimmed` |
| `classify_unsolicited(amount)` | Protocol admin | Moves BRS from the income inbox into `unsolicited`. The runbook allows it only once the operator has swept every issuer statement of the period; the program cannot see statements and does not check this. Emits `UnsolicitedClassified` |
| `book_unsolicited(amount, ref_hash, kind)` | Protocol admin | Moves BRS from `unsolicited` into `reserve` as an inflow. `kind` is `UNSOLICITED` or `BACKSTOP`; any other kind is refused. `brs_balance` and NAV rise, counted in `inflow_nav`. No shares minted, no fee take, not counted in `fees_in_total`. Creates an `IncomeReceipt` of that kind at `["unasked", reserve_config, ref_hash]` and adds to `VaultState.unsolicited_total` or `backstop_total`. Emits `UnsolicitedBooked` |
| `return_unsolicited(source, amount, ref_hash)` | Protocol admin | Sends money to MUTAV's compliance account, the address in `ProtocolConfig.compliance_account`. There is no destination argument and no other destination. Refunds and screening happen off chain. `source` says what leaves and from where (table below). Emits `UnsolicitedReturned` |
| The same instruction, as a burn | Protocol admin | With source `PendingRedemptionsSurplus` and no destination account, it burns the surplus shares instead of sending them. Burning raises NAV per share for every holder. It needs a `refresh` in the same slot and never takes shares below the locked minimum. Counted in `burned_surplus_shares_total` |

| `source` | What leaves | From |
|---|---|---|
| `Unsolicited` | BRS | The `unsolicited` PDA |
| `PendingRedemptionsSurplus` | Shares | The surplus of `pending_redemptions` above the shares escrowed by open requests |
| `Foreign` | Tokens of a classic SPL Token mint that is not a reserve asset | A token account owned by the vault authority |
| `Lamports` | SOL above the rent-exempt minimum | This reserve's `ReserveConfig` or `VaultState`, or its vault authority |

**The compliance account** is set through `propose_destination` (kind `DEST_COMPLIANCE`), which waits 48 h (60 s on the `short-delays` test build) and can be vetoed. While none is set, returns are refused (`ComplianceAccountNotSet`). See [State machines](../architecture/state-machines.md#destination-change).

`skim` is permissionless. The governance watcher flags an untracked surplus in `reserve`, `pending_deposits` or `claims`, so that someone runs it ([Governance watch](../security/governance-watch.md)).

## Booking rules

- **No `UNSOLICITED` booking until someone holds shares beyond the locked minimum.** `init_reserve` mints 10 BRS of shares that can never be redeemed. A `book_unsolicited` of kind `UNSOLICITED` is refused, like guarantee fees and issuer income, until someone holds or can claim shares beyond that minimum (`NoSharesOutstanding`). A `BACKSTOP` booking is accepted, so MUTAV can pay the last claims of a wound-down reserve.
- **One receipt per booking.** Each booking creates an `IncomeReceipt` at `["unasked", reserve_config, ref_hash]`, so a reference counts once whatever its kind.
- **Raises NAV for every holder.** A booking mints no shares. Its amount counts in the NAV-move guard's `inflow_nav`, so it does not trip the guard.

## Return rules

| Return | Allowed | Never |
|---|---|---|
| Every source | Only to MUTAV's compliance account, which identifies and screens the claimant and refunds off chain. `ref_hash` commits to the original transfer and is checked when the proposal is verified ([Verify a proposal](../security/verify-proposal.md)) | To any other address; from the income inbox or `reserve` |
| `Foreign` | Classic SPL Token mints | Any Token-2022 mint; the settlement mint, the share mint or the mint of an asset slot. While any slot exists, no foreign token is returned ([Assets and income](assets-and-income.md#asset-slots)) |
| `Lamports` | SOL above the rent-exempt minimum | Taking an account below its rent-exempt minimum; another reserve's accounts or the `ProtocolConfig` |

## Runbook values

1. **Screen** the source of every unsolicited balance before any return or booking.
2. **Return** it through the compliance account if the sender is identified and asks within **30 days**.
3. **Book** it otherwise, with kind `UNSOLICITED`.
4. **Dust** below **R$10** is booked directly, without waiting.

The 30-day window and the R$10 threshold come from [ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md). They are runbook values. The program has no dust field. The steps are in [Incident response](../security/incident-response.md#unsolicited-money-and-backstops).

## Backstop contributions

MUTAV stands behind the reserve as *fiador*. When the reserve needs capital that new deposits cannot provide, for example when it is underwater and deposit fills are refused ([Coverage model](coverage-model.md#underwater)), MUTAV sends its own BRS to the `unsolicited` account. The protocol admin books it with `book_unsolicited`, kind `BACKSTOP`.

- No shares are minted. The booking raises NAV for every holder.
- The receipt kind keeps backstop money apart from unsolicited money and issuer income in the public record.
- There is no fee take, so MUTAV sends exactly the amount needed. It counts as a verified inflow for the NAV-move guard.
- Unlike every other inflow, it is accepted when only the locked minimum shares are left. `contribute_fees` is not a backstop path: it is refused with `NoSharesOutstanding` in a wound-down reserve.
- In the public record it is an `IncomeReceipt` of kind `BACKSTOP` and an `UnsolicitedBooked` event with that kind, never a `FEE` receipt.

`cancel_deposit` and `cancel_redeem` stay open throughout.

## What the app shows

- `/reserve/verify` lists the `unsolicited` account and, once set, the compliance account, with their addresses.
- `/admin`, under "Unsolicited money and backstops", shows the `unsolicited` balance, the income inbox balance and the untracked surplus of `reserve`, `pending_deposits` and `claims`, with a `skim` button for each.

## Pause and coverage

`skim`, `classify_unsolicited`, `book_unsolicited` and `return_unsolicited` are not stopped by pause and are never coverage-gated. `skim`, `classify_unsolicited` and `book_unsolicited` refuse a frozen source or destination account.

## Sources

- [Specification](../spec.md): [section 5.3b, unsolicited money and backstops](../spec.md#53b-unsolicited-money-and-backstops-adr-0024), section 1 (internal accounting), section 3.3.
- Handlers: [`instructions/admin/unsolicited.rs`](../../programs/mutav/src/instructions/admin/unsolicited.rs), [`instructions/public/skim.rs`](../../programs/mutav/src/instructions/public/skim.rs).
- Receipts and seeds: [`state/income.rs`](../../programs/mutav/src/state/income.rs), [`constants.rs`](../../programs/mutav/src/constants.rs).
- App views: [`app/components/admin/Money.tsx`](../../app/components/admin/Money.tsx), [`app/components/reserve/sections/Accounts.tsx`](../../app/components/reserve/sections/Accounts.tsx).
