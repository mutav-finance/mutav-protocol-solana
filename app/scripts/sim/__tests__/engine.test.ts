import { mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AccountRole, generateKeyPairSigner, type Address } from "@solana/kit";
import { findReserveAddresses, getPauseInstruction, getUnpauseInstruction, MUTAV_ERROR__DURABLE_NONCE_REFUSED, MUTAV_ERROR__REFRESH_REQUIRED, MUTAV_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { errorName, resign, Sim, steadyTransport, StepFailed, takesInstructionsSysvar, type Keys, type SimRpc } from "../engine";
import type { SigningSession } from "../guard";
import { KEY_NAMES, Run } from "../run";
import { transferSol } from "../token-ix";

const custom = (code: number) => ({ InstructionError: [1, { Custom: code }] });
const PAUSED = custom(6002);
const UNAUTHORIZED = custom(6000);

let keys: Keys;
let accounts: { protocol: Address; eventAuthority: Address; program: Address };
beforeAll(async () => {
  keys = Object.fromEntries(await Promise.all(KEY_NAMES.map(async (k) => [k, await generateKeyPairSigner()]))) as Keys;
  const a = await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS });
  accounts = { protocol: a.protocol, eventAuthority: a.eventAuthority, program: MUTAV_PROGRAM_ADDRESS };
  vi.spyOn(console, "log").mockImplementation(() => {});
});

/** An RPC that answers from two queues: simulation errors (default: success) and the status of each sent transaction. */
function fake(o: { simulate?: unknown[]; land?: (unknown | "never")[]; nonce?: boolean } = {}) {
  const sent: string[] = [];
  const simulated = [...(o.simulate ?? [])];
  const land = [...(o.land ?? [])];
  let height = 100n;
  const reply = (f: () => unknown) => ({ send: async () => f() });
  const rpc = {
    getLatestBlockhash: () => reply(() => ({ value: { blockhash: "11111111111111111111111111111111", lastValidBlockHeight: 110n } })),
    simulateTransaction: () => reply(() => ({ value: { err: simulated.length ? simulated.shift() : null, logs: [], unitsConsumed: 1_000n } })),
    sendTransaction: (wire: string) => reply(() => void sent.push(wire)),
    getSignatureStatuses: () => reply(() => {
      const err = land.length ? land[0] : null;
      if (err === "never") return { value: [null] };
      land.shift();
      return { value: [{ err, slot: 5n, confirmationStatus: "confirmed" }] };
    }),
    getBlockHeight: () => reply(() => (height += 20n)),
    getAccountInfo: () => reply(() => ({ value: o.nonce ? { owner: accounts.program, data: ["", "base64"], lamports: 1n } : null })),
  };
  return { rpc: rpc as unknown as SimRpc, sent };
}

function setup(rpc: SimRpc, run = newRun()) {
  const session = { cluster: "localnet", url: "http://127.0.0.1:8899", programId: MUTAV_PROGRAM_ADDRESS, keysDir: run.keysDir } as unknown as SigningSession;
  const sim = new Sim(session, run, keys, { commit: "c", exeHash: "h" }, { rpc, clock: { now: () => 0, sleep: async () => {} } });
  sim.phase = "P8";
  return { sim, run };
}
const newRun = () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "sim-engine-")));
  return Run.create({ name: "r1", cluster: "localnet", programId: MUTAV_PROGRAM_ADDRESS }, (p) => (writeFileSync(p, "not a key"), ""), root);
};
/** An instruction with no role gate, so a test sees only its own step. */
const plain = () => transferSol(keys.deployer, keys.admin.address, 1n);

describe("an expected refusal", () => {
  it("passes on the exact error, and the first time lands on the ledger too", async () => {
    const f = fake({ simulate: [PAUSED, PAUSED], land: [PAUSED] });
    const { sim, run } = setup(f.rpc);
    await sim.refused("48.paused", "deployer", plain, "Paused");
    await sim.refused("52.paused", "deployer", plain, "Paused");
    expect(run.readLog().map((l) => [l.step, l.row, l.got, l.pass, !!l.sig])).toEqual([["48.paused", 48, "Paused", true, true], ["52.paused", 52, "Paused", true, false]]);
    expect(f.sent).toHaveLength(1);
  });

  it("that succeeds is logged as a failure and stops the phase", async () => {
    const { sim, run } = setup(fake({ simulate: [null] }).rpc);
    await expect(sim.refused("48.paused", "deployer", plain, "Paused")).rejects.toThrow(StepFailed);
    expect(run.readLog()).toMatchObject([{ expect: "Paused", got: "ok", pass: false }]);
    expect(sim.isDone("48.paused")).toBe(false);
  });

  it("that was refused when simulated but succeeds on the ledger is a failure, with its signature, and stops the phase", async () => {
    const { sim, run } = setup(fake({ simulate: [PAUSED], land: [null] }).rpc);
    await expect(sim.refused("48.paused", "deployer", plain, "Paused")).rejects.toThrow("it succeeded");
    expect(run.readLog()).toMatchObject([{ got: "ok", pass: false, sig: expect.any(String) }]);
    expect(run.state.landed).toEqual([]);
  });

  it("for a missing refresh waits for a slot after the last transaction: a refresh counts for its whole slot", async () => {
    const f = fake({ simulate: [null, custom(MUTAV_ERROR__REFRESH_REQUIRED)], land: [null, custom(MUTAV_ERROR__REFRESH_REQUIRED)] });
    const slots = [5n, 5n, 6n];
    const { sim, run } = setup({ ...f.rpc, getSlot: () => ({ send: async () => slots.shift()! }) } as unknown as SimRpc);
    await sim.act("lands in slot 5", "deployer", plain());
    await sim.refused("8.no-refresh", "deployer", plain, "RefreshRequired");
    expect(slots).toEqual([]);
    expect(run.readLog()).toMatchObject([{ got: "RefreshRequired", pass: true }]);
  });

  it("with another error is a finding, and the phase goes on", async () => {
    const { sim, run } = setup(fake({ simulate: [UNAUTHORIZED] }).rpc);
    await sim.refused("48.paused", "deployer", plain, "Paused");
    expect(run.readLog()).toMatchObject([{ got: "Unauthorized", pass: false }]);
    expect(sim.isDone("48.paused")).toBe(true);
  });
});

describe("a step that must land", () => {
  it("stops the phase when it does not, and runs again from there", async () => {
    const run = newRun();
    await expect(setup(fake({ simulate: [PAUSED] }).rpc, run).sim.ok("48.a", "deployer", plain)).rejects.toThrow("had to succeed, got Paused");
    const again = fake();
    await setup(again.rpc, run).sim.ok("48.a", "deployer", plain);
    expect(again.sent).toHaveLength(1);
    expect(run.readLog().map((l) => l.pass)).toEqual([false, true]);
  });

  it("is skipped once done", async () => {
    const f = fake();
    const { sim } = setup(f.rpc);
    await sim.ok("48.a", "deployer", plain);
    await sim.ok("48.a", "deployer", () => { throw new Error("built again"); });
    expect(f.sent).toHaveLength(1);
  });

  it("sent before an interruption is not sent twice when it landed, and is sent again when it expired", async () => {
    const run = newRun();
    run.state.steps["P8/48.a"] = { sig: "5".repeat(64), ix: "other", lastValidBlockHeight: "110" };
    run.state.steps["P8/48.b"] = { sig: "5".repeat(64), ix: "other", lastValidBlockHeight: "110" };
    const landed = fake({ land: [null] });
    await setup(landed.rpc, run).sim.ok("48.a", "deployer", plain);
    expect(landed.sent).toHaveLength(0);
    // Unknown until its blockhash has expired; then the step is built and sent afresh.
    let asked = 0;
    const expired = fake();
    const statuses = expired.rpc.getSignatureStatuses.bind(expired.rpc);
    Object.assign(expired.rpc, { getSignatureStatuses: (...a: Parameters<typeof statuses>) => (asked++ < 4 ? { send: async () => ({ value: [null] }) } : statuses(...a)) });
    await setup(expired.rpc, run).sim.ok("48.b", "deployer", plain);
    expect(expired.sent).toHaveLength(1);
  });
});

describe("the probes of an instruction's first step", () => {
  it("try every actor its gate does not name, once, and the durable nonce", async () => {
    // Five wrong signers are refused; then the nonce; then the step itself lands.
    const { sim, run } = setup(fake({ simulate: [...Array(5).fill(UNAUTHORIZED), custom(MUTAV_ERROR__DURABLE_NONCE_REFUSED)], nonce: true }).rpc);
    await sim.ok("26.a", "admin", () => getUnpauseInstruction({ ...accounts, admin: keys.admin }));
    expect(run.readLog().map((l) => `${l.step}:${l.pass}`)).toEqual(["operator", "pauser", "guardian1", "capital", "outsider"].map((r) => `26.signer-${r}:true`).concat("26.durable-nonce:true", "26.a:true"));
    await sim.ok("26.b", "admin", () => getUnpauseInstruction({ ...accounts, admin: keys.admin }));
    expect(run.readLog()).toHaveLength(8);
  });

  it("stop the phase when a wrong signer gets through", async () => {
    const { sim } = setup(fake().rpc);
    await expect(sim.ok("26.a", "admin", () => getUnpauseInstruction({ ...accounts, admin: keys.admin }))).rejects.toThrow("had to be refused with Unauthorized");
  });

  it("swap the role and leave the rent payer, when one key signs as both", () => {
    const [self, other] = [keys.admin.address, keys.outsider.address];
    const ix = (...roles: AccountRole[]) => ({ programAddress: MUTAV_PROGRAM_ADDRESS, accounts: roles.map((role) => ({ address: self, role })) });
    const signers = (i: ReturnType<typeof ix>) => resign(i, self, other).accounts!.map((m) => m.address);
    expect(signers(ix(AccountRole.READONLY_SIGNER, AccountRole.WRITABLE_SIGNER))).toEqual([other, self]);
    expect(signers(ix(AccountRole.WRITABLE_SIGNER))).toEqual([other]);
    expect(signers(ix(AccountRole.READONLY_SIGNER, AccountRole.WRITABLE))).toEqual([other, self]);
  });
  it("know which instructions refuse a nonce by the sysvar they read", () => {
    expect(takesInstructionsSysvar(getUnpauseInstruction({ ...accounts, admin: keys.admin }))).toBe(true);
    expect(takesInstructionsSysvar(getPauseInstruction({ ...accounts, signer: keys.pauser }))).toBe(false);
  });
});

describe("error names", () => {
  it("come from the client, Anchor, the System program and the token program", () => {
    const failed = (program: string) => [`Program ${program} invoke [2]`, `Program ${program} failed: custom program error`, `Program ${MUTAV_PROGRAM_ADDRESS} failed: custom program error`];
    expect(errorName(null)).toBe("ok");
    expect(errorName(custom(3012))).toBe("AccountNotInitialized");
    expect(errorName(custom(0), failed("11111111111111111111111111111111"))).toBe("AlreadyInUse");
    expect(errorName(custom(4), failed("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"))).toBe("TokenOwnerMismatch");
    expect(errorName(custom(99))).toBe("Custom(99)");
    expect(errorName({ InsufficientFundsForRent: { account_index: 1n } })).toContain("InsufficientFundsForRent");
  });
});

describe("the RPC connection", () => {
  const failing = (times: number, error: Error) => {
    let calls = 0;
    const transport = steadyTransport((async () => {
      if (++calls <= times) throw error;
      return "ok";
    }) as never, async () => {});
    return { call: () => transport({ payload: {} }), calls: () => calls };
  };
  const reset = Object.assign(new Error("The socket connection was closed unexpectedly."), { code: "ECONNRESET" });

  it("is tried again when it drops, and not for ever", async () => {
    const blip = failing(2, reset);
    expect(await blip.call()).toBe("ok");
    expect(blip.calls()).toBe(3);
    const down = failing(99, reset);
    await expect(down.call()).rejects.toThrow("closed unexpectedly");
    expect(down.calls()).toBe(8);
  });

  it("does not hide any other error", async () => {
    const wrong = failing(99, new Error("invalid params"));
    await expect(wrong.call()).rejects.toThrow("invalid params");
    expect(wrong.calls()).toBe(1);
  });
});
