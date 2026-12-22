# Security

This page does two things. It gives capital providers, rental agencies and partners a plain summary of how the MUTAV reserve program protects the reserve. Then it lists the pages of the security section. An auditor should start at the [audit package](audit-package/README.md).

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).
>
> The first mainnet phase of the pilot is planned without this program: until the audited program is deployed, its rules are enforced by MUTAV's app and the multisig members, not on chain. See [Status: path to mainnet](../status.md#path-to-mainnet).

The program is unaudited. It has had internal reviews and one outside review, and an external audit is planned before it holds real money. Nothing is deployed on mainnet. See [Status: path to mainnet](../status.md#path-to-mainnet).

## Security in plain words

MUTAV is the guarantor (*fiador*) of Brazilian rental leases. The program holds the reserve in BRS, a real-pegged stablecoin, records every guarantee and its remaining cover, and pays claims to MUTAV's payments account. It does not price guarantees or judge claims. Those duties stay in the MUTAV platform, which acts on chain through one key, the operator.

### What the program enforces on chain

| Rule | What it means |
|---|---|
| **Two separate roles.** | The operator runs guarantees and claims. The protocol admin, a multisig, sets the limits. Neither can do the other's job. The program refuses one key in two roles. |
| **Claim payments are capped.** | Without an approval, the operator pays at most a cap per claim and a budget per 31 days. A larger payment needs the protocol admin's approval of the exact amount. The values are in [Parameters](../reserve-framework/parameters.md). |
| **A claim payment is never blocked by the coverage gate.** | The coverage gate stops new guarantees and redemptions when the reserve is short. It never stops a claim payment. Neither does a pause. |
| **Money leaves only to fixed destinations.** | A claim payment goes to the payments account. The fee take goes to the treasury account. A redemption or a cancelled deposit request goes back to its owner. Money that arrived unasked can be returned only to MUTAV's compliance account. A reserve with an external slot can also send money to that slot's one pinned custody account; the pilot reserve has no slot. No instruction sends reserve money anywhere else. |
| **Only booked money counts.** | The program counts the money it moved itself. A transfer sent straight into a reserve account does not change the share value until an authorised instruction books it. |
| **Loosening waits, tightening is immediate.** | A change that raises a limit, replaces a destination account or hands over a role waits a delay written in the program, at least 24 hours for a setting and for a protocol-admin handover, and 48 hours for a destination account. During the wait the pauser or a guardian can cancel it. |
| **An emergency stop that cannot trap money.** | The pauser or a guardian can pause new guarantees and capital flows at once. A pause never blocks a claim payment, and owners can still cancel their requests and collect what they are owed. |
| **No keys in the code.** | The program, the client and the pilot app hold no signing key. Wallets and multisigs sign. |

The full map of roles, delays and vetoes is in [Governance and keys](governance-and-keys.md). The numbered rules the program keeps are in [Invariants](invariants.md).

### What the multisigs add

The protocol admin and the program's upgrade authority are two Squads multisigs. Each has a threshold and a time lock, and both settings are readable on chain. Their time-lock floors are in [Governance and keys](governance-and-keys.md#the-two-multisigs). The upgrade authority can replace the whole program, so every rule above holds only as long as that multisig does.

### What is practice, not program

These protect the reserve but are not enforced by the program:

- Multisig members check every proposal on their own machine before they approve it ([Verify a proposal](verify-proposal.md), [Signing ceremony](signing-ceremony.md)).
- A watcher compares the chain with the expected state in this repository ([Governance watch](governance-watch.md)).
- At least two keys besides the protocol admin can veto. The deploy scripts and the watcher check this. The program cannot.
- The operator's data. The program cannot tell whether a lease or a missed rent is real. It bounds what a false record can cost.
- Key custody. The requirement for each security level is in the [baseline](baseline.md#security-levels). Custody detail is available in a due-diligence pack on request.

### What a stolen operator key can do

It can pay claims up to the caps, and only into MUTAV's own payments account. It can also write false records. A false registration is voided by the next operator. A false claim filing is withdrawn by the protocol admin. A false close of a guarantee is final. The pauser or a guardian removes the operator at once; the protocol admin can too, through its time lock. The steps are in [Incident response](incident-response.md#operator-compromise).

### What is not built

Some designed features are not in the program, for example partial fills of a large redemption, the exit fallback, and a second stablecoin held by the reserve. The list, with what happens today in each case, is in [Known limitations](known-limitations.md).

### Audit status

No independent audit has been completed. The internal reviews, the outside review and the tests are listed in [Reviews and audits](reviews-and-audits.md). Every known finding and its status is in [Known issues](audit-package/known-issues.md).

## Pages in this section

| Page | What it covers |
|---|---|
| [Audit package](audit-package/README.md) | The auditor's entry page: scope, threat model, every known issue. |
| [Governance and keys](governance-and-keys.md) | The authority map: roles and what each may sign, the two multisigs, every delayed change and who can veto it. |
| [Authority model and security baseline](baseline.md) | The roles without chain terms, the security levels L0 to L2 and the Solana conformance table. Proposed ([ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md)). |
| [Invariants](invariants.md) | The numbered rules the program keeps after every instruction. |
| [Verify a proposal](verify-proposal.md) | The rules for approving a Squads proposal and the member-side check. |
| [Signing ceremony](signing-ceremony.md) | The ordered steps for every Squads proposal. |
| [Governance watch](governance-watch.md) | What the read-only watcher checks, and its limits. |
| [Incident response](incident-response.md) | Pause scope and the runbooks: operator or pauser compromise, a frozen reserve, unsolicited money, vetoes. |
| [Reviews and audits](reviews-and-audits.md) | Test suites, CI gates and the review cycle. |
| [Forced dependency versions](overrides.md) | Every `overrides` entry in a `package.json`: the advisory it clears and when to drop it. |
| [Known limitations](known-limitations.md) | Deferred and not-built features, and accepted constraints. |
| [Prior-audit checklist](prior-audit-checklist.md) | Findings from other protocols' audits and incidents, mapped to MUTAV code paths. A dated input for the auditor. |

## Reporting a vulnerability

Follow [`SECURITY.md`](../../SECURITY.md).

## Related pages

- [Roles and trust](../architecture/roles-and-trust.md): what each key can cost
- [Risks for capital providers](../for-capital-providers/risks.md)
- [Specification](../spec.md), the source of truth for rules
