/**
 * The simulation's amounts: the plan's pilot-size figures (ADR 0028 and the
 * phases' own) divided by one scale, and what each phase needs. The program's
 * fixed amounts do not scale: the 10 locked shares of every reserve, and the
 * new-cover budget, which counts whole BRS.
 */
import { LOCKED_MIN_SHARES, type CapsInput } from "@mutav-finance/mutav-protocol-solana";

export const BRS = 1_000_000n;
/** BRS at hand in the round-1 wallets (2026-12-15). */
export const AVAILABLE_BRS = 7_000n * BRS;

export type Amounts = { scale: number; at: (plan: number) => bigint; caps: CapsInput; newCoverBudget: bigint };

export function amounts(scale: number): Amounts {
  if (!Number.isInteger(scale) || scale < 1) throw new Error(`--scale must be a whole number of at least 1, got ${scale}`);
  const at = (plan: number) => (BigInt(plan) * BRS) / BigInt(scale);
  return {
    scale,
    at,
    newCoverBudget: at(1_350_000),
    caps: {
      maxTvl: at(1_000_000),
      maxCoverPerGuarantee: at(120_000),
      maxClaimPerCall: at(15_000),
      maxClaimPerPeriod: at(20_000),
      minRequest: at(1_000),
      maxRequest: at(100_000),
      maxNavMoveBps: 10_000,
      stressBuffer: at(19_000),
      maxQueueWaitSecs: 0n,
      maxReinstateAge: 0n,
    },
  };
}

/** Per phase, in pilot-size BRS: what it works with beyond the 10 locked shares, how many reserves it opens, and what stays in a live reserve after it. */
const PLAN: { phase: string; work: number; reserves: number; held: number }[] = [
  { phase: "P1", work: 0, reserves: 1, held: 0 },
  { phase: "P11-start", work: 10_000, reserves: 1, held: 10_000 },
  { phase: "P2", work: 0, reserves: 0, held: 0 },
  { phase: "P3", work: 20_000, reserves: 1, held: 0 },
  { phase: "P4", work: 32_000, reserves: 1, held: 0 },
  { phase: "P5", work: 25_000, reserves: 1, held: 0 },
  { phase: "P6", work: 62_000, reserves: 1, held: 0 },
  { phase: "P7", work: 66_000, reserves: 1, held: 0 },
  { phase: "P8", work: 25_000, reserves: 1, held: 0 },
  { phase: "P9", work: 105_000, reserves: 1, held: 0 },
  // The freeze reserve uses a mint the runner creates: no BRS.
  { phase: "PF", work: 0, reserves: 0, held: 0 },
  { phase: "P10", work: 45_000, reserves: 1, held: 0 },
  { phase: "P11", work: 0, reserves: 0, held: 0 },
  { phase: "P12", work: 10_000, reserves: 1, held: 0 },
];

/** SOL the throwaway wallets need per phase: account rent and fees, rounded up. The deploy is apart (`deploySol`). */
const SOL: Record<string, number> = { P1: 0.6, P2: 0.1, P10: 0.4 };
export const phaseSol = (phase: string) => SOL[phase] ?? 0.2;

export type Need = { phase: string; brs: bigint; sol: number; /** BRS locked or held in earlier reserves when the phase starts. */ tiedUp: bigint };

export function needs(scale: number): { phases: Need[]; peakBrs: bigint; lockedBrs: bigint; sol: number } {
  const { at } = amounts(scale);
  let tiedUp = 0n;
  let lockedBrs = 0n;
  let peakBrs = 0n;
  const phases = PLAN.map((p) => {
    const locked = BigInt(p.reserves) * LOCKED_MIN_SHARES;
    const n: Need = { phase: p.phase, brs: at(p.work) + locked, sol: phaseSol(p.phase), tiedUp };
    if (tiedUp + n.brs > peakBrs) peakBrs = tiedUp + n.brs;
    tiedUp += locked + at(p.held);
    lockedBrs += locked;
    return n;
  });
  return { phases, peakBrs, lockedBrs, sol: phases.reduce((t, p) => t + p.sol, 0) };
}

/** Rent of a program of `bytes` at `lamportsPerByte` (round 1 paid 3.28 SOL for 645,773 bytes), and the same again for a temporary buffer on an upgrade. */
export const deploySol = (bytes: number, lamportsPerByte = 5_080) => (bytes * lamportsPerByte) / 1e9;

/** Every reason `scale` breaks one of the program's own minimums or a phase's arithmetic; empty when it works. */
export function scaleProblems(scale: number): string[] {
  const { at, caps } = amounts(scale);
  const out: string[] = [];
  const need = (ok: boolean, why: string) => void (ok || out.push(why));
  if ((1_000n * BRS) % BigInt(scale) !== 0n) out.push(`the scale must divide ${1_000n * BRS} base units, so every amount is exact`);
  need(caps.minRequest >= BRS, `min_request would be ${caps.minRequest} base units: below 1 BRS the exit below a tenth of it and the ±1 edges lose their meaning`);
  need(at(1_000) % BRS === 0n, "the new-cover budget counts whole BRS: a phase's smallest cover (R$1,000 in the plan) must stay a whole number");
  // P4 and P9 register cover up to exactly the coverage limit, in one guarantee.
  const p4 = (at(30_000) + LOCKED_MIN_SHARES) * 4n;
  need(p4 <= caps.maxCoverPerGuarantee + at(15_000), `the 10 locked BRS do not scale: P4 would need ${p4} base units of cover in one guarantee to reach the coverage limit, above the cap of ${caps.maxCoverPerGuarantee}`);
  need(at(30_000) + LOCKED_MIN_SHARES >= caps.stressBuffer, "P4's capital would not cover the stress buffer");
  // P7 files claims worth the whole reserve.
  need(at(30_000) + LOCKED_MIN_SHARES <= at(42_000), "the 10 locked BRS do not scale: P7's cover would not reach the whole reserve");
  return out;
}

/** `1234567` base units as `1.234567`. */
export const fmt = (x: bigint) => `${x / BRS}.${String(x % BRS).padStart(6, "0")}`.replace(/\.?0+$/, "");
