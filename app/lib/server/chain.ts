/**
 * On-chain reads for the route handlers, through the protocol client's
 * decoders and PDA helpers. Read-only: nothing here signs or sends.
 */
import {
  getAddressEncoder,
  assertAccountExists,
  createDefaultRpcTransport,
  createSolanaRpc,
  createSolanaRpcFromTransport,
  fetchEncodedAccounts,
  getBase58Decoder,
  getBase64Encoder,
  type Address,
  type ReadonlyUint8Array,
} from "@solana/kit";
import {
  AGENCY_BOOK_DISCRIMINATOR,
  INCOME_RECEIPT_DISCRIMINATOR,
  fetchIncomeInbox,
  getAgencyBookDecoder,
  getPendingConfigChangeDecoder,
  externalSlotPda,
  pendingConfigPda,
  getIncomeReceiptDecoder,
  fetchLiveDepositRequests,
  fetchLiveRedeemRequests,
  bookPda,
  decodeExternalSlot,
  decodeProduct,
  decodeProtocolConfig,
  decodeReserveConfig,
  decodeVaultState,
  decodeMutavEvents,
  fetchClaimFilingsForGuarantee,
  findDepositRequestPda,
  findProgramDataAddress,
  findRedeemRequestPda,
  findReserveAddresses,
  listGuaranteesByBook,
  productPda,
  coverageFromAccounts,
  type ClaimPaidEvent,
  type DepositsFulfilledEvent,
  type FeesContributedEvent,
  type GuaranteeRegisteredEvent,
  type IncomeReceipt,
  type IncomeSweptEvent,
  type JsonTransactionResult,
  type RedeemsFulfilledEvent,
  untrackedSurplus,
} from "@mutav-finance/mutav-protocol-solana";
import { getAddressDecoder, type MaybeEncodedAccount } from "@solana/kit";
import { bookProblems, reconcileListing, type CapitalEvent, type ClaimPayment, type GuaranteeRow, type Ledger, type LedgerAccounts, type LedgerHistory, type PaymentsFacts, type ProgramFacts, type ReserveView, type Row, type TokenFacts } from "../view";
import { bytesToHex, fromHex } from "../serde";
import { assertGenesis } from "../cluster";
import { serverEnv, type ServerEnv } from "./env";
import { cachedPageRead, cachedRead, failedAt, HEAVY_TTL_MS } from "./read-cache";
import { isUpstreamError, retryingTransport, schedulerFor } from "./rpc-retry";

export class NotConfiguredError extends Error {
  override name = "NotConfiguredError";
}

/** One RPC client per URL per instance; every call retries on HTTP 429 (rpc-retry.ts). */
let cached: { url: string; rpc: ReturnType<typeof createSolanaRpc> } | null = null;
export function rpcFor(env: ServerEnv) {
  if (!cached || cached.url !== env.rpcUrl) {
    const transport = retryingTransport(createDefaultRpcTransport({ url: env.rpcUrl }), { scheduler: schedulerFor(env.rpcUrl) });
    cached = { url: env.rpcUrl, rpc: createSolanaRpcFromTransport(transport) as ReturnType<typeof createSolanaRpc> };
  }
  return cached.rpc;
}

/** One genesis check per RPC URL per server instance (A4); a failed check is retried on the next request. */
const genesisChecked = new Map<string, Promise<void>>();

export function assertClusterGenesis(env: ServerEnv, read = async () => String(await rpcFor(env).getGenesisHash().send())): Promise<void> {
  let p = genesisChecked.get(env.rpcUrl);
  if (!p) {
    p = read().then((hash) => assertGenesis(hash, env.cluster, env.rpcUrl));
    p.catch(() => genesisChecked.delete(env.rpcUrl));
    genesisChecked.set(env.rpcUrl, p);
  }
  return p;
}

/** The server env, after the RPC's genesis hash matched the cluster. Every route starts here. */
export async function guardedEnv(): Promise<ServerEnv> {
  const env = serverEnv();
  await assertClusterGenesis(env);
  return env;
}

/** Reads see a transaction as soon as it confirms (the RPC default is finalized, ~13 s behind). */
export const READ = { commitment: "confirmed" as const };

const b58 = getBase58Decoder();
const b64 = getBase64Encoder();

const CLOCK_SYSVAR = "SysvarC1ock11111111111111111111111111111111" as Address;

/**
 * Cluster time from the Clock sysvar (what the program's `Clock::get()` sees):
 * slot u64 at [0..8), unix_timestamp i64 at [32..40). Read in the reserve's
 * account batch, so it costs no extra RPC call; the wall clock if absent.
 */
export function clockFacts(a: MaybeEncodedAccount): { slot: bigint; now: bigint } {
  if (!a.exists || (a.data as Uint8Array).length < 40) return { slot: 0n, now: BigInt(Math.floor(Date.now() / 1000)) };
  const d = a.data as Uint8Array;
  const dv = new DataView(d.buffer, d.byteOffset, d.byteLength);
  return { slot: dv.getBigUint64(0, true), now: dv.getBigInt64(32, true) };
}

/**
 * The reserve snapshot for the READ routes, shared by all of them through the
 * read cache (one read per TTL per instance, concurrent callers coalesced).
 * Never stale: a composed read fails rather than build on an old snapshot,
 * and the route then answers with its own last good value. Transaction
 * routes call `readReserve` directly, never this.
 */
export async function readReserveShared(env: ServerEnv, opts: { fresh?: boolean } = {}): Promise<ReserveView> {
  return (await cachedRead("reserve", () => readReserve(env), { ...opts, allowStale: false })).value;
}

/**
 * A bounded map that evicts the least recently used key (audit #4 A-4: the
 * old caches were cleared whole when full, so a large history re-read
 * everything on each request).
 */
export class Lru<K, V> {
  private m = new Map<K, V>();
  constructor(private readonly max: number) {}
  get(k: K): V | undefined {
    const v = this.m.get(k);
    if (v !== undefined) {
      this.m.delete(k);
      this.m.set(k, v);
    }
    return v;
  }
  set(k: K, v: V) {
    this.m.delete(k);
    this.m.set(k, v);
    while (this.m.size > this.max) this.m.delete(this.m.keys().next().value!);
  }
  has(k: K) {
    return this.m.has(k);
  }
  get size() {
    return this.m.size;
  }
}

/** Block time per slot (immutable once confirmed), LRU-bounded. */
const blockTimes = new Lru<bigint, bigint>(4096);

/** Concurrent RPC calls per fan-out (per-receipt block times, per-signature transactions). */
const FANOUT = 8;

/** `Promise.all(xs.map(fn))` with at most `limit` calls in flight; order kept. */
export async function mapLimit<A, B>(xs: readonly A[], fn: (x: A) => Promise<B>, limit = FANOUT): Promise<B[]> {
  const out = new Array<B>(xs.length);
  let next = 0;
  const worker = async () => {
    while (next < xs.length) {
      const i = next++;
      out[i] = await fn(xs[i]!);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, xs.length) }, worker));
  return out;
}

/**
 * The head of a `ProgramData` account (upgradeable loader): [0..4) variant 3,
 * [4..12) last deploy slot, [12] upgrade-authority option, [13..45) the
 * authority. Undefined when the account is missing, is not a ProgramData, or
 * its option tag is neither 0 (no authority) nor 1.
 */
export function programFacts(programData: string, d: Uint8Array | null): ProgramFacts | undefined {
  if (!d || d.length < 45 || new DataView(d.buffer, d.byteOffset, d.byteLength).getUint32(0, true) !== 3) return undefined;
  if (d[12] === 0) return { programData, upgradeAuthority: null };
  return d[12] === 1 ? { programData, upgradeAuthority: getAddressDecoder().decode(d.subarray(13, 45)) } : undefined;
}

/** It changes only at an upgrade or a hand-over of the authority: read once a minute, not on every poll. */
const PROGRAM_TTL_MS = 60_000;

/** After a failed read, answer "not read" this long before asking the RPC again: it is likely rate limiting. */
const PROGRAM_RETRY_MS = 5_000;

/**
 * The program facts, read at most once a minute. Never a last-good value
 * (the caller drops the stale flag): when the read fails the answer is
 * undefined, shown as "unknown / not read", so a key from before a hand-over
 * is never shown as the current one. A failure is remembered for
 * PROGRAM_RETRY_MS (still undefined), so a busy RPC is not asked on every read.
 */
export const cachedProgramFacts = (key: string, read: () => Promise<ProgramFacts | undefined>, now: () => number = Date.now): Promise<ProgramFacts | undefined> => {
  if (now() - (failedAt.get(`program:${key}`) ?? -Infinity) < PROGRAM_RETRY_MS) return Promise.resolve(undefined);
  return cachedRead(`program:${key}`, read, { ttlMs: PROGRAM_TTL_MS, allowStale: false, now }).then(
    (c) => c.value,
    () => {
      failedAt.set(`program:${key}`, now());
      return undefined;
    },
  );
};

/** Who can upgrade the program. Reads 45 bytes in its own call: the account holds the whole executable. */
async function readProgramFacts(env: ServerEnv): Promise<ProgramFacts | undefined> {
  const programData = await findProgramDataAddress({ programAddress: env.programId });
  const { value } = await rpcFor(env).getAccountInfo(programData, { ...READ, encoding: "base64", dataSlice: { offset: 0, length: 45 } }).send();
  return programFacts(programData, value ? (b64.encode(value.data[0]) as Uint8Array) : null);
}

/** Product versions probed per product id the reserve accepts (read in ACCOUNT_BATCH batches). */
const MAX_PRODUCT_VERSIONS = 4;

export async function readReserve(env = serverEnv()): Promise<ReserveView> {
  const rpc = rpcFor(env);
  const o = { programAddress: env.programId };
  // Reserve `reserveIndex` of the cluster config (pilot: 0), by index (ADR 0033).
  const addresses = await findReserveAddresses(env.reserveIndex, o);
  if (env.configAddress && addresses.config !== env.configAddress) {
    throw new Error(`CONFIG_ADDRESS ${env.configAddress} is not the ReserveConfig PDA of reserve ${env.reserveIndex} under ${env.programId} (${addresses.config})`);
  }
  // One getMultipleAccounts for the configs, the state and the clock.
  const [cfgAcc, protoAcc, stateAcc, clockAcc] = await fetchEncodedAccounts(rpc, [addresses.config, addresses.protocol, addresses.state, CLOCK_SYSVAR], READ);
  if (!cfgAcc!.exists || !protoAcc!.exists) throw new NotConfiguredError(`reserve ${env.reserveIndex} is not initialised under ${env.programId}`);
  assertAccountExists(stateAcc!);
  const config = decodeReserveConfig(cfgAcc!).data;
  const protocol = decodeProtocolConfig(protoAcc!).data;
  const state = decodeVaultState(stateAcc!).data;
  const productIds = Array.from({ length: 64 }, (_, i) => i + 1).filter((id) => (config.productMask >> BigInt(id - 1)) & 1n);
  const productAddrs = await Promise.all(
    productIds.flatMap((id) => Array.from({ length: MAX_PRODUCT_VERSIONS }, (_, v) => productPda(id, v + 1, o))),
  );
  // ADR 0038 d7: the pending config change of the protocol and of this reserve, if any.
  const pendingAddrs = [await pendingConfigPda(addresses.protocol, o), await pendingConfigPda(addresses.config, o)];
  // ADR 0043: the reserve's external slot, if it has one.
  const externalAddr = config.adapterCount > 0 ? [await externalSlotPda(addresses.config, o)] : [];
  const [{ fixed: [mintAcc, reserveAcc, paymentsAcc, protoPending, reservePending, pdAcc, claimsAcc, unsolicitedAcc, externalAcc], extra: productAccs }, inbox, program] = await Promise.all([
    fetchBatched([config.reserveMint, addresses.reserve, config.paymentsAccount, ...pendingAddrs, addresses.pendingDeposits, addresses.claims, addresses.unsolicited, ...externalAddr], productAddrs, (xs) => fetchEncodedAccounts(rpc, xs, READ)),
    // ADR 0017: issuer income paid and not swept yet (never in NAV).
    fetchIncomeInbox(rpc, { vaultAuthority: addresses.vaultAuthority, config }),
    cachedProgramFacts(env.programId, () => readProgramFacts(env)),
  ]);
  const products = productAccs.flatMap((a) => (a.exists && a.programAddress === env.programId ? [{ address: a.address as string, data: decodeProduct(a).data }] : []));
  const clock = clockFacts(clockAcc!);
  const external = externalAcc?.exists ? decodeExternalSlot(externalAcc).data : null;
  return {
    cluster: env.cluster,
    programId: env.programId,
    explorerRpc: env.explorerRpc,
    addresses,
    protocol,
    config,
    state,
    products,
    external,
    coverage: coverageFromAccounts(config, state, { now: clock.now, external }),
    now: clock.now,
    slot: clock.slot,
    token: tokenFacts(config.reserveMint, mintAcc!, reserveAcc!),
    incomeInbox: { address: inbox.address, exists: inbox.exists, amount: inbox.amount },
    // ADR 0024: money outside NAV until the protocol admin books or returns it.
    unsolicited: {
      balance: tokenAmount(unsolicitedAcc!) ?? 0n,
      surplus: untrackedSurplus(state, { reserve: tokenAmount(reserveAcc!) ?? 0n, pendingDeposits: tokenAmount(pdAcc!) ?? 0n, claims: tokenAmount(claimsAcc!) ?? 0n }),
    },
    payments: paymentsFacts(env, paymentsAcc!),
    program,
    pendingConfigs: ([["protocol", protoPending!], ["reserve", reservePending!]] as const).flatMap(([scope, a]) =>
      a.exists && a.programAddress === env.programId ? [{ scope, address: a.address as string, data: getPendingConfigChangeDecoder().decode(a.data as Uint8Array) }] : [],
    ),
  };
}

/** SPL token account `amount`: u64 LE at [64..72); null when the account does not exist. */
export function tokenAmount(a: MaybeEncodedAccount): bigint | null {
  if (!a.exists || (a.data as Uint8Array).length < 72) return null;
  const d = a.data as Uint8Array;
  return new DataView(d.buffer, d.byteOffset, d.byteLength).getBigUint64(64, true);
}

/**
 * The payments token account's SPL facts (account layout: mint [0..32),
 * owner [32..64), delegate option [72..76) + key [76..108), state [108],
 * close-authority option [129..133) + key [133..165)).
 */
function paymentsFacts(env: ServerEnv, a: MaybeEncodedAccount): PaymentsFacts {
  const expectedOwner = env.paymentsOwner;
  if (!a.exists || (a.data as Uint8Array).length < 165) return { exists: false, owner: null, mint: null, delegate: null, closeAuthority: null, frozen: false, expectedOwner };
  const d = a.data as Uint8Array;
  const dv = new DataView(d.buffer, d.byteOffset, d.byteLength);
  const ad = getAddressDecoder();
  return {
    exists: true,
    mint: ad.decode(d.subarray(0, 32)),
    owner: ad.decode(d.subarray(32, 64)),
    delegate: dv.getUint32(72, true) === 1 ? ad.decode(d.subarray(76, 108)) : null,
    frozen: d[108] === 2,
    closeAuthority: dv.getUint32(129, true) === 1 ? ad.decode(d.subarray(133, 165)) : null,
    expectedOwner,
  };
}

/**
 * SPL Token facts the disclosures need, decoded from the raw accounts:
 * Mint: [0..4) mint-authority option, [4..36) authority, [36..44) supply,
 * [44] decimals, [45] initialized, [46..50) freeze-authority option, [50..82) freeze authority.
 * Token account: [108] state (1 = initialized, 2 = frozen).
 */
function tokenFacts(mint: Address, m: MaybeEncodedAccount, r: MaybeEncodedAccount): TokenFacts {
  const ad = getAddressDecoder();
  let freezeAuthority: string | null = null;
  let supply: bigint | null = null;
  if (m.exists && m.data.length >= 82) {
    const d = m.data as Uint8Array;
    const dv = new DataView(d.buffer, d.byteOffset, d.byteLength);
    supply = dv.getBigUint64(36, true);
    if (dv.getUint32(46, true) === 1) freezeAuthority = ad.decode(d.subarray(50, 82));
  }
  const reserveFrozen = r.exists && (r.data as Uint8Array).length > 108 ? (r.data as Uint8Array)[108] === 2 : false;
  return { mint, mintOwner: m.exists ? m.programAddress : null, freezeAuthority, supply, reserveFrozen };
}

/**
 * Program accounts of one type (by discriminator), decoded, narrowed by an
 * optional memcmp. Used only for the small account types (agency books, this
 * reserve's receipts), never for guarantees or filings (audit #4 A-1).
 */
async function scan<T>(env: ServerEnv, discriminator: ReadonlyUint8Array, decode: (b: Uint8Array) => T, match?: { offset: number; bytes: ReadonlyUint8Array }): Promise<Row<T>[]> {
  const memcmp = (offset: number, bytes: ReadonlyUint8Array) => ({ memcmp: { offset: BigInt(offset), bytes: b58.decode(bytes), encoding: "base58" } });
  const rows = (await rpcFor(env)
    .getProgramAccounts(env.programId, {
      ...READ,
      encoding: "base64",
      filters: [memcmp(0, discriminator), ...(match ? [memcmp(match.offset, match.bytes)] : [])],
    } as never)
    .send()) as unknown as { pubkey: Address; account: { data: [string, string] } }[];
  return rows.map(({ pubkey, account }) => ({ address: pubkey, data: decode(b64.encode(account.data[0]) as Uint8Array) }));
}

/** Most queue seqs read per side; the pilot queue is far shorter. */
const MAX_SEQS = 256n;

const seqRange = (next: bigint) => {
  const from = next > MAX_SEQS ? next - MAX_SEQS : 0n;
  return Array.from({ length: Number(next - from) }, (_, i) => from + BigInt(i));
};

/** Accounts per getMultipleAccounts call (the RPC limit is 100). */
const ACCOUNT_BATCH = 100;

/** `xs` split into getMultipleAccounts-sized batches. */
const chunks = <A>(xs: A[]) => Array.from({ length: Math.ceil(xs.length / ACCOUNT_BATCH) }, (_, k) => xs.slice(k * ACCOUNT_BATCH, (k + 1) * ACCOUNT_BATCH));

/**
 * `fixed` and `extra` in as few getMultipleAccounts calls as the limit allows:
 * `extra` rides in the fixed call while it has room (the pilot's product
 * addresses do), and only the overflow is read in further batches. Order kept.
 */
export async function fetchBatched<A, B>(fixed: A[], extra: A[], fetch: (xs: A[]) => Promise<B[]>): Promise<{ fixed: B[]; extra: B[] }> {
  const room = ACCOUNT_BATCH - fixed.length;
  const [head, ...rest] = await Promise.all([fetch([...fixed, ...extra.slice(0, room)]), ...chunks(extra.slice(room)).map((c) => fetch(c))]);
  return { fixed: head!.slice(0, fixed.length), extra: [head!.slice(fixed.length), ...rest].flat() };
}

/** The deposit seqs still in the queue, head first: [depositHead, nextDepositSeq), at most min(max, MAX_SEQS). */
export function depositQueueSeqs(state: Pick<ReserveView["state"], "depositHead" | "nextDepositSeq">, max = Number(MAX_SEQS)): bigint[] {
  const { depositHead: head, nextDepositSeq: next } = state;
  const cap = BigInt(Math.max(0, Math.min(Math.floor(max), Number(MAX_SEQS))));
  const end = next - head > cap ? head + cap : next;
  const out: bigint[] = [];
  for (let s = head; s < end; s++) out.push(s);
  return out;
}

/**
 * The pending deposit requests a fill may include, and nothing else: only the
 * DepositRequest PDAs from the head to the next seq (no program-account scans,
 * no capital events), at most `count` (the fill's), for `fulfil_deposits`.
 */
export async function readDepositQueue(env: ServerEnv, reserve: ReserveView, count = Number(MAX_SEQS)): Promise<Ledger["deposits"]> {
  const config = reserve.addresses.config as Address;
  const o = { programAddress: env.programId };
  const addrs = await Promise.all(depositQueueSeqs(reserve.state, count).map(async (seq) => (await findDepositRequestPda({ config, seq }, o))[0]));
  const out: Ledger["deposits"] = [];
  for (let k = 0; k < addrs.length; k += ACCOUNT_BATCH) {
    const accs = await fetchLiveDepositRequests(rpcFor(env), addrs.slice(k, k + ACCOUNT_BATCH), { ...o, ...READ });
    for (const a of accs) if (a.exists) out.push({ address: a.address, data: a.data });
  }
  return out;
}

/** Agency books read per request; more means the list is incomplete (one book per agency). */
export const MAX_BOOKS = 256;
/** Newest records listed per book (one getMultipleAccounts). */
export const BOOK_PAGE = 100;
/** Hard cap on guarantees in one response (audit #4 A-1: ~1.3 KB per row, Vercel answers ≤ 4.5 MB). */
export const MAX_LISTED_GUARANTEES = 500;
/** Guarantees whose filings are looked up per request (one filtered program-account read each; audit #5 A-R3-3: was 32). */
export const MAX_FILING_LOOKUPS = 8;

/**
 * The ledger's account reads, bounded (audit #4 A-1): the agency books of
 * this reserve (one small scan, re-derived to this reserve), the newest
 * page of each book by `agency_seq` (getMultipleAccounts, never a scan of
 * every guarantee), the filings of listed guarantees that have any, and the
 * queue's request PDAs. Coverage figures come from `VaultState` and the
 * books, not from these lists; the lists are reconciled with them (A-7).
 * `agency` narrows to one book and a seq range (`from`, at most BOOK_PAGE).
 */
export async function readLedgerAccounts(env = serverEnv(), reserve?: ReserveView, page?: { agency: string; from: number }): Promise<LedgerAccounts> {
  const r = reserve ?? (await readReserve(env));
  const rpc = rpcFor(env);
  const o = { programAddress: env.programId };
  const config = r.addresses.config as Address;
  // Audit #5 C-R3-2: the full listing is bracketed by a fresh VaultState read before and after (every
  // book and guarantee writer emits a reserve event, so bumps event_seq); a moved event_seq is re-read once.
  if (page) return pageAccounts(page, await listBooks(env, r, page));
  const stateNow = async () => decodeVaultState((await fetchEncodedAccounts(rpc, [r.addresses.state as Address], READ))[0]! as never).data;
  let listed: Listed | undefined;
  let fresh = r.state;
  let moved = true;
  for (let attempt = 0; attempt < 2 && moved; attempt++) {
    const before = await stateNow();
    listed = await listBooks(env, r);
    fresh = await stateNow();
    moved = fresh.eventSeq !== before.eventSeq;
  }
  const { books, guarantees, filings, truncated } = listed!;

  const depSeqs = seqRange(r.state.nextDepositSeq);
  const redSeqs = seqRange(r.state.nextRedeemSeq);
  const [depAddrs, redAddrs] = await Promise.all([
    Promise.all(depSeqs.map(async (seq) => (await findDepositRequestPda({ config, seq }, o))[0])),
    Promise.all(redSeqs.map(async (seq) => (await findRedeemRequestPda({ config, seq }, o))[0])),
  ]);
  const [depAccs, redAccs] = await Promise.all([
    Promise.all(chunks(depAddrs).map((c) => fetchLiveDepositRequests(rpc, c, { ...o, ...READ }))).then((x) => x.flat()),
    Promise.all(chunks(redAddrs).map((c) => fetchLiveRedeemRequests(rpc, c, { ...o, ...READ }))).then((x) => x.flat()),
  ]);

  return {
    books: books.map((b) => ({ address: b.address as string, data: b.data })),
    guarantees,
    filings,
    deposits: depAccs.flatMap((a) => (a.exists ? [{ address: a.address, data: a.data }] : [])),
    redeems: redAccs.flatMap((a) => (a.exists ? [{ address: a.address, data: a.data }] : [])),
    // Against the fresh state, not the cached one (C-R3-2); a reserve that kept moving is said so, not "incomplete".
    listing: moved ? { complete: false, problems: [...truncated, "the reserve changed while reading: refresh to compare the lists with its totals"] } : reconcileListing(fresh, books, guarantees, truncated),
  };
}

type Listed = Pick<LedgerAccounts, "books" | "guarantees" | "filings"> & { truncated: string[] };

/** The books (one by PDA for a page, else this reserve's by scan), their newest records and the filings of those with any. */
async function listBooks(env: ServerEnv, r: ReserveView, page?: { agency: string; from: number }): Promise<Listed> {
  const rpc = rpcFor(env);
  const o = { programAddress: env.programId };
  const config = r.addresses.config as Address;
  const truncated: string[] = [];
  const allBooks = page
    ? (await fetchEncodedAccounts(rpc, [await bookPda(config, fromHex(page.agency), o)], READ)).flatMap((a) =>
        a.exists && a.programAddress === env.programId ? [{ address: a.address as string, data: getAgencyBookDecoder().decode(a.data as Uint8Array) }] : [],
      )
    : await scan(env, AGENCY_BOOK_DISCRIMINATOR, (b) => getAgencyBookDecoder().decode(b));
  // Keep this reserve's books: re-derive each PDA under this config.
  const mine = await Promise.all(allBooks.map(async (b) => (await bookPda(config, b.data.agencyKey, o)) === b.address));
  let books = allBooks.filter((_, i) => mine[i]).sort((a, b) => (b.data.remainingCoverSum > a.data.remainingCoverSum ? 1 : -1));
  if (books.length > MAX_BOOKS) {
    truncated.push(`${books.length - MAX_BOOKS} agency books not read (more than ${MAX_BOOKS})`);
    books = books.slice(0, MAX_BOOKS);
  }

  const guarantees: GuaranteeRow[] = [];
  for (const b of books) {
    const next = b.data.nextAgencySeq;
    const budget = MAX_LISTED_GUARANTEES - guarantees.length;
    if (budget <= 0) break;
    const from = page ? Math.min(Math.max(0, page.from), next) : Math.max(0, next - BOOK_PAGE);
    const to = Math.min(next, from + Math.min(BOOK_PAGE, budget));
    const agencyKey = bytesToHex(new Uint8Array(b.data.agencyKey));
    // The books are read at READ, so the list is too (audit #5 C-R3-2).
    const recs = await listGuaranteesByBook(rpc, { reserveConfig: config, agencyKey: b.data.agencyKey, from, to }, { ...o, ...READ });
    for (const x of recs) if (x.guarantee) guarantees.push({ address: x.address, agencyKey, data: x.guarantee });
  }
  if (guarantees.length >= MAX_LISTED_GUARANTEES) truncated.push(`list capped at ${MAX_LISTED_GUARANTEES} guarantees`);

  // Filings: only of listed guarantees that hold any, by a filter on the guarantee field.
  const withFilings = guarantees.filter((g) => g.data.liveFilings > 0);
  if (withFilings.length > MAX_FILING_LOOKUPS) truncated.push(`filings of ${withFilings.length - MAX_FILING_LOOKUPS} guarantees not read`);
  const filings = (
    await mapLimit(withFilings.slice(0, MAX_FILING_LOOKUPS), async (g) =>
      (await fetchClaimFilingsForGuarantee(rpc as never, g.address as Address, { ...o, ...READ })).map((f) => ({ address: f.address as string, data: f.data })),
    )
  ).flat();

  return { books, guarantees, filings, truncated };
}

/** A page is one book's records: no queue reads (audit #5 A-R3-3); complete only if it lists the whole book. */
function pageAccounts(page: { agency: string; from: number }, { books, guarantees, filings, truncated }: Listed): LedgerAccounts {
  const problems = books.length ? [...truncated, ...bookProblems(books, guarantees)] : [`no agency book ${page.agency} on this reserve`];
  return {
    books: books.map((b) => ({ address: b.address as string, data: b.data })),
    guarantees,
    filings,
    deposits: [],
    redeems: [],
    listing: { complete: problems.length === 0, problems },
  };
}

/** `IncomeReceipt.reserve_config` offset: discriminator 8, version, bump, kind. */
const RECEIPT_RESERVE_OFFSET = 11;
/** Newest receipts listed per kind (audit #4 A-4: paginate). */
export const RECEIPT_PAGE = 100;
/** `IncomeReceipt.kind` and `.slot` offsets (8 + 1 + 1; then reserve 32, ref 32, period 4, gross, take, net 8 each). */
const RECEIPT_KIND_OFFSET = 10;
const RECEIPT_SLOT_OFFSET = 103;

/** The addresses of the `n` highest slots, newest first, from `[address, slot]` pairs (audit #5 I-R3-1). */
export function newestBySlot(rows: { address: Address; slot: bigint }[], n = RECEIPT_PAGE): Address[] {
  return [...rows].sort((a, b) => (b.slot > a.slot ? 1 : b.slot < a.slot ? -1 : 0)).slice(0, n).map((x) => x.address);
}

/**
 * This reserve's newest RECEIPT_PAGE receipts of one kind (audit #5 I-R3-1): one scan filtered on the
 * reserve and the kind that returns only each receipt's slot (`dataSlice`), then the top page fetched
 * whole. The scan still grows with the receipts, but carries 8 bytes each, not the account.
 */
async function newestReceipts(env: ServerEnv, config: Address, kind: number): Promise<Row<IncomeReceipt>[]> {
  const memcmp = (offset: number, bytes: ReadonlyUint8Array) => ({ memcmp: { offset: BigInt(offset), bytes: b58.decode(bytes), encoding: "base58" } });
  const rows = (await rpcFor(env)
    .getProgramAccounts(env.programId, {
      ...READ,
      encoding: "base64",
      dataSlice: { offset: RECEIPT_SLOT_OFFSET, length: 8 },
      filters: [memcmp(0, INCOME_RECEIPT_DISCRIMINATOR), memcmp(RECEIPT_RESERVE_OFFSET, getAddressEncoder().encode(config)), memcmp(RECEIPT_KIND_OFFSET, Uint8Array.of(kind))],
    } as never)
    .send()) as unknown as { pubkey: Address; account: { data: [string, string] } }[];
  const slots = rows.flatMap(({ pubkey, account }) => {
    const b = b64.encode(account.data[0]) as Uint8Array;
    return b.length === 8 ? [{ address: pubkey, slot: new DataView(b.buffer, b.byteOffset, 8).getBigUint64(0, true) }] : [];
  });
  const top = newestBySlot(slots);
  if (top.length === 0) return [];
  const accs = await fetchEncodedAccounts(rpcFor(env), top, READ);
  return accs.flatMap((a) => (a.exists && a.programAddress === env.programId ? [{ address: a.address as string, data: getIncomeReceiptDecoder().decode(a.data as Uint8Array) }] : []));
}

/**
 * The ledger's history: this reserve's fee and income receipts (one scan
 * narrowed to the reserve, newest RECEIPT_PAGE per kind), and the events of
 * the recent transactions on the reserve token account: capital-queue fills,
 * claim payments, and the times of fees and income (audit #4 A-4: times from
 * events; a receipt older than that page asks its block time, LRU-cached).
 */
export async function readLedgerHistory(env = serverEnv(), reserve?: ReserveView): Promise<LedgerHistory> {
  const r = reserve ?? (await readReserve(env));
  const rpc = rpcFor(env);
  const config = r.addresses.config as Address;

  const [feeRows, incomeRows, ev] = await Promise.all([newestReceipts(env, config, 1), newestReceipts(env, config, 0), readEvents(env, r)]);
  const newest = (kind: number) => (kind === 1 ? feeRows : incomeRows).filter((x) => x.data.kind === kind && x.data.reserveConfig === config);
  const blockTimeOf = async (slot: bigint): Promise<bigint | null> => {
    const hit = blockTimes.get(slot);
    if (hit !== undefined) return hit;
    try {
      const t = await rpc.getBlockTime(slot).send();
      if (t === null) return null;
      // A confirmed slot's block time never changes: ask once per instance.
      blockTimes.set(slot, BigInt(t as unknown as number));
      return BigInt(t as unknown as number);
    } catch {
      return null;
    }
  };
  const timed = (rows: Row<IncomeReceipt>[]) =>
    mapLimit(rows, async (x) => ({ ...x, blockTime: ev.refTimes.get(bytesToHex(new Uint8Array(x.data.refHash))) ?? (await blockTimeOf(x.data.slot)) }));
  // Guarantee fees and issuer income share one receipt type, told apart by
  // `kind` (ADR 0019): 1 = FEE, 0 = ISSUER_STATEMENT.
  const [fees, income] = await Promise.all([timed(newest(1)), timed(newest(0))]);
  const out: LedgerHistory = { capitalEvents: ev.capital, claimPayments: ev.claims, registrations: ev.registrations, fees, income, windowStart: ev.windowStart };
  return { ...out, ...(ev.missing > 0 ? { fillsMissing: ev.missing } : {}), ...(ev.undecoded > 0 ? { eventsUndecoded: ev.undecoded } : {}) };
}

/** The whole ledger: its account reads and its history (the operator, admin and demo consoles). */
export async function readLedger(env = serverEnv(), reserve?: ReserveView): Promise<Ledger> {
  const r = reserve ?? (await readReserve(env));
  const [accounts, history] = await Promise.all([readLedgerAccounts(env, r), readLedgerHistory(env, r)]);
  return { ...accounts, ...history };
}

/**
 * The two halves of the ledger through the read cache ('accounts' and
 * 'history', each a heavy read with its own TTL), so /api/ledger and the
 * split routes share one read of each. `allowStale` false when composed into
 * /api/ledger, which then answers with its own last good value.
 */
export function readAccountsCached(env: ServerEnv, opts: { fresh?: boolean; allowStale?: boolean } = {}) {
  return cachedRead("accounts", async () => readLedgerAccounts(env, await readReserveShared(env, { fresh: opts.fresh })), { ...opts, ttlMs: HEAVY_TTL_MS });
}
/** One agency page (`agency:from`) through the page LRU, heavy TTL (audit #5 A-R3-3). */
export function readAgencyPageCached(env: ServerEnv, page: { agency: string; from: number }) {
  return cachedPageRead(`${page.agency}:${page.from}`, async () => readLedgerAccounts(env, await readReserveShared(env), page), { ttlMs: HEAVY_TTL_MS });
}
export function readHistoryCached(env: ServerEnv, opts: { fresh?: boolean; allowStale?: boolean } = {}) {
  return cachedRead("history", async () => readLedgerHistory(env, await readReserveShared(env, { fresh: opts.fresh })), { ...opts, ttlMs: HEAVY_TTL_MS });
}

// ── Events (fills, claim payments, fee and income times) ────────────────
//
// `claim_shares` and `claim_assets` close their request accounts and a paid
// filing stores no time, so these are read from the program's events
// (`emit_cpi!` self-invocations) through the client's `decodeMutavEvents`,
// which returns nothing for a failed transaction (audit #4 E-2) and checks
// the program id and the event authority.

type TxEvents = { capital: CapitalEvent[]; claims: ClaimPayment[]; registrations: Ledger["registrations"]; refTimes: [string, bigint][]; undecoded: number };

/** Confirmed transactions never change: decode each signature once per server process (LRU, A-4). */
const eventCache = new Lru<string, TxEvents>(2048);
/** One warning per process for undecodable events (audit #5 A-R3-4). */
let warnedUndecoded = false;

async function eventsOf(env: ServerEnv, signature: string, config: string): Promise<TxEvents> {
  const hit = eventCache.get(signature);
  if (hit) return hit;
  const tx = (await rpcFor(env)
    .getTransaction(signature as never, { ...READ, encoding: "json", maxSupportedTransactionVersion: 0 } as never)
    .send()) as unknown as JsonTransactionResult | null;
  const out: TxEvents = { capital: [], claims: [], registrations: [], refTimes: [], undecoded: 0 };
  if (!tx) return out;
  // An event this client does not know (a newer program) is skipped and counted, per event: the
  // known events beside it still decode (audit #5 A-R3-4). Other errors still throw.
  const decoded = await decodeMutavEvents(tx, {
    programAddress: env.programId,
    onUndecoded: () => {
      out.undecoded++;
      if (!warnedUndecoded) console.warn(`events this app cannot decode (first in ${signature}): update the client`);
      warnedUndecoded = true;
    },
  });
  for (const d of decoded) {
    const e = d.event as { reserve?: string };
    if (e.reserve !== config) continue;
    if (d.name === "DepositsFulfilled" || d.name === "RedeemsFulfilled") {
      const f = d.event as unknown as DepositsFulfilledEvent | RedeemsFulfilledEvent;
      out.capital.push({ side: d.name === "DepositsFulfilled" ? "deposit" : "redemption", signature, ts: f.ts, fromSeq: f.fromSeq, toSeq: f.toSeq, assets: f.assets, shares: f.shares, nav: f.nav });
    } else if (d.name === "ClaimPaid") {
      const c = d.event as unknown as ClaimPaidEvent;
      out.claims.push({ signature, ts: c.ts, agencyKey: bytesToHex(new Uint8Array(c.agencyKey)), agencySeq: c.agencySeq, leg: c.leg, amount: c.amount, noticeRefHash: bytesToHex(new Uint8Array(c.noticeRefHash)) });
    } else if (d.name === "GuaranteeRegistered") {
      const g = d.event as unknown as GuaranteeRegisteredEvent;
      out.registrations.push({ signature, ts: g.ts, cover: g.covers.reduce((t, c) => t + c, 0n) });
    } else if (d.name === "FeesContributed") {
      const f = d.event as unknown as FeesContributedEvent;
      out.refTimes.push([bytesToHex(new Uint8Array(f.invoiceRefHash)), f.ts]);
    } else if (d.name === "IncomeSwept") {
      const i = d.event as unknown as IncomeSweptEvent;
      out.refTimes.push([bytesToHex(new Uint8Array(i.incomeRefHash)), i.ts]);
    }
  }
  // A failed transaction decodes to nothing; it never changes either.
  eventCache.set(signature, out);
  return out;
}

/** Oldest landed transaction that may open the `?fresh` window. */
export const FRESH_TX_MAX_AGE_SECS = 120;

type FreshTx = { blockTime: number | null; meta: { err: unknown; loadedAddresses?: { writable: string[]; readonly: string[] } | null } | null; transaction: { message: { accountKeys: string[] } } } | null;

/**
 * Audit #5 A-R3-2: a transaction opens the `?fresh` window only if it
 * succeeded, landed in the last FRESH_TX_MAX_AGE_SECS, and touches this
 * reserve (its `ReserveConfig` or reserve token account). A failed, old or
 * foreign signature never does.
 */
export function opensFresh(tx: FreshTx, reserve: { config: string; reserve: string }, nowSecs: number): boolean {
  if (!tx?.meta || tx.meta.err != null || tx.blockTime === null || nowSecs - tx.blockTime > FRESH_TX_MAX_AGE_SECS) return false;
  const keys = [...tx.transaction.message.accountKeys, ...(tx.meta.loadedAddresses?.writable ?? []), ...(tx.meta.loadedAddresses?.readonly ?? [])];
  return keys.includes(reserve.config) || keys.includes(reserve.reserve);
}

/** Landed transactions already read for `opensFresh`: a poll loop asks the RPC once per signature. */
const freshTxs = new Lru<string, FreshTx>(256);

export async function landedOnReserve(env: ServerEnv, signature: string, nowSecs = Date.now() / 1000): Promise<boolean> {
  let tx = freshTxs.get(signature);
  if (tx === undefined) {
    tx = (await rpcFor(env)
      .getTransaction(signature as never, { ...READ, encoding: "json", maxSupportedTransactionVersion: 0 } as never)
      .send()) as unknown as FreshTx;
    // Not indexed yet: ask again on the next poll.
    if (!tx) return false;
    freshTxs.set(signature, tx);
  }
  return opensFresh(tx, (await readReserveShared(env)).addresses, nowSecs);
}

/** Time a history read spends decoding uncached transactions before it answers with what it has. */
export const FILLS_BUDGET_MS = 5_000;
/** Signatures read per history page on the reserve token account. */
export const EVENT_PAGE = 100;

/**
 * Events of the last EVENT_PAGE transactions on the reserve token account
 * (every fill, fee, income sweep and claim payment moves it). The public
 * devnet allows 10 getTransaction calls per 10 s, so a cold instance cannot
 * decode 100 transactions in one request: past FILLS_BUDGET_MS, or when the
 * RPC is busy, the rest are left for the next read (decoded transactions are
 * cached) and counted in `missing`. Any other failure is not masked.
 */
export async function readEvents(env: ServerEnv, r: ReserveView, opts: { budgetMs?: number; now?: () => number } = {}): Promise<{ capital: CapitalEvent[]; claims: ClaimPayment[]; registrations: Ledger["registrations"]; refTimes: Map<string, bigint>; missing: number; undecoded: number; windowStart: bigint | null }> {
  const rpc = rpcFor(env);
  const now = opts.now ?? Date.now;
  const rows = await rpc.getSignaturesForAddress(r.addresses.reserve as Address, { ...READ, limit: EVENT_PAGE }).send();
  const sigs = rows.filter((row) => !row.err).map((row) => row.signature as string);
  const deadline = now() + (opts.budgetMs ?? FILLS_BUDGET_MS);
  let missing = 0;
  // A cold instance decodes up to EVENT_PAGE transactions: a few at a time, not one burst.
  const all = await mapLimit(sigs, async (s): Promise<TxEvents> => {
    const none: TxEvents = { capital: [], claims: [], registrations: [], refTimes: [], undecoded: 0 };
    if (!eventCache.has(s) && now() > deadline) {
      missing++;
      return none;
    }
    try {
      return await eventsOf(env, s, r.addresses.config);
    } catch (e) {
      if (!isUpstreamError(e)) throw e;
      missing++;
      return none;
    }
  });
  return {
    capital: all.flatMap((x) => x.capital).sort((a, b) => Number(b.ts - a.ts)),
    claims: all.flatMap((x) => x.claims).sort((a, b) => Number(b.ts - a.ts)),
    registrations: all.flatMap((x) => x.registrations),
    refTimes: new Map(all.flatMap((x) => x.refTimes)),
    missing,
    undecoded: all.reduce((t, x) => t + x.undecoded, 0),
    // A full page means older transactions exist; an unknown block time cuts nothing.
    windowStart: rows.length === EVENT_PAGE && rows.at(-1)?.blockTime != null ? BigInt(rows.at(-1)!.blockTime as unknown as number) : null,
  };
}
