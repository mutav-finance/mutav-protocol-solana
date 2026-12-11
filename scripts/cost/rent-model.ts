/**
 * On-chain data cost model: the rent deposit the program locks as the
 * guarantee book grows, per account layout ("version").
 *
 *   bun scripts/cost/rent-model.ts            # table at 5,080 lamports/byte
 *   bun scripts/cost/rent-model.ts --lpb 696  # a different rent rate
 *
 * Edit VERSIONS and ASSUMPTIONS below to iterate. Rent is a refundable
 * deposit, not a fee: it is returned when an account is closed or shrunk.
 * See docs/research/onchain-data-cost-model.md. Sizes (discriminator
 * included) are the pinned sizes in programs/mutav/src/constants.rs: the
 * pre-layout-pass row is `main` at 5ed7769, the shipped row is `main` after
 * the layout pass (#187, d30b1e8, 2026-12-10).
 */

/** One account layout of the guarantee book. */
export type Version = {
  name: string;
  /** Guarantee account size in bytes (data, without the 128-byte header). */
  guarantee: number;
  /** ClaimFiling account size in bytes. */
  claim: number;
  /** Bytes left after a finished guarantee ends: null = never closed, 0 = fully closed, n = tombstone. */
  tombstone: number | null;
  /** Bytes of one never-closed per-agency account (AgencyBook), if the layout has one. */
  agencyBook?: number;
};

export const VERSIONS: Version[] = [
  { name: "pre-layout-pass (to 2026-12-10, never closed)", guarantee: 377, claim: 380, tombstone: null },
  { name: "lean + tombstone (ADR 0036 first draft)", guarantee: 512, claim: 224, tombstone: 50 },
  { name: "B closable", guarantee: 192, claim: 160, tombstone: 0 },
  { name: "shipped: B + AgencyBook (#187, 2026-12-10)", guarantee: 192, claim: 160, tombstone: 0, agencyBook: 256 },
];

export const ASSUMPTIONS = {
  /** Rent-exempt lamports per byte incl. the 128-byte header (mainnet, 2026-11-30, SIMD-0437 step 2). */
  lamportsPerByte: 5_080,
  solBrl: 390.29,
  solUsd: 70.68,
  leaseMonths: 30,
  /** Claims tail after liability ends (spec Q35; at most 36). */
  tailMonths: 12,
  /** close_delay ≥ max_reinstate_age, before a guarantee may be shrunk. */
  closeDelayMonths: 1,
  claimsPerGuaranteeYear: 0.05,
  /** Illustrative: active guarantees per agency, to size the number of AgencyBooks. */
  guaranteesPerAgency: 50,
  rentBrl: 2_000,
  feeRate: 0.1,
  horizonMonths: 120,
};

const HEADER = 128;

/** Rent-exempt deposit of one account, in lamports. */
export const depositLamports = (bytes: number, lpb = ASSUMPTIONS.lamportsPerByte) =>
  (HEADER + bytes) * lpb;

/** Active book: logistic to `target` around year 5, then steady. */
const activeTarget = (m: number, target: number) => target / (1 + Math.exp(-0.12 * (m - 36)));

/** New guarantees signed per month; an ended lease is replaced by a new guarantee. */
export function signings(target: number, a = ASSUMPTIONS): number[] {
  const s: number[] = [];
  for (let m = 0; m < a.horizonMonths; m++) {
    if (m === 0) { s.push(activeTarget(0, target)); continue; }
    const growth = activeTarget(m, target) - activeTarget(m - 1, target);
    const replaced = m >= a.leaseMonths ? s[m - a.leaseMonths] : 0;
    s.push(Math.max(0, growth + replaced));
  }
  return s;
}

/** Lamports locked at month index `m` for version `v`. */
export function lockedLamports(v: Version, s: number[], m: number, a = ASSUMPTIONS): number {
  const ended = a.leaseMonths + a.tailMonths + a.closeDelayMonths;
  let total = 0;
  for (let k = 0; k <= m; k++) {
    const age = m - k;
    if (v.tombstone !== null && age >= ended) {
      // Filings closed; the guarantee is shrunk to a tombstone or fully closed (0).
      if (v.tombstone > 0) total += s[k] * depositLamports(v.tombstone, a.lamportsPerByte);
    } else {
      const claims = (s[k] * a.claimsPerGuaranteeYear * Math.min(a.leaseMonths, age + 1)) / 12;
      total += s[k] * depositLamports(v.guarantee, a.lamportsPerByte)
        + claims * depositLamports(v.claim, a.lamportsPerByte);
    }
  }
  if (v.agencyBook) {
    // Books are never closed: one per agency ever onboarded, sized by the peak active book.
    let peak = 0;
    for (let j = 0; j <= m; j++) {
      peak = Math.max(peak, s.slice(Math.max(0, j + 1 - a.leaseMonths), j + 1).reduce((x, y) => x + y, 0));
    }
    total += Math.ceil(peak / a.guaranteesPerAgency) * depositLamports(v.agencyBook, a.lamportsPerByte);
  }
  return total;
}

const brl = (lamports: number, a = ASSUMPTIONS) => (lamports / 1e9) * a.solBrl;

function main() {
  const a = { ...ASSUMPTIONS };
  const i = process.argv.indexOf("--lpb");
  if (i > 0) a.lamportsPerByte = Number(process.argv[i + 1]);
  const fmt = (x: number) => "R$ " + Math.round(x).toLocaleString("pt-BR");

  console.log(`Rent: ${a.lamportsPerByte} lamports/byte · SOL = R$ ${a.solBrl}\n`);
  console.log("Per guarantee");
  for (const v of VERSIONS) {
    const g = brl(depositLamports(v.guarantee, a.lamportsPerByte), a);
    const c = brl(depositLamports(v.claim, a.lamportsPerByte), a);
    const kept = v.tombstone === null ? g : v.tombstone === 0 ? 0 : brl(depositLamports(v.tombstone, a.lamportsPerByte), a);
    console.log(`  ${v.name}: deposit R$ ${g.toFixed(2)}, per claim R$ ${c.toFixed(2)}, kept after end R$ ${kept.toFixed(2)}`);
  }
  for (const target of [10_000, 100_000]) {
    const s = signings(target, a);
    console.log(`\nBook of ${target.toLocaleString("pt-BR")} active guarantees: locked deposit`);
    console.log(["year", ...VERSIONS.map((v) => v.name), "fees that year"].join(" | "));
    for (const yr of [1, 3, 5, 10]) {
      const m = yr * 12 - 1;
      const active = s.slice(Math.max(0, m + 1 - a.leaseMonths), m + 1).reduce((x, y) => x + y, 0);
      console.log([yr, ...VERSIONS.map((v) => fmt(brl(lockedLamports(v, s, m, a), a))),
        fmt(active * a.rentBrl * a.feeRate * 12)].join(" | "));
    }
  }
}

if (import.meta.main) main();
