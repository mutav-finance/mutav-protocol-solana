import { describe, expect, it, vi } from "vitest";
import { getBase58Decoder } from "@solana/kit";
import { approvalReadyAt, claimCap, claimCapRefusal, claimWork, DUTIES, instructionName } from "../operator";
import { instructionsBy } from "../roles";
import type { ClaimRow } from "../view";
import { BRL, config } from "./fixtures";

// readOperatorHistory reads through rpcFor: a fake RPC serves the history below.
const rpc = { sigs: {} as Record<string, string[]>, txs: {} as Record<string, unknown> };
vi.mock("../server/chain", async (orig) => ({
  ...(await orig<object>()),
  rpcFor: () => ({
    getSignaturesForAddress: (a: string) => ({ send: async () => (rpc.sigs[a] ?? []).map((signature) => ({ signature, blockTime: 1n, err: null })) }),
    getTransaction: (sig: string) => ({ send: async () => rpc.txs[sig] ?? null }),
  }),
}));

const c = config(); // 10,000 per call, 20,000 per 31 days

describe("claim-payment cap window (31 daily buckets, ADR 0019)", () => {
  const DAY = 86_400n;
  const d0 = 20_000n;
  const ring = (entries: [bigint, bigint][]) => {
    const b = Array(31).fill(0n) as bigint[];
    for (const [day, v] of entries) b[Number(day % 31n)] = v;
    return b;
  };

  it("counts what was paid in the last 31 days", () => {
    const s = { claimDayBuckets: ring([[d0, 12_500n * BRL]]), claimDayAnchor: d0 };
    const cap = claimCap(c, s, (d0 + 30n) * DAY);
    expect(cap).toMatchObject({ paid: 12_500n * BRL, remaining: 7_500n * BRL, maxNextPayment: 7_500n * BRL });
  });

  it("drops a day once it leaves the window, as pay_claim will", () => {
    const s = { claimDayBuckets: ring([[d0, 20_000n * BRL]]), claimDayAnchor: d0 };
    expect(claimCap(c, s, (d0 + 31n) * DAY)).toMatchObject({ paid: 0n, remaining: 20_000n * BRL, maxNextPayment: 10_000n * BRL });
  });

  it("previews which cap a payment would hit", () => {
    const cap = claimCap(c, { claimDayBuckets: ring([[d0, 15_000n * BRL]]), claimDayAnchor: d0 }, d0 * DAY);
    expect(claimCapRefusal(cap, 11_000n * BRL)).toBe("ClaimCallCapExceeded");
    expect(claimCapRefusal(cap, 6_000n * BRL)).toBe("ClaimPeriodCapExceeded");
    expect(claimCapRefusal(cap, 5_000n * BRL)).toBeNull();
  });

  it("lets an approved payment skip the period cap, only at the approved amount (ADR 0039)", () => {
    const cap = claimCap(c, { claimDayBuckets: ring([[d0, 15_000n * BRL]]), claimDayAnchor: d0 }, d0 * DAY);
    expect(claimCapRefusal(cap, 12_000n * BRL, 12_000n * BRL)).toBeNull();
    expect(claimCapRefusal(cap, 6_000n * BRL, 6_000n * BRL)).toBeNull();
    expect(claimCapRefusal(cap, 6_000n * BRL, 7_000n * BRL)).toBe("ClaimPeriodCapExceeded");
    expect(claimCapRefusal(cap, 12_000n * BRL, 11_000n * BRL)).toBe("ClaimCallCapExceeded");
    // Over the window, an approval pays only from its ready time; within it, at once.
    expect(claimCapRefusal(cap, 12_000n * BRL, 12_000n * BRL, 500n, 499n)).toBe("ApprovalNotReady");
    expect(claimCapRefusal(cap, 12_000n * BRL, 12_000n * BRL, 500n, 500n)).toBeNull();
    expect(claimCapRefusal(cap, 5_000n * BRL, 5_000n * BRL, 500n, 0n)).toBeNull();
  });

  it("mirrors pay_claim for each approval state, with the ready time from the approval (ADR 0039)", () => {
    // R$ 15,000 paid of R$ 20,000: R$ 5,000 left in the window. Config delay 600 s.
    const cap = claimCap(c, { claimDayBuckets: ring([[d0, 15_000n * BRL]]), claimDayAnchor: d0 }, d0 * DAY);
    const refusal = (amount: bigint, approved: bigint, approvedAt: bigint, now: bigint) => claimCapRefusal(cap, amount, approved, approvalReadyAt(approvedAt, 600n), now);
    // Unapproved, over the per-call cap.
    expect(refusal(12_000n * BRL, 0n, 0n, 2_000n)).toBe("ClaimCallCapExceeded");
    // Approved, within the period cap: pays at once, whatever its approval time.
    expect(refusal(5_000n * BRL, 5_000n * BRL, 1_000n, 1_001n)).toBeNull();
    expect(refusal(5_000n * BRL, 5_000n * BRL, 0n, 1_001n)).toBeNull();
    // Approved, over the period cap: not ready, then ready.
    expect(refusal(12_000n * BRL, 12_000n * BRL, 1_000n, 1_599n)).toBe("ApprovalNotReady");
    expect(refusal(12_000n * BRL, 12_000n * BRL, 1_000n, 1_600n)).toBeNull();
    // Approved with no approval time (before ADR 0039), over the period cap: never ready until approved again.
    expect(approvalReadyAt(0n, 600n)).toBeNull();
    expect(refusal(12_000n * BRL, 12_000n * BRL, 0n, 10n ** 12n)).toBe("ApprovalNotReady");
  });
});

describe("operator work", () => {
  const row = (filing: string, stage: ClaimRow["stage"], paidAt: bigint | null) =>
    ({ filing, guaranteeId: "g", leg: "default", amount: 1n, stage, paidAt }) as ClaimRow;

  it("counts the operator's open work", () => {
    expect(claimWork([row("A", "filed", null), row("B", "paid", 1n), row("C", "settled", 1n)])).toEqual({ toPay: 1, toSettle: 1 });
  });
});

describe("duties and activity", () => {
  it("documents every operator instruction, in the role map's order", () => {
    expect(DUTIES.map((d) => d.ix)).toEqual(instructionsBy("operator"));
  });

  it("names an instruction by its discriminator", () => {
    const table = [["a", [1, 2]], ["b", [3, 4]]] as const;
    expect(instructionName(new Uint8Array([3, 4, 9]), table)).toBe("b");
    expect(instructionName(new Uint8Array([7]), table)).toBe("unknown");
  });
});

describe("operator history counts operator acceptances only", async () => {
  const { isOperatorAccept } = await import("../server/operator");
  const { ACCEPT_ROLE_DISCRIMINATOR, PROPOSE_ROLE_DISCRIMINATOR } = await import("@mutav-finance/mutav-protocol-solana");
  const ix = (disc: ArrayLike<number>, role: number) => Uint8Array.from([...Array.from(disc), role]);
  it("accept_role(1) is an operator change; accept_role(2) and others are not", () => {
    expect(isOperatorAccept(ix(ACCEPT_ROLE_DISCRIMINATOR, 1))).toBe(true);
    expect(isOperatorAccept(ix(ACCEPT_ROLE_DISCRIMINATOR, 2))).toBe(false);
    expect(isOperatorAccept(ix(PROPOSE_ROLE_DISCRIMINATOR, 1))).toBe(false);
  });
});

describe("operator activity lists only transactions the operator signed (#154)", async () => {
  const { readOperatorHistory } = await import("../server/operator");
  const { REGISTER_GUARANTEE_DISCRIMINATOR } = await import("@mutav-finance/mutav-protocol-solana");
  const [OP, OTHER, PROG, CFG] = ["Operator1111111111111111111111111111111111", "Other11111111111111111111111111111111111111", "Prog111111111111111111111111111111111111111", "Config1111111111111111111111111111111111111"];
  const data = getBase58Decoder().decode(Uint8Array.from(REGISTER_GUARANTEE_DISCRIMINATOR));
  const tx = (signer: string) => ({
    blockTime: 1n,
    transaction: { message: { header: { numRequiredSignatures: 1 }, accountKeys: [signer, signer === OP ? OTHER : OP, PROG], instructions: [{ programIdIndex: 2, data }] } },
    meta: { err: null },
  });

  it("drops a transaction that only names the operator key", async () => {
    rpc.sigs = { [OP]: ["byOperator", "byOther"] };
    rpc.txs = { byOperator: tx(OP), byOther: tx(OTHER) };
    const env = { programId: PROG } as never;
    const r = { config: { operator: OP }, addresses: { config: CFG } } as never;
    const h = await readOperatorHistory(env, r);
    expect(h.activity.map((a) => a.signature)).toEqual(["byOperator"]);
    expect(h.activity[0].instructions).toEqual(["register_guarantee"]);
  });
});
