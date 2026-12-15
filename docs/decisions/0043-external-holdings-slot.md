# 0043 — External holdings slot

- **Status:** Accepted (2026-12-15), decided by Julia (founder). Not built. Proposed (2026-12-15). Decision D1 is answered yes: one capped external portion may carry a posted, attested value. D2 to D6 and the parameter values stay open, and the slot stays unusable until they are set and it is built. A **bounded exception** to ADR 0004 (NAV is computed on-chain from amounts the program moved, "not pushed by an admin") and to ADR 0027 decision 1 as accepted through ADR 0041 ("MUTAV reads value itself"), for one capped slot. When built, amends spec §1 principle 2 (only holdings and prices verifiable on-chain count toward the reserve) and principle 5 (one more destination for reserve outflows). Builds on ADR 0041 (the *external* slot kind, the settlement floor), ADR 0034 decision 7 (the 48 h destination delay with veto) and ADR 0038 decision 7 (the config delay with veto). Inspired by OnRe's custody portion ([OnRe as a comparable](../research/onre-comparable.md)).
- **Spec.** Acceptance builds nothing, so [`spec.md`](../spec.md) is not edited for this ADR until the PR that builds it. The sections that change are listed under *Consequences*.

## Context

ADR 0041 names three ways a reserve can hold an asset beside its settlement asset. Two keep the asset where the program can see it: a token account the reserve owns (ADR 0042) and a position behind a pinned adapter program (ADR 0027). Both wait on things MUTAV does not control: a BRL stablecoin that qualifies, or an issuer route and an adapter build and audit.

The third way is the one this ADR sets rules for: **assets held in custody outside the program, with a value that is posted on-chain and attested by a third party.**

- **Why consider it.** It is the only way to hold income-bearing assets before adapters are realistic. The rough program size is 600 to 1,000 lines, smaller than adapters.
- **The comparable.** OnRe keeps its collateral in off-chain custody released only by multisig, publishes monthly third-party attestations of NAV and treasury, and keeps a separate on-chain liquidity carve-out of about 15% of capital for redemptions (research of 2026-09-30).
- **What MUTAV does not take from OnRe.** A NAV asserted by the controlling key for the whole reserve; no coverage check in the program; withdrawals by that key with no delay. Those stay rejected. Here the posted value covers one slot, under a cap, and every gate keeps running on-chain.
- **What it costs.** MUTAV's first principle for the reserve is that anyone can recompute NAV, coverage and free capital from public state (ADR 0004). For the external portion that stops being true: the program cannot see the assets, and readers must trust a posted number. ADR 0027 rejected adapter-reported values and a price set by the protocol admin alone for this reason: the key that posts the number becomes the oracle. This ADR accepts that for one bounded slot and says so.

Terms used below, each once: the **external portion** is the assets in custody outside the program; the **posted value** is the BRL value of that portion as written on-chain by the protocol admin; an **attestation** is a third party's published statement of what the custody accounts hold on a date.

## Decision

### 1. One external slot per reserve, of the kind named in ADR 0041

- **One capped external portion may carry a posted, attested value** (D1). Decided by Julia (founder), 2026-12-15: yes, as a bounded exception to ADR 0004 and to ADR 0027 decision 1 (decision 7 below).
- A reserve may have at most one slot of kind *external*. It uses one bit of the shared bitmap. The kind is named in ADR 0041 (decided by Julia (founder), 2026-12-15) and stays unusable until this ADR is built and its open parameters are set (see *Open questions*).
- It is created inert: cap 0, posted value 0. Creating it moves nothing and counts nothing.
- The assets sit in a custody multisig. **The program never holds them** and never signs for them.
- The slot account reuses the `"asset_state"` prefix that ADR 0041 reserves. No prefix of its own is reserved before the freeze: any further prefix is added when this ADR is built, and reserving a prefix later needs no layout change. Its other seeds and its fields are set by the design pass that follows this ADR; none is designed yet.

### 2. The value is posted, with a delay and a veto on raises

- The protocol admin posts the external portion's value in the settlement asset's unit.
- **A raise waits the config delay** (`config_delay_secs`, 48 h at L1) and the pauser, a guardian or the protocol admin may cancel it (ADR 0038 decision 7).
- **A lowering applies at once.**
- As for every slot (ADR 0041 decision 9), guardians and the pauser may mark the slot down at once, and the markdown can only increase; undoing it is a delayed change. The adoption plan does not spell this out for the external slot; it follows from the emergency path of ADR 0027 decision 8.

### 3. Bounds on the posted value

Four bounds limit what a wrong or hostile post can do. Each is a parameter; a change that loosens one waits the config delay.

| Bound | Rule | First value |
|---|---|---|
| **Cap** | The posted value counts only up to a share of the reserve's total assets | Starts at 0. The founders' call; the plan suggests, for example, 20 to 30% of assets (D2) |
| **Maximum change per period** | A raise may lift the posted value by at most a set amount per period | The founders' call; the sources suggest no value |
| **Maximum age** | A posted value older than the limit counts as 0 | The founders' call; the sources suggest no value. It should be longer than the attestation cadence, or the value lapses between attestations (an inference) |
| **Haircut** | The coverage gate counts the posted value less a percentage | The founders' call; the sources suggest no value for this slot (D2) |

### 4. Where the posted value counts

- **Coverage:** at the haircut, within the cap, and only while fresh. The coverage gate counts every asset at its haircut (ADR 0041 decision 6, decided 2026-12-15).
- **NAV:** at the posted value without the haircut, within the cap and only while fresh, as every slot counts at par for NAV (ADR 0041 decision 6). A value marked down by a guardian or the pauser is marked down for NAV too. A stale value counts 0 in both.
- **Two cached totals.** The slot's posted value enters the par total and its haircut value the haircut total that ADR 0041 earmarks in `VaultState`.
- **Never liquid.** The external portion is never part of the budget for claim payments or redemptions. Those use the settlement asset only. `pay_claim` reads no posted value, cap, age or haircut, and the coverage gate still never blocks a claim payment.
- **Isolation.** A stale, marked-down or zero external slot never makes the valuation of the settlement asset or any other slot revert.

### 5. How the settlement asset moves out and back

- **Out.** The settlement asset leaves the reserve only to **one pinned custody destination**, changed only after the 48 h destination delay with veto (ADR 0034 decision 7). The protocol admin executes the move through the Squads time lock. It is refused if the external portion would exceed its cap, or if the settlement balance after the move would be below the settlement floor (ADR 0041 decision 5).
- **Back.** A return is booked as the **measured** amount of the settlement asset that arrives, never as a figure the caller supplies.
- No other instruction can send reserve assets to custody.

### 6. Published addresses and third-party attestation

- Every custody **address** is published. Addresses are public and readable on chain. Who holds the keys and how they sign is never published (see the disclosure rule in decision 9).
- An independent third party attests what those accounts hold, on a fixed cadence, and the attestation is published. Recommended: monthly (D3).
- The posted value is expected to follow the latest attestation. The program cannot check that; the transparency page shows both so that anyone can.

### 7. What this is an exception to

Stated plainly:

- **ADR 0004** says NAV is computed on-chain by the program, "not pushed by an admin", from amounts the program moved itself. For the external slot, part of NAV and of coverage **is** a number pushed by the protocol admin.
- **ADR 0027 decision 1**, accepted through ADR 0041, says the program reads value itself and never books a value reported to it. For the external slot it books a reported value.
- **Spec §1 principle 2** says only holdings and prices verifiable on-chain count toward the reserve, NAV or coverage. The external portion is verifiable only through the attestation.
- **Spec §1 principle 5** lists where reserve money may go. The pinned custody destination is a new entry on that list.

The exception is bounded: one slot per reserve, a cap as a share of assets, raises that are delayed, rate-limited and vetoable, a value that expires, a haircut in coverage, and no role in liquidity. It applies to no other slot, and the rest of the reserve stays recomputable from public state.

### 8. The trust it adds

Each line is a party that readers must now trust, and what bounds the harm.

- **The protocol admin as the source of a value.** A wrong post overstates NAV and coverage. Bounded by the cap, the maximum change per period, the delay and veto on raises, and the maximum age.
- **The custody signers.** They can move the assets with no program check. Nothing on-chain bounds this beyond the cap on how much was ever sent. The custody structure, its legal home and the attestation carry it (D3, D4).
- **The attester.** Its independence and cadence decide how soon a gap between the posted value and the assets is seen.
- **The custodian and the assets' issuers**, and the legal title to the assets (D4).
- **Timing.** Between attestations, holders enter and leave at a NAV that includes a number nobody outside can check that day.

### 9. What the transparency page must show

On `/reserve`, public, for the external slot:

- That this part of the reserve is held outside the program, and that its value is **posted by the protocol admin and attested by a third party**, not read by the program. The same statement appears on the risks tab.
- The custody addresses.
- The posted value, when it was posted, its age against the maximum age, and whether it currently counts.
- The haircut, and the value the coverage gate uses.
- The external portion's share of assets against its cap.
- The settlement balance against the settlement floor.
- Any pending raise, with the time it can take effect.
- The latest attestation as a dated row: date, attester, document. Earlier ones stay listed.
- The history of posts and of moves out and back.
- On an incident: the last snapshot with its time, and "paused".

**Disclosure rule.** Public pages and this repository never name who holds which key or device, and carry no signing logistics. Custody structure beyond the published addresses, and signer detail, stay in the due-diligence pack.

## Consequences

- **Positive.** The reserve can hold income-bearing assets before a qualifying stablecoin or an adapter exists. The build is smaller than adapters and adds no CPI. Claims and redemptions stay on the settlement asset, behind the floor.
- **Negative.** The reserve is no longer fully recomputable from chain state: this is the first number in NAV and coverage that depends on trust in MUTAV and an attester. It adds custody, counterparty and legal risk that no program rule can bound. The audit and the public pages must state it. A raise is known 48 h before it lands.
- **Neutral.** Nothing changes until D2 to D6 and the parameter values are set, the slot is built and audited, and the cap leaves 0.
- **Program** (rough estimate, **not a design pass**): 600 to 1,000 lines, plus client, app and governance-watch work. Instructions to create the slot, post a value (the raise through the pending-config path), mark it down, move the settlement asset out and book a return; a new destination kind; new events and errors. None is named yet.
- **Off-chain setup.** The custody structure, the attester and the legal home of the assets, which ties to the regulated vehicle. The governance watch needs alerts for a pending raise, a value near its maximum age, and a post that differs from the latest attestation.
- **Spec, when built** (derived by analogy with ADR 0042's list; to confirm in the design pass): §1 (principles 2 and 5), §2 (who posts, who vetoes, who marks down), §3 and §3.3 (the slot account; no token account for the portion), §3.9, §4 (`stable_assets` and the invariants), §5.1 (the destination kind; the loosening list), §5.7 (the move out and the booked return), §5.8 (`refresh` and the age rule), §7 (the bounds on a posted value), §8 (the cap), §9 and §10 (events and errors), §12, §14.2.
- **Docs.** `introduction/transparency.md`, `for-capital-providers/risks.md`, `security/known-limitations.md`, the baseline's conformance table, the threat model (a hostile post; custody loss; a late or wrong attestation; a stale value) and the incident runbook.
- **Audit.** A delta audit after an internal one. Then the cap rises from 0 in steps.

## Alternatives considered

- **No external holdings: only assets the program can see** (ADR 0042 and adapters). It keeps ADR 0004 whole. The reserve then earns only issuer income on BRS until a coin qualifies or an adapter ships. Not chosen: D1 was answered yes (Julia, 2026-12-15).
- **An adapter into a tokenized bond** (ADR 0027, TESOURO). The program reads the value itself. It waits on a BRS route, a KYC record for a program address and a written redemption time, and on 2026-11-29 TESOURO had no DEX exit. Kept as the long-term path.
- **A posted value for the whole reserve**, as OnRe does. Rejected: it removes the on-chain NAV and the coverage gate's meaning.
- **Count the external portion at 0 in coverage and at its posted value in NAV.** The coverage gate then needs no trust in the post. Capital in custody then backs no cover. Not adopted as the rule, since the coverage gate counts every asset at its haircut (ADR 0041); a 100% haircut gives the same result, so the founders can choose it through D2.
- **A value posted by the attester's key instead of the protocol admin.** It separates the oracle from MUTAV. It needs an attester able to sign on Solana on a schedule, and a new role with its own handover and recovery. Not adopted now; it can return by a new ADR.

## Open questions

Decided on 2026-12-15 and moved into the decision text: D1 (decision 1), answered yes.

The founder decisions below stay open after acceptance, with the parameter values: the cap, the haircut, the maximum change per period and its period, the maximum age, the attester and its cadence, and the legal home of the assets. **The slot stays unusable until they are set and it is built.**

| # | Decision | Recommendation |
|---|---|---|
| D2 | The cap and the haircut for that portion | Start at cap 0. First values are the founders' call (for example a cap of 20 to 30% of assets) |
| D3 | Who attests, and how often | An independent third party, monthly, published |
| D4 | The legal home of the custody assets | Decide with counsel, together with the regulated vehicle |
| D5 | Where the yield on these assets goes | Share value first; the buffer decision is deferred to a later ADR |
| D6 | Which comes first after the audit: external holdings or held stablecoins | External holdings, unless a BRL stablecoin qualifies first |

Design points this draft raises and does not settle (inferences, for the design pass):

- [ ] **Booking a move out.** A raise of the posted value waits 48 h. If a move out only lowers the settlement balance, NAV dips until the raise lands. A move out could book the amount sent as external value at once, at cost, since the program measured it; only a raise above cost would then be a "post".
- [ ] **Booking a return.** A return adds settlement asset. Unless the same instruction lowers the posted value by the amount received, the value is counted twice until the protocol admin lowers it.
- [ ] **A pending raise is public.** Someone could deposit before a known raise lands and take part of the step. On the pilot the allowlist and protocol-admin fills limit this; before outside capital it needs a rule.
- [ ] **The NAV guard.** A raise, a markdown or an expiry that moves NAV beyond `max_nav_move_bps` halts fills. That is fail-closed, and it means a large post needs `clear_fulfil_halt`.
- [ ] **The maximum change per period and the maximum age:** values, and the period.
- [ ] **The slot's other seeds**, after the `"asset_state"` prefix (decision 1).

## References

- ADR 0004, ADR 0005, ADR 0026, ADR 0027 (decisions 1, 4 and 8; the alternatives "adapter-reported values" and "a pure admin-set accrual price"), ADR 0034 decision 7, ADR 0038 decision 7.
- ADR 0041 — Multi-asset reserves by default (Accepted) and ADR 0042 — BRL stablecoins held directly (accepted, not built).
- Research: [OnRe as a comparable](../research/onre-comparable.md) (2026-09-30; OnRe docs re-read 2026-12-15).
- The OnRe adoption plan and the multi-asset design pass of 2026-12-15. Working notes, not part of the repository.
- Spec §1 (principles 2 and 5), §3.9, §5.7, §7, §8.
