/**
 * Run folders. Each simulation run is self-contained and named: its own
 * folder outside the repo with its throwaway keys, config, state and log.
 * Nothing is shared between runs and an existing one is never overwritten.
 *
 *   <runs dir>/<name>/config.json   the settings (mode 600: the RPC URL can hold an API key)
 *                     state.json    steps done, timers, reserve indexes
 *                     log.jsonl     one line per check (no key, no RPC URL)
 *                     keys/         throwaway keypairs (mode 700)
 *                     src/          devnet only: the disposable checkout with the run's program ID
 */
import { appendFileSync, chmodSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { isAddress } from "@solana/kit";
import { assertRpcUrl, DEFAULT_RPC, isLocalUrl, type Cluster } from "../../lib/cluster";
import { scaleProblems } from "./amounts";
import { assertOutsideCheckouts } from "./guard";

/** Every throwaway key of a run. The last group are accounts, not actors. */
export const ACTORS = [
  "deployer", "admin", "admin2", "operator", "operator2", "pauser", "pauser2", "guardian1", "guardian2", "guardian3", "guardian4", "rentPayer",
  "capital", "investorA", "investorB", "outsider", "treasuryOwner", "paymentsOwner", "spareOwner", "compliance", "rentCollector", "custodian", "spareKey",
] as const;
export const ACCOUNT_KEYS = ["nonce", "settlementMint", "testMint", "mint9", "mint2022"] as const;
export type Actor = (typeof ACTORS)[number];
export type KeyName = Actor | (typeof ACCOUNT_KEYS)[number];
export const KEY_NAMES: readonly KeyName[] = [...ACTORS, ...ACCOUNT_KEYS];

export type RunConfig = {
  name: string;
  cluster: Cluster;
  url: string;
  programId: string;
  scale: number;
  /** Wallets the sweep pays; without them it refuses. */
  returnBrs?: string;
  returnSol?: string;
  createdAt: string;
};

export type Step = { done?: boolean; pass?: boolean; sig?: string; ix?: string; lastValidBlockHeight?: string };
export type Timer = { due: number; what: string };
export type RunState = {
  /** `<phase>/<step id>` → what happened. */
  steps: Record<string, Step>;
  /** Values a phase fixes once (its reserve index, a product id). */
  values: Record<string, string>;
  phases: Record<string, "started" | "done" | "findings">;
  timers: Record<string, Timer>;
  /** Event replay position per log. */
  events: Record<string, { seq: string; hash: string; sig?: string }>;
  /** Instructions whose wrong signers and durable nonce were already tried, and error names already put on the ledger. */
  probed: string[];
  landed: string[];
};

export type LogLine = {
  run: string; ts: string; phase: string; step: string; row: number; cluster: string; commit: string; exeHash: string; reserve: number | null;
  signerRole: string; ix: string; expect: string; got: string; sig?: string; slot?: string; cu?: number; pass: boolean;
};

export const runsDir = () => process.env.MUTAV_SIM_DIR ?? join(homedir(), ".local", "share", "mutav-sim");

function runPath(name: string, root: string): string {
  if (!/^[a-z0-9][a-z0-9-]{0,40}$/.test(name)) throw new Error(`a run name is lower-case letters, digits and dashes, got "${name}"`);
  return join(root, name);
}

const privateFile = (path: string, data: string) => writeFileSync(path, data, { mode: 0o600 });

export class Run {
  private constructor(readonly dir: string, readonly config: RunConfig, readonly state: RunState) {}

  /** Creates the folder and its keys. `keygen(path)` writes one new keypair and returns its address; it is called once per name. */
  static create(
    o: { name: string; cluster: string; url?: string; scale?: number; returnBrs?: string; returnSol?: string; programId: string | ((keygen: (file: string) => string) => string) },
    keygen: (path: string) => string,
    root = runsDir(),
  ): Run {
    if (o.cluster !== "localnet" && o.cluster !== "devnet") throw new Error(`--cluster must be localnet or devnet, got ${o.cluster}`);
    const scale = o.scale ?? 100;
    const problems = scaleProblems(scale);
    if (problems.length) throw new Error(`scale ${scale} does not work:\n  ${problems.join("\n  ")}`);
    for (const [flag, v] of [["--return-brs", o.returnBrs], ["--return-sol", o.returnSol]] as const) {
      if (v === undefined && o.cluster === "devnet") throw new Error(`${flag} <wallet> is required on devnet: it is where the sweep sends what is left`);
      if (v !== undefined && !isAddress(v)) throw new Error(`${flag} is not an address: ${v}`);
    }
    const url = assertRpcUrl(o.url ?? DEFAULT_RPC[o.cluster], o.cluster);
    const dir = assertOutsideCheckouts(runPath(o.name, root), "run folder");
    if (existsSync(dir)) throw new Error(`run "${o.name}" already exists (${dir}); pick another name: a run is never overwritten`);
    const keys = join(dir, "keys");
    mkdirSync(keys, { recursive: true, mode: 0o700 });
    chmodSync(dir, 0o700);
    chmodSync(keys, 0o700);
    const gen = (file: string) => keygen(join(keys, `${file}.json`));
    for (const k of KEY_NAMES) gen(k);
    const config: RunConfig = {
      name: o.name, cluster: o.cluster, url, scale, createdAt: new Date().toISOString(),
      programId: typeof o.programId === "string" ? o.programId : o.programId(gen),
      ...(o.returnBrs && { returnBrs: o.returnBrs }), ...(o.returnSol && { returnSol: o.returnSol }),
    };
    const run = new Run(dir, config, { steps: {}, values: {}, phases: {}, timers: {}, events: {}, probed: [], landed: [] });
    // Last: a folder without config.json is an interrupted creation, never a run.
    run.save();
    privateFile(join(dir, "config.json"), JSON.stringify(config, null, 2) + "\n");
    return run;
  }

  static load(name: string, root = runsDir()): Run {
    const dir = runPath(name, root);
    const file = join(dir, "config.json");
    if (!existsSync(file)) throw new Error(`no run "${name}" in ${root}; create it with: bun run sim new ${name} --cluster localnet|devnet`);
    const c = JSON.parse(readFileSync(file, "utf8")) as RunConfig;
    if ("confirmCluster" in c) throw new Error(`${file} holds confirmCluster: --confirm-cluster is typed on each devnet command, never stored`);
    if (c.name !== name) throw new Error(`${file} is for run "${c.name}", not "${name}"`);
    if (c.cluster !== "localnet" && c.cluster !== "devnet") throw new Error(`${file}: cluster must be localnet or devnet, got ${c.cluster}`);
    if (!isAddress(c.programId)) throw new Error(`${file}: programId is not an address`);
    const problems = scaleProblems(c.scale);
    if (problems.length) throw new Error(`${file}: ${problems.join("; ")}`);
    assertRpcUrl(c.url, c.cluster);
    return new Run(dir, c, JSON.parse(readFileSync(join(dir, "state.json"), "utf8")) as RunState);
  }

  get keysDir() { return join(this.dir, "keys"); }
  get srcDir() { return join(this.dir, "src"); }
  get logPath() { return join(this.dir, "log.jsonl"); }
  get isLocal() { return isLocalUrl(this.config.url); }

  /** Atomic: a crash leaves the previous state, never half a file. */
  save() {
    const tmp = join(this.dir, "state.json.tmp");
    privateFile(tmp, JSON.stringify(this.state, null, 2) + "\n");
    renameSync(tmp, join(this.dir, "state.json"));
  }

  log(line: LogLine) {
    appendFileSync(this.logPath, JSON.stringify(line) + "\n", { mode: 0o600 });
  }

  readLog(): LogLine[] {
    if (!existsSync(this.logPath)) return [];
    return readFileSync(this.logPath, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l) as LogLine);
  }

  /** Forgets a phase's steps, so it starts again on a new reserve. The log keeps the first attempt. */
  restartPhase(phase: string) {
    for (const group of [this.state.steps, this.state.values, this.state.timers] as Record<string, unknown>[]) for (const k of Object.keys(group)) if (k.startsWith(`${phase}/`)) delete group[k];
    delete this.state.phases[phase];
    this.save();
  }
}
