"use client";

/**
 * Overview · income by source: guarantee fees and issuer income as two
 * lifetime totals of the reserve's state account, each with its share of the
 * two. Never one summed figure: issuer income does not come from guarantees.
 */
import Link from "next/link";
import { Mono } from "@/components/Mono";
import { Money } from "@/components/MoneyProvider";
import { fmtBrs, fmtPctOf } from "@/lib/format";
import type { ReserveView } from "@/lib/view";

const NUM = { fontVariantNumeric: "tabular-nums", textAlign: "right" } as const;

export function IncomeBySource({ r }: { r: Pick<ReserveView, "state"> }) {
  const { feesInTotal: fees, incomeTotal: income, feeTakeTotal: take } = r.state;
  const rows = [
    { label: "Guarantee fees", sub: `after ${fmtBrs(take)} MUTAV fee`, value: fees },
    { label: "Issuer income", sub: "from the BRS issuer, monthly", value: income },
  ];
  return (
    <section aria-labelledby="income-h" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-baseline justify-between gap-3">
        <div className="flex flex-col gap-1">
          <h3 id="income-h" className="font-display text-(--color-text) m-0 text-base font-bold">
            Income by source
          </h3>
          <span className="font-body text-(--color-text-2) text-[13px]">Into the reserve since launch, each source on its own line.</span>
        </div>
        <Link href="/reserve/capital" className="ext-link font-body text-xs">
          Money in and out →
        </Link>
      </div>
      <ul className="bg-(--color-surface) m-0 flex list-none flex-col border p-0">
        {rows.map((x, i) => (
          <li key={x.label} className={`grid grid-cols-[minmax(0,1fr)_auto_72px] items-center gap-x-4 px-6 py-3.5 sm:gap-x-6 sm:px-8 ${i ? "border-t" : ""}`}>
            <span className="flex min-w-0 flex-col gap-0.5">
              <span className="font-body text-(--color-text) text-[13px]">{x.label}</span>
              <span className="font-body text-(--color-text-3) text-xs">{x.sub}</span>
            </span>
            <Mono style={{ ...NUM, fontSize: 14, color: "var(--color-text)" }}>
              <Money brs={x.value} />
            </Mono>
            <Mono style={{ ...NUM, fontSize: 12, color: "var(--color-text-2)" }}>{fmtPctOf(x.value, fees + income)}</Mono>
          </li>
        ))}
      </ul>
    </section>
  );
}
