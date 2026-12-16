/**
 * TypeScript mirror of the program's math and coverage modules
 * (`programs/mutav/src/{math,coverage}.rs`, spec §4), for previews.
 *
 * Every value is a `bigint` in base units. Each function rounds exactly as the
 * program does, in the reserve's favour, and throws `MathOverflowError` where
 * the program fails with `MathOverflow`. Parity is tested against vectors the
 * program exports (`tests/fixtures/client/vectors.json`).
 *
 * The program is authoritative: a preview is computed from the last state the
 * caller read, so the result on-chain can differ if the state moves first.
 */

export const U64_MAX = (1n << 64n) - 1n;

/** Basis-point denominator (`10_000` = 100%). */
export const BPS_DENOMINATOR = 10_000n;
/** Program minimum for `coverage_ratio_bps`: c ≥ 0.10 (ADR 0016). */
export const MIN_COVERAGE_RATIO_BPS = 1_000;
/** Scale of NAV per share: `NAV_SCALE` is NAV 1.0. */
export const NAV_SCALE = 1_000_000_000n;
/** Share-conversion virtual offset `V = 10^0 = 1` (spec §12 Q20). */
export const VIRTUAL_OFFSET = 1n;
/** `feature_flags` bit 0: phase-2 instant exit. Never set in the pilot. */
export const INSTANT_EXIT = 1n;
/** `VaultState.mode`. */
export const MODE_NORMAL = 0;
export const MODE_UNDER_COVERED = 1;

/** The program would fail with `MathOverflow` (a result that does not fit, or a zero divisor). */
export class MathOverflowError extends Error {
  override name = 'MathOverflowError';
  constructor(message = 'MathOverflow') {
    super(message);
  }
}

function u64(x: bigint, what = 'value'): bigint {
  if (typeof x !== 'bigint' || x < 0n || x > U64_MAX) {
    throw new RangeError(`${what} must be a u64 bigint, got ${String(x)}`);
  }
  return x;
}

function toU64(x: bigint): bigint {
  if (x > U64_MAX) throw new MathOverflowError();
  return x;
}

const satSub = (a: bigint, b: bigint) => (a > b ? a - b : 0n);

export type Rounding = 'down' | 'up';

/** `a × b / d`, rounded as asked; throws when `d == 0` or the result exceeds u64. */
export function mulDiv(a: bigint, b: bigint, d: bigint, rounding: Rounding): bigint {
  u64(a, 'a');
  u64(b, 'b');
  u64(d, 'd');
  return toU64(mulDivWide(a, b, d, rounding));
}

/** `mulDiv` over u128-range inputs (the program's `mul_div_u128` intermediate). */
function mulDivWide(a: bigint, b: bigint, d: bigint, rounding: Rounding): bigint {
  if (d === 0n) throw new MathOverflowError();
  const product = a * b;
  if (product >= 1n << 128n) throw new MathOverflowError();
  const q = product / d;
  return rounding === 'up' && product % d !== 0n ? q + 1n : q;
}

/** Shares minted for `assets` on a deposit: `floor(assets × (shares + V) / (net + 1))`. */
export function sharesFor(assets: bigint, sharesOutstanding: bigint, netAssets: bigint): bigint {
  return toU64(
    mulDivWide(
      u64(assets, 'assets'),
      u64(sharesOutstanding, 'sharesOutstanding') + VIRTUAL_OFFSET,
      u64(netAssets, 'netAssets') + 1n,
      'down',
    ),
  );
}

/** Assets paid for `shares` on a redemption: `floor(shares × (net + 1) / (shares_outstanding + V))`. */
export function assetsFor(shares: bigint, sharesOutstanding: bigint, netAssets: bigint): bigint {
  return toU64(
    mulDivWide(
      u64(shares, 'shares'),
      u64(netAssets, 'netAssets') + 1n,
      u64(sharesOutstanding, 'sharesOutstanding') + VIRTUAL_OFFSET,
      'down',
    ),
  );
}

/** The conversion price fills apply, scaled by `NAV_SCALE` (defined with zero shares too). */
export function conversionNav(sharesOutstanding: bigint, netAssets: bigint): bigint {
  return toU64(
    mulDivWide(
      u64(netAssets, 'netAssets') + 1n,
      NAV_SCALE,
      u64(sharesOutstanding, 'sharesOutstanding') + VIRTUAL_OFFSET,
      'down',
    ),
  );
}

/**
 * `provisions + min(stress_buffer, max(0, remaining_cover_total − provisions))`,
 * saturating at `u64::MAX` (`coverage::stress_term`, ADR 0022).
 */
export function stressTerm(remainingCoverTotal: bigint, provisions: bigint, stressBuffer: bigint): bigint {
  const p = u64(provisions, 'provisions');
  const unprovisioned = satSub(u64(remainingCoverTotal, 'remainingCoverTotal'), p);
  const b = u64(stressBuffer, 'stressBuffer');
  const sum = p + (b < unprovisioned ? b : unprovisioned);
  return sum > U64_MAX ? U64_MAX : sum;
}

/**
 * `max(ceil(c × remaining_cover_total / 10_000), provisions + min(stress_buffer,
 * unprovisioned))` (ADR 0016, ADR 0022). Filed claims, plus the claims that
 * could be filed next (`stressBuffer`, `ReserveConfig.caps.stressBuffer`), stay
 * covered when `c < 1`.
 *
 * `stressBuffer` is required: pass the config's value to match the program
 * (`0n` gives ADR 0016's formula, which the program no longer uses; #151).
 */
export function coverageRequired(
  remainingCoverTotal: bigint,
  coverageRatioBps: number | bigint,
  provisions: bigint,
  stressBuffer: bigint,
): bigint {
  const byRatio = mulDiv(remainingCoverTotal, BigInt(coverageRatioBps), BPS_DENOMINATOR, 'up');
  const floor = stressTerm(remainingCoverTotal, provisions, stressBuffer);
  return byRatio > floor ? byRatio : floor;
}

/** `max(0, stable_assets − coverage_required)`. */
export const surplus = (stableAssets: bigint, coverageRequired: bigint) =>
  satSub(u64(stableAssets), u64(coverageRequired));

/**
 * Liquid BRS a redemption fill may use: `max(0, brs_balance − provisions)`. While
 * a slot holds value the fill must also leave the settlement floor
 * (`settlementFloorHolds`).
 */
export const liquidBudget = (brsBalance: bigint, provisions: bigint) => satSub(u64(brsBalance), u64(provisions));

/**
 * `value × (10_000 − cutBps) / 10_000`, rounded down (`coverage::after_cut`): a
 * value after a markdown or a haircut (ADR 0041). A cut of 100% or more leaves 0.
 */
export function afterCut(value: bigint, cutBps: number): bigint {
  const keep = satSub(BPS_DENOMINATOR, BigInt(cutBps));
  return (u64(value, 'value') * keep) / BPS_DENOMINATOR;
}

/**
 * What an asset slot's value counts at par (`coverage::counted_par`, ADR 0043):
 * the value after the emergency markdown, at most `capBps` of total assets at
 * par, where total assets include the counted value itself:
 * `floor(brsBalance × cap / (10_000 − cap))`. A cap of 0 counts nothing; a cap
 * of 100% sets no limit. Saturates at `u64::MAX`.
 */
export function countedPar(value: bigint, markdownBps: number, capBps: number, brsBalance: bigint): bigint {
  const marked = afterCut(value, markdownBps);
  const cap = BigInt(capBps);
  if (cap >= BPS_DENOMINATOR) return marked;
  const raw = (u64(brsBalance, 'brsBalance') * cap) / (BPS_DENOMINATOR - cap);
  const limit = raw > U64_MAX ? U64_MAX : raw;
  return marked < limit ? marked : limit;
}

/**
 * The settlement floor (`coverage::settlement_floor`, ADR 0041 decision 5): the
 * least settlement asset the reserve keeps while a slot holds value,
 * `max(ceil(minSettlementBps × totalAssets / 10_000), provisions +
 * maxClaimPerPeriod)`, on total assets at par. The sum saturates. `pay_claim`
 * never reads it.
 */
export function settlementFloor(
  minSettlementBps: number,
  totalAssets: bigint,
  provisions: bigint,
  maxClaimPerPeriod: bigint,
): bigint {
  const share = BigInt(minSettlementBps) < BPS_DENOMINATOR ? BigInt(minSettlementBps) : BPS_DENOMINATOR;
  const byShare = (u64(totalAssets, 'totalAssets') * share + BPS_DENOMINATOR - 1n) / BPS_DENOMINATOR;
  const sum = u64(provisions, 'provisions') + u64(maxClaimPerPeriod, 'maxClaimPerPeriod');
  const claims = sum > U64_MAX ? U64_MAX : sum;
  return byShare > claims ? byShare : claims;
}

/**
 * Whether `brsAfter`, the settlement balance a redemption fill or a move to
 * custody leaves, holds the settlement floor (`coverage::settlement_floor_holds`,
 * ADR 0045). `booked` is the slot's booked value (`ExternalSlot.value`), never
 * what it counts. Always `true` with nothing booked.
 */
export function settlementFloorHolds(
  brsAfter: bigint,
  booked: bigint,
  minSettlementBps: number,
  provisions: bigint,
  maxClaimPerPeriod: bigint,
): boolean {
  if (u64(booked, 'booked') === 0n) return true;
  const total = u64(brsAfter, 'brsAfter') + booked;
  return brsAfter >= settlementFloor(minSettlementBps, total > U64_MAX ? U64_MAX : total, provisions, maxClaimPerPeriod);
}

export const netAssets = (stableAssets: bigint, provisions: bigint) =>
  satSub(u64(stableAssets), u64(provisions));

/** Published NAV per share (`NAV_SCALE`); `0` with no shares outstanding, as the program publishes. */
export function navPerShare(netAssets: bigint, sharesOutstanding: bigint): bigint {
  if (u64(sharesOutstanding) === 0n) return 0n;
  return mulDiv(netAssets, NAV_SCALE, sharesOutstanding, 'down');
}

/**
 * The NAV `refresh` publishes and `clear_fulfil_halt` checks against its
 * `nav_bounds` (`pricing::published_nav`): `navPerShare` floored at `1`. Throws
 * with no shares outstanding, as the program fails (`NoSharesOutstanding`).
 * Fills check `conversionNav` instead.
 */
export function publishedNav(netAssets: bigint, sharesOutstanding: bigint): bigint {
  if (u64(sharesOutstanding) === 0n) throw new RangeError('no shares outstanding');
  // Saturates at u64::MAX (ADR 0038 d1), as the program publishes.
  const raw = (u64(netAssets) * NAV_SCALE) / u64(sharesOutstanding);
  const nav = raw > U64_MAX ? U64_MAX : raw;
  return nav > 1n ? nav : 1n;
}

/** Shares minted to `["locked_shares", reserve]` at `init_reserve` and never redeemed (ADR 0038 d1). */
export const LOCKED_MIN_SHARES = 10_000_000n;

export type CoverageInputs = {
  brsBalance: bigint;
  /** The asset slots at par, for NAV (ADR 0041). Omitted = `0n`: no slot. */
  heldPar?: bigint;
  /** The asset slots at their haircut, for the coverage gate. Omitted = `0n`. */
  heldHaircut?: bigint;
  remainingCoverTotal: bigint;
  coverageRatioBps: number;
  provisions: bigint;
  /** `ReserveConfig.caps.stressBuffer` (ADR 0022). */
  stressBuffer: bigint;
};

export type Coverage = {
  /** Every asset at par: the settlement balance plus the slots' par total. The base of NAV and `max_tvl`. */
  totalAssets: bigint;
  /** Every asset at its haircut: the settlement balance plus the slots' haircut total. What the coverage gate counts. */
  stableAssets: bigint;
  coverageRequired: bigint;
  surplus: bigint;
  /** Equal to `surplus` (no instant-exit earmark, ADR 0019). */
  freeCapital: bigint;
  liquidBudget: bigint;
  netAssets: bigint;
  /** `MODE_NORMAL` or `MODE_UNDER_COVERED`. */
  mode: number;
  underCovered: boolean;
  /** `coverage_required − stable_assets`, saturating at 0. */
  deficit: bigint;
};

/** Every spec §4 quantity for one snapshot (the program's `Coverage::compute`). */
export function computeCoverage(i: CoverageInputs): Coverage {
  // Saturating, as the program: a slot's value never makes a valuation fail.
  const satAdd = (a: bigint, b: bigint) => (a + b > U64_MAX ? U64_MAX : a + b);
  const total = satAdd(u64(i.brsBalance), u64(i.heldPar ?? 0n, 'heldPar'));
  const stable = satAdd(i.brsBalance, u64(i.heldHaircut ?? 0n, 'heldHaircut'));
  const required = coverageRequired(i.remainingCoverTotal, i.coverageRatioBps, i.provisions, i.stressBuffer);
  const sur = surplus(stable, required);
  const underCovered = stable < required;
  return {
    totalAssets: total,
    stableAssets: stable,
    coverageRequired: required,
    surplus: sur,
    freeCapital: sur,
    liquidBudget: liquidBudget(i.brsBalance, i.provisions),
    netAssets: netAssets(total, i.provisions),
    mode: underCovered ? MODE_UNDER_COVERED : MODE_NORMAL,
    underCovered,
    deficit: satSub(required, stable),
  };
}

/**
 * An underwater reserve (`coverage::is_underwater`, ADR 0022, ADR 0029):
 * shares outstanding and `net_assets × NAV_SCALE < shares_outstanding`
 * (NAV per share below the smallest published unit). Both fills refuse
 * with `ReserveUnderwater`.
 */
export function isUnderwater(netAssets: bigint, sharesOutstanding: bigint): boolean {
  const so = u64(sharesOutstanding, 'sharesOutstanding');
  return so > 0n && u64(netAssets, 'netAssets') * NAV_SCALE < so;
}

/** `min_request / SUB_MINIMUM_EXIT_FLOOR_DIVISOR` is the floor of a sub-minimum exit (ADR 0029). */
export const SUB_MINIMUM_EXIT_FLOOR_DIVISOR = 10n;

/**
 * The `request_redeem` size rule (`math::redeem_size_error`, ADR 0029), on
 * values in BRS at the current NAV: `null` when accepted, else the error.
 * `remainder` is what the request leaves in the debited share account;
 * `canonical` says that account is the owner's share associated token account.
 */
export function redeemSizeError(
  value: bigint,
  remainder: bigint,
  canonical: boolean,
  minRequest: bigint,
  maxRequest: bigint,
): 'RequestTooSmall' | 'RequestTooLarge' | null {
  if (value === 0n) return 'RequestTooSmall';
  if (value > maxRequest) return 'RequestTooLarge';
  if (value >= minRequest) return null;
  const q = minRequest / SUB_MINIMUM_EXIT_FLOOR_DIVISOR;
  const floor = q > 1n ? q : 1n;
  return canonical && remainder < minRequest && value >= floor ? null : 'RequestTooSmall';
}

/** Length of the claim-payment window in days (ADR 0019). */
export const CLAIM_WINDOW_DAYS = 31;

/**
 * Claim payments counted against `max_claim_per_period` at `now`: the
 * buckets of the last 31 UTC days, after the roll `pay_claim` applies
 * (ADR 0019). Mirrors `VaultState::roll_claim_window` + `claim_window_paid`.
 */
export function claimWindowPaid(
  state: { claimDayBuckets: readonly bigint[]; claimDayAnchor: bigint },
  now: bigint,
): bigint {
  const day = (now >= 0n ? now : now - 86_399n) / 86_400n;
  const d = day > state.claimDayAnchor ? day : state.claimDayAnchor;
  const gap = d - state.claimDayAnchor;
  const n = BigInt(CLAIM_WINDOW_DAYS);
  if (gap >= n) return 0n;
  const cleared = new Set<number>();
  for (let x = state.claimDayAnchor + 1n; x <= d; x++) cleared.add(Number(((x % n) + n) % n));
  return state.claimDayBuckets.reduce((sum, b, i) => (cleared.has(i) ? sum : sum + b), 0n);
}

/**
 * The split `contribute_fees` applies: `take = floor(amount × takeBps /
 * 10_000)` to the treasury, `net = amount − take` into the reserve, rounded in
 * the reserve's favour. Issuer income has no take (ADR 0019).
 */
export function takeSplit(amount: bigint, takeBps: number): { take: bigint; net: bigint } {
  const take = mulDiv(amount, BigInt(takeBps), BPS_DENOMINATOR, 'down');
  return { take, net: amount - take };
}

/** `true` for a well-formed `YYYYMM` statement month, as `sweep_income` checks. */
export function isValidIncomePeriod(period: number): boolean {
  return Number.isInteger(period) && period >= 200_001 && period <= 999_912 && period % 100 >= 1 && period % 100 <= 12;
}
