/**
 * The off-chain check of a `return_unsolicited` (ADR 0024 §3, audit #5
 * R5T-2). The program cannot see where unsolicited money came from, so the
 * composer (`/admin`) and every signer (`verify-proposal --transfer-sig`)
 * read the original transfer and check, with this one function:
 *
 * - the transfer succeeded and credited one of the reserve's accounts
 *   (`received`: the vault authority as token owner, or the lamport source);
 * - the account it debited is the return's `destination`: the token account
 *   itself or its owner, or for SOL the system account;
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
  /** Return the money to this account (a token account or its owner; for SOL, the system account). Empty for a burn. */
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
    const at = (xs: readonly TokenBalance[] | null | undefined, i: number) => BigInt(xs?.find((b) => b.accountIndex === i)?.uiTokenAmount.amount ?? '0');
    const rows = new Map<number, TokenBalance>();
    for (const b of [...(m.preTokenBalances ?? []), ...(m.postTokenBalances ?? [])]) if (b.mint === e.mint) rows.set(b.accountIndex, b);
    for (const [i, b] of rows) {
      const d = at(m.postTokenBalances, i) - at(m.preTokenBalances, i);
      const owner = b.owner ?? '';
      if (e.received.includes(owner) && d > 0n) credited += d;
      if ((keys[i] === e.destination || owner === e.destination) && d < 0n) sent += -d;
    }
  }
  if (credited === 0n) out.push(`the transfer credited none of the reserve's accounts${e.mint ? ` in mint ${e.mint}` : ''}`);
  if (burn) {
    if (e.amount > credited) out.push(`the burn (${e.amount}) is above what the transfer brought in (${credited})`);
  } else if (sent === 0n) {
    out.push(`${e.destination} sent nothing in this transfer: a return goes only to the account that sent the money`);
  } else if (e.amount > sent) {
    out.push(`the return (${e.amount}) is above what ${e.destination} sent (${sent})`);
  }
  return out;
}
