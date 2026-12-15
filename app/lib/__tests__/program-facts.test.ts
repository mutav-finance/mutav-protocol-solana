import { describe, expect, it } from "vitest";
import { getAddressEncoder, type Address } from "@solana/kit";
import { cachedProgramFacts, programFacts } from "../server/chain";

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
});
