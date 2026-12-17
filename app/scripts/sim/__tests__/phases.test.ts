/**
 * Every phase, offline, against canned accounts: each step must build and
 * encode, carry the number of its own row, name a real error, use its id once
 * and fit in one transaction. It proves nothing about what the program
 * answers; that is the rehearsal's job.
 */
import { mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  appendTransactionMessageInstructions, compileTransaction, createTransactionMessage, generateKeyPairSigner, getBase64EncodedWireTransaction, pipe, setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash, type Address, type Blockhash, type Instruction,
} from "@solana/kit";
import { getProposeConfigChangeInstructionDataDecoder, MUTAV_PROGRAM_ADDRESS, type PendingParam } from "@mutav-finance/mutav-protocol-solana";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { setComputeUnitLimitInstruction } from "../../../../scripts/devnet/lib/compute";
import { amounts } from "../amounts";
import { instructionName, MUTAV_ERRORS, Sim, takesInstructionsSysvar, type Ixs, type Keys, type SimRpc } from "../engine";
import type { SigningSession } from "../guard";
import { KEY_NAMES, Run } from "../run";
import { advanceNonce } from "../token-ix";

/** What the canned chain answers, set per test. */
const chain = vi.hoisted(() => ({ accounts: {} as Record<string, unknown>, pending: null as unknown }));

vi.mock("@mutav-finance/mutav-protocol-solana", async (original) => {
  const real = await original<Record<string, unknown>>();
  const answers = (name: string) => async () => ({ exists: true, data: chain.accounts[name] });
  return {
    ...real,
    ...Object.fromEntries(["ProtocolConfig", "ReserveConfig", "VaultState", "ExternalSlot", "Guarantee", "Product"].map((n) => [`fetch${n}`, answers(n)])),
    fetchMaybeClaimFiling: answers("ClaimFiling"),
    fetchMaybePendingConfigChange: async () => (chain.pending ? { exists: true, data: chain.pending } : { exists: false }),
    verifyAgencyBook: async () => ({ ok: true, failures: [], book: { remainingCoverSum: 0n, provisionsSum: 0n } }),
  };
});

const LIFETIME = { blockhash: "11111111111111111111111111111111" as Blockhash, lastValidBlockHeight: 1n };
const sizeOf = (feePayer: Address, ixs: Instruction[]) =>
  Buffer.from(
    getBase64EncodedWireTransaction(
      compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayer(feePayer, m), (m) => setTransactionMessageLifetimeUsingBlockhash(LIFETIME, m), (m) => appendTransactionMessageInstructions(ixs, m))),
    ),
    "base64",
  ).length;
const TRANSACTION_LIMIT = 1_232;
const OTHER_ERRORS = ["ok", "AlreadyInUse", "AccountNotInitialized", "TokenInsufficientFunds", "TokenOwnerMismatch"];

type Seen = { id: string; kind: "ok" | "refused"; names: (string | null)[]; error: string };

/** Builds and checks what the phases ask for, and sends nothing. */
class Dry extends Sim {
  seen: Seen[] = [];
  problems: string[] = [];
  private ids = new Set<string>();

  private async look(id: string, kind: Seen["kind"], signer: keyof Keys, build: () => Ixs | Promise<Ixs>, error: string) {
    const at = `${this.phase}/${id}`;
    if (this.ids.has(id)) this.problems.push(`${at} is used twice`);
    this.ids.add(id);
    try {
      const ixs = [await build()].flat();
      (this as unknown as { describe: (id: string, ixs: Instruction[]) => string }).describe(id, ixs);
      const size = sizeOf(this.keys[signer].address, [setComputeUnitLimitInstruction(1), ...ixs]);
      if (size > TRANSACTION_LIMIT) this.problems.push(`${at} is ${size} bytes`);
      if (signer === "admin" && ixs.some(takesInstructionsSysvar)) {
        const nonced = sizeOf(this.keys.admin.address, [advanceNonce(this.keys.nonce.address, this.keys.admin.address), ...ixs]);
        if (kind === "ok" && nonced > TRANSACTION_LIMIT) this.problems.push(`${at} behind a nonce is ${nonced} bytes`);
      }
      for (const ix of ixs) {
        // What was proposed is what is pending, so an activation or a veto carries its accounts.
        if (instructionName(ix) === "ProposeConfigChange" && kind === "ok") chain.pending = { readyAt: 0n, expiresAt: 9n, payer: this.keys.admin.address, params: getProposeConfigChangeInstructionDataDecoder().decode(ix.data!).params as PendingParam[] };
      }
      this.seen.push({ id: at, kind, names: ixs.map(instructionName), error });
    } catch (e) {
      this.problems.push(`${at}: ${(e as Error).message.split("\n")[0]}`);
    }
  }
  override ok = (id: string, signer: keyof Keys, build: () => Ixs | Promise<Ixs>) => this.look(id, "ok", signer, build, "ok");
  override refused = async (id: string, signer: keyof Keys, build: () => Ixs | Promise<Ixs>, error: string) => {
    if (!OTHER_ERRORS.includes(error) && !Object.values(MUTAV_ERRORS).includes(error)) this.problems.push(`${this.phase}/${id} expects ${error}, which is no error`);
    await this.look(id, "refused", signer, build, error);
  };
  override simulatedAs = (id: string, _: Address, __: string, build: () => Ixs | Promise<Ixs>, error: string) => this.look(id, "refused", "deployer", build, error);
  override act = async (what: string, signer: keyof Keys, ixs: Ixs) => {
    const size = sizeOf(this.keys[signer].address, [ixs].flat());
    if (size > TRANSACTION_LIMIT) this.problems.push(`${this.phase}: ${what} is ${size} bytes`);
    // The canned shares never run out: each holder redeems once.
    const again = what.includes(" redeems ") && this.redeemed.has(signer);
    if (what.includes(" redeems ")) this.redeemed.add(signer);
    return !again;
  };
  private redeemed = new Set<string>();
  override check = async (id: string, _: string, fn: () => unknown) => {
    const at = `${this.phase}/${id}`;
    if (this.ids.has(id)) this.problems.push(`${at} is used twice`);
    this.ids.add(id);
    // The canned state never changes, so only what throws is wrong here. The event replay needs transactions.
    if (id.includes("events") || id.includes("replay")) return;
    try {
      await fn();
    } catch (e) {
      this.problems.push(`${at}: ${(e as Error).message}`);
    }
  };
  override until = async () => {};
}

let keys: Keys;
beforeAll(async () => {
  keys = Object.fromEntries(await Promise.all(KEY_NAMES.map(async (k) => [k, await generateKeyPairSigner()]))) as Keys;
  vi.spyOn(console, "log").mockImplementation(() => {});
});

const NONE = "11111111111111111111111111111111";
const BRS = 1_000_000n;

async function canned(cluster: "localnet" | "devnet", o: { slot?: boolean } = {}) {
  const real = await vi.importActual<typeof import("@mutav-finance/mutav-protocol-solana")>("@mutav-finance/mutav-protocol-solana");
  const { ataOf } = await import("../bank");
  const blank = <T>(size: number, decoder: { decode: (b: Uint8Array) => T }) => decoder.decode(new Uint8Array(size));
  const { caps } = amounts(100);
  const mint = keys.settlementMint.address;
  const now = 1_800_000_000n;
  chain.pending = null;
  chain.accounts = {
    ProtocolConfig: {
      ...blank(real.getProtocolConfigSize(), real.getProtocolConfigDecoder()), admin: keys.admin.address, pauser: keys.pauser.address, guardians: [keys.guardian1.address, keys.guardian2.address, NONE], pendingAdmin: keys.admin2.address,
      configDelaySecs: 60n, productCount: 8, reserveCount: 3, minCoverageRatioBps: 1_000, feeTakeBps: 2_000, maxCoverAdjustBpsCeiling: 5_000, rentCollector: keys.rentCollector.address, complianceAccount: keys.compliance.address,
    },
    ReserveConfig: {
      ...blank(real.getReserveConfigSize(), real.getReserveConfigDecoder()), operator: keys.operator.address, reserveMint: mint, coverageRatioBps: 2_600, settleGraceSecs: 31n * 86_400n, productMask: 0n, riskBandMin: 1, riskBandMax: 254, disabledOps: 1,
      treasuryAccount: await ataOf(keys.treasuryOwner.address, mint), paymentsAccount: await ataOf(keys.paymentsOwner.address, mint), mutavCapitalWallet: keys.spareKey.address, adapterCount: o.slot ? 1 : 0, maxHeldBps: 3_000, maxValueAgeSecs: 300,
      caps: { ...blank(real.getReserveConfigSize(), real.getReserveConfigDecoder()).caps, ...caps, maxTvl: (caps.maxTvl as bigint) - 1n, maxNewCoverPerPeriod: 100n * BRS, maxOpenProvisions: 1n, maxNavMoveBps: 9_999 },
    },
    VaultState: { ...blank(real.getVaultStateSize(), real.getVaultStateDecoder()), brsBalance: 1_010n * BRS, sharesOutstanding: 1_010n * BRS, remainingCoverTotal: 50n * BRS, navPerShare: 1_000_000_000n, nextDepositSeq: 12n, nextRedeemSeq: 12n },
    ExternalSlot: { ...blank(real.getExternalSlotSize(), real.getExternalSlotDecoder()), value: 100n * BRS, postedAt: now, capBps: 2_000, maxAgeSecs: 300, custodyAccount: await ataOf(keys.custodian.address, mint) },
    Guarantee: { ...blank(real.getGuaranteeSize(), real.getGuaranteeDecoder()), legs: [0, 1, 2, 3].map((i) => ({ cover: i < 2 ? 20n * BRS : 0n, paid: 0n, provision: 0n })), liabilityEndTs: 1, status: 1 },
    Product: { createdAt: now },
    ClaimFiling: { provision: 5n * BRS, revision: 0, approvedAmount: 5n * BRS, approvedAt: 1 },
  };
  const reply = (f: (...a: never[]) => unknown) => (...a: never[]) => ({ send: async () => f(...a) });
  // Every account exists, and as a token account holds 20: more than one request of the minimum.
  const data = Buffer.alloc(200);
  data.writeBigUInt64LE(20n * BRS, 64);
  const clock = Buffer.alloc(40);
  clock.writeBigInt64LE(now, 32);
  const rpc = {
    getAccountInfo: reply((a: never) => ({ value: { owner: NONE, lamports: 10n ** 9n, data: [(a === "SysvarC1ock11111111111111111111111111111111" ? clock : data).toString("base64"), "base64"] } })),
    getMinimumBalanceForRentExemption: reply(() => 1_000_000n),
  } as unknown as SimRpc;
  const root = realpathSync(mkdtempSync(join(tmpdir(), "sim-dry-")));
  const run = Run.create({ name: "dry", cluster, programId: MUTAV_PROGRAM_ADDRESS, returnBrs: keys.outsider.address, returnSol: keys.outsider.address }, (p) => (writeFileSync(p, "not a key"), ""), root);
  return new Dry({ cluster, url: run.config.url, programId: MUTAV_PROGRAM_ADDRESS, keysDir: run.keysDir } as unknown as SigningSession, run, keys, { commit: "c", exeHash: "h" }, { rpc, clock: { now: () => 0, sleep: async () => {} } });
}

const landed: string[] = [];
const LEFT_BY_P11_START = { readyAt: 0n, expiresAt: 1n, payer: NONE, params: [{ __kind: "Reserve", fields: [{ __kind: "MaxTvl", fields: [1n] }] }] };

describe("every phase builds", { timeout: 60_000 }, async () => {
  const { PHASES } = await import("../phases");
  it.each(PHASES)("%s (%s)", async (name, _, phase) => {
    const sim = await canned("localnet", { slot: name === "P9" });
    if (name === "P11") {
      sim.run.state.values["P11-start/reserve"] = "1";
      chain.pending = LEFT_BY_P11_START;
    }
    sim.phase = name;
    await phase(sim);
    expect(sim.problems).toEqual([]);
    expect(sim.seen.length).toBeGreaterThan(5);
    landed.push(...sim.seen.filter((s) => s.kind === "ok").flatMap((s) => s.names.filter((n) => n !== null)));
  });

  it("P11 on devnet, with every timer due", async () => {
    const sim = await canned("devnet");
    sim.phase = "P11";
    sim.run.state.values["P11-start/reserve"] = "1";
    for (const t of ["P11-start/adjustment-a", "P11-start/adjustment-b-expires", "P11/second-window", "P11/second-adjustment", "P11-start/claims-tail", "P11-start/reserve-proposals", "P10/protocol-handovers"]) sim.run.state.timers[t] = { due: 1, what: t };
    chain.pending = LEFT_BY_P11_START;
    // The steps set later timers from the chain; here those are due as well.
    sim.timer = () => {};
    await PHASES.find(([n]) => n === "P11")![2](sim);
    expect(sim.problems).toEqual([]);
    landed.push(...sim.seen.filter((s) => s.kind === "ok").flatMap((s) => s.names.filter((n) => n !== null)));
  });

  it("P11 after a missed 24 h window records the expiry, proposes again and waits", async () => {
    const sim = await canned("devnet");
    sim.phase = "P11";
    sim.run.state.values["P11-start/reserve"] = "1";
    for (const t of ["P11-start/adjustment-a", "P11-start/adjustment-a-expires"]) sim.run.state.timers[t] = { due: 1, what: t };
    chain.pending = LEFT_BY_P11_START;
    await expect(PHASES.find(([n]) => n === "P11")![2](sim)).rejects.toThrow("timers running");
    expect(sim.problems).toEqual([]);
    const ids = sim.seen.map((s) => s.id);
    expect(ids).toEqual(expect.arrayContaining(["P11/34.a-missed-0", "P11/35.a-missed-0", "P11/33.a-again-1"]));
    expect(ids).not.toContain("P11/34.a");
    const { timers } = sim.run.state;
    expect(timers["P11/adjustment-a-1-expires"]!.due - timers["P11/adjustment-a-1"]!.due).toBe(6 * 3_600);
  });

  it("together they land every instruction apart from the listed ones", async () => {
    const { MATRIX, NO_SUCCESSFUL_STEP } = await import("../matrix");
    expect(Object.keys(MATRIX).filter((n) => !landed.includes(n)).sort()).toEqual(Object.keys(NO_SUCCESSFUL_STEP).sort());
  });
});
