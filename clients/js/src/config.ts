/**
 * Config helpers. Pure functions; nothing here signs.
 */
import { isAddress, type Address } from '@solana/kit';
import type { Caps, CapsInput, ConfigParam, NavBounds } from './generated';

/**
 * The `CapsInput` that reproduces `caps` as stored, with `overrides` on top:
 * the shape `initialize` takes. Drops the padding.
 */
export function capsInputFromConfig(caps: Caps, overrides: Partial<CapsInput> = {}): CapsInput {
  return {
    maxTvl: caps.maxTvl,
    maxCoverPerGuarantee: caps.maxCoverPerGuarantee,
    maxClaimPerCall: caps.maxClaimPerCall,
    maxClaimPerPeriod: caps.maxClaimPerPeriod,
    minRequest: caps.minRequest,
    maxRequest: caps.maxRequest,
    maxNavMoveBps: caps.maxNavMoveBps,
    stressBuffer: caps.stressBuffer,
    maxQueueWaitSecs: caps.maxQueueWaitSecs,
    maxReinstateAge: caps.maxReinstateAge,
    ...overrides,
  };
}

/** The `VaultConfig` fields `set_config` can change (ADR 0026). */
export type SettableConfig = {
  coverageRatioBps: number;
  feeTakeBps: number;
  featureFlags: bigint;
  mutavCapitalWallet: Address;
  /** Until when the cover adjustment cap may be used (ADR 0032). `0` = undated, adjustments off. */
  maxCoverAdjustUntil: bigint;
  caps: Pick<
    Caps,
    | 'maxTvl'
    | 'maxCoverPerGuarantee'
    | 'maxClaimPerCall'
    | 'maxClaimPerPeriod'
    | 'minRequest'
    | 'maxRequest'
    | 'maxNavMoveBps'
    | 'stressBuffer'
    | 'maxQueueWaitSecs'
    | 'maxReinstateAge'
    | 'maxCoverAdjustBps'
  >;
};

/** Most params one `set_config` call may carry. */
export const MAX_CONFIG_PARAMS = 16;

type FieldKind = 'u16' | 'u64' | 'i64' | 'address';
const RANGE = { u16: [0n, 0xffffn], u64: [0n, 2n ** 64n - 1n], i64: [-(2n ** 63n), 2n ** 63n - 1n] } as const;

/**
 * Throws unless `v` is what the field's encoder takes: an integer `number`
 * for a `u16`, a `bigint` in range for a `u64` / `i64`, an address. The
 * encoders write `NaN` and `undefined` as 0 and truncate fractions (#151).
 */
function assertField(name: string, v: unknown, kind: FieldKind) {
  if (kind === 'address') {
    if (typeof v !== 'string' || !isAddress(v)) throw new TypeError(`configParamsDiff: ${name} must be an address, got ${String(v)}`);
    return;
  }
  const ok = kind === 'u16' ? typeof v === 'number' && Number.isInteger(v) : typeof v === 'bigint';
  const [lo, hi] = RANGE[kind];
  if (!ok || BigInt(v as number | bigint) < lo || BigInt(v as number | bigint) > hi) {
    const as = kind === 'u16' ? 'an integer number' : 'a bigint';
    throw new RangeError(`configParamsDiff: ${name} must be ${as} in [${lo}, ${hi}] (${kind}), got ${typeof v === 'bigint' ? `${v}n` : String(v)}`);
  }
}

/**
 * The sparse `set_config` params that turn `current` into `next`: one param
 * per field that differs, in the program's variant order, none for an
 * unchanged field. An empty list means there is nothing to propose (the
 * program refuses an empty `set_config`). Every field of both configs must
 * hold its on-chain type and range, or it throws naming the field.
 */
export function configParamsDiff(current: SettableConfig, next: SettableConfig): ConfigParam[] {
  const out: ConfigParam[] = [];
  const top = <K extends 'coverageRatioBps' | 'feeTakeBps' | 'featureFlags' | 'mutavCapitalWallet' | 'maxCoverAdjustUntil'>(
    key: K,
    kind: ConfigParam['__kind'],
    type: FieldKind,
  ) => {
    assertField(`current.${key}`, current[key], type);
    assertField(`next.${key}`, next[key], type);
    if (current[key] !== next[key]) out.push({ __kind: kind, fields: [next[key]] } as ConfigParam);
  };
  const cap = <K extends keyof SettableConfig['caps']>(key: K, kind: ConfigParam['__kind'], type: FieldKind) => {
    assertField(`current.caps.${key}`, current.caps[key], type);
    assertField(`next.caps.${key}`, next.caps[key], type);
    if (current.caps[key] !== next.caps[key]) out.push({ __kind: kind, fields: [next.caps[key]] } as ConfigParam);
  };
  top('coverageRatioBps', 'CoverageRatioBps', 'u16');
  top('feeTakeBps', 'FeeTakeBps', 'u16');
  top('featureFlags', 'FeatureFlags', 'u64');
  top('mutavCapitalWallet', 'MutavCapitalWallet', 'address');
  cap('maxTvl', 'MaxTvl', 'u64');
  cap('maxCoverPerGuarantee', 'MaxCoverPerGuarantee', 'u64');
  cap('maxClaimPerCall', 'MaxClaimPerCall', 'u64');
  cap('maxClaimPerPeriod', 'MaxClaimPerPeriod', 'u64');
  cap('minRequest', 'MinRequest', 'u64');
  cap('maxRequest', 'MaxRequest', 'u64');
  cap('maxNavMoveBps', 'MaxNavMoveBps', 'u16');
  cap('stressBuffer', 'StressBuffer', 'u64');
  cap('maxQueueWaitSecs', 'MaxQueueWaitSecs', 'i64');
  cap('maxReinstateAge', 'MaxReinstateAge', 'i64');
  cap('maxCoverAdjustBps', 'MaxCoverAdjustBps', 'u16');
  top('maxCoverAdjustUntil', 'MaxCoverAdjustUntil', 'i64');
  return out;
}

/**
 * `true` when the params change a field that needs a `refresh` in the same
 * slot first (`coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer`):
 * compose `refresh` before `set_config` in the same transaction.
 */
export function configParamsNeedRefresh(params: readonly ConfigParam[]): boolean {
  return params.some((p) => p.__kind === 'CoverageRatioBps' || p.__kind === 'MaxNavMoveBps' || p.__kind === 'StressBuffer');
}

/** Bounds that accept every NAV. */
export const ANY_NAV: NavBounds = { min: 0n, max: 2n ** 64n - 1n };

/**
 * `nav_bounds` for a fill or `clear_fulfil_halt` proposal: `nav` (NAV per
 * share, `NAV_SCALE`) ± `toleranceBps`, rounded outward and clamped to
 * `u64`. `/admin` composes it around the NAV it shows when it proposes.
 */
export function navBoundsAround(nav: bigint, toleranceBps: number): NavBounds {
  if (nav < 0n || toleranceBps < 0 || !Number.isInteger(toleranceBps)) throw new RangeError('invalid NAV bounds input');
  const delta = (nav * BigInt(toleranceBps) + 9_999n) / 10_000n;
  const max = nav + delta;
  return { min: nav > delta ? nav - delta : 0n, max: max > ANY_NAV.max ? ANY_NAV.max : max };
}
