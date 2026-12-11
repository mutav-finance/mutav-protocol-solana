/**
 * Read helpers: the reserve snapshot, the agency verifier (ADR 0036 §5),
 * claim filings, queue positions and issuer income (the inbox). Read-only
 * RPC calls; nothing here signs or sends. No helper scans every account of
 * a type: at scale, lists come from an indexer checked against the chain
 * (`decodeMutavEvents`, `foldEvent`), or from an agency book by seq.
 */
import {
  parseBase64RpcAccount,
  getAddressEncoder,
  getBase58Decoder,
  getBase64Encoder,
  type Account,
  type Address,
  type Commitment,
  type GetAccountInfoApi,
  type GetMultipleAccountsApi,
  type GetProgramAccountsApi,
  type MaybeAccount,
  type MaybeEncodedAccount,
  type ReadonlyUint8Array,
  type Rpc,
} from '@solana/kit';
import {
  AGENCY_BOOK_DISCRIMINATOR,
  decodeDepositRequest,
  decodeRedeemRequest,
  fetchReserveConfig,
  fetchVaultState,
  CLAIM_FILING_DISCRIMINATOR,
  GUARANTEE_DISCRIMINATOR,
  VAULT_STATE_DISCRIMINATOR,
  getAgencyBookDecoder,
  getClaimFilingDecoder,
  getGuaranteeDecoder,
  getVaultStateDecoder,
  type AgencyBook,
  type ClaimFiling,
  type DepositRequest,
  type Guarantee,
  type RedeemRequest,
  type ReserveConfig,
  type VaultState,
} from './generated/accounts';
import { findStatePda } from './generated/pdas/state';
import { MUTAV_PROGRAM_ADDRESS } from './generated/programs/mutav';
import type { Coverage } from './math';
import {
  bookPda,
  findDepositRequestPda,
  findIncomeInboxAddress,
  findRedeemRequestPda,
  findReserveAddresses,
  guaranteePda,
  type ReserveAddresses,
} from './pdas';
import { coverageFromAccounts } from './preview';

export type ReadRpc = Rpc<GetAccountInfoApi & GetMultipleAccountsApi>;
export type ScanRpc = Rpc<GetProgramAccountsApi>;
type ProgramOpt = { programAddress?: Address };
/**
 * Read consistency (audit #5 C-R3-1, C-R3-2): the commitment of every read,
 * and the oldest slot a response may come from. Pass the caller's own read
 * commitment so a list and its book agree.
 */
export type ReadContext = { commitment?: Commitment; minContextSlot?: bigint };

const b58 = getBase58Decoder();
const b64 = getBase64Encoder();

/** One reserve: its addresses, decoded config and state, and the §4 snapshot. */
export type ReserveSnapshot = {
  addresses: ReserveAddresses;
  config: Account<ReserveConfig>;
  state: Account<VaultState>;
  coverage: Coverage;
  /** @deprecated Renamed to `coverage` (the same object); kept for existing consumers. */
  solvency: Coverage;
};

export async function fetchReserve(rpc: ReadRpc, reserveIndex: number, o: ProgramOpt = {}): Promise<ReserveSnapshot> {
  const addresses = await findReserveAddresses(reserveIndex, o);
  const [config, state] = await Promise.all([
    fetchReserveConfig(rpc, addresses.config),
    fetchVaultState(rpc, addresses.state),
  ]);
  const coverage = coverageFromAccounts(config.data, state.data);
  return { addresses, config, state, coverage, solvency: coverage };
}

/** Program accounts of one type matching `bytes` at `offset` after the discriminator. */
async function scan<T extends object>(
  rpc: ScanRpc,
  discriminator: ReadonlyUint8Array,
  decode: (b: Uint8Array) => T,
  match: { offset: number; bytes: ReadonlyUint8Array },
  o: ProgramOpt & ReadContext,
): Promise<Account<T>[]> {
  const memcmp = (offset: number, bytes: ReadonlyUint8Array) => ({
    memcmp: { offset: BigInt(offset), bytes: b58.decode(bytes), encoding: 'base58' as const },
  });
  const filters = [memcmp(0, discriminator), memcmp(match.offset, match.bytes)];
  const programAddress = o.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  const rows = (await rpc
    .getProgramAccounts(programAddress, { encoding: 'base64', filters, ...readConfig(o) } as never)
    .send()) as unknown as { pubkey: Address; account: { data: [string, string]; lamports: bigint; owner: Address; executable: boolean; space: bigint } }[];
  return rows.map(({ pubkey, account }) => {
    const data = b64.encode(account.data[0]) as Uint8Array;
    return {
      address: pubkey,
      data: decode(data),
      executable: account.executable,
      lamports: account.lamports,
      programAddress: account.owner,
      space: account.space,
    } as Account<T>;
  });
}

/** Most keys one `getMultipleAccounts` call takes. */
export const MULTIPLE_ACCOUNTS_CHUNK = 100;

const readConfig = (r: ReadContext) => ({
  ...(r.commitment ? { commitment: r.commitment } : {}),
  ...(r.minContextSlot !== undefined ? { minContextSlot: r.minContextSlot } : {}),
});

/** `getMultipleAccounts` with the response's context slot. */
async function multiple(rpc: ReadRpc, addrs: Address[], r: ReadContext): Promise<{ slot: bigint; accounts: MaybeEncodedAccount[] }> {
  const { context, value } = await rpc.getMultipleAccounts(addrs, { encoding: 'base64', ...readConfig(r) }).send();
  return { slot: BigInt(context.slot), accounts: value.map((v, i) => parseBase64RpcAccount(addrs[i]!, v)) };
}

/** Decode `a` as `T` only if MUTAV owns it and it carries `disc`; else `null`. */
function decodeOwned<T>(
  a: MaybeEncodedAccount,
  disc: ReadonlyUint8Array,
  decode: (b: Uint8Array) => T,
  program: Address,
): T | null {
  if (!a.exists) return null;
  const d = a.data as Uint8Array;
  if (a.programAddress !== program || !disc.every((x, i) => d[i] === x)) {
    throw new Error(`${a.address} is not a MUTAV account of the expected type`);
  }
  return decode(d);
}

/** One slot of an agency book: `guarantee` is `null` once the record was reclaimed. */
export type BookRecord = { agencySeq: number; address: Address; guarantee: Guarantee | null };

/**
 * The guarantees of one agency book with `agency_seq` in `[from, to)`, by
 * PDA, in `getMultipleAccounts` chunks of 100. Seqs are dense, so a missing
 * account is a reclaimed (closed) record. No `getProgramAccounts`.
 */
export async function listGuaranteesByBook(
  rpc: ReadRpc,
  s: { reserveConfig: Address; agencyKey: ReadonlyUint8Array; from: number; to: number },
  o: ProgramOpt & ReadContext = {},
): Promise<BookRecord[]> {
  return (await readBook(rpc, s, o)).records;
}

/**
 * `listGuaranteesByBook` with the context slot of every chunk. With `book`,
 * the book PDA is key 0 of every chunk (so 99 records per chunk) and its
 * bytes in each response are returned (audit #5 C-R3-1).
 */
async function readBook(
  rpc: ReadRpc,
  s: { reserveConfig: Address; agencyKey: ReadonlyUint8Array; from: number; to: number },
  o: ProgramOpt & ReadContext,
  book?: Address,
): Promise<{ records: BookRecord[]; slots: bigint[]; bookCopies: (Uint8Array | null)[] }> {
  const program = o.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  if (!Number.isInteger(s.from) || !Number.isInteger(s.to) || s.from < 0 || s.to < s.from) {
    throw new RangeError('invalid agency_seq range');
  }
  const seqs = Array.from({ length: s.to - s.from }, (_, i) => s.from + i);
  const addrs = await Promise.all(seqs.map((q) => guaranteePda(s.reserveConfig, s.agencyKey, q, o)));
  const out: BookRecord[] = [];
  const slots: bigint[] = [];
  const bookCopies: (Uint8Array | null)[] = [];
  const size = book ? MULTIPLE_ACCOUNTS_CHUNK - 1 : MULTIPLE_ACCOUNTS_CHUNK;
  for (let i = 0; i < addrs.length; i += size) {
    const res = await multiple(rpc, [...(book ? [book] : []), ...addrs.slice(i, i + size)], o);
    slots.push(res.slot);
    const accounts = book ? res.accounts.slice(1) : res.accounts;
    if (book) bookCopies.push(res.accounts[0]!.exists ? (res.accounts[0] as { data: Uint8Array }).data : null);
    accounts.forEach((a, j) => {
      const g = decodeOwned(a, GUARANTEE_DISCRIMINATOR, (b) => getGuaranteeDecoder().decode(b), program);
      if (g && g.agencySeq !== seqs[i + j]) throw new Error(`${a.address} stores agency_seq ${g.agencySeq}`);
      out.push({ agencySeq: seqs[i + j]!, address: a.address, guarantee: g });
    });
  }
  return { records: out, slots, bookCopies };
}

/** `Guarantee.status` of a closed record (still on chain until reclaimed). */
export const GUARANTEE_CLOSED = 1;

export type AgencyBookReport = {
  /** Every assertion held. */
  ok: boolean;
  /** One line per failed assertion; empty when `ok`. */
  failures: string[];
  book: AgencyBook;
  /** `VaultState.event_seq` at the first read of the bracket. */
  eventSeq: bigint;
  /** Records `0 .. book.next_agency_seq`, by seq. */
  records: BookRecord[];
  /** Seqs with no account: closed and reclaimed (check `GuaranteeFinalized` and `closed_history_root`). */
  reclaimed: number[];
};

/** How often `verifyAgencyBook` re-reads when the reserve moved under it. */
export const VERIFY_MAX_ATTEMPTS = 5;

/**
 * The agency verifier (ADR 0036 §5, founder check (c)): with only
 * `getMultipleAccounts`, read the book, then every record by seq, and check
 *
 * 1. live records (not `CLOSED`) = `book.guarantee_count`;
 * 2. Σ remaining cover (Σ legs `cover − paid`) of live records = `book.remaining_cover_sum`;
 * 3. Σ provisions of live records = `book.provisions_sum`;
 * 4. `book.next_agency_seq` = `expectedCount`, the agency's own count of
 *    signed guarantees, when given.
 *
 * The book and `VaultState` are read together before and after the records,
 * every read after the first with `minContextSlot` (a freshness bound, not a
 * consistency one: audit #5 C-R3-1): the records from the first read's slot,
 * the second head from the newest record slot; a response outside
 * `[before, after]` is a retry. Consistency comes from the book itself: it
 * is key 0 of every record chunk (99 records each), and the read is accepted
 * only if every copy is byte-equal to the first head's. Each
 * `getMultipleAccounts` answers from one slot, so each chunk's records were
 * read against those exact book bytes. Invariant (program): every
 * instruction that changes a record field the checks use (status, a leg's
 * `cover`, `paid` or `provision`) writes the book in the same instruction;
 * `next_agency_seq` and `claims_filed_count` only grow, and `withdraw_filing`
 * and `close_guarantee` only lower the totals they touch. So equal bytes
 * across chunks can hide a change only if another change restored every
 * book field exactly (bytes A, B, A). `VaultState.event_seq` is
 * informational: a failed check with equal book bytes but a moved
 * `event_seq` is re-read once more, and a failure that holds on a quiet
 * read, or on every attempt, is reported. A book that never holds still for
 * `VERIFY_MAX_ATTEMPTS` reads throws.
 *
 * Documents: open each one against its record's `refsRoot` with
 * `openDocument` (leaf format v1, ADR 0036 decision 15b) and the salts and
 * proofs the platform hands the agency.
 */
export async function verifyAgencyBook(
  rpc: ReadRpc,
  s: { reserveConfig: Address; agencyKey: ReadonlyUint8Array; expectedCount?: number },
  o: ProgramOpt & ReadContext = {},
): Promise<AgencyBookReport> {
  const program = o.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  const [state] = await findStatePda({ reserveConfig: s.reserveConfig }, o);
  const book = await bookPda(s.reserveConfig, s.agencyKey, o);
  const head = async (minContextSlot?: bigint) => {
    const { slot, accounts } = await multiple(rpc, [state, book], { commitment: o.commitment, minContextSlot });
    const [st, bk] = accounts;
    const vs = decodeOwned(st!, VAULT_STATE_DISCRIMINATOR, (b) => getVaultStateDecoder().decode(b), program);
    const ab = decodeOwned(bk!, AGENCY_BOOK_DISCRIMINATOR, (b) => getAgencyBookDecoder().decode(b), program);
    if (!vs) throw new Error(`reserve state ${state} not found`);
    if (!ab) throw new Error(`agency book ${book} not found`);
    return { slot, eventSeq: vs.eventSeq, book: ab, bytes: (bk as { data: Uint8Array }).data };
  };
  const sameBytes = (a: Uint8Array, b: Uint8Array) => a.length === b.length && a.every((x, i) => x === b[i]);
  let lastFailed: AgencyBookReport | null = null;
  for (let attempt = 0; attempt < VERIFY_MAX_ATTEMPTS; attempt++) {
    const before = await head(o.minContextSlot);
    if (o.minContextSlot !== undefined && before.slot < o.minContextSlot) continue;
    const { records, slots, bookCopies } = await readBook(
      rpc,
      { reserveConfig: s.reserveConfig, agencyKey: s.agencyKey, from: 0, to: before.book.nextAgencySeq },
      { ...o, minContextSlot: before.slot },
      book,
    );
    const newest = slots.reduce((m, x) => (x > m ? x : m), before.slot);
    const after = await head(newest);
    if (slots.some((x) => x < before.slot || x > after.slot) || after.slot < before.slot) continue;
    if (!sameBytes(before.bytes, after.bytes) || bookCopies.some((c) => !c || !sameBytes(c, before.bytes))) continue;
    const b = before.book;
    const live = records.flatMap((r) => (r.guarantee && r.guarantee.status !== GUARANTEE_CLOSED ? [r.guarantee] : []));
    const cover = live.reduce((t, g) => t + g.legs.reduce((u, l) => u + l.cover - l.paid, 0n), 0n);
    const prov = live.reduce((t, g) => t + g.legs.reduce((u, l) => u + l.provision, 0n), 0n);
    const failures: string[] = [];
    if (!b.agencyKey.every((x, i) => x === s.agencyKey[i])) failures.push('book stores another agency_key');
    if (live.length !== b.guaranteeCount) failures.push(`live records ${live.length} != guarantee_count ${b.guaranteeCount}`);
    if (cover !== b.remainingCoverSum) failures.push(`Σ remaining cover ${cover} != remaining_cover_sum ${b.remainingCoverSum}`);
    if (prov !== b.provisionsSum) failures.push(`Σ provisions ${prov} != provisions_sum ${b.provisionsSum}`);
    if (s.expectedCount !== undefined && s.expectedCount !== b.nextAgencySeq) {
      failures.push(`next_agency_seq ${b.nextAgencySeq} != expected ${s.expectedCount}`);
    }
    const report = {
      ok: failures.length === 0,
      failures,
      book: b,
      eventSeq: before.eventSeq,
      records,
      reclaimed: records.filter((r) => !r.guarantee).map((r) => r.agencySeq),
    };
    if (failures.length && after.eventSeq !== before.eventSeq) {
      lastFailed = report;
      continue;
    }
    return report;
  }
  if (lastFailed) return lastFailed;
  throw new Error(`agency book kept moving: its bytes changed on ${VERIFY_MAX_ATTEMPTS} attempts`);
}

/**
 * `ClaimFiling.guarantee` offset: discriminator 8, six `u8`, `revision` u16,
 * `provision` and `approved_amount` u64, `filed_at` and `accrued_until_ts` u32.
 */
const GUARANTEE_FIELD_OFFSET = 40;

/**
 * Every live `ClaimFiling` against `guarantee` (a filtered
 * `getProgramAccounts`: discriminator and guarantee). A filing's address
 * also derives from its notice with `filingPda`.
 */
export const fetchClaimFilingsForGuarantee = (rpc: ScanRpc, guarantee: Address, o: ProgramOpt & ReadContext = {}) =>
  scan<ClaimFiling>(rpc, CLAIM_FILING_DISCRIMINATOR, (b) => getClaimFilingDecoder().decode(b), {
    offset: GUARANTEE_FIELD_OFFSET,
    bytes: getAddressEncoder().encode(guarantee),
  }, o);


export type QueuePosition = {
  seq: bigint;
  /** `redeem_head` / `deposit_head` when read. */
  head: bigint;
  /** No open request ahead of this one. */
  isHead: boolean;
  /** Open requests between the head and this one. */
  requestsAhead: number;
  /** Shares (redeem) or BRS (deposit) still waiting ahead of this one. */
  amountAhead: bigint;
  /** This request exists and still waits (pending). */
  open: boolean;
};

/** Most seqs a position read scans; a longer queue throws. */
export const MAX_QUEUE_SCAN = 512;

async function position<T>(
  head: bigint,
  next: bigint,
  seq: bigint,
  fetchAll: (seqs: bigint[]) => Promise<({ exists: true; data: T } | { exists: false })[]>,
  waiting: (r: T) => bigint, // amount still waiting, 0 if dead
): Promise<QueuePosition> {
  if (seq >= next || seq < head) {
    return { seq, head, isHead: false, requestsAhead: 0, amountAhead: 0n, open: false };
  }
  const span = Number(seq - head) + 1;
  if (span > MAX_QUEUE_SCAN) throw new RangeError(`queue position scan of ${span} seqs exceeds ${MAX_QUEUE_SCAN}`);
  const seqs = Array.from({ length: span }, (_, i) => head + BigInt(i));
  // The RPC takes at most 100 keys per `getMultipleAccounts` (#151).
  const rows: Awaited<ReturnType<typeof fetchAll>> = [];
  for (let i = 0; i < seqs.length; i += MULTIPLE_ACCOUNTS_CHUNK) {
    rows.push(...(await fetchAll(seqs.slice(i, i + MULTIPLE_ACCOUNTS_CHUNK))));
  }
  let requestsAhead = 0;
  let amountAhead = 0n;
  for (const row of rows.slice(0, -1)) {
    const w = row.exists ? waiting(row.data) : 0n;
    if (w > 0n) {
      requestsAhead += 1;
      amountAhead += w;
    }
  }
  const last = rows[rows.length - 1]!;
  const open = last.exists && waiting(last.data) > 0n;
  return { seq, head, isHead: open && requestsAhead === 0, requestsAhead, amountAhead, open };
}

/** `DepositRequest.status` (spec §3.8). */
export const DEPOSIT_PENDING = 0;
export const DEPOSIT_FULFILLED = 1;
/** Parked by the admin's `cancel_deposit` (ADR 0030): the BRS is still owed; only the owner collects it with `cancel_deposit`. */
export const DEPOSIT_CANCELLED = 2;

/** `RedeemRequest.status` (spec §3.8). */
export const REDEEM_PENDING = 0;
export const REDEEM_FILLED = 1;
/** Parked by the admin's `cancel_redeem` (ADR 0030): the shares are still owed; only the owner collects them with `cancel_redeem`. */
export const REDEEM_CANCELLED = 2;

/** The request waits in its queue (only `PENDING` does; parked and filled requests are dead for the queue). */
export const isQueued = (r: { status: number }) => r.status === 0;

/** The admin parked the request (ADR 0030): its owner can collect the escrow with `cancel_deposit` / `cancel_redeem`. */
export const isParked = (r: { status: number }) => r.status === 2;

/**
 * Request PDAs by address, `exists: false` for a closed one. A closed request
 * is system-owned with no data (the program treats it so), and anyone can send
 * it lamports, so the generated `fetchAllMaybe*Request` would try to decode it
 * and throw (#150). Only accounts the program owns, with data, are decoded.
 */
async function fetchLiveRequests<T extends object>(
  rpc: ReadRpc,
  addresses: Address[],
  decode: (a: MaybeEncodedAccount) => MaybeAccount<T>,
  o: ProgramOpt & ReadContext,
): Promise<MaybeAccount<T>[]> {
  const program = o.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  const { accounts } = await multiple(rpc, addresses, o);
  return accounts.map((a) =>
    a.exists && a.programAddress === program && a.data.length > 0 ? decode(a) : { exists: false, address: a.address },
  );
}

/** `DepositRequest`s by address (at most `MULTIPLE_ACCOUNTS_CHUNK`); closed ones (even lamport-funded) are `exists: false`. */
export const fetchLiveDepositRequests = (rpc: ReadRpc, addresses: Address[], o: ProgramOpt & ReadContext = {}) =>
  fetchLiveRequests<DepositRequest>(rpc, addresses, (a) => decodeDepositRequest(a), o);

/** `RedeemRequest`s by address (at most `MULTIPLE_ACCOUNTS_CHUNK`); closed ones (even lamport-funded) are `exists: false`. */
export const fetchLiveRedeemRequests = (rpc: ReadRpc, addresses: Address[], o: ProgramOpt & ReadContext = {}) =>
  fetchLiveRequests<RedeemRequest>(rpc, addresses, (a) => decodeRedeemRequest(a), o);

/** Where redeem request `seq` stands in the FIFO queue (dead seqs skipped). */
export async function getRedeemQueuePosition(rpc: ReadRpc, config: Address, seq: bigint, o: ProgramOpt = {}) {
  const state = (await fetchVaultState(rpc, await stateOf(config, o))).data;
  return position(state.redeemHead, state.nextRedeemSeq, seq, async (seqs) => {
    const addrs = await Promise.all(seqs.map(async (s) => (await findRedeemRequestPda({ config, seq: s }, o))[0]));
    return fetchLiveRedeemRequests(rpc, addrs, o);
  }, (r) => (isQueued(r) ? r.shares : 0n));
}

/** Where deposit request `seq` stands in the FIFO queue. */
export async function getDepositQueuePosition(rpc: ReadRpc, config: Address, seq: bigint, o: ProgramOpt = {}) {
  const state = (await fetchVaultState(rpc, await stateOf(config, o))).data;
  return position(state.depositHead, state.nextDepositSeq, seq, async (seqs) => {
    const addrs = await Promise.all(seqs.map(async (s) => (await findDepositRequestPda({ config, seq: s }, o))[0]));
    return fetchLiveDepositRequests(rpc, addrs, o);
  }, (r) => (isQueued(r) ? r.assets : 0n));
}

const stateOf = async (config: Address, o: ProgramOpt) => (await findStatePda({ reserveConfig: config }, o))[0];

/** SPL token account layout: `amount` is the `u64` at byte 64. */
const TOKEN_AMOUNT_OFFSET = 64;

/**
 * The income inbox of a reserve (ADR 0017) and its untracked balance: what
 * Nora has paid and the operator has not swept yet. `exists: false` before
 * `initialize`. This balance never counts toward NAV.
 *
 * The mint and token program come from the reserve's `ReserveConfig`
 * (`reserveMint`, `reserveTokenProgram`), so a Token-2022 reserve reads its
 * own inbox (#29).
 */
export async function fetchIncomeInbox(
  rpc: ReadRpc,
  r: { vaultAuthority: Address; config: Pick<ReserveConfig, 'reserveMint' | 'reserveTokenProgram'> },
): Promise<{ address: Address; exists: boolean; amount: bigint }> {
  const address = await findIncomeInboxAddress({
    vaultAuthority: r.vaultAuthority,
    reserveMint: r.config.reserveMint,
    tokenProgram: r.config.reserveTokenProgram,
  });
  const { value } = (await rpc.getAccountInfo(address, { encoding: 'base64' }).send()) as unknown as {
    value: { data: [string, string] } | null;
  };
  if (!value) return { address, exists: false, amount: 0n };
  const data = b64.encode(value.data[0]) as Uint8Array;
  if (data.length < TOKEN_AMOUNT_OFFSET + 8) throw new RangeError(`${address} is not a token account`);
  const amount = new DataView(data.buffer, data.byteOffset).getBigUint64(TOKEN_AMOUNT_OFFSET, true);
  return { address, exists: true, amount };
}

/** `skim(account)` (ADR 0024): the reserve token account whose untracked surplus moves to `unsolicited`. */
export const SKIM_RESERVE = 0;
export const SKIM_PENDING_DEPOSITS = 1;
export const SKIM_CLAIMS = 2;

/** `IncomeReceipt.kind` (ADR 0024): `book_unsolicited` writes the last two. */
export const INCOME_KIND_ISSUER_STATEMENT = 0;
export const INCOME_KIND_FEE = 1;
export const INCOME_KIND_UNSOLICITED = 2;
export const INCOME_KIND_BACKSTOP = 3;

/**
 * What `skim` would move from each account: its balance above the tracked
 * total (`brs_balance`, `pending_deposits_total`, `claimable_assets_total`),
 * or 0. Money here is outside NAV until the protocol admin books it.
 */
export function untrackedSurplus(
  state: Pick<VaultState, 'brsBalance' | 'pendingDepositsTotal' | 'claimableAssetsTotal'>,
  balances: { reserve: bigint; pendingDeposits: bigint; claims: bigint },
): { reserve: bigint; pendingDeposits: bigint; claims: bigint } {
  const over = (b: bigint, t: bigint) => (b > t ? b - t : 0n);
  return {
    reserve: over(balances.reserve, state.brsBalance),
    pendingDeposits: over(balances.pendingDeposits, state.pendingDepositsTotal),
    claims: over(balances.claims, state.claimableAssetsTotal),
  };
}
