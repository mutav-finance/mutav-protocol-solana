# Status

This page says which MUTAV program runs where. It is for anyone who needs to know whether a statement in these docs is true of what is deployed. It is the only page that says what devnet runs: every other page describes the program on `main` and links here.

Checked against `main` at [`9a2282f`](https://github.com/mutav-finance/mutav-protocol-solana/commit/9a2282f8408eb106e038dcd4a09594d19f62e291) on 2026-12-15.

## Names

Two programs exist. The docs use one name for each.

| Name | What it is |
|---|---|
| **The current program** | The program on the `main` branch of this repository. Every page describes it unless the page says otherwise. |
| **The v1 devnet program** | The older program deployed on devnet: commit `833c114`, tag `v1.0.0-devnet`. |

## What runs where

| Where | What runs | State |
|---|---|---|
| Devnet | The v1 devnet program, ID [`GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`](https://explorer.solana.com/address/GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV?cluster=devnet), deployed 2026-10-12. It has 34 instructions and one `VaultConfig` account for the whole reserve. It was built with `anchor build` under a throwaway program ID and is not a verified build. | Live. A disposable test deploy that holds test tokens. |
| `main` | The current program: 70 instructions, 81 events, 106 errors and 14 account types. Its declared ID in [`lib.rs`](../programs/mutav/src/lib.rs) is `8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9`, kept for the verified release build. | Not deployed under that ID on any cluster. |
| Devnet, simulation | The current program, on the `short-delays` test build, under a throwaway program ID. Used to rehearse the full operation before the freeze. | In progress on 2026-12-15. Temporary, with test tokens. Do not integrate with it. |
| Devnet, redeploy | The current program, on the `short-delays` test build, under a new throwaway program ID. The [specification](spec.md#9-events) names `v2.0.0-devnet` as the tag that freezes its events, errors and account layout. | Pending. |
| Mainnet | Nothing. | See [Path to mainnet](#path-to-mainnet). |
| Pilot app, [reserve.mutav.finance](https://reserve.mutav.finance) | A build of the app on `main`, which uses the 0.4.0 client, pointed at the v1 devnet program. The client cannot read that program ([Client versions](#client-versions)), so the reserve data does not load. Checked 2026-12-15. | Live, without reserve data until the redeploy. |

**Devnet governance.** The upgrade authority and the protocol admin of the v1 devnet program are two Squads v4 multisigs, each 2-of-2. Their time locks are 60 s (protocol admin) and 120 s (upgrade). That is a test exception for this disposable deploy. [ADR 0020](decisions/0020-operator-admin-separation-and-recovery.md) sets 300 s and 3,600 s as the devnet floors, and 24 hours and 7 days for the real pilot.

**The `short-delays` test build.** A build for localnet and devnet tests only. It shortens three program delays to 60 s: the config delay (floor and default), the destination delay and the protocol-admin handover delay ([`constants.rs`](../programs/mutav/src/constants.rs)). No other rule changes. The build embeds the marker `MUTAV_BUILD_FLAVOUR=short-delays`, which the deploy, upgrade, verify, release and watch tooling refuse outside localnet and devnet (#207). The default build keeps a 24 h floor and a 48 h default for the config delay, 48 h for the destination delay and 24 h for the handover delay.

**Addresses and deployed values.** They are recorded in [`deployments/devnet.json`](../deployments/devnet.json) (program, accounts, multisigs, parameters at deploy time) and [`governance/expected-state.devnet.json`](../governance/expected-state.devnet.json) (what the governance watcher expects). The first describes the v1 devnet program. The second is prepared for the redeploy: it keeps the devnet multisigs, and its program-specific values stay unfilled until the redeploy lands. This page does not copy either file.

## Path to mainnet

The plan comes from [ADR 0036, section 11](decisions/0036-lean-generic-guarantee-record-and-lifecycle.md#11-phased-path-and-what-to-freeze-now) and the deployment model in the [audit scope](security/audit-package/scope.md#deployment-model).

- **Mainnet phase 1: a Squads vault holding BRS, without this program.** This is the plan for the pilot. Guarantees, coverage and claims are recorded in MUTAV's app. The rules this program would enforce are enforced by that app and by the multisig members, not on chain. A daily public posting of the book's totals is planned, with a proof each agency can check for its own guarantees. It proves inclusion, not completeness.
- **Before the program reaches mainnet:** the devnet redeploy above, then an external audit of the current program at a frozen commit. The program has had internal reviews only.
- **Mainnet with the audited program**, under the declared ID, from a verified build, at security level L1 of the [baseline](security/baseline.md#l1-capped-pilot-on-mainnet). The phase 1 book is registered in one batch and reconciled per agency.

Mainnet deploys stay gated: each one needs an explicit decision.

## What changed since v1

The current program differs from the v1 devnet program through these pull requests.

- **#187, the layout pass** (ADRs 0033 to 0036 and 0038): segmented reserves, products, agency books, a lean closable guarantee record, a config delay with vetoes, and locked minimum shares.
- **#202** (ADR 0039, ADR 0040): approved claim payments and `veto_approval`; an operator handover waits the config delay.
- **#203**: fixes from a whole-repo audit of the program, the client, the app and the governance tooling.
- **#205** (ADR 0041): every reserve has a settlement asset plus asset slots. Only the settlement asset is live on the pilot reserve.
- **#206**: the `short-delays` test build also shortens the destination and protocol-admin handover delays.
- **#207**: a `short-delays` build embeds the marker `MUTAV_BUILD_FLAVOUR=short-delays`, and the deploy, upgrade, release and watch tooling refuse a build that holds it outside localnet and devnet.
- **#211** (ADR 0041, ADR 0043): other assets can count in NAV, at par, and in the coverage gate, at a haircut. One external holdings slot per reserve is built for assets in custody outside the program. It is inert until its parameters are set, and it needs an external audit before its cap leaves 0. The settlement floor is stored.
- **#213** (ADR 0044): a guardian may also revoke the operator.
- **#214**: a cleanup of the program and its tests, meant to change no behaviour.
- **#215** (ADR 0045): the settlement floor is checked after each redemption fill, on the slot's booked value. It has no effect while the slot is inert. `withdraw_excess_rent` also takes the external slot and the operator-key markers.
- ADR 0042 is accepted and not built.

Deferred and not-built features are listed in [Known limitations](security/known-limitations.md#deferred-features).

## Client versions

| Client | Generated from | Reads |
|---|---|---|
| `@mutav-finance/mutav-protocol-solana` 0.4.0 ([`clients/js/package.json`](../clients/js/package.json)) | The current program | The current program only. Its account layouts and instruction set do not match the v1 devnet program, so it cannot read devnet until the redeploy. |

To read the v1 devnet program, use the client source at tag `v1.0.0-devnet`.
