import { beforeEach, describe, expect, it, vi } from "vitest";
import { encode } from "@/lib/serde";
import { depositQueueSeqs } from "@/lib/server/chain";

const WALLET = "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T";
const MULTISIG = "SysvarRent111111111111111111111111111111111";

const { h, reserve, readReserve, readLedger, readDepositQueue } = vi.hoisted(() => {
  const h: { env: Record<string, unknown> } = { env: {} };
  const reserve = { protocol: { admin: "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T" }, config: {}, state: {}, now: 0n };
  return { h, reserve, readReserve: vi.fn(async () => reserve), readLedger: vi.fn(async () => ({})), readDepositQueue: vi.fn(async () => []) };
});
vi.mock("@/lib/server/chain", async (orig) => ({
  ...(await orig<object>()),
  guardedEnv: async () => h.env,
  readReserve,
  readLedger,
  readDepositQueue,
  rpcFor: () => ({ getLatestBlockhash: () => ({ send: async () => ({ value: {} }) }) }),
}));
vi.mock("@/lib/server/compose", async (orig) => ({
  ...(await orig<object>()),
  composeInstructions: vi.fn(async () => []),
  unsignedTransaction: () => "tx",
}));

vi.mock("@/lib/server/squads", async (orig) => ({
  ...(await orig<object>()),
  composeVaultExport: vi.fn(async () => ({ tx: "b58", index: 1n, vault: "" })),
}));

const { POST } = await import("@/app/api/tx/build/route");
const { POST: EXPORT } = await import("@/app/api/squads/route");
const { vaultAddress } = await import("@/lib/server/squads");
const post = (request: object) => POST(new Request("http://x/api/tx/build", { method: "POST", body: encode({ request, signer: WALLET }) }));
const exportPost = (request: object) => EXPORT(new Request("http://x/api/squads", { method: "POST", body: encode({ request }) }));

beforeEach(() => {
  h.env = { cluster: "devnet", squadsMultisig: null, allowlist: [], programId: WALLET };
  for (const f of [readReserve, readLedger, readDepositQueue]) f.mockClear();
});

describe("/api/tx/build RPC budget (A2)", () => {
  it("never reads the ledger for refresh", async () => {
    const res = await post({ kind: "refresh" });
    expect(res.status).toBe(200);
    expect(readLedger).not.toHaveBeenCalled();
    expect(readDepositQueue).not.toHaveBeenCalled();
  });
  it("never composes an admin action for a wallet off localnet, before any chain read (#152)", async () => {
    for (const squadsMultisig of [null, MULTISIG]) {
      h.env.squadsMultisig = squadsMultisig;
      const res = await post({ kind: "fulfil_deposits", count: 1 });
      expect(res.status).toBe(400);
      expect(await res.text()).toMatch(/not signed in this app/);
    }
    expect(readReserve).not.toHaveBeenCalled();
  });
  it("devnet: composes every non-admin kind /admin signs from the wallet, and refuses every admin-multisig kind (Julia 2026-12-10)", async () => {
    const { SIGNER_GROUP } = await import("@/lib/tx-kinds");
    for (const [kind, group] of Object.entries(SIGNER_GROUP)) {
      if (group !== "admin" && group !== "role" && group !== "anyone") continue;
      const res = await post({ kind });
      expect([kind, res.status]).toEqual([kind, group === "admin" ? 400 : 200]);
      if (group === "admin") expect(await res.text()).toMatch(/not signed in this app/);
    }
  });
  it("localnet only: the plain local admin key signs a fill directly, reading only the deposit queue", async () => {
    h.env.cluster = "localnet";
    const res = await post({ kind: "fulfil_deposits", count: 1 });
    expect(res.status).toBe(200);
    expect(readDepositQueue).toHaveBeenCalledTimes(1);
    expect(readLedger).not.toHaveBeenCalled();
  });
});

describe("POST /api/squads export RPC budget (A2)", () => {
  it("refuses a non-admin action before any chain read", async () => {
    h.env.squadsMultisig = MULTISIG;
    expect((await exportPost({ kind: "refresh" })).status).toBe(400);
    expect(readReserve).not.toHaveBeenCalled();
  });
  it("refuses without SQUADS_MULTISIG before any chain read", async () => {
    expect((await exportPost({ kind: "fulfil_deposits", count: 1 })).status).toBe(400);
    expect(readReserve).not.toHaveBeenCalled();
  });
  it("refuses when the vault is not the admin, without reading the queue", async () => {
    h.env.squadsMultisig = MULTISIG;
    expect((await exportPost({ kind: "fulfil_deposits", count: 1 })).status).toBe(400);
    expect(readReserve).toHaveBeenCalledTimes(1);
    expect(readDepositQueue).not.toHaveBeenCalled();
  });
  it("reads only the deposit queue for a fill", async () => {
    h.env.squadsMultisig = MULTISIG;
    const admin = reserve.protocol.admin;
    reserve.protocol.admin = vaultAddress(MULTISIG);
    const res = await exportPost({ kind: "fulfil_deposits", count: 1 });
    reserve.protocol.admin = admin;
    expect(res.status).toBe(200);
    expect(readDepositQueue).toHaveBeenCalledTimes(1);
    expect(readLedger).not.toHaveBeenCalled();
  });
});

describe("deposit queue range", () => {
  it("covers the head to the next seq, bounded", () => {
    expect(depositQueueSeqs({ depositHead: 3n, nextDepositSeq: 6n })).toEqual([3n, 4n, 5n]);
    expect(depositQueueSeqs({ depositHead: 4n, nextDepositSeq: 4n })).toEqual([]);
    const many = depositQueueSeqs({ depositHead: 10n, nextDepositSeq: 10_000n });
    expect(many.length).toBe(256);
    expect(many[0]).toBe(10n);
  });
  it("is bounded by the fill's count", () => {
    expect(depositQueueSeqs({ depositHead: 10n, nextDepositSeq: 10_000n }, 3)).toEqual([10n, 11n, 12n]);
    expect(depositQueueSeqs({ depositHead: 10n, nextDepositSeq: 10_000n }, 1_000).length).toBe(256);
  });
});
