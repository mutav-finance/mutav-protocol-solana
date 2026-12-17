/**
 * The simulation engine: signs, sends and checks one step at a time.
 *
 * - `ok` sends a transaction that must land; `refused` simulates one that must
 *   fail with an exact error name. The first time an error name shows up it is
 *   also sent without preflight, so the failure is on the ledger.
 * - The first `ok` of each instruction also tries it with every actor its gate
 *   does not name (`Unauthorized`) and, when it takes the instructions sysvar,
 *   behind a durable-nonce advance (`DurableNonceRefused`).
 * - Every step is recorded in the run's state before and after it is sent, so
 *   a phase started again skips what landed and never sends a step twice.
 *
 * Built only from a `SigningSession` (guard.ts).
 */
import {
  appendTransactionMessageInstructions, compileTransaction, createDefaultRpcTransport, createSolanaRpcFromTransport, createTransactionMessage,
  getBase64EncodedWireTransaction, getSignatureFromTransaction, isSignerRole, isSolanaError, isWritableRole, pipe, setTransactionMessageFeePayer, setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash, signTransactionMessageWithSigners, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_MIN_CONTEXT_SLOT_NOT_REACHED,
  type AccountRole, type Address, type Commitment, type Instruction, type KeyPairSigner, type Rpc, type RpcTransport, type Signature, type SolanaRpcApi,
} from "@solana/kit";
import * as client from "@mutav-finance/mutav-protocol-solana";
import { identifyMutavInstruction, MUTAV_PROGRAM_ADDRESS, MutavInstruction } from "@mutav-finance/mutav-protocol-solana";
import { setComputeUnitLimitInstruction } from "../../../scripts/devnet/lib/compute";
import { redactUrls } from "../../lib/cluster";
import { isRateLimited, isUpstreamError, retryingTransport, schedulerFor } from "../../lib/server/rpc-retry";
import { amounts, type Amounts } from "./amounts";
import type { SigningSession } from "./guard";
import { MATRIX, type InstructionName } from "./matrix";
import type { Actor, KeyName, Run, Step } from "./run";
import { advanceNonce, transferSol } from "./token-ix";

export type SimRpc = Rpc<SolanaRpcApi>;
export type Keys = Record<KeyName, KeyPairSigner>;
export type Ixs = Instruction | Instruction[];
type Build = () => Ixs | Promise<Ixs>;
type SimResult = { got: string; cu: number; logs: readonly string[] };
export type Clock = { now: () => number; sleep: (ms: number) => Promise<void> };

const INSTRUCTIONS_SYSVAR = "Sysvar1nstructions1111111111111111111111111";
const CLOCK_SYSVAR = "SysvarC1ock11111111111111111111111111111111" as Address;
const COMPUTE_UNITS = 1_000_000;

/** A step that had to land did not: the phase stops here, and starts again from this step. */
export class StepFailed extends Error {
  override name = "StepFailed";
}

/** MUTAV's error names, from the client's `MUTAV_ERROR__SNAKE_CASE` constants. */
export const MUTAV_ERRORS: Record<number, string> = Object.fromEntries(
  Object.entries(client).flatMap(([k, v]) => (k.startsWith("MUTAV_ERROR__") && typeof v === "number" ? [[v, k.slice(13).toLowerCase().replace(/(^|_)([a-z])/g, (_, __, c: string) => c.toUpperCase())]] : [])),
);
const ANCHOR_ERRORS: Record<number, string> = { 2006: "ConstraintSeeds", 2012: "ConstraintAddress", 2014: "ConstraintTokenMint", 2015: "ConstraintTokenOwner", 3007: "AccountOwnedByWrongProgram", 3012: "AccountNotInitialized" };
const TOKEN_ERRORS: Record<number, string> = { 1: "TokenInsufficientFunds", 4: "TokenOwnerMismatch", 17: "TokenAccountFrozen" };

/** The name of a transaction error: a MUTAV or Anchor error, `AlreadyInUse` and `NotEnoughSol` (System, custom 0 and 1), or a token program one. */
export function errorName(err: unknown, logs: readonly string[] = []): string {
  if (err === null || err === undefined) return "ok";
  const custom = (err as { InstructionError?: [unknown, { Custom?: number | bigint }] }).InstructionError?.[1]?.Custom;
  if (custom === undefined) return JSON.stringify(err, (_, v) => (typeof v === "bigint" ? v.toString() : v));
  const code = Number(custom);
  if (MUTAV_ERRORS[code]) return MUTAV_ERRORS[code];
  if (ANCHOR_ERRORS[code]) return ANCHOR_ERRORS[code];
  // The innermost program fails first: its line comes before its callers'.
  const program = logs.map((l) => /^Program (\w+) failed/.exec(l)?.[1]).find(Boolean) ?? "";
  if (program === "11111111111111111111111111111111" && code === 0) return "AlreadyInUse";
  if (program === "11111111111111111111111111111111" && code === 1) return "NotEnoughSol";
  if (program.startsWith("Token") && TOKEN_ERRORS[code]) return TOKEN_ERRORS[code];
  return `Custom(${code})${program ? ` from ${program}` : ""}`;
}

export const instructionName = (ix: Instruction): InstructionName | null =>
  ix.programAddress === MUTAV_PROGRAM_ADDRESS && ix.data ? (MutavInstruction[identifyMutavInstruction(ix.data)] as InstructionName) : null;

/** The 35 instructions that refuse a durable nonce are the ones that read the instructions sysvar. */
export const takesInstructionsSysvar = (ix: Instruction) => ix.accounts?.some((m) => m.address === INSTRUCTIONS_SYSVAR) ?? false;

/** Bun's own network errors: some carry the reason in `code` only. */
const isDropped = (e: unknown) => /ECONNRESET|ETIMEDOUT|ECONNREFUSED|ENOTFOUND|EPIPE|ConnectionClosed|ConnectionRefused|FailedToOpenSocket|closed unexpectedly|unable to connect|timed out/i.test(`${(e as { code?: unknown }).code ?? ""} ${(e as Error).message ?? ""}`);

/**
 * `transport` that outlives a dropped connection: a run takes hours, and one
 * blip must not end a phase. Safe for every call the engine makes: a
 * transaction sent twice has one signature and lands once. Rate limits have
 * their own retry inside it.
 */
export function steadyTransport(transport: RpcTransport, sleep: (ms: number) => Promise<void>, attempts = 8): RpcTransport {
  return (async (request: Parameters<RpcTransport>[0]) => {
    for (let i = 1; ; i++) {
      try {
        return await transport(request);
      } catch (e) {
        if (i >= attempts || isRateLimited(e) || !(isUpstreamError(e) || isDropped(e))) throw e;
        await sleep(Math.min(15_000, 500 * 2 ** i));
      }
    }
  }) as RpcTransport;
}

/**
 * `ix` with `from`'s signatures moved to `to`. For simulations only: the result
 * holds no signer. When `from` signs twice, as the role (read-only) and as the
 * rent payer (writable), only the role moves: a poor wallet would fail on the
 * rent, which `init` takes before the program checks the role.
 */
export function resign(ix: Instruction, from: Address, to: Address): Instruction {
  const signs = ix.accounts?.filter((m) => m.address === from && isSignerRole(m.role)) ?? [];
  const role = signs.some((m) => !isWritableRole(m.role)) && signs.some((m) => isWritableRole(m.role));
  const moves = (m: { address: string; role: AccountRole }) => m.address === from && isSignerRole(m.role) && !(role && isWritableRole(m.role));
  return { ...ix, accounts: ix.accounts?.map((m) => ({ address: moves(m) ? to : m.address, role: m.role })) } as Instruction;
}

export class Sim {
  readonly rpc: SimRpc;
  readonly amounts: Amounts;
  phase = "";
  reserve: number | null = null;
  private lastSlot = 0n;

  constructor(
    readonly session: SigningSession,
    readonly run: Run,
    readonly keys: Keys,
    readonly meta: { commit: string; exeHash: string },
    o: { rpc?: SimRpc; clock?: Clock } = {},
  ) {
    if (session.programId !== MUTAV_PROGRAM_ADDRESS || run.config.programId !== MUTAV_PROGRAM_ADDRESS) {
      throw new Error(`this checkout's client is for ${MUTAV_PROGRAM_ADDRESS}, the run for ${run.config.programId}`);
    }
    // Phases run one call at a time, so a long rate-limit wait is better than a failed step.
    const patient = { retries: 8, baseMs: 500, maxDelayMs: 12_000, budgetMs: 60_000 };
    this.clock = o.clock ?? { now: Date.now, sleep: (ms) => new Promise((r) => setTimeout(r, ms)) };
    const transport = retryingTransport(createDefaultRpcTransport({ url: session.url }), { ...patient, scheduler: schedulerFor(session.url) });
    this.rpc = o.rpc ?? (createSolanaRpcFromTransport(steadyTransport(transport, this.clock.sleep)) as SimRpc);
    this.amounts = amounts(run.config.scale);
  }
  readonly clock: Clock;

  say(msg: string) {
    console.log(redactUrls(msg));
  }

  // ------------------------------------------------------------ reads

  /** Runs a read at `confirmed`, no older than the last transaction that landed; waits for a node that lags. */
  async read<T>(fn: (o: { commitment: Commitment; minContextSlot?: bigint }) => Promise<T>): Promise<T> {
    for (let i = 0; ; i++) {
      try {
        return await fn({ commitment: "confirmed", ...(this.lastSlot && { minContextSlot: this.lastSlot }) });
      } catch (e) {
        if (!isSolanaError(e, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_MIN_CONTEXT_SLOT_NOT_REACHED) || i >= 40) throw e;
        await this.clock.sleep(500);
      }
    }
  }

  async account(a: Address): Promise<{ owner: Address; data: Uint8Array; lamports: bigint } | null> {
    const { value } = await this.read((o) => this.rpc.getAccountInfo(a, { ...o, encoding: "base64" }).send());
    return value && { owner: value.owner, data: new Uint8Array(Buffer.from(value.data[0], "base64")), lamports: value.lamports };
  }

  /** The cluster's clock: what the program compares a ready time with. */
  async chainNow(): Promise<bigint> {
    const c = await this.account(CLOCK_SYSVAR);
    if (!c) throw new Error("the Clock sysvar is missing");
    return Buffer.from(c.data).readBigInt64LE(32);
  }

  /**
   * Waits for a slot after the last transaction that landed. A refresh counts
   * for its whole slot, so a `RefreshRequired` tried in that slot would pass.
   */
  private async nextSlot() {
    while ((await this.rpc.getSlot({ commitment: "confirmed" }).send()) <= this.lastSlot) await this.clock.sleep(200);
  }

  /** Waits until the cluster's clock is past `ts`. */
  async until(ts: bigint, why: string) {
    let now = await this.chainNow();
    if (now > ts) return;
    this.say(`    waiting ${ts - now + 1n} s: ${why}`);
    const deadline = this.clock.now() + (Number(ts - now) + 180) * 1000;
    while (now <= ts) {
      if (this.clock.now() > deadline) throw new Error(`the cluster's clock did not reach ${ts} (${why})`);
      await this.clock.sleep(Math.min(30_000, Math.max(1_000, Number(ts - now) * 1000)));
      now = await this.chainNow();
    }
  }

  // ------------------------------------------------------------ transactions

  private async message(ixs: Instruction[]) {
    const { value } = await this.read((o) => this.rpc.getLatestBlockhash(o).send());
    return pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageLifetimeUsingBlockhash(value, m), (m) => appendTransactionMessageInstructions(ixs, m));
  }

  /** Simulates without signatures, so any address can stand as a signer. */
  async simulate(feePayer: Address, ixs: Instruction[]): Promise<SimResult> {
    const wire = getBase64EncodedWireTransaction(compileTransaction(setTransactionMessageFeePayer(feePayer, await this.message(ixs))));
    const { value } = await this.read((o) => this.rpc.simulateTransaction(wire, { ...o, encoding: "base64", sigVerify: false, replaceRecentBlockhash: true }).send());
    return { got: errorName(value.err, value.logs ?? []), cu: Number(value.unitsConsumed ?? 0), logs: value.logs ?? [] };
  }

  /** Signs, sends without preflight and waits for `confirmed`. `onSent` runs between signing and sending. */
  private async send(feePayer: KeyPairSigner, ixs: Instruction[], onSent: (s: Step) => void = () => {}) {
    const tx = await signTransactionMessageWithSigners(setTransactionMessageFeePayerSigner(feePayer, await this.message(ixs)));
    const sig = getSignatureFromTransaction(tx);
    const lastValidBlockHeight = tx.lifetimeConstraint as { lastValidBlockHeight?: bigint };
    const step: Step = { sig, lastValidBlockHeight: String(lastValidBlockHeight.lastValidBlockHeight ?? 0n) };
    onSent(step);
    return { sig, ...(await this.settle(step, getBase64EncodedWireTransaction(tx))) };
  }

  /** The outcome of a sent transaction, re-sending `wire` until it lands; `expired` when it never did. */
  private async settle(step: Step, wire?: ReturnType<typeof getBase64EncodedWireTransaction>): Promise<{ got: string; slot: string }> {
    for (;;) {
      if (wire) await this.rpc.sendTransaction(wire, { encoding: "base64", skipPreflight: true }).send().catch((e: Error) => this.say(`    send: ${e.message}`));
      for (let i = 0; i < 4; i++) {
        await this.clock.sleep(this.session.cluster === "devnet" ? 1_000 : 400);
        const { value } = await this.rpc.getSignatureStatuses([step.sig as Signature], { searchTransactionHistory: true }).send();
        const s = value[0];
        if (s && (s.err || s.confirmationStatus === "confirmed" || s.confirmationStatus === "finalized")) {
          if (s.slot > this.lastSlot) this.lastSlot = s.slot;
          return { got: errorName(s.err), slot: String(s.slot) };
        }
      }
      const height = await this.rpc.getBlockHeight({ commitment: "confirmed" }).send();
      if (height > BigInt(step.lastValidBlockHeight ?? 0)) return { got: "expired", slot: "0" };
    }
  }

  /** Sends outside the matrix (funding, token accounts, wind-down): not recorded as a step, so it must be safe to repeat. */
  async act(what: string, signer: KeyName, ixs: Ixs, o: { tolerate?: boolean } = {}): Promise<boolean> {
    const list = [setComputeUnitLimitInstruction(COMPUTE_UNITS), ...[ixs].flat()];
    const s = await this.simulate(this.keys[signer].address, list);
    const r = s.got === "ok" ? await this.send(this.keys[signer], list) : { got: s.got };
    if (r.got === "ok") {
      this.say(`    · ${what}`);
      return true;
    }
    if (o.tolerate) {
      this.say(`    · ${what}: skipped (${r.got})`);
      return false;
    }
    throw new StepFailed(`${what}: ${r.got}\n${s.logs.slice(-12).join("\n")}`);
  }

  /** Sends `lamports` of `who`'s SOL: the sweep passes all but one signature's fee. */
  async sweepSol(who: KeyName, to: Address, lamports: bigint) {
    const r = await this.send(this.keys[who], [transferSol(this.keys[who], to, lamports)]);
    this.say(`    · ${who} sends back ${Number(lamports) / 1e9} SOL${r.got === "ok" ? "" : `: not sent (${r.got})`}`);
  }

  // ------------------------------------------------------------ steps

  private key = (id: string) => `${this.phase}/${id}`;
  isDone = (id: string) => this.run.state.steps[this.key(id)]?.done === true;

  private record(id: string, step: Step) {
    this.run.state.steps[this.key(id)] = step;
    this.run.save();
  }

  /**
   * Logs a step's result and records it. A refusal that succeeded is logged as
   * a failure, never recorded as done, and stops the phase: the program let
   * something through, and the state after it is not the one the phase expects.
   */
  private finish(id: string, l: { signer: string; ix: string; expect: string; got: string; sig?: string; slot?: string; cu?: number }, mustLand = false) {
    const { signer, ...rest } = l;
    const pass = l.got === l.expect;
    this.run.log({
      run: this.run.config.name, ts: new Date(this.clock.now()).toISOString(), phase: this.phase, step: id, row: parseInt(id, 10) || 0, cluster: this.run.config.cluster,
      commit: this.meta.commit, exeHash: this.meta.exeHash, reserve: this.reserve, signerRole: signer, ...rest, pass,
    });
    this.say(`  ${pass ? "ok  " : "FAIL"} ${id.padEnd(34)} ${l.ix}${l.expect === "ok" ? "" : ` → ${l.expect}`}${pass ? "" : `; got ${l.got}`}`);
    if (!pass && l.got === "ok") throw new StepFailed(`${this.key(id)} (${l.ix}, ${signer}) had to be refused with ${l.expect}, but it succeeded`);
    if (!pass && l.expect === "ok" && mustLand) throw new StepFailed(`${this.key(id)} (${l.ix}, ${signer}) had to succeed, got ${l.got}`);
    this.record(id, { done: true, pass, ...(l.sig && { sig: l.sig }) });
  }

  /** The MUTAV instructions of a step, the refreshes around them left out. The step's row must be one of theirs, or the coverage matrix would lie. */
  private describe(id: string, ixs: Instruction[]): string {
    const all = ixs.map(instructionName).filter((n) => n !== null);
    const names = all.some((n) => n !== "Refresh") ? all.filter((n) => n !== "Refresh") : all.slice(0, 1);
    if (names.length && !names.some((n) => MATRIX[n].row === parseInt(id, 10))) throw new Error(`step ${this.key(id)} is numbered for another row than ${names.join(", ")}`);
    return names.join("+") || "other";
  }

  /** A transaction that must land. Stops the phase when it does not. */
  async ok(id: string, signer: KeyName, build: Build): Promise<void> {
    if (this.isDone(id)) return;
    const before = this.run.state.steps[this.key(id)];
    if (before?.sig) {
      // Sent before an interruption: it landed, or its blockhash expires and it is sent again.
      const r = await this.settle(before);
      if (r.got === "ok") return this.finish(id, { signer, ix: before.ix ?? "other", expect: "ok", sig: before.sig, ...r });
    }
    const ixs = [await build()].flat();
    const ix = this.describe(id, ixs);
    await this.probe(ixs, signer);
    const list = [setComputeUnitLimitInstruction(COMPUTE_UNITS), ...ixs];
    const s = await this.simulate(this.keys[signer].address, list);
    const r = s.got === "ok" ? await this.send(this.keys[signer], list, (step) => this.record(id, { ...step, ix })) : { got: s.got };
    if (r.got !== "ok") this.say(s.logs.slice(-12).join("\n"));
    this.finish(id, { signer, ix, expect: "ok", cu: s.cu, ...r }, true);
  }

  /** A transaction that must fail with `error` exactly; `"ok"` checks an edge that must pass without sending it. A wrong result is a finding, and the phase goes on. */
  async refused(id: string, signer: KeyName, build: Build, error: string): Promise<void> {
    if (this.isDone(id)) return;
    if (error === "RefreshRequired") await this.nextSlot();
    const ixs = [await build()].flat();
    const list = [setComputeUnitLimitInstruction(COMPUTE_UNITS), ...ixs];
    const s = await this.simulate(this.keys[signer].address, list);
    let { got } = s;
    let onLedger: { sig: string; slot: string } | undefined;
    if (got === error && error !== "ok" && !this.run.state.landed.includes(error)) {
      const { got: landed, ...rest } = await this.send(this.keys[signer], list);
      onLedger = rest;
      // A signature status has no logs, so a System or Token error shows as its bare number there.
      if (landed === error || landed.startsWith("Custom(")) this.run.state.landed.push(error);
      else if (landed !== "expired") got = landed;
    }
    this.finish(id, { signer, ix: this.describe(id, ixs), expect: error, got, cu: s.cu, ...onLedger });
  }

  /** Signers nobody holds here (a Squads vault): simulated, never sent. */
  async simulatedAs(id: string, signer: Address, role: string, build: Build, error: string): Promise<void> {
    if (this.isDone(id)) return;
    const ixs = [await build()].flat();
    const s = await this.simulate(this.keys.deployer.address, ixs.map((ix) => resign(ix, signer, signer)));
    this.finish(id, { signer: role, ix: this.describe(id, ixs), expect: error, got: s.got, cu: s.cu });
  }

  /** Wrong signers and the durable nonce, once per instruction. */
  private async probe(ixs: Instruction[], signer: KeyName) {
    const self = this.keys[signer].address;
    for (const [i, ix] of ixs.entries()) {
      const name = instructionName(ix);
      if (!name) continue;
      const { row, gate } = MATRIX[name];
      const swapped = (to: Address) => ixs.map((x, j) => (j === i ? resign(x, self, to) : x));
      if (gate && !this.run.state.probed.includes(name)) {
        const wrong = (["admin", "operator", "pauser", "guardian1", "capital", "outsider"] as Actor[]).filter((r) => !gate.includes(r) && r !== signer);
        for (const r of wrong) {
          const s = await this.simulate(this.keys[r].address, swapped(this.keys[r].address));
          this.finish(`${row}.signer-${r}`, { signer: r, ix: name, expect: "Unauthorized", got: s.got, cu: s.cu });
        }
        this.run.state.probed.push(name);
        this.run.save();
      }
      const nonceTag = `${name}:nonce`;
      // The cancels and retire_product take the sysvar too, but refuse a nonce only when the protocol admin signs.
      const refusesNonce = takesInstructionsSysvar(ix) && (signer === "admin" || name === "AcceptAdmin");
      if (refusesNonce && !this.run.state.probed.includes(nonceTag) && (await this.account(this.keys.nonce.address))) {
        const s = await this.simulate(self, [advanceNonce(this.keys.nonce.address, this.keys.admin.address), ...ixs]);
        this.finish(`${row}.durable-nonce`, { signer, ix: name, expect: "DurableNonceRefused", got: s.got, cu: s.cu });
        this.run.state.probed.push(nonceTag);
        this.run.save();
      }
    }
  }

  /** A check on state read from the chain. A wrong one is a finding, and the phase goes on. */
  async check(id: string, what: string, fn: () => boolean | string | Promise<boolean | string>): Promise<void> {
    if (this.isDone(id)) return;
    const r = await fn();
    this.finish(id, { signer: "-", ix: `check: ${what}`, expect: "true", got: String(r) });
  }

  /** A value the phase fixes once and reads back when it starts again. */
  async once(name: string, fn: () => string | number | bigint | Promise<string | number | bigint>): Promise<string> {
    const k = this.key(name);
    if (this.run.state.values[k] === undefined) {
      this.run.state.values[k] = String(await fn());
      this.run.save();
    }
    return this.run.state.values[k]!;
  }

  timer(name: string, due: bigint, what: string) {
    this.run.state.timers[this.key(name)] = { due: Number(due), what };
    this.run.save();
  }

  /** Instructions with no step that landed in this run, from its log. */
  static uncovered(run: Run): InstructionName[] {
    const landed = new Set(run.readLog().filter((l) => l.pass && l.expect === "ok" && l.sig).flatMap((l) => l.ix.split("+")));
    return (Object.keys(MATRIX) as InstructionName[]).filter((n) => !landed.has(n));
  }
}
