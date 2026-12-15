import { describe, expect, it } from "vitest";
import { getAddressEncoder, type Address } from "@solana/kit";
import { programFacts } from "../server/chain";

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
});
