/**
 * The off-chain check of a `return_unsolicited` (ADR 0024 §3, audit #5
 * R5T-2). The program cannot see where unsolicited money came from, so the
 * composer (`/admin`) and every signer (`verify-proposal --transfer-sig`)
 * read the original transfer and check, with this one function:
 *
 * - the transfer succeeded and credited one of the reserve's accounts
 *   (`received`: the vault authority as token owner, or the lamport source);
 * - the account it debited is the return's `destination`: for a token, that
 *   token account itself (the program's `to` must be a token account of the
 *   mint, so an owner wallet fails at execution: resolve it first with
 *   `returnDestination`); for SOL, the system account;
 * - the return is at most what that account sent;
 * - the transfer is at most 30 days old (not for a burn of surplus shares,
 *   which returns nothing to anyone).
 *
 * `ref_hash = sha256(signature bytes)`, the 64 bytes the base58 signature
 * decodes to. Reads nothing itself; signs nothing.
 */
import { getBase58Encoder } from '@solana/kit';
import { sha256 } from './sha256';

/** Unsolicited money may be returned within this window (ADR 0024 §4). */
export const RETURN_WINDOW_SECS = 30 * 86_400;

type TokenBalance = { accountIndex: number; mint: string; owner?: string | null; uiTokenAmount: { amount: string } };

/** The parts of a `getTransaction` result (`encoding: 'json'`) the check reads. */
export type TransferTransaction = {
  blockTime: number | bigint | null;
  meta: {
    err: unknown;
    preBalances: readonly (number | bigint)[];
    postBalances: readonly (number | bigint)[];
    preTokenBalances?: readonly TokenBalance[] | null;
    postTokenBalances?: readonly TokenBalance[] | null;
    loadedAddresses?: { writable: readonly string[]; readonly: readonly string[] } | null;
  } | null;
  transaction: { message: { accountKeys: readonly string[] } };
};

export type ReturnTransferExpect = {
  /** Return the money to this account (the sending token account; for SOL, the system account). Empty for a burn. */
  destination: string;
  amount: bigint;
  /** The token mint returned; absent for lamports. */
  mint?: string;
  /** Token owners (the vault authority) or accounts (the lamport source) that count as the reserve's side. */
  received: readonly string[];
  nowSecs: number;
};

/** `ref_hash` of a return: sha256 of the original transfer's signature bytes. */
export async function returnRefHash(signature: string): Promise<Uint8Array> {
  const sig = getBase58Encoder().encode(signature);
  if (sig.length !== 64) throw new Error(`a transaction signature is 64 bytes, got ${sig.length}`);
  return sha256(sig);
}

/** The token accounts of `mint` in the transfer, with their owners and how much each sent (negative: received). */
function tokenDebits(tx: TransferTransaction, mint: string): { account: string; owner: string; sent: bigint }[] {
  const m = tx.meta!;
  const keys = [...tx.transaction.message.accountKeys, ...(m.loadedAddresses?.writable ?? []), ...(m.loadedAddresses?.readonly ?? [])];
  const at = (xs: readonly TokenBalance[] | null | undefined, i: number) => BigInt(xs?.find((b) => b.accountIndex === i)?.uiTokenAmount.amount ?? '0');
  const rows = new Map<number, TokenBalance>();
  for (const b of [...(m.preTokenBalances ?? []), ...(m.postTokenBalances ?? [])]) if (b.mint === mint) rows.set(b.accountIndex, b);
  return [...rows].map(([i, b]) => ({ account: keys[i] ?? '', owner: b.owner ?? '', sent: at(m.preTokenBalances, i) - at(m.postTokenBalances, i) }));
}

/**
 * The account a token return must name: when `destination` is the owner
 * wallet of exactly one token account of `mint` the transfer debited, that
 * token account; otherwise `destination` unchanged (lamports, burns and
 * anything the check will refuse).
 */
export function returnDestination(tx: TransferTransaction | null, destination: string, mint: string | undefined): string {
  if (!tx?.meta || mint === undefined || destination === '') return destination;
  const debits = tokenDebits(tx, mint).filter((d) => d.sent > 0n);
  if (debits.some((d) => d.account === destination)) return destination;
  const owned = debits.filter((d) => d.owner === destination);
  return owned.length === 1 ? owned[0]!.account : destination;
}

/** Every problem with returning `e.amount` to `e.destination` for the transfer `tx`; empty when it checks out. */
export function returnTransferProblems(tx: TransferTransaction | null, e: ReturnTransferExpect): string[] {
  if (!tx || !tx.meta) return ['the transfer transaction was not found'];
  const m = tx.meta;
  if (m.err != null) return ['the transfer transaction failed'];
  const keys = [...tx.transaction.message.accountKeys, ...(m.loadedAddresses?.writable ?? []), ...(m.loadedAddresses?.readonly ?? [])];
  const out: string[] = [];
  const burn = e.destination === '';
  if (!burn) {
    if (tx.blockTime == null) out.push('the transfer has no block time');
    else if (e.nowSecs - Number(tx.blockTime) > RETURN_WINDOW_SECS) out.push(`the transfer is older than 30 days (${new Date(Number(tx.blockTime) * 1000).toISOString()})`);
  }
  let sent = 0n;
  let credited = 0n;
  if (e.mint === undefined) {
    keys.forEach((k, i) => {
      const d = BigInt(m.postBalances[i] ?? 0) - BigInt(m.preBalances[i] ?? 0);
      if (e.received.includes(k) && d > 0n) credited += d;
      if (k === e.destination && d < 0n) sent += -d;
    });
  } else {
    for (const d of tokenDebits(tx, e.mint)) {
      if (e.received.includes(d.owner) && d.sent < 0n) credited -= d.sent;
      if (d.account === e.destination && d.sent > 0n) sent += d.sent;
    }
  }
  if (credited === 0n) out.push(`the transfer credited none of the reserve's accounts${e.mint ? ` in mint ${e.mint}` : ''}`);
  if (burn) {
    if (e.amount > credited) out.push(`the burn (${e.amount}) is above what the transfer brought in (${credited})`);
  } else if (sent === 0n) {
    const owned = e.mint === undefined ? [] : tokenDebits(tx, e.mint).filter((d) => d.owner === e.destination && d.sent > 0n);
    if (owned.length) out.push(`${e.destination} is the owner wallet, not a token account: the return goes to the token account that sent the money (${owned.map((d) => d.account).join(' or ')})`);
    else out.push(`${e.destination} sent nothing in this transfer: a return goes only to the account that sent the money`);
  } else if (e.amount > sent) {
    out.push(`the return (${e.amount}) is above what ${e.destination} sent (${sent})`);
  }
  return out;
}
