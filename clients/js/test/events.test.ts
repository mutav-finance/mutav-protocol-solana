import { describe, expect, test } from 'bun:test';
import { getAddressDecoder, getBase58Decoder, type Address } from '@solana/kit';
import {
  decodeMutavEvents,
  eventAuthorityPda,
  EVENT_IX_TAG,
  getPausedEventEncoder,
  getUnpausedEventEncoder,
  MUTAV_PROGRAM_ADDRESS,
  MutavEvent,
  protocolPda,
  type JsonTransactionResult,
} from '../src';

const b58 = getBase58Decoder();
const key = (fill: number) => getAddressDecoder().decode(new Uint8Array(32).fill(fill));
const SQUADS = key(9);
const OTHER = key(8);
const PAYER = key(1);

const eventData = (body: ArrayLike<number>) => Uint8Array.from([...EVENT_IX_TAG, ...Array.from(body)]);

async function fixtures() {
  const authority = await eventAuthorityPda({ programAddress: MUTAV_PROGRAM_ADDRESS });
  const protocol = await protocolPda({ programAddress: MUTAV_PROGRAM_ADDRESS });
  const paused = eventData(getPausedEventEncoder().encode({ protocol, configSeq: 7n, ts: 100n, by: PAYER }));
  const unpaused = eventData(getUnpausedEventEncoder().encode({ protocol, configSeq: 8n, ts: 101n, by: PAYER }));
  return { authority, paused, unpaused };
}

/**
 * A transaction in `json` encoding. `keys` are the static account keys;
 * `loaded` the lookup-table keys; `inner` per outer index, with key indices.
 */
function tx(
  keys: Address[],
  inner: { index: number; instructions: { programIdIndex: number; accounts: number[]; data: Uint8Array }[] }[],
  o: { err?: unknown; loaded?: { writable: Address[]; readonly: Address[] } } = {},
): JsonTransactionResult {
  return {
    meta: {
      err: o.err ?? null,
      loadedAddresses: o.loaded ?? { writable: [], readonly: [] },
      innerInstructions: inner.map((g) => ({
        index: g.index,
        instructions: g.instructions.map((i) => ({ ...i, data: b58.decode(i.data) })),
      })),
    },
    transaction: { signatures: ['sig1'], message: { accountKeys: keys } },
  };
}

describe('decodeMutavEvents', () => {
  test('decodes an event under a Squads execute (no MUTAV top-level parent)', async () => {
    const { authority, paused } = await fixtures();
    // 0 payer, 1 Squads, 2 MUTAV, 3 authority; Squads (outer 0) CPIs MUTAV, which emits.
    const keys = [PAYER, SQUADS, MUTAV_PROGRAM_ADDRESS, authority];
    const t = tx(keys, [
      {
        index: 0,
        instructions: [
          { programIdIndex: 2, accounts: [0], data: new Uint8Array([1, 2, 3]) }, // the MUTAV ix itself
          { programIdIndex: 2, accounts: [3], data: paused },
        ],
      },
    ]);
    const evs = await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(evs.length).toBe(1);
    const e = evs[0]!;
    expect([e.signature, e.outerIndex, e.innerIndex, e.name, e.kind]).toEqual(['sig1', 0, 1, 'Paused', MutavEvent.Paused]);
    expect(e.event).toMatchObject({ configSeq: 7n, ts: 100n, by: PAYER });
    expect(e.data).toEqual(paused);
  });

  test('a failed transaction has no events', async () => {
    const { authority, paused } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority];
    const inner = [{ index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: paused }] }];
    expect(await decodeMutavEvents(tx(keys, inner, { err: { InstructionError: [0, 'Custom'] } }), { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
    expect(await decodeMutavEvents({ ...tx(keys, inner), meta: null }, { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
  });

  test('another program emitting the same bytes is ignored', async () => {
    const { authority, paused } = await fixtures();
    const keys = [PAYER, OTHER, authority];
    const t = tx(keys, [{ index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: paused }] }]);
    expect(await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
  });

  test('a MUTAV inner instruction without the event authority first is ignored', async () => {
    const { authority, paused } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority, OTHER];
    const t = tx(keys, [
      {
        index: 0,
        instructions: [
          { programIdIndex: 1, accounts: [3], data: paused },
          { programIdIndex: 1, accounts: [], data: paused },
          { programIdIndex: 1, accounts: [3, 2], data: paused },
        ],
      },
    ]);
    expect(await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
  });

  test('inner data without the event tag is ignored', async () => {
    const { authority, paused } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority];
    const t = tx(keys, [{ index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: paused.slice(8) }] }]);
    expect(await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
  });

  test('two MUTAV instructions in one transaction get distinct keys, in order', async () => {
    const { authority, paused, unpaused } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority];
    // Unordered groups on purpose: output follows the outer index.
    const t = tx(keys, [
      { index: 2, instructions: [{ programIdIndex: 1, accounts: [2], data: unpaused }] },
      { index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: paused }] },
    ]);
    const evs = await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(evs.map((e) => [e.outerIndex, e.innerIndex, e.name])).toEqual([
      [0, 0, 'Paused'],
      [2, 0, 'Unpaused'],
    ]);
  });

  test('program id and authority loaded from a lookup table resolve', async () => {
    const { authority, paused } = await fixtures();
    // Static: 0 payer, 1 Squads; loaded writable: 2 OTHER; loaded readonly: 3 MUTAV, 4 authority.
    const t = tx(
      [PAYER, SQUADS],
      [{ index: 0, instructions: [{ programIdIndex: 3, accounts: [4], data: paused }] }],
      { loaded: { writable: [OTHER], readonly: [MUTAV_PROGRAM_ADDRESS, authority] } },
    );
    const evs = await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(evs.map((e) => e.name)).toEqual(['Paused']);
  });

  test('an unknown event from MUTAV throws instead of leaving a gap', async () => {
    const { authority } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority];
    const t = tx(keys, [
      { index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: eventData(new Uint8Array(16)) }] },
    ]);
    expect(decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow();
  });

  test('with onUndecoded, an unknown event is reported and skipped; its neighbours still decode (audit #5 A-R3-4)', async () => {
    const { authority, paused, unpaused } = await fixtures();
    const keys = [PAYER, MUTAV_PROGRAM_ADDRESS, authority];
    const unknown = eventData(new Uint8Array(16));
    const t = tx(keys, [{ index: 0, instructions: [{ programIdIndex: 1, accounts: [2], data: paused }, { programIdIndex: 1, accounts: [2], data: unknown }, { programIdIndex: 1, accounts: [2], data: unpaused }] }]);
    const seen: [number, number][] = [];
    const evs = await decodeMutavEvents(t, { programAddress: MUTAV_PROGRAM_ADDRESS, onUndecoded: (u) => seen.push([u.outerIndex, u.innerIndex]) });
    expect(evs.map((e) => e.name)).toEqual(['Paused', 'Unpaused']);
    expect(seen).toEqual([[0, 1]]);
  });
});
