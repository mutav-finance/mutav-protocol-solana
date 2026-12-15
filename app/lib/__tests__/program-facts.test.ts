import { describe, expect, it } from "vitest";
import { getAddressEncoder, type Address } from "@solana/kit";
import { cachedProgramFacts, fetchBatched, programFacts } from "../server/chain";
import { clearReadCache } from "../server/read-cache";

const KEY = "SysvarC1ock11111111111111111111111111111111" as Address;

/** A ProgramData head: variant 3, a slot, then the authority option and key. */
function head(authority: Address | null, variant = 3): Uint8Array {
  const d = new Uint8Array(45);
  new DataView(d.buffer).setUint32(0, variant, true);
  d[4] = 7;
  if (authority) {
    d[12] = 1;
    d.set(getAddressEncoder().encode(authority), 13);
  }
  return d;
}

describe("programFacts", () => {
  it("reads the upgrade authority from ProgramData", () => {
    expect(programFacts("PD", head(KEY))).toEqual({ programData: "PD", upgradeAuthority: KEY });
  });
  it("reads none when the option is unset", () => {
    expect(programFacts("PD", head(null))).toEqual({ programData: "PD", upgradeAuthority: null });
  });
  it("is undefined when the account is missing, short or not a ProgramData", () => {
    expect(programFacts("PD", null)).toBeUndefined();
    expect(programFacts("PD", head(KEY).subarray(0, 44))).toBeUndefined();
    expect(programFacts("PD", head(KEY, 2))).toBeUndefined();
  });
  it("is undefined, not 'none', for an option tag that is neither 0 nor 1", () => {
    const d = head(KEY);
    d[12] = 2;
    expect(programFacts("PD", d)).toBeUndefined();
  });
});

describe("cachedProgramFacts", () => {
  const good = { programData: "PD", upgradeAuthority: KEY };
  it("reuses a read for a minute, then reads again", async () => {
    let reads = 0;
    const read = async () => (reads++, good);
    expect(await cachedProgramFacts("a", read, () => 0)).toEqual(good);
    expect(await cachedProgramFacts("a", read, () => 59_000)).toEqual(good);
    expect(reads).toBe(1);
    await cachedProgramFacts("a", read, () => 61_000);
    expect(reads).toBe(2);
  });
  it("is undefined when the read fails: never the older value shown as current", async () => {
    expect(await cachedProgramFacts("b", async () => good, () => 0)).toEqual(good);
    const down = async () => {
      throw new Error("fetch failed");
    };
    expect(await cachedProgramFacts("b", down, () => 61_000)).toBeUndefined();
  });
  it("does not ask again for a few seconds after a failed read, and still answers undefined", async () => {
    let reads = 0;
    const down = async () => {
      reads++;
      throw new Error("HTTP 429");
    };
    const up = async () => (reads++, good);
    expect(await cachedProgramFacts("c", down, () => 0)).toBeUndefined();
    expect(await cachedProgramFacts("c", up, () => 4_000)).toBeUndefined();
    expect(reads).toBe(1);
    expect(await cachedProgramFacts("c", up, () => 5_000)).toEqual(good);
    expect(reads).toBe(2);
  });
  it("clearReadCache forgets a failed read too", async () => {
    const down = async () => {
      throw new Error("HTTP 429");
    };
    expect(await cachedProgramFacts("d", down, () => 0)).toBeUndefined();
    clearReadCache();
    expect(await cachedProgramFacts("d", async () => good, () => 1_000)).toEqual(good);
  });
});

describe("fetchBatched: the fixed accounts and the products in as few calls as the 100-account limit allows", () => {
  const calls: number[][] = [];
  const fetch = async (xs: number[]) => (calls.push(xs), xs.map((x) => `acc${x}`));
  const fixed = [-1, -2, -3, -4, -5, -6, -7, -8];
  const extra = (n: number) => Array.from({ length: n }, (_, i) => i);
  it("reads the pilot's 4 product addresses in the fixed call", async () => {
    calls.length = 0;
    const out = await fetchBatched(fixed, extra(4), fetch);
    expect(calls).toEqual([[...fixed, 0, 1, 2, 3]]);
    expect(out).toEqual({ fixed: fixed.map((x) => `acc${x}`), extra: ["acc0", "acc1", "acc2", "acc3"] });
  });
  it("fills the fixed call to 100 and reads only the overflow in further calls, dropping nothing", async () => {
    calls.length = 0;
    const out = await fetchBatched(fixed, extra(92), fetch);
    expect(calls.map((c) => c.length)).toEqual([100]);
    calls.length = 0;
    const more = await fetchBatched(fixed, extra(256), fetch);
    expect(calls.map((c) => c.length)).toEqual([100, 100, 64]);
    expect(more.fixed).toEqual(out.fixed);
    expect(more.extra).toEqual(extra(256).map((x) => `acc${x}`));
  });
});
