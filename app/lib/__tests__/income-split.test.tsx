import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { IncomeReceipt } from "@mutav-finance/mutav-protocol-solana";
import { IncomeBySource } from "@/components/reserve/IncomeBySource";
import { Flows } from "@/components/reserve/sections/Flows";
import { composeLedger } from "../client/reserve-reads";
import type { ReserveView } from "../view";
import { BRL, protocol, state } from "./fixtures";

const text = (s: Parameters<typeof state>[0]) => renderToStaticMarkup(<IncomeBySource r={{ state: state(s) }} />).replace(/<[^>]+>/g, " ");

describe("<IncomeBySource>", () => {
  it("shows guarantee fees and issuer income as two labelled amounts and no summed figure", () => {
    const t = text({ feesInTotal: 800n * BRL, feeTakeTotal: 200n * BRL, incomeTotal: 200n * BRL });
    expect(t).toMatch(/Guarantee fees\s+after R\$ 200\.00 MUTAV fee\s+R\$ 800\.00\s+80\.0%/);
    expect(t).toMatch(/Issuer income\s+from the BRS issuer, monthly\s+R\$ 200\.00\s+20\.0%/);
    expect(t).not.toContain("1,000.00");
  });

  it("shows no share while nothing has come in", () => {
    const t = text({ incomeTotal: 0n });
    expect(t.match(/—/g)).toHaveLength(2);
    expect(t).not.toContain("NaN");
  });
});

describe("<Flows> totals", () => {
  it("come from the state account's counters, not from the rows read (the event page is only the last transactions)", () => {
    const st = state({ feesInTotal: 800n * BRL, feeTakeTotal: 200n * BRL, incomeTotal: 300n * BRL, claimsPaidTotal: 100n * BRL, depositedAssetsTotal: 9_000n * BRL, redeemedAssetsTotal: 700n * BRL } as never);
    // One fee receipt of 1 BRS in the ledger: a sum of rows would show 1.00, not 800.00.
    const fee = { address: "F", blockTime: 40n, data: { kind: 1, gross: 2n * BRL, take: 1n * BRL, net: 1n * BRL, slot: 9n } as unknown as IncomeReceipt };
    const r = { state: st, protocol: protocol(), now: 100n } as unknown as ReserveView;
    // Tags out, and every run of spaces (fmtBrs writes a no-break space) down to one.
    const t = renderToStaticMarkup(<Flows r={r} l={{ ...composeLedger(null, null), fees: [fee] }} />).replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
    expect(t).toContain("Guarantee fees after R$ 200.00 MUTAV fee (20%) +R$ 800.00");
    for (const amount of ["net +R$ 1,000.00", "+R$ 300.00", "−R$ 100.00", "net +R$ 8,300.00", "+R$ 9,000.00", "−R$ 700.00"]) expect(t, amount).toContain(amount);
  });
});
