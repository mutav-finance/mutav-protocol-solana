# MUTAV Protocol (Solana)

This repository holds the MUTAV reserve program on Solana, its TypeScript client and a pilot web app. This page is the front door for contributors: what the program is, where the code is, and how to build and test it.

MUTAV is an institutional *fiador* (guarantor). It gives Brazilian tenants a paid rental guarantee (*fiança onerosa*, Lei 8.245/91 art. 37 II), so they need neither a personal guarantor nor a deposit. Real-estate agencies offer it through the MUTAV platform. Every guarantee is backed by a BRL reserve held by the `mutav` program. The program:

- records the cover of every guarantee;
- admits guarantee fees and issuer income;
- pays claims to MUTAV's payments account, within caps;
- refuses any capital movement that would leave the guarantees under-covered, and never blocks a claim payment on coverage.

The reserve is operational infrastructure that keeps the guarantees healthy. It is not a yield product. Anyone can recompute its coverage from public accounts.

> **Status.** The program on `main` is not deployed. Devnet runs an older program, [`GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`](https://explorer.solana.com/address/GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV?cluster=devnet). Nothing runs on mainnet. The program has had internal reviews and no independent audit. See [docs/status.md](docs/status.md).

## Pilot app

[`app/`](app/) is a Next.js 16 demo and transparency app, built for the Colosseum Crypto World's Fair hackathon (14 September to 12 October 2026, submitted 2026-10-12). The hosted demo is at [reserve.mutav.finance](https://reserve.mutav.finance). It runs on devnet or a local validator only; mainnet is refused. The pilot is not open to public investment, and every page carries a banner that says so.

| Page | What it shows |
|---|---|
| [`/reserve`](https://reserve.mutav.finance/reserve) | Public transparency, no wallet needed: health, coverage, claims, money flows, the capital queue, and every account on Solana Explorer. `/` redirects here. |
| [`/operator`](https://reserve.mutav.finance/operator) | The operator console: every operator instruction, with a preview of the coverage gate before signing. |
| [`/capital`](https://reserve.mutav.finance/capital) | The capital queue for capital providers. On-chain actions are gated by the allowlist; a holder can always redeem ([ADR 0023](docs/decisions/0023-capital-flows-and-exit-rights.md)). |
| [`/admin`](https://reserve.mutav.finance/admin) | The protocol admin's view. It is read-only: it shows the configuration and exports proposals for the Squads app. It never asks a wallet to sign, except on localnet builds. |
| [`/simulator`](https://reserve.mutav.finance/simulator) | A reserve simulator: reserve size, coverage and income scenarios. |

Every number on screen is read from on-chain accounts through `clients/js`. The connected wallet signs; the server composes unsigned transactions and holds no keys. Details: [`app/README.md`](app/README.md). Spec: [`app/docs/spec.md`](app/docs/spec.md).

## Where to look in the code

- [`programs/mutav/src/lib.rs`](programs/mutav/src/lib.rs): the 64 instructions.
- [`programs/mutav/src/coverage.rs`](programs/mutav/src/coverage.rs): the coverage gate.
- [`programs/mutav/src/instructions/`](programs/mutav/src/instructions/), by signer:
  - `admin/`: protocol and reserve set-up (`initialize_protocol`, `init_reserve`, `promote_reserve`), products, configuration changes and their delay, destinations, roles and handovers, pause, claim approval and its veto, unsolicited money.
  - `operator/`: agency books, guarantees, cover adjustment, the liability end and close, guarantee fees, issuer income, claims and settlement.
  - `capital/`: the deposit and redemption queues.
  - `public/`: instructions anyone can call: `refresh`, `advance_queue_head`, `skim`, and the record reclaim (`close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent`).
- [`tests/`](tests/): LiteSVM integration, property and layout tests.
- [`clients/js/`](clients/js/): the Codama-generated client the app reads through.

The full list, with the signer of each instruction, is in the [program reference](docs/technical-resources/program-reference.md).

## Scope of this repo

The repo ships the program, a TypeScript client that composes transactions, and the pilot app. None of them holds keys: the client composes, wallets sign. The production user-facing surfaces and the operator automation belong to [`mutav-finance/mutav-app`](https://github.com/mutav-finance/mutav-app), which consumes the client published from here as `@mutav-finance/mutav-protocol-solana`. Nothing in this repo imports from mutav-app.

The pilot reserve holds BRS only (a 1:1 BRL stablecoin issued by Nora). Its parameter values are in [docs/reserve-framework/parameters.md](docs/reserve-framework/parameters.md).

## Layout

```
mutav-protocol-solana/
├── programs/
│   ├── mutav/                # the reserve program
│   └── mutav-adapter-mock/   # tests only
├── tests/                    # LiteSVM integration tests
├── tests-fork/               # Surfpool fork tests, run on demand
├── clients/js/               # Codama-generated client (@mutav-finance/mutav-protocol-solana)
├── app/                      # pilot web app (Next.js)
├── scripts/                  # devnet deploy, release, governance watch, CI checks
├── deployments/              # what is deployed on each cluster
├── governance/               # what the governance watcher expects, and proposal intents
└── docs/                     # documentation; start at docs/README.md
```

## Quickstart

### Toolchain

| Tool | Version |
|---|---|
| Anchor CLI (via `avm`) | 1.2.2 |
| Solana CLI (Agave) | 4.1.2 |
| Rust | 1.95.0 (pinned in `rust-toolchain.toml`) |
| Surfpool | 1.6.0 |
| Bun | current stable |

```sh
avm install 1.2.2 && avm use 1.2.2
agave-install init 4.1.2
```

### Build and test

Tests run on LiteSVM and load the compiled programs from `target/deploy`. Cap threads and build jobs. Run one heavy process at a time. No command in this repo runs in watch mode.

```sh
anchor build
RUST_TEST_THREADS=4 CARGO_BUILD_JOBS=4 cargo test -p mutav-tests
```

Fork tests run on Surfpool, on demand: see [`tests-fork/README.md`](tests-fork/README.md).

### Client

The client in `clients/js` is generated from the program IDL with Codama. After any change to the program interface, run `bun run generate:client` and commit the result in the same pull request. Hand-written PDA, read and preview helpers sit next to the generated code; `bun run test:client` checks them against vectors exported from the program. See [`clients/js/README.md`](clients/js/README.md).

### Pilot app on a local validator

The local validator needs the `short-delays` test build of the program. Rebuild with plain `anchor build` before you run the Rust suite again.

```sh
anchor build --ignore-keys -p mutav -- --features short-delays
cd app
bun install                 # postinstall builds clients/js if dist/ is missing
bun run localnet:up         # start and seed a local validator, write .localnet/env
cp .localnet/env .env.local
PORT=3001 bun run dev
bun run localnet:down       # stop the validator
```

App checks: `bun run typecheck && bun run test && NEXT_PUBLIC_CLUSTER=localnet bun run build`. The Playwright smoke is `bun run e2e`; it starts its own validator.

## Deploying

Deploy, upgrade and day-to-day steps are in [Deployment and operations](docs/technical-resources/deployment-and-operations.md). In short: the scripts in `scripts/devnet/` compose unsigned Squads proposals and never sign. Two Squads v4 multisigs hold authority: one is the protocol admin, the other is the program's upgrade authority. Multisig members check each proposal locally with `bun run verify-proposal` ([Verify a proposal](docs/security/verify-proposal.md)), then approve and execute it in the Squads app. Every script checks the cluster's genesis hash and refuses mainnet. Mainnet goes through `.github/workflows/release.yml` and the upgrade runbook in [spec section 14.5](docs/spec.md#145-upgrade-runbook).

### Devnet addresses

Devnet runs the v1 devnet program, `GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`. Its accounts, multisigs and deploy-time parameters are recorded in [`deployments/devnet.json`](deployments/devnet.json). [docs/status.md](docs/status.md) says how that program differs from the one on `main`.

## Documentation

Start at [docs/README.md](docs/README.md). Entry pages by reader:

- Rental agency: [docs/for-agencies/README.md](docs/for-agencies/README.md)
- Capital provider: [docs/for-capital-providers/README.md](docs/for-capital-providers/README.md)
- Integrator (client and app): [docs/technical-resources/README.md](docs/technical-resources/README.md)
- Auditor: [docs/security/audit-package/README.md](docs/security/audit-package/README.md)
- Contributor to the docs: [docs/meta/writing-docs.md](docs/meta/writing-docs.md)
- Security policy: [SECURITY.md](SECURITY.md)

## Security

There are no keys in this repository: no keypairs, no secret keys, no private-key environment variables. The client composes transactions and never signs. The pilot app's connected wallet signs, and its server only relays signed transactions. The protocol admin and the upgrade authority are Squads v4 multisigs. Program and deploy keypairs live outside the repo, and `*.json` keypair files are gitignored. `bun run check:no-keys` scans `clients/js/src`, `app/` and `scripts/` for key-handling and signing APIs; the known exceptions (localnet-only tooling, wallet-side signing) are listed in `scripts/no-keys-allowlist.txt`.

The program has had internal reviews ([dated here](docs/reviews/)) and no independent audit. One comes before any outside capital. The demo reserve holds test tokens. To report a vulnerability, see [SECURITY.md](SECURITY.md).

## License

- **Code:** MIT, Copyright (c) 2026 MUTAV. See [LICENSE](LICENSE). Versions up to commit `9c883d5` were published under Apache-2.0 and remain available under those terms.
- **Brand:** the MUTAV name, logo (`app/public/brand/`, from the brand kit) and brand assets are not licensed under MIT.
- **Fonts:** the app uses DM Sans and JetBrains Mono, and the simulator uses Geist, Inter and JetBrains Mono, all under the SIL Open Font License 1.1.

### Acknowledgements

[`solana-foundation/vault`](https://github.com/solana-foundation/vault) (MIT) and [`onre-finance/onre-sol`](https://github.com/onre-finance/onre-sol) (MIT) informed MUTAV's design: the account and authority structure, the async request lifecycle, the mint-extension guard and the upgrade-readiness patterns. No code from either is included. See [docs/provenance.md](docs/provenance.md).
