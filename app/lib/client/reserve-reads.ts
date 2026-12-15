/**
 * Which read each /reserve and /capital panel waits on. Three reads, cheapest
 * first; a panel renders as soon as the reads it needs are in, and one
 * failing read never blanks a page:
 *
 * - `reserve` (/api/reserve): config, state, coverage, token and payments
 *   facts. One config fetch and one getMultipleAccounts.
 * - `accounts` (/api/accounts): agency books, a bounded page of each book's
 *   guarantees, their claim filings, queue requests (audit #4 A-1).
 * - `history` (/api/history): fee and income receipts, and the events of the
 *   recent transactions (fills, claim payments). The heavy read.
 */
import type { Ledger, LedgerAccounts, LedgerHistory } from "../view";

export type ReadPart = "reserve" | "accounts" | "history";

/** Where a read stands, for a panel waiting on it. */
export type ReadStatus = "ready" | "loading" | "busy" | "error";

/** The panels and the reads they need. Everything not listed here needs `reserve` only. */
export const PANEL_NEEDS = {
  "overview.hero": ["reserve"],
  "overview.capital": ["reserve"],
  // Money flows: receipts and fills (history) plus claim payments (filings, in accounts).
  "overview.activity": ["reserve", "accounts", "history"],
  coverage: ["reserve", "accounts"],
  claims: ["reserve", "accounts"],
  flows: ["reserve", "accounts", "history"],
  queue: ["reserve", "accounts"],
  risks: ["reserve"],
  verify: ["reserve"],
  "capital.figures": ["reserve"],
  "capital.request": ["reserve"],
  "capital.entries": ["reserve", "accounts"],
} as const satisfies Record<string, readonly ReadPart[]>;

export type Panel = keyof typeof PANEL_NEEDS;

export const needs = (panel: Panel): readonly ReadPart[] => PANEL_NEEDS[panel];

/** A read's status from its poll: data in (even the last good value while busy) is ready. */
export function readStatus(p: { data: unknown; error: (Error & { busy?: boolean }) | null; busy?: boolean }): ReadStatus {
  if (p.data !== null && p.data !== undefined) return "ready";
  if (p.error) return p.busy || p.error.busy ? "busy" : "error";
  return "loading";
}

/**
 * Where a panel stands: ready when every read it needs is in; otherwise the
 * first missing read (cheapest first) and its status.
 */
export function panelStatus(panel: Panel, reads: Record<ReadPart, ReadStatus>): { status: ReadStatus; waitingOn: ReadPart | null } {
  for (const part of needs(panel)) if (reads[part] !== "ready") return { status: reads[part], waitingOn: part };
  return { status: "ready", waitingOn: null };
}

/**
 * The reads of a panel that show their last good value: data is in, and the
 * newest read failed or came back stale. `reserve` is left out: the page
 * header and the state strip say it for every tab.
 */
export const behindReads = (panel: Panel, polls: Record<ReadPart, { data: unknown; error: unknown; stale?: boolean }>): ReadPart[] =>
  needs(panel).filter((p) => p !== "reserve" && polls[p].data != null && (polls[p].error != null || polls[p].stale === true));

export const EMPTY_ACCOUNTS: LedgerAccounts = { books: [], guarantees: [], filings: [], deposits: [], redeems: [], listing: { complete: true, problems: [] } };
export const EMPTY_HISTORY: LedgerHistory = { fees: [], income: [], capitalEvents: [], claimPayments: [], registrations: [] };

/**
 * The ledger the sections read, from whichever halves are in. A missing half
 * is empty here, so a panel must check `panelStatus` before it renders a
 * figure from that half (an empty list is not "no guarantees").
 */
export const composeLedger = (accounts: LedgerAccounts | null, history: LedgerHistory | null): Ledger => ({
  ...EMPTY_ACCOUNTS,
  ...EMPTY_HISTORY,
  ...(accounts ?? {}),
  ...(history ?? {}),
});
