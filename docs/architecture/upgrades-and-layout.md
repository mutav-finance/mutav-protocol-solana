# Upgrades and layout

This page says who can change the program and its settings, what the account layout reset of 2026-12 means, when the layout freezes, and how to tell a test build from a release build. It is for auditors and integrators.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

It does not restate the layout rules or the release steps. The rules are in [spec section 14.2](../spec.md#142-padding-and-version). The steps are in [Deployment and operations](../technical-resources/deployment-and-operations.md) and [spec section 14.5](../spec.md#145-upgrade-runbook).

## Two multisigs

Authority is split across two Squads v4 multisigs.

| Multisig | Holds | What it can change |
|---|---|---|
| **Upgrade multisig** | The program's upgrade authority | The program itself: every rule, constant and account layout. It also signs `initialize_protocol`, once, which is why nobody else can create the `ProtocolConfig` first |
| **Protocol admin multisig** | `ProtocolConfig.admin` | Settings inside the bounds the program fixes: reserves, products, limits, destinations, role keys, capital fills, claim approvals, unsolicited money |

Why two:

- Day-to-day work, such as filling a queue or approving a claim amount, needs a short wait.
- Replacing the program needs a long wait, so holders and observers can react before it executes.

What the protocol admin cannot change, because only an upgrade can:

- the program's constants, such as the floors and ceilings of every delay and ratio ([Configuration and reference](../technical-resources/configuration-and-reference.md));
- a reserve's settlement asset and share mint, which are fixed at `init_reserve`;
- the fixed set of places money can go ([Money flows](money-flows.md)).

On top of each multisig's own time lock, the program enforces its own delays on loosening changes, destinations and handovers, with vetoes by the pauser and the guardians ([State machines](state-machines.md#configuration-change-pendingconfigchange)). Members, thresholds and time locks are in [Governance and keys](../security/governance-and-keys.md). A pause is not time-locked and does not stop an upgrade.

## The layout reset

The layout pass (#187, ADRs 0033 to 0036 and 0038) replaced the first account layout. It was allowed only because the current program ships under a **new program ID** with no live accounts ([spec section 14.2](../spec.md#142-padding-and-version)).

What that means:

- **Nothing was migrated.** Accounts of the v1 devnet program belong to a different program ID. The current program cannot read them, and the current client cannot decode them ([Status](../status.md#client-versions)).
- **The single config account became two kinds.** One `ProtocolConfig` for the protocol and one `ReserveConfig` per reserve. Products, agency books and closable guarantee and filing records are new ([Accounts](accounts.md)).
- **The layout version is 1 again** on the new program ID (`PROGRAM_LAYOUT_VERSION`).
- **Seeds changed.** The seed `config` is retired with `agency`, `payout` and `holder`: no account may ever use them again, so an old client can never address a new account by mistake.

## The freeze

Until the `v2.0.0-devnet` tag, the current program's account layout, events and errors are free to change. From that tag they are frozen:

| What | From the tag | Rule |
|---|---|---|
| Account layout | Every change is a field carved from reserved bytes, or a new account | [Spec section 14.2](../spec.md#142-padding-and-version) |
| Events | Append-only. An existing event never changes its fields | [Spec section 9](../spec.md#9-events) |
| Errors | Append-only, numbered from 6000 in enum order | [Spec section 10](../spec.md#10-errors) |
| Instructions and the client | An existing instruction keeps its arguments and accounts | [Spec section 14.4](../spec.md#144-client-and-idl-compatibility) |

The tag goes with the devnet redeploy of the current program, which is pending ([Status](../status.md#what-runs-where)).

No layout question is open in the [register](../meta/open-questions.md#lean-guarantee-registry-adr-0036-proposed) before that tag. The last one, a hash chain per agency book, is decided: it is not built (founder decision, 2026-12-15). The reserve-wide event sequence and hash on `VaultState` stay the check. A per-book chain can be carved later from the reserved bytes of `AgencyBook`, and would cover only the events after that upgrade.

Three accounts depart from the general layout rules. An auditor should read them with that in mind:

- `PendingConfigChange` holds a variable-length list of parameters, each an enum with data, and has no reserved bytes. It is transient: it is created by a proposal and closed when the change is applied or dropped.
- `PendingAdjustment` is transient too and has no reserved bytes.
- `ProtocolConfig` and `VaultState` have fields after their reserved bytes: the compliance account fields, and the event sequence and event hash. They were appended there so the reserved bytes kept their size.

Sizes and reserved bytes per account are in [Accounts](accounts.md). The planned use of each account's reserved bytes is in the table of spec section 14.2. Features that are designed and not built are in [Known limitations](../security/known-limitations.md).

## The `short-delays` test build

The program has a cargo feature, `short-delays`, for localnet and devnet tests only. It shortens three delays to 60 s and changes no other rule ([`constants.rs`](../../programs/mutav/src/constants.rs)):

| Delay | Default build | `short-delays` build |
|---|---|---|
| Config delay: the program's floor, and the value `initialize_protocol` writes | 24 h and 48 h | 60 s and 60 s |
| Destination delay | 48 h | 60 s |
| Protocol-admin handover delay | 24 h | 60 s |

How to tell the builds apart:

- **By the executable hash.** The two builds are different binaries, so they hash differently. A verifier reproduces the build from the tagged commit and compares its hash with the deployed program's ([Verify a proposal](../security/verify-proposal.md)).
- **By one field.** `ProtocolConfig.config_delay_secs` reads 60 on a `short-delays` deploy. The default build refuses any value below 86,400.
- **By the build-flavour marker.** Only a `short-delays` build embeds the string `MUTAV_BUILD_FLAVOUR=short-delays` (a static no instruction reads). The deploy, upgrade, verify, release and watch tooling scan the binary or the deployed ProgramData for it and refuse it outside localnet and devnet (#207). The marker catches the wrong build, not a forged one: the hash comparison stays the gate. The destination and handover delays have no field on chain.

Build commands and what each tool checks are in [Deployment and operations](../technical-resources/deployment-and-operations.md).

## Sources

- [Specification](../spec.md): sections 9, 10 and 14.
- Delays and the feature: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs), [`programs/mutav/Cargo.toml`](../../programs/mutav/Cargo.toml).
- Transient accounts: [`state/pending_config.rs`](../../programs/mutav/src/state/pending_config.rs), [`state/guarantee.rs`](../../programs/mutav/src/state/guarantee.rs).
- Appended fields: [`state/protocol.rs`](../../programs/mutav/src/state/protocol.rs), [`state/state.rs`](../../programs/mutav/src/state/state.rs).
- Release: [`.github/workflows/release.yml`](../../.github/workflows/release.yml).
