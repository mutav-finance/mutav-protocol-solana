import { describe, expect, it } from "vitest";
import { DOC_LEASE, openDocument } from "@mutav-finance/mutav-protocol-solana";
import { demoRefsRoot, nextRef } from "../refs";
import { fromHex } from "../serde";

describe("demoRefsRoot", () => {
  const salt = "ab".repeat(32);
  it("is a v1 refs_root the lease opens against (spec 3.5.3)", async () => {
    const root = fromHex(await demoRefsRoot("lease-1", salt));
    const doc = { docType: DOC_LEASE, revision: 0, salt: fromHex(salt), document: new TextEncoder().encode("lease-1") };
    expect(await openDocument(root, doc, [])).toBe(true);
    expect(await openDocument(root, { ...doc, document: new TextEncoder().encode("lease-2") }, [])).toBe(false);
  });
  it("is salted", async () => {
    expect(await demoRefsRoot("lease-1", salt)).not.toBe(await demoRefsRoot("lease-1", "cd".repeat(32)));
  });
});

describe("nextRef", () => {
  it("increments the trailing number, keeping its width", () => {
    expect(nextRef("MTV-PF-0009", 1)).toBe("MTV-PF-0010");
    expect(nextRef("lease-demo-099", 1)).toBe("lease-demo-100");
    expect(nextRef("lease-demo-999", 1)).toBe("lease-demo-1000");
  });
  it("falls back to the demo label for entry n", () => {
    expect(nextRef("Ana Souza", 12)).toBe("lease-demo-012");
  });
});
