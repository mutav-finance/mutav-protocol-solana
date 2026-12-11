import { describe, expect, test } from 'bun:test';
import { address, createNoopSigner } from '@solana/kit';
import {
  COMPUTE_BUDGET_PROGRAM,
  CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT,
  INIT_RESERVE_COMPUTE_UNIT_LIMIT,
  PAY_CLAIM_COMPUTE_UNIT_LIMIT,
  SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT,
  MAX_COMPUTE_UNIT_LIMIT,
  setComputeUnitLimitInstruction,
  SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT,
  SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT,
} from '../devnet/lib/compute';
import { composeSetAllowlistRoot } from '../devnet/lib/compose';
import { parseConfig } from '../devnet/lib/config';
import { toPayload } from '../devnet/lib/proposal';
import { filled } from './fixtures';

describe('compute-unit limits (opt-level z)', () => {
  test('SetComputeUnitLimit is instruction 2 with u32 little-endian units, no accounts', () => {
    const ix = setComputeUnitLimitInstruction(260_000);
    expect(ix.programAddress).toBe(address('ComputeBudget111111111111111111111111111111'));
    expect(ix.programAddress).toBe(COMPUTE_BUDGET_PROGRAM);
    expect(ix.accounts).toEqual([]);
    expect(Array.from(ix.data!)).toEqual([2, 0xa0, 0xf7, 0x03, 0x00]);
  });

  test('limits stay within the runtime maximum and above the 200k default', () => {
    for (const units of [INIT_RESERVE_COMPUTE_UNIT_LIMIT, CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT, SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT, SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT, SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT]) {
      expect(units).toBeGreaterThan(200_000);
      expect(units).toBeLessThanOrEqual(MAX_COMPUTE_UNIT_LIMIT);
    }
    for (const bad of [0, -1, 1.5, MAX_COMPUTE_UNIT_LIMIT + 1]) {
      expect(() => setComputeUnitLimitInstruction(bad)).toThrow(/compute-unit limit/);
    }
  });

  test('pay_claim keeps about 1.7x its worst case (96,657 CU): compute must never refuse a claim payment', () => {
    expect(PAY_CLAIM_COMPUTE_UNIT_LIMIT).toBeGreaterThanOrEqual(Math.ceil(97_817 * 1.7));
    expect(CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT).toBeGreaterThanOrEqual(Math.ceil(228_609 * 1.5));
  });

  test('the reserve-init proposal (init_reserve + new-cover budget) keeps 1.5x its Squads worst case (302,309 CU)', () => {
    expect(SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT).toBeGreaterThanOrEqual(Math.ceil(302_309 * 1.5));
    // 302,309 is 0.94 of the generic execute limit: too thin to share it.
    expect(302_309 / SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT).toBeGreaterThan(0.85);
  });

  test('every proposal payload names the execute limit', async () => {
    const cfg = parseConfig(filled());
    const ix = await composeSetAllowlistRoot(cfg, new Uint8Array(32), createNoopSigner(cfg.admin));
    const p = toPayload({ title: 't', cluster: cfg.cluster, multisig: cfg.squads.multisig, vaultIndex: 0, vault: cfg.admin }, [ix]);
    expect(p.executeComputeUnitLimit).toBe(SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT);
    // The limit is for the outer execute transaction, never an inner instruction.
    expect(p.instructions.map((i) => i.programAddress)).not.toContain(COMPUTE_BUDGET_PROGRAM);
    expect(toPayload({ title: 't', cluster: cfg.cluster, multisig: cfg.squads.multisig, vaultIndex: 0, vault: cfg.admin, executeComputeUnitLimit: SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT }, [ix]).executeComputeUnitLimit).toBe(
      SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT,
    );
  });
});

describe('composeSetAllowlistRoot (#151)', () => {
  test('refuses a root that is not 32 bytes (the encoder would pad or truncate it)', async () => {
    const cfg = parseConfig(filled());
    for (const n of [0, 31, 33]) {
      await expect(composeSetAllowlistRoot(cfg, new Uint8Array(n), createNoopSigner(cfg.admin))).rejects.toThrow('root must be 32 bytes');
    }
  });
});
