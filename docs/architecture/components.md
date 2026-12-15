# Components

This page is the repo map: what lives where, and why. It is for contributors and auditors finding their way around the code. It lists no instructions, accounts or client functions: those are in the [program reference](../technical-resources/program-reference.md), [Accounts](accounts.md) and the [client README](../../clients/js/README.md).

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against `main` at `c02bc72`.

The split follows two rules. The program and the client are the audited surface: they stay small and hold no keys. Everything that needs judgment or personal data stays off chain in the MUTAV platform.

## Repo map

| Path | Component | Changes |
|---|---|---|
| [`programs/mutav/`](../../programs/mutav/) | The `mutav` program (Anchor) | Slowly. Audit-gated, upgraded only through the upgrade multisig |
| [`programs/mutav-adapter-mock/`](../../programs/mutav-adapter-mock/) | A mock adapter program for tests. The `mutav` program holds no adapter ([Assets and income](../reserve-framework/assets-and-income.md#asset-slots)) | Test only |
| [`clients/js/`](../../clients/js/) | The TypeScript client, `@mutav-finance/mutav-protocol-solana` | With the IDL |
| [`app/`](../../app/) | The pilot web app (Next.js 16, Bun) | Fast |
| [`scripts/`](../../scripts/) | Deploy, governance, release and cost tooling, and CI checks | Medium |
| [`tests/`](../../tests/) | LiteSVM integration tests, layout tables, client vectors | With every change |
| [`tests-fork/`](../../tests-fork/) | Surfpool fork test | On demand |
| [`governance/`](../../governance/) | The state the governance watcher expects, and proposal intents | With each deploy and proposal |
| [`deployments/`](../../deployments/) | The record of deployed addresses and values | With each deploy |
| [`.github/workflows/`](../../.github/workflows/) | CI and release workflows | |

## The program

| Module | Responsibility |
|---|---|
| [`lib.rs`](../../programs/mutav/src/lib.rs) | Thin dispatch: one entry per instruction. Each handler lives under `instructions/`. Read the handlers for the rules; some doc comments in `lib.rs` are out of date |
| [`instructions/admin/`](../../programs/mutav/src/instructions/admin/) | Protocol and reserve setup (`init.rs`), products (`products.rs`), the external holdings slot (`external.rs`, `external_value.rs`, `custody.rs`), immediate configuration and delayed configuration changes (`config_change.rs`), destinations (`destinations.rs`), roles and handovers, pause, the allowlist root, the halt clear, claim approval (`approve_claim.rs`), its veto (`veto_approval.rs`), filing withdrawal (`withdraw_filing.rs`) and unsolicited money |
| [`instructions/operator/`](../../programs/mutav/src/instructions/operator/) | Agency books, the guarantee and claim cycle, cover adjustment, guarantee fees and issuer income |
| [`instructions/capital/`](../../programs/mutav/src/instructions/capital/) | Deposit and redemption requests, fills, cancels and claims |
| [`instructions/public/`](../../programs/mutav/src/instructions/public/) | Permissionless instructions: `refresh.rs`, `advance_queue_head.rs`, `skim.rs` and record closing (`reclaim.rs`) |
| [`state/`](../../programs/mutav/src/state/) | Account structs, one file per account family, each with a compile-time size assertion |
| [`coverage.rs`](../../programs/mutav/src/coverage.rs) | Pure functions: coverage required, surplus, liquid budget, the settlement floor, what a slot counts, net assets, NAV per share, the underwater test |
| [`math.rs`](../../programs/mutav/src/math.rs) | Fixed-point math in `u128`, checked, rounded in the reserve's favour |
| [`pricing.rs`](../../programs/mutav/src/pricing.rs) | The published NAV and the NAV-move guard. The settlement asset is valued at par; an external slot counts at its posted value; the program reads no price |
| [`hashing.rs`](../../programs/mutav/src/hashing.rs) | Record hashes: a guarantee's state, a filing's final state, and the fold of the closed-history root |
| [`allowlist.rs`](../../programs/mutav/src/allowlist.rs) | Domain-separated Merkle proofs for allowlisted entry |
| [`token_guard.rs`](../../programs/mutav/src/token_guard.rs) | The mint guard. Every check fails closed |
| [`constants.rs`](../../programs/mutav/src/constants.rs) | PDA seeds, program constants, pinned account sizes and the `ConfigUpdated` field ids |
| [`events.rs`](../../programs/mutav/src/events.rs) | Events, emitted as self-CPIs. A reserve event carries `reserve` and `event_seq`; all but five also carry `ts` (see the [program reference](../technical-resources/program-reference.md)); a protocol event carries `protocol` and `config_seq` |
| [`errors.rs`](../../programs/mutav/src/errors.rs) | Custom errors, numbered from 6000 in enum order |

Why it is shaped this way:

- **One program, several reserves.** Each reserve is a `ReserveConfig` addressed by an index, with its own coverage and NAV ([Reserve framework](../reserve-framework/README.md#reserves-and-products)).
- **Pure math, separate from accounts.** `coverage.rs` and `math.rs` take plain numbers. The client mirrors them in bigint, and shared test vectors keep the two in step.
- **Handlers grouped by signer.** A reviewer reads one folder to see what one role can do. The grouping is not exact: `adjust_cover.rs` also holds the permissionless finalize, and some instructions under `admin/` are signed by the pauser or a guardian. The exact signer of each instruction is in the [program reference](../technical-resources/program-reference.md).
- **CPI depth budget: 3 top-level, 4 under Squads, of 5.** The runtime allows an instruction stack height of 5. The deepest path is the owner's associated token account created idempotently by the capital instructions (MUTAV, then the ATA program, then the System or Token program): height 3 at top level and 4 when run from a Squads vault transaction. [`tests/tests/cpi_depth.rs`](../../tests/tests/cpi_depth.rs) pins it at 3. A new nested CPI must map its depth under Squads first.

## The TypeScript client

[`clients/js/`](../../clients/js/) is `@mutav-finance/mutav-protocol-solana`, built on `@solana/kit`. It composes instructions and reads accounts. It never signs and holds no keys.

- `src/generated/` is Codama output from the program's IDL. It is committed, and CI fails if a fresh generation differs.
- The hand-written modules beside it derive addresses, read accounts, mirror the program's math, preview fills and verify records. The module list is in the [client README](../../clients/js/README.md); the integrator guide is [Client SDK](../technical-resources/client-sdk.md).
- `test/` holds the client's unit tests, including the math vectors exported from the program and a scan for signing APIs.

## The pilot web app

[`app/`](../../app/) shows a reserve working on Solana. It is a demo and transparency app. Production surfaces live in `mutav-app`.

- Pages are under `app/app/`: `/reserve` and its tabs, `/operator`, `/capital`, `/admin` and the static `/simulator`. `/` redirects to `/reserve`.
- Route handlers are under `app/app/api/`: the read routes (`reserve`, `accounts`, `ledger`, `history`, `operator`, `investor`, `squads`, `fx`) and the transaction routes (`tx/build`, `tx/status`, `tx/send`).
- `app/lib/` holds the view models and the server-side composer. `app/scripts/` holds the localnet tooling, the only code in the repo allowed to sign, with throwaway keys, against a local validator only.
- The server composes unsigned transactions and the connected wallet signs. `/admin` is read-only for protocol-admin actions: it exports proposals for the Squads app.

Routes and behaviour are in the [app spec](../../app/docs/spec.md). Setup is in the [app README](../../app/README.md).

## Scripts

| Script | Purpose |
|---|---|
| [`scripts/devnet/deploy.ts`](../../scripts/devnet/deploy.ts) | Deploys the program and hands the upgrade authority to the upgrade multisig's vault |
| [`scripts/devnet/init.ts`](../../scripts/devnet/init.ts) | The init sequence in four steps, one unsigned proposal each: `protocol`, `product`, `reserve`, `promote` |
| [`scripts/devnet/roles.ts`](../../scripts/devnet/roles.ts), [`allowlist.ts`](../../scripts/devnet/allowlist.ts), [`caps.ts`](../../scripts/devnet/caps.ts), [`destinations.ts`](../../scripts/devnet/destinations.ts) | Unsigned proposals for roles, the allowlist root, the configuration values and the money destinations |
| [`scripts/devnet/approve-claims.ts`](../../scripts/devnet/approve-claims.ts) | Batches the `approve_claim` calls that wait for the protocol admin into unsigned proposals |
| [`scripts/devnet/verify.ts`](../../scripts/devnet/verify.ts) | Read-only checks after a deploy: the program hash, authorities, roles, the multisigs and every configured value |
| [`scripts/devnet/dry-run.ts`](../../scripts/devnet/dry-run.ts) | Rehearses the whole sequence against a throwaway local validator, on the `short-delays` test build |
| [`scripts/governance/`](../../scripts/governance/) | The governance watcher (`watch.ts`), a read-only comparison of the chain with the expected state, and its report sender (`notify.ts`). See [Governance watch](../security/governance-watch.md) |
| [`scripts/release/verify-proposal.ts`](../../scripts/release/verify-proposal.ts) | A multisig member's own check of a proposal before approving it. See [Verify a proposal](../security/verify-proposal.md) |
| [`scripts/release/upgrade-proposal.ts`](../../scripts/release/upgrade-proposal.ts) | Builds the program-upgrade instructions as an unsigned proposal |
| [`scripts/release/cancel-cover-adjustment.ts`](../../scripts/release/cancel-cover-adjustment.ts) | Composes an unsigned `cancel_cover_adjustment`, the veto of a pending cover adjustment |
| [`scripts/release/guard-rpc.ts`](../../scripts/release/guard-rpc.ts) | The cluster guard of the release workflow |
| [`scripts/cost/rent-model.ts`](../../scripts/cost/rent-model.ts) | A model of the SOL rent the record accounts lock as the book grows |
| [`scripts/generate-client.ts`](../../scripts/generate-client.ts), [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts) | Client generation from the IDL, and the check that an IDL change is compatible with the last release |
| [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh) | Scans the repo for signing APIs and secret-key reads |

The scripts check the cluster by its genesis hash. Protocol-admin steps are written as unsigned proposals. How to use them: [Deployment and operations](../technical-resources/deployment-and-operations.md).

## Tests

| Suite | Tool | Scope |
|---|---|---|
| [`tests/tests/`](../../tests/tests/) | LiteSVM | The instructions: happy paths, errors, gate and cap edges, invariants, rounding, pause, freeze, events, compute budget, CPI depth |
| [`tests/tests/layout/`](../../tests/tests/layout/) | LiteSVM | Account sizes and field offsets, padding, the version guard |
| [`tests/fixtures/client/`](../../tests/fixtures/client/) | Vectors | Math and allowlist vectors shared by the program and the client |
| [`tests-fork/`](../../tests-fork/) | Surfpool | A happy path on a fork of devnet |
| [`clients/js/test/`](../../clients/js/test/) | Bun | The client |
| [`app/lib/__tests__/`](../../app/lib/__tests__/), [`app/e2e/`](../../app/e2e/) | Vitest, Playwright | The app's unit tests, and a smoke test against its own local validator |
| [`scripts/test/`](../../scripts/test/) | Bun | The scripts, and a check that the docs never describe the backstop through the wrong instruction |

Test counts and how to run them: [Reviews and audits](../security/reviews-and-audits.md#test-suites).

## Workflows

| Workflow | What it runs |
|---|---|
| [`ci.yml`](../../.github/workflows/ci.yml) | A secret scan, the build and tests, the app checks and the IDL compatibility check |
| [`fork.yml`](../../.github/workflows/fork.yml) | The Surfpool fork test, on demand |
| [`release.yml`](../../.github/workflows/release.yml) | Manual. A verifiable build, its executable hash, the buffer and the upgrade proposal. It never executes an upgrade |
| [`sdk-release.yml`](../../.github/workflows/sdk-release.yml) | Packs the client and attaches it to a GitHub release for an `sdk-v*` tag |
| [`governance-watch.yml`](../../.github/workflows/governance-watch.yml) | Runs the governance watcher |

## The MUTAV platform (`mutav-app`)

The platform, in a separate repo, holds everything the program should not:

- the contract registry and the audit trail;
- agency onboarding, the monthly guarantee-fee billing and its reconciliation;
- claim review, with the payment service level, which the program does not hold;
- the indexer, which decodes accounts and events.

It consumes the client published from this repo. Nothing here imports from it.

## Sources

- Program modules: [`programs/mutav/src/`](../../programs/mutav/src/).
- Script headers under [`scripts/`](../../scripts/) and workflow headers under [`.github/workflows/`](../../.github/workflows/).
- [Specification](../spec.md): [section 14.4, client and IDL compatibility](../spec.md#144-client-and-idl-compatibility).
- Repo rules: [`CLAUDE.md`](../../CLAUDE.md), [`app/CLAUDE.md`](../../app/CLAUDE.md).
