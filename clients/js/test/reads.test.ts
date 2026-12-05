import { describe, expect, test } from 'bun:test';
import { address, type Address } from '@solana/kit';
import {
  fetchIncomeInbox,
  fetchIncomeReceiptsForReserve,
  findIncomeInboxAddress,
  findIncomeReceiptPda,
  getIncomeReceiptEncoder,
  getIncomeReceiptDecoder,
  getIncomeReceiptSize,
  INCOME_RECEIPT_DISCRIMINATOR,
  TOKEN_PROGRAM_ADDRESS,
  fetchGuaranteesForReserve,
  fetchClaimFilingsForGuarantee,
  fetchReserve,
  findClaimFilingPda,
  findFeeReceiptPda,
  findGuaranteePda,
  findRedeemRequestPda,
  findDepositRequestPda,
  findReserveAddresses,
  getDepositQueuePosition,
  getGuaranteeDecoder,
  getGuaranteeEncoder,
  getGuaranteeSize,
  GUARANTEE_DISCRIMINATOR,
  getClaimFilingDecoder,
  getClaimFilingEncoder,
  getClaimFilingSize,
  CLAIM_FILING_DISCRIMINATOR,
  getRedeemQueuePosition,
  DEPOSIT_CANCELLED,
  DEPOSIT_FULFILLED,
  DEPOSIT_PENDING,
  REDEEM_CANCELLED,
  REDEEM_FILLED,
  REDEEM_PENDING,
  isParked,
  isQueued,
  getRedeemRequestDecoder,
  getRedeemRequestEncoder,
  getRedeemRequestSize,
  REDEEM_REQUEST_DISCRIMINATOR,
  getDepositRequestDecoder,
  getDepositRequestEncoder,
  getDepositRequestSize,
  DEPOSIT_REQUEST_DISCRIMINATOR,
  fetchLiveDepositRequests,
  fetchLiveRedeemRequests,
} from '../src';
import { blankConfig, blankState, encodeConfig, encodeState, FakeRpc } from './fakes';

const MINT = address('So11111111111111111111111111111111111111112');

function blank<T>(size: number, disc: Uint8Array, decode: (b: Uint8Array) => T): T {
  const b = new Uint8Array(size);
  b.set(disc);
  return decode(b);
}

async function setup() {
  const rpc = new FakeRpc();
  const a = await findReserveAddresses(MINT);
  const config = { ...blankConfig(), version: 1, reserveMint: MINT, coverageRatioBps: 10_000 };
  const state = {
    ...blankState(),
    version: 1,
    brsBalance: 10_000n,
    remainingCoverTotal: 4_000n,
    redeemHead: 0n,
    nextRedeemSeq: 4n,
    depositHead: 1n,
    nextDepositSeq: 3n,
  };
  rpc.set(a.config, encodeConfig(config));
  rpc.set(a.state, encodeState(state));
  return { rpc, a };
}

describe('fetchReserve', () => {
  test('decodes config and state and derives the coverage snapshot', async () => {
    const { rpc, a } = await setup();
    const r = await fetchReserve(rpc as never, MINT);
    expect(r.addresses.config).toBe(a.config);
    expect(r.config.data.reserveMint).toBe(MINT);
    expect(r.state.data.brsBalance).toBe(10_000n);
    expect(r.coverage.surplus).toBe(6_000n);
    expect(r.coverage.freeCapital).toBe(6_000n);
  });

  test('throws when the reserve is not initialized', async () => {
    const rpc = new FakeRpc();
    expect(fetchReserve(rpc as never, MINT)).rejects.toThrow();
  });
});

describe('guarantees and claim filings', () => {
  test('lists only this reserve’s guarantees and a guarantee’s filings', async () => {
    const { rpc, a } = await setup();
    const mk = (id: number) => ({
      ...blank(getGuaranteeSize(), GUARANTEE_DISCRIMINATOR as Uint8Array, (b) =>
        getGuaranteeDecoder().decode(b),
      ),
      version: 1,
      id: new Uint8Array(32).fill(id),
    });
    const [g1] = await findGuaranteePda({ config: a.config, id: new Uint8Array(32).fill(1) });
    const [g2] = await findGuaranteePda({ config: a.config, id: new Uint8Array(32).fill(2) });
    rpc.set(g1, getGuaranteeEncoder().encode(mk(1)) as Uint8Array);
    rpc.set(g2, getGuaranteeEncoder().encode(mk(2)) as Uint8Array);
    // Same id under another reserve's config: not ours.
    const other = await findReserveAddresses(address('11111111111111111111111111111112'));
    const [g3] = await findGuaranteePda({ config: other.config, id: new Uint8Array(32).fill(3) });
    rpc.set(g3, getGuaranteeEncoder().encode(mk(3)) as Uint8Array);

    const gs = await fetchGuaranteesForReserve(rpc as never, a.config);
    expect(gs.map((g) => g.address).sort()).toEqual([g1, g2].sort());

    const notice = new Uint8Array(32).fill(9);
    const [p1] = await findClaimFilingPda({ guarantee: g1, noticeRefHash: notice });
    const filing = {
      ...blank(getClaimFilingSize(), CLAIM_FILING_DISCRIMINATOR as Uint8Array, (b) =>
        getClaimFilingDecoder().decode(b),
      ),
      version: 1,
      guarantee: g1,
      noticeRefHash: notice,
      status: 1,
      paidAmount: 42n,
    };
    rpc.set(p1, getClaimFilingEncoder().encode(filing) as Uint8Array);
    const ps = await fetchClaimFilingsForGuarantee(rpc as never, g1);
    expect(ps.map((p) => p.address)).toEqual([p1]);
    expect(ps[0]!.data.paidAmount).toBe(42n);
    expect(await fetchClaimFilingsForGuarantee(rpc as never, g2)).toEqual([]);
  });
});

describe('queue positions', () => {
  async function putRedeem(rpc: FakeRpc, config: Address, seq: bigint, shares: bigint, status: number) {
    const [addr] = await findRedeemRequestPda({ config, seq });
    const r = {
      ...blank(getRedeemRequestSize(), REDEEM_REQUEST_DISCRIMINATOR as Uint8Array, (b) =>
        getRedeemRequestDecoder().decode(b),
      ),
      version: 1,
      seq,
      shares,
      status,
    };
    rpc.set(addr, getRedeemRequestEncoder().encode(r) as Uint8Array);
  }

  test('redeem: counts open requests and shares ahead, skipping dead seqs', async () => {
    const { rpc, a } = await setup();
    await putRedeem(rpc, a.config, 0n, 100n, 0); // open
    // seq 1 closed (no account)
    await putRedeem(rpc, a.config, 2n, 80n, 1); // filled: dead
    await putRedeem(rpc, a.config, 3n, 50n, 0); // ours
    const p = await getRedeemQueuePosition(rpc as never, a.config, 3n);
    expect(p).toEqual({ seq: 3n, head: 0n, isHead: false, requestsAhead: 1, amountAhead: 100n, open: true });
    const h = await getRedeemQueuePosition(rpc as never, a.config, 0n);
    expect(h.isHead).toBe(true);
    expect(h.requestsAhead).toBe(0);
  });

  test('redeem: a request parked by the admin is dead for the queue (ADR 0030)', async () => {
    const { rpc, a } = await setup();
    await putRedeem(rpc, a.config, 0n, 100n, REDEEM_CANCELLED); // parked: dead
    await putRedeem(rpc, a.config, 1n, 50n, REDEEM_PENDING); // ours
    const p = await getRedeemQueuePosition(rpc as never, a.config, 1n);
    expect(p).toEqual({ seq: 1n, head: 0n, isHead: true, requestsAhead: 0, amountAhead: 0n, open: true });
    const parked = await getRedeemQueuePosition(rpc as never, a.config, 0n);
    expect(parked.open).toBe(false);
  });

  test('request status helpers', () => {
    expect([DEPOSIT_PENDING, DEPOSIT_FULFILLED, DEPOSIT_CANCELLED]).toEqual([0, 1, 2]);
    expect([REDEEM_PENDING, REDEEM_FILLED, REDEEM_CANCELLED]).toEqual([0, 1, 2]);
    expect(isQueued({ status: REDEEM_PENDING })).toBe(true);
    expect(isQueued({ status: REDEEM_CANCELLED })).toBe(false);
    expect(isParked({ status: DEPOSIT_CANCELLED })).toBe(true);
    expect(isParked({ status: DEPOSIT_FULFILLED })).toBe(false);
  });

  // #150: a closed request PDA is system-owned; anyone can fund it with lamports.
  const SYSTEM = address('11111111111111111111111111111111');

  test('redeem: a lamport-funded closed PDA in the queue window is skipped as closed (#150)', async () => {
    const { rpc, a } = await setup();
    const [closed] = await findRedeemRequestPda({ config: a.config, seq: 0n });
    rpc.set(closed, new Uint8Array(0), SYSTEM);
    await putRedeem(rpc, a.config, 1n, 50n, REDEEM_PENDING);
    const p = await getRedeemQueuePosition(rpc as never, a.config, 1n);
    expect(p).toEqual({ seq: 1n, head: 0n, isHead: true, requestsAhead: 0, amountAhead: 0n, open: true });
    expect((await getRedeemQueuePosition(rpc as never, a.config, 0n)).open).toBe(false);
    const [open] = await findRedeemRequestPda({ config: a.config, seq: 1n });
    const rows = await fetchLiveRedeemRequests(rpc as never, [closed, open]);
    expect(rows.map((r) => r.exists)).toEqual([false, true]);
  });

  test('deposit: closed PDAs, system-owned or not ours, read as closed (#150)', async () => {
    const { rpc, a } = await setup();
    const [funded] = await findDepositRequestPda({ config: a.config, seq: 1n });
    rpc.set(funded, new Uint8Array(0), SYSTEM);
    const [foreign] = await findDepositRequestPda({ config: a.config, seq: 2n });
    const d = blank(getDepositRequestSize(), DEPOSIT_REQUEST_DISCRIMINATOR as Uint8Array, (b) => getDepositRequestDecoder().decode(b));
    rpc.set(foreign, getDepositRequestEncoder().encode({ ...d, assets: 5n }) as Uint8Array, SYSTEM);
    const rows = await fetchLiveDepositRequests(rpc as never, [funded, foreign]);
    expect(rows).toEqual([{ exists: false, address: funded }, { exists: false, address: foreign }]);
    const p = await getDepositQueuePosition(rpc as never, a.config, 2n);
    expect(p.open).toBe(false);
  });

  test('redeem: a seq past the queue end is not open', async () => {
    const { rpc, a } = await setup();
    const p = await getRedeemQueuePosition(rpc as never, a.config, 9n);
    expect(p.open).toBe(false);
  });

  test('deposit: counts pending requests and assets ahead', async () => {
    const { rpc, a } = await setup();
    for (const [seq, assets, status] of [
      [1n, 700n, 0],
      [2n, 300n, 0],
    ] as const) {
      const [addr] = await findDepositRequestPda({ config: a.config, seq });
      const d = {
        ...blank(getDepositRequestSize(), DEPOSIT_REQUEST_DISCRIMINATOR as Uint8Array, (b) =>
          getDepositRequestDecoder().decode(b),
        ),
        version: 1,
        seq,
        assets,
        status,
      };
      rpc.set(addr, getDepositRequestEncoder().encode(d) as Uint8Array);
    }
    const p = await getDepositQueuePosition(rpc as never, a.config, 2n);
    expect(p).toEqual({ seq: 2n, head: 1n, isHead: false, requestsAhead: 1, amountAhead: 700n, open: true });
  });
});

describe('issuer income (ADR 0017)', () => {
  test('reads the inbox balance, and reports a missing inbox', async () => {
    const { rpc, a } = await setup();
    const config = { reserveMint: MINT, reserveTokenProgram: TOKEN_PROGRAM_ADDRESS };
    const r = { vaultAuthority: a.vaultAuthority, config };
    const inboxAddress = await findIncomeInboxAddress({
      vaultAuthority: a.vaultAuthority,
      reserveMint: MINT,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    });
    expect(await fetchIncomeInbox(rpc as never, r)).toEqual({
      address: inboxAddress,
      exists: false,
      amount: 0n,
    });
    // An SPL token account (165 bytes) holding 1,234.5 BRS.
    const acc = new Uint8Array(165);
    new DataView(acc.buffer).setBigUint64(64, 1_234_500_000n, true);
    rpc.set(inboxAddress, acc, TOKEN_PROGRAM_ADDRESS);
    const inbox = await fetchIncomeInbox(rpc as never, r);
    expect(inbox.exists).toBe(true);
    expect(inbox.amount).toBe(1_234_500_000n);
  });

  test('lists only this reserve’s income receipts, newest first', async () => {
    const { rpc, a } = await setup();
    const mk = (fill: number, slot: bigint) => ({
      ...blank(getIncomeReceiptSize(), INCOME_RECEIPT_DISCRIMINATOR as Uint8Array, (b) =>
        getIncomeReceiptDecoder().decode(b),
      ),
      version: 1,
      refHash: new Uint8Array(32).fill(fill),
      period: 202_610,
      gross: 1_000n,
      net: 1_000n,
      slot,
    });
    const [r1] = await findIncomeReceiptPda({ config: a.config, incomeRefHash: new Uint8Array(32).fill(1) });
    const [r2] = await findIncomeReceiptPda({ config: a.config, incomeRefHash: new Uint8Array(32).fill(2) });
    rpc.set(r1, getIncomeReceiptEncoder().encode(mk(1, 5n)) as Uint8Array);
    rpc.set(r2, getIncomeReceiptEncoder().encode(mk(2, 9n)) as Uint8Array);
    const other = await findReserveAddresses(address('11111111111111111111111111111112'));
    const [r3] = await findIncomeReceiptPda({ config: other.config, incomeRefHash: new Uint8Array(32).fill(3) });
    rpc.set(r3, getIncomeReceiptEncoder().encode(mk(3, 7n)) as Uint8Array);

    // A fee receipt (kind 1) under the "fee" seed counts too (ADR 0019).
    const [r4] = await findFeeReceiptPda({ config: a.config, invoiceRefHash: new Uint8Array(32).fill(4) });
    rpc.set(r4, getIncomeReceiptEncoder().encode({ ...mk(4, 3n), kind: 1, period: 0 }) as Uint8Array);
    // A kind-0 receipt at the fee address is not this reserve's.
    const [r5] = await findFeeReceiptPda({ config: a.config, invoiceRefHash: new Uint8Array(32).fill(5) });
    rpc.set(r5, getIncomeReceiptEncoder().encode(mk(5, 4n)) as Uint8Array);

    const rs = await fetchIncomeReceiptsForReserve(rpc as never, a.config);
    expect(rs.map((r) => r.address)).toEqual([r2, r1, r4]);
    expect(rs[0]!.data.period).toBe(202_610);
  });
});
