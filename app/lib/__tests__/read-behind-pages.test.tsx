import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { coverageFromAccounts } from "@mutav-finance/mutav-protocol-solana";
import { AdminPage } from "@/components/admin/AdminPage";
import { InvestmentPage } from "@/components/investment/InvestmentPage";
import { OperatorPage } from "@/components/operator/OperatorPage";
import { EMPTY_ACCOUNTS, composeLedger } from "../client/reserve-reads";
import type { ReserveView } from "../view";
import { config, protocol, state } from "./fixtures";

// The pages read through usePoll: each test sets what every route answered and whether that read is behind.
const h = vi.hoisted(() => {
  const poll = (data: unknown, behind: "busy" | "failed" | null = null) => ({ data, error: behind ? new Error("HTTP 502") : null, loading: false, updatedAt: 1, behind, refresh: async () => {} });
  return { poll, by: {} as Record<string, ReturnType<typeof poll>> };
});
vi.mock("@/lib/client/use-poll", async (orig) => ({ ...(await orig<object>()), usePoll: (url: string) => h.by[url.split("?")[0]!] ?? h.poll(null) }));
vi.mock("@/components/WalletProvider", async (orig) => ({ ...(await orig<object>()), useWallet: () => ({ address: null, account: null, wallet: null, wallets: [] }) }));
// /admin's three sections need a full Squads and config fixture; the strip is the page shell's, above them.
vi.mock("@/components/admin/General", () => ({ General: () => null }));
vi.mock("@/components/admin/Money", () => ({ Money: () => null }));
vi.mock("@/components/admin/Allocation", () => ({ Allocation: () => null }));

const NONE = "11111111111111111111111111111111";
const cfg = config({ operator: NONE, mutavCapitalWallet: NONE, treasuryAccount: NONE, paymentsAccount: NONE, reserveMint: NONE } as never);
// Every counter the three pages read, at zero: the shared fixture carries only what the lib tests need.
const st = state({
  navPerShare: 1_000_000_000n, coverageRequired: 0n, pendingDepositsTotal: 0n, pendingRedeemShares: 0n, claimableAssetsTotal: 0n, activeGuarantees: 0,
  nextDepositSeq: 0n, nextRedeemSeq: 0n, fulfilHalted: false, lastRefreshTs: 1_797_343_000n, lastRefreshSlot: 1n, incomeTotal: 0n, inflowNav: 0n,
  depositedAssetsTotal: 0n, mintedSharesTotal: 0n, redeemedSharesTotal: 0n, redeemedAssetsTotal: 0n, booksOpened: 0, guaranteesCreated: 0n,
  closedHistoryCount: 0n, mutationSeq: 0n, navGuardBaseline: 0n, newCoverDayBuckets: Array(31).fill(0), newCoverDayAnchor: 0, unsolicitedTotal: 0n,
  backstopTotal: 0n, burnedSurplusSharesTotal: 0n,
} as never);
const reserve = {
  cluster: "localnet",
  programId: NONE,
  explorerRpc: "",
  addresses: Object.fromEntries(["config", "state", "vaultAuthority", "shareMint", "reserve", "pendingDeposits", "pendingRedemptions", "claims", "unsolicited", "lockedShares", "eventAuthority", "protocol"].map((k) => [k, NONE])),
  protocol: protocol(),
  config: cfg,
  state: st,
  products: [],
  coverage: coverageFromAccounts(cfg, st),
  now: 1_797_343_400n,
  slot: 1n,
  token: { mint: NONE, mintOwner: null, freezeAuthority: null, supply: null, reserveFrozen: false },
  incomeInbox: { address: NONE, exists: true, amount: 0n },
} as unknown as ReserveView;
const ledger = { reserve, ledger: composeLedger(null, null) };

const text = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<[^>]+>/g, " ");
const OUT_OF_DATE = "Figures on this page may be out of date: wait for a current read before you sign or export.";

beforeEach(() => {
  h.by = {};
});

describe("the pages that build transactions say when a read is behind", () => {
  const pages = [
    ["/operator", <OperatorPage key="o" />, "/api/ledger", ledger],
    ["/admin", <AdminPage key="a" />, "/api/ledger", ledger],
    ["/capital", <InvestmentPage key="c" />, "/api/reserve", reserve],
  ] as const;
  for (const [route, page, url, data] of pages) {
    it(`${route}: no strip while the read is current`, () => {
      h.by[url] = h.poll(data);
      const t = text(page);
      expect(t).toContain("Reserve balance");
      expect(t).not.toContain("out of date");
    });
    it(`${route}: a failed read shows the last good figures with the strip`, () => {
      h.by[url] = h.poll(data, "failed");
      const t = text(page);
      expect(t).toContain("Reserve balance");
      expect(t).toContain("The last read failed: showing the last good read (reserve snapshot of 2026-12-15 14:03:20 UTC), retrying.");
      expect(t).toContain(OUT_OF_DATE);
    });
    it(`${route}: a frozen reserve token account is shown, read current or not`, () => {
      const frozen = { ...reserve, token: { ...reserve.token, reserveFrozen: true } };
      h.by[url] = h.poll(url === "/api/ledger" ? { ...ledger, reserve: frozen } : frozen);
      expect(text(page)).toContain("Nothing can leave the frozen reserve token account, claim payments included.");
    });
  }
  it("/operator: an activity read that is behind shows the strip too", () => {
    h.by["/api/ledger"] = h.poll(ledger);
    h.by["/api/operator"] = h.poll({ activity: [], rolesChanged: null, rolesScanned: 0 }, "busy");
    expect(text(<OperatorPage />)).toContain(`The chain is busy: showing the last good read (reserve snapshot of 2026-12-15 14:03:20 UTC), retrying. ${OUT_OF_DATE}`);
  });
  it("/admin: a Squads read that is behind shows the strip too", () => {
    h.by["/api/ledger"] = h.poll(ledger);
    h.by["/api/squads"] = h.poll({ configured: false }, "busy");
    expect(text(<AdminPage />)).toContain(`The chain is busy: showing the last good read (reserve snapshot of 2026-12-15 14:03:20 UTC), retrying. ${OUT_OF_DATE}`);
  });
  it("/capital: a queue read that is behind shows the strip too", () => {
    h.by["/api/reserve"] = h.poll(reserve);
    h.by["/api/accounts"] = h.poll(EMPTY_ACCOUNTS, "busy");
    expect(text(<InvestmentPage />)).toContain(`The chain is busy: showing the last good read (reserve snapshot of 2026-12-15 14:03:20 UTC), retrying. ${OUT_OF_DATE}`);
  });
});
