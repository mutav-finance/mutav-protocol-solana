// #151 follow-up: no silent default program id, no silent padding of 32-byte inputs.
import { describe, expect, test } from 'bun:test';
import { address, type Address } from '@solana/kit';
import * as client from '../src';
import {
  adjustmentPda,
  allowlistLeaf,
  allowlistNode,
  bookPda,
  decodeMutavEvents,
  eventAuthorityPda,
  expectBytes32,
  fetchClaimFilingsForGuarantee,
  fetchLiveDepositRequests,
  fetchLiveRedeemRequests,
  fetchReserve,
  filingPda,
  findDepositRequestPda,
  findProgramDataAddress,
  findRedeemRequestPda,
  findReserveAddresses,
  getDepositQueuePosition,
  getInitializeProtocolInstructionForProgramAsync,
  getRedeemQueuePosition,
  guaranteePda,
  listGuaranteesByBook,
  MUTAV_PROGRAM_ADDRESS,
  operatorKeyPda,
  pendingConfigPda,
  productPda,
  programOf,
  protocolPda,
  reservePda,
  unsolicitedReceiptPda,
  verifyAgencyBook,
  verifyAllowlistProof,
  externalSlotPda,
  withExternalSlot,
  withOperatorKeyMarkers,
  withPendingExternalSlot,
} from '../src';

const REQUIRED = /programAddress is required/;
const K = address('11111111111111111111111111111112');
const key16 = new Uint8Array(16).fill(7);
const h32 = new Uint8Array(32).fill(9);
// An RPC that must never be reached: the check fires first.
const rpc = new Proxy({}, { get: () => { throw new Error('rpc reached'); } }) as never;
const none = undefined as unknown as { programAddress: Address };

describe('programAddress is required (#151)', () => {
  test('programOf throws on a missing or empty option and returns the address otherwise', () => {
    expect(() => programOf(undefined)).toThrow(REQUIRED);
    expect(() => programOf({})).toThrow(REQUIRED);
    expect(() => programOf({ programAddress: '' as Address })).toThrow(REQUIRED);
    expect(programOf({ programAddress: K })).toBe(K);
  });

  const calls: [string, () => Promise<unknown>][] = [
    ['protocolPda', () => protocolPda(none)],
    ['reservePda', () => reservePda(0, none)],
    ['operatorKeyPda', () => operatorKeyPda(K, none)],
    ['withOperatorKeyMarkers (no keys)', () => withOperatorKeyMarkers({ programAddress: K }, [], none)],
    ['externalSlotPda', () => externalSlotPda(K, none)],
    ['withExternalSlot (no slot)', () => withExternalSlot({ programAddress: K }, { address: K, adapterCount: 0 }, none)],
    ['withPendingExternalSlot (no param)', () => withPendingExternalSlot({ programAddress: K }, K, [], none)],
    ['productPda', () => productPda(1, 1, none)],
    ['bookPda', () => bookPda(K, key16, none)],
    ['guaranteePda', () => guaranteePda(K, key16, 0, none)],
    ['filingPda', () => filingPda({ reserveConfig: K, agencyKey: key16, agencySeq: 0, noticeRefHash: h32 }, none)],
    ['adjustmentPda', () => adjustmentPda(K, none)],
    ['unsolicitedReceiptPda', () => unsolicitedReceiptPda(K, h32, none)],
    ['pendingConfigPda', () => pendingConfigPda(K, none)],
    ['eventAuthorityPda', () => eventAuthorityPda(none)],
    ['findReserveAddresses', () => findReserveAddresses(0, none)],
    ['findDepositRequestPda', () => findDepositRequestPda({ config: K, seq: 0n }, none)],
    ['findRedeemRequestPda', () => findRedeemRequestPda({ config: K, seq: 0n }, none)],
    ['findProgramDataAddress', () => findProgramDataAddress(none)],
    ['fetchReserve', () => fetchReserve(rpc, 0, none)],
    ['listGuaranteesByBook', () => listGuaranteesByBook(rpc, { reserveConfig: K, agencyKey: key16, from: 0, to: 1 }, none)],
    ['verifyAgencyBook', () => verifyAgencyBook(rpc, { reserveConfig: K, agencyKey: key16 }, none)],
    ['fetchClaimFilingsForGuarantee', () => fetchClaimFilingsForGuarantee(rpc, K, none)],
    ['fetchLiveDepositRequests', () => fetchLiveDepositRequests(rpc, [K], none)],
    ['fetchLiveRedeemRequests', () => fetchLiveRedeemRequests(rpc, [K], none)],
    ['getDepositQueuePosition', () => getDepositQueuePosition(rpc, K, 0n, none)],
    ['getRedeemQueuePosition', () => getRedeemQueuePosition(rpc, K, 0n, none)],
    // A failed transaction (no meta) still refuses: the check comes first.
    ['decodeMutavEvents', () => decodeMutavEvents({ meta: null } as never, none)],
    ['getInitializeProtocolInstructionForProgramAsync', () => getInitializeProtocolInstructionForProgramAsync({} as never, none)],
  ];
  for (const [name, call] of calls) {
    test(`${name} rejects without it`, async () => {
      await expect(call()).rejects.toThrow(REQUIRED);
    });
  }

  test('an explicit program id derives under that id, not the declared one', async () => {
    const other = address('GhPkq95cCZmGoSPEYw8tpk3BXo1czcm6gQFV6jrW9FfZ');
    expect(await protocolPda({ programAddress: other })).not.toBe(await protocolPda({ programAddress: MUTAV_PROGRAM_ADDRESS }));
  });

  test('the client has no hand-written fallback to MUTAV_PROGRAM_ADDRESS', async () => {
    const src = (await Promise.all(
      ['pdas', 'reads', 'events', 'initialize'].map((f) => Bun.file(new URL(`../src/${f}.ts`, import.meta.url)).text()),
    )).join('\n');
    expect(src).not.toMatch(/\?\?\s*MUTAV_PROGRAM_ADDRESS/);
    expect(Object.keys(client)).toContain('programOf');
  });
});

describe('32-byte inputs are checked before use (#151)', () => {
  const P = { programAddress: MUTAV_PROGRAM_ADDRESS };
  const bad = [new Uint8Array(0), new Uint8Array(31), new Uint8Array(33)];

  test('expectBytes32', () => {
    expect(expectBytes32(h32, 'x')).toBe(h32);
    for (const b of bad) expect(() => expectBytes32(b, 'refHash')).toThrow('refHash must be 32 bytes');
    expect(() => expectBytes32(undefined as never, 'refHash')).toThrow('refHash must be 32 bytes');
  });

  test('filingPda: noticeRefHash', async () => {
    for (const b of bad) {
      await expect(filingPda({ reserveConfig: K, agencyKey: key16, agencySeq: 0, noticeRefHash: b }, P)).rejects.toThrow(
        'noticeRefHash must be 32 bytes',
      );
    }
    // 31 bytes used to derive the same PDA as the hash with a 00 appended.
    expect(await filingPda({ reserveConfig: K, agencyKey: key16, agencySeq: 0, noticeRefHash: h32 }, P)).toBeString();
  });

  test('unsolicitedReceiptPda: refHash', async () => {
    for (const b of bad) await expect(unsolicitedReceiptPda(K, b, P)).rejects.toThrow('refHash must be 32 bytes');
    expect(await unsolicitedReceiptPda(K, h32, P)).toBeString();
  });

  test('allowlist: root and nodes', async () => {
    const leaf = await allowlistLeaf(K);
    for (const b of bad) {
      await expect(allowlistNode(leaf, b)).rejects.toThrow('node must be 32 bytes');
      await expect(verifyAllowlistProof(b, K, [])).rejects.toThrow('root must be 32 bytes');
      await expect(verifyAllowlistProof(leaf, K, [b])).rejects.toThrow('node must be 32 bytes');
    }
    expect(await verifyAllowlistProof(leaf, K, [])).toBe(true);
  });
});
