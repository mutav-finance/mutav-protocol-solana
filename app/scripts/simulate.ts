/**
 * The full-operation simulation of the reserve program, on a local validator
 * or on devnet with a throwaway program. Guide: docs/technical-resources/simulation.md.
 *
 *   bun run sim rehearse [name]                 localnet, start to finish: validator, every phase, stop, PASS or FAIL
 *   bun run sim new <name> --cluster devnet --return-brs <wallet> --return-sol <wallet> [--url <rpc>] [--scale 100]
 *   bun run sim build <name>                    devnet: the throwaway program again (after a failed build, or a fix)
 *   bun run sim deploy <name> --confirm-cluster devnet
 *   bun run sim run <name> [phase] [--all] [--fresh] [--confirm-cluster devnet]
 *   bun run sim status <name>
 *   bun run sim report <name>                   the run as one HTML file, report.html in its folder
 *   bun run sim sweep <name> [--confirm-cluster devnet]
 *
 * Every setting comes from the run's own folder, outside the repo. The one
 * thing typed each time is `--confirm-cluster devnet`. Signing is decided in
 * sim/guard.ts and nowhere else.
 */
import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { createSolanaRpc, type Address } from "@solana/kit";
import { MUTAV_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";
import { programDataAddress } from "../../scripts/devnet/lib/compose";
import { opt, parseArgs, type Args } from "../../scripts/devnet/lib/cli";
import { run as exec } from "../../scripts/devnet/lib/exec";
import { isShortDelaysBuild, programDataHash } from "../../scripts/devnet/lib/hash";
import { assertNoProcess, LocalCluster } from "../../scripts/devnet/lib/local";
import { redactUrl, redactUrls } from "../lib/cluster";
import { keypairSigner, newKeypairFile } from "./lib/local";
import { fillPauserSeat } from "./sim/actions";
import { deploySol, fmt, needs, phaseSol } from "./sim/amounts";
import { ataOf, DEVNET_BRS, held, settlementMint, sweep, topUpSol } from "./sim/bank";
import { buildThrowaway, checkBinary, headCommit } from "./sim/build";
import { Sim, StepFailed, type Keys } from "./sim/engine";
import { guardSigning, REPO_ROOT, type SigningSession } from "./sim/guard";
import { NEEDS_THE_SOAK, NO_SUCCESSFUL_STEP } from "./sim/matrix";
import { PHASES } from "./sim/phases";
import { TimersRunning } from "./sim/phases/soak";
import { WaitingForSigners } from "./sim/phases/squads";
import { writeReport } from "./sim/report";
import { KEY_NAMES, Run, runsDir } from "./sim/run";

const SOL = 1_000_000_000n;
const sol = (lamports: bigint) => (Number(lamports) / 1e9).toFixed(3);
const keyPath = (run: Run, name: string) => join(run.keysDir, `${name}.json`);
const keygen = (path: string) => {
  newKeypairFile(path, exec);
  return exec(["solana-keygen", "pubkey", path], { quiet: true }).trim();
};

// ---------------------------------------------------------------- new, build, deploy

function create(name: string, args: Args): Run {
  const cluster = opt(args, "cluster") ?? "";
  return Run.create(
    {
      name, cluster, url: opt(args, "url"), scale: args.scale === undefined ? undefined : Number(opt(args, "scale")), returnBrs: opt(args, "return-brs"), returnSol: opt(args, "return-sol"),
      // Devnet gets a program of its own; a local validator runs this checkout's.
      programId: cluster === "devnet" ? (gen) => gen("program") : MUTAV_PROGRAM_ADDRESS,
    },
    keygen,
  );
}

async function printFunding(run: Run) {
  const n = needs(run.config.scale);
  const wallet = (await keypairSigner(keyPath(run, "deployer"))).address;
  console.log(`\nWhat each phase needs, at 1/${run.config.scale} of the pilot figures:`);
  console.log("  phase      BRS     SOL   BRS tied up before it");
  for (const p of n.phases) console.log(`  ${p.phase.padEnd(10)} ${fmt(p.brs).padStart(6)}  ${p.sol.toFixed(1)}   ${fmt(p.tiedUp)}`);
  console.log(`  At peak ${fmt(n.peakBrs)} BRS; ${fmt(n.lockedBrs)} stay locked for good, 10 per reserve.`);
  if (run.config.cluster === "localnet") return;
  console.log(`\nSend to ${wallet} on devnet:`);
  console.log(`  BRS  at least ${fmt(n.peakBrs)} (mint ${DEVNET_BRS})`);
  console.log(`  SOL  about ${n.sol.toFixed(1)} for the phases, and about ${deploySol(1_400_000).toFixed(1)} for the program (as much again, for a while, at each upgrade)`);
}

async function newRun(name: string, args: Args) {
  const run = create(name, args);
  console.log(`run "${name}" in ${run.dir}\n  cluster ${run.config.cluster}, RPC ${redactUrl(run.config.url)}, program ${run.config.programId}`);
  await printFunding(run);
  if (run.config.cluster === "localnet") return console.log(`\nNext: bun run sim rehearse ${name}`);
  try {
    buildThrowaway(run);
  } catch (e) {
    console.error(`\nThe build did not finish: ${(e as Error).message}\nThe run and its keys are kept. Try again with: bun run sim build ${name}`);
    process.exit(1);
  }
  console.log(`\nNext, once the wallet above is funded: bun run sim deploy ${name} --confirm-cluster devnet`);
}

/** Hands a devnet command to the run's own checkout, whose client has the run's program ID. Returns false when this is that checkout. */
function handOver(run: Run, argv: string[]): boolean {
  if (run.config.cluster !== "devnet") return false;
  if (!existsSync(join(run.srcDir, "app", "scripts", "simulate.ts")) || !run.state.values["build/hash"]) throw new Error(`the throwaway program is not built; run: bun run sim build ${run.config.name}`);
  if (realpathSync(run.srcDir) === realpathSync(REPO_ROOT)) return false;
  const p = spawnSync("bun", ["--no-env-file", "scripts/simulate.ts", ...argv], { cwd: join(run.srcDir, "app"), stdio: "inherit", env: { ...process.env, MUTAV_SIM_DIR: runsDir() } });
  process.exit(p.status ?? 1);
}

const session = (run: Run, args: Args): Promise<SigningSession> =>
  guardSigning({ cluster: run.config.cluster, url: run.config.url, programId: run.config.programId, keysDir: run.keysDir, confirmCluster: opt(args, "confirm-cluster") });

/** `solana program deploy` with the run's throwaway keys; on a program already there it is an upgrade in place. */
async function deploy(run: Run, args: Args) {
  if (run.config.cluster !== "devnet") throw new Error("a localnet run needs no deploy: `rehearse` starts its validator with the program loaded");
  const s = await session(run, args);
  const hash = checkBinary(REPO_ROOT);
  if (hash !== run.state.values["build/hash"]) throw new Error(`target/deploy/mutav.so is ${hash}, the run was built as ${run.state.values["build/hash"]}; run: bun run sim build ${run.config.name}`);
  const so = join(REPO_ROOT, "target", "deploy", "mutav.so");
  const payer = keyPath(run, "deployer");
  const rpc = createSolanaRpc(s.url);
  const wallet = (await keypairSigner(payer)).address;
  const [has, rent] = [(await rpc.getBalance(wallet).send()).value, await rpc.getMinimumBalanceForRentExemption(BigInt(Bun.file(so).size)).send()];
  if (has < rent + SOL / 10n) throw new Error(`${wallet} holds ${sol(has)} SOL; the deploy needs about ${sol(rent + SOL / 10n)}`);
  console.log(`deploying ${run.config.programId} (executable hash ${hash}), ${sol(rent)} SOL of rent`);
  try {
    exec(["solana", "program", "deploy", so, "--program-id", keyPath(run, "program"), "--keypair", payer, "--upgrade-authority", payer, "--url", s.url, "--commitment", "confirmed"]);
  } catch (e) {
    throw new Error(
      `${redactUrls((e as Error).message)}\nA failed deploy can leave a buffer holding the rent. With RPC_URL set to the run's RPC:\n` +
        `  solana program show --buffers --keypair ${payer} --url "$RPC_URL"\n  solana program close <BUFFER> --keypair ${payer} --url "$RPC_URL"`,
    );
  }
  console.log(`\nNext: bun run sim run ${run.config.name} --confirm-cluster devnet`);
}

// ---------------------------------------------------------------- run

/** The engine on a deployed short-delays program, or why there is none. */
async function open(run: Run, args: Args): Promise<Sim> {
  const s = await session(run, args);
  const missing = KEY_NAMES.filter((k) => !existsSync(keyPath(run, k)));
  if (missing.length) throw new Error(`the run's keys are incomplete (${missing.join(", ")}): its accounts cannot be reached without them`);
  const keys = Object.fromEntries(await Promise.all(KEY_NAMES.map(async (k) => [k, await keypairSigner(keyPath(run, k))]))) as Keys;
  const probe = new Sim(s, run, keys, { commit: "", exeHash: "" });
  const data = (await probe.account(await programDataAddress(MUTAV_PROGRAM_ADDRESS)))?.data;
  if (!data) throw new Error(`${run.config.programId} is not deployed; run: bun run sim deploy ${run.config.name} --confirm-cluster devnet`);
  if (!isShortDelaysBuild(data)) throw new Error(`${run.config.programId} is not a short-delays build`);
  return new Sim(s, run, keys, { commit: run.state.values["build/commit"] ?? headCommit(), exeHash: programDataHash(data) });
}

type Outcome = "done" | "findings" | "failed" | "waiting";

async function runPhase(sim: Sim, name: string): Promise<Outcome> {
  const { run } = sim;
  const { state, config } = run;
  const phase = PHASES.find(([n]) => n === name)!;
  if (name !== "P1" && !["done", "findings"].includes(state.phases.P1 ?? "")) throw new Error("P1 comes first: it sets the protocol up");
  sim.phase = name;
  sim.reserve = null;
  console.log(`\n== ${name}: ${phase[1]}`);

  // Before anything is sent: is there enough to finish the phase?
  const bank = sim.keys.deployer.address;
  const lamports = (await sim.account(bank))?.lamports ?? 0n;
  if (lamports < BigInt(Math.round(phaseSol(name) * 1e9))) throw new Error(`${bank} holds ${sol(lamports)} SOL; ${name} needs ${phaseSol(name)}`);
  if (!(config.cluster === "localnet" && name === "P1")) {
    const want = needs(config.scale).phases.find((p) => p.phase === name)!.brs;
    const has = await held(sim, settlementMint(sim));
    // A phase taken up again has part of its BRS in its reserve already.
    if (has < want && state.phases[name] !== "started") throw new Error(`the run's wallets hold ${fmt(has)} BRS; ${name} needs ${fmt(want)}. Send the rest to ${bank} (token account ${await ataOf(bank, settlementMint(sim))})`);
  }
  state.phases[name] = "started";
  run.save();
  try {
    await topUpSol(sim);
    if (isClosed(run, "P10") && !["P10", "P11"].includes(name)) await fillPauserSeat(sim);
    await phase[2](sim);
  } catch (e) {
    if (e instanceof WaitingForSigners || e instanceof TimersRunning) {
      console.log(`\n${redactUrls(e.message)}`);
      return "waiting";
    }
    if (!(e instanceof StepFailed)) throw e;
    console.error(`\n${name} stopped: ${redactUrls(e.message)}\nIts steps so far are kept: run it again to go on from here, or with --fresh to start it over on a new reserve.`);
    return "failed";
  }
  const wrong = Object.entries(state.steps).filter(([k, s]) => k.startsWith(`${name}/`) && s.pass === false);
  state.phases[name] = wrong.length ? "findings" : "done";
  run.save();
  console.log(`== ${name}: ${wrong.length ? `${wrong.length} finding(s): ${wrong.map(([k]) => k).join(", ")}` : "done"}`);
  return wrong.length ? "findings" : "done";
}

const isClosed = (run: Run, name: string) => ["done", "findings"].includes(run.state.phases[name] ?? "");
const nextPhase = (run: Run) => PHASES.map(([n]) => n).find((n) => !isClosed(run, n));

async function sweepRun(sim: Sim) {
  const { returnBrs, returnSol } = sim.run.config;
  if (!returnBrs || !returnSol) throw new Error("this run has no return wallets (--return-brs and --return-sol when it was created): nothing to sweep to");
  sim.phase = "sweep";
  console.log(`\n== sweep: BRS to ${returnBrs}, SOL to ${returnSol}`);
  await sweep(sim, { returnBrs: returnBrs as Address, returnSol: returnSol as Address });
  sim.run.state.values["sweep/done"] = new Date().toISOString();
  sim.run.save();
}

async function runCommand(run: Run, phase: string | undefined, args: Args): Promise<Outcome> {
  if (phase && !PHASES.some(([n]) => n === phase)) throw new Error(`no phase ${phase}; the phases are ${PHASES.map(([n]) => n).join(", ")}`);
  if (args.fresh && !phase) throw new Error("--fresh needs the phase to start over");
  const sim = await open(run, args);
  if (args.fresh) run.restartPhase(phase!);
  let outcome: Outcome = "done";
  let findings = false;
  for (let name = phase ?? nextPhase(run); name; name = args.all && !phase ? nextPhase(run) : undefined) {
    outcome = await runPhase(sim, name);
    findings ||= outcome === "findings";
    if (outcome === "failed" || outcome === "waiting") return outcome;
    // The end of the run: send the money back, unless a finding may need another go.
    if (name === "P12") {
      if (!findings && run.config.returnBrs && run.config.returnSol) await sweepRun(sim);
      else console.log(`\nWhen no phase needs another run: bun run sim sweep ${run.config.name}${run.config.cluster === "devnet" ? " --confirm-cluster devnet" : ""}`);
    }
  }
  const next = nextPhase(run);
  if (next && !args.all) console.log(`\nNext phase: ${next}. Run the same command again, or with --all to go on until something stops it.`);
  return findings ? "findings" : outcome;
}

// ---------------------------------------------------------------- status

async function status(run: Run) {
  const { config, state } = run;
  console.log(`run "${config.name}" (${run.dir})\n  ${config.cluster}, RPC ${redactUrl(config.url)}, program ${config.programId}, scale 1/${config.scale}`);
  if (state.values["build/commit"]) console.log(`  built from ${state.values["build/commit"]}, executable hash ${state.values["build/hash"]}`);
  console.log("\nPhases");
  for (const [name, title] of PHASES) console.log(`  ${(state.phases[name] ?? "-").padEnd(9)} ${name.padEnd(10)} ${title}`);

  const findings = run.readLog().filter((l) => !l.pass);
  console.log(`\nFindings: ${findings.length || "none"}`);
  for (const f of findings) console.log(`  ${f.ts}  ${f.phase}/${f.step}  ${f.ix}: expected ${f.expect}, got ${f.got}${f.sig ? `  ${f.sig}` : ""}`);

  const now = Date.now() / 1000;
  const timers = Object.values(state.timers).sort((a, b) => a.due - b.due);
  if (timers.length) console.log("\nTimers");
  for (const t of timers) console.log(`  ${new Date(t.due * 1000).toISOString()}  ${t.due <= now ? "DUE" : `in ${((t.due - now) / 3600).toFixed(1)} h`}  ${t.what}`);

  const left = Sim.uncovered(run);
  console.log(`\nInstructions with no landed step yet: ${left.length ? left.join(", ") : "none"}`);

  const next = needs(config.scale).phases.filter((p) => !isClosed(run, p.phase));
  const wallet = (await keypairSigner(keyPath(run, "deployer"))).address;
  console.log(`\nBalances of ${wallet}`);
  try {
    const rpc = createSolanaRpc(config.url);
    const mint = config.cluster === "devnet" ? DEVNET_BRS : (await keypairSigner(keyPath(run, "settlementMint"))).address;
    const lamports = (await rpc.getBalance(wallet).send()).value;
    const brs = await rpc.getTokenAccountBalance(await ataOf(wallet, mint)).send().then((r) => BigInt(r.value.amount), () => 0n);
    const most = next.reduce((m, p) => (p.brs > m ? p.brs : m), 0n);
    console.log(`  BRS ${fmt(brs)}; the largest phase left needs ${fmt(most)}${brs < most ? `, ${fmt(most - brs)} short` : ""}`);
    console.log(`  SOL ${sol(lamports)}; the phases left need about ${next.reduce((t, p) => t + p.sol, 0).toFixed(1)}`);
  } catch (e) {
    console.log(`  not read: ${redactUrls((e as Error).message)}`);
  }
}

// ---------------------------------------------------------------- the localnet rehearsal

async function rehearse(name: string, args: Args) {
  // Checked before a run is created, so a missing build leaves nothing behind.
  const hash = checkBinary(REPO_ROOT);
  const existing = existsSync(join(runsDir(), name, "config.json"));
  const run = existing ? Run.load(name) : create(name, { ...args, cluster: "localnet" });
  if (run.config.cluster !== "localnet") throw new Error(`run "${name}" is for ${run.config.cluster}; rehearse is for localnet`);
  if (Object.keys(run.state.phases).length) throw new Error(`run "${name}" has started already, and its ledger is gone; pick another name`);
  const { port } = new URL(run.config.url);
  const answers = await fetch(run.config.url, { method: "POST", headers: { "content-type": "application/json" }, body: '{"jsonrpc":"2.0","id":1,"method":"getHealth"}', signal: AbortSignal.timeout(1_000) }).then(() => true, () => false);
  if (answers) throw new Error(`something already answers on ${run.config.url}; stop it, or create the run with --url http://127.0.0.1:<port>`);
  const deployer = (await keypairSigner(keyPath(run, "deployer"))).address;
  const p = Number(port);
  console.log(`rehearsal "${name}" in ${run.dir}\nprogram ${MUTAV_PROGRAM_ADDRESS}, executable hash ${hash}`);
  const validator = new LocalCluster(
    run.config.url,
    [
      "solana-test-validator", "--ledger", join(run.dir, "ledger"), "--reset", "--quiet", "--bind-address", "127.0.0.1", "--rpc-port", String(p), "--faucet-port", String(p + 1001),
      "--gossip-port", String(p + 2), "--dynamic-port-range", `${p + 3}-${p + 40}`, "--mint", deployer,
      // The replay at the end reads every transaction of the run: keep them all.
      "--limit-ledger-size", "50000000",
      "--upgradeable-program", MUTAV_PROGRAM_ADDRESS, join(REPO_ROOT, "target", "deploy", "mutav.so"), deployer,
    ],
    join(run.dir, "validator.log"),
  );
  let verdict = "FAIL: it did not finish";
  try {
    await validator.start();
    const outcome = await runCommand(run, undefined, { all: true });
    const open = PHASES.map(([n]) => n).filter((n) => run.state.phases[n] !== "done");
    const left = Sim.uncovered(run).filter((n) => !(n in NO_SUCCESSFUL_STEP) && !NEEDS_THE_SOAK.includes(n));
    if (outcome === "done" && !open.length && !left.length) {
      const back = keygen(keyPath(run, "return-wallet")) as Address;
      await sweep(await openLocal(run), { returnBrs: back, returnSol: back });
      verdict = "PASS";
    } else verdict = `FAIL: ${[open.length && `not done: ${open.join(", ")}`, left.length && `no landed step: ${left.join(", ")}`].filter(Boolean).join("; ") || outcome}`;
  } catch (e) {
    verdict = `FAIL: ${redactUrls((e as Error).message)}`;
  } finally {
    await validator.stop();
    assertNoProcess(`solana-test-validator.*--rpc-port ${p}`);
  }
  console.log(`\n${verdict}\nreport: ${writeReport(run, PHASES)}\nlog: ${run.logPath}\nvalidator log: ${join(run.dir, "validator.log")}`);
  process.exit(verdict === "PASS" ? 0 : 1);
}
const openLocal = (run: Run) => open(run, {});

// ---------------------------------------------------------------- command line

const USAGE = "usage: bun run sim new|build|deploy|run|status|report|sweep|rehearse <name> …  (docs/technical-resources/simulation.md)";

export async function main(argv: string[]) {
  const flagAt = argv.findIndex((a) => a.startsWith("--"));
  const [cmd, name, phase, extra] = flagAt < 0 ? argv : argv.slice(0, flagAt);
  const args = parseArgs(flagAt < 0 ? [] : argv.slice(flagAt));
  if (cmd === "rehearse") return rehearse(name ?? `rehearsal-${new Date().toISOString().slice(0, 16).replace(/[-:]/g, "").toLowerCase()}`, args);
  if (!cmd || !name || extra || (phase && cmd !== "run")) throw new Error(USAGE);
  if (cmd === "new") return newRun(name, args);
  const run = Run.load(name);
  if (cmd === "status") return status(run);
  if (cmd === "report") return console.log(writeReport(run, PHASES));
  if (cmd === "build") {
    if (run.config.cluster !== "devnet") throw new Error("only a devnet run has a program of its own to build");
    buildThrowaway(run);
    return console.log(`\nNext: bun run sim deploy ${name} --confirm-cluster devnet`);
  }
  if (!["deploy", "run", "sweep"].includes(cmd)) throw new Error(USAGE);
  // Refused here too, before the other checkout starts: these are the commands that sign.
  if (run.config.cluster === "devnet" && opt(args, "confirm-cluster") !== "devnet") throw new Error(`"${cmd}" signs on devnet: add --confirm-cluster devnet`);
  handOver(run, argv);
  if (cmd === "deploy") return deploy(run, args);
  if (cmd === "sweep") return sweepRun(await open(run, args));
  const outcome = await runCommand(run, phase, args);
  if (outcome === "failed" || outcome === "findings") process.exit(1);
}

if (import.meta.main) {
  await main(process.argv.slice(2)).catch((e: Error) => {
    console.error(redactUrls(e.message));
    process.exit(1);
  });
}
