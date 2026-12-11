/**
 * Record hashes of the layout pass, mirroring the program's `hashing.rs`
 * (ADR 0036 decisions 2, 9, 14b and §6). Golden vectors from the program
 * crate are checked in `test/records.test.ts`. Hashing only; no keys.
 */
import { getAddressEncoder, getU32Encoder, getU64Encoder, type Address, type ReadonlyUint8Array } from '@solana/kit';
import { U64_MAX } from './math';
import { sha256 } from './sha256';

const utf8 = (s: string) => new TextEncoder().encode(s);
const AGENCY_KEY_TAG = utf8('mutav:agency_key:v1');
const GUARANTEE_HASH_TAG = utf8('mutav:guarantee:v1');
const FILING_HASH_TAG = utf8('mutav:filing:v1');
const CLOSED_HISTORY_TAG = utf8('mutav:closed-history:v1');
const EVENTS_HASH_TAG = utf8('mutav:events:v1');

/** A `Guarantee`'s data after the discriminator: `data[8..192]`. */
export const GUARANTEE_RECORD_LEN = 184;
/** A `ClaimFiling`'s data after the discriminator: `data[8..160]`. */
export const FILING_RECORD_LEN = 152;

const addr = getAddressEncoder();
const u32 = (n: number) => {
  if (!Number.isInteger(n) || n < 0 || n > 0xffff_ffff) throw new RangeError('agencySeq must be a u32');
  return getU32Encoder().encode(n);
};

function len(b: ReadonlyUint8Array, n: number, what: string): ReadonlyUint8Array {
  if (b.length !== n) throw new RangeError(`${what} must be ${n} bytes`);
  return b;
}

/**
 * `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]` (ADR 0036 decision 2):
 * the 16-byte key that seeds an agency's book and guarantees. Off-chain
 * only; the program takes it as an argument.
 */
export async function agencyKey(agencyId: ReadonlyUint8Array): Promise<Uint8Array> {
  return (await sha256(AGENCY_KEY_TAG, len(agencyId, 32, 'agencyId'))).slice(0, 16);
}

/**
 * `sha256("mutav:guarantee:v1" ‖ reserve_config ‖ agency_key ‖ agency_seq LE
 * ‖ record)`, `record` the account data after the discriminator. Carried by
 * `GuaranteeState` and `GuaranteeFinalized`.
 */
export const stateHash = (
  reserveConfig: Address,
  agencyKey: ReadonlyUint8Array,
  agencySeq: number,
  record: ReadonlyUint8Array,
) =>
  Promise.resolve().then(() =>
    sha256(
      GUARANTEE_HASH_TAG,
      addr.encode(reserveConfig),
      len(agencyKey, 16, 'agencyKey'),
      u32(agencySeq),
      len(record, GUARANTEE_RECORD_LEN, 'record'),
    ),
  );

/** `sha256("mutav:filing:v1" ‖ reserve_config ‖ agency_key ‖ agency_seq LE ‖ notice_ref_hash ‖ record)`. */
export const filingHash = (
  reserveConfig: Address,
  agencyKey: ReadonlyUint8Array,
  agencySeq: number,
  noticeRefHash: ReadonlyUint8Array,
  record: ReadonlyUint8Array,
) =>
  Promise.resolve().then(() =>
    sha256(
      FILING_HASH_TAG,
      addr.encode(reserveConfig),
      len(agencyKey, 16, 'agencyKey'),
      u32(agencySeq),
      len(noticeRefHash, 32, 'noticeRefHash'),
      len(record, FILING_RECORD_LEN, 'record'),
    ),
  );

/** The next closed-history root: `sha256("mutav:closed-history:v1" ‖ root ‖ account ‖ final_state_hash)`. */
export const foldHistory = (root: ReadonlyUint8Array, account: Address, finalStateHash: ReadonlyUint8Array) =>
  Promise.resolve().then(() =>
    sha256(CLOSED_HISTORY_TAG, len(root, 32, 'root'), addr.encode(account), len(finalStateHash, 32, 'finalStateHash')),
  );

/**
 * The next running event hash (decision 14b):
 * `sha256("mutav:events:v1" ‖ prev ‖ event_seq LE ‖ sha256(data))`, `data`
 * the event's self-CPI instruction data (tag ‖ discriminator ‖ body), as
 * `decodeMutavEvents` returns it. Fold every event of a reserve from the zero
 * hash and compare with `VaultState.eventHash` at the same `eventSeq`.
 */
export async function foldEvent(prev: ReadonlyUint8Array, eventSeq: bigint, data: ReadonlyUint8Array): Promise<Uint8Array> {
  if (eventSeq < 0n || eventSeq > U64_MAX) throw new RangeError('eventSeq must be a u64');
  return sha256(EVENTS_HASH_TAG, len(prev, 32, 'prev'), getU64Encoder().encode(eventSeq), await sha256(data));
}

