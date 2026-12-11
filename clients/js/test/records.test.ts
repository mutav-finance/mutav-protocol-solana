import { describe, expect, test } from 'bun:test';
import { address, getAddressDecoder } from '@solana/kit';
import { agencyKey, filingHash, foldEvent, foldHistory, stateHash } from '../src';
import { hex, unhex, vectors } from './vectors';

const { records } = vectors;
const pubkey = (fill: number) => getAddressDecoder().decode(new Uint8Array(32).fill(fill));
const iota = (n: number) => Uint8Array.from({ length: n }, (_, i) => i);

describe('record hashes match the program (hashing.rs)', () => {
  test('agencyKey', async () => {
    for (const v of records.agencyDigest) expect(hex(await agencyKey(unhex(v.agencyId)))).toBe(v.agencyDigest);
    expect(hex(await agencyKey(new Uint8Array(32).fill(7)))).toBe('9e2928ac3f691a35e8a2d9379f908544');
    // The PDA vectors' agency key is agencyKey(guaranteeId).
    expect(hex(await agencyKey(unhex(vectors.pdas.inputs.guaranteeId)))).toBe(vectors.pdas.inputs.agencyKey);
  });

  test('stateHash', async () => {
    for (const v of records.stateHash) {
      expect(hex(await stateHash(address(v.reserve), unhex(v.agencyDigest), v.agencySeq, unhex(v.record)))).toBe(v.hash);
    }
    expect(hex(await stateHash(pubkey(1), new Uint8Array(16).fill(2), 0x0102_0304, iota(184)))).toBe(
      '34ee245d0bc3ec93828dbddb1a48d14153a951d71c06f45a6e2939ff3ae2a46a',
    );
  });

  test('filingHash', async () => {
    for (const v of records.filingHash) {
      const h = await filingHash(
        address(v.reserve),
        unhex(v.agencyDigest),
        v.agencySeq,
        unhex(v.noticeRefHash),
        unhex(v.record),
      );
      expect(hex(h)).toBe(v.hash);
    }
    const golden = await filingHash(pubkey(1), new Uint8Array(16).fill(2), 0x0102_0304, new Uint8Array(32).fill(3), iota(152));
    expect(hex(golden)).toBe('ad3fe9416a439a0102261f1b3b181c81d2d41b220a9ee8710cdafdf9ba6ae50f');
  });

  test('foldHistory chain', async () => {
    for (const v of records.history) {
      expect(hex(await foldHistory(unhex(v.root), address(v.account), unhex(v.finalStateHash)))).toBe(v.next);
    }
    expect(hex(await foldHistory(new Uint8Array(32), pubkey(4), new Uint8Array(32).fill(5)))).toBe(
      'ce821c061fad5c0c449548c5127c416e182c504891e11cd609e00626aa9a7ed9',
    );
  });

  test('foldEvent chain (decision 14b)', async () => {
    let h: Uint8Array = new Uint8Array(32);
    for (const v of records.events) {
      expect(hex(h)).toBe(v.prev);
      h = await foldEvent(h, BigInt(v.eventSeq), unhex(v.data));
      expect(hex(h)).toBe(v.next);
    }
    expect(hex(await foldEvent(new Uint8Array(32).fill(1), 3n, new Uint8Array(10).fill(9)))).toBe(
      '1976685cb17ac0a1d7e23f61b21ae8e041b4ed0cdc6e1f8cab61eda6aebe97f0',
    );
  });

  test('wrong lengths and ranges throw', async () => {
    expect(agencyKey(new Uint8Array(16))).rejects.toThrow(RangeError);
    expect(stateHash(pubkey(1), new Uint8Array(16), 0, new Uint8Array(183))).rejects.toThrow(RangeError);
    expect(stateHash(pubkey(1), new Uint8Array(16), -1, iota(184))).rejects.toThrow(RangeError);
    expect(foldEvent(new Uint8Array(32), -1n, new Uint8Array())).rejects.toThrow(RangeError);
  });
});
