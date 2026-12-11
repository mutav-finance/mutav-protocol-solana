import { describe, expect, test } from 'bun:test';
import { AccountRole, type Address } from '@solana/kit';
import {
  adjustmentPda,
  bookPda,
  findReserveAddresses,
  getCancelCoverAdjustmentInstructionDataDecoder,
  guaranteePda,
  type Guarantee,
  type PendingAdjustment,
  type ProtocolConfig,
  type ReserveConfig,
} from '../../clients/js/src';
import { DEFAULT_PUBKEY } from '../devnet/lib/squads';
import { cancelRefusals, composeCancel, parseAgencyKey } from '../release/cancel-cover-adjustment';
import { A, B, C, testAddress } from './fixtures';

const PROGRAM = 'GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV' as Address;
const protocol = { pauser: B, guardians: [C, DEFAULT_PUBKEY, DEFAULT_PUBKEY] } as unknown as ProtocolConfig;
const reserve = { operator: A } as unknown as ReserveConfig;
const g = {} as Guarantee;
const pending = { pendingAt: 1_800_000_000 } as unknown as PendingAdjustment;

describe('cancel-cover-adjustment', () => {
  test('parses a 16-byte hex agency key only', () => {
    expect(parseAgencyKey('ab'.repeat(16))).toEqual(new Uint8Array(16).fill(0xab));
    expect(() => parseAgencyKey('ab'.repeat(32))).toThrow('32 hex');
  });

  test('the operator, the pauser and a guardian may cancel; nobody else, and only a pending one', () => {
    for (const s of [A, B, C]) expect(cancelRefusals({ protocol, reserve, guarantee: g, pending, signer: s })).toEqual([]);
    expect(cancelRefusals({ protocol, reserve, guarantee: g, pending, signer: DEFAULT_PUBKEY })[0]).toContain('not the operator, the pauser or a guardian');
    expect(cancelRefusals({ protocol, reserve, guarantee: g, pending: null, signer: B })).toEqual(['no cover adjustment is pending on this guarantee']);
    expect(cancelRefusals({ protocol, reserve, guarantee: null, pending: null, signer: B })).toEqual(['no guarantee account at this address']);
  });

  test('composes cancel_cover_adjustment(agency_key, agency_seq) on the book, guarantee and PendingAdjustment PDAs; rent back to the payer', async () => {
    const agencyKey = parseAgencyKey('01'.repeat(16));
    const payer = testAddress(90);
    const ix = await composeCancel({ programId: PROGRAM, reserveIndex: 0, agencyKey, agencySeq: 7, payer, signer: B });
    const o = { programAddress: PROGRAM };
    const a = await findReserveAddresses(0, o);
    const guarantee = await guaranteePda(a.config, agencyKey, 7, o);
    expect(ix.programAddress).toBe(PROGRAM);
    expect(ix.accounts!.map((m) => m.address)).toEqual([
      B,
      a.protocol,
      a.config,
      a.state,
      await bookPda(a.config, agencyKey, o),
      guarantee,
      await adjustmentPda(guarantee, o),
      payer,
      a.eventAuthority,
      PROGRAM,
    ]);
    expect(ix.accounts![0]!.role).toBe(AccountRole.READONLY_SIGNER);
    const d = getCancelCoverAdjustmentInstructionDataDecoder().decode(ix.data!);
    expect(d.agencyKey).toEqual(agencyKey);
    expect(d.agencySeq).toBe(7);
  });
});
