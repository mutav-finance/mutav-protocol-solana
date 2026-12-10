import { describe, expect, test } from 'bun:test';
import { createNoopSigner, type Address } from '@solana/kit';
import { APPROVE_CLAIM_DISCRIMINATOR, filingPda, findReserveAddresses, getApproveClaimInstructionDataDecoder, guaranteePda, type ClaimFiling } from '../../clients/js/src';
import { batchPayloads, composeApproveClaims, COVER_ADJUST_CLAIM_COOLDOWN_SECS, parseClaims, type ApprovalInput } from '../devnet/approve-claims';
import { MAX_APPROVALS_PER_PROPOSAL, SQUADS_APPROVE_BATCH_COMPUTE_UNIT_LIMIT } from '../devnet/lib/compute';
import { parseConfig } from '../devnet/lib/config';
import { decodeInstruction } from '../release/lib/decode';
import { filled } from './fixtures';

const cfg = parseConfig(filled());
const o = { programAddress: cfg.programId };
const CAP = 10_000_000_000n;

/** A filed claim `i` above the cap, on guarantee (key, seq i), as the chain would return it. */
async function claim(i: number, over: Partial<ClaimFiling> = {}, coverAdjustedAt = 0): Promise<ApprovalInput> {
  const agencyKey = 'ab'.repeat(16);
  const key = Uint8Array.from(Buffer.from(agencyKey, 'hex'));
  const { config } = await findReserveAddresses(cfg.reserveIndex, o);
  const noticeRefHash = new Uint8Array(32).fill(i + 1);
  const filing = await filingPda({ reserveConfig: config, agencyKey: key, agencySeq: i, noticeRefHash }, o);
  const data = {
    version: 1, bump: 255, leg: 1, category: 1, status: 0, flags: 0, revision: 2,
    provision: CAP + BigInt(i + 1), approvedAmount: 0n, filedAt: 1_000_000, accruedUntilTs: 0,
    guarantee: await guaranteePda(config, key, i, o), noticeRefHash, settlementHash: new Uint8Array(32), reserved: new Uint8Array(24),
    ...over,
  } as unknown as ClaimFiling;
  return { agencyKey, agencySeq: i, filing, data, coverAdjustedAt };
}

const admin = createNoopSigner(cfg.admin);

describe('approve_claim batches', () => {
  test('one approve_claim per claim: amount = provision, revision = the filing revision', async () => {
    const claims = await Promise.all([0, 1, 2].map((i) => claim(i)));
    const ixs = await composeApproveClaims(cfg, admin, CAP, claims);
    expect(ixs).toHaveLength(3);
    ixs.forEach((ix, i) => {
      expect(Array.from(ix.data!.slice(0, 8))).toEqual(Array.from(APPROVE_CLAIM_DISCRIMINATOR));
      const d = getApproveClaimInstructionDataDecoder().decode(ix.data!);
      expect(d.amount).toBe(CAP + BigInt(i + 1));
      expect(d.expectedRevision).toBe(2);
      expect(d.agencySeq).toBe(i);
      expect(ix.accounts!.find((a) => a.address === claims[i]!.filing)).toBeDefined();
    });
  });

  test('refuses a paid, approved, misaddressed, duplicate or not-needed claim', async () => {
    const run = async (c: ApprovalInput[]) => composeApproveClaims(cfg, admin, CAP, c);
    const c0 = await claim(0);
    await expect(run([await claim(0, { status: 1 })])).rejects.toThrow(/filed, unpaid/);
    await expect(run([await claim(0, { approvedAmount: CAP + 1n })])).rejects.toThrow(/already approved/);
    await expect(run([{ ...c0, filing: (await claim(1)).filing }])).rejects.toThrow(/not the claim filing PDA/);
    await expect(run([{ ...c0, agencySeq: 7 }])).rejects.toThrow(/belongs to guarantee/);
    await expect(run([c0, c0])).rejects.toThrow(/listed twice/);
    await expect(run([await claim(0, { provision: CAP })])).rejects.toThrow(/without an approval/);
  });

  test('within the 60-day cooldown after a cover move, any amount takes an approval', async () => {
    const at = 1_000_000 - COVER_ADJUST_CLAIM_COOLDOWN_SECS + 1;
    expect(await composeApproveClaims(cfg, admin, CAP, [await claim(0, { provision: 5n }, at)])).toHaveLength(1);
    await expect(composeApproveClaims(cfg, admin, CAP, [await claim(0, { provision: 5n }, at - 1)])).rejects.toThrow(/without an approval/);
  });

  test(`packs ${MAX_APPROVALS_PER_PROPOSAL} per proposal, every one decodable by verify-proposal`, async () => {
    const claims = await Promise.all(Array.from({ length: 9 }, (_, i) => claim(i)));
    const ixs = await composeApproveClaims(cfg, admin, CAP, claims);
    const ps = batchPayloads(cfg, ixs);
    expect(ps.map((p) => p.instructions.length)).toEqual([4, 4, 1]);
    expect(ps[2]!.title).toBe('MUTAV: approve_claim ×1 (batch 3 of 3)');
    for (const p of ps) expect(p.executeComputeUnitLimit).toBe(SQUADS_APPROVE_BATCH_COMPUTE_UNIT_LIMIT);
    const decoded = ixs.map((ix) =>
      decodeInstruction(
        {
          programId: ix.programAddress,
          accounts: ix.accounts!.map((a) => ({ address: a.address as Address, signer: a.role >= 2, writable: (a.role & 1) === 1 })),
          data: Uint8Array.from(ix.data!),
        },
        { mutavProgramIds: [cfg.programId] },
      ),
    );
    expect(decoded.map((d) => d.name)).toEqual(Array(9).fill('approve_claim'));
    expect(decoded.map((d) => d.args.amount)).toEqual(claims.map((c) => c.data.provision.toString()));
  });

  test('claims file: 32-hex keys, u32 seqs', () => {
    const a = 'C'.repeat(44);
    expect(parseClaims(JSON.stringify([{ agencyKey: 'AB'.repeat(16), agencySeq: 1, filing: '11111111111111111111111111111111' }]))[0]!.agencyKey).toBe('ab'.repeat(16));
    expect(() => parseClaims('[]')).toThrow(/non-empty/);
    expect(() => parseClaims(JSON.stringify([{ agencyKey: 'ab', agencySeq: 1, filing: a }]))).toThrow(/32 hex/);
    expect(() => parseClaims(JSON.stringify([{ agencyKey: 'ab'.repeat(16), agencySeq: -1, filing: a }]))).toThrow(/u32/);
  });
});
