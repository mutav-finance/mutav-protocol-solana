import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { IncomeBySource } from "@/components/reserve/IncomeBySource";
import { BRL, state } from "./fixtures";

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
