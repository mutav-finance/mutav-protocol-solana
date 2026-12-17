# Simulation

This page is for whoever runs the full-operation simulation of the MUTAV reserve program, on a local validator or on devnet. The runner goes through every instruction, role, limit and refusal, and checks the chain after each phase.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Run every command in `app/`. Each run has a name and a folder of its own outside the repository, with its throwaway keys, settings, state and log. Runs share nothing, and creating one never overwrites another. Settings come from the run's folder, so later commands take only its name.

## New run on localnet

Build the program with short delays once per program change, then one command does the rest:

```sh
anchor build --ignore-keys -p mutav -- --features short-delays   # at the repository root
cd app
bun run sim rehearse
```

`rehearse` creates the run, starts a validator with an empty ledger and the program loaded, runs every phase, sweeps, stops the validator, and ends with `PASS` or `FAIL`. Its exit code is 0 only for `PASS`. Give it a name (`bun run sim rehearse r1`) to find it again easily; a name can be rehearsed once, because its ledger is gone afterwards. Nothing else may answer on `http://127.0.0.1:8899`; add `--url http://127.0.0.1:<port>` for another port.

Before the Rust suite, build again without the feature ([why](deployment-and-operations.md#the-short-delays-build-localnet-and-devnet-only)).

## New run on devnet

```sh
cd app
bun run sim new d1 --cluster devnet --url <devnet RPC> --return-brs <wallet> --return-sol <wallet>
# send the BRS and SOL it asks for to the address it prints
bun run sim deploy d1 --confirm-cluster devnet
bun run sim run d1 --confirm-cluster devnet
```

`new` makes the keys and a program ID of the run's own, clones the current commit into the run's folder, swaps the ID there, builds the short-delays program and generates its client. The working tree is only read, and it must have no uncommitted change. If the build stops, `bun run sim build d1` does that part again; after a fix in the program, commit it and run `build` and `deploy` again to upgrade in place.

- `--confirm-cluster devnet` is typed on every command that signs. It is never stored.
- The return wallets are where the sweep sends what is left.
- Use an RPC of your own. The public one works, slowly: it allows 10 calls of some methods every 10 seconds.
- The committed program must hold [ADR 0044](https://github.com/mutav-finance/mutav-protocol-solana/pull/213) (a guardian may revoke the operator), or P8 stops at step `27.guardian-rule-guardian`.

## Where runs live

The default is `~/.local/share/mutav-sim/<name>`. Set `MUTAV_SIM_DIR` to use another folder.

**A temporary folder is fine for localnet only.** A devnet run's keys hold BRS, SOL and the upgrade authority of its program. Keep them in a folder the system does not clear, until the sweep is done.

| In the folder | What it is |
|---|---|
| `config.json` | Cluster, RPC, program ID, scale and return wallets |
| `state.json` | Steps done, timers and reserve numbers. Do not edit it. |
| `log.jsonl` | One line per check |
| `report.html` | The report, once made. The only file here meant to be shared |
| `keys/` | Throwaway keys |
| `src/` | Devnet only: the clone the run's commands use |
| `p10/` | The proposals, intents and expected state written for the multisig members |

## What to fund

`new` prints these figures for the run's scale. They are estimates at the default, 1/100 of the [pilot parameters](../reserve-framework/parameters.md); pass `--scale` to `new` to change it. A scale the program's own minimums do not allow is refused with the reason.

| Phase | BRS | SOL | What it runs |
|---|---:|---:|---|
| P1 | 10 | 0.6 | Protocol, products, reserve 0 |
| P11-start | 110 | 0.2 | Starts the timers |
| P2 | 0 | 0.1 | Every parameter, config changes, products |
| P3 | 210 | 0.2 | Deposits and redemptions |
| P4 | 330 | 0.2 | Guarantees and the coverage gate |
| P5 | 260 | 0.2 | Guarantee fees, income, unsolicited money |
| P6 | 630 | 0.2 | Claims |
| P7 | 670 | 0.2 | Halts and an underwater reserve |
| P8 | 260 | 0.2 | Pause, handovers, guardians, destinations |
| P9 | 1,060 | 0.2 | The external slot |
| PF | 0 | 0.2 | Frozen accounts, on a mint the runner creates |
| P10 | 460 | 0.4 | Squads |
| P11 | 0 | 0.2 | The timers that are due |
| P12 | 110 | 0.2 | Reclaim refusals and the last replay |

Each phase hands its BRS back, so the peak is 1,240 BRS, not the sum. Ten BRS stay locked in each of the 11 reserves that use BRS. The program itself takes about 7 SOL of rent, and as much again for a while at each upgrade. Every phase checks the balance before it sends anything.

## Run, stop and resume

```sh
bun run sim run d1 --confirm-cluster devnet           # the next phase
bun run sim run d1 --all --confirm-cluster devnet     # on until something stops it
bun run sim run d1 P6 --confirm-cluster devnet        # this phase
bun run sim run d1 P6 --fresh --confirm-cluster devnet   # this phase from the start, on a new reserve
bun run sim status d1                                 # phases, findings, timers, balances still needed
bun run sim report d1                                 # the run as one HTML file
bun run sim sweep d1 --confirm-cluster devnet         # everything back to the return wallets
```

- **An interrupted phase** goes on from its last step with the same command. A transaction that was sent is looked up first, never sent twice.
- **A step that had to succeed and did not, or a refusal that succeeded,** stops the phase.
- **A refusal with another error than the expected one** is a finding: the phase goes on and ends as `findings`.
- **A phase run again after P10** first puts the run's pauser back, because P10 leaves the seat empty. P11 then skips the check of the expired pauser proposal.
- **`--fresh`** costs another 10 locked BRS. Run P1 only once per run: it sets the protocol up.
- **P12** sweeps at its end when nothing was found. Otherwise run `sweep` when no phase needs another go. After a sweep the run is over: its keys hold nothing.

### P10, with the multisig members

The runner never signs for a member. P10 writes one proposal at a time under `p10/`, prints how to check, approve and execute it, and stops. Run P10 again after the execution: it reads the result on chain and goes on. It asks first that the admin multisig waits at least 60 s and the upgrade multisig 120 s. That is shorter than [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md) asks of a devnet deploy, and allowed only for the simulation's throwaway program. At its end the protocol admin role goes back to the run's key, so that P11, P12 and the sweep need no more proposals. The upgrade authority stays with the upgrade multisig. On localnet the same instructions are checked as exports and sent by the throwaway key.

### P11, over four days

P11-start runs right after P1. Run `bun run sim run d1 P11 --confirm-cluster devnet` whenever `status` shows a timer as due; it checks what is due and leaves the rest.

- The first adjustment must be finalized between 24 and 30 hours after P11-start, and the second one between 24 and 30 hours after its own proposal. A missed first window costs a day: P11 checks the expiry, proposes the adjustment again and waits another 24 hours. A missed second one needs P11-start and P11 again with `--fresh`.
- P11 refuses to run while P10 holds the protocol admin role. Run the 24-hour check before P10 starts, or finish P10 inside the window.
- The last timers start at the end of P10 and take 72 hours.

## Reading the log

One JSON line per check in `log.jsonl`. No key and no RPC URL is written there.

| Field | Meaning |
|---|---|
| `phase`, `step`, `row` | The step's id starts with the row of its instruction in the coverage matrix ([`matrix.ts`](../../app/scripts/sim/matrix.ts)) |
| `signerRole`, `ix` | Who signed, and what |
| `expect`, `got`, `pass` | `ok`, or the exact error name. Checks on state expect `true` |
| `sig`, `slot`, `cu` | The transaction, when it was sent, and its compute units. Refusals are simulated; the first of each error name is also sent |
| `commit`, `exeHash`, `reserve` | What ran, and on which reserve |

```sh
jq -c 'select(.pass | not)' log.jsonl        # findings
jq -r 'select(.row == 44) | [.step, .expect, .got] | @tsv' log.jsonl   # every check of pay_claim
```

Steps named `signer-…` and `durable-nonce` are tried once per instruction, with every role the instruction does not accept. Lines that start with `57.exit-` are the checks after a phase: balances, agency books, coverage, NAV and the event log.

## The report

`bun run sim report <name>` writes `report.html` in the run's folder and prints its path: the verdict, every phase and instruction, the findings and a searchable list of checks. It is one file that loads nothing from elsewhere, so it can be sent as it is. It holds no key and no RPC URL. It can be made at any point of a run, and `rehearse` makes it at the end.

Each check counts with its last result. A failure that passed when the phase was run again is only mentioned in the total; `log.jsonl` keeps every attempt.

## What it does not show

- An unapproved claim payment after the 60-day cooldown, and days leaving the 31-day windows.
- A successful `close_claim_filing` or `close_guarantee_account`: reclaim waits at least 30 days.
- The 24-hour and 48-hour delays of the default build.
- On localnet, everything P11 waits for.

The LiteSVM suite (`tests/`) covers these with a clock it can move.

## Sources

- Runner: [`app/scripts/simulate.ts`](../../app/scripts/simulate.ts), [`app/scripts/sim/`](../../app/scripts/sim/)
- Signing rule: [`CLAUDE.md`](../../CLAUDE.md), [`app/scripts/sim/guard.ts`](../../app/scripts/sim/guard.ts)
