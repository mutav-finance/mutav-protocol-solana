/**
 * A product's rules (ADR 0035, ADR 0036), decoded from its on-chain
 * `Product` account: what each leg covers, which claim categories it
 * takes and their rules, the timings and the end reasons. Read-only.
 */
import type { Product } from "@mutav-finance/mutav-protocol-solana";
import { Mono } from "@/components/Mono";
import { fmtDuration } from "@/lib/format";
import { bytesToHex } from "@/lib/serde";

/** `LegRules.meaning` of the rental product (0 = unused leg). */
const LEG_MEANING: Record<number, string> = { 1: "unpaid rent (default)", 2: "move-out debts (exit)" };
/** Claim categories, the bit index in a leg's `category_mask` (ADR 0035). */
const CATEGORY: Record<number, string> = { 1: "unpaid obligation", 2: "charges", 3: "damage", 4: "legal costs", 5: "early termination", 6: "recovery costs", 7: "other" };
/** `end_reason_rules` index → the rental product's reasons. */
const END_REASON: Record<number, string> = { 1: "keys returned", 2: "guarantor notice" };

const categories = (mask: number) =>
  Object.entries(CATEGORY)
    .filter(([bit]) => (mask >> Number(bit)) & 1)
    .map(([, name]) => name);

function categoryRule(bits: number): string {
  const out: string[] = [];
  if (bits & 1) out.push("accrued within the liability");
  if (bits & 2) out.push("only after the asset is returned");
  return out.join(", ");
}

function endRule(bits: number): string {
  const out: string[] = [];
  if (bits & 1) out.push("returns the asset");
  if (bits & 2) out.push("ends after the guarantor notice period");
  else out.push("ends at the recorded date");
  return out.join(", ");
}

export function ProductRules({ p }: { p: Product }) {
  const rows: [string, string][] = [];
  p.legs.forEach((l, i) => {
    if (l.meaning === 0) return;
    rows.push([`Leg ${i + 1}`, `${LEG_MEANING[l.meaning] ?? `meaning ${l.meaning}`}: ${categories(l.categoryMask).join(", ") || "no category"}`]);
  });
  Object.keys(CATEGORY).forEach((c) => {
    const bits = p.categoryRules[Number(c)] ?? 0;
    if (bits) rows.push([`Category ${CATEGORY[Number(c)]}`, categoryRule(bits)]);
  });
  rows.push(["Claims tail", fmtDuration(p.claimsTailSecs)]);
  rows.push(["Guarantor notice", fmtDuration(p.guarantorNoticeSecs)]);
  rows.push(["Cover adjustment", p.adjustEnabled ? `every ${fmtDuration(p.adjustIntervalSecs)}, window ${fmtDuration(p.adjustWindowSecs)}, delay ${fmtDuration(p.adjustDelaySecs)}` : "off"]);
  for (let r = 1; r < 8; r++) {
    const bits = p.endReasonRules[r] ?? 0;
    if (bits & 0x80) rows.push([`End reason ${r} (${END_REASON[r] ?? "other"})`, endRule(bits)]);
  }
  rows.push(["Terms hash", bytesToHex(Uint8Array.from(p.termsHash)).replace(/^0+$/, "not frozen yet")]);
  rows.push(["Document leaf format", p.refSchema === 1 ? "v1 (ADR 0036 decision 15b)" : `unknown (${p.refSchema})`]);
  return (
    <dl style={{ display: "grid", gridTemplateColumns: "minmax(140px, auto) 1fr", gap: "4px 12px", margin: 0, fontSize: 12 }}>
      {rows.map(([k, v]) => (
        <div key={k} style={{ display: "contents" }}>
          <dt className="font-body" style={{ color: "var(--color-text-2)" }}>{k}</dt>
          <dd style={{ margin: 0 }}>
            <Mono style={{ fontSize: 12, wordBreak: "break-all" }}>{v}</Mono>
          </dd>
        </div>
      ))}
    </dl>
  );
}
