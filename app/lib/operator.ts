/**
 * Operator view models for /operator: the duties of the operator key, the
 * on-chain bounds on each one, and the live limits (the claim-payment cap
 * window). Pure functions over decoded accounts.
 *
 * Duties and bounds come from spec §5.2–5.4. "Later" says what triggers the
 * instruction once mutav-app's backend sends it with the KMS-held key; where
 * the spec does not document a trigger it says so instead of inventing one.
 */
import { CLAIM_WINDOW_DAYS, claimWindowPaid, type ReserveConfig, type VaultState } from "@mutav-finance/mutav-protocol-solana";
import { isUnpaid, type ClaimRow } from "./view";

export type OperatorInstruction = "open_agency_book" | "register_guarantee" | "adjust_cover" | "cancel_cover_adjustment" | "record_liability_end" | "amend_refs" | "close_guarantee" | "contribute_fees" | "sweep_income" | "file_claim" | "pay_claim" | "settle_payout" | "record_late_settlement";

export type Duty = {
  ix: OperatorInstruction;
  /** What the person operating by hand does today. */
  today: string;
  /** What will trigger it in MUTAV's backend later. */
  later: string;
  /** The on-chain rules that bound it (spec §5.2–5.4). */
  bound: string;
};

export const DUTIES: Duty[] = [
  {
    ix: "open_agency_book",
    today: "Opened with an agency's first registration, in the same transaction (the console does it for you).",
    later: "Triggered by the MUTAV platform the first time an agency signs a lease (ADR 0036).",
    bound: "One book per agency and reserve, keyed by the agency key (a hash of the agency id). Holds the agency's totals the program keeps.",
  },
  {
    ix: "register_guarantee",
    today: "Register the lease an agency signed up in the platform, with its default and exit cover.",
    later: "Triggered by the MUTAV platform when a lease is registered.",
    bound: "Not paused, mode Normal; the product active and allowed on this reserve; seq = the book's next; cover ≤ max per guarantee; the new cover must fit in free capital (gated by required coverage).",
  },
  {
    ix: "adjust_cover",
    today: "Not used in the pilot: the cover adjustment cap is 0 (off).",
    later: "Triggered by the MUTAV platform when an agency reports the lease's yearly rent readjustment (ADR 0032). It only proposes: anyone finalizes it after 48 h, when every rule is checked again.",
    bound: "Same gate as register; guarantee active, no open or paid claims, none pending; each leg up only, by at most the posted cap while its date holds; the first adjustment any time, then once per 30-day window after each anniversary of it; the increase must fit in free capital.",
  },
  {
    ix: "cancel_cover_adjustment",
    today: "Not used in the pilot: no adjustment can be proposed while the cap is 0.",
    later: "Drops a pending adjustment before it is finalized: to correct it (cancel, then propose again in the same window), or as a veto by the pauser or a guardian.",
    bound: "A pending adjustment must exist. Operator, pauser or a guardian. Never paused.",
  },
  {
    ix: "record_liability_end",
    today: "Record why and when a lease's liability ends: keys returned at a date, or MUTAV's notice as guarantor. The claims tail starts then.",
    later: "Triggered by the MUTAV platform when the agency reports the end.",
    bound: "Guarantee active, ending or ended; a reason the product defines; the end only moves earlier. Never paused, never gated: it only narrows liability.",
  },
  {
    ix: "amend_refs",
    today: "Replace a guarantee's document commitment when its documents change without a cover change: an addendum, a corrected document, a new beneficiary mandate.",
    later: "Triggered by the MUTAV platform when an amended document is signed (ADR 0036 decision 15c).",
    bound: "Guarantee not closed, no cover adjustment pending; the root must be the one the operator read (a stale root is refused); reason 1–4. Moves no money and changes no cover. Never paused. A beneficiary change raises a governance watch alert at an unusual rate per agency.",
  },
  {
    ix: "close_guarantee",
    today: "Close a guarantee whose liability ended and whose claims tail ran out, or one paid in full, releasing its remaining cover.",
    later: "Triggered by the MUTAV platform.",
    bound: "No open claims; RELEASED only from exhausted, or ending / ended after the claims tail (never straight from active, D26); VOID only from active with nothing paid. Not gated by required coverage: it only releases liability.",
  },
  {
    ix: "contribute_fees",
    today: "Record a guarantee fee invoice once its PIX is received and minted to BRS in the operator's account.",
    later: "Triggered per invoice once the fee arrives (PIX → BRS); mutav-app reconciles each FeeReceipt against its invoices.",
    bound: "Each invoice is recorded once (FeeReceipt). The take goes to the treasury, the rest to the reserve. Never paused, never gated.",
  },
  {
    ix: "sweep_income",
    today: "Each month, sweep the amount on Nora's statement from the income inbox into the reserve, with the statement's reference and month.",
    later: "Triggered by Nora's monthly statement once the payment is in the income inbox (ADR 0017).",
    bound: "Amount ≤ the inbox balance; each statement reference is recorded once (IncomeReceipt); the inbox must be the vault authority's associated token account. The whole amount goes to the reserve (income take 0). Never paused, never gated; never mints shares.",
  },
  {
    ix: "file_claim",
    today: "File a claim after MUTAV has verified and approved it in the platform.",
    later: "Triggered by claim approval in the platform (the agency's 15-day filing window is enforced there).",
    bound: "Guarantee active; amount ≤ the leg's cover not yet paid or provisioned. Books a provision: the share price drops at once.",
  },
  {
    ix: "pay_claim",
    today: "Pay a filed claim from the reserve to the payments account.",
    later: "Triggered by the MUTAV platform after the filing.",
    bound: "≤ max per call; ≤ what is left of the cap over the last 31 days (an admin-approved amount skips both caps and still counts in the window, ADR 0039); ≤ the filing's provision plus the leg's unprovisioned cover; liquid BRS only; destination fixed to the payments account. Never gated by required coverage.",
  },
  {
    ix: "settle_payout",
    today: "Record the PIX settlement (hash of the end-to-end id) once the agency has been paid.",
    later: "Triggered by the PIX confirmation after MUTAV offramps BRS → BRL and pays the agency by PIX; the agency then pays the landlord.",
    bound: "Claim paid and not yet settled; the PIX hash is non-zero. The program sets no settlement deadline (ADR 0019).",
  },
  {
    ix: "record_late_settlement",
    today: "Not offered in the console: records a PIX settlement after the filing was closed.",
    later: "Triggered by a PIX confirmation that arrives after reclaim closed the filing (ADR 0036).",
    bound: "Operator only; a non-zero settlement hash. Event only, no account changes.",
  },
];

// ── Operator handover ───────────────────────────────────────────────────────

/** The accept window after the ready time (the program's `HANDOVER_WINDOW_SECS`). */
export const HANDOVER_WINDOW_SECS = 72n * 3_600n;

/** When the proposed operator may accept: the config delay after propose_operator, derived from the stored expiry (ADR 0040). */
export const operatorReadyAt = (expiresAt: bigint) => expiresAt - HANDOVER_WINDOW_SECS;

// ── Claim-payment cap window ────────────────────────────────────────────────

export type ClaimCap = {
  perCall: bigint;
  /** The cap over any 31 UTC days (ADR 0019). */
  perPeriod: bigint;
  periodSecs: bigint;
  /** Paid in the last 31 days, as the next pay_claim would count it. */
  paid: bigint;
  remaining: bigint;
  /** Largest single pay_claim the caps allow now. */
  maxNextPayment: bigint;
};

export function claimCap(
  c: Pick<ReserveConfig, "caps">,
  s: Pick<VaultState, "claimDayBuckets" | "claimDayAnchor">,
  now: bigint,
): ClaimCap {
  const { maxClaimPerCall: perCall, maxClaimPerPeriod: perPeriod } = c.caps;
  const paid = claimWindowPaid(s, now);
  const remaining = perPeriod > paid ? perPeriod - paid : 0n;
  return {
    perCall,
    perPeriod,
    periodSecs: BigInt(CLAIM_WINDOW_DAYS) * 86_400n,
    paid,
    remaining,
    maxNextPayment: remaining < perCall ? remaining : perCall,
  };
}

/**
 * When an approved payment over the period cap may pay: the approval plus the
 * config delay (ADR 0039). Null for an approval with no time (made before
 * ADR 0039): pay_claim refuses it over the cap until it is approved again.
 */
export const approvalReadyAt = (approvedAt: bigint, configDelaySecs: bigint): bigint | null => (approvedAt === 0n ? null : approvedAt + configDelaySecs);

/**
 * Why a pay_claim of `amount` would be refused by the caps, or null if they
 * allow it. Above the per-call cap only the exact amount the Reserve Admin
 * approved passes (`approved`, ADR 0021). An approved payment skips the period
 * cap and is still booked in the window; one that does not fit pays only from
 * `readyAt` (ADR 0039), and never while `readyAt` is null (see approvalReadyAt).
 */
export function claimCapRefusal(
  cap: ClaimCap,
  amount: bigint,
  approved = 0n,
  readyAt: bigint | null = 0n,
  now = 0n,
): "ClaimCallCapExceeded" | "ClaimPeriodCapExceeded" | "ApprovalNotReady" | null {
  const isApproved = approved !== 0n && approved === amount;
  if (amount > cap.perCall && !isApproved) return "ClaimCallCapExceeded";
  if (amount > cap.remaining) {
    if (!isApproved) return "ClaimPeriodCapExceeded";
    if (readyAt === null || now < readyAt) return "ApprovalNotReady";
  }
  return null;
}

/** Claims the operator still has to act on: filed and unpaid, paid and unsettled. */
export function claimWork(rows: ClaimRow[]) {
  return {
    toPay: rows.filter((c) => isUnpaid(c.stage)).length,
    toSettle: rows.filter((c) => c.stage === "paid").length,
  };
}

// ── Activity ────────────────────────────────────────────────────────────────

export type OperatorActivity = {
  signature: string;
  blockTime: bigint | null;
  ok: boolean;
  /** MUTAV instructions in the transaction, by name ("unknown" if not decodable). */
  instructions: string[];
};

/** Name an instruction from its 8-byte Anchor discriminator. */
export function instructionName(data: Uint8Array, table: readonly (readonly [string, ArrayLike<number>])[]): string {
  for (const [name, d] of table) if (d.length <= data.length && Array.from(d).every((x, i) => data[i] === x)) return name;
  return "unknown";
}

// ── Operator activity, last 24 h (early detection of a misused key) ─────────

export type OperatorDay = {
  since: bigint;
  registered: { count: number; cover: bigint };
  closed: { count: number };
  filed: { count: number; amount: bigint };
  paid: { count: number; amount: bigint };
  fees: { count: number; amount: bigint };
};

type DayLedger = {
  /** From `GuaranteeRegistered` events: the account stores no registration time. */
  registrations: { ts: bigint; cover: bigint }[];
  guarantees: { data: { closedAt: number } }[];
  filings: { data: { filedAt: number; provision: bigint } }[];
  /** From `ClaimPaid` events: a paid filing stores no payment time. */
  claimPayments: { ts: bigint; amount: bigint }[];
  fees: { data: { gross?: bigint; net: bigint; take: bigint }; blockTime: bigint | null }[];
};

/**
 * What the operator key did in the last `window` seconds, from the accounts'
 * own timestamps: registrations, closes, claim filings, claim payments and
 * fee bookings. A burst here is the first sign of a compromised key; the
 * pauser can revoke it at once.
 */
export function operatorDay(ledger: DayLedger, now: bigint, window = 86_400n): OperatorDay {
  const since = now - window;
  const inWin = (t: bigint | null) => t !== null && t > 0n && t >= since;
  const out: OperatorDay = { since, registered: { count: 0, cover: 0n }, closed: { count: 0 }, filed: { count: 0, amount: 0n }, paid: { count: 0, amount: 0n }, fees: { count: 0, amount: 0n } };
  for (const r of ledger.registrations) {
    if (inWin(r.ts)) {
      out.registered.count++;
      out.registered.cover += r.cover;
    }
  }
  for (const { data: g } of ledger.guarantees) if (inWin(BigInt(g.closedAt))) out.closed.count++;
  for (const { data: f } of ledger.filings) {
    if (inWin(BigInt(f.filedAt))) {
      out.filed.count++;
      out.filed.amount += f.provision;
    }
  }
  for (const p of ledger.claimPayments) {
    if (inWin(p.ts)) {
      out.paid.count++;
      out.paid.amount += p.amount;
    }
  }
  for (const f of ledger.fees) {
    if (inWin(f.blockTime)) {
      out.fees.count++;
      out.fees.amount += f.data.net + f.data.take;
    }
  }
  return out;
}
