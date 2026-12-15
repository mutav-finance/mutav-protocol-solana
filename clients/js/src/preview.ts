/**
 * Previews of the capital instructions, from decoded `ReserveConfig` and
 * `VaultState`. They replay the program's rules with the math mirror, so a
 * preview matches the program for the same state; the program is still the
 * authority, and state can move between the read and the transaction.
 *
 * Whole fills only, like the program (ADR 0019).
 */
import type { ReserveConfig } from './generated/accounts/reserveConfig';
import type { VaultState } from './generated/accounts/vaultState';
import {
  assetsFor,
  computeCoverage,
  conversionNav,
  isUnderwater,
  settlementFloor,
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

/**
 * The §4 snapshot the program computes from these accounts: the settlement
 * balance plus the asset slots' cached totals, at par for NAV and at their
 * haircut for the coverage gate (ADR 0041). `now` (unix seconds) decides
 * whether the cached totals still count; it defaults to the local clock. With
 * no slot the totals are 0 and `now` is not read.
 *
 * `externalValue` is the external slot's booked value (`ExternalSlot.value`):
 * while it is above 0, `liquidBudget` keeps the settlement floor back, as
 * `fulfil_redeems` does. Other gates keep back only the provisions.
 */
export function coverageFromAccounts(
  config: ConfigView,
  state: Pick<StateView, 'brsBalance' | 'remainingCoverTotal' | 'provisions'> & HeldView,
  opts: { brsBalance?: bigint; now?: bigint; externalValue?: bigint } = {},
): Coverage {
  const brsBalance = opts.brsBalance ?? state.brsBalance;
  const held = heldTotals(config, state, opts.now ?? BigInt(Math.floor(Date.now() / 1000)));
  const floor =
    (opts.externalValue ?? 0n) > 0n
      ? settlementFloor(
          10_000 - Math.min(config.maxHeldBps ?? 0, 10_000),
          brsBalance + held.par > U64_MAX ? U64_MAX : brsBalance + held.par,
          state.provisions,
          config.caps.maxClaimPerPeriod ?? 0n,
        )
      : 0n;
  return computeCoverage({
    brsBalance,
    heldPar: held.par,
    heldHaircut: held.haircut,
    settlementFloor: floor,
    remainingCoverTotal: state.remainingCoverTotal,
    coverageRatioBps: config.coverageRatioBps,
    provisions: state.provisions,
    stressBuffer: config.caps.stressBuffer,
  });
}

export type DepositFill = { assets: bigint; shares: bigint; nav: bigint };
/** A pending deposit: its BRS and the owner's price limit (`0n` or omitted = none). */
export type DepositHead = { assets: bigint; minSharesOut?: bigint };
export type DepositStop = 'ReserveUnderwater' | 'RequestTooSmall' | 'PriceLimitNotMet' | 'ExternalRaisePending';

/**
 * Shares each pending deposit would receive if `fulfil_deposits` filled them
 * now, in FIFO order (head first). Each fill is priced after the earlier
 * ones, as on-chain. `stoppedBy` is why the batch stopped early (an
 * underwater reserve, a fill that would mint 0 shares, an unmet price
 * limit), or `null`. Pause, halt, the NAV guard and the TVL cap are not
 * replayed here. `opts.raisePending` is the external slot's pending-raise
 * flag (ADR 0043): while it is set the program fills no deposit.
 */
export function previewDepositFulfil(
  config: ConfigView,
  state: StateView,
  requests: (bigint | DepositHead)[],
  opts: { now?: bigint; raisePending?: boolean } = {},
): { fills: DepositFill[]; stoppedBy: DepositStop | null } {
  let net = coverageFromAccounts(config, state, opts).netAssets;
  let shares = state.sharesOutstanding;
  const fills: DepositFill[] = [];
  if (opts.raisePending) return { fills, stoppedBy: 'ExternalRaisePending' };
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
 * What `fulfil_redeems(count, max_assets)` would fill from these pending
 * requests (head first, dead seqs already skipped). `stoppedBy` is the reason
 * the batch stopped before `count`, or the error the program would return
 * for a call that fills nothing; `null` when it simply ran out of requests or
 * reached `count`. With `opts.externalValue` above 0 (the external slot's
 * booked value, ADR 0043) the liquid budget keeps the settlement floor back.
 */
export function previewRedeemFulfil(
  config: ConfigView & { paused?: boolean },
  state: StateView,
  requests: RedeemHead[],
  opts: { count?: number; maxAssets?: bigint; now?: bigint; externalValue?: bigint } = {},
): { fills: RedeemFill[]; stoppedBy: RedeemStop | null } {
  const count = opts.count ?? 8;
  const maxAssets = opts.maxAssets ?? U64_MAX;
  const refuse = (r: RedeemStop) => ({ fills: [] as RedeemFill[], stoppedBy: r });
  if (config.paused) return refuse('Paused');
  if (state.mode !== 0) return refuse('UnderCovered');
  if (state.fulfilHalted) return refuse('FulfilHalted');
  const seam = { now: opts.now, externalValue: opts.externalValue };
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
    if (value < (r.minAssetsOut ?? 0n)) return { fills, stoppedBy: 'PriceLimitNotMet' };
    fills.push({ seq: r.seq, shares: r.shares, assets: value, nav: conversionNav(shares, sol.netAssets) });
    paid += value;
    brs -= value;
    shares -= r.shares;
  }
  return { fills, stoppedBy: null };
}
