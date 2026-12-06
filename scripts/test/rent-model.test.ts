import { describe, expect, test } from "bun:test";
import { ASSUMPTIONS, VERSIONS, depositLamports, lockedLamports, signings } from "../cost/rent-model";

describe("rent model", () => {
  test("deposit matches the rent-exempt formula", () => {
    // (128 + 377) × 5,080, the current Guarantee on mainnet.
    expect(depositLamports(377, 5_080)).toBe(2_565_400);
  });

  test("a steady book: never-closed keeps growing, tombstones grow far slower", () => {
    const s = signings(100_000);
    const [current, lean] = VERSIONS;
    const growth = (v: typeof current) => lockedLamports(v, s, 119) / lockedLamports(v, s, 107) - 1;
    // Year 9 → 10 with the active book flat: only history (or tombstones) adds.
    expect(growth(current)).toBeGreaterThan(0.1);
    expect(growth(lean)).toBeLessThan(growth(current) / 3);
  });

  test("closable layouts stop growing once the book is steady; books add a small fixed amount", () => {
    const s = signings(100_000);
    const b = VERSIONS.find((v) => v.name === "B closable")!;
    const book = VERSIONS.find((v) => v.agencyBook)!;
    const growth = lockedLamports(b, s, 119) / lockedLamports(b, s, 107) - 1;
    expect(growth).toBeLessThan(0.02);
    // 100k active / 50 per agency = 2,000 books × (128 + 256) × 5,080 lamports.
    expect(lockedLamports(book, s, 119) - lockedLamports(b, s, 119)).toBeCloseTo(2_000 * 384 * 5_080, -6);
  });

  test("the steady book holds the target active", () => {
    const s = signings(100_000);
    const active = s.slice(120 - ASSUMPTIONS.leaseMonths).reduce((a, b) => a + b, 0);
    expect(Math.round(active / 1000)).toBe(100);
  });
});
