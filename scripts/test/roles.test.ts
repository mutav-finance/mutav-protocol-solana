import { describe, expect, test } from 'bun:test';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { main } from '../devnet/roles';
import { filled } from './fixtures';

describe('roles.ts cluster guard', () => {
  const run = async (url: string, confirm?: string) => {
    const dir = mkdtempSync(join(tmpdir(), 'mutav-roles-'));
    try {
      const config = join(dir, 'deploy.json');
      const out = join(dir, 'proposal.json');
      writeFileSync(config, JSON.stringify(filled()));
      const args: Record<string, string> = { config, url, out };
      if (confirm) args['confirm-cluster'] = confirm;
      const err = await main(args).then(() => null, (e: Error) => e);
      return { err, wrote: existsSync(out) };
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  };

  test('a mainnet URL is refused before any write', async () => {
    const { err, wrote } = await run('https://api.mainnet-beta.solana.com', 'devnet');
    expect(err?.message).toContain('mainnet');
    expect(wrote).toBe(false);
  });

  test('a cluster whose genesis cannot be proven is refused before any write', async () => {
    const { err, wrote } = await run('http://127.0.0.1:1');
    expect(err?.message).toContain('genesis');
    expect(wrote).toBe(false);
  });
});

describe('one config change per proposal (audit #5 R5T-5)', () => {
  const { oneConfigChange } = require('../devnet/roles') as typeof import('../devnet/roles');
  const client = require('../../clients/js/src') as typeof import('../../clients/js/src');
  const P = client.MUTAV_PROGRAM_ADDRESS;
  const T = '11111111111111111111111111111111' as never;
  const propose = (old: string) => ({
    programAddress: P,
    data: client.getProposeConfigChangeInstructionDataEncoder().encode({ target: T, params: [{ __kind: 'RevokePauser', old: old as never }] }),
  });
  const guardians = { programAddress: P, data: client.getSetGuardiansInstructionDataEncoder().encode({ guardians: [T, T, T] }) };

  test('keeps the first propose_config_change and every other instruction', () => {
    const [a, b] = [propose(T), propose('Vote111111111111111111111111111111111111111')];
    expect(oneConfigChange([a, guardians, b], null)).toEqual([a, guardians]);
    expect(oneConfigChange([guardians], null)).toEqual([guardians]);
  });

  test('refuses while a protocol change is pending, naming its ready_at', () => {
    expect(() => oneConfigChange([propose(T)], { readyAt: 1_800_000_000n, expiresAt: 1_800_259_200n })).toThrow('already pending (ready_at 2027-01-15T08:00:00.000Z');
    // Nothing to propose: no refusal.
    expect(oneConfigChange([guardians], { readyAt: 1n, expiresAt: 2n })).toEqual([guardians]);
  });
});
