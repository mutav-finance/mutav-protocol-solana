import { describe, expect, test } from 'bun:test';
import {
  afterCut,
  assetsFor,
  computeCoverage,
  countedPar,
  externalCounted,
  heldTotals,
  settlementFloor,
  settlementFloorHolds,
  conversionNav,
  coverageRequired,
  MIN_COVERAGE_RATIO_BPS,
  MathOverflowError,
  mulDiv,
  navPerShare,
  publishedNav,
  NAV_SCALE,
  sharesFor,
  VIRTUAL_OFFSET,
  INSTANT_EXIT,
  isValidIncomePeriod,
  takeSplit,
  claimWindowPaid,
  stressTerm,
  U64_MAX,
  isUnderwater,
  redeemSizeError,
  SUB_MINIMUM_EXIT_FLOOR_DIVISOR,
  type CoverageInputs,
} from '../src';
import { outcome, vectors } from './vectors';

describe('constants match the program', () => {
  test('scales, offset and flags', () => {
    expect(NAV_SCALE.toString()).toBe(vectors.constants.navScale);
    expect(VIRTUAL_OFFSET.toString()).toBe(vectors.constants.virtualOffset);
    expect(INSTANT_EXIT.toString()).toBe(vectors.constants.instantExit);
    expect(MIN_COVERAGE_RATIO_BPS).toBe(vectors.constants.minCoverageRatioBps);
  });
});

describe('coverageRequired (ADR 0016)', () => {
  test('c × remaining cover, rounded up, never below provisions', () => {
    // c = 0.10 on 100,000 of cover.
    expect(coverageRequired(100_000n, 1_000, 4_000n, 0n)).toBe(10_000n);
    expect(coverageRequired(100_000n, 1_000, 25_000n, 0n)).toBe(25_000n);
    // 11 × 0.1 = 1.1 → 2.
    expect(coverageRequired(11n, MIN_COVERAGE_RATIO_BPS, 0n, 0n)).toBe(2n);
    // At c ≥ 1 provisions ≤ cover never bind.
    expect(coverageRequired(100_000n, 10_000, 100_000n, 0n)).toBe(100_000n);
    expect(coverageRequired(100_000n, 15_000, 100_000n, 0n)).toBe(150_000n);
  });

  test('the stress buffer covers the next claims, up to the unprovisioned cover (ADR 0022)', () => {
    expect(coverageRequired(100_000n, 1_000, 4_000n, 19_000n)).toBe(23_000n);
    expect(coverageRequired(10_000n, 1_000, 4_000n, 19_000n)).toBe(10_000n);
    expect(coverageRequired(1_000_000n, 1_000, 4_000n, 19_000n)).toBe(100_000n);
    expect(coverageRequired(0n, 1_000, 0n, 19_000n)).toBe(0n);
    // Saturates instead of exceeding u64.
    expect(stressTerm(U64_MAX, U64_MAX - 1n, U64_MAX)).toBe(U64_MAX);
    expect(stressTerm(5n, 9n, U64_MAX)).toBe(9n);
  });

  test('the stress buffer is required, never a silent 0n (#151)', () => {
    // @ts-expect-error stressBuffer is required (tsc fails here if it turns optional again)
    expect(() => coverageRequired(100_000n, 1_000, 4_000n)).toThrow();
    // @ts-expect-error stressBuffer is required in CoverageInputs too
    expect(() => computeCoverage({ brsBalance: 1n, remainingCoverTotal: 1n, coverageRatioBps: 1_000, provisions: 0n })).toThrow();
  });
});

describe('mulDiv parity', () => {
  test.each(vectors.mulDiv.map((v: any, i: number) => [i, v]))('case %i', (_i, v: any) => {
    const [a, b, d] = [BigInt(v.a), BigInt(v.b), BigInt(v.d)];
    expect(outcome(() => mulDiv(a, b, d, 'down'))).toBe(v.down);
    expect(outcome(() => mulDiv(a, b, d, 'up'))).toBe(v.up);
  });
});

describe('share conversion parity', () => {
  test.each(vectors.conversion.map((v: any, i: number) => [i, v]))('case %i', (_i, v: any) => {
    const [x, so, na] = [BigInt(v.x), BigInt(v.sharesOutstanding), BigInt(v.netAssets)];
    expect(outcome(() => sharesFor(x, so, na))).toBe(v.sharesFor);
    expect(outcome(() => assetsFor(x, so, na))).toBe(v.assetsFor);
    expect(outcome(() => conversionNav(so, na))).toBe(v.conversionNav);
    expect(outcome(() => navPerShare(na, so))).toBe(v.navPerShare);
  });
});

describe('coverage parity (free_capital, liquid_budget, …)', () => {
  test.each(vectors.coverage.map((v: any, i: number) => [i, v]))('case %i', (_i, v: any) => {
    const i = v.input;
    const input: CoverageInputs = {
      brsBalance: BigInt(i.brsBalance),
      remainingCoverTotal: BigInt(i.remainingCoverTotal),
      coverageRatioBps: i.coverageRatioBps,
      provisions: BigInt(i.provisions),
      stressBuffer: BigInt(i.stressBuffer),
    };
    if (v.output === 'error') {
      expect(() => computeCoverage(input)).toThrow(MathOverflowError);
      return;
    }
    const s = computeCoverage(input);
    expect({
      stableAssets: s.stableAssets.toString(),
      coverageRequired: s.coverageRequired.toString(),
      surplus: s.surplus.toString(),
      freeCapital: s.freeCapital.toString(),
      liquidBudget: s.liquidBudget.toString(),
      netAssets: s.netAssets.toString(),
      mode: s.mode,
      deficit: s.deficit.toString(),
    }).toEqual(v.output);
  });

  test('the vectors cover the branches', () => {
    const outs = vectors.coverage.filter((v: any) => v.output !== 'error');
    expect(vectors.coverage.some((v: any) => v.output === 'error')).toBe(true);
    expect(outs.some((v: any) => v.output.mode === 1)).toBe(true);
    // c < 1 with the provisions term binding.
    expect(
      outs.some(
        (v: any) => v.input.coverageRatioBps < 10_000 && v.output.coverageRequired === v.input.provisions && v.input.provisions !== '0',
      ),
    ).toBe(true);
  });
});

describe('the valuation seam and the external slot (ADR 0041, ADR 0043)', () => {
  const seam = vectors.seam;
  test('a cut rounds down, parity', () => {
    expect(seam.afterCut.length).toBeGreaterThan(30);
    for (const v of seam.afterCut) expect(afterCut(BigInt(v.value), v.cutBps).toString()).toBe(v.out);
  });
  test('the cap clamps the counted value, parity', () => {
    expect(seam.countedPar.some((v: any) => v.out !== '0' && v.out !== v.value)).toBe(true);
    for (const v of seam.countedPar) {
      expect(countedPar(BigInt(v.value), v.markdownBps, v.capBps, BigInt(v.brsBalance)).toString()).toBe(v.out);
    }
  });
  test('the cached totals count only while young enough, parity', () => {
    expect(new Set(seam.heldTotals.map((v: any) => v.out.par)).size).toBe(2);
    for (const v of seam.heldTotals) {
      const state = { heldParTotal: BigInt(v.heldParTotal), heldValueTotal: BigInt(v.heldValueTotal), heldValuedAt: BigInt(v.heldValuedAt) };
      const out = heldTotals({ maxValueAgeSecs: v.maxValueAgeSecs }, state, BigInt(v.now));
      expect({ par: out.par.toString(), haircut: out.haircut.toString() }).toEqual(v.out);
    }
  });
  test('the external slot valued now, parity', () => {
    expect(seam.externalCounted.some((v: any) => v.out.fresh && v.out.par !== '0' && v.out.par !== v.value)).toBe(true);
    for (const v of seam.externalCounted) {
      const out = externalCounted({ ...v, value: BigInt(v.value), postedAt: BigInt(v.postedAt) }, BigInt(v.brsBalance), BigInt(v.now));
      expect({ fresh: out.fresh, par: out.par.toString(), haircut: out.haircut.toString() }).toEqual(v.out);
    }
  });
  test('the settlement floor, parity', () => {
    for (const v of seam.settlementFloor) {
      const out = settlementFloor(v.minSettlementBps, BigInt(v.totalAssets), BigInt(v.provisions), BigInt(v.maxClaimPerPeriod));
      expect(out.toString()).toBe(v.out);
    }
  });
  test('the settlement floor on what a payment leaves, parity (ADR 0045)', () => {
    for (const v of seam.settlementFloorHolds) {
      const out = settlementFloorHolds(BigInt(v.brsAfter), BigInt(v.booked), v.minSettlementBps, BigInt(v.provisions), BigInt(v.maxClaimPerPeriod));
      expect({ ...v, out }).toEqual(v);
    }
  });
  test.each(seam.coverage.map((v: any, i: number) => [i, v]))('coverage with slot totals, case %i', (_i, v: any) => {
    const i = v.input;
    const s = computeCoverage({
      brsBalance: BigInt(i.brsBalance),
      heldPar: BigInt(i.heldPar),
      heldHaircut: BigInt(i.heldHaircut),
      remainingCoverTotal: BigInt(i.remainingCoverTotal),
      coverageRatioBps: i.coverageRatioBps,
      provisions: BigInt(i.provisions),
      stressBuffer: BigInt(i.stressBuffer),
    });
    expect({
      totalAssets: s.totalAssets.toString(),
      stableAssets: s.stableAssets.toString(),
      coverageRequired: s.coverageRequired.toString(),
      surplus: s.surplus.toString(),
      freeCapital: s.freeCapital.toString(),
      liquidBudget: s.liquidBudget.toString(),
      netAssets: s.netAssets.toString(),
      mode: s.mode,
      deficit: s.deficit.toString(),
    }).toEqual(v.output);
  });
  test('with no slot the totals are the settlement balance', () => {
    const s = computeCoverage({ brsBalance: 7n, remainingCoverTotal: 0n, coverageRatioBps: 10_000, provisions: 2n, stressBuffer: 0n });
    expect([s.totalAssets, s.stableAssets, s.netAssets, s.liquidBudget]).toEqual([7n, 7n, 5n, 5n]);
  });
});

describe('claim window (ADR 0019)', () => {
  const DAY = 86_400n;
  const d0 = 20_000n;
  const ring = (entries: [bigint, bigint][]) => {
    const b = Array(31).fill(0n) as bigint[];
    for (const [day, v] of entries) b[Number(day % 31n)] = v;
    return b;
  };
  test('keeps exactly the last 31 UTC days', () => {
    const state = { claimDayBuckets: ring([[d0, 5n], [d0 + 30n, 7n]]), claimDayAnchor: d0 + 30n };
    expect(claimWindowPaid(state, (d0 + 30n) * DAY)).toBe(12n);
    expect(claimWindowPaid(state, (d0 + 31n) * DAY)).toBe(7n);
    expect(claimWindowPaid(state, (d0 + 31n) * DAY - 1n)).toBe(12n);
    expect(claimWindowPaid(state, (d0 + 61n) * DAY)).toBe(0n);
    // A clock before the anchor keeps the anchor.
    expect(claimWindowPaid(state, d0 * DAY)).toBe(12n);
  });
});

describe('input validation', () => {
  test('rejects values outside u64', () => {
    expect(() => mulDiv(-1n, 1n, 1n, 'down')).toThrow(RangeError);
    expect(() => sharesFor(1n << 64n, 0n, 0n)).toThrow(RangeError);
  });
});

describe('issuer income (ADR 0017)', () => {
  test('takeSplit rounds the take down, in the reserve’s favour', () => {
    expect(takeSplit(1_000_000_003n, 2_500)).toEqual({ take: 250_000_000n, net: 750_000_003n });
    expect(takeSplit(7n, 2_000)).toEqual({ take: 1n, net: 6n });
    expect(takeSplit(5_000n, 0)).toEqual({ take: 0n, net: 5_000n });
  });

  test('periods are YYYYMM months, as the program checks', () => {
    for (const p of [202_610, 202_601, 202_612]) expect(isValidIncomePeriod(p)).toBe(true);
    for (const p of [0, 202_600, 202_613, 2_026, 199_912, 1_000_001, 202_610.5]) expect(isValidIncomePeriod(p)).toBe(false);
  });
});

describe('publishedNav', () => {
  test('mirrors pricing::published_nav', () => {
    // The program refuses zero shares (`NoSharesOutstanding`).
    expect(() => publishedNav(1_000n, 0n)).toThrow('no shares outstanding');
    expect(() => publishedNav(0n, 0n)).toThrow('no shares outstanding');
    expect(publishedNav(0n, 1_000n)).toBe(1n);
    expect(publishedNav(1_000n, 1_000n)).toBe(1_000_000_000n);
  });
});

describe('capital rules parity (ADR 0029)', () => {
  test('the sub-minimum exit floor divisor matches the program', () => {
    expect(SUB_MINIMUM_EXIT_FLOOR_DIVISOR.toString()).toBe(vectors.constants.subMinimumExitFloorDivisor);
  });
  test.each(vectors.capitalRules.underwater.map((v: any, i: number) => [i, v]))('underwater %i', (_i, v: any) => {
    expect(isUnderwater(BigInt(v.netAssets), BigInt(v.sharesOutstanding))).toBe(v.underwater);
  });
  test.each(vectors.capitalRules.redeemSize.map((v: any, i: number) => [i, v]))('redeem size %i', (_i, v: any) => {
    expect(
      redeemSizeError(BigInt(v.value), BigInt(v.remainder), v.canonical, BigInt(v.minRequest), BigInt(v.maxRequest)),
    ).toBe(v.error);
  });
  test('the vectors cover every outcome', () => {
    const errs = new Set(vectors.capitalRules.redeemSize.map((v: any) => v.error));
    expect(errs).toEqual(new Set([null, 'RequestTooSmall', 'RequestTooLarge']));
    const u = vectors.capitalRules.underwater.map((v: any) => v.underwater);
    expect(u.includes(true) && u.includes(false)).toBe(true);
  });
});

// Fixed-input rule vectors from the program (`rules` in vectors.json).
describe('rule vectors', () => {
  const r = vectors.rules;
  test('publishedNav matches pricing::published_nav', () => {
    for (const v of r.publishedNav) {
      let got: string;
      try {
        got = publishedNav(BigInt(v.netAssets), BigInt(v.sharesOutstanding)).toString();
      } catch {
        got = 'error';
      }
      expect([v, got]).toEqual([v, v.nav]);
    }
  });
  test('claimWindowPaid matches roll_claim_window + claim_window_paid', () => {
    const state = { claimDayAnchor: BigInt(r.claimWindow.anchor), claimDayBuckets: r.claimWindow.buckets.map(BigInt) };
    for (const v of r.claimWindow.cases) expect([v.now, claimWindowPaid(state, BigInt(v.now)).toString()]).toEqual([v.now, v.paid]);
  });
  test('takeSplit matches contribute_fees', () => {
    for (const v of r.takeSplit) {
      const t = takeSplit(BigInt(v.amount), v.takeBps);
      expect([v, t.take.toString(), t.net.toString()]).toEqual([v, v.take, v.net]);
    }
  });
  test('isValidIncomePeriod matches sweep_income::is_valid_period', () => {
    for (const v of r.incomePeriods) expect([v.period, isValidIncomePeriod(v.period)]).toEqual([v.period, v.valid]);
  });
});
