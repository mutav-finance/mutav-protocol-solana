/**
 * The off-chain record check of a `return_unsolicited` (ADR 0024 §3, audit #5
 * R5T-2 design B). The program pays only MUTAV's compliance account, so the
 * destination is checked on-chain; MUTAV screens and refunds the sender
 * off-chain. What stays off-chain is the link to the original transfer that
 * `ref_hash` names: the composer (`/admin`) and every signer
 * (`verify-proposal --transfer-sig`) read it and check, with this function:
 *
 * - the transfer succeeded and credited one of the reserve's accounts
 *   (`received`: the vault authority as token owner, or the lamport source);
 * - the return is at most what the transfer brought in;
 * - the transfer is at most 30 days old (not for a burn of surplus shares).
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
  /** A burn of surplus shares (no recipient, no window). */
  burn?: boolean;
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

/** How much of `mint` (or lamports) the transfer credited to the reserve's side. */
function credited(tx: TransferTransaction, e: ReturnTransferExpect): bigint {
  const m = tx.meta!;
  const keys = [...tx.transaction.message.accountKeys, ...(m.loadedAddresses?.writable ?? []), ...(m.loadedAddresses?.readonly ?? [])];
  let total = 0n;
  if (e.mint === undefined) {
    keys.forEach((k, i) => {
      const d = BigInt(m.postBalances[i] ?? 0) - BigInt(m.preBalances[i] ?? 0);
      if (e.received.includes(k) && d > 0n) total += d;
    });
    return total;
  }
  const at = (xs: readonly TokenBalance[] | null | undefined, i: number) => BigInt(xs?.find((b) => b.accountIndex === i)?.uiTokenAmount.amount ?? '0');
  const rows = new Map<number, TokenBalance>();
  for (const b of [...(m.preTokenBalances ?? []), ...(m.postTokenBalances ?? [])]) if (b.mint === e.mint) rows.set(b.accountIndex, b);
  for (const [i, b] of rows) {
    const d = at(m.postTokenBalances, i) - at(m.preTokenBalances, i);
    if (e.received.includes(b.owner ?? '') && d > 0n) total += d;
  }
  return total;
}

/** Every problem with recording `e.amount` against the transfer `tx`; empty when it checks out. */
export function returnTransferProblems(tx: TransferTransaction | null, e: ReturnTransferExpect): string[] {
  if (!tx || !tx.meta) return ['the transfer transaction was not found'];
  if (tx.meta.err != null) return ['the transfer transaction failed'];
  const out: string[] = [];
  if (!e.burn) {
    if (tx.blockTime == null) out.push('the transfer has no block time');
    else if (e.nowSecs - Number(tx.blockTime) > RETURN_WINDOW_SECS) out.push(`the transfer is older than 30 days (${new Date(Number(tx.blockTime) * 1000).toISOString()})`);
  }
  const brought = credited(tx, e);
  if (brought === 0n) out.push(`the transfer credited none of the reserve's accounts${e.mint ? ` in mint ${e.mint}` : ''}`);
  else if (e.amount > brought) out.push(`the ${e.burn ? 'burn' : 'return'} (${e.amount}) is above what the transfer brought in (${brought})`);
  return out;
}
