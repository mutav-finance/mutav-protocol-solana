# Audit package

This is the entry page for an external auditor of the MUTAV reserve program. It says what the target is, what to read and in which order, how to build and test, how to report, and what we ask for.

> This page describes the program on `main`. What is deployed may differ. See [Status](../../status.md).

**Target:** the tag `audit-2026-12`. Audit that commit only. The threat model and the known issues quote lines at [`9a2282f`](https://github.com/mutav-finance/mutav-protocol-solana/commit/9a2282f8408eb106e038dcd4a09594d19f62e291); only comments in the program changed between it and the tag, with no line moved. [Scope](scope.md#since-internal-audit-5) lists what changed, and what happens with findings after the freeze.

**Size:** one Anchor program, 70 instructions, 14 account types, 14,699 lines of Rust without blank and comment lines, in-file unit tests included ([how we counted](scope.md#size)). The program is unaudited: its [reviews so far](../reviews-and-audits.md) are internal, plus one outside review that was not a full audit.

## What to read, in order

| | Page | Why |
|---|---|---|
| 1 | [Scope](scope.md) | What is in and out, sizes, what changed since the last internal audit, where we want you to look hardest |
| 2 | [Specification](../../spec.md) | The source of truth for accounts, instructions, invariants and caps |
| 3 | [Threat model](threat-model.md) | Per actor, what it can and cannot do, with the line of code that enforces it |
| 4 | [Known issues](known-issues.md) and [Known limitations](../known-limitations.md) | What we already know, and what is left out or accepted on purpose |
| 5 | [Invariants](../invariants.md) and [Upgrades and layout](../../architecture/upgrades-and-layout.md) | The numbered rules the tests assert; what freezes at the tag |

For reference while you read: [Program reference](../../technical-resources/program-reference.md), [Accounts](../../architecture/accounts.md), [Governance and keys](../governance-and-keys.md), the [security baseline](../baseline.md) (Proposed), the [decisions](../../meta/decisions.md) behind each rule, the [glossary](../../introduction/glossary.md), and the [prior-audit checklist](../prior-audit-checklist.md), a dated list of other protocols' findings mapped to this code.

## Not in scope

The pilot web app, mutav-app, the test-only mock adapter, the devnet deploy scripts, and third-party programs (Squads v4, the token programs, the BRS issuer). Our use of third-party programs is in scope. The reasons are in [Out of scope](scope.md#out-of-scope).

## Build and test

```sh
bun install --frozen-lockfile
anchor build --ignore-keys
RUST_TEST_THREADS=4 CARGO_BUILD_JOBS=4 cargo test -p mutav-tests
```

Toolchain versions, the other suites and our last results are in [Build and test](scope.md#build-and-test). No key or secret is needed.

## How to report

Report a vulnerability privately, as [SECURITY.md](../../../SECURITY.md) says. Do not open a public issue. Give the commit, the impact, and a way to reproduce it on a local validator or in LiteSVM.

## What we ask for

1. An independent review of the program against the specification, starting with the code no internal audit report covers: the external slot, the approved claim payments, the guardians' revocation and the settlement floor.
2. An attempt to break the two rules that matter most: the coverage gate never blocks a claim payment, and reserve money leaves only to the fixed destinations.
3. A check of the client and the proposal tooling in scope, at lower priority.
4. Each finding with a severity, its impact and a reproduction, and a second look at our fixes.
5. A report we can publish. Tell us if a row of [known issues](known-issues.md) marked Fixed is not.
