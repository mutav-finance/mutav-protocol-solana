/**
 * Config helpers. Pure functions; nothing here signs.
 */
import { isAddress, type Address } from '@solana/kit';
import type { Caps, CapsInput, NavBounds, ProtocolConfig, ProtocolParam, ReserveConfig, ReserveParam } from './generated';

/**
 * The `CapsInput` that reproduces `caps` as stored, with `overrides` on top:
 * the shape `init_reserve` takes. Drops the padding.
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

/** The `ReserveConfig` fields `set_reserve_config` can change (ADR 0026, ADR 0033). */
export type SettableConfig = {
  coverageRatioBps: number;
  featureFlags: bigint;
  mutavCapitalWallet: Address;
  /** Until when the cover adjustment cap may be used (ADR 0032). `0` = undated, adjustments off. */
  maxCoverAdjustUntil: bigint;
  productMask: bigint;
  riskBandMin: number;
  riskBandMax: number;
  /** `0` = reclaim off (ADR 0036 §6). */
  closeDelaySecs: bigint;
  settleGraceSecs: bigint;
  disabledOps: number;
  /** The settlement floor as its complement (ADR 0041): `0` = everything in the settlement asset. */
  maxHeldBps: number;
  /** The age after which the cached slot totals count 0 (ADR 0041); `0` = they never count. */
  maxValueAgeSecs: number;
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
    | 'maxNewCoverPerPeriod'
    | 'maxOpenProvisions'
  >;
};

/** The accept window of a role handover, a destination or a config change after its ready time, in seconds (the program's `HANDOVER_WINDOW_SECS`, 72 h). */
export const HANDOVER_WINDOW_SECS = 259_200n;

/** When the proposed operator may accept: the config delay after `propose_operator`, derived from the stored expiry (ADR 0040). */
export const operatorReadyAt = (pendingOperatorExpiresAt: bigint) => pendingOperatorExpiresAt - HANDOVER_WINDOW_SECS;

/** Most params one `set_reserve_config` call may carry (`MAX_CONFIG_PARAMS`). */
export const MAX_CONFIG_PARAMS = 26;

type TopKey = Exclude<keyof SettableConfig, 'caps'>;
type CapKey = keyof SettableConfig['caps'];

type FieldKind = 'u8' | 'u16' | 'u32' | 'u64' | 'i64' | 'address';
const RANGE = {
  u8: [0n, 0xffn],
  u16: [0n, 0xffffn],
  u32: [0n, 0xffff_ffffn],
  u64: [0n, 2n ** 64n - 1n],
  i64: [-(2n ** 63n), 2n ** 63n - 1n],
} as const;

/**
 * Throws unless `v` is what the field's encoder takes: an integer `number`
 * in range for a `u8` / `u16` / `u32`, a `bigint` in range for a `u64` / `i64`, an
 * address. The encoders write `NaN` and `undefined` as 0 and truncate
 * fractions, and a `bigint` vs `number` mismatch would diff as a change (#151).
 */
function assertField(name: string, v: unknown, kind: FieldKind) {
  if (kind === 'address') {
    if (typeof v !== 'string' || !isAddress(v)) throw new TypeError(`configParamsDiff: ${name} must be an address, got ${String(v)}`);
    return;
  }
  const small = kind === 'u8' || kind === 'u16' || kind === 'u32';
  const ok = small ? typeof v === 'number' && Number.isInteger(v) : typeof v === 'bigint';
  const [lo, hi] = RANGE[kind];
  if (!ok || BigInt(v as number | bigint) < lo || BigInt(v as number | bigint) > hi) {
    const as = small ? 'an integer number' : 'a bigint';
    throw new RangeError(`configParamsDiff: ${name} must be ${as} in [${lo}, ${hi}] (${kind}), got ${typeof v === 'bigint' ? `${v}n` : String(v)}`);
  }
}

// The program's `ReserveParam` variant order, with each field's type.
const ORDER: (['top', TopKey, FieldKind] | ['cap', CapKey, FieldKind])[] = [
  ['top', 'coverageRatioBps', 'u16'],
  ['top', 'featureFlags', 'u64'],
  ['top', 'mutavCapitalWallet', 'address'],
  ['cap', 'maxTvl', 'u64'],
  ['cap', 'maxCoverPerGuarantee', 'u64'],
  ['cap', 'maxClaimPerCall', 'u64'],
  ['cap', 'maxClaimPerPeriod', 'u64'],
  ['cap', 'minRequest', 'u64'],
  ['cap', 'maxRequest', 'u64'],
  ['cap', 'maxNavMoveBps', 'u16'],
  ['cap', 'stressBuffer', 'u64'],
  ['cap', 'maxQueueWaitSecs', 'i64'],
  ['cap', 'maxReinstateAge', 'i64'],
  ['cap', 'maxCoverAdjustBps', 'u16'],
  ['top', 'maxCoverAdjustUntil', 'i64'],
  ['top', 'productMask', 'u64'],
  ['top', 'riskBandMin', 'u8'],
  ['top', 'riskBandMax', 'u8'],
  ['top', 'closeDelaySecs', 'i64'],
  ['top', 'settleGraceSecs', 'i64'],
  ['top', 'disabledOps', 'u8'],
  ['cap', 'maxNewCoverPerPeriod', 'u64'],
  ['cap', 'maxOpenProvisions', 'u64'],
  ['top', 'maxHeldBps', 'u16'],
  ['top', 'maxValueAgeSecs', 'u32'],
];

/**
 * The sparse `set_reserve_config` params that turn `current` into `next`:
 * one param per field that differs, in the program's variant order, none
 * for an unchanged field. An empty list means there is nothing to propose
 * (the program refuses an empty call). The fee take is protocol-wide now
 * (`set_protocol_config`, ADR 0033). Every field of both configs must hold
 * its on-chain type and range, or it throws naming the field (#151).
 */
export function configParamsDiff(current: SettableConfig, next: SettableConfig): ReserveParam[] {
  const out: ReserveParam[] = [];
  for (const [where, key, kind] of ORDER) {
    const [a, b] =
      where === 'top'
        ? [current[key as TopKey], next[key as TopKey]]
        : [current.caps[key as CapKey], next.caps[key as CapKey]];
    const path = where === 'top' ? key : `caps.${key}`;
    assertField(`current.${path}`, a, kind);
    assertField(`next.${path}`, b, kind);
    if (a !== b) out.push({ __kind: key[0]!.toUpperCase() + key.slice(1), fields: [b] } as ReserveParam);
  }
  return out;
}

/**
 * `true` when the params change a field that needs a `refresh` in the same
 * slot first (`coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer`,
 * `max_value_age_secs`): compose `refresh` before `set_reserve_config` in the
 * same transaction.
 */
export function configParamsNeedRefresh(params: readonly ReserveParam[]): boolean {
  const kinds: ReserveParam['__kind'][] = ['CoverageRatioBps', 'MaxNavMoveBps', 'StressBuffer', 'MaxValueAgeSecs'];
  return params.some((p) => kinds.includes(p.__kind));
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

/** `ReserveConfig.disabled_ops` bit 1: redemptions (any change is delayed). */
const DISABLED_OP_REDEEMS = 2;

/** A cap whose `0` means off loosens when turned off or raised (ADR 0038 d2, d3, d5). */
export const offCapLoosens = (from: bigint, to: bigint) => from !== 0n && (to === 0n || to > from);

/**
 * `true` when `param` increases risk against `c`, the mirror of the
 * program's `ReserveParam::loosens` (ADR 0038 d7): `set_reserve_config`
 * refuses it with `LooseningNeedsDelay`; compose `propose_config_change`
 * instead, and `activate_config_change` once `config_delay_secs` passed.
 */
export function reserveParamLoosens(param: ReserveParam, c: ReserveConfig): boolean {
  const k = c.caps;
  const v = param.fields[0] as never;
  switch (param.__kind) {
    case 'CoverageRatioBps': return (v as number) < c.coverageRatioBps;
    case 'FeatureFlags': return (v as bigint) !== c.featureFlags;
    case 'MutavCapitalWallet': return (v as Address) !== c.mutavCapitalWallet;
    case 'MaxTvl': return (v as bigint) > k.maxTvl;
    case 'MaxCoverPerGuarantee': return (v as bigint) > k.maxCoverPerGuarantee;
    case 'MaxClaimPerCall': return (v as bigint) > k.maxClaimPerCall;
    case 'MaxClaimPerPeriod': return (v as bigint) > k.maxClaimPerPeriod;
    case 'MinRequest': return (v as bigint) < k.minRequest;
    case 'MaxRequest': return (v as bigint) > k.maxRequest;
    case 'MaxNavMoveBps': return (v as number) > k.maxNavMoveBps;
    case 'StressBuffer': return (v as bigint) < k.stressBuffer;
    case 'MaxQueueWaitSecs': return (v as bigint) !== k.maxQueueWaitSecs;
    case 'MaxReinstateAge': return (v as bigint) !== k.maxReinstateAge;
    case 'MaxCoverAdjustBps': return (v as number) > k.maxCoverAdjustBps;
    case 'MaxCoverAdjustUntil': return (v as bigint) > c.maxCoverAdjustUntil;
    case 'ProductMask': return ((v as bigint) & ~c.productMask) !== 0n;
    case 'RiskBandMin': return (v as number) < c.riskBandMin;
    case 'RiskBandMax': return (v as number) > c.riskBandMax;
    case 'CloseDelaySecs': return (v as bigint) !== c.closeDelaySecs;
    case 'SettleGraceSecs': return (v as bigint) !== c.settleGraceSecs;
    case 'DisabledOps': {
      const to = v as number;
      return (c.disabledOps & ~to) !== 0 || ((to ^ c.disabledOps) & DISABLED_OP_REDEEMS) !== 0;
    }
    case 'MaxNewCoverPerPeriod': return offCapLoosens(k.maxNewCoverPerPeriod, v as bigint);
    case 'MaxOpenProvisions': return offCapLoosens(k.maxOpenProvisions, v as bigint);
    // A lower settlement floor, or an older cached value that still counts (ADR 0041).
    case 'MaxHeldBps': return (v as number) > c.maxHeldBps;
    case 'MaxValueAgeSecs': return (v as number) > c.maxValueAgeSecs;
  }
}

/** The mirror of `ProtocolParam::loosens` (ADR 0038 d7). */
export function protocolParamLoosens(param: ProtocolParam, p: ProtocolConfig): boolean {
  const v = param.fields[0] as never;
  switch (param.__kind) {
    case 'FeeTakeBps': return (v as number) > p.feeTakeBps;
    case 'MinCoverageRatioBps': return (v as number) < p.minCoverageRatioBps;
    case 'MaxCoverAdjustBpsCeiling': return (v as number) > p.maxCoverAdjustBpsCeiling;
    case 'ConfigDelaySecs': return (v as bigint) < p.configDelaySecs;
  }
}

/** Most params of one pending config change (`MAX_PENDING_PARAMS`). */
export const MAX_PENDING_PARAMS = 8;
/** Program floor of `config_delay_secs` (24 h). */
export const MIN_CONFIG_DELAY_SECS = 86_400n;
