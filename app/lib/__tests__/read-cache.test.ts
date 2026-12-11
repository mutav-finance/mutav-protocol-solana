import { describe, expect, it } from "vitest";
import { cachedInvestorRead, cachedPageRead, cachedRead, clearReadCache, HEAVY_TTL_MS, MAX_PAGE_KEYS, FRESH_TTL_MS, MAX_INVESTOR_KEYS, READ_TTL_MS } from "../server/read-cache";
import { parseOwner } from "../server/owner";

describe("A2 in-process read cache", () => {
  it("reads the chain once per TTL, whatever the query string", async () => {
    clearReadCache();
    let reads = 0;
    let t = 0;
    const read = async () => ++reads;
    const now = () => t;
    expect((await cachedRead("k", read, { now })).value).toBe(1);
    t = READ_TTL_MS - 1;
    expect((await cachedRead("k", read, { now })).value).toBe(1);
    // A fresh read accepts a result up to 1 s old only.
    expect((await cachedRead("k", read, { now, fresh: true })).value).toBe(2);
    t += FRESH_TTL_MS - 1;
    expect((await cachedRead("k", read, { now, fresh: true })).value).toBe(2);
    t += READ_TTL_MS;
    expect((await cachedRead("k", read, { now })).value).toBe(3);
  });
  it("never caches a failure", async () => {
    clearReadCache();
    let n = 0;
    const read = async () => {
      n++;
      if (n === 1) throw new Error("rpc down");
      return n;
    };
    await expect(cachedRead("f", read, { now: () => 0 })).rejects.toThrow("rpc down");
    await Promise.resolve();
    expect((await cachedRead("f", read, { now: () => 1 })).value).toBe(2);
  });
});

describe("A2 investor entries cannot flush the route cache", () => {
  it("keeps the fixed keys however many distinct owners are read", async () => {
    clearReadCache();
    let reads = 0;
    const now = () => 0;
    const read = async () => ++reads;
    for (const k of ["reserve", "ledger", "operator", "squads"]) await cachedRead(k, read, { now });
    expect(reads).toBe(4);
    for (let i = 0; i < MAX_INVESTOR_KEYS * 3; i++) await cachedInvestorRead(`owner${i}`, async () => 0, { now });
    for (const k of ["reserve", "ledger", "operator", "squads"]) await cachedRead(k, read, { now });
    expect(reads).toBe(4);
  });
  it("evicts the least recently used owner past the bound", async () => {
    clearReadCache();
    let reads = 0;
    const now = () => 0;
    const read = async () => ++reads;
    await cachedInvestorRead("a", read, { now });
    for (let i = 1; i < MAX_INVESTOR_KEYS; i++) await cachedInvestorRead(`o${i}`, read, { now });
    // Touch "a" so "o1" is now the oldest, then overflow by one.
    await cachedInvestorRead("a", read, { now });
    const before = reads;
    await cachedInvestorRead("new", read, { now });
    await cachedInvestorRead("a", read, { now });
    expect(reads).toBe(before + 1);
    await cachedInvestorRead("o1", read, { now });
    expect(reads).toBe(before + 2);
  });
});

describe("investor ?owner= validation", () => {
  const wallet = "11111111111111111111111111111111";
  it("normalises blank to no owner and trims a valid address", () => {
    expect(parseOwner(null)).toBeNull();
    expect(parseOwner("  ")).toBeNull();
    expect(parseOwner(` ${wallet} `)).toBe(wallet);
  });
  it("rejects anything that is not an address", () => {
    for (const bad of ["x", "0".repeat(44), `${wallet}x`, "not an address at all"]) expect(parseOwner(bad)).toBeUndefined();
  });
});

describe("?fresh only after a transaction route ran (audit #4 A-3)", async () => {
  const { isFresh, noteTransaction, clearReadCache, FRESH_WINDOW_MS } = await import("../server/read-cache");
  const req = new Request("http://x/api/reserve?fresh=1");
  it("ignores ?fresh until a transaction route opens the window, and closes it after", () => {
    clearReadCache();
    expect(isFresh(req, 1_000)).toBe(false);
    noteTransaction(1_000);
    expect(isFresh(req, 1_000 + FRESH_WINDOW_MS - 1)).toBe(true);
    expect(isFresh(new Request("http://x/api/reserve"), 1_001)).toBe(false);
    expect(isFresh(req, 1_000 + FRESH_WINDOW_MS)).toBe(false);
  });
});

describe("only a recent successful transaction on this reserve opens ?fresh (audit #5 A-R3-2)", async () => {
  const { opensFresh, FRESH_TX_MAX_AGE_SECS } = await import("../server/chain");
  const reserve = { config: "Cfg", reserve: "Res" };
  const tx = (o: { err?: unknown; blockTime?: number | null; keys?: string[]; loaded?: string[] } = {}) => ({
    blockTime: o.blockTime === undefined ? 1_000 : o.blockTime,
    meta: { err: o.err ?? null, loadedAddresses: { writable: o.loaded ?? [], readonly: [] } },
    transaction: { message: { accountKeys: o.keys ?? ["Payer", "Cfg"] } },
  });
  it("opens for a recent success touching the config or the reserve account (loaded addresses included)", () => {
    expect(opensFresh(tx(), reserve, 1_010)).toBe(true);
    expect(opensFresh(tx({ keys: ["Payer"], loaded: ["Res"] }), reserve, 1_010)).toBe(true);
  });
  it("never for a failed, old, undated, missing or foreign transaction", () => {
    expect(opensFresh(tx({ err: { InstructionError: [0, "Custom"] } }), reserve, 1_010)).toBe(false);
    expect(opensFresh(tx(), reserve, 1_000 + FRESH_TX_MAX_AGE_SECS + 1)).toBe(false);
    expect(opensFresh(tx({ blockTime: null }), reserve, 1_010)).toBe(false);
    expect(opensFresh(null, reserve, 1_010)).toBe(false);
    expect(opensFresh(tx({ keys: ["Payer", "Other"] }), reserve, 1_010)).toBe(false);
  });
});

describe("agency pages are cached per agency:from (audit #5 A-R3-3)", () => {
  it("reads a page once per heavy TTL, and many pages never evict the fixed keys", async () => {
    clearReadCache();
    let reads = 0;
    let t = 0;
    const now = () => t;
    const read = async () => ++reads;
    await cachedRead("accounts", read, { now });
    expect((await cachedPageRead("aa:0", read, { now, ttlMs: HEAVY_TTL_MS })).value).toBe(2);
    t = HEAVY_TTL_MS - 1;
    expect((await cachedPageRead("aa:0", read, { now, ttlMs: HEAVY_TTL_MS })).value).toBe(2);
    for (let i = 0; i <= MAX_PAGE_KEYS; i++) await cachedPageRead(`p:${i}`, read, { now, ttlMs: HEAVY_TTL_MS });
    const before = reads;
    expect((await cachedRead("accounts", read, { now, ttlMs: HEAVY_TTL_MS })).value).toBe(1);
    expect(reads).toBe(before);
  });
});
