import { describe, expect, it } from "vitest";
import { allowlistedFillCount, deadSeqsAtHead, depositHead, externalStopOf, limitWithSlippage, redeemHead } from "../queue";
import { BRL, config as reserveConfig, state } from "./fixtures";

/** The reserve config with the protocol's pause flag, as `withPause` gives it. */
const config = (over: Record<string, unknown> = {}) => ({ paused: false, ...reserveConfig(), ...over }) as ReturnType<typeof reserveConfig> & { paused: boolean };

const sol = { netAssets: 100_000n * BRL, stableAssets: 50_000n * BRL, freeCapital: 5_000n * BRL, liquidBudget: 50_000n * BRL, underCovered: false };
const st = state({ depositHead: 0n, redeemHead: 0n, sharesOutstanding: 100_000n * BRL, fulfilHalted: false, mode: 0 } as never);
const dep = (seq: bigint, owner: string, assets: bigint, minSharesOut = 0n) => ({ address: `D${seq}`, data: { status: 0, seq, owner, assets, minSharesOut } });
const red = (seq: bigint, owner: string, shares: bigint, minAssetsOut = 0n) => ({ address: `R${seq}`, data: { status: 0, seq, owner, shares, minAssetsOut } });
const L = (deposits: unknown[], redeems: unknown[] = []) => ({ deposits, redeems }) as never;

describe("queue heads (Q-2 / F10 explanation)", () => {
  it("a head that fits fills", () => {
    expect(depositHead(config(), st, sol, L([dep(0n, "A", 1_000n * BRL)]), ["A"])!.stuck).toEqual([]);
    expect(redeemHead(config(), st, sol, L([], [red(0n, "A", 1_000n * BRL)]))!.stuck).toEqual([]);
    expect(depositHead(config(), st, sol, L([]), null)).toBeNull();
  });
  it("explains a deposit the external slot stops, and why only when it does (ADR 0043)", () => {
    const slot = { value: 10n, postedAt: 100n, maxAgeSecs: 60, markdownBps: 0, capBps: 10_000, haircutBps: 0, flags: 0 };
    const stop = (over: object, now = 100n) => externalStopOf({ config: config({ maxValueAgeSecs: 60 }), state: { brsBalance: 90n }, external: { ...slot, ...over }, now } as never);
    const stuck = (s: ReturnType<typeof stop>) => depositHead(config(), st, sol, L([dep(0n, "A", 1_000n * BRL)]), null, s)!.stuck;
    expect(stuck(stop({}))).toEqual([]);
    expect(stuck(stop({}, 161n)).join()).toMatch(/too old to count/);
    expect(stuck(stop({ flags: 1 })).join()).toMatch(/pending/);
    expect(externalStopOf({ external: null } as never)).toBeNull();
  });
  it("explains a redemption that needs more than free capital", () => {
    const h = redeemHead(config(), st, sol, L([], [red(0n, "A", 6_000n * BRL)]))!;
    expect(h.value).toBe(6_000n * BRL);
    expect(h.stuck.join()).toMatch(/needs R\$\s6,000\.00 and only R\$\s5,000\.00 is available \(free capital\)/);
  });
  it("explains a redemption that would leave less than the settlement floor (ADR 0045)", () => {
    // 40,000 in BRS, 10,000 booked outside, a floor of 75%: 10,000 may leave.
    const cfg = config({ maxHeldBps: 2_500 });
    const c = { ...cfg, caps: { ...cfg.caps, maxClaimPerPeriod: 0n } };
    const s = { ...st, brsBalance: 40_000n * BRL, provisions: 0n };
    const free = { ...sol, freeCapital: 40_000n * BRL, liquidBudget: 40_000n * BRL };
    const stuck = (assets: bigint, value = 10_000n * BRL) => redeemHead(c, s, free, L([], [red(0n, "A", assets)]), null, { value })!.stuck;
    expect(stuck(10_000n * BRL)).toEqual([]);
    expect(stuck(10_000n * BRL + 1n).join()).toMatch(/below the settlement floor/);
    expect(stuck(30_000n * BRL, 0n)).toEqual([]);
  });
  it("explains unmet price limits, under-coverage, the TVL cap and a de-listed owner", () => {
    expect(redeemHead(config(), st, sol, L([], [red(0n, "A", 1_000n * BRL, 2_000n * BRL)]))!.stuck.join()).toMatch(/price limit is not met/);
    expect(redeemHead(config(), { ...st, mode: 1 }, sol, L([], [red(0n, "A", 1n)]))!.stuck.join()).toMatch(/under-covered/);
    expect(depositHead(config(), st, sol, L([dep(0n, "A", 1_000n * BRL, 2_000n * BRL)]), null)!.stuck.join()).toMatch(/price limit is not met/);
    expect(depositHead(config(), st, sol, L([dep(0n, "A", 1_000n * BRL)]), ["B"])!.stuck.join()).toMatch(/not on the current allowlist/);
    expect(depositHead(config({ caps: { ...config().caps, maxTvl: 50_500n * BRL } } as never), st, sol, L([dep(0n, "A", 1_000n * BRL)]), null)!.stuck.join()).toMatch(/max TVL/);
  });
  it("explains an underwater reserve on both sides, and live under-coverage on the redeem side", () => {
    // 10 shares outstanding, nothing behind them: NAV per share is below its smallest unit (require_not_underwater).
    const wet = { ...sol, netAssets: 0n };
    const s0 = { ...st, sharesOutstanding: 10_000_000n };
    expect(depositHead(config(), s0, wet, L([dep(0n, "A", 1_000n * BRL)]), null)!.stuck.join()).toMatch(/underwater/);
    expect(redeemHead(config(), s0, wet, L([], [red(0n, "A", 1n)]))!.stuck.join()).toMatch(/underwater/);
    // mode is still 0 (not refreshed), but coverage is short now: fulfil_redeems recomputes it.
    expect(redeemHead(config(), st, { ...sol, underCovered: true }, L([], [red(0n, "A", 1n)]))!.stuck.join()).toMatch(/under-covered/);
  });
  it("sets a price limit a little under the preview", () => {
    expect(limitWithSlippage(10_000n, 100)).toBe(9_900n);
    expect(limitWithSlippage(0n, 100)).toBe(0n);
  });
  it("fills deposits only up to the first de-listed owner", () => {
    expect(allowlistedFillCount(st, L([dep(0n, "A", 1n), dep(1n, "B", 1n)]), ["A"], 8)).toEqual({ count: 1, blocked: { seq: 1n, owner: "B" } });
    expect(allowlistedFillCount(st, L([dep(0n, "A", 1n)]), ["A"], 8).blocked).toBeNull();
  });
});

describe("dead seqs at the head (advance_queue_head, ADR 0030)", () => {
  it("counts parked, filled or closed seqs before the first pending request", () => {
    const parked = { ...dep(2n, "A", 1n), data: { ...dep(2n, "A", 1n).data, status: 2 } };
    // seq 1 closed (absent), seq 2 parked, seq 3 pending.
    const ledger = { deposits: [parked, dep(3n, "B", 1n)], redeems: [] } as never;
    const s = state({ depositHead: 1n, nextDepositSeq: 4n, redeemHead: 5n, nextRedeemSeq: 7n } as never);
    expect(deadSeqsAtHead(s, ledger, "deposit")).toBe(2n);
    // No pending request: everything up to the tail is dead.
    expect(deadSeqsAtHead(s, ledger, "redeem")).toBe(2n);
    expect(deadSeqsAtHead(state({ depositHead: 3n, nextDepositSeq: 4n } as never), ledger, "deposit")).toBe(0n);
  });
});
