# Risks

Reserve shares absorb claim payments and receive net guarantee fees and issuer income. Their value can fall as well as rise. This page lists what can lower the share value or delay an exit, and how the design bounds each risk. It is for capital providers, partners and anyone assessing the reserve.

During the pilot the reserve is not open to public investment. Capital can take part only through a regulated vehicle, offered to eligible investors.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The program is new, upgradeable and unaudited. It has had internal reviews only, five internal security audits among them. An independent audit comes before the program reaches mainnet ([Reviews and audits](../security/reviews-and-audits.md), [Status](../status.md#path-to-mainnet)). Nothing here is legal, tax or investment advice, an offer of securities, or a promise of any return.

## Summary

| Risk | What it does to a holder | How the design bounds it |
|---|---|---|
| Claims | Lowers NAV (net asset value per share) when a claim is filed | A cover cap per guarantee; the coverage gate on new guarantees and exits; limits on what the operator key can pay with no approval |
| BRS issuer freeze | Frozen balances count as 0; fills stop | Five separate token accounts; fail-closed accounting; bank-first claim payments |
| BRS de-peg or redemption halt | The BRL value of the reserve falls; the program cannot see it | A BRS-only reserve, disclosed; issuer trust disclosed; one asset to watch |
| Issuer income changes or ends | Less inflow to the reserve | Shown as a separate line; never counted in coverage |
| Reserve below target or underwater | Exits stop below target; deposit and redemption fills stop when NAV per share is below the smallest unit | Stress buffer; MUTAV recapitalises without minting shares |
| Exit delays | BRS returned later than requested | First-in, first-out queues; cancel and collection always open; exit of the balance below the minimum. The protocol admin can park a stuck request so the queue moves; the owner then collects it ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)) |
| Operator key misuse | Value leaves through claim payments | Loss bounded by the claim caps, paid only to MUTAV's payments account; a false filing is withdrawn by the protocol admin |
| Protocol admin or upgrade error | Rules or parameters change | Two multisigs with time locks; a further delay with vetoes on any change that loosens a limit; parameter bounds in the program |
| One pause for every reserve | An emergency in one reserve stops capital flows in all | Deposits can be stopped on one reserve alone; a pause never stops claims, cancels or collection |
| Closed records | The account of an old guarantee or claim no longer exists | The full record is in events, and a running hash lets a reader prove the event history is complete |
| Test build on devnet | The program delays are 60 seconds on that build | The build is for localnet and devnet only |
| Unsolicited money | None on NAV until booked | Untracked; `skim` moves it aside, then the protocol admin books it or returns it through MUTAV's compliance account |
| Other reserve assets | None: the pilot reserve holds BRS only | One slot for external holdings is built and inert; other designs are not built; see [Other assets](#other-assets) |

## Claims

Claims are the reserve's purpose, so they are the main source of loss for holders.

- **Losses are booked early.** `file_claim` books a provision at once, and NAV falls by that amount. Nobody enters or leaves at a NAV that misses a filed claim.
- **Each claim is one event.** A default claim is one month's rent; an exit claim is one payment at the end of the occupation. The sum on a guarantee can never exceed its cover.
- **Cover is capped per guarantee.** The pilot cap is R$120,000 per lease ([ADR 0028](../decisions/0028-pilot-parameters.md)).
- **A cover can rise once a year.** The yearly rent adjustment can raise a guarantee's cover (`adjust_cover`, [ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)): only upward, within a cap the protocol admin sets, through the coverage gate, and after a delay in which the pauser or a guardian can veto it. A higher cover raises what the reserve must hold. The feature is off while the reserve's `max_cover_adjust_bps` is 0, the value a reserve is created with.
- **The operator key is limited; valid claims are not.** With no approval, the operator can pay at most the per-call cap on one claim and the automatic-claim budget over any 31 days (R$15,000 and R$20,000 in the pilot). A payment above the per-call cap needs the protocol admin's `approve_claim` for the exact amount. An approved payment is not refused by the 31-day budget: if it would not fit, it waits the config delay from its approval, and the pauser or a guardian can veto the approval during the wait ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). These caps bound what a misused key can take. They do not bound what the reserve can pay for valid claims: that is bounded by the cover.
- **New and raised cover needs a second approval.** A claim filed within 60 days of a guarantee's registration, or of a cover adjustment, is paid only with the protocol admin's approval, whatever its amount.
- **Exact payment.** `pay_claim` pays exactly the filed provision, so a payment never releases more than it pays.
- **Corrections.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. A withdrawal releases the provision, and NAV goes back up.

The whole claim flow is in [Claims](../for-agencies/claims.md).

### The coverage gate

```text
coverage_required = max( ceil(c × remaining_cover_total / 10_000),
                         provisions + min(stress_buffer, unprovisioned_cover) )
```

- `c` is 0.25 (2,500 basis points) in the pilot ([ADR 0028](../decisions/0028-pilot-parameters.md)); the program floor is 0.10 and the maximum 1.0. The reserve holds a share of total cover, not all of it.
- The stress buffer (R$19,000 in the pilot) covers the claims that could be filed next. The protocol admin sizes it from the book and changes it with `set_reserve_config`, never above `max_tvl`. Raising it applies at once. Lowering it, like lowering `c`, is a loosening: it waits the config delay and can be vetoed.
- Filed claims are always held in full.

New guarantees, cover increases and redemption fills must fit in the free capital above `coverage_required`. Claim payments are never stopped by this gate: the gate protects the reserve from capital leaving, not from the claims it exists to pay. Below target, new guarantees and redemptions stop until capital comes in or guarantees run off. See [Coverage model](../reserve-framework/coverage-model.md).

### When claims exceed the reserve

Claim payments continue below target and can draw liquid BRS down. Landlords are owed by MUTAV as fiador, not by the reserve alone, so MUTAV's own balance sheet carries what the reserve cannot. For holders:

- if NAV per share falls below the smallest published unit (the reserve is underwater), deposit and redemption fills are refused (`ReserveUnderwater`), so new money never pays for old losses and no exit is paid 0; cancels stay open;
- MUTAV recapitalises with its own BRS. MUTAV sends it to `unsolicited`, and the protocol admin books it with `book_unsolicited` as kind `BACKSTOP`. There is no fee take. No shares are minted, so it raises NAV for every holder. A backstop booking is accepted even when only the reserve's locked minimum shares exist.

On public pages this state reads "reserve below target; MUTAV backstop active". The backstop amount is not set and is not on chain (see [Open questions](../meta/open-questions.md#open-questions)).

## The BRS issuer

The pilot reserve holds BRS only. Every real in it depends on one issuer, Nora.

### Freeze

The BRS freeze authority can freeze any BRS token account, the reserve's included. That authority is a single issuer key ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md)).

| Design response | Effect |
|---|---|
| Five separate token accounts (`reserve`, `pending_deposits`, `pending_redemptions`, `claims`, `unsolicited`) | One freeze does not trap every balance. |
| A frozen `reserve` counts as 0 BRS | `refresh`, `register_guarantee` and `clear_fulfil_halt` read it as empty and fail closed. `refresh` emits `ReserveFrozenDetected`. |
| Fills and new guarantees refuse with `ReserveFrozen` | No capital moves at a value that cannot be paid. |
| Bank-first claim payments | A freeze also blocks `pay_claim`. MUTAV then pays the agency by Pix from its own bank and the reserve reimburses MUTAV when the freeze ends. |

MUTAV's stated mitigation is to ask Nora to move the BRS freeze authority and its program upgrade authority to a multisig ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md)). Mainnet freeze rules are still to be confirmed with the issuer ([Open questions](../meta/open-questions.md#open-questions)).

### De-peg and redemption

The program values BRS at par: 1 BRS = R$1. It reads no market price. If BRS lost its peg, or BRS could not be redeemed for BRL, the BRL value of the reserve would fall and NAV would not show it. Redemption of BRS into BRL runs off chain through the issuer.

This trust in the issuer is disclosed rather than hidden.

### Other assets

A share is backed by BRS only. The program reserves room for a reserve to hold other assets in up to 8 asset slots ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)), and **the pilot reserve has no slot**. Three designs exist. One is built, the external slot, and it is inert until its parameters are set. Each would add risk a holder should know about before it is ever switched on.

| Design | Status | What it would add for a holder |
|---|---|---|
| A second BRL stablecoin held directly ([ADR 0042](../decisions/0042-brl-stablecoins-held-directly.md)) | Accepted 2026-12-15, not built. The ADR finds no coin that qualifies | A second issuer's freeze and de-peg risk. It would spread issuer risk for NAV and coverage. It would not keep claims paying through a BRS freeze, because claims are paid only in the settlement asset |
| A capped portion held outside the program ([ADR 0043](../decisions/0043-external-holdings-slot.md)) | Accepted and built 2026-12-15, inert. Its cap and other parameters are not set. Setting them waits a delay with a veto, and the slot needs an external audit before its cap leaves 0 | **Custody risk:** the assets would sit in a custody multisig, and its signers could move them with no program check. **Valuation risk:** the value would be a number posted by the protocol admin and attested by a third party on a fixed cadence, not read by the program. A wrong post would overstate NAV and coverage. Between attestations, holders would enter and leave at a NAV that includes a number nobody outside can check that day |
| Assets behind adapter programs ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)) | Proposed, amended by ADR 0041. Not built | The risk of each asset, its venue and its price source |

ADR 0043 states plainly that it is a bounded exception to the rule that NAV is computed only from amounts the program moved. Its bounds are a cap as a share of assets, raises that are delayed, rate-limited and open to veto, a posted value that expires, a haircut in the coverage gate, and no role in paying claims or redemptions. What it adds to trust, and the limits of the build, are in [Known limitations](../security/known-limitations.md#the-external-holdings-slot). See also [Assets and income](../reserve-framework/assets-and-income.md).

### Issuer income

The income from the issuer partnership is set by a commercial agreement, off chain. It can change or end. It is shown apart from guarantee fees and never counts in the coverage math, so losing it changes inflows, not the gate.

## Exit delays

An exit is a queued request, filled only from surplus. Holders should expect waits when:

- free capital or liquid BRS is short of the head request (requests are filled whole, so a large head can stall the queue);
- the reserve is below target, frozen or halted by the NAV-move guard, or the protocol is paused;
- the protocol admin's multisig has not yet filled the queue.

What stays open in every case: `cancel_deposit` and `cancel_redeem` (the owner collects; the protocol admin can only park a pending request), `claim_shares` and `claim_assets`. A holder removed from the allowlist can still request an exit, and an exit of the whole balance is allowed below `min_request` if it is worth at least `min_request / 10` (R$100 in the pilot); a smaller balance waits, transferable and valued in NAV. See [Deposits and redemptions](deposits-and-redemptions.md#exit-rights).

Nothing in the program forces a fill. The exit fallback, which would let anyone fill a head request after a maximum wait, is not built.

## Operational risks

### The operator key

The operator registers guarantees, books fees and income, and files and pays claims. The operator and the protocol admin are separate keys and may be separate companies.

- **Bounded loss.** The most a misused operator key can move out of the reserve is bounded by the claim caps, paid only to MUTAV's payments account. It cannot fill queues, mint shares, change caps or send BRS anywhere else.
- **What can be undone.** A false registration is closed as `VOID` while nothing was paid on it. A false filing is withdrawn by the protocol admin with `withdraw_filing`. A wrong close is final, and a claim payment cannot be reversed on chain.
- **Recovery.** The pauser, a guardian or the protocol admin revokes the operator with `revoke_operator`, and pauses if needed. The protocol admin proposes a new operator, which can accept only after the config delay and within 72 hours of that; the protocol admin or a guardian can cancel the proposal meanwhile ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)). Until a new operator accepts, the reserve registers no guarantees and files and pays no claims on chain. The runbook is in [Incident response](../security/incident-response.md).
- **One emergency key can stop on-chain payments.** The pauser or any guardian can revoke the operator, so one stolen or mistaken key stops claim payments from the reserve until a new operator accepts, at least the config delay, and can do it again until it is removed. It moves no money. MUTAV pays agencies from its own bank account meanwhile ([Known limitations](../security/known-limitations.md)).
- **Fill prices.** Every fill carries the `nav_bounds` the protocol admin's proposal fixed, so a NAV change between proposal and execution cannot reach a holder's fill.

### Protocol admin and upgrades

| Control | Rule |
|---|---|
| Protocol admin | A Squads v4 multisig. Its members, threshold and time lock are readable on chain. The devnet threshold, 2-of-2, is recorded in [Status](../status.md#what-runs-where). |
| Upgrade authority | A second Squads multisig with a longer time lock. |
| Time locks | Squads settings. [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md) sets 24 hours (protocol admin) and 7 days (upgrade) for the real pilot, with floors of 300 s and 3,600 s for devnet. Every protocol-admin action waits for the time lock, its own `pause` included. The pauser and guardians pause and revoke the operator without delay. |
| Config delay | On top of the time lock, a change that loosens a limit waits a delay in the program (`config_delay_secs`: default 48 hours, never below 24 hours) and is then applied by anyone. A tightening applies at once. |
| Destination delay | A new payments, treasury, rent-collector, compliance or external custody account takes effect only 48 hours after it is proposed. |
| Vetoes | The pauser or a guardian can cancel a pending config change, a pending destination, a pending protocol-admin handover, a claim approval and a cover adjustment, with no time lock. |
| Role changes | Two-step: the new key must accept. A new protocol admin can accept only 24 hours after it is proposed. A new operator can accept only after the config delay. A pending key expires 72 hours after it can be accepted. |
| Parameter bounds | The program refuses out-of-range values, for example `c` below 0.10 or above 1.0, a fee take above 30%, a 31-day claim budget below the per-call cap, or a stress buffer above `max_tvl`. |
| Pause | The pauser, a guardian or the protocol admin can pause. Only the protocol admin unpauses. A pause never blocks claims, cancels or collection of shares and BRS. |
| Layout | Account layouts, events and errors become append-only at the freeze tag the specification names ([Status](../status.md#what-runs-where)). |

The full authority map is in [Governance and keys](../security/governance-and-keys.md).

An upgrade can change any rule on these pages, including those that protect holders. The time lock gives notice, not a guarantee.

### One pause for every reserve

The pause is one flag for the whole protocol. An emergency in one reserve therefore stops new capital requests, queue fills, new guarantees and cover increases in every reserve. Exits that are already filled can still be collected, and requests can still be cancelled. Deposits can be stopped on one reserve alone, but there is no pause for a single reserve.

### Closed records

After a guarantee is closed and the reserve's close delay has passed, anyone can close its accounts. A holder who wants the history of old claims then reads it from events, not from accounts. The program emits the full record when it closes one, and keeps a running hash of every event of the reserve, so a reader can prove the history it holds is complete. That check needs an indexer that kept the events. Record close is off when a reserve is created. See [Transparency](../introduction/transparency.md#events-and-closed-records).

### The test build on devnet

The `short-delays` build is for localnet and devnet tests only. It sets the config delay, the destination delay and the protocol-admin handover delay to 60 seconds. On a deployment of that build, the delays and veto windows described on this page are too short to protect anything. What devnet runs is on the [Status](../status.md#what-runs-where) page.

### Smart-contract risk

Bugs could lock or misdirect money. The design limits the damage with caps, a separate pauser, internal accounting, checked math and invariant tests. The program has had internal reviews only; an independent audit comes before it reaches mainnet ([Reviews and audits](../security/reviews-and-audits.md)). Open findings are listed in [Known issues](../security/audit-package/known-issues.md).

## What is not built

The one list of deferred and not-built features is [Known limitations](../security/known-limitations.md#deferred-features). The items that matter to a holder:

| Item | State |
|---|---|
| Partial fills at the queue head | Not built. Requests are filled whole |
| Exit fallback (anyone fills the head after a maximum wait) | Not built. Its parameter is 0, which means off |
| Claim-notice gate (holds fills while a known missed rent is not yet filed) | Not built. MUTAV's runbook is to file the claim before any fill |
| Claim amendment, re-filing and guarantee reinstatement | Deferred, with none planned. Corrections go through `withdraw_filing` |
| Share transfer restriction | Not built. Reserve shares are classic SPL tokens and transfer freely |
| Take on issuer income | None. The program has no field for one |
| Backstop amount | Not set and not on chain |
| Other reserve assets | None on the pilot reserve. The external slot is built and inert. See [Other assets](#other-assets) |

## Protections that must exist before outside capital

During the pilot the reserve is not open to public investment. Before any outside capital provider joins:

1. the claim-notice gate is built;
2. the exit fallback is built;
3. share transfers are restricted, decided before the program is initialised on mainnet;
4. governance meets security level L1 of the [baseline](../security/baseline.md#l1-capped-pilot-on-mainnet), with the real-pilot time locks;
5. `max_nav_move_bps` is set to a real bound;
6. the program passes an independent audit.

The items still to decide are tracked in [Open questions](../meta/open-questions.md).

## Sources

- [Specification](../spec.md): [1 Principles](../spec.md#1-principles), [4 Invariants and formulas](../spec.md#4-invariants-and-formulas), [6 Under-coverage mode](../spec.md#6-under-coverage-mode), [8 Caps](../spec.md#8-caps), [12 Open questions](../spec.md#12-open-questions)
- Program: [`coverage.rs`](../../programs/mutav/src/coverage.rs), [`token_guard.rs`](../../programs/mutav/src/token_guard.rs), [`instructions/operator/pay_claim.rs`](../../programs/mutav/src/instructions/operator/pay_claim.rs), [`instructions/admin/`](../../programs/mutav/src/instructions/admin/), [`constants.rs`](../../programs/mutav/src/constants.rs)
- ADRs [0041](../decisions/0041-multi-asset-reserves-by-default.md), [0042](../decisions/0042-brl-stablecoins-held-directly.md) and [0043](../decisions/0043-external-holdings-slot.md) for the asset designs
