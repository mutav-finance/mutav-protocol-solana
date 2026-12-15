import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Accounts } from "@/components/reserve/sections/Accounts";
import { ProofCards } from "@/components/reserve/ProofCards";
import type { ReserveView } from "@/lib/view";
import { config, protocol } from "./fixtures";

const NONE = "11111111111111111111111111111111";
const addresses = Object.fromEntries(["config", "state", "vaultAuthority", "shareMint", "reserve", "pendingDeposits", "pendingRedemptions", "claims", "unsolicited", "lockedShares", "eventAuthority", "protocol"].map((k) => [k, `addr-${k}`])) as ReserveView["addresses"];

const view = (upgradeAuthority: string | null | undefined): ReserveView =>
  ({
    programId: "program-id",
    explorerRpc: "",
    addresses,
    protocol: protocol({ admin: "key-admin", pauser: "key-pauser", guardians: ["key-guardian", NONE, NONE] } as never),
    config: config({ operator: "key-operator", mutavCapitalWallet: "key-capital", treasuryAccount: "acc-fee", paymentsAccount: "acc-payments", reserveMint: "mint-brs" } as never),
    token: { mint: "mint-brs", mintOwner: null, freezeAuthority: null, supply: null, reserveFrozen: false },
    incomeInbox: { address: "acc-inbox", exists: true, amount: 0n },
    program: upgradeAuthority === undefined ? undefined : { programData: "addr-program-data", upgradeAuthority },
  }) as unknown as ReserveView;

const html = (r: ReserveView) => renderToStaticMarkup(<><ProofCards r={r} /><Accounts r={r} /></>);

describe("the Verify tab's accounts", () => {
  it("lists the program, every role key, each set guardian, the mints and every account", () => {
    const out = html(view("key-upgrade"));
    // The event authority signs the program's own event CPI; it holds nothing and is not listed.
    const listed = Object.entries(addresses).filter(([k]) => k !== "eventAuthority").map(([, v]) => v);
    for (const a of [...listed, "program-id", "addr-program-data", "key-upgrade", "key-admin", "key-pauser", "key-operator", "key-capital", "key-guardian", "acc-fee", "acc-payments", "acc-inbox", "mint-brs"]) {
      expect(out, a).toContain(`>${a} ↗<`);
    }
    expect(out).toContain("Guardian 1");
    expect(out).not.toContain("Guardian 2");
    expect(out).toContain("1 of the 3 guardian slots is set.");
  });

  it("reads a separate upgrade key as the design, and the Reserve Admin key as a deviation", () => {
    expect(html(view("key-upgrade"))).toContain("a separate key from the Reserve Admin, as designed");
    expect(html(view("key-admin"))).toContain("the same key as the Reserve Admin; the design calls for a separate key");
    expect(html(view(null))).toContain("the program cannot be upgraded");
  });

  it("shows unknown, not read, when the ProgramData read gave nothing", () => {
    const out = html(view(undefined));
    expect(out).toContain(">unknown<");
    expect(out.match(/not read: the program&#x27;s ProgramData account was not found or could not be read/g)).toHaveLength(2);
    expect(out).not.toContain("addr-program-data");
  });
});
