/**
 * Config helpers. Pure functions; nothing here signs.
 */
import type { Address } from '@solana/kit';
import type { Caps, CapsInput, NavBounds, ReserveParam } from './generated';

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

/** Most params one `set_reserve_config` call may carry (`MAX_CONFIG_PARAMS`). */
export const MAX_CONFIG_PARAMS = 24;

type TopKey = Exclude<keyof SettableConfig, 'caps'>;
type CapKey = keyof SettableConfig['caps'];

// The program's `ReserveParam` variant order.
const ORDER: ([ 'top', TopKey ] | [ 'cap', CapKey ])[] = [
  ['top', 'coverageRatioBps'],
  ['top', 'featureFlags'],
  ['top', 'mutavCapitalWallet'],
  ['cap', 'maxTvl'],
  ['cap', 'maxCoverPerGuarantee'],
  ['cap', 'maxClaimPerCall'],
  ['cap', 'maxClaimPerPeriod'],
  ['cap', 'minRequest'],
  ['cap', 'maxRequest'],
  ['cap', 'maxNavMoveBps'],
  ['cap', 'stressBuffer'],
  ['cap', 'maxQueueWaitSecs'],
  ['cap', 'maxReinstateAge'],
  ['cap', 'maxCoverAdjustBps'],
  ['top', 'maxCoverAdjustUntil'],
  ['top', 'productMask'],
  ['top', 'riskBandMin'],
  ['top', 'riskBandMax'],
  ['top', 'closeDelaySecs'],
  ['top', 'settleGraceSecs'],
  ['top', 'disabledOps'],
];

/**
 * The sparse `set_reserve_config` params that turn `current` into `next`:
 * one param per field that differs, in the program's variant order, none
 * for an unchanged field. An empty list means there is nothing to propose
 * (the program refuses an empty call). The fee take is protocol-wide now
 * (`set_protocol_config`, ADR 0033).
 */
export function configParamsDiff(current: SettableConfig, next: SettableConfig): ReserveParam[] {
  const out: ReserveParam[] = [];
  for (const [where, key] of ORDER) {
    const [a, b] =
      where === 'top'
        ? [current[key as TopKey], next[key as TopKey]]
        : [current.caps[key as CapKey], next.caps[key as CapKey]];
    if (a !== b) out.push({ __kind: key[0]!.toUpperCase() + key.slice(1), fields: [b] } as ReserveParam);
  }
  return out;
}

/**
 * `true` when the params change a field that needs a `refresh` in the same
 * slot first (`coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer`):
 * compose `refresh` before `set_reserve_config` in the same transaction.
 */
export function configParamsNeedRefresh(params: readonly ReserveParam[]): boolean {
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
