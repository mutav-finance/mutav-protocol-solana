import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { address, type Address, type Instruction } from "@solana/kit";
import { foldEvent, MutavInstruction, type ReserveConfig } from "@mutav-finance/mutav-protocol-solana";
import { describe, expect, it } from "vitest";
import { needs } from "../amounts";
import { swapProgramId } from "../build";
import { foldAll, START } from "../events";
import { DECLARED_PROGRAM_ID, REPO_ROOT, ROUND_1_PROGRAM_ID } from "../guard";
import { MATRIX, NEEDS_THE_SOAK, NO_SUCCESSFUL_STEP, type InstructionName } from "../matrix";
import { PHASES } from "../phases";
import { looser, tighter } from "../phases/setup";
import { asVault } from "../phases/squads";
import { largest } from "../reserve";

const SIM = join(REPO_ROOT, "app", "scripts", "sim");
const GENERATED = join(REPO_ROOT, "clients", "js", "src", "generated", "instructions");
const read = (dir: string) => readdirSync(dir).filter((f) => f.endsWith(".ts")).map((f) => readFileSync(join(dir, f), "utf8")).join("\n");
const runner = read(SIM) + read(join(SIM, "phases"));
const pascal = (file: string) => file[0]!.toUpperCase() + file.slice(1, -3);
/** Every instruction of the generated client, from its files. */
const instructions = readdirSync(GENERATED).filter((f) => f !== "index.ts").map(pascal) as InstructionName[];

/** Rows with a step that must land: the id of every `ok(…)` starts with its row number, and the engine refuses an id of another row. */
const landing = new Set([...runner.matchAll(/\.ok\(\s*[`"](\d+)\./g)].map((m) => Number(m[1])));
/** The steps driven from a list of rows: `for (const [row, build] of …) await sim.ok(`${row}.…`)` would hide them, so none may exist. */
const hidden = [...runner.matchAll(/\.ok\(\s*`\$\{/g)];

describe("coverage", () => {
  it("has a row for every instruction of the client, numbered once", () => {
    expect(Object.keys(MATRIX).sort()).toEqual([...instructions].sort());
    expect(instructions.sort()).toEqual(Object.values(MutavInstruction).filter((v) => typeof v === "string").sort());
    expect(Object.values(MATRIX).map((m) => m.row).sort((a, b) => a - b)).toEqual(instructions.map((_, i) => i + 1));
  });

  it("has a step that must land for every instruction, apart from the listed ones", () => {
    expect(hidden).toEqual([]);
    const missing = instructions.filter((n) => !landing.has(MATRIX[n].row));
    expect(missing.sort()).toEqual(Object.keys(NO_SUCCESSFUL_STEP).sort());
    for (const why of Object.values(NO_SUCCESSFUL_STEP)) expect(why!.length).toBeGreaterThan(20);
    for (const n of NEEDS_THE_SOAK) expect(landing.has(MATRIX[n].row)).toBe(true);
  });

  it("builds every instruction, the listed ones included", () => {
    const missing = instructions.filter((n) => !runner.includes(`get${n}Instruction(`) && !runner.includes(`compose${n}(`));
    // composeActivateConfigChange and composeCancelConfigChange are named after their instructions; nothing else is built under another name.
    expect(missing).toEqual([]);
  });

  it("knows the 35 instructions that refuse a durable nonce, all signed by the protocol admin (accept_admin by the new one)", () => {
    const refuse = instructions.filter((n) => readFileSync(join(GENERATED, `${n[0]!.toLowerCase()}${n.slice(1)}.ts`), "utf8").includes("instructionsSysvar"));
    expect(refuse).toHaveLength(35);
    expect(refuse.filter((n) => !MATRIX[n].gate?.includes("admin"))).toEqual(["AcceptAdmin"]);
  });

  it("states what each phase needs", () => {
    expect(needs(100).phases.map((p) => p.phase)).toEqual(PHASES.map(([n]) => n));
  });
});

describe("the parameters P2 walks through", () => {
  const key = address("11111111111111111111111111111111");
  const pilot = {
    coverageRatioBps: 2_500, featureFlags: 0n, mutavCapitalWallet: key, maxCoverAdjustUntil: 0n, productMask: 0n, riskBandMin: 1, riskBandMax: 254, closeDelaySecs: 0n, settleGraceSecs: 1n, disabledOps: 1, maxHeldBps: 0, maxValueAgeSecs: 0,
    caps: { maxTvl: 9n, maxCoverPerGuarantee: 9n, maxClaimPerCall: 9n, maxClaimPerPeriod: 9n, minRequest: 2n, maxRequest: 9n, maxNavMoveBps: 9, stressBuffer: 9n, maxQueueWaitSecs: 0n, maxReinstateAge: 0n, maxCoverAdjustBps: 0, maxNewCoverPerPeriod: 9n, maxOpenProvisions: 9n },
  } as unknown as ReserveConfig;

  it("loosens each of the 25 reserve params once, and tightens by known names", async () => {
    const source = readFileSync(join(REPO_ROOT, "clients", "js", "src", "generated", "types", "reserveParam.ts"), "utf8");
    const kinds = [...new Set([...source.matchAll(/__kind: "(\w+)"; fields/g)].map((m) => m[1]!))].sort();
    expect(kinds).toHaveLength(25);
    const { reserveParamLoosens } = await import("@mutav-finance/mutav-protocol-solana");
    const wallet = address(DECLARED_PROGRAM_ID);
    expect(looser(pilot, wallet, 1n).map((p) => p.__kind).sort()).toEqual(kinds);
    expect(looser(pilot, wallet, 1n).filter((p) => !reserveParamLoosens(p, pilot))).toEqual([]);
    expect(tighter(pilot).filter((p) => p.__kind !== "MaxOpenProvisions" && reserveParamLoosens(p, pilot)).map((p) => p.__kind)).toEqual([]);
  });
});

describe("helpers", () => {
  it("finds the last value that fits", () => {
    expect(largest((x) => x <= 1_234n, 10_000n)).toBe(1_234n);
    expect(largest(() => true, 10n)).toBe(10n);
    expect(largest((x) => x === 0n, 10n)).toBe(0n);
  });

  it("folds events in order and names a gap", async () => {
    const event = (eventSeq: bigint, byte: number) => ({ name: "E", signature: "s", event: { eventSeq }, data: new Uint8Array([byte]) });
    const zero = new Uint8Array(32);
    const one = await foldEvent(zero, 1n, new Uint8Array([7]));
    const two = await foldEvent(one, 2n, new Uint8Array([8]));
    expect(await foldAll(START, [event(1n, 7), event(2n, 8)])).toEqual({ seq: "2", hash: Buffer.from(two).toString("hex") });
    // Taken up where it stopped, the result is the same.
    const half = await foldAll(START, [event(1n, 7)]);
    expect(await foldAll(half as { seq: string; hash: string }, [event(2n, 8)])).toEqual({ seq: "2", hash: Buffer.from(two).toString("hex") });
    expect(await foldAll(START, [event(1n, 7), event(3n, 8)])).toContain("jumps from 1 to 3");
  });

  it("puts the vault in the protocol admin's place, and drops its signer", () => {
    const [admin, vault, other] = [DECLARED_PROGRAM_ID, ROUND_1_PROGRAM_ID, "11111111111111111111111111111111"] as Address[];
    const ix = { programAddress: other, accounts: [{ address: admin, role: 2, signer: {} }, { address: other, role: 0 }], data: new Uint8Array() } as unknown as Instruction;
    expect(asVault([ix], admin!, vault!)[0]!.accounts).toEqual([{ address: vault, role: 2 }, { address: other, role: 0 }]);
  });
});

describe("the program ID swap", () => {
  const id = "2JgjeWXmFMtYhbqFrBy4xR4yLTeRKt9Qs5MvVr9ZJmKz";
  const checkout = (lib: string) => {
    const dir = mkdtempSync(join(tmpdir(), "sim-swap-"));
    mkdirSync(join(dir, "programs", "mutav", "src"), { recursive: true });
    writeFileSync(join(dir, "programs", "mutav", "src", "lib.rs"), lib);
    writeFileSync(join(dir, "Anchor.toml"), readFileSync(join(REPO_ROOT, "Anchor.toml"), "utf8"));
    return dir;
  };

  it("changes the declaration and Anchor.toml of the checkout it is given, and only those IDs", () => {
    const lib = readFileSync(join(REPO_ROOT, "programs", "mutav", "src", "lib.rs"), "utf8");
    const dir = checkout(lib);
    swapProgramId(dir, id);
    expect(readFileSync(join(dir, "programs", "mutav", "src", "lib.rs"), "utf8")).toBe(lib.replace(DECLARED_PROGRAM_ID, id));
    const anchor = readFileSync(join(dir, "Anchor.toml"), "utf8");
    expect(anchor.split(id)).toHaveLength(3);
    expect(anchor).not.toMatch(new RegExp(`${DECLARED_PROGRAM_ID}|${ROUND_1_PROGRAM_ID}`));
    expect(readFileSync(join(REPO_ROOT, "programs", "mutav", "src", "lib.rs"), "utf8")).toBe(lib);
  });

  it("refuses a program that does not declare the known ID once", () => {
    expect(() => swapProgramId(checkout("declare_id!(\"something else\");"), id)).toThrow("exactly once");
  });
});
