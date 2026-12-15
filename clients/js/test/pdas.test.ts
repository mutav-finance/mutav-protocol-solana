import { describe, expect, test } from 'bun:test';
import { AccountRole, address, getAddressEncoder, getProgramDerivedAddress, type Address } from '@solana/kit';
import {
  adjustmentPda,
  bookPda,
  filingPda,
  findDepositRequestPda,
  findFeeReceiptPda,
  findIncomeInboxAddress,
  findIncomeReceiptPda,
  findRedeemRequestPda,
  findReserveAddresses,
  guaranteePda,
  MUTAV_PROGRAM_ADDRESS,
  productPda,
  protocolPda,
  reservePda,
  TOKEN_PROGRAM_ADDRESS,
  externalSlotPda,
  operatorKeyPda,
  withExternalSlot,
  withOperatorKeyMarkers,
  withPendingExternalSlot,
  type PendingParam,
} from '../src';
import { unhex, vectors } from './vectors';

const { inputs, expected, programAddress } = vectors.pdas;

describe('PDA derivation matches the program', () => {
  test('program address', () => {
    expect(MUTAV_PROGRAM_ADDRESS).toBe(programAddress);
  });

  test('reserve-level addresses', async () => {
    const a = await findReserveAddresses(inputs.reserveIndex, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(a).toEqual({
      config: expected.config,
      state: expected.state,
      vaultAuthority: expected.vaultAuthority,
      shareMint: expected.shareMint,
      reserve: expected.reserve,
      pendingDeposits: expected.pendingDeposits,
      pendingRedemptions: expected.pendingRedemptions,
      claims: expected.claims,
      unsolicited: expected.unsolicited,
      lockedShares: expected.lockedShares,
      eventAuthority: expected.eventAuthority,
      protocol: expected.protocol,
    });
    expect(await reservePda(inputs.reserveIndex, { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.config);
    expect(await protocolPda({ programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.protocol);
  });

  test('layout records (ADR 0036)', async () => {
    const reserve = address(expected.config);
    const k = unhex(inputs.agencyKey);
    const g = await guaranteePda(reserve, k, inputs.agencySeq, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(g).toBe(expected.guarantee);
    expect(await bookPda(reserve, k, { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.book);
    expect(await productPda(inputs.productId, inputs.productVersion, { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.product);
    expect(await adjustmentPda(g, { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.adjustment);
    expect(
      await filingPda({
        reserveConfig: reserve,
        agencyKey: k,
        agencySeq: inputs.agencySeq,
        noticeRefHash: unhex(inputs.noticeRefHash),
      }, { programAddress: MUTAV_PROGRAM_ADDRESS }),
    ).toBe(expected.claimFiling);
  });

  test('per-reserve records', async () => {
    const config = address(expected.config);
    const seq = BigInt(inputs.seq);
    expect(
      (await findFeeReceiptPda({ reserveConfig: config, invoiceRefHash: unhex(inputs.invoiceRefHash) }))[0],
    ).toBe(expected.feeReceipt);
    expect((await findDepositRequestPda({ config, seq }, { programAddress: MUTAV_PROGRAM_ADDRESS }))[0]).toBe(expected.depositRequest);
    expect((await findRedeemRequestPda({ config, seq }, { programAddress: MUTAV_PROGRAM_ADDRESS }))[0]).toBe(expected.redeemRequest);
  });

  test('operator-key marker (audit #5 AV-P2-2)', async () => {
    expect(await operatorKeyPda(address(inputs.owner), { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(expected.operatorKey);
  });

  test('income receipt and income inbox (ADR 0017)', async () => {
    const config = address(expected.config);
    expect(
      (await findIncomeReceiptPda({ reserveConfig: config, incomeRefHash: unhex(inputs.incomeRefHash) }))[0],
    ).toBe(expected.incomeReceipt);
    expect(
      await findIncomeInboxAddress({
        vaultAuthority: address(expected.vaultAuthority),
        reserveMint: address(inputs.reserveMint),
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      }),
    ).toBe(expected.incomeInbox);
  });

  test('argument ranges', async () => {
    const config = address(expected.config);
    expect(findRedeemRequestPda({ config, seq: -1n }, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(RangeError);
    expect(reservePda(-1, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(RangeError);
    expect(reservePda(2 ** 32, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(RangeError);
    expect(bookPda(config, new Uint8Array(15), { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(RangeError);
    expect(guaranteePda(config, new Uint8Array(16), 1.5, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(RangeError);
  });
});

describe('withOperatorKeyMarkers (audit #5 AV-P2-2)', () => {
  test("appends each set key's marker read-only, in order; skips empty slots", async () => {
    const head: { address: Address; role: AccountRole } = { address: address('11111111111111111111111111111112'), role: AccountRole.WRITABLE };
    const ix = { programAddress: MUTAV_PROGRAM_ADDRESS, accounts: [head] as { address: Address; role: AccountRole }[], data: new Uint8Array([1]) };
    const [k1, k2] = [address('Stake11111111111111111111111111111111111111'), address('Vote111111111111111111111111111111111111111')];
    const out = await withOperatorKeyMarkers(ix, [k1, address('11111111111111111111111111111111'), k2], { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(out.accounts).toEqual([head, ...(await Promise.all([k1, k2].map((k) => operatorKeyPda(k, { programAddress: MUTAV_PROGRAM_ADDRESS })))).map((a) => ({ address: a, role: AccountRole.READONLY }))]);
    expect(out.data).toBe(ix.data);
    const [want] = await getProgramDerivedAddress({ programAddress: MUTAV_PROGRAM_ADDRESS, seeds: [new TextEncoder().encode('operator_key'), getAddressEncoder().encode(k1)] });
    expect(await operatorKeyPda(k1, { programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(want);
  });
});

describe('the external slot as a remaining account (ADR 0043)', () => {
  const o = { programAddress: MUTAV_PROGRAM_ADDRESS };
  const reserve = address(expected.config);
  const ix = { programAddress: MUTAV_PROGRAM_ADDRESS, accounts: [] as { address: Address; role: AccountRole }[] };

  test('the address', async () => {
    const enc = new TextEncoder();
    const [want] = await getProgramDerivedAddress({ programAddress: MUTAV_PROGRAM_ADDRESS, seeds: [enc.encode('asset_state'), getAddressEncoder().encode(reserve), enc.encode('external')] });
    expect(await externalSlotPda(reserve, o)).toBe(want);
  });

  test('a gate takes it read-only, only on a reserve with a slot', async () => {
    expect(await withExternalSlot(ix, { address: reserve, adapterCount: 0 }, o)).toBe(ix);
    expect((await withExternalSlot(ix, { address: reserve, adapterCount: 1 }, o)).accounts).toEqual([{ address: await externalSlotPda(reserve, o), role: AccountRole.READONLY }]);
  });

  test('a config change takes it writable, only with a param for it', async () => {
    const other: PendingParam = { __kind: 'Reserve', fields: [{ __kind: 'MaxHeldBps', fields: [1] }] };
    expect(await withPendingExternalSlot(ix, reserve, [other], o)).toBe(ix);
    for (const p of [
      { __kind: 'ExternalGain', amount: 1n, attestationHash: new Uint8Array(32) },
      { __kind: 'ExternalBounds', fields: [{ capBps: 1, haircutBps: 0, maxAgeSecs: 1, raisePeriodSecs: 0, maxRaisePerPeriod: 0n }] },
      { __kind: 'ExternalMarkdown', from: 2, to: 1 },
    ] satisfies PendingParam[]) {
      expect((await withPendingExternalSlot(ix, reserve, [other, p], o)).accounts).toEqual([{ address: await externalSlotPda(reserve, o), role: AccountRole.WRITABLE }]);
    }
  });
});
