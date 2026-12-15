import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { getBase58Decoder } from "@solana/kit";
import { EVENT_IX_TAG, eventAuthorityPda } from "@mutav-finance/mutav-protocol-solana";
import { Lru, readEvents } from "../server/chain";
import type { ServerEnv } from "../server/env";
import type { ReserveView } from "../view";

/** A fake JSON-RPC: three signatures on the reserve token account; getTransaction answers null (nothing to decode) and is counted. */
let server: Server;
let url = "";
let txCalls = 0;
let txStatus = 200;
/** When set, getTransaction answers this transaction (an event the client cannot decode). */
let txBody: unknown = null;
beforeAll(async () => {
  server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const { id, method, params } = JSON.parse(body);
      if (method === "getTransaction") {
        txCalls++;
        if (txStatus !== 200) {
          res.writeHead(txStatus, { "content-type": "application/json", "retry-after": "0" });
          return res.end("{}");
        }
      }
      const sig = (n: number) => `${String(params[0]).slice(0, 4)}${n}`.padEnd(88, "1");
      const result = method === "getSignaturesForAddress" ? [0, 1, 2].map((n) => ({ signature: sig(n), err: null, slot: 1, blockTime: null, memo: null, confirmationStatus: "confirmed" })) : method === "getTransaction" ? txBody : null;
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
    });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});
afterAll(() => new Promise<void>((r) => server.close(() => r())));

const env = (): ServerEnv => ({ cluster: "localnet", rpcUrl: url, explorerRpc: url, programId: "11111111111111111111111111111111" as never, reserveIndex: 0, configAddress: null, squadsMultisig: null, allowlist: [], paymentsOwner: null });
const reserve = { addresses: { reserve: "Res1111111111111111111111111111111111111111", config: "Cfg" } } as unknown as ReserveView;

describe("readEvents: one signature page on the reserve account, a time budget instead of a 503", () => {
  it("decodes every signature within the budget", async () => {
    txCalls = 0;
    const r = await readEvents(env(), reserve, { budgetMs: 60_000 });
    expect(r).toMatchObject({ capital: [], claims: [], registrations: [], missing: 0, windowStart: null });
    expect(txCalls).toBe(3);
  });

  it("past the budget, answers with what it has and counts the rest as missing", async () => {
    txCalls = 0;
    let t = 0;
    const r = await readEvents(env(), reserve, { budgetMs: 0, now: () => t++ });
    expect(r.missing).toBe(3);
    expect(txCalls).toBe(0);
  });

  it("a throttled getTransaction is missing, not a failed read", async () => {
    txStatus = 429;
    try {
      const r = await readEvents(env(), reserve, { budgetMs: 60_000 });
      expect(r.missing).toBe(3);
    } finally {
      txStatus = 200;
    }
  });
});

describe("readEvents: an event the client does not know (audit #5 A-R3-4)", () => {
  it("skips the unknown event, counts it as undecoded and does not fail the read", async () => {
    const program = env().programId as string;
    const authority = await eventAuthorityPda({ programAddress: program as never });
    const data = getBase58Decoder().decode(Uint8Array.from([...EVENT_IX_TAG, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]));
    txBody = {
      slot: 1,
      blockTime: null,
      meta: { err: null, innerInstructions: [{ index: 0, instructions: [{ programIdIndex: 0, accounts: [1], data }] }], loadedAddresses: { writable: [], readonly: [] } },
      transaction: { signatures: ["Unk1".padEnd(88, "1")], message: { accountKeys: [program, authority] } },
    };
    try {
      const r = await readEvents(env(), { addresses: { reserve: "Unk11111111111111111111111111111111111111111", config: "Cfg" } } as unknown as ReserveView, { budgetMs: 60_000 });
      expect(r).toMatchObject({ capital: [], claims: [], missing: 0, undecoded: 3 });
    } finally {
      txBody = null;
    }
  });
});

describe("Lru (audit #4 A-4: evict the least recently used, never clear the whole cache)", () => {
  it("keeps the recently read keys", () => {
    const c = new Lru<string, number>(2);
    c.set("a", 1);
    c.set("b", 2);
    expect(c.get("a")).toBe(1);
    c.set("c", 3);
    expect([c.has("a"), c.has("b"), c.has("c"), c.size]).toEqual([true, false, true, 2]);
  });
});
