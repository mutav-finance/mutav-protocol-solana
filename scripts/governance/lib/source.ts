/**
 * The watcher's read-only view of the chain. Checks take a `WatchSource`, so
 * tests pass fixture data and no test touches the network. `kitSource` is the
 * live implementation over `@solana/kit`; every call is a read.
 */
import {
  address,
  createDefaultRpcTransport,
  createSolanaRpcFromTransport,
  getBase58Decoder,
  getBase64Encoder,
  isSolanaError,
  SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR,
  type Address,
  type ReadonlyUint8Array,
  type RpcTransport,
} from '@solana/kit';
import {
  AGENCY_BOOK_DISCRIMINATOR,
  decodeMutavEvents,
  type JsonTransactionResult,
  getAgencyBookDecoder,
  getAgencyBookSize,
  getPendingAdjustmentDecoder,
  getPendingAdjustmentSize,
  PENDING_ADJUSTMENT_DISCRIMINATOR,
  type AgencyBook,
  type PendingAdjustment,
} from '../../../clients/js/src';
import { accountInfo } from '../../devnet/lib/rpc';

export const SYSTEM_PROGRAM = address('11111111111111111111111111111111');

/**
 * System nonce account (solana-sdk `nonce/src/state.rs`, `versions.rs`), bincode:
 *
 *   0..4    Versions tag  u32  (0 Legacy, 1 Current)
 *   4..8    State tag     u32  (0 Uninitialized, 1 Initialized)
 *   8..40   authority     Pubkey
 *   40..72  durable_nonce Hash
 *   72..80  fee_calculator.lamports_per_signature u64
 *
 * `State::size()` is 80.
 */
export const NONCE_ACCOUNT_SIZE = 80;
export const NONCE_AUTHORITY_OFFSET = 8;

export type SignatureInfo = { signature: string; blockTime: number | null; err: unknown };

/** What the outflow check needs from one transaction. */
export type TxBalances = {
  /** Static account keys, then the writable and read-only addresses loaded from lookup tables. */
  accountKeys: string[];
  pre: { accountIndex: number; amount: string }[];
  post: { accountIndex: number; amount: string }[];
};

export interface WatchSource {
  account(a: Address): Promise<{ owner: Address; data: Uint8Array } | null>;
  /** Whether each address holds an account, in order. */
  exist(addrs: Address[]): Promise<boolean[]>;
  /** Each address's account data, or null, in order. */
  accounts(addrs: Address[]): Promise<(Uint8Array | null)[]>;
  /** System nonce accounts whose authority is `authority`. */
  nonceAccountsWithAuthority(authority: Address): Promise<Address[]>;
  /** Newest first, as `getSignaturesForAddress` returns them. */
  signatures(a: Address, o: { before?: string; limit: number }): Promise<SignatureInfo[]>;
  transaction(signature: string): Promise<TxBalances | null>;
  /**
   * The program's events in one transaction (`decodeMutavEvents`), by name with their decoded bodies.
   * TODO(indexer): the 7-day beneficiary-change scan reads these from the
   * reserve state's last 500 transactions and goes blind past them. Feed
   * `RefsAmended` from the platform event indexer before the reserve passes
   * about 500 state transactions a week (~2k leases with monthly fees).
   */
  mutavEvents(signature: string, programId: Address): Promise<{ name: string; event: Record<string, unknown> }[]>;
  /**
   * Every `PendingAdjustment` of the program: one `getProgramAccounts` read
   * filtered by discriminator and data size. Bounded: the accounts are
   * transient (closed at finalize, cancel or close, ≤ 30 days old).
   * TODO(indexer): at scale, read them from the platform event indexer
   * (`CoverAdjustmentProposed` minus finalized/cancelled), checked against
   * the chain (audit #4 S-1, issue #173).
   */
  pendingAdjustments(programId: Address): Promise<{ address: Address; data: PendingAdjustment }[]>;
  /**
   * Every `AgencyBook` of the program, filtered by discriminator and data
   * size. One per agency, never closed: bounded by the agency count.
   * TODO(indexer): at scale, read the books near their limit from the
   * platform event indexer (`GuaranteeState` book totals,
   * `AgencyExposureLimitSet`) and spot-check them against the chain.
   */
  agencyBooks(programId: Address): Promise<{ address: Address; data: AgencyBook }[]>;
}

type RawBalance = { accountIndex: number; uiTokenAmount: { amount: string } };
type RawTx = {
  transaction: { message: { accountKeys: string[] } };
  meta: {
    preTokenBalances?: RawBalance[] | null;
    postTokenBalances?: RawBalance[] | null;
    loadedAddresses?: { writable: string[]; readonly: string[] } | null;
  } | null;
} | null;

const balances = (xs: RawBalance[] | null | undefined) =>
  (xs ?? []).map((b) => ({ accountIndex: Number(b.accountIndex), amount: String(b.uiTokenAmount.amount) }));

/**
 * Retries HTTP 429 after each delay in turn; any other error, or a 429 past the
 * last delay, is thrown. The 7-day beneficiary scan can burst past a public
 * RPC's per-method cap, and one rate limit must not turn the run into an error.
 */
function retrying429(transport: RpcTransport, delaysMs: readonly number[]): RpcTransport {
  return (async (config: Parameters<RpcTransport>[0]) => {
    for (let i = 0; ; i++) {
      try {
        return await transport(config);
      } catch (e) {
        const limited = isSolanaError(e, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR) && e.context.statusCode === 429;
        if (!limited || i >= delaysMs.length) throw e;
        await new Promise((r) => setTimeout(r, delaysMs[i]));
      }
    }
  }) as RpcTransport;
}

export function kitSource(url: string, retryDelaysMs: readonly number[] = [1_000, 2_000, 4_000, 8_000, 16_000]): WatchSource {
  const rpc = createSolanaRpcFromTransport(retrying429(createDefaultRpcTransport({ url }), retryDelaysMs));
  /** Every program account of one type: `getProgramAccounts` by data size and discriminator. */
  async function byDiscriminator<T>(programId: Address, size: number, disc: ReadonlyUint8Array, decoder: { decode(b: Uint8Array): T }) {
    const rows = (await rpc
      .getProgramAccounts(programId, {
        encoding: 'base64',
        filters: [{ dataSize: BigInt(size) }, { memcmp: { offset: 0n, bytes: getBase58Decoder().decode(disc), encoding: 'base58' } }],
      } as never)
      .send()) as unknown as { pubkey: Address; account: { data: [string, string] } }[];
    return rows.map((r) => ({ address: r.pubkey, data: decoder.decode(getBase64Encoder().encode(r.account.data[0]) as Uint8Array) }));
  }
  return {
    account: (a) => accountInfo(rpc, a),
    async exist(addrs) {
      if (addrs.length === 0) return [];
      const r = await rpc.getMultipleAccounts(addrs, { encoding: 'base64', dataSlice: { offset: 0, length: 0 } }).send();
      return r.value.map((v) => v !== null);
    },
    async accounts(addrs) {
      const out: (Uint8Array | null)[] = [];
      // getMultipleAccounts takes at most 100 addresses per call.
      for (let i = 0; i < addrs.length; i += 100) {
        const r = await rpc.getMultipleAccounts(addrs.slice(i, i + 100), { encoding: 'base64' }).send();
        out.push(...r.value.map((v) => (v ? new Uint8Array(Buffer.from(v.data[0], 'base64')) : null)));
      }
      return out;
    },
    async nonceAccountsWithAuthority(authority) {
      const rows = (await rpc
        .getProgramAccounts(SYSTEM_PROGRAM, {
          encoding: 'base64',
          dataSlice: { offset: 0, length: 0 },
          filters: [
            { dataSize: BigInt(NONCE_ACCOUNT_SIZE) },
            { memcmp: { offset: BigInt(NONCE_AUTHORITY_OFFSET), bytes: authority, encoding: 'base58' } },
          ],
        } as never)
        .send()) as unknown as { pubkey: Address }[];
      return rows.map((r) => r.pubkey);
    },
    async signatures(a, o) {
      const r = await rpc.getSignaturesForAddress(a, { limit: o.limit, ...(o.before ? { before: o.before as never } : {}) }).send();
      return r.map((s) => ({ signature: String(s.signature), blockTime: s.blockTime === null ? null : Number(s.blockTime), err: s.err }));
    },
    async transaction(signature) {
      const tx = (await rpc
        .getTransaction(signature as never, { encoding: 'json', maxSupportedTransactionVersion: 0 } as never)
        .send()) as unknown as RawTx;
      if (!tx || !tx.meta) return null;
      const loaded = tx.meta.loadedAddresses;
      return {
        accountKeys: [...tx.transaction.message.accountKeys.map(String), ...(loaded?.writable ?? []), ...(loaded?.readonly ?? [])],
        pre: balances(tx.meta.preTokenBalances),
        post: balances(tx.meta.postTokenBalances),
      };
    },
    async mutavEvents(signature, programId) {
      const tx = (await rpc
        .getTransaction(signature as never, { encoding: 'json', maxSupportedTransactionVersion: 0 } as never)
        .send()) as unknown as JsonTransactionResult | null;
      // The scan only asks for listed, successful signatures: a null is a lagging or pruned RPC, never "no events".
      if (!tx) throw new Error(`transaction ${signature} not found (the RPC listed it but does not serve it)`);
      return decodeMutavEvents(tx, { programAddress: programId });
    },
    pendingAdjustments: (programId) => byDiscriminator(programId, getPendingAdjustmentSize(), PENDING_ADJUSTMENT_DISCRIMINATOR, getPendingAdjustmentDecoder()),
    agencyBooks: (programId) => byDiscriminator(programId, getAgencyBookSize(), AGENCY_BOOK_DISCRIMINATOR, getAgencyBookDecoder()),
  };
}
