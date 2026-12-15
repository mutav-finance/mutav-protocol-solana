import { describe, expect, test } from 'bun:test';
import { address } from '@solana/kit';
import {
  ANY_NAV,
  capsInputFromConfig,
  configParamsDiff,
  configParamsNeedRefresh,
  getCapsInputEncoder,
  getReserveParamEncoder,
  HANDOVER_WINDOW_SECS,
  navBoundsAround,
  offCapLoosens,
  operatorReadyAt,
  protocolParamLoosens,
  reserveParamLoosens,
  type Caps,
  type ProtocolConfig,
  type ReserveConfig,
  type SettableConfig,
  getProtocolConfigDecoder,
  getProtocolParamDecoder,
  getReserveConfigDecoder,
  getReserveParamDecoder,
} from '../src';
import { unhex, vectors } from './vectors';

const caps: Caps = {
  maxTvl: 1n,
  maxCoverPerGuarantee: 2n,
  maxClaimPerCall: 4n,
  maxClaimPerPeriod: 5n,
  minRequest: 7n,
  maxRequest: 8n,
  maxNavMoveBps: 100,
  stressBuffer: 11n,
  maxQueueWaitSecs: 12n,
  maxReinstateAge: 13n,
  maxCoverAdjustBps: 450,
  maxNewCoverPerPeriod: 0n,
  maxOpenProvisions: 0n,
  reserved: new Uint8Array(14),
};

describe('capsInputFromConfig', () => {
  test('carries every cap over, never the padding', () => {
    const input = capsInputFromConfig(caps);
    expect(input).toEqual({
      maxTvl: 1n,
      maxCoverPerGuarantee: 2n,
      maxClaimPerCall: 4n,
      maxClaimPerPeriod: 5n,
      minRequest: 7n,
      maxRequest: 8n,
      maxNavMoveBps: 100,
      stressBuffer: 11n,
      maxQueueWaitSecs: 12n,
      maxReinstateAge: 13n,
    });
    // It encodes as the instruction argument.
    expect(getCapsInputEncoder().encode(input).length).toBe(74);
  });

  test('overrides win', () => {
    expect(capsInputFromConfig(caps, { maxNavMoveBps: 500 }).maxNavMoveBps).toBe(500);
  });
});

describe('configParamsDiff', () => {
  const base: SettableConfig = {
    coverageRatioBps: 1_000,
    featureFlags: 0n,
    mutavCapitalWallet: address('11111111111111111111111111111112'),
    maxCoverAdjustUntil: 0n,
    productMask: 1n,
    riskBandMin: 0,
    riskBandMax: 4,
    closeDelaySecs: 0n,
    settleGraceSecs: 0n,
    disabledOps: 0,
    maxHeldBps: 0,
    maxValueAgeSecs: 0,
    caps,
  };

  test('nothing changed, nothing proposed', () => {
    expect(configParamsDiff(base, base)).toEqual([]);
  });

  test('one param per changed field, in variant order', () => {
    const next = { ...base, featureFlags: 1n, caps: { ...caps, stressBuffer: 19n, maxTvl: 9n } };
    const params = configParamsDiff(base, next);
    expect(params).toEqual([
      { __kind: 'FeatureFlags', fields: [1n] },
      { __kind: 'MaxTvl', fields: [9n] },
      { __kind: 'StressBuffer', fields: [19n] },
    ]);
    expect(configParamsNeedRefresh(params)).toBe(true);
    expect(configParamsNeedRefresh(params.slice(0, 2))).toBe(false);
    // Variant tags follow the program's enum.
    expect(getReserveParamEncoder().encode(params[0]!)[0]).toBe(1);
    expect(getReserveParamEncoder().encode(params[2]!)[0]).toBe(10);
  });

  test('the cover adjustment cap (field 113) is tag 13, a u16', () => {
    const params = configParamsDiff(base, { ...base, caps: { ...caps, maxCoverAdjustBps: 0 } });
    expect(params).toEqual([{ __kind: 'MaxCoverAdjustBps', fields: [0] }]);
    expect(configParamsNeedRefresh(params)).toBe(false);
    expect([...getReserveParamEncoder().encode({ __kind: 'MaxCoverAdjustBps', fields: [450] })]).toEqual([13, 0xc2, 0x01]);
  });

  test("the cap's date (field 114) is tag 14, an i64, after the caps", () => {
    const params = configParamsDiff(base, { ...base, maxCoverAdjustUntil: 9n, caps: { ...caps, maxTvl: 2n } });
    expect(params).toEqual([
      { __kind: 'MaxTvl', fields: [2n] },
      { __kind: 'MaxCoverAdjustUntil', fields: [9n] },
    ]);
    expect([...getReserveParamEncoder().encode(params[1]!)]).toEqual([14, 9, 0, 0, 0, 0, 0, 0, 0]);
  });

  test('the layout-pass params follow, in variant order (tags 15–20)', () => {
  const next = {
    ...base,
    productMask: 3n,
    riskBandMin: 1,
    riskBandMax: 3,
    closeDelaySecs: 60n,
    settleGraceSecs: 5n,
    disabledOps: 4,
  };
  const params = configParamsDiff(base, next);
  expect(params.map((p) => p.__kind)).toEqual([
    'ProductMask',
    'RiskBandMin',
    'RiskBandMax',
    'CloseDelaySecs',
    'SettleGraceSecs',
    'DisabledOps',
  ]);
  expect(params.map((p) => getReserveParamEncoder().encode(p)[0])).toEqual([15, 16, 17, 18, 19, 20]);
  });

  test('the asset-slot settings (ADR 0041) are tags 23 and 24; the value age needs a refresh', () => {
    const params = configParamsDiff(base, { ...base, maxHeldBps: 2_000, maxValueAgeSecs: 86_400 });
    expect(params).toEqual([
      { __kind: 'MaxHeldBps', fields: [2_000] },
      { __kind: 'MaxValueAgeSecs', fields: [86_400] },
    ]);
    expect(params.map((p) => getReserveParamEncoder().encode(p)[0])).toEqual([23, 24]);
    expect(configParamsNeedRefresh([params[0]!])).toBe(false);
    expect(configParamsNeedRefresh([params[1]!])).toBe(true);
    expect(() => configParamsDiff(base, { ...base, maxValueAgeSecs: 2 ** 32 })).toThrow('next.maxValueAgeSecs');
  });
});

describe('configParamsDiff: every field is type- and range-checked (#151)', () => {
  const base: SettableConfig = {
    coverageRatioBps: 1_000,
    featureFlags: 0n,
    mutavCapitalWallet: address('11111111111111111111111111111112'),
    maxCoverAdjustUntil: 0n,
    productMask: 1n,
    riskBandMin: 0,
    riskBandMax: 4,
    closeDelaySecs: 0n,
    settleGraceSecs: 0n,
    disabledOps: 0,
    maxHeldBps: 0,
    maxValueAgeSecs: 0,
    caps,
  };
  const diff = (over: Record<string, unknown>, capsOver: Record<string, unknown> = {}) => () =>
    configParamsDiff(base, { ...base, ...over, caps: { ...caps, ...capsOver } } as SettableConfig);

  test.each([
    ['NaN', { coverageRatioBps: NaN }, {}, 'next.coverageRatioBps'],
    ['undefined', { coverageRatioBps: undefined }, {}, 'next.coverageRatioBps'],
    ['a fraction', { coverageRatioBps: 250.9 }, {}, 'next.coverageRatioBps'],
    ['a negative u16', { coverageRatioBps: -1 }, {}, 'next.coverageRatioBps'],
    ['a u16 above 65535', {}, { maxNavMoveBps: 65_536 }, 'next.caps.maxNavMoveBps'],
    ['Number("1,000")', {}, { maxNavMoveBps: Number('1,000') }, 'next.caps.maxNavMoveBps'],
    ['a bigint for a u16', { coverageRatioBps: 2_000n }, {}, 'next.coverageRatioBps'],
    ['a u8 above 255', { riskBandMax: 256 }, {}, 'next.riskBandMax'],
    ['a bigint for a u8', { disabledOps: 1n }, {}, 'next.disabledOps'],
    ['a number for a u64', {}, { maxTvl: 1 }, 'next.caps.maxTvl'],
    ['a negative u64', {}, { stressBuffer: -1n }, 'next.caps.stressBuffer'],
    ['a u64 above 2^64 - 1', { featureFlags: 2n ** 64n }, {}, 'next.featureFlags'],
    ['an i64 above 2^63 - 1', {}, { maxQueueWaitSecs: 2n ** 63n }, 'next.caps.maxQueueWaitSecs'],
    ['an i64 below -2^63', { closeDelaySecs: -(2n ** 63n) - 1n }, {}, 'next.closeDelaySecs'],
    ['a bad address', { mutavCapitalWallet: 'nope' }, {}, 'next.mutavCapitalWallet'],
  ])('%s throws naming the field', (_label, over, capsOver, field) => {
    expect(diff(over, capsOver)).toThrow(field);
  });

  test('a bad current value throws too', () => {
    expect(() => configParamsDiff({ ...base, coverageRatioBps: NaN }, base)).toThrow('current.coverageRatioBps');
  });

  test('the type bounds themselves pass', () => {
    expect(
      diff({ coverageRatioBps: 65_535, featureFlags: 2n ** 64n - 1n, riskBandMax: 255 }, { maxReinstateAge: -(2n ** 63n) })(),
    ).toHaveLength(4);
  });
});

describe('navBoundsAround', () => {
  test('rounds outward and clamps', () => {
    expect(navBoundsAround(1_000_000_000n, 100)).toEqual({ min: 990_000_000n, max: 1_010_000_000n });
    expect(navBoundsAround(3n, 1)).toEqual({ min: 2n, max: 4n });
    expect(navBoundsAround(0n, 100)).toEqual({ min: 0n, max: 0n });
    expect(navBoundsAround(ANY_NAV.max, 100).max).toBe(ANY_NAV.max);
    expect(() => navBoundsAround(1n, -1)).toThrow();
  });
});

describe('loosening directions (ADR 0038 d7, mirror of the program)', () => {
  const c = {
    coverageRatioBps: 5_000,
    featureFlags: 0n,
    mutavCapitalWallet: address('11111111111111111111111111111111'),
    caps: { ...caps, maxNewCoverPerPeriod: 10n, maxOpenProvisions: 0n },
    maxCoverAdjustUntil: 0n,
    productMask: 1n,
    riskBandMin: 1,
    riskBandMax: 200,
    closeDelaySecs: 0n,
    settleGraceSecs: 10n,
    disabledOps: 1,
  } as unknown as ReserveConfig;
  const l = (p: unknown) => reserveParamLoosens(p as never, c);
  test('reserve params', () => {
    expect(l({ __kind: 'MaxTvl', fields: [2n] })).toBe(true);
    expect(l({ __kind: 'MaxTvl', fields: [1n] })).toBe(false);
    expect(l({ __kind: 'CoverageRatioBps', fields: [4_999] })).toBe(true);
    expect(l({ __kind: 'CoverageRatioBps', fields: [5_001] })).toBe(false);
    expect(l({ __kind: 'MinRequest', fields: [6n] })).toBe(true);
    expect(l({ __kind: 'ProductMask', fields: [3n] })).toBe(true);
    expect(l({ __kind: 'ProductMask', fields: [0n] })).toBe(false);
    expect(l({ __kind: 'DisabledOps', fields: [0] })).toBe(true);
    expect(l({ __kind: 'DisabledOps', fields: [3] })).toBe(true);
    expect(l({ __kind: 'DisabledOps', fields: [5] })).toBe(false);
    expect(l({ __kind: 'SettleGraceSecs', fields: [9n] })).toBe(true);
    expect(l({ __kind: 'MaxNewCoverPerPeriod', fields: [0n] })).toBe(true);
    expect(l({ __kind: 'MaxNewCoverPerPeriod', fields: [5n] })).toBe(false);
    expect(l({ __kind: 'MaxOpenProvisions', fields: [5n] })).toBe(false);
  });
  test('protocol params and off caps', () => {
    const p = { feeTakeBps: 2_000, minCoverageRatioBps: 1_000, maxCoverAdjustBpsCeiling: 5_000, configDelaySecs: 172_800n } as unknown as ProtocolConfig;
    expect(protocolParamLoosens({ __kind: 'FeeTakeBps', fields: [2_001] }, p)).toBe(true);
    expect(protocolParamLoosens({ __kind: 'ConfigDelaySecs', fields: [86_400n] }, p)).toBe(true);
    expect(protocolParamLoosens({ __kind: 'MinCoverageRatioBps', fields: [1_500] }, p)).toBe(false);
    expect(offCapLoosens(0n, 5n)).toBe(false);
    expect(offCapLoosens(5n, 0n)).toBe(true);
    expect(offCapLoosens(5n, 6n)).toBe(true);
  });
});

// Fixed-input vectors from `ReserveParam::loosens` / `ProtocolParam::loosens`.
describe('loosens vectors', () => {
  test('reserve params match the program', () => {
    const v = vectors.rules.reserveLoosens;
    const cfg = getReserveConfigDecoder().decode(unhex(v.config));
    for (const x of v.cases) expect([x.param, reserveParamLoosens(getReserveParamDecoder().decode(unhex(x.param)), cfg)]).toEqual([x.param, x.loosens]);
  });
  test('protocol params match the program', () => {
    const v = vectors.rules.protocolLoosens;
    const cfg = getProtocolConfigDecoder().decode(unhex(v.config));
    for (const x of v.cases) expect([x.param, protocolParamLoosens(getProtocolParamDecoder().decode(unhex(x.param)), cfg)]).toEqual([x.param, x.loosens]);
  });
});

test('the operator may accept 72 h before the stored expiry (ADR 0040)', () => {
  expect(HANDOVER_WINDOW_SECS).toBe(72n * 3_600n);
  expect(operatorReadyAt(1_800_000_000n + 72n * 3_600n)).toBe(1_800_000_000n);
});
