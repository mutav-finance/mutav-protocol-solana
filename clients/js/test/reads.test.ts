import { describe, expect, test } from 'bun:test';
import { address, getAddressEncoder, type Address } from '@solana/kit';
import {
  MUTAV_PROGRAM_ADDRESS,
  AGENCY_BOOK_DISCRIMINATOR,
  untrackedSurplus,
  bookPda,
  fetchIncomeInbox,
  findIncomeInboxAddress,
  TOKEN_PROGRAM_ADDRESS,
  fetchClaimFilingsForGuarantee,
  fetchReserve,
  filingPda,
  findRedeemRequestPda,
  findDepositRequestPda,
  findReserveAddresses,
  getAgencyBookDecoder,
  getAgencyBookEncoder,
  getAgencyBookSize,
  getDepositQueuePosition,
  getGuaranteeDecoder,
  getGuaranteeEncoder,
  getGuaranteeSize,
  GUARANTEE_CLOSED,
  GUARANTEE_DISCRIMINATOR,
  guaranteePda,
  getClaimFilingDecoder,
  getClaimFilingEncoder,
  getClaimFilingSize,
  CLAIM_FILING_DISCRIMINATOR,
  getRedeemQueuePosition,
  listGuaranteesByBook,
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
  verifyAgencyBook,
  type AgencyBook,
  type Guarantee,
  type VaultState,
} from '../src';
import { blankConfig, blankState, encodeConfig, encodeState, FakeRpc } from './fakes';

const MINT = address('So11111111111111111111111111111111111111112');
const INDEX = 0;

function blank<T>(size: number, disc: Uint8Array, decode: (b: Uint8Array) => T): T {
  const b = new Uint8Array(size);
  b.set(disc);
  return decode(b);
}

const baseState = (): VaultState => ({
  ...blankState(),
  version: 1,
  brsBalance: 10_000n,
  remainingCoverTotal: 4_000n,
  redeemHead: 0n,
  nextRedeemSeq: 4n,
  depositHead: 1n,
  nextDepositSeq: 3n,
});

async function setup() {
  const rpc = new FakeRpc();
  const a = await findReserveAddresses(INDEX, { programAddress: MUTAV_PROGRAM_ADDRESS });
  const config = { ...blankConfig(), version: 1, reserveMint: MINT, coverageRatioBps: 10_000 };
  rpc.set(a.config, encodeConfig(config));
  rpc.set(a.state, encodeState(baseState()));
  return { rpc, a };
}

describe('fetchReserve', () => {
  test('decodes config and state and derives the coverage snapshot', async () => {
    const { rpc, a } = await setup();
    const r = await fetchReserve(rpc as never, INDEX, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.addresses.config).toBe(a.config);
    expect(r.config.data.reserveMint).toBe(MINT);
    expect(r.state.data.brsBalance).toBe(10_000n);
    expect(r.coverage.surplus).toBe(6_000n);
    expect(r.coverage.freeCapital).toBe(6_000n);
  });

  test('throws when the reserve is not initialized', async () => {
    const rpc = new FakeRpc();
    expect(fetchReserve(rpc as never, INDEX, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow();
  });
});

const KEY = new Uint8Array(16).fill(5);

const guarantee = (agencySeq: number, legs: [bigint, bigint, bigint][], status = 0): Guarantee => ({
  ...blank(getGuaranteeSize(), GUARANTEE_DISCRIMINATOR as Uint8Array, (b) => getGuaranteeDecoder().decode(b)),
  version: 1,
  status,
  agencySeq,
  legs: [0, 1, 2, 3].map((i) => {
    const [cover, paid, provision] = legs[i] ?? [0n, 0n, 0n];
    return { cover, paid, provision };
  }),
});

const book = (b: Partial<AgencyBook>): AgencyBook => ({
  ...blank(getAgencyBookSize(), AGENCY_BOOK_DISCRIMINATOR as Uint8Array, (x) => getAgencyBookDecoder().decode(x)),
  version: 1,
  agencyKey: KEY,
  ...b,
});

/**
 * One agency: seq 0 live (cover 1,000, paid 200, provision 50 on two legs),
 * seq 1 reclaimed (no account), seq 2 closed but not reclaimed, seq 3 ended
 * (still counted until closed).
 */
async function agency() {
  const { rpc, a } = await setup();
  const put = async (g: Guarantee) =>
    rpc.set(await guaranteePda(a.config, KEY, g.agencySeq, { programAddress: MUTAV_PROGRAM_ADDRESS }), getGuaranteeEncoder().encode(g) as Uint8Array);
  await put(guarantee(0, [[600n, 200n, 50n], [400n, 0n, 0n]]));
  await put(guarantee(2, [[0n, 0n, 0n]], GUARANTEE_CLOSED));
  await put(guarantee(3, [[300n, 0n, 0n]], 3));
  const bookAddr = await bookPda(a.config, KEY, { programAddress: MUTAV_PROGRAM_ADDRESS });
  const setBook = (b: Partial<AgencyBook>) =>
    rpc.set(bookAddr, getAgencyBookEncoder().encode(book({ nextAgencySeq: 4, guaranteeCount: 2, remainingCoverSum: 1_100n, provisionsSum: 50n, ...b })) as Uint8Array);
  setBook({});
  return { rpc, a, setBook };
}

describe('agency verifier (ADR 0036 §5)', () => {
  test('lists a book range by seq; a missing seq is a reclaimed record', async () => {
    const { rpc, a } = await agency();
    const rs = await listGuaranteesByBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY, from: 0, to: 4 }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(rs.map((r) => [r.agencySeq, r.guarantee?.status ?? null])).toEqual([
      [0, 0],
      [1, null],
      [2, GUARANTEE_CLOSED],
      [3, 3],
    ]);
    expect(rs[1]!.address).toBe(await guaranteePda(a.config, KEY, 1, { programAddress: MUTAV_PROGRAM_ADDRESS }));
  });

  test('reads in getMultipleAccounts chunks of 100', async () => {
    const { rpc, a } = await setup();
    const sizes: number[] = [];
    const orig = rpc.getMultipleAccounts.bind(rpc);
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      sizes.push(addrs.length);
      return orig(addrs);
    };
    await listGuaranteesByBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY, from: 0, to: 250 }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(sizes).toEqual([100, 100, 50]);
  });

  test('a consistent book passes every assertion', async () => {
    const { rpc, a } = await agency();
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY, expectedCount: 4 }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.failures).toEqual([]);
    expect(r.ok).toBe(true);
    expect(r.reclaimed).toEqual([1]);
    expect(r.records.length).toBe(4);
  });

  test('each mismatch is reported', async () => {
    const { rpc, a, setBook } = await agency();
    setBook({ guaranteeCount: 3, remainingCoverSum: 1n, provisionsSum: 2n });
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY, expectedCount: 5 }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.ok).toBe(false);
    expect(r.failures).toEqual([
      'live records 2 != guarantee_count 3',
      'Σ remaining cover 1100 != remaining_cover_sum 1',
      'Σ provisions 50 != provisions_sum 2',
      'next_agency_seq 4 != expected 5',
    ]);
  });

  test('an RPC that drops a live account is caught', async () => {
    const { rpc, a } = await agency();
    rpc.accounts.delete(await guaranteePda(a.config, KEY, 3, { programAddress: MUTAV_PROGRAM_ADDRESS }));
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.ok).toBe(false);
    expect(r.failures[0]).toBe('live records 1 != guarantee_count 2');
  });

  test('an account not owned by MUTAV at a guarantee address throws', async () => {
    const { rpc, a } = await agency();
    const g = await guaranteePda(a.config, KEY, 0, { programAddress: MUTAV_PROGRAM_ADDRESS });
    rpc.set(g, rpc.accounts.get(g)!.data, TOKEN_PROGRAM_ADDRESS);
    expect(verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow();
  });

  test('a reserve that moves elsewhere does not block the check (audit #5 C-R3-1)', async () => {
    const { rpc, a } = await agency();
    let calls = 0;
    const orig = rpc.getMultipleAccounts.bind(rpc);
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs[0] === a.state) rpc.set(a.state, encodeState({ ...baseState(), eventSeq: BigInt(++calls) }));
      return orig(addrs);
    };
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.ok).toBe(true);
    expect(r.eventSeq).toBe(1n);
  });

  test('re-reads while the book moves, and gives up after the attempt limit', async () => {
    const { rpc, a, setBook } = await agency();
    let n = 0;
    const orig = rpc.getMultipleAccounts.bind(rpc);
    // The book changes between the first head and the second, twice.
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs[0] === a.state && n++ < 3) setBook({ claimsFiledCount: n });
      return orig(addrs);
    };
    expect((await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).ok).toBe(true);
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs[0] === a.state) setBook({ claimsFiledCount: ++n });
      return orig(addrs);
    };
    expect(verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(/kept moving/);
  });

  test('a failure under a moved event_seq is re-read; a lasting one is reported', async () => {
    const { rpc, a } = await agency();
    const g3 = await guaranteePda(a.config, KEY, 3, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const real = rpc.accounts.get(g3)!;
    let calls = 0;
    const orig = rpc.getMultipleAccounts.bind(rpc);
    // Attempt 1: seq 3 reads as gone while event_seq moves (a write undone in between); attempt 2 is quiet.
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      calls++;
      if (addrs[0] === a.state) rpc.set(a.state, encodeState({ ...baseState(), eventSeq: calls < 3 ? BigInt(calls) : 9n }));
      if (calls === 2) rpc.accounts.delete(g3);
      else rpc.accounts.set(g3, real);
      return orig(addrs);
    };
    expect((await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).ok).toBe(true);
    rpc.accounts.delete(g3);
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs[0] === a.state) rpc.set(a.state, encodeState({ ...baseState(), eventSeq: BigInt(++calls) }));
      return orig(addrs);
    };
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.failures[0]).toBe('live records 1 != guarantee_count 2');
  });

  test('passes the commitment and a rising minContextSlot; a response from before the first read is a retry (audit #5 C-R3-1, C-R3-2)', async () => {
    const { rpc, a } = await agency();
    const seen: { commitment?: string; minContextSlot?: bigint }[] = [];
    const slots = [10n, 12n, 13n];
    rpc.getMultipleAccounts = ((addrs: Address[], cfg: { commitment?: string; minContextSlot?: bigint }) => {
      seen.push({ commitment: cfg.commitment, minContextSlot: cfg.minContextSlot });
      const slot = slots[seen.length - 1] ?? 20n;
      return { send: async () => ({ context: { slot }, value: addrs.map((x) => (rpc as unknown as { info(a: string): unknown }).info(x)) }) };
    }) as never;
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS, commitment: 'confirmed' });
    expect(r.ok).toBe(true);
    expect(seen).toEqual([
      { commitment: 'confirmed', minContextSlot: undefined },
      { commitment: 'confirmed', minContextSlot: 10n },
      { commitment: 'confirmed', minContextSlot: 12n },
    ]);
    // A record chunk older than the first head read is refused and the read retried.
    seen.length = 0;
    slots.splice(0, 3, 10n, 9n, 13n, 14n, 15n, 16n);
    expect((await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).ok).toBe(true);
    expect(seen.length).toBe(6);
  });

  test('the book is key 0 of every record chunk; a chunk whose copy differs is a retry (audit #5 C-R3-1)', async () => {
    const { rpc, a, setBook } = await agency();
    const book = await bookPda(a.config, KEY, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const orig = rpc.getMultipleAccounts.bind(rpc);
    const chunks: Address[][] = [];
    let moved = 0;
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs[0] === book) {
        chunks.push(addrs);
        // The first record chunk sees another book (a write, then its exact undo before the second head).
        if (moved++ === 0) {
          setBook({ claimsFiledCount: 7 });
          const r = orig(addrs);
          return { send: async () => { const out = await r.send(); setBook({}); return out; } };
        }
      }
      return orig(addrs);
    };
    const r = await verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(r.ok).toBe(true);
    expect(chunks.length).toBe(2);
    expect(chunks[0]!.length).toBe(5);
  });

  test('a missing book throws', async () => {
    const { rpc, a } = await setup();
    expect(verifyAgencyBook(rpc as never, { reserveConfig: a.config, agencyKey: KEY }, { programAddress: MUTAV_PROGRAM_ADDRESS })).rejects.toThrow(/agency book/);
  });
});

describe('claim filings', () => {
  test('lists a guarantee’s filings by the guarantee field', async () => {
    const { rpc, a } = await setup();
    const g1 = await guaranteePda(a.config, KEY, 0, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const g2 = await guaranteePda(a.config, KEY, 1, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const notice = new Uint8Array(32).fill(9);
    const p1 = await filingPda({ reserveConfig: a.config, agencyKey: KEY, agencySeq: 0, noticeRefHash: notice }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const filing = {
      ...blank(getClaimFilingSize(), CLAIM_FILING_DISCRIMINATOR as Uint8Array, (b) =>
        getClaimFilingDecoder().decode(b),
      ),
      version: 1,
      guarantee: g1,
      noticeRefHash: notice,
      status: 1,
      approvedAmount: 42n,
    };
    rpc.set(p1, getClaimFilingEncoder().encode(filing) as Uint8Array);
    const ps = await fetchClaimFilingsForGuarantee(rpc as never, g1, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(ps.map((p) => p.address)).toEqual([p1]);
    expect(ps[0]!.data.approvedAmount).toBe(42n);
    expect(await fetchClaimFilingsForGuarantee(rpc as never, g2, { programAddress: MUTAV_PROGRAM_ADDRESS })).toEqual([]);
  });
});

describe('request layout (187 B, reserve_config after bump)', () => {
  test('both requests are 187 bytes with reserveConfig at offset 10', () => {
    const rc = address('11111111111111111111111111111112');
    const rcBytes = Array.from(getAddressEncoder().encode(rc));
    const d = blank(getDepositRequestSize(), DEPOSIT_REQUEST_DISCRIMINATOR as Uint8Array, (b) => getDepositRequestDecoder().decode(b));
    const r = blank(getRedeemRequestSize(), REDEEM_REQUEST_DISCRIMINATOR as Uint8Array, (b) => getRedeemRequestDecoder().decode(b));
    const dBytes = getDepositRequestEncoder().encode({ ...d, reserveConfig: rc });
    const rBytes = getRedeemRequestEncoder().encode({ ...r, reserveConfig: rc });
    expect([getDepositRequestSize(), getRedeemRequestSize(), dBytes.length, rBytes.length]).toEqual([187, 187, 187, 187]);
    expect(Array.from(dBytes.slice(10, 42))).toEqual(rcBytes);
    expect(Array.from(rBytes.slice(10, 42))).toEqual(rcBytes);
  });
});

describe('queue positions', () => {
  async function putRedeem(rpc: FakeRpc, config: Address, seq: bigint, shares: bigint, status: number) {
    const [addr] = await findRedeemRequestPda({ config, seq }, { programAddress: MUTAV_PROGRAM_ADDRESS });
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
    const p = await getRedeemQueuePosition(rpc as never, a.config, 3n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(p).toEqual({ seq: 3n, head: 0n, isHead: false, requestsAhead: 1, amountAhead: 100n, open: true });
    const h = await getRedeemQueuePosition(rpc as never, a.config, 0n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(h.isHead).toBe(true);
    expect(h.requestsAhead).toBe(0);
  });

  test('redeem: a request parked by the admin is dead for the queue (ADR 0030)', async () => {
    const { rpc, a } = await setup();
    await putRedeem(rpc, a.config, 0n, 100n, REDEEM_CANCELLED); // parked: dead
    await putRedeem(rpc, a.config, 1n, 50n, REDEEM_PENDING); // ours
    const p = await getRedeemQueuePosition(rpc as never, a.config, 1n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(p).toEqual({ seq: 1n, head: 0n, isHead: true, requestsAhead: 0, amountAhead: 0n, open: true });
    const parked = await getRedeemQueuePosition(rpc as never, a.config, 0n, { programAddress: MUTAV_PROGRAM_ADDRESS });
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

  test('reads a long queue in getMultipleAccounts batches of at most 100 (#151)', async () => {
    const { rpc, a } = await setup();
    rpc.set(a.state, encodeState({ ...baseState(), redeemHead: 0n, nextRedeemSeq: 251n }));
    await putRedeem(rpc, a.config, 0n, 100n, REDEEM_PENDING);
    await putRedeem(rpc, a.config, 120n, 30n, REDEEM_PENDING);
    await putRedeem(rpc, a.config, 250n, 50n, REDEEM_PENDING);
    const sizes: number[] = [];
    const real = rpc.getMultipleAccounts.bind(rpc);
    rpc.getMultipleAccounts = (addrs: Address[]) => {
      if (addrs.length > 100) throw new Error(`getMultipleAccounts with ${addrs.length} addresses`);
      sizes.push(addrs.length);
      return real(addrs);
    };
    const p = await getRedeemQueuePosition(rpc as never, a.config, 250n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(sizes.filter((n) => n > 1)).toEqual([100, 100, 51]);
    expect(p).toEqual({ seq: 250n, head: 0n, isHead: false, requestsAhead: 2, amountAhead: 130n, open: true });
  });

  // #150: a closed request PDA is system-owned; anyone can fund it with lamports.
  const SYSTEM = address('11111111111111111111111111111111');

  test('redeem: a lamport-funded closed PDA in the queue window is skipped as closed (#150)', async () => {
    const { rpc, a } = await setup();
    const [closed] = await findRedeemRequestPda({ config: a.config, seq: 0n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    rpc.set(closed, new Uint8Array(0), SYSTEM);
    await putRedeem(rpc, a.config, 1n, 50n, REDEEM_PENDING);
    const p = await getRedeemQueuePosition(rpc as never, a.config, 1n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(p).toEqual({ seq: 1n, head: 0n, isHead: true, requestsAhead: 0, amountAhead: 0n, open: true });
    expect((await getRedeemQueuePosition(rpc as never, a.config, 0n, { programAddress: MUTAV_PROGRAM_ADDRESS })).open).toBe(false);
    const [open] = await findRedeemRequestPda({ config: a.config, seq: 1n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const rows = await fetchLiveRedeemRequests(rpc as never, [closed, open], { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(rows.map((r) => r.exists)).toEqual([false, true]);
  });

  test('deposit: closed PDAs, system-owned or not ours, read as closed (#150)', async () => {
    const { rpc, a } = await setup();
    const [funded] = await findDepositRequestPda({ config: a.config, seq: 1n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    rpc.set(funded, new Uint8Array(0), SYSTEM);
    const [foreign] = await findDepositRequestPda({ config: a.config, seq: 2n }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const d = blank(getDepositRequestSize(), DEPOSIT_REQUEST_DISCRIMINATOR as Uint8Array, (b) => getDepositRequestDecoder().decode(b));
    rpc.set(foreign, getDepositRequestEncoder().encode({ ...d, assets: 5n }) as Uint8Array, SYSTEM);
    const rows = await fetchLiveDepositRequests(rpc as never, [funded, foreign], { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(rows).toEqual([{ exists: false, address: funded }, { exists: false, address: foreign }]);
    const p = await getDepositQueuePosition(rpc as never, a.config, 2n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(p.open).toBe(false);
  });

  test('redeem: a seq past the queue end is not open', async () => {
    const { rpc, a } = await setup();
    const p = await getRedeemQueuePosition(rpc as never, a.config, 9n, { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(p.open).toBe(false);
  });

  test('deposit: counts pending requests and assets ahead', async () => {
    const { rpc, a } = await setup();
    for (const [seq, assets, status] of [
      [1n, 700n, 0],
      [2n, 300n, 0],
    ] as const) {
      const [addr] = await findDepositRequestPda({ config: a.config, seq }, { programAddress: MUTAV_PROGRAM_ADDRESS });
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
    const p = await getDepositQueuePosition(rpc as never, a.config, 2n, { programAddress: MUTAV_PROGRAM_ADDRESS });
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
});

describe('untrackedSurplus (ADR 0024)', () => {
  test('balance above the tracked total, never negative', () => {
    expect(
      untrackedSurplus(
        { brsBalance: 100n, pendingDepositsTotal: 50n, claimableAssetsTotal: 9n },
        { reserve: 107n, pendingDeposits: 50n, claims: 4n },
      ),
    ).toEqual({ reserve: 7n, pendingDeposits: 0n, claims: 0n });
  });
});
