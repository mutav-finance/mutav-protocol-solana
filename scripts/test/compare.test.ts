import { describe, expect, test } from 'bun:test';
import { getAddressEncoder, type Address } from '@solana/kit';
import { blankConfig } from '../../clients/js/test/fakes';
import { checkDevnetLocked, checkMoneyAccounts, compareConfig, CONFIG_FIELDS, DEVNET_LOCKED, type OnChain } from '../devnet/lib/compare';
import { PILOT_PRODUCT_MASK } from '../devnet/lib/compose';
import { parseConfig, type DeployConfig } from '../devnet/lib/config';
import { blankProtocol, filled, testAddress } from './fixtures';

const BRL = 1_000_000n;

/** The on-chain configs a correct init sequence from `cfg` would leave. */
function onChainFrom(cfg: DeployConfig): OnChain {
  const b = blankConfig();
  return {
    protocol: {
      ...blankProtocol(),
      admin: cfg.admin,
      pauser: cfg.pauser,
      feeTakeBps: cfg.feeTakeBps,
      minCoverageRatioBps: cfg.minCoverageRatioBps,
      maxCoverAdjustBpsCeiling: cfg.maxCoverAdjustBpsCeiling,
      rentCollector: cfg.rentCollector,
      complianceAccount: cfg.complianceAccount!,
      configDelaySecs: cfg.configDelaySecs,
      reserveCount: cfg.reserveIndex + 1,
    },
    reserve: {
      ...b,
      reserveIndex: cfg.reserveIndex,
      jurisdiction: new TextEncoder().encode(cfg.jurisdiction),
      operator: cfg.operator,
      reserveMint: cfg.reserveMint,
      reserveTokenProgram: cfg.reserveTokenProgram,
      reserveDecimals: 6,
      coverageRatioBps: cfg.coverageRatioBps,
      paymentsAccount: cfg.paymentsAccount,
      treasuryAccount: cfg.treasuryAccount,
      mutavCapitalWallet: cfg.mutavCapitalWallet,
      productMask: PILOT_PRODUCT_MASK,
      riskBandMin: 0,
      riskBandMax: 255,
      settleGraceSecs: cfg.settleGraceSecs,
      // A carve the file leaves out is 0 on-chain (init writes 0).
      caps: { ...b.caps, ...cfg.caps, stressBuffer: cfg.caps.stressBuffer ?? 0n, maxQueueWaitSecs: cfg.caps.maxQueueWaitSecs ?? 0n, maxReinstateAge: cfg.caps.maxReinstateAge ?? 0n },
    },
  };
}

const devnetCfg = () => parseConfig(filled());

describe('compareConfig (on-chain vs the deploy config)', () => {
  test('a reserve initialised from the config matches it', () => {
    const cfg = devnetCfg();
    expect(compareConfig(onChainFrom(cfg), cfg)).toEqual([]);
  });

  test.each<[string, (c: OnChain) => void]>([
    ['fee_take_bps', (c) => (c.protocol.feeTakeBps = 1_000)],
    ['min_coverage_ratio_bps', (c) => (c.protocol.minCoverageRatioBps = 2_000)],
    ['max_cover_adjust_bps_ceiling', (c) => (c.protocol.maxCoverAdjustBpsCeiling = 1)],
    ['rent_collector', (c) => (c.protocol.rentCollector = testAddress(55))],
    ['compliance_account', (c) => (c.protocol.complianceAccount = testAddress(56))],
    ['caps.stress_buffer', (c) => (c.reserve.caps.stressBuffer += 1n)],
    ['caps.max_queue_wait_secs', (c) => (c.reserve.caps.maxQueueWaitSecs = 1n)],
    ['caps.max_reinstate_age', (c) => (c.reserve.caps.maxReinstateAge = 1n)],
    ['config_delay_secs', (c) => (c.protocol.configDelaySecs = 172_800n)],
    ['reserve_count', (c) => (c.protocol.reserveCount = 2)],
    ['caps.max_open_provisions', (c) => (c.reserve.caps.maxOpenProvisions = 1n)],
    ['caps.max_cover_adjust_bps', (c) => (c.reserve.caps.maxCoverAdjustBps = 450)],
    ['max_cover_adjust_until', (c) => (c.reserve.maxCoverAdjustUntil = 1n)],
    ['reserve_index', (c) => (c.reserve.reserveIndex = 1)],
    ['jurisdiction', (c) => (c.reserve.jurisdiction = new TextEncoder().encode('PT'))],
    ['coverage_ratio_bps', (c) => (c.reserve.coverageRatioBps = 2_000)],
    ['caps.max_tvl', (c) => (c.reserve.caps.maxTvl += 1n)],
    ['caps.max_cover_per_guarantee', (c) => (c.reserve.caps.maxCoverPerGuarantee += 1n)],
    ['caps.max_claim_per_call', (c) => (c.reserve.caps.maxClaimPerCall += 1n)],
    ['caps.max_claim_per_period', (c) => (c.reserve.caps.maxClaimPerPeriod += 1n)],
    ['caps.min_request', (c) => (c.reserve.caps.minRequest += 1n)],
    ['caps.max_request', (c) => (c.reserve.caps.maxRequest += 1n)],
    ['caps.max_nav_move_bps', (c) => (c.reserve.caps.maxNavMoveBps = 100)],
    ['product_mask', (c) => (c.reserve.productMask = 3n)],
    ['risk_band_min', (c) => (c.reserve.riskBandMin = 1)],
    ['risk_band_max', (c) => (c.reserve.riskBandMax = 9)],
    ['settle_grace_secs', (c) => (c.reserve.settleGraceSecs += 1n)],
    ['close_delay_secs', (c) => (c.reserve.closeDelaySecs = 1n)],
    ['reserve_decimals', (c) => (c.reserve.reserveDecimals = 9)],
    ['reserve_mint', (c) => (c.reserve.reserveMint = testAddress(50))],
    ['reserve_token_program', (c) => (c.reserve.reserveTokenProgram = testAddress(51))],
    ['treasury_account', (c) => (c.reserve.treasuryAccount = testAddress(52))],
    ['payments_account', (c) => (c.reserve.paymentsAccount = testAddress(53))],
    ['mutav_capital_wallet', (c) => (c.reserve.mutavCapitalWallet = testAddress(54))],
  ])('a different %s fails and is named', (field, mutate) => {
    const cfg = devnetCfg();
    const c = onChainFrom(cfg);
    mutate(c);
    const f = compareConfig(c, cfg);
    expect(f).toHaveLength(1);
    expect(f[0]!.startsWith(`${field}:`)).toBe(true);
  });

  test('the field table has unique names', () => {
    const names = CONFIG_FIELDS.map((f) => f.field);
    expect(new Set(names).size).toBe(names.length);
  });
});

describe('checkDevnetLocked', () => {
  test('the example config, deployed, holds every locked devnet value', () => {
    expect(checkDevnetLocked(onChainFrom(devnetCfg()))).toEqual([]);
  });

  test('the locked values (spec decisions)', () => {
    const v = Object.fromEntries(DEVNET_LOCKED.map((l) => [l.field, l.value]));
    expect(v).toEqual({
      coverage_ratio_bps: 2_500n,
      fee_take_bps: 2_000n,
      min_coverage_ratio_bps: 1_000n,
      max_cover_adjust_bps_ceiling: 5_000n,
      settle_grace_secs: 30n * 86_400n,
      'caps.max_tvl': 1_000_000n * BRL,
      'caps.max_cover_per_guarantee': 120_000n * BRL,
      'caps.max_claim_per_call': 15_000n * BRL,
      'caps.max_claim_per_period': 20_000n * BRL,
      'caps.min_request': 1_000n * BRL,
      'caps.max_request': 100_000n * BRL,
      'caps.max_nav_move_bps': 10_000n,
      'caps.stress_buffer': 19_000n * BRL,
      'caps.max_new_cover_per_period': 1_350_000n * BRL,
      reserve_decimals: 6n,
    });
  });

  test('a drifted value fails, naming the field', () => {
    const c = onChainFrom(devnetCfg());
    c.reserve.caps.maxTvl = 1_500_000n * BRL;
    c.reserve.caps.maxNavMoveBps = 1;
    const f = checkDevnetLocked(c);
    expect(f).toHaveLength(2);
    expect(f[0]).toStartWith('caps.max_tvl:');
    expect(f[1]).toStartWith('caps.max_nav_move_bps:');
  });

  test('a raised claim cap per period says it must be lowered after the large payment', () => {
    const c = onChainFrom(devnetCfg());
    c.reserve.caps.maxClaimPerPeriod = 60_000n * BRL;
    const f = checkDevnetLocked(c).join('\n');
    expect(f).toContain('caps.max_claim_per_period');
    expect(f).toContain('raised');
    expect(f).toContain('lower it');
  });

  test('a claim cap per period below the locked value is a plain mismatch', () => {
    const c = onChainFrom(devnetCfg());
    c.reserve.caps.maxClaimPerPeriod = 5_000n * BRL;
    expect(checkDevnetLocked(c).join('\n')).not.toContain('raised');
  });
});

describe('checkMoneyAccounts', () => {
  const cfg = devnetCfg();
  /** SPL token account: mint (32) | owner (32) | amount … */
  const tokenAccount = (mint: Address, owner: Address) => {
    const b = new Uint8Array(165);
    b.set(getAddressEncoder().encode(mint), 0);
    b.set(getAddressEncoder().encode(owner), 32);
    return { owner: cfg.reserveTokenProgram, data: b };
  };
  const ok = () => ({
    treasury: tokenAccount(cfg.reserveMint, testAddress(60)),
    payments: tokenAccount(cfg.reserveMint, testAddress(61)),
  });

  test('BRS accounts owned by others pass', () => {
    expect(checkMoneyAccounts(ok(), cfg, cfg.operator)).toEqual([]);
  });
  test('an account owned by the operator fails', () => {
    const a = ok();
    a.payments = tokenAccount(cfg.reserveMint, cfg.operator);
    expect(checkMoneyAccounts(a, cfg, cfg.operator).join()).toContain('payments_account is owned by the operator');
  });
  test('a wrong mint, a wrong program or a missing account fails', () => {
    const a = ok();
    a.treasury = tokenAccount(testAddress(62), testAddress(60));
    expect(checkMoneyAccounts(a, cfg, cfg.operator).join()).toContain('treasury_account holds mint');
    expect(checkMoneyAccounts({ ...ok(), treasury: { ...ok().treasury, owner: testAddress(63) } }, cfg, cfg.operator).join()).toContain('treasury_account is owned by program');
    expect(checkMoneyAccounts({ ...ok(), payments: null }, cfg, cfg.operator).join()).toContain('payments_account not found');
  });
});

describe('verify field coverage (audit #5 S-R4-4)', () => {
  const snake = (k: string) => k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
  test('every cap is compared', () => {
    const fields = new Set(CONFIG_FIELDS.map((f) => f.field));
    const caps = Object.keys(blankConfig().caps).filter((k) => k !== 'reserved');
    expect(caps.filter((k) => !fields.has(`caps.${snake(k)}`))).toEqual([]);
  });
  test('every ProtocolConfig field is compared here or by postDeployChecks, or is not a deploy value', () => {
    const fields = new Set(CONFIG_FIELDS.map((f) => f.field));
    // postDeployChecks: admin, pauser, guardians, every pending handover or destination, the pause flag.
    const elsewhere = /^(admin|pauser|guardians|paused|pending_.*)$/;
    const notDeploy = new Set(['discriminator', 'version', 'bump', 'config_seq', 'reserved', 'product_count']);
    const keys = Object.keys(blankProtocol()).map(snake);
    expect(keys.filter((k) => !fields.has(k) && !elsewhere.test(k) && !notDeploy.has(k))).toEqual([]);
  });
});
