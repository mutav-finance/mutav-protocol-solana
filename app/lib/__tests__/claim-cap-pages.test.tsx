import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ClaimFiling, Guarantee } from "@mutav-finance/mutav-protocol-solana";
import { Claims } from "@/components/admin/Money";
import { LiveProvider } from "@/components/demo/shared";
import { PayBound } from "@/components/operator/OperatorPage";
import type { Ledger, ReserveView } from "../view";
import { BRL, config, protocol, state } from "./fixtures";

// One claim approved at 1,000 for R$ 25,000: above the R$ 20,000 left in the 31-day window, so it pays from 1,600 (config delay 600 s, ADR 0039).
const ledger = (approvedAt: number) =>
  ({
    guarantees: [{ address: "G1", agencyKey: "09".repeat(16), data: { agencySeq: 0 } as unknown as Guarantee }],
    filings: [{ address: "F1", data: { guarantee: "G1", leg: 1, category: 1, flags: 0, noticeRefHash: new Uint8Array(32), provision: 25_000n * BRL, filedAt: 900, status: 0, settlementHash: new Uint8Array(32), approvedAmount: 25_000n * BRL, approvedAt, revision: 0 } as unknown as ClaimFiling }],
  }) as unknown as Ledger;
const live = (now: bigint, approvedAt: number) => ({ reserve: { protocol: protocol({ configDelaySecs: 600n } as never), config: config(), state: state(), now } as unknown as ReserveView, ledger: ledger(approvedAt), refresh: async () => {} });
const text = (now: bigint, el: React.ReactElement, approvedAt = 1_000) => renderToStaticMarkup(<LiveProvider value={live(now, approvedAt)}>{el}</LiveProvider>).replace(/<[^>]+>/g, " ");

describe("an approved claim payment over the 31-day cap reads the same on /operator and /admin", () => {
  it("before its ready time: refused on /operator, waiting on /admin", () => {
    expect(text(1_599n, <PayBound />)).toContain("refused: ApprovalNotReady");
    expect(text(1_599n, <Claims mode={null} />)).toContain("Over the 31-day cap: pays from 1970-01-01 00:26:40 UTC");
  });
  it("from its ready time: within the caps on /operator, no longer waiting on /admin", () => {
    expect(text(1_600n, <PayBound />)).toContain("within the caps");
    expect(text(1_600n, <Claims mode={null} />)).not.toContain("Over the 31-day cap");
  });
  it("an approval with no time (made before ADR 0039) never becomes ready: both pages say it must be approved again", () => {
    const late = 10n ** 10n;
    const op = text(late, <PayBound />, 0);
    expect(op).toContain("refused: ApprovalNotReady");
    expect(op).toContain("the Reserve Admin must approve it again");
    expect(op).not.toContain("within the caps");
    expect(text(late, <Claims mode={null} />, 0)).toContain("Over the 31-day cap, and this approval carries no approval time (it was made before ADR 0039): it cannot pay until it is approved again.");
  });
});
