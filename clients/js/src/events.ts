/**
 * Event reading for indexers (ADR 0036 decision 14). The program emits each
 * event as a self-CPI (`emit_cpi!`): an inner instruction to MUTAV whose
 * data is the event tag ‖ event discriminator ‖ body and whose first account
 * is the `__event_authority` PDA, which only the program can sign for.
 */
import { getBase58Encoder, type Address, type ReadonlyUint8Array } from '@solana/kit';
import * as generatedEvents from './generated/events';
import { identifyMutavEvent, MUTAV_PROGRAM_ADDRESS, MutavEvent } from './generated/programs/mutav';
import { eventAuthorityPda } from './pdas';

/** Anchor's `EVENT_IX_TAG` (`0x1d9acb512ea545e4`) little-endian. */
export const EVENT_IX_TAG: ReadonlyUint8Array = new Uint8Array([0xe4, 0x45, 0xa5, 0x2e, 0x51, 0xcb, 0x9a, 0x1d]);

/**
 * The parts of a `getTransaction` (or Helius `getTransactionsForAddress`)
 * result this reads: `encoding: 'json'`, `maxSupportedTransactionVersion: 1`.
 */
export type JsonTransactionResult = {
  meta: {
    err: unknown;
    loadedAddresses?: { writable: readonly string[]; readonly: readonly string[] } | null;
    innerInstructions?:
      | readonly {
          index: number;
          instructions: readonly { programIdIndex: number; accounts: readonly number[]; data: string }[];
        }[]
      | null;
  } | null;
  transaction: { signatures: readonly string[]; message: { accountKeys: readonly string[] } };
};

export type DecodedMutavEvent = {
  signature: string;
  /** Index of the top-level instruction the event was emitted under. */
  outerIndex: number;
  /** Index among that instruction's inner instructions. */
  innerIndex: number;
  kind: MutavEvent;
  /** `MutavEvent[kind]`, e.g. `"GuaranteeState"`. */
  name: string;
  /** The self-CPI instruction data (tag ‖ discriminator ‖ body): the input of `foldEvent`. */
  data: Uint8Array;
  /** The decoded body, as the generated `get<Name>EventDecoder` returns it. */
  event: Record<string, unknown>;
};

const b58 = getBase58Encoder();

function startsWith(data: Uint8Array, prefix: ReadonlyUint8Array): boolean {
  return data.length >= prefix.length && prefix.every((x, i) => data[i] === x);
}

/**
 * The MUTAV events of one transaction, in emission order. Returns none for a
 * failed transaction (its events were rolled back). Accepts only inner
 * instructions whose program is MUTAV, whose data starts with the event tag
 * and whose first account is the event authority PDA; the parent may be any
 * instruction (a Squads execute, say). Keys resolve through
 * `meta.loadedAddresses`, so a program id or authority loaded from a lookup
 * table counts. An event this client cannot identify throws: skipping it
 * would leave a gap in `event_seq`. Strict by default (indexers,
 * governance). A display reader passes `onUndecoded` instead: that event is
 * reported and skipped, and the others of the transaction still decode
 * (audit #5 A-R3-4). A known event whose body grew in a newer program decodes
 * without its new trailing fields (the codecs ignore trailing bytes).
 */
export async function decodeMutavEvents(
  tx: JsonTransactionResult,
  o: { programAddress?: Address; onUndecoded?: (u: { signature: string; outerIndex: number; innerIndex: number; data: Uint8Array; error: unknown }) => void } = {},
): Promise<DecodedMutavEvent[]> {
  const meta = tx.meta;
  if (!meta || meta.err != null) return [];
  const program = o.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  const authority = await eventAuthorityPda({ programAddress: program });
  const keys = [
    ...tx.transaction.message.accountKeys,
    ...(meta.loadedAddresses?.writable ?? []),
    ...(meta.loadedAddresses?.readonly ?? []),
  ];
  const signature = tx.transaction.signatures[0]!;
  const out: DecodedMutavEvent[] = [];
  const groups = [...(meta.innerInstructions ?? [])].sort((a, b) => a.index - b.index);
  for (const group of groups) {
    group.instructions.forEach((ix, innerIndex) => {
      if (keys[ix.programIdIndex] !== program) return;
      if (ix.accounts.length === 0 || keys[ix.accounts[0]!] !== authority) return;
      const data = b58.encode(ix.data) as Uint8Array;
      if (!startsWith(data, EVENT_IX_TAG)) return;
      const body = data.subarray(EVENT_IX_TAG.length);
      let decoded: DecodedMutavEvent;
      try {
        const kind = identifyMutavEvent(body);
        const name = MutavEvent[kind];
        const decoder = (generatedEvents as Record<string, unknown>)[`get${name}EventDecoder`] as () => {
          decode(b: Uint8Array): Record<string, unknown>;
        };
        decoded = { signature, outerIndex: group.index, innerIndex, kind, name, data, event: decoder().decode(body) };
      } catch (error) {
        if (!o.onUndecoded) throw error;
        o.onUndecoded({ signature, outerIndex: group.index, innerIndex, data, error });
        return;
      }
      out.push(decoded);
    });
  }
  return out;
}
