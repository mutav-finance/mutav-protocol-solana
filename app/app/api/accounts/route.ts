import { BOOK_PAGE, guardedEnv, readAccountsCached, readAgencyPageCached } from "@/lib/server/chain";
import { errorResponse, readResponse } from "@/lib/server/respond";
import { isFresh } from "@/lib/server/read-cache";
import { jsonResponse } from "@/lib/serde";
import { mockEnabled, mockLedger } from "@/lib/server/mock";
import type { LedgerAccounts } from "@/lib/view";

/**
 * The ledger's account reads: guarantees, claim filings and the queue's
 * requests. What /reserve's coverage, claims and queue panels and /capital
 * need, without the history read (/api/history) they never wait on.
 *
 * `?agency=<agency key, 32 hex>&from=<seq>`: one page (at most BOOK_PAGE
 * records) of one agency book, by `agency_seq` (audit #4 A-1), cached per
 * `agency:from` with the heavy TTL and without the queue reads (audit #5
 * A-R3-3). `from` is a multiple of BOOK_PAGE, so a book has one cache key
 * per page.
 */
export async function GET(req: Request) {
  try {
    if (mockEnabled()) {
      const { books, guarantees, filings, deposits, redeems, listing } = (await mockLedger()).ledger;
      return jsonResponse({ books, guarantees, filings, deposits, redeems, listing } satisfies LedgerAccounts);
    }
    const q = new URL(req.url).searchParams;
    const agency = q.get("agency");
    if (agency !== null) {
      const from = Number(q.get("from") ?? "0");
      if (!/^[0-9a-f]{32}$/.test(agency) || !Number.isInteger(from) || from < 0 || from % BOOK_PAGE !== 0) {
        return jsonResponse({ error: `agency must be 32 hex digits and from a seq ≥ 0, a multiple of ${BOOK_PAGE}` }, { status: 400 });
      }
      return readResponse(await readAgencyPageCached(await guardedEnv(), { agency, from }));
    }
    return readResponse(await readAccountsCached(await guardedEnv(), { fresh: isFresh(req) }));
  } catch (e) {
    return errorResponse(e);
  }
}
