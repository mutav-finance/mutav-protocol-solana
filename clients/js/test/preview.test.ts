import { describe, expect, test } from 'bun:test';
import {
  NAV_SCALE,
  externalDepositStop,
  previewDepositFulfil,
  previewRedeemFulfil,
  coverageFromAccounts,
} from '../src';
import { blankConfig, blankState } from './fakes';

const BRL = 1_000_000n;

/** An external slot of 10,000, posted at 1,000, that counts in full up to a 50% cap at a 10% haircut. */
const slot = { value: 10_000n * BRL, postedAt: 1_000n, maxAgeSecs: 3_600, markdownBps: 0, capBps: 5_000, haircutBps: 1_000, flags: 0 };

function reserve(over: Partial<ReturnType<typeof blankState>> = {}) {
  const config = { ...blankConfig(), coverageRatioBps: 10_000 };
  const state = { ...blankState(), version: 1, ...over };
  return { config, state };
}

describe('coverageFromAccounts', () => {
  test('reads the snapshot the program reads (BRS only)', () => {
    const { config, state } = reserve({
      brsBalance: 100_000n * BRL,
      remainingCoverTotal: 60_000n * BRL,
      provisions: 5_000n * BRL,
    });
    const s = coverageFromAccounts(config, state);
    expect(s.surplus).toBe(40_000n * BRL);
    expect(s.stableAssets).toBe(100_000n * BRL);
    expect(s.freeCapital).toBe(s.surplus);
    expect(s.liquidBudget).toBe(95_000n * BRL);
    expect(s.netAssets).toBe(95_000n * BRL);
  });

  test('below c = 1 the provisions bind coverage required (ADR 0016)', () => {
    const { config, state } = reserve({
      brsBalance: 10_000n * BRL,
      remainingCoverTotal: 60_000n * BRL,
      provisions: 9_000n * BRL,
    });
    const s = coverageFromAccounts({ ...config, coverageRatioBps: 1_000 }, state);
    expect(s.coverageRequired).toBe(9_000n * BRL);
    expect(s.freeCapital).toBe(1_000n * BRL);
    expect(s.liquidBudget).toBe(1_000n * BRL);
    const low = coverageFromAccounts({ ...config, coverageRatioBps: 1_000 }, { ...state, provisions: 0n });
    expect(low.coverageRequired).toBe(6_000n * BRL);
    expect(low.freeCapital).toBe(4_000n * BRL);
  });

  test("the config's stress buffer enters coverage required (ADR 0022)", () => {
    const { config, state } = reserve({
      brsBalance: 30_000n * BRL,
      remainingCoverTotal: 100_000n * BRL,
      provisions: 4_000n * BRL,
    });
    const c = { ...config, coverageRatioBps: 1_000, caps: { ...config.caps, stressBuffer: 19_000n * BRL } };
    const s = coverageFromAccounts(c, state);
    expect(s.coverageRequired).toBe(23_000n * BRL);
    expect(s.freeCapital).toBe(7_000n * BRL);
  });

  test('counts the cached slot totals while fresh: par in NAV, the haircut in the gate (ADR 0041)', () => {
    const { config, state } = reserve({
      brsBalance: 40_000n * BRL,
      remainingCoverTotal: 45_000n * BRL,
      heldParTotal: 10_000n * BRL,
      heldValueTotal: 9_000n * BRL,
      heldValuedAt: 1_000n,
    });
    const c = { ...config, maxValueAgeSecs: 60, maxHeldBps: 4_000, caps: { ...config.caps, maxClaimPerPeriod: 20_000n * BRL } };
    const fresh = coverageFromAccounts(c, state, { now: 1_060n });
    expect([fresh.totalAssets, fresh.stableAssets, fresh.netAssets]).toEqual([50_000n * BRL, 49_000n * BRL, 50_000n * BRL]);
    expect(fresh.freeCapital).toBe(4_000n * BRL);
    expect(fresh.liquidBudget).toBe(40_000n * BRL);
    // A second too old, or no age limit: the totals count 0 (fail closed).
    for (const s of [coverageFromAccounts(c, state, { now: 1_061n }), coverageFromAccounts({ ...c, maxValueAgeSecs: 0 }, state, { now: 1_000n })]) {
      expect([s.totalAssets, s.stableAssets]).toEqual([40_000n * BRL, 40_000n * BRL]);
      expect(s.underCovered).toBe(true);
    }
    // The settlement floor is no part of the snapshot: a fill is checked on what it leaves (ADR 0045).
    const floored = coverageFromAccounts(c, state, { now: 1_060n, external: slot });
    expect(floored.liquidBudget).toBe(40_000n * BRL);
    // With the slot it is valued now, as a fill does: an old cache does not matter, the slot's own age does.
    expect(coverageFromAccounts(c, { ...state, heldValuedAt: 0n, heldParTotal: 0n }, { now: 1_500n, external: slot })).toEqual(floored);
    const stale = coverageFromAccounts(c, state, { now: 5_000n, external: slot });
    expect([stale.totalAssets, stale.stableAssets]).toEqual([40_000n * BRL, 40_000n * BRL]);
    expect(coverageFromAccounts({ ...c, maxValueAgeSecs: 0 }, state, { now: 1_060n, external: slot }).totalAssets).toBe(40_000n * BRL);
    // A reserve with no slot reads no clock.
    expect(coverageFromAccounts(config, { ...state, heldParTotal: 0n, heldValueTotal: 0n }).totalAssets).toBe(40_000n * BRL);
  });

  test('a deposit fill waits until the whole external value counts; a redemption fill keeps the floor (ADR 0043)', () => {
    const { config, state } = reserve({ brsBalance: 30_000n * BRL, sharesOutstanding: 50_000n * BRL, heldParTotal: 20_000n * BRL, heldValueTotal: 20_000n * BRL, heldValuedAt: 1_000n });
    const c = { ...config, maxValueAgeSecs: 60, maxHeldBps: 5_000, caps: { ...config.caps, maxClaimPerPeriod: 20_000n * BRL } };
    const x = { ...slot, value: 20_000n * BRL };
    const deposits = (external: typeof x, cfg = c, now = 1_000n) => previewDepositFulfil(cfg, state, [1_000n * BRL], { now, external });
    expect(deposits(x).fills[0]!.shares).toBe(1_000n * BRL);
    for (const [external, cfg, now, stoppedBy] of [
      [{ ...x, flags: 1 }, c, 1_000n, 'ExternalRaisePending'],
      [x, c, 4_601n, 'ExternalValueStale'],
      [x, { ...c, maxValueAgeSecs: 0 }, 1_000n, 'ExternalValueStale'],
      [{ ...x, markdownBps: 1 }, c, 1_000n, 'ExternalMarkedDown'],
      [{ ...x, capBps: 1_000 }, c, 1_000n, 'ExternalCapExceeded'],
    ] as const) {
      expect(deposits(external, cfg, now)).toEqual({ fills: [], stoppedBy });
    }
    // Nothing booked, nothing left out: a marked-down empty slot stops no fill.
    expect(externalDepositStop(c, state, { ...x, value: 0n, markdownBps: 10_000 }, 9_999n)).toBeNull();
    const heads = [{ seq: 0n, shares: 5_000n * BRL }, { seq: 1n, shares: 6_000n * BRL }];
    const out = previewRedeemFulfil(c, state, heads, { now: 1_000n, external: x });
    expect(out.fills.map((f) => f.assets)).toEqual([5_000n * BRL]);
    expect(out.stoppedBy).toBe('InsufficientLiquidBalance');
    // Without the slot's value the floor does not apply: both fill.
    expect(previewRedeemFulfil(c, state, heads, { now: 1_000n }).fills).toHaveLength(2);
  });

  test('a redemption fill may leave exactly the settlement floor, on the booked value (ADR 0045)', () => {
    // The LiteSVM cases of tests/tests/external.rs: 40,000 in BRS, 10,000 booked, a floor of 75%.
    const { config, state } = reserve({ brsBalance: 40_000n * BRL, sharesOutstanding: 50_000n * BRL });
    const c = { ...config, maxValueAgeSecs: 60, maxHeldBps: 2_500, caps: { ...config.caps, maxClaimPerPeriod: 1_000n * BRL } };
    const fill = (shares: bigint[], external: typeof slot = slot, cfg = c, now = 1_000n) => previewRedeemFulfil(cfg, state, shares.map((s, i) => ({ seq: BigInt(i), shares: s })), { now, external });
    expect(fill([10_000n * BRL])).toMatchObject({ fills: [{ assets: 10_000n * BRL }], stoppedBy: null });
    expect(fill([10_000n * BRL + 1n])).toEqual({ fills: [], stoppedBy: 'InsufficientLiquidBalance' });
    // Split in eight it ends at the same balance, and one unit more waits.
    const split = fill([...Array(7).fill(1_250n * BRL), 1_250n * BRL]);
    expect([split.fills.length, split.stoppedBy]).toEqual([8, null]);
    const nine = previewRedeemFulfil(c, state, [...Array(8).fill(1_250n * BRL), 1n].map((s, i) => ({ seq: BigInt(i), shares: s })), { now: 1_000n, external: slot, count: 9 });
    expect([nine.fills.length, nine.stoppedBy]).toEqual([8, 'InsufficientLiquidBalance']);
    // A stale slot counts 0 (a share is worth 0.8) and still limits the fill to 10,000.
    expect(fill([12_500n * BRL], slot, c, 9_999n).fills[0]!.assets).toBe(10_000n * BRL);
    expect(fill([12_501n * BRL], slot, c, 9_999n).stoppedBy).toBe('InsufficientLiquidBalance');
    // A 100% floor refuses any fill while the slot holds value, and none once it is empty.
    const full = { ...c, maxHeldBps: 0 };
    expect(fill([1n], slot, full).stoppedBy).toBe('InsufficientLiquidBalance');
    expect(fill([30_000n * BRL], { ...slot, value: 0n }, full).fills).toHaveLength(1);
  });
});

describe('previewDepositFulfil', () => {
  test('first deposit at 1.0, later ones at the running NAV', () => {
    const { config, state } = reserve();
    const { fills, stoppedBy } = previewDepositFulfil(config, state, [5_000n * BRL, 1_000n * BRL]);
    expect(stoppedBy).toBeNull();
    expect(fills[0]).toEqual({ assets: 5_000n * BRL, shares: 5_000n * BRL, nav: NAV_SCALE });
    // (5e9 + 1) / (5e9 + 1) = 1.0 exactly.
    expect(fills[1]).toEqual({ assets: 1_000n * BRL, shares: 1_000n * BRL, nav: NAV_SCALE });
  });

  test('fees raise the price', () => {
    const { config, state } = reserve({ brsBalance: 2_000n, sharesOutstanding: 1_000n });
    const [f] = previewDepositFulfil(config, state, [1_000n]).fills;
    // floor(1000 × 1001 / 2001) = 500.
    expect(f!.shares).toBe(500n);
  });

  test('stops where the program stops: underwater, zero shares, price limit (ADR 0029)', () => {
    const under = reserve({ brsBalance: 6n, provisions: 5n, sharesOutstanding: 10_000_000_000n });
    expect(previewDepositFulfil(under.config, under.state, [1_000n]).stoppedBy).toBe('ReserveUnderwater');
    const { config, state } = reserve({ brsBalance: 2_000n, sharesOutstanding: 1_000n });
    expect(previewDepositFulfil(config, state, [1n]).stoppedBy).toBe('RequestTooSmall');
    const r = previewDepositFulfil(config, state, [1_000n, { assets: 1_000n, minSharesOut: 1_000n }]);
    expect(r.fills.length).toBe(1);
    expect(r.stoppedBy).toBe('PriceLimitNotMet');
  });
});

describe('previewRedeemFulfil (whole fills only)', () => {
  const base = () =>
    reserve({
      brsBalance: 10_000n,
      sharesOutstanding: 10_000n,
      remainingCoverTotal: 7_000n,
    });

  test('fills FIFO while each fits free capital', () => {
    const { config, state } = base();
    const r = previewRedeemFulfil(config, state, [
      { seq: 0n, shares: 1_000n },
      { seq: 1n, shares: 1_500n },
      { seq: 2n, shares: 1_000n },
    ]);
    // free capital 3,000: 1,000 then 1,500 fit; 1,000 more does not (500 left).
    expect(r.fills.map((f) => f.seq)).toEqual([0n, 1n]);
    expect(r.fills[0]!.assets).toBe(1_000n);
    expect(r.stoppedBy).toBe('InsufficientFreeCapital');
  });

  test('max_assets binds', () => {
    const { config, state } = base();
    const r = previewRedeemFulfil(
      config,
      state,
      [{ seq: 0n, shares: 1_000n }],
      { maxAssets: 999n },
    );
    expect(r.fills).toEqual([]);
    expect(r.stoppedBy).toBe('InsufficientFreeCapital');
  });

  test('a request worth nothing stops the batch (ADR 0029)', () => {
    const { config, state } = reserve({ brsBalance: 1_000n, sharesOutstanding: 1_000_000n });
    const r = previewRedeemFulfil(config, state, [
      { seq: 0n, shares: 1n },
      { seq: 1n, shares: 999_999n },
    ]);
    expect(r.fills).toEqual([]);
    expect(r.stoppedBy).toBe('RequestTooSmall');
  });

  test('honours the price limit', () => {
    const { config, state } = base();
    const r = previewRedeemFulfil(config, state, [
      { seq: 0n, shares: 1_000n },
      { seq: 1n, shares: 1_000n, minAssetsOut: 1_001n },
    ]);
    expect(r.fills.map((f) => f.seq)).toEqual([0n]);
    expect(r.stoppedBy).toBe('PriceLimitNotMet');
  });

  test('an underwater reserve refuses, near zero too (ADR 0029)', () => {
    const zero = reserve({ brsBalance: 5n, provisions: 5n, remainingCoverTotal: 5n, sharesOutstanding: 10n });
    expect(previewRedeemFulfil(zero.config, zero.state, [{ seq: 0n, shares: 1n }]).stoppedBy).toBe('ReserveUnderwater');
    // BRS = provisions + 1 behind 10¹⁰ shares: NAV below 10⁻⁹.
    const near = reserve({ brsBalance: 6n, provisions: 5n, remainingCoverTotal: 6n, sharesOutstanding: 10_000_000_000n });
    expect(previewRedeemFulfil(near.config, near.state, [{ seq: 0n, shares: 1n }]).stoppedBy).toBe('ReserveUnderwater');
  });

  test('stops at count', () => {
    const { config, state } = base();
    const reqs = [0n, 1n, 2n].map((seq) => ({ seq, shares: 10n }));
    const r = previewRedeemFulfil(config, state, reqs, { count: 2 });
    expect(r.fills.length).toBe(2);
    expect(r.stoppedBy).toBeNull();
  });

  test('reports under-coverage and halts as the program would refuse', () => {
    const { config, state } = reserve({ brsBalance: 1n, remainingCoverTotal: 2n });
    expect(previewRedeemFulfil(config, state, []).stoppedBy).toBe('UnderCovered');
    const h = reserve({ brsBalance: 10n, fulfilHalted: true });
    expect(previewRedeemFulfil(h.config, h.state, []).stoppedBy).toBe('FulfilHalted');
  });

  test('below c = 1, filed claims bind coverage and fills use exactly the free capital (ADR 0016)', () => {
    // 10,000 BRS, 60,000 cover at c = 0.10 (ratio term 6,000), 9,000 filed:
    // coverage required 9,000, free capital = liquid = net assets = 1,000.
    const { config, state } = reserve({
      brsBalance: 10_000n,
      remainingCoverTotal: 60_000n,
      provisions: 9_000n,
      sharesOutstanding: 1_200n,
    });
    const c = { ...config, coverageRatioBps: 1_000 };
    const sol = coverageFromAccounts(c, state);
    expect([sol.coverageRequired, sol.freeCapital, sol.liquidBudget]).toEqual([9_000n, 1_000n, 1_000n]);
    const reqs = [0n, 1n].map((seq) => ({ seq, shares: 600n }));
    const r = previewRedeemFulfil(c, state, reqs);
    // floor(600 × 1,001 / 1,201) = 500, then floor(600 × 501 / 601) = 500.
    expect(r.fills.map((f) => f.assets)).toEqual([500n, 500n]);
    expect(r.stoppedBy).toBeNull();
  });
});
