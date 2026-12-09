import { describe, expect, test } from 'bun:test';
import { getBase58Decoder } from '@solana/kit';
import { RETURN_WINDOW_SECS, returnDestination, returnRefHash, returnTransferProblems, type TransferTransaction } from '../src';

const NOW = 1_800_000_000;
const MINT = 'BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4';
const VAULT = 'HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo';
const SENDER = 'SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf';
const SENDER_TA = 'Stake11111111111111111111111111111111111111';
const RESERVE_TA = 'Vote111111111111111111111111111111111111111';

/** SENDER_TA (owned by SENDER) sends 7 BRS to RESERVE_TA (owned by the vault authority). */
function tokenTx(o: { blockTime?: number; err?: unknown } = {}): TransferTransaction {
  const bal = (i: number, owner: string, amount: string) => ({ accountIndex: i, mint: MINT, owner, uiTokenAmount: { amount } });
  return {
    blockTime: o.blockTime ?? NOW - 86_400,
    meta: {
      err: o.err ?? null,
      preBalances: [5, 1, 1],
      postBalances: [4, 1, 1],
      preTokenBalances: [bal(1, SENDER, '10'), bal(2, VAULT, '0')],
      postTokenBalances: [bal(1, SENDER, '3'), bal(2, VAULT, '7')],
    },
    transaction: { message: { accountKeys: [SENDER, SENDER_TA, RESERVE_TA] } },
  };
}
const token = { mint: MINT, received: [VAULT], nowSecs: NOW };

describe('return_unsolicited transfer check (audit #5 R5T-2)', () => {
  test('ref_hash is sha256 of the 64 signature bytes', async () => {
    const sig = getBase58Decoder().decode(new Uint8Array(64).fill(7));
    const h = await returnRefHash(sig);
    const want = new Uint8Array(await crypto.subtle.digest('SHA-256', new Uint8Array(64).fill(7)));
    expect(h).toEqual(want);
    await expect(returnRefHash(getBase58Decoder().decode(new Uint8Array(32)))).rejects.toThrow('64 bytes');
  });

  test('to the sending token account only, up to what it sent', () => {
    expect(returnTransferProblems(tokenTx(), { ...token, destination: SENDER_TA, amount: 7n })).toEqual([]);
    expect(returnTransferProblems(tokenTx(), { ...token, destination: SENDER_TA, amount: 8n })[0]).toContain('above what');
    // The program's `to` must be a token account: the owner wallet is refused, naming the token account.
    expect(returnTransferProblems(tokenTx(), { ...token, destination: SENDER, amount: 7n })).toEqual([
      `${SENDER} is the owner wallet, not a token account: the return goes to the token account that sent the money (${SENDER_TA})`,
    ]);
    expect(returnTransferProblems(tokenTx(), { ...token, destination: RESERVE_TA, amount: 1n })[0]).toContain('sent nothing');
  });

  test('returnDestination resolves the owner wallet to the token account that sent', () => {
    expect(returnDestination(tokenTx(), SENDER, MINT)).toBe(SENDER_TA);
    expect(returnDestination(tokenTx(), SENDER_TA, MINT)).toBe(SENDER_TA);
    // Another mint, lamports, a burn, a missing transfer, or a receiver: unchanged (the check refuses what is wrong).
    expect(returnDestination(tokenTx(), SENDER, VAULT)).toBe(SENDER);
    expect(returnDestination(tokenTx(), SENDER, undefined)).toBe(SENDER);
    expect(returnDestination(tokenTx(), '', MINT)).toBe('');
    expect(returnDestination(null, SENDER, MINT)).toBe(SENDER);
    expect(returnDestination(tokenTx(), VAULT, MINT)).toBe(VAULT);
  });

  test('refuses an old, failed, missing or unrelated transfer', () => {
    const old = tokenTx({ blockTime: NOW - RETURN_WINDOW_SECS - 1 });
    expect(returnTransferProblems(old, { ...token, destination: SENDER_TA, amount: 1n })[0]).toContain('older than 30 days');
    expect(returnTransferProblems(tokenTx({ err: { x: 1 } }), { ...token, destination: SENDER, amount: 1n })).toEqual(['the transfer transaction failed']);
    expect(returnTransferProblems(null, { ...token, destination: SENDER, amount: 1n })).toEqual(['the transfer transaction was not found']);
    expect(returnTransferProblems(tokenTx(), { ...token, received: [SENDER_TA], destination: SENDER_TA, amount: 1n })[0]).toContain("credited none of the reserve's accounts");
  });

  test('a burn needs no destination or window, only the shares brought in', () => {
    const old = tokenTx({ blockTime: NOW - 400 * 86_400 });
    expect(returnTransferProblems(old, { ...token, destination: '', amount: 7n })).toEqual([]);
    expect(returnTransferProblems(old, { ...token, destination: '', amount: 8n })[0]).toContain('above what the transfer brought in');
  });

  test('lamports: the system account that sent SOL to the source', () => {
    const tx = tokenTx();
    tx.meta!.preBalances = [100, 1, 1];
    tx.meta!.postBalances = [40, 1, 61];
    const l = { received: [RESERVE_TA], nowSecs: NOW };
    expect(returnTransferProblems(tx, { ...l, destination: SENDER, amount: 60n })).toEqual([]);
    expect(returnTransferProblems(tx, { ...l, destination: SENDER, amount: 61n })[0]).toContain('above what');
  });
});
