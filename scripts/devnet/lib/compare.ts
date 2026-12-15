/**
 * verify.ts: the on-chain `ProtocolConfig` and `ReserveConfig` against the
 * deploy config, field by field, and on devnet against the locked devnet
 * values. Table-driven so fields can be added or removed with the program's
 * layout. Pure over decoded data.
 */
import { getAddressDecoder, type Address } from '@solana/kit';
import type { ProtocolConfig, ReserveConfig } from '../../../clients/js/src';
import { PILOT_PRODUCT_MASK, PILOT_RISK_BANDS } from './compose';
import { RESERVE_DECIMALS } from './checks';
import type { DeployConfig } from './config';

type Value = bigint | string;
const DEFAULT_KEY = '11111111111111111111111111111111';
const v = (x: number | bigint | string): Value => (typeof x === 'string' ? x : BigInt(x));

/** The two config accounts verify.ts reads. */
export type OnChain = { protocol: ProtocolConfig; reserve: ReserveConfig };

export type FieldCheck = {
  /** Program field name, as FAIL messages print it. */
  field: string;
  onChain: (c: OnChain) => Value;
  expected: (cfg: DeployConfig) => Value;
};

const P = (f: (p: ProtocolConfig) => Value) => (c: OnChain) => f(c.protocol);
const R = (f: (r: ReserveConfig) => Value) => (c: OnChain) => f(c.reserve);

/** Every config field `initialize` / `set_config` writes, plus the immutable ones. */
export const CONFIG_FIELDS: FieldCheck[] = [
  { field: 'fee_take_bps', onChain: P((p) => v(p.feeTakeBps)), expected: (f) => v(f.feeTakeBps) },
  { field: 'min_coverage_ratio_bps', onChain: P((p) => v(p.minCoverageRatioBps)), expected: (f) => v(f.minCoverageRatioBps) },
  { field: 'max_cover_adjust_bps_ceiling', onChain: P((p) => v(p.maxCoverAdjustBpsCeiling)), expected: (f) => v(f.maxCoverAdjustBpsCeiling) },
  { field: 'rent_collector', onChain: P((p) => p.rentCollector), expected: (f) => f.rentCollector },
  // Audit #5 S-R4-4.
  { field: 'config_delay_secs', onChain: P((p) => v(p.configDelaySecs)), expected: (f) => v(f.configDelaySecs) },
  { field: 'reserve_count', onChain: P((p) => v(p.reserveCount)), expected: (f) => v(f.reserveIndex + 1) },
  // Audit #5 R5T-2: unset (the default key) until the file names one.
  { field: 'compliance_account', onChain: P((p) => p.complianceAccount), expected: (f) => f.complianceAccount ?? DEFAULT_KEY },
  // Off at deploy (ADR 0038 values off by default; cover adjustments off until set through governance, ADR 0032).
  { field: 'caps.max_open_provisions', onChain: R((c) => v(c.caps.maxOpenProvisions)), expected: () => 0n },
  { field: 'caps.max_cover_adjust_bps', onChain: R((c) => v(c.caps.maxCoverAdjustBps)), expected: () => 0n },
  { field: 'max_cover_adjust_until', onChain: R((c) => v(c.maxCoverAdjustUntil)), expected: () => 0n },
  // Inert at deploy (ADR 0041, ADR 0043): no asset slot, a 100% settlement floor, no cached slot value counts.
  { field: 'adapter_count', onChain: R((c) => v(c.adapterCount)), expected: () => 0n },
  { field: 'max_held_bps', onChain: R((c) => v(c.maxHeldBps)), expected: () => 0n },
  { field: 'max_value_age_secs', onChain: R((c) => v(c.maxValueAgeSecs)), expected: () => 0n },
  { field: 'reserve_index', onChain: R((c) => v(c.reserveIndex)), expected: (f) => v(f.reserveIndex) },
  { field: 'jurisdiction', onChain: R((c) => new TextDecoder().decode(c.jurisdiction as Uint8Array)), expected: (f) => f.jurisdiction },
  { field: 'coverage_ratio_bps', onChain: R((c) => v(c.coverageRatioBps)), expected: (f) => v(f.coverageRatioBps) },
  { field: 'caps.max_tvl', onChain: R((c) => v(c.caps.maxTvl)), expected: (f) => v(f.caps.maxTvl) },
  { field: 'caps.max_cover_per_guarantee', onChain: R((c) => v(c.caps.maxCoverPerGuarantee)), expected: (f) => v(f.caps.maxCoverPerGuarantee) },
  { field: 'caps.max_claim_per_call', onChain: R((c) => v(c.caps.maxClaimPerCall)), expected: (f) => v(f.caps.maxClaimPerCall) },
  { field: 'caps.max_claim_per_period', onChain: R((c) => v(c.caps.maxClaimPerPeriod)), expected: (f) => v(f.caps.maxClaimPerPeriod) },
  { field: 'caps.min_request', onChain: R((c) => v(c.caps.minRequest)), expected: (f) => v(f.caps.minRequest) },
  { field: 'caps.max_request', onChain: R((c) => v(c.caps.maxRequest)), expected: (f) => v(f.caps.maxRequest) },
  { field: 'caps.max_nav_move_bps', onChain: R((c) => v(c.caps.maxNavMoveBps)), expected: (f) => v(f.caps.maxNavMoveBps) },
  { field: 'caps.max_new_cover_per_period', onChain: R((c) => v(c.caps.maxNewCoverPerPeriod)), expected: (f) => v(f.caps.maxNewCoverPerPeriod) },
  // Audit #5 S-R4-4: the ADR 0019 carves, 0 when the file leaves them out (init writes 0, caps.ts keeps on-chain).
  { field: 'caps.stress_buffer', onChain: R((c) => v(c.caps.stressBuffer)), expected: (f) => v(f.caps.stressBuffer ?? 0n) },
  { field: 'caps.max_queue_wait_secs', onChain: R((c) => v(c.caps.maxQueueWaitSecs)), expected: (f) => v(f.caps.maxQueueWaitSecs ?? 0n) },
  { field: 'caps.max_reinstate_age', onChain: R((c) => v(c.caps.maxReinstateAge)), expected: (f) => v(f.caps.maxReinstateAge ?? 0n) },
  { field: 'product_mask', onChain: R((c) => v(c.productMask)), expected: () => PILOT_PRODUCT_MASK },
  { field: 'risk_band_min', onChain: R((c) => v(c.riskBandMin)), expected: () => v(PILOT_RISK_BANDS.min) },
  { field: 'risk_band_max', onChain: R((c) => v(c.riskBandMax)), expected: () => v(PILOT_RISK_BANDS.max) },
  { field: 'settle_grace_secs', onChain: R((c) => v(c.settleGraceSecs)), expected: (f) => v(f.settleGraceSecs) },
  // Reclaim stays off until the 0036 §6 gate (plan D7).
  { field: 'close_delay_secs', onChain: R((c) => v(c.closeDelaySecs)), expected: () => 0n },
  { field: 'reserve_decimals', onChain: R((c) => v(c.reserveDecimals)), expected: () => v(RESERVE_DECIMALS) },
  { field: 'reserve_mint', onChain: R((c) => c.reserveMint), expected: (f) => f.reserveMint },
  { field: 'reserve_token_program', onChain: R((c) => c.reserveTokenProgram), expected: (f) => f.reserveTokenProgram },
  { field: 'treasury_account', onChain: R((c) => c.treasuryAccount), expected: (f) => f.treasuryAccount },
  { field: 'payments_account', onChain: R((c) => c.paymentsAccount), expected: (f) => f.paymentsAccount },
  { field: 'mutav_capital_wallet', onChain: R((c) => c.mutavCapitalWallet), expected: (f) => f.mutavCapitalWallet },
];

/** Each failure starts with the field name. */
export function compareConfig(onChain: OnChain, cfg: DeployConfig): string[] {
  const out: string[] = [];
  for (const f of CONFIG_FIELDS) {
    const got = f.onChain(onChain);
    const want = f.expected(cfg);
    if (got !== want) out.push(`${f.field}: on-chain ${got}, config ${want}`);
  }
  return out;
}

const BRL = 1_000_000n;

export type LockedValue = {
  field: string;
  onChain: (c: OnChain) => Value;
  value: Value;
  /** Printed when the on-chain value is above the locked one. */
  whenRaised?: string;
};

/**
 * The locked devnet values: the founders' pilot parameters (ADR 0028, which
 * supersedes the devnet caps of ADR 0016 / ADR 0022). A devnet deploy must
 * hold every one of them.
 * The claim window is the program constant `CLAIM_WINDOW_DAYS` (31), so it
 * is not a config value. TODO: add the unsolicited dust threshold (R$10) once
 * `init_reserve` / `set_reserve_config` set it.
 */
export const DEVNET_LOCKED: LockedValue[] = [
  { field: 'coverage_ratio_bps', onChain: R((c) => v(c.coverageRatioBps)), value: 2_500n },
  { field: 'fee_take_bps', onChain: P((p) => v(p.feeTakeBps)), value: 2_000n },
  { field: 'min_coverage_ratio_bps', onChain: P((p) => v(p.minCoverageRatioBps)), value: 1_000n },
  { field: 'max_cover_adjust_bps_ceiling', onChain: P((p) => v(p.maxCoverAdjustBpsCeiling)), value: 5_000n },
  { field: 'settle_grace_secs', onChain: R((c) => v(c.settleGraceSecs)), value: 30n * 86_400n },
  { field: 'caps.max_tvl', onChain: R((c) => v(c.caps.maxTvl)), value: 1_000_000n * BRL },
  { field: 'caps.max_cover_per_guarantee', onChain: R((c) => v(c.caps.maxCoverPerGuarantee)), value: 120_000n * BRL },
  { field: 'caps.max_claim_per_call', onChain: R((c) => v(c.caps.maxClaimPerCall)), value: 15_000n * BRL },
  {
    field: 'caps.max_claim_per_period',
    onChain: R((c) => v(c.caps.maxClaimPerPeriod)),
    value: 20_000n * BRL,
    whenRaised: 'the cap is raised (e.g. for a large claim payment); lower it back to the locked value with set_reserve_config once that payment is made',
  },
  { field: 'caps.min_request', onChain: R((c) => v(c.caps.minRequest)), value: 1_000n * BRL },
  { field: 'caps.max_request', onChain: R((c) => v(c.caps.maxRequest)), value: 100_000n * BRL },
  { field: 'caps.max_nav_move_bps', onChain: R((c) => v(c.caps.maxNavMoveBps)), value: 10_000n },
  { field: 'caps.stress_buffer', onChain: R((c) => v(c.caps.stressBuffer)), value: 19_000n * BRL },
  // ADR 0038 d2, founder decision 2026-12-08.
  { field: 'caps.max_new_cover_per_period', onChain: R((c) => v(c.caps.maxNewCoverPerPeriod)), value: 1_350_000n * BRL },
  { field: 'reserve_decimals', onChain: R((c) => v(c.reserveDecimals)), value: v(RESERVE_DECIMALS) },
];

export function checkDevnetLocked(onChain: OnChain): string[] {
  const out: string[] = [];
  for (const l of DEVNET_LOCKED) {
    const got = l.onChain(onChain);
    if (got === l.value) continue;
    const raised = l.whenRaised && typeof got === 'bigint' && typeof l.value === 'bigint' && got > l.value;
    out.push(`${l.field}: on-chain ${got}, locked devnet value ${l.value}${raised ? `; ${l.whenRaised}` : ''}`);
  }
  return out;
}

type TokenAccount = { owner: Address; data: Uint8Array } | null;

/**
 * The treasury and payments accounts: token accounts of the reserve mint
 * under the reserve token program, and not owned by the operator (AV-3).
 */
export function checkMoneyAccounts(
  a: { treasury: TokenAccount; payments: TokenAccount },
  cfg: Pick<DeployConfig, 'reserveMint' | 'reserveTokenProgram'>,
  operator: Address,
): string[] {
  const out: string[] = [];
  const dec = getAddressDecoder();
  for (const [field, acc] of [
    ['treasury_account', a.treasury],
    ['payments_account', a.payments],
  ] as const) {
    if (!acc) {
      out.push(`${field} not found`);
      continue;
    }
    if (acc.owner !== cfg.reserveTokenProgram) out.push(`${field} is owned by program ${acc.owner}, not ${cfg.reserveTokenProgram}`);
    if (acc.data.length < 165) {
      out.push(`${field} is not a token account`);
      continue;
    }
    const mint = dec.decode(acc.data.subarray(0, 32));
    const owner = dec.decode(acc.data.subarray(32, 64));
    if (mint !== cfg.reserveMint) out.push(`${field} holds mint ${mint}, not ${cfg.reserveMint}`);
    if (owner === operator) out.push(`${field} is owned by the operator ${operator}; money accounts must not be`);
  }
  return out;
}
