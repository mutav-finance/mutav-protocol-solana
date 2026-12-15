import { describe, expect, it } from "vitest";
import type { AgencyBook, ClaimFiling, DepositRequest, IncomeReceipt, Guarantee, RedeemRequest } from "@mutav-finance/mutav-protocol-solana";
import { assetsFor } from "@mutav-finance/mutav-protocol-solana";
import { activeRemainingCover, agencyRows, capitalQueue, claimStage, claimsTimeline, closeRefusal, coverageRows, investorRequests, isUnpaid, moneyFlows, bookProblems, reconcileListing, redeemSizeCheck, upgradeAuthorityNote, type GuaranteeRow, type Row } from "../view";
import { BRL, protocol } from "./fixtures";

const b32 = (n: number) => new Uint8Array(32).fill(n);
const KEY = "09".repeat(16);

const leg = (cover: bigint, paid = 0n, provision = 0n) => ({ cover, paid, provision });
const guarantee = (address: string, over: Partial<Guarantee> = {}, agencyKey = KEY): GuaranteeRow => ({
  address,
  agencyKey,
  data: {
    status: 0, openClaims: 0, liveFilings: 0, productId: 1, productVersion: 1, agencySeq: 0, liabilityEndTs: 0, closedAt: 0,
    legs: [leg(9_000n * BRL), leg(3_000n * BRL), leg(0n), leg(0n)],
    ...over,
  } as unknown as Guarantee,
});
const book = (agencyKey: number, over: Partial<AgencyBook>): Row<AgencyBook> => ({
  address: `B${agencyKey}`,
  data: { agencyKey: new Uint8Array(16).fill(agencyKey), guaranteeCount: 0, nextAgencySeq: 0, remainingCoverSum: 0n, provisionsSum: 0n, claimsFiledCount: 0, claimsPaidSum: 0n, ...over } as unknown as AgencyBook,
});

describe("coverage", () => {
  it("computes remaining cover per leg from the leg array and sums live guarantees only", () => {
    const rows = coverageRows([
      guarantee("G1", { legs: [leg(9_000n * BRL, 2_000n * BRL), leg(3_000n * BRL, 0n, 500n * BRL), leg(0n), leg(0n)] }),
      guarantee("G2", { status: 1, agencySeq: 1 }),
    ]);
    expect(rows[0]).toMatchObject({ address: "G1", defaultRemaining: 7_000n * BRL, exitRemaining: 3_000n * BRL, provision: 500n * BRL, active: true, productId: 1, productVersion: 1, id: `${KEY.slice(0, 8)}#0` });
    expect(rows[1]!.active).toBe(false);
    expect(activeRemainingCover(rows)).toBe(10_000n * BRL);
    // ENDING / ENDED / EXHAUSTED still count (their book counts them); only CLOSED does not.
    expect(coverageRows([guarantee("G3", { status: 3 })])[0]!.active).toBe(true);
  });

  it("takes per-agency figures from the agency books, largest exposure first (ADR 0036)", () => {
    const rows = agencyRows([
      book(1, { remainingCoverSum: 12_000n * BRL, guaranteeCount: 1, nextAgencySeq: 1 }),
      book(2, { remainingCoverSum: 23_000n * BRL, guaranteeCount: 2, nextAgencySeq: 3, claimsPaidSum: 1_500n * BRL }),
    ]);
    expect(rows.map((r) => r.agencyId)).toEqual(["02".repeat(16), "01".repeat(16)]);
    expect(rows[0]).toMatchObject({ outstandingCover: 23_000n * BRL, activeGuarantees: 2, claimsPaidTotal: 1_500n * BRL, registered: 3 });
  });

  it("reconciles the lists with the books and the books with VaultState (audit #4 A-7)", () => {
    const g = [guarantee("G1"), guarantee("G2", { status: 1, agencySeq: 1 })];
    const b = [book(9, { guaranteeCount: 1, nextAgencySeq: 2, remainingCoverSum: 12_000n * BRL })];
    const state = { activeGuarantees: 1, remainingCoverTotal: 12_000n * BRL, provisions: 0n, booksOpened: 1 };
    expect(reconcileListing(state, b, g)).toEqual({ complete: true, problems: [] });
    // A book the scan missed, a short list, a truncation: each says so.
    expect(reconcileListing({ ...state, booksOpened: 2 }, b, g).problems).toEqual(["1 agency books read, 2 opened on-chain"]);
    const short = reconcileListing(state, b, [g[1]!]);
    expect(short.complete).toBe(false);
    expect(short.problems[0]).toMatch(/0 of 1 live guarantees listed/);
    expect(reconcileListing({ ...state, remainingCoverTotal: 1n }, b, g).problems[0]).toMatch(/the books sum/);
    expect(reconcileListing(state, b, g, ["list capped at 500 guarantees"]).complete).toBe(false);
    // A one-book page is judged against its book only (audit #5 A-R3-3).
    expect(bookProblems(b, g)).toEqual([]);
    expect(bookProblems(b, [g[1]!])[0]).toMatch(/0 of 1 live guarantees listed/);
  });

  it("closeRefusal mirrors D26: no ACTIVE → RELEASED; VOID only active with nothing paid; RELEASED after the claims tail", () => {
    const p = { claimsTailSecs: 100n };
    const g = (status: number, over: { openClaims?: number; paid?: bigint; liabilityEndTs?: number; endRecordedDay?: number } = {}) => ({
      status,
      openClaims: over.openClaims ?? 0,
      legs: [{ paid: over.paid ?? 0n }],
      liabilityEndTs: over.liabilityEndTs ?? 0,
      // Day -1: the recording floor is 0, so the stated end alone counts.
      endRecordedDay: over.endRecordedDay ?? -1,
    });
    expect(closeRefusal(g(0), 1, p, 1_000n)).toMatch(/never released directly/);
    expect(closeRefusal(g(0), 2, p, 1_000n)).toBeNull();
    expect(closeRefusal(g(0, { paid: 1n }), 2, p, 1_000n)).toMatch(/nothing paid/);
    expect(closeRefusal(g(3), 2, p, 1_000n)).toMatch(/VOID only/);
    expect(closeRefusal(g(4), 1, p, 1_000n)).toBeNull();
    expect(closeRefusal(g(3, { liabilityEndTs: 950 }), 1, p, 1_000n)).toMatch(/claims tail runs until 1050/);
    expect(closeRefusal(g(3, { liabilityEndTs: 899 }), 1, p, 1_000n)).toBeNull();
    expect(closeRefusal(g(2, { liabilityEndTs: 899, openClaims: 1 }), 1, p, 1_000n)).toMatch(/open claim/);
    expect(closeRefusal(g(1), 1, p, 1_000n)).toMatch(/closed already/);
    // Audit #5 L-P1-1: a backdated end's tail starts the day after it was recorded.
    expect(closeRefusal(g(3, { liabilityEndTs: 1, endRecordedDay: 10 }), 1, p, 11n * 86_400n + 100n)).toMatch(/claims tail runs until 950500/);
    expect(closeRefusal(g(3, { liabilityEndTs: 1, endRecordedDay: 10 }), 1, p, 11n * 86_400n + 101n)).toBeNull();
  });
});

describe("claims timeline", () => {
  const filing = (address: string, hash: number, filedAt: number, over: Partial<ClaimFiling> = {}): Row<ClaimFiling> => ({
    address,
    data: {
      guarantee: "G1", leg: 1, category: 1, flags: 0, noticeRefHash: b32(hash), provision: 1_000n * BRL, filedAt, status: 0,
      settlementHash: b32(0), approvedAmount: 0n, approvedAt: 0, revision: 0, ...over,
    } as unknown as ClaimFiling,
  });

  it("reads each stage from the filing; payment times come from ClaimPaid events (ADR 0019, ADR 0036)", () => {
    const rows = claimsTimeline({
      guarantees: [guarantee("G1", { agencySeq: 4 })],
      filings: [
        filing("F1", 1, 400, { status: 3, settlementHash: b32(7), flags: 1 }),
        filing("F2", 2, 900, { status: 1 }),
        filing("F3", 3, 950),
      ],
      claimPayments: [{ signature: "S", ts: 1_000n, agencyKey: KEY, agencySeq: 4, leg: 1, amount: 1_000n * BRL, noticeRefHash: "02".repeat(32) }],
    });
    expect(rows.map((r) => r.filing)).toEqual(["F3", "F2", "F1"]);
    const [f3, f2, f1] = rows;
    expect(f3).toMatchObject({ stage: "filed", amount: null, fileToPay: null, agencyKey: KEY, agencySeq: 4 });
    expect(f2).toMatchObject({ stage: "paid", amount: 1_000n * BRL, paidAt: 1_000n, fileToPay: 100n, pixE2eHash: null });
    expect(f1).toMatchObject({ stage: "settled", paidAt: null, adminPath: true });
    expect(f1!.pixE2eHash).toBe("07".repeat(32));
    expect(f1!.guaranteeId).toBe(`${KEY.slice(0, 8)}#4`);
  });

  it("tells the filings above max_claim_per_call that need the admin's approval, and the approved ones (ADR 0021)", () => {
    const cap = 15_000n * BRL;
    const rows = claimsTimeline(
      {
        guarantees: [guarantee("G1")],
        filings: [
          filing("UNDER", 1, 100, { provision: cap }),
          filing("OVER", 2, 200, { provision: cap + 1n }),
          filing("APPROVED", 3, 300, { provision: 20_000n * BRL, approvedAmount: 20_000n * BRL }),
          filing("PAID", 4, 400, { provision: 20_000n * BRL, approvedAmount: 20_000n * BRL, status: 1 }),
        ],
      },
      cap,
    );
    const by = Object.fromEntries(rows.map((r) => [r.filing, r.stage]));
    expect(by).toEqual({ UNDER: "filed", OVER: "needs_approval", APPROVED: "approved", PAID: "paid" });
    expect(rows.filter((r) => isUnpaid(r.stage)).map((r) => r.filing).sort()).toEqual(["APPROVED", "OVER", "UNDER"]);
    // Without the cap, an unapproved filing reads as filed; a stale approval (≠ provision) is not an approval.
    expect(claimStage({ status: 0, provision: cap + 1n, approvedAmount: 0n })).toBe("filed");
    expect(claimStage({ status: 0, provision: cap + 1n, approvedAmount: cap }, cap)).toBe("needs_approval");
  });
});

describe("request_redeem size rule (ADR 0029)", () => {
  const caps = { minRequest: 1_000n * BRL, maxRequest: 30_000n * BRL };
  // NAV 1: 1 share (6 decimals) = 1 BRS base unit, near enough for the bounds below.
  const so = 100_000n * BRL;
  const net = 100_000n * BRL;
  it("accepts a sub-minimum exit of the whole balance above the floor, refuses a partial one", () => {
    const balance = 500n * BRL;
    expect(assetsFor(balance, so, net)).toBeLessThan(caps.minRequest);
    expect(redeemSizeCheck(balance, balance, so, net, caps)).toBeNull();
    // Leaving less than min_request behind is still an exit.
    expect(redeemSizeCheck(400n * BRL, balance, so, net, caps)).toBeNull();
    // A sub-minimum request leaving ≥ min_request behind is too small.
    expect(redeemSizeCheck(500n * BRL, 2_000n * BRL, so, net, caps)).toBe("RequestTooSmall");
    // Below the floor (min_request / 10), even a full exit is too small.
    expect(redeemSizeCheck(50n * BRL, 50n * BRL, so, net, caps)).toBe("RequestTooSmall");
    // Not the canonical share account: no sub-minimum exit.
    expect(redeemSizeCheck(balance, balance, so, net, caps, false)).toBe("RequestTooSmall");
  });
  it("keeps the plain bounds", () => {
    expect(redeemSizeCheck(0n, 1n, so, net, caps)).toBe("RequestTooSmall");
    expect(redeemSizeCheck(2_000n * BRL, 5_000n * BRL, so, net, caps)).toBeNull();
    expect(redeemSizeCheck(31_000n * BRL, 40_000n * BRL, so, net, caps)).toBe("RequestTooLarge");
  });
});

describe("money flows and queue", () => {
  const dep = (seq: bigint, status: number, assets: bigint): Row<DepositRequest> => ({
    address: `D${seq}`,
    data: { owner: "W", seq, assets, sharesOut: 0n, navAtFulfil: 0n, requestedAt: 10n + seq, fulfilledAt: status ? 20n : 0n, status } as unknown as DepositRequest,
  });
  const red = (seq: bigint, shares: bigint, status: number): Row<RedeemRequest> => ({
    address: `R${seq}`,
    data: { owner: "W", seq, shares, assetsOut: status ? 7n : 0n, requestedAt: 5n, status } as unknown as RedeemRequest,
  });

  it("takes every total from VaultState (capital too: the event page is only the last 100 transactions), and lists each flow", () => {
    const fee = { address: "F", blockTime: 40n, data: { kind: 1, gross: 1_000n, take: 200n, net: 800n, slot: 9n } as unknown as IncomeReceipt };
    const income = { address: "I", blockTime: 50n, data: { period: 202_610, gross: 1_500n, take: 0n, net: 1_500n, slot: 11n } as unknown as IncomeReceipt };
    const ev = (side: "deposit" | "redemption", ts: bigint, assets: bigint) => ({ side, signature: `S${ts}`, ts, fromSeq: 0n, toSeq: 0n, assets, shares: 1_000_000n, nav: 1_000_000_000n });
    const { totals, rows } = moneyFlows(
      { feesInTotal: 800n, feeTakeTotal: 200n, claimsPaidTotal: 0n, incomeTotal: 1_500n, depositedAssetsTotal: 9_000n, redeemedAssetsTotal: 700n },
      { fees: [fee], income: [income], claimPayments: [], capitalEvents: [ev("redemption", 30n, 300n), ev("deposit", 20n, 5_000n)] },
    );
    expect(totals).toEqual({ feesNetToReserve: 800n, feeTakeToTreasury: 200n, incomeNetToReserve: 1_500n, claimsPaid: 0n, depositsIn: 9_000n, redemptionsOut: 700n });
    expect(rows.map((r) => [r.kind, r.reserveDelta])).toEqual([["income", 1_500n], ["fee", 800n], ["redemption", -300n], ["deposit", 5_000n]]);
    expect(rows[0]).toMatchObject({ account: "I", treasury: 0n, detail: "statement 2026-10" });
    expect(rows[3]).toMatchObject({ isTx: true, account: "S20", detail: "1 request · 1.00 shares" });
  });

  it("lists open requests in FIFO order from the heads", () => {
    const q = capitalQueue(
      { depositHead: 1n, redeemHead: 0n },
      { deposits: [dep(3n, 0, 1n), dep(0n, 0, 1n), dep(1n, 0, 2n), dep(2n, 1, 3n)], redeems: [red(1n, 5n, 0), red(0n, 4n, 1)] },
    );
    expect(q.deposits.map((d) => [d.seq, d.position])).toEqual([[1n, 1], [3n, 2]]);
    expect(q.redeems.map((r) => r.seq)).toEqual([1n]);
  });
});

describe("investor requests", () => {
  const dep = (address: string, owner: string, seq: bigint, status: number) =>
    ({ address, data: { owner, seq, assets: 5_000n * BRL, sharesOut: status ? 5_000n * BRL : 0n, requestedAt: 10n + seq, status } }) as unknown as Row<DepositRequest>;
  const red = (address: string, owner: string, seq: bigint, over: Partial<RedeemRequest>) =>
    ({ address, data: { owner, seq, shares: 3n, assetsOut: 0n, requestedAt: 20n + seq, status: 0, ...over } }) as unknown as Row<RedeemRequest>;

  it("lists only the owner's entries, with queue position and the actions the program would accept", () => {
    const rows = investorRequests(
      "ME",
      { depositHead: 0n, redeemHead: 0n } as never,
      {
        deposits: [dep("D0", "OTHER", 0n, 0), dep("D1", "ME", 1n, 0), dep("D2", "ME", 2n, 1)],
        redeems: [red("R0", "ME", 0n, {}), red("R1", "ME", 1n, { assetsOut: 4n, status: 1 })],
      },
    );
    const by = Object.fromEntries(rows.map((r) => [r.address, r]));
    expect(Object.keys(by).sort()).toEqual(["D1", "D2", "R0", "R1"]);
    expect(by.D1).toMatchObject({ status: "pending", position: 2, actions: ["cancel_deposit"] });
    expect(by.D2).toMatchObject({ status: "fulfilled", position: null, claimable: 5_000n * BRL, actions: ["claim_shares"] });
    expect(by.R0).toMatchObject({ status: "pending", position: 1, waiting: 3n, actions: ["cancel_redeem"] });
    expect(by.R1).toMatchObject({ status: "filled", position: null, claimable: 4n, actions: ["claim_assets"] });
  });

  it("offers the owner's cancel on a request the admin parked (ADR 0030)", () => {
    const rows = investorRequests(
      "ME",
      { depositHead: 1n, redeemHead: 1n } as never,
      { deposits: [dep("D0", "ME", 0n, 2)], redeems: [red("R0", "ME", 0n, { status: 2 })] },
    );
    const by = Object.fromEntries(rows.map((r) => [r.address, r]));
    expect(by.D0).toMatchObject({ status: "parked", position: null, waiting: 5_000n * BRL, claimable: 0n, actions: ["cancel_deposit"] });
    expect(by.R0).toMatchObject({ status: "parked", position: null, waiting: 3n, claimable: 0n, actions: ["cancel_redeem"] });
  });

  it("is empty without a wallet", () => {
    expect(investorRequests(null, { depositHead: 0n, redeemHead: 0n } as never, { deposits: [], redeems: [] })).toEqual([]);
  });
});

describe("upgrade authority", () => {
  const p = protocol({ admin: "Admin1111111111111111111111111111111111111" as never });
  it("is compared with the Reserve Admin key, never assumed: a separate key is the design (ADR 0020)", () => {
    expect(upgradeAuthorityNote({ protocol: p, program: { programData: "PD", upgradeAuthority: p.admin } })).toBe("the same key as the Reserve Admin; the design calls for a separate key");
    expect(upgradeAuthorityNote({ protocol: p, program: { programData: "PD", upgradeAuthority: "Other" } })).toBe("a separate key from the Reserve Admin, as designed");
    expect(upgradeAuthorityNote({ protocol: p, program: { programData: "PD", upgradeAuthority: null } })).toBe("the program cannot be upgraded");
    expect(upgradeAuthorityNote({ protocol: p })).toMatch(/^not read/);
  });
});
