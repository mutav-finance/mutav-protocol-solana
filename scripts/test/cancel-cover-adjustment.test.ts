import { describe, expect, test } from 'bun:test';
import { AccountRole, type Address } from '@solana/kit';
import { findGuaranteePda, findReserveAddresses, getCancelCoverAdjustmentInstructionDataDecoder, type Guarantee, type VaultConfig } from '../../clients/js/src';
import { DEFAULT_PUBKEY } from '../devnet/lib/squads';
import { cancelRefusals, composeCancel, parseId } from '../release/cancel-cover-adjustment';
import { A, B, C } from './fixtures';

const PROGRAM = 'GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV' as Address;
const MINT = 'BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4' as Address;
const config = { operator: A, pauser: B, guardians: [C, DEFAULT_PUBKEY, DEFAULT_PUBKEY] } as unknown as VaultConfig;
const pending = { pendingAt: 1_800_000_000n } as Guarantee;

describe('cancel-cover-adjustment', () => {
  test('parses a 32-byte hex id only', () => {
    expect(parseId('ab'.repeat(32))).toEqual(new Uint8Array(32).fill(0xab));
    expect(() => parseId('ab')).toThrow('64 hex');
  });

  test('the operator, the pauser and a guardian may cancel; nobody else, and only a pending one', () => {
    for (const s of [A, B, C]) expect(cancelRefusals({ config, guarantee: pending, signer: s })).toEqual([]);
    expect(cancelRefusals({ config, guarantee: pending, signer: DEFAULT_PUBKEY })[0]).toContain('not the operator, the pauser or a guardian');
    expect(cancelRefusals({ config, guarantee: { pendingAt: 0n } as Guarantee, signer: B })).toEqual(['no cover adjustment is pending on this guarantee']);
    expect(cancelRefusals({ config, guarantee: null, signer: B })).toEqual(['no guarantee account with this id']);
  });

  test('composes cancel_cover_adjustment(id) signed by the signer, on the guarantee PDA', async () => {
    const id = parseId('01'.repeat(32));
    const ix = await composeCancel({ programId: PROGRAM, reserveMint: MINT, id, signer: B });
    const a = await findReserveAddresses(MINT, { programAddress: PROGRAM });
    const [g] = await findGuaranteePda({ config: a.config, id }, { programAddress: PROGRAM });
    expect(ix.programAddress).toBe(PROGRAM);
    expect(ix.accounts!.map((m) => [m.address, m.role])).toEqual([
      [B, AccountRole.READONLY_SIGNER],
      [a.config, AccountRole.READONLY],
      [g, AccountRole.WRITABLE],
      [a.eventAuthority, AccountRole.READONLY],
      [PROGRAM, AccountRole.READONLY],
    ]);
    expect(getCancelCoverAdjustmentInstructionDataDecoder().decode(ix.data!).id).toEqual(id);
  });
});
