/**
 * Previews of the capital instructions, from decoded `ReserveConfig` and
 * `VaultState`. They replay the program's rules with the math mirror, so a
 * preview matches the program for the same state; the program is still the
 * authority, and state can move between the read and the transaction.
 *
 * Whole fills only, like the program (ADR 0019).
 */
import type { ExternalSlot } from './generated/accounts/externalSlot';
import type { ReserveConfig } from './generated/accounts/reserveConfig';
import type { VaultState } from './generated/accounts/vaultState';
import {
  afterCut,
  assetsFor,
  computeCoverage,
  conversionNav,
  countedPar,
  isUnderwater,
  settlementFloorHolds,
  sharesFor,
  U64_MAX,
  type Coverage,
} from './math';

/**
 * The config fields the previews read. `caps.stressBuffer` enters
 * `coverage_required` (ADR 0022); pass the decoded `ReserveConfig` and it is
 * read from there. The asset-slot fields (ADR 0041) are optional: a config
 * without them is a reserve with no slot.
 */
type ConfigView = Pick<ReserveConfig, 'coverageRatioBps'> & {
  caps: Pick<ReserveConfig['caps'], 'stressBuffer'> & Partial<Pick<ReserveConfig['caps'], 'maxClaimPerPeriod'>>;
} & Partial<Pick<ReserveConfig, 'maxValueAgeSecs' | 'maxHeldBps'>>;
type StateView = Pick<
  VaultState,
  'brsBalance' | 'remainingCoverTotal' | 'provisions' | 'sharesOutstanding' | 'fulfilHalted' | 'mode'
> &
  HeldView;
/** The cached totals of the asset slots (`VaultState`, ADR 0041). Omitted = no slot. */
type HeldView = Partial<Pick<VaultState, 'heldParTotal' | 'heldValueTotal' | 'heldValuedAt'>>;

/**
 * The asset slots' cached totals as a gate counts them (`VaultState::held`):
 * both `0n` once they are older than `maxValueAgeSecs`, or while it is 0.
 */
export function heldTotals(
  config: Partial<Pick<ReserveConfig, 'maxValueAgeSecs'>>,
  state: HeldView,
  now: bigint,
): { par: bigint; haircut: bigint } {
  const maxAge = BigInt(config.maxValueAgeSecs ?? 0);
  const age = now - (state.heldValuedAt ?? 0n);
  if (maxAge === 0n || (age > 0n ? age : 0n) > maxAge) return { par: 0n, haircut: 0n };
  return { par: state.heldParTotal ?? 0n, haircut: state.heldValueTotal ?? 0n };
}

/** The external slot's fields a valuation reads (`ExternalSlot`, ADR 0043). */
type ExternalView = Pick<ExternalSlot, 'value' | 'postedAt' | 'maxAgeSecs' | 'markdownBps' | 'capBps' | 'haircutBps'>;
/** `ExternalSlot.flags` bit 0: a change that can raise the value NAV counts is pending. */
export const EXTERNAL_RAISE_PENDING = 1;

/**
 * What the external slot counts at `now` (`ExternalSlot::counted`): at par for
 * NAV, after the markdown and within the cap, and after the haircut for the
 * coverage gate. Both are `0n` once the post is stale (`fresh` is false). The
 * reserve's own `maxValueAgeSecs` is not read here.
 */
export function externalCounted(slot: ExternalView, brsBalance: bigint, now: bigint): { fresh: boolean; par: bigint; haircut: bigint } {
  const age = now - slot.postedAt;
  const fresh = slot.maxAgeSecs !== 0 && (age > 0n ? age : 0n) <= BigInt(slot.maxAgeSecs);
  if (!fresh) return { fresh, par: 0n, haircut: 0n };
  const par = countedPar(slot.value, slot.markdownBps, slot.capBps, brsBalance);
  return { fresh, par, haircut: afterCut(par, slot.haircutBps) };
}

const localNow = () => BigInt(Math.floor(Date.now() / 1000));

/**
 * The §4 snapshot the program computes from these accounts: the settlement
 * balance plus the asset slots' cached totals, at par for NAV and at their
 * haircut for the coverage gate (ADR 0041). `now` (unix seconds) decides
 * whether the cached totals still count; it defaults to the local clock. With
 * no slot the totals are 0 and `now` is not read.
 *
 * `external` is the reserve's external slot. With it the figures are those of
 * a gate that takes the slot (`refresh` and the fills): the slot is valued now,
 * on `state.brsBalance`, instead of read from the cache. No figure here holds
 * the settlement floor: a redemption fill is checked against it on what it
 * leaves ({@link redeemLeavesFloor}). `brsBalance` is the balance later in a
 * batch of fills: the slot is valued once, before the first.
 */
export function coverageFromAccounts(
  config: ConfigView,
  state: Pick<StateView, 'brsBalance' | 'remainingCoverTotal' | 'provisions'> & HeldView,
  opts: { brsBalance?: bigint; now?: bigint; external?: ExternalView | null } = {},
): Coverage {
  const brsBalance = opts.brsBalance ?? state.brsBalance;
  const now = opts.now ?? localNow();
  const x = opts.external;
  const counted = x && externalCounted(x, state.brsBalance, now);
  const held = heldTotals(config, counted ? { heldParTotal: counted.par, heldValueTotal: counted.haircut, heldValuedAt: now } : state, now);
  return computeCoverage({
    brsBalance,
    heldPar: held.par,
    heldHaircut: held.haircut,
    remainingCoverTotal: state.remainingCoverTotal,
    coverageRatioBps: config.coverageRatioBps,
    provisions: state.provisions,
    stressBuffer: config.caps.stressBuffer,
  });
}

export type DepositFill = { assets: bigint; shares: bigint; nav: bigint };
/** A pending deposit: its BRS and the owner's price limit (`0n` or omitted = none). */
export type DepositHead = { assets: bigint; minSharesOut?: bigint };
export type ExternalDepositStop = 'ExternalRaisePending' | 'ExternalValueStale' | 'ExternalMarkedDown' | 'ExternalCapExceeded';
export type DepositStop = 'ReserveUnderwater' | 'RequestTooSmall' | 'PriceLimitNotMet' | ExternalDepositStop;

/**
 * Why the external slot stops every deposit fill at `now` (ADR 0043), or
 * `null`: a change that can raise the value NAV counts is pending, or part of
 * the booked value does not count (a stale post or a reserve with no
 * `maxValueAgeSecs`, a markdown, the cap). An empty slot stops none.
 */
export function externalDepositStop(
  config: Partial<Pick<ReserveConfig, 'maxValueAgeSecs'>>,
  state: Pick<VaultState, 'brsBalance'>,
  slot: ExternalView & Pick<ExternalSlot, 'flags'>,
  now: bigint,
): ExternalDepositStop | null {
  if (slot.flags & EXTERNAL_RAISE_PENDING) return 'ExternalRaisePending';
  if (slot.value === 0n) return null;
  const { fresh, par } = externalCounted(slot, state.brsBalance, now);
  if (!fresh || !config.maxValueAgeSecs) return 'ExternalValueStale';
  if (slot.markdownBps !== 0) return 'ExternalMarkedDown';
  return par === slot.value ? null : 'ExternalCapExceeded';
}

/**
 * Shares each pending deposit would receive if `fulfil_deposits` filled them
 * now, in FIFO order (head first). Each fill is priced after the earlier
 * ones, as on-chain. `stoppedBy` is why the batch stopped early (an
 * underwater reserve, a fill that would mint 0 shares, an unmet price
 * limit), or `null`. Pause, halt, the NAV guard and the TVL cap are not
 * replayed here. `opts.external` is the reserve's external slot, if it has
 * one: the batch is priced on it and stops on {@link externalDepositStop}.
 */
export function previewDepositFulfil(
  config: ConfigView,
  state: StateView,
  requests: (bigint | DepositHead)[],
  opts: { now?: bigint; external?: (ExternalView & Pick<ExternalSlot, 'flags'>) | null } = {},
): { fills: DepositFill[]; stoppedBy: DepositStop | null } {
  const now = opts.now ?? localNow();
  let net = coverageFromAccounts(config, state, { now, external: opts.external }).netAssets;
  let shares = state.sharesOutstanding;
  const fills: DepositFill[] = [];
  const stop = opts.external ? externalDepositStop(config, state, opts.external, now) : null;
  if (stop) return { fills, stoppedBy: stop };
  if (isUnderwater(net, shares)) return { fills, stoppedBy: 'ReserveUnderwater' };
  for (const q of requests) {
    const { assets: a, minSharesOut = 0n } = typeof q === 'bigint' ? { assets: q } : q;
    const nav = conversionNav(shares, net);
    const out = sharesFor(a, shares, net);
    if (out === 0n) return { fills, stoppedBy: 'RequestTooSmall' };
    if (out < minSharesOut) return { fills, stoppedBy: 'PriceLimitNotMet' };
    net += a;
    shares += out;
    fills.push({ assets: a, shares: out, nav });
  }
  return { fills, stoppedBy: null };
}

/** An open redeem request: the shares it escrows (filled whole) and the owner's price limit. */
export type RedeemHead = { seq: bigint; shares: bigint; minAssetsOut?: bigint };
export type RedeemFill = { seq: bigint; shares: bigint; assets: bigint; nav: bigint };
export type RedeemStop =
  | 'Paused'
  | 'UnderCovered'
  | 'FulfilHalted'
  | 'RequestTooSmall'
  | 'PriceLimitNotMet'
  | 'ReserveUnderwater'
  | 'InsufficientFreeCapital'
  | 'InsufficientLiquidBalance';

/**
 * Whether a redemption fill that leaves `brsAfter` holds the settlement floor, as
 * `fulfil_redeems` checks it after each fill (ADR 0045): on the slot's booked
 * value, whatever counts of it. Always `true` with no slot or an empty one.
 */
export function redeemLeavesFloor(
  config: { caps: Partial<Pick<ReserveConfig['caps'], 'maxClaimPerPeriod'>> } & Partial<Pick<ReserveConfig, 'maxHeldBps'>>,
  state: Pick<VaultState, 'provisions'>,
  external: Pick<ExternalSlot, 'value'> | null | undefined,
  brsAfter: bigint,
): boolean {
  const minSettlementBps = 10_000 - Math.min(config.maxHeldBps ?? 0, 10_000);
  return settlementFloorHolds(brsAfter, external?.value ?? 0n, minSettlementBps, state.provisions, config.caps.maxClaimPerPeriod ?? 0n);
}

/**
 * What `fulfil_redeems(count, max_assets)` would fill from these pending
 * requests (head first, dead seqs already skipped). `stoppedBy` is the reason
 * the batch stopped before `count`, or the error the program would return
 * for a call that fills nothing; `null` when it simply ran out of requests or
 * reached `count`. `opts.external` is the reserve's external slot, if it has
 * one (ADR 0043): while it holds value every fill must leave the settlement
 * floor ({@link redeemLeavesFloor}).
 */
export function previewRedeemFulfil(
  config: ConfigView & { paused?: boolean },
  state: StateView,
  requests: RedeemHead[],
  opts: { count?: number; maxAssets?: bigint; now?: bigint; external?: ExternalView | null } = {},
): { fills: RedeemFill[]; stoppedBy: RedeemStop | null } {
  const count = opts.count ?? 8;
  const maxAssets = opts.maxAssets ?? U64_MAX;
  const refuse = (r: RedeemStop) => ({ fills: [] as RedeemFill[], stoppedBy: r });
  if (config.paused) return refuse('Paused');
  if (state.mode !== 0) return refuse('UnderCovered');
  if (state.fulfilHalted) return refuse('FulfilHalted');
  const seam = { now: opts.now ?? localNow(), external: opts.external };
  const start = coverageFromAccounts(config, state, seam);
  if (start.underCovered) return refuse('UnderCovered');
  // NAV per share below the smallest unit with shares outstanding (ADR 0029).
  if (isUnderwater(start.netAssets, state.sharesOutstanding)) return refuse('ReserveUnderwater');

  let brs = state.brsBalance;
  let shares = state.sharesOutstanding;
  let paid = 0n;
  const fills: RedeemFill[] = [];
  for (const r of requests) {
    if (fills.length >= count) break;
    if (r.shares === 0n) continue;
    const sol = coverageFromAccounts(config, state, { ...seam, brsBalance: brs });
    const adminLeft = maxAssets - paid;
    const budget = [adminLeft, sol.freeCapital, sol.liquidBudget].reduce((m, x) => (x < m ? x : m));
    const value = assetsFor(r.shares, shares, sol.netAssets);
    // Worth nothing: never filled (ADR 0029); the batch stops at the head.
    if (value === 0n) return { fills, stoppedBy: 'RequestTooSmall' };
    if (value > budget) {
      const liquidBinds = sol.liquidBudget < sol.freeCapital && sol.liquidBudget < adminLeft;
      return { fills, stoppedBy: liquidBinds ? 'InsufficientLiquidBalance' : 'InsufficientFreeCapital' };
    }
    if (!redeemLeavesFloor(config, state, opts.external, brs - value)) return { fills, stoppedBy: 'InsufficientLiquidBalance' };
    if (value < (r.minAssetsOut ?? 0n)) return { fills, stoppedBy: 'PriceLimitNotMet' };
    fills.push({ seq: r.seq, shares: r.shares, assets: value, nav: conversionNav(shares, sol.netAssets) });
    paid += value;
    brs -= value;
    shares -= r.shares;
  }
  return { fills, stoppedBy: null };
}
