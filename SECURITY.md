# Security policy

This policy says how to report a vulnerability in the MUTAV reserve program on Solana, what is in scope, and how keys are handled in this repository.

## Status

The MUTAV reserve program is **unaudited and pre-pilot**. This policy covers the program on the `main` branch of this repository (the current program) and the older test program deployed on devnet. [`docs/status.md`](docs/status.md) says which program runs where. Nothing is deployed on mainnet. Do not rely on any deployment that is not listed there.

## Reporting a vulnerability

1. Open a [private security advisory](https://github.com/mutav-finance/mutav-protocol-solana/security/advisories/new) on GitHub. This is the preferred channel.
2. Or email **jhoffmann@mutav.finance**.

Please include:

- a description of the issue and its impact;
- steps or a proof of concept to reproduce it (devnet or a local validator only);
- the commit or deployed program ID you tested.

Please do not open a public issue for a vulnerability, and do not test against mainnet deployments or other people's funds. We will acknowledge a report as soon as we can and keep you informed while we fix it. There is no bug bounty at this stage.

Before you report, you can check what is already known in [`docs/security/audit-package/known-issues.md`](docs/security/audit-package/known-issues.md) and what is deliberately not built in [`docs/security/known-limitations.md`](docs/security/known-limitations.md).

## Scope

In scope:

- the `mutav` program (`programs/mutav`);
- the TypeScript client in `clients/js` (`@mutav-finance/mutav-protocol-solana`), for issues such as wrong PDA derivation or instruction encoding;
- the proposal check (`bun run verify-proposal`, [`docs/security/verify-proposal.md`](docs/security/verify-proposal.md)) and the governance watch ([`docs/security/governance-watch.md`](docs/security/governance-watch.md));
- the deploy and release scripts and workflows in this repository.

Out of scope:

- `mutav-adapter-mock`, the only other program in `programs/`. It is a test program and is never deployed to mainnet;
- the MUTAV platform, operator automation and web apps (`mutav-finance/mutav-app`);
- third-party programs and tokens (BRS / Nora Finance, Squads, SPL Token), except where this program uses them unsafely. The current program holds one settlement asset per reserve, BRS for the pilot, and no other asset;
- issues that require a compromised protocol-admin multisig or upgrade multisig.

One exception to the last line: a Squads proposal that passes `verify-proposal` and then does something other than its intent file says is in scope.

The full audit scope is in [`docs/security/audit-package/scope.md`](docs/security/audit-package/scope.md).

## Key handling

No key is stored in this repository, and a CI check enforces it. Two Squads multisigs hold the top authorities: the protocol admin and the program's upgrade authority. How the operator key must be held depends on the security level: a key file kept outside the repository on test deployments, and a key management service before real money ([`docs/security/baseline.md`](docs/security/baseline.md#security-levels)).

If you find a key or secret committed here, report it as a vulnerability.
