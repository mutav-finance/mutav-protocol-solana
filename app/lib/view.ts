/**
 * View models for /reserve and /operator: pure functions from decoded on-chain
 * accounts to rows the screens render. No numbers are invented here; each row
 * is a projection or a sum of account fields.
 */
import { assetsFor, redeemSizeError } from "@mutav-finance/mutav-protocol-solana";
import type {
  AgencyBook,
  ClaimFiling,
  DepositRequest,
  Guarantee,
  IncomeReceipt,
  Leg,
  PendingConfigChange,
  Product,
  ProtocolConfig,
  RedeemRequest,
  ReserveConfig,
  Coverage,
  VaultState,
} from "@mutav-finance/mutav-protocol-solana";
import { isParked, isQueued } from "@mutav-finance/mutav-protocol-solana";
import { bytesToHex } from "./serde";
import { fmtShares } from "./format";

export type Row<T> = { address: string; data: T };

/**
 * A guarantee read through its agency book: the account holds no agency key
 * (it is a PDA seed), so the row carries the book's (16 bytes, hex).
 */
export type GuaranteeRow = Row<Guarantee> & { agencyKey: string };

/** A claim payment, from its `ClaimPaid` event (a paid filing stores no time). */
export type ClaimPayment = {
  signature: string;
  ts: bigint;
  agencyKey: string;
  agencySeq: number;
  leg: number;
  amount: bigint;
  noticeRefHash: string;
};

/**
 * How far the lists can be trusted (audit #4 A-7): each list is reconciled
 * with the on-chain totals (the agency books against `VaultState`, each
 * book's listed records against its counters). `problems` empty = complete.
 */
export type ListCheck = { complete: boolean; problems: string[] };

/** A `DepositsFulfilled` / `RedeemsFulfilled` event, read from transaction history. */
export type CapitalEvent = {
  side: "deposit" | "redemption";
  signature: string;
  ts: bigint;
  fromSeq: bigint;
  toSeq: bigint;
  assets: bigint;
  shares: bigint;
  nav: bigint;
};

/** Everything /api/ledger returns besides the reserve snapshot. */
export type Ledger = {
  /** Fills of the capital queue, newest first (request accounts close when claimed). */
  capitalEvents: CapitalEvent[];
  /** Claim payments of the recent transactions on the reserve account, newest first. */
  claimPayments: ClaimPayment[];
  /** Registrations of the recent transactions (`GuaranteeRegistered`; the account stores no time). */
  registrations: { signature: string; ts: bigint; cover: bigint }[];
  /** The agency books of this reserve (ADR 0036): per-agency totals the program keeps. */
  books: Row<AgencyBook>[];
  /** The newest records of each book, at most a page per book and a hard cap in all. */
  guarantees: GuaranteeRow[];
  /** The guarantee and claim lists against the on-chain totals. */
  listing: ListCheck;
  /** Claim filings; a paid filing carries its payment and settlement (ADR 0019). */
  filings: Row<ClaimFiling>[];
  /** Guarantee-fee receipts (`IncomeReceipt` of kind FEE, ADR 0019). */
  fees: (Row<IncomeReceipt> & { blockTime: bigint | null })[];
  /** Swept issuer income statements (ADR 0017), one IncomeReceipt each. */
  income: (Row<IncomeReceipt> & { blockTime: bigint | null })[];
  deposits: Row<DepositRequest>[];
  redeems: Row<RedeemRequest>[];
  /**
   * Set when the history read answered before decoding every recent fill
   * (the RPC's transaction budget): `capitalEvents` lacks this many
   * transactions, which the next reads fill in.
   */
  fillsMissing?: number;
  /**
   * Recent transactions whose events this app's client cannot decode (a
   * program upgrade added an event): skipped and counted, never a failed
   * read (audit #5 A-R3-4).
   */
  eventsUndecoded?: number;
  /**
   * Unix seconds of the oldest transaction the event read covered, when the
   * page was full (older history exists); null or absent when it covered all
   * of it. Fills and claim payments before it are not in the ledger.
   */
  windowStart?: bigint | null;
};

/** The ledger's account reads (/api/accounts): what coverage, claims and the queue need. */
export type LedgerAccounts = Pick<Ledger, "books" | "guarantees" | "filings" | "deposits" | "redeems" | "listing">;
/** The ledger's history (/api/history): receipts, capital-queue fills and claim payments, the heavy read. */
export type LedgerHistory = Pick<Ledger, "fees" | "income" | "capitalEvents" | "claimPayments" | "registrations" | "fillsMissing" | "eventsUndecoded" | "windowStart">;

export type ReserveAddressesView = {
  config: string;
  state: string;
  vaultAuthority: string;
  shareMint: string;
  reserve: string;
  pendingDeposits: string;
  pendingRedemptions: string;
  claims: string;
  /** Money sent unasked, until the protocol admin books or returns it (ADR 0024). */
  unsolicited: string;
  /** Holds the minimum shares minted and locked at launch (ADR 0038 d1). */
  lockedShares: string;
  eventAuthority: string;
  /** The `ProtocolConfig` every reserve belongs to. */
  protocol: string;
};

/** BRS mint and reserve token-account facts, decoded from the SPL accounts. */
export type TokenFacts = {
  mint: string;
  mintOwner: string | null;
  freezeAuthority: string | null;
  supply: bigint | null;
  reserveFrozen: boolean;
};

/** The program's upgrade authority as its `ProgramData` account stores it; null: none, the program cannot be upgraded. */
export type ProgramFacts = { programData: string; upgradeAuthority: string | null };

/**
 * Who can upgrade the program, in words, from the `ProgramData` read. The
 * design is an upgrade multisig apart from the protocol admin (ADR 0020), so
 * a separate key is the expected state and the same key is a deviation.
 */
export function upgradeAuthorityNote(r: Pick<ReserveView, "program" | "protocol">): string {
  if (!r.program) return "not read: the program's ProgramData account was not found or could not be read";
  if (r.program.upgradeAuthority === null) return "the program cannot be upgraded";
  return r.program.upgradeAuthority === r.protocol.admin ? "the same key as the Reserve Admin; the design calls for a separate key" : "a separate key from the Reserve Admin, as designed";
}

/** What /api/reserve returns. */
export type ReserveView = {
  cluster: "localnet" | "devnet";
  programId: string;
  explorerRpc: string;
  addresses: ReserveAddressesView;
  /** `ProtocolConfig`: admin, pauser, guardians, the fee take, pause and the protocol-level handovers. */
  protocol: ProtocolConfig;
  /** This reserve's `ReserveConfig` (reserve `reserveIndex` of the cluster config). */
  config: ReserveConfig;
  state: VaultState;
  /** The products this reserve accepts (`product_mask`), every version found. */
  products: Row<Product>[];
  /** The §4 quantities recomputed from these accounts with the client's math mirror. */
  coverage: Coverage;
  /** Cluster time (unix seconds) and slot of the read. */
  now: bigint;
  slot: bigint;
  token: TokenFacts;
  /**
   * The income inbox (ADR 0017): the vault authority's associated token
   * account for BRS. Its balance is issuer income paid and not swept yet; it
   * never counts toward NAV.
   */
  incomeInbox: { address: string; exists: boolean; amount: bigint };
  /** ADR 0024: the `unsolicited` balance and what `skim` would move from each account. Absent in older fixtures. */
  unsolicited?: { balance: bigint; surplus: { reserve: bigint; pendingDeposits: bigint; claims: bigint } };
  /** The payments token account's SPL facts, for the watcher alert (absent in older reads and tests). */
  payments?: PaymentsFacts;
  /** Read from the program's `ProgramData` account. Absent when that account was not found (a program loaded without the upgradeable loader), when its read failed, and in older fixtures. */
  program?: ProgramFacts;
  /**
   * Live pending config changes (ADR 0038 d7) of the protocol and of this
   * reserve: at most one per target (absent in older reads and tests).
   */
  pendingConfigs?: PendingConfigRow[];
};

/** A pending config change and the config it applies to. */
export type PendingConfigRow = Row<PendingConfigChange> & { scope: "protocol" | "reserve" };

/** SPL facts of the payments token account (where pay_claim sends BRS). */
export type PaymentsFacts = {
  exists: boolean;
  /** Token-account owner (the wallet that can move the BRS out). */
  owner: string | null;
  mint: string | null;
  delegate: string | null;
  closeAuthority: string | null;
  frozen: boolean;
  /** PAYMENTS_OWNER from the server env: the owner the admin expects, when set. */
  expectedOwner: string | null;
};

/**
 * Watcher alerts on the payments account (AV-3 follow-up): every claim
 * payment lands there, so its owner changing, a delegate or close authority
 * appearing, or the owner being the operator key, is worth a red flag.
 */
export function paymentsAlerts(p: PaymentsFacts | undefined, c: Pick<ReserveConfig, "operator" | "reserveMint">): string[] {
  if (!p) return [];
  if (!p.exists) return ["the payments account does not exist"];
  const out: string[] = [];
  if (p.expectedOwner && p.owner !== p.expectedOwner) out.push(`its owner is ${p.owner}, not the expected ${p.expectedOwner} (PAYMENTS_OWNER): the owner changed`);
  if (p.owner === c.operator) out.push("it is owned by the operator key: a compromised operator could pay claims to itself");
  if (p.mint !== null && p.mint !== c.reserveMint) out.push("it is not a BRS account");
  if (p.delegate) out.push(`it has a delegate (${p.delegate}) who can move its BRS`);
  if (p.closeAuthority) out.push(`it has a close authority (${p.closeAuthority})`);
  if (p.frozen) out.push("it is frozen: pay_claim into it fails");
  return out;
}

/** `ClaimFiling.leg` ids of the rental product (LEG_DEFAULT = 1, LEG_EXIT = 2; 0 names no leg). Leg `n` is `Guarantee.legs[n − 1]`. */
export const LEG = { default: 1, exit: 2 } as const;
export const legName = (leg: number) => (leg === LEG.exit ? "exit" : "default");

/** A leg in reader words: the default leg is unpaid rent, the exit leg move-out debts. */
export const LEG_LABEL: Record<"default" | "exit", string> = { default: "unpaid rent", exit: "move-out debts" };

/** `Guarantee.status` (spec §3.5, ADR 0036). */
export const GUARANTEE_ACTIVE = 0;
export const GUARANTEE_CLOSED = 1;
export const GUARANTEE_ENDING = 2;
export const GUARANTEE_ENDED = 3;
export const GUARANTEE_EXHAUSTED = 4;
export const GUARANTEE_STATUS_LABEL: Record<number, string> = { 0: "active", 1: "closed", 2: "ending", 3: "ended", 4: "exhausted" };

export const CLAIM_FILED = 0;
export const CLAIM_PAID = 1;
export const CLAIM_WITHDRAWN = 2;
export const CLAIM_SETTLED = 3;
/** `ClaimFiling.flags`: paid on the protocol admin's approval. */
export const PAYOUT_ADMIN_PATH = 1;
export const DEPOSIT_FULFILLED = 1;

/** The reserve's config with the protocol's pause flag (the pause is protocol-wide, ADR 0033), for the checks that read both. */
export const withPause = (r: Pick<ReserveView, "config" | "protocol">) => ({ ...r.config, paused: r.protocol.paused !== 0 });

const ALL_OPS = ["guarantees", "deposits", "redemptions"] as const;

/**
 * What the program has open, in one plain line; when something is stopped, it
 * says what and why. Two freezes stop a claim payment: of the reserve token
 * account (nothing leaves it) and of the payments account (`pay_claim` cannot
 * pay into it). A pause, under-coverage and a halt do not.
 */
export function reserveStatus(r: Pick<ReserveView, "protocol" | "state" | "token" | "payments">): { text: string; fine: boolean } {
  const stopped = new Set<string>();
  const why: string[] = [];
  const frozen = r.token.reserveFrozen;
  const paymentsFrozen = r.payments?.frozen === true;
  if (frozen) {
    ALL_OPS.forEach((x) => stopped.add(x));
    why.push("reserve token account frozen by the BRS issuer");
  }
  if (r.protocol.paused !== 0) {
    ALL_OPS.forEach((x) => stopped.add(x));
    why.push("paused");
  }
  if (r.state.mode !== 0) {
    stopped.add("guarantees");
    stopped.add("redemptions");
    why.push("under-covered");
  }
  if (r.state.fulfilHalted) {
    stopped.add("deposits");
    stopped.add("redemptions");
    why.push("queue fills halted");
  }
  if (stopped.size === 0 && !paymentsFrozen) return { text: "Nothing paused: guarantees and queue fills run normally.", fine: true };
  const open = ALL_OPS.filter((x) => !stopped.has(x));
  const list = ALL_OPS.filter((x) => stopped.has(x)).join(", ");
  const ops = stopped.size ? `Stopped: new ${list} (${why.join("; ")}).${open.length ? ` Open: ${open.join(", ")}.` : ""} ` : "";
  const claims = frozen
    ? "Nothing can leave the frozen reserve token account, claim payments included."
    : paymentsFrozen
      ? "Claim payments are stopped: the payments account is frozen and cannot receive them."
      : "Claim payments are not stopped.";
  return { text: `${ops}${claims}`, fine: false };
}

export const MODE_LABEL = (mode: number) => (mode === 0 ? "Normal" : "UnderCovered");

/** A guarantee's short name: its agency key's first 4 bytes and its seq in that book. */
export const guaranteeName = (agencyKey: string, agencySeq: number) => `${agencyKey.slice(0, 8)}#${agencySeq}`;

// ── Coverage ────────────────────────────────────────────────────────────────

export type CoverageRow = {
  address: string;
  /** `guaranteeName`: the account stores no guarantee id (it is in `GuaranteeRegistered`). */
  id: string;
  /** The agency key (hex), the book the record belongs to. */
  agencyId: string;
  agencySeq: number;
  productId: number;
  productVersion: number;
  /** The four legs as stored (cover, paid, provision); unused legs are zero. */
  legs: Leg[];
  defaultRemaining: bigint;
  exitRemaining: bigint;
  remaining: bigint;
  provision: bigint;
  openClaims: number;
  /** Counted by its book and in `remaining_cover_total`: every status but CLOSED. */
  active: boolean;
  status: number;
};

const legLeft = (l: Leg | undefined) => (l ? l.cover - l.paid : 0n);

export function coverageRows(guarantees: GuaranteeRow[]): CoverageRow[] {
  return guarantees
    .map(({ address, agencyKey, data: g }) => ({
      address,
      id: guaranteeName(agencyKey, g.agencySeq),
      agencyId: agencyKey,
      agencySeq: g.agencySeq,
      productId: g.productId,
      productVersion: g.productVersion,
      legs: g.legs,
      defaultRemaining: legLeft(g.legs[0]),
      exitRemaining: legLeft(g.legs[1]),
      remaining: g.legs.reduce((s, l) => s + legLeft(l), 0n),
      provision: g.legs.reduce((s, l) => s + l.provision, 0n),
      openClaims: g.openClaims,
      active: g.status !== GUARANTEE_CLOSED,
      status: g.status,
    }))
    .sort((a, b) => Number(b.active) - Number(a.active) || (a.agencyId < b.agencyId ? -1 : a.agencyId > b.agencyId ? 1 : a.agencySeq - b.agencySeq));
}

/**
 * Why `close_guarantee(reason)` would be refused now (D26, strict ADR 0012,
 * `Guarantee::close_allowed`), or null: VOID only from ACTIVE with nothing
 * paid and no open claim; RELEASED from EXHAUSTED, or from ENDING / ENDED
 * once the claims tail has run out: `max(liability_end_ts, (end_recorded_day + 1)
 * × 86_400) + claims_tail_secs` (audit #5 L-P1-1).
 */
export function closeRefusal(
  g: { status: number; openClaims: number; legs: { paid: bigint }[]; liabilityEndTs: number; endRecordedDay: number },
  reason: number,
  product: Pick<Product, "claimsTailSecs"> | null,
  now: bigint,
): string | null {
  if (g.openClaims > 0) return "the guarantee has an open claim: pay it first";
  if (reason === 2) {
    if (g.status !== GUARANTEE_ACTIVE) return "VOID only reverses an active registration";
    if (g.legs.some((l) => l.paid > 0n)) return "VOID needs nothing paid on any leg";
    return null;
  }
  if (reason !== 1) return "reason must be 1 (RELEASED) or 2 (VOID)";
  if (g.status === GUARANTEE_EXHAUSTED) return null;
  if (g.status === GUARANTEE_ACTIVE) return "an active guarantee is never released directly (D26): record its liability end first, then wait out the claims tail";
  if (g.status !== GUARANTEE_ENDING && g.status !== GUARANTEE_ENDED) return "the guarantee is closed already";
  if (!product) return "the guarantee's product is not read here";
  const end = BigInt(g.liabilityEndTs);
  const recorded = BigInt(g.endRecordedDay + 1) * 86_400n;
  const tailEnd = (end > recorded ? end : recorded) + product.claimsTailSecs;
  return now <= tailEnd ? `the claims tail runs until ${tailEnd} (now ${now})` : null;
}

/** Sum of remaining cover over live guarantees: must equal `state.remaining_cover_total` when the list is complete. */
export const activeRemainingCover = (rows: CoverageRow[]) =>
  rows.filter((r) => r.active).reduce((s, r) => s + r.remaining, 0n);

export type AgencyRow = {
  agencyId: string;
  /** `AgencyBook.remaining_cover_sum`: remaining cover of the agency's live guarantees. */
  outstandingCover: bigint;
  activeGuarantees: number;
  claimsPaidTotal: bigint;
  provisions: bigint;
  /** Guarantees ever registered in the book (`next_agency_seq`). */
  registered: number;
};

/** Per-agency figures, straight from the agency books the program keeps (ADR 0036). */
export function agencyRows(books: Row<AgencyBook>[]): AgencyRow[] {
  return books
    .map(({ data: b }) => ({
      agencyId: bytesToHex(new Uint8Array(b.agencyKey)),
      outstandingCover: b.remainingCoverSum,
      activeGuarantees: b.guaranteeCount,
      claimsPaidTotal: b.claimsPaidSum,
      provisions: b.provisionsSum,
      registered: b.nextAgencySeq,
    }))
    .sort((a, b) => (b.outstandingCover > a.outstandingCover ? 1 : b.outstandingCover < a.outstandingCover ? -1 : 0));
}

/**
 * Audit #4 A-7: the books against `VaultState`, and each book's listed
 * records against its counters. A provider may truncate a scan, and the app
 * caps what it lists, so a short list must say so.
 */
export function reconcileListing(
  state: Pick<VaultState, "activeGuarantees" | "remainingCoverTotal" | "provisions" | "booksOpened">,
  books: Row<AgencyBook>[],
  guarantees: GuaranteeRow[],
  truncated: string[] = [],
): ListCheck {
  const problems = [...truncated];
  if (books.length !== state.booksOpened) problems.push(`${books.length} agency books read, ${state.booksOpened} opened on-chain`);
  const live = books.reduce((s, b) => s + b.data.guaranteeCount, 0);
  const cover = books.reduce((s, b) => s + b.data.remainingCoverSum, 0n);
  if (live !== state.activeGuarantees) problems.push(`the books count ${live} live guarantees, the reserve ${state.activeGuarantees}`);
  if (cover !== state.remainingCoverTotal) problems.push(`the books sum ${cover} of remaining cover, the reserve ${state.remainingCoverTotal}`);
  problems.push(...bookProblems(books, guarantees));
  return { complete: problems.length === 0, problems };
}

/** Each book's listed live records against its count and remaining cover (A-7; the page of one book, audit #5 A-R3-3). */
export function bookProblems(books: Row<AgencyBook>[], guarantees: GuaranteeRow[]): string[] {
  const problems: string[] = [];
  for (const { data: b } of books) {
    const key = bytesToHex(new Uint8Array(b.agencyKey));
    const mine = guarantees.filter((g) => g.agencyKey === key && g.data.status !== GUARANTEE_CLOSED);
    const left = mine.reduce((s, g) => s + g.data.legs.reduce((t, l) => t + legLeft(l), 0n), 0n);
    if (mine.length !== b.guaranteeCount || left !== b.remainingCoverSum) {
      problems.push(`agency ${key.slice(0, 8)}: ${mine.length} of ${b.guaranteeCount} live guarantees listed`);
    }
  }
  return problems;
}

// ── Claims timeline ─────────────────────────────────────────────────────────

/**
 * - `filed`: within the operator's limit per payment; pay_claim pays it.
 * - `needs_approval`: its provision is above `max_claim_per_call` and the
 *   Reserve Admin has not approved it (ADR 0021).
 * - `approved`: the admin approved exactly its provision; pay_claim pays it.
 */
export type ClaimStage = "filed" | "needs_approval" | "approved" | "paid" | "settled" | "withdrawn";

export const CLAIM_STAGE_LABEL: Record<ClaimStage, string> = {
  filed: "filed",
  needs_approval: "needs approval",
  approved: "approved",
  paid: "paid",
  settled: "settled",
  withdrawn: "withdrawn",
};

/** Filed and not paid yet, whatever its approval. */
export const isUnpaid = (s: ClaimStage) => s === "filed" || s === "needs_approval" || s === "approved";

/**
 * The stage of a filing. `maxClaimPerCall` unknown: an unapproved filing
 * reads as `filed`.
 */
export function claimStage(f: Pick<ClaimFiling, "status" | "provision" | "approvedAmount">, maxClaimPerCall?: bigint): ClaimStage {
  if (f.status === CLAIM_SETTLED) return "settled";
  if (f.status === CLAIM_PAID) return "paid";
  // ADR 0038 d5: the protocol admin withdrew it; its provision is released, nothing is paid.
  if (f.status === CLAIM_WITHDRAWN) return "withdrawn";
  // pay_claim checks `approved_amount == amount` above the cap, and the amount is the provision.
  if (f.approvedAmount > 0n && f.approvedAmount === f.provision) return "approved";
  if (maxClaimPerCall !== undefined && f.provision > maxClaimPerCall) return "needs_approval";
  return "filed";
}

export type ClaimRow = {
  filing: string;
  guarantee: string;
  /** `guaranteeName` of its guarantee, when the guarantee is listed. */
  guaranteeId: string;
  agencyKey: string | null;
  agencySeq: number | null;
  leg: "default" | "exit";
  /** `ClaimFiling.category` (ADR 0035). */
  category: number;
  noticeRefHash: string;
  provision: bigint;
  /** `approve_claim`'s amount (ADR 0021); 0 = not approved. */
  approvedAmount: bigint;
  /** When `approve_claim` ran (ADR 0039); 0 = not approved. */
  approvedAt: bigint;
  /** A paid filing paid exactly its provision. */
  amount: bigint | null;
  filedAt: bigint;
  /** From the `ClaimPaid` event when it is in the recent history; the filing stores no payment time. */
  paidAt: bigint | null;
  /** Not stored on the layout (the settlement hash is); always null. */
  settledAt: bigint | null;
  /** The filing's `settlement_hash` once `settle_payout` ran. A `LateSettlementRecorded` (filing reclaimed) is not joined here: it is the mutav-app event indexer's (spec §5.4, audit #5 E-P1-1). */
  pixE2eHash: string | null;
  stage: ClaimStage;
  /** Paid on the protocol admin's approval (`PAYOUT_ADMIN_PATH`). */
  adminPath: boolean;
  /** Seconds from filing to payment, when the payment time is known. */
  fileToPay: bigint | null;
  payToSettle: bigint | null;
};

/**
 * One row per claim filing. The filing records its payment and settlement
 * (ADR 0019); the program sets no settlement deadline. Pass `max_claim_per_call` to tell the filings that
 * need the Reserve Admin's approval (ADR 0021).
 */
export function claimsTimeline(ledger: Pick<Ledger, "guarantees" | "filings"> & Partial<Pick<Ledger, "claimPayments">>, maxClaimPerCall?: bigint): ClaimRow[] {
  const byAddress = new Map(ledger.guarantees.map((g) => [g.address, g]));
  const paidAt = new Map((ledger.claimPayments ?? []).map((p) => [`${p.agencyKey}:${p.agencySeq}:${p.noticeRefHash}`, p.ts]));
  return ledger.filings
    .map(({ address, data: f }): ClaimRow => {
      const settled = f.status === CLAIM_SETTLED;
      const paid = settled || f.status === CLAIM_PAID;
      const g = byAddress.get(f.guarantee);
      const notice = bytesToHex(new Uint8Array(f.noticeRefHash));
      const at = paid && g ? (paidAt.get(`${g.agencyKey}:${g.data.agencySeq}:${notice}`) ?? null) : null;
      const filedAt = BigInt(f.filedAt);
      return {
        filing: address,
        guarantee: f.guarantee,
        guaranteeId: g ? guaranteeName(g.agencyKey, g.data.agencySeq) : "",
        agencyKey: g?.agencyKey ?? null,
        agencySeq: g?.data.agencySeq ?? null,
        leg: legName(f.leg),
        category: f.category,
        noticeRefHash: notice,
        provision: f.provision,
        approvedAmount: f.approvedAmount,
        approvedAt: BigInt(f.approvedAt),
        amount: paid ? f.provision : null,
        filedAt,
        paidAt: at,
        settledAt: null,
        pixE2eHash: settled && !f.settlementHash.every((x) => x === 0) ? bytesToHex(new Uint8Array(f.settlementHash)) : null,
        stage: claimStage(f, maxClaimPerCall),
        adminPath: (f.flags & PAYOUT_ADMIN_PATH) !== 0,
        fileToPay: at !== null ? at - filedAt : null,
        payToSettle: null,
      };
    })
    .sort((a, b) => Number(b.filedAt - a.filedAt));
}

// ── Money flows ─────────────────────────────────────────────────────────────

export type FlowKind = "fee" | "income" | "claim" | "deposit" | "redemption";

/** A movement's name in the reserve's activity list and balance history. */
export const FLOW_KIND_LABEL: Record<FlowKind, string> = { fee: "Guarantee fee", income: "Issuer income", claim: "Claim payment", deposit: "Capital in", redemption: "Capital out" };

export type FlowRow = {
  kind: FlowKind;
  /** The account (fees, claims) or the transaction signature (fills, `isTx`). */
  account: string;
  isTx?: boolean;
  /** Unix seconds, or null when only a slot is known. */
  at: bigint | null;
  /** Into the reserve (+) or out of it (−), in BRS base units. */
  reserveDelta: bigint;
  /** MUTAV's take to the treasury, for fees and issuer income. */
  treasury: bigint;
  detail: string;
};

export type FlowTotals = {
  feesNetToReserve: bigint;
  feeTakeToTreasury: bigint;
  /** Issuer income swept into the reserve (ADR 0017); there is no take on it (ADR 0019). */
  incomeNetToReserve: bigint;
  claimsPaid: bigint;
  depositsIn: bigint;
  redemptionsOut: bigint;
};

export function moneyFlows(
  state: Pick<VaultState, "feesInTotal" | "feeTakeTotal" | "claimsPaidTotal" | "incomeTotal" | "depositedAssetsTotal" | "redeemedAssetsTotal">,
  ledger: Pick<Ledger, "fees" | "income" | "claimPayments" | "capitalEvents">,
): {
  totals: FlowTotals;
  rows: FlowRow[];
} {
  const rows: FlowRow[] = [];
  for (const f of ledger.fees) {
    rows.push({ kind: "fee", account: f.address, at: f.blockTime, reserveDelta: f.data.net, treasury: f.data.take, detail: `slot ${f.data.slot}` });
  }
  for (const i of ledger.income) {
    rows.push({ kind: "income", account: i.address, at: i.blockTime, reserveDelta: i.data.net, treasury: i.data.take, detail: `statement ${fmtPeriod(i.data.period)}` });
  }
  for (const p of ledger.claimPayments) {
    rows.push({ kind: "claim", account: p.signature, isTx: true, at: p.ts, reserveDelta: -p.amount, treasury: 0n, detail: LEG_LABEL[legName(p.leg)] });
  }
  for (const e of ledger.capitalEvents) {
    const n = e.toSeq - e.fromSeq + 1n;
    const requests = `${n} request${n === 1n ? "" : "s"}`;
    rows.push({
      kind: e.side,
      account: e.signature,
      isTx: true,
      at: e.ts,
      reserveDelta: e.side === "deposit" ? e.assets : -e.assets,
      treasury: 0n,
      detail: `${requests} · ${fmtShares(e.shares)} shares`,
    });
  }
  rows.sort((a, b) => Number((b.at ?? 0n) - (a.at ?? 0n)));
  return {
    totals: {
      feesNetToReserve: state.feesInTotal,
      feeTakeToTreasury: state.feeTakeTotal,
      incomeNetToReserve: state.incomeTotal,
      claimsPaid: state.claimsPaidTotal,
      // Lifetime totals; the deposit total includes the 10 BRS of locked minimum shares seeded at init (ADR 0038 d1).
      depositsIn: state.depositedAssetsTotal,
      redemptionsOut: state.redeemedAssetsTotal,
    },
    rows,
  };
}

/** A statement month `YYYYMM` as `YYYY-MM`. */
export const fmtPeriod = (period: number) => `${Math.floor(period / 100)}-${String(period % 100).padStart(2, "0")}`;

// ── Capital queue ───────────────────────────────────────────────────────────

export type QueueRow = {
  side: "deposit" | "redeem";
  address: string;
  seq: bigint;
  owner: string;
  /** BRS waiting (deposit) or shares waiting (redeem). */
  waiting: bigint;
  requestedAt: bigint;
  /** 1-based position among open requests on this side, FIFO. */
  position: number;
};

export function capitalQueue(
  state: Pick<VaultState, "depositHead" | "redeemHead">,
  ledger: Pick<Ledger, "deposits" | "redeems">,
): { deposits: QueueRow[]; redeems: QueueRow[] } {
  const deposits = ledger.deposits
    .filter((d) => isQueued(d.data) && d.data.seq >= state.depositHead)
    .sort((a, b) => Number(a.data.seq - b.data.seq))
    .map((d, i): QueueRow => ({
      side: "deposit",
      address: d.address,
      seq: d.data.seq,
      owner: d.data.owner,
      waiting: d.data.assets,
      requestedAt: d.data.requestedAt,
      position: i + 1,
    }));
  const redeems = ledger.redeems
    .filter((r) => isQueued(r.data) && r.data.seq >= state.redeemHead)
    .sort((a, b) => Number(a.data.seq - b.data.seq))
    .map((r, i): QueueRow => ({
      side: "redeem",
      address: r.address,
      seq: r.data.seq,
      owner: r.data.owner,
      waiting: r.data.shares,
      requestedAt: r.data.requestedAt,
      position: i + 1,
    }));
  return { deposits, redeems };
}

/** Config fields shown on /admin, as label/value pairs (raw on-chain values). */
export function configSummary(p: ProtocolConfig, c: ReserveConfig) {
  return {
    roles: { admin: p.admin, operator: c.operator, pauser: p.pauser, mutavCapitalWallet: c.mutavCapitalWallet },
    accounts: { treasuryAccount: c.treasuryAccount, paymentsAccount: c.paymentsAccount, reserveMint: c.reserveMint, shareMint: c.shareMint },
    params: {
      coverageRatioBps: c.coverageRatioBps,
      feeTakeBps: p.feeTakeBps,
      featureFlags: c.featureFlags,
      paused: p.paused !== 0,
    },
    caps: c.caps,
    allowlistRoot: bytesToHex(new Uint8Array(c.investorAllowlistRoot)),
  };
}

// ── Investor ────────────────────────────────────────────────────────────────

/** One of the connected investor's queue entries, with the actions the program would accept now. */
export type InvestorRequest = {
  side: "deposit" | "redeem";
  address: string;
  seq: bigint;
  status: string;
  requestedAt: bigint;
  /** BRS escrowed (deposit) or shares still waiting (redeem). */
  waiting: bigint;
  /** Deposit: shares to claim once fulfilled. Redeem: BRS filled and not yet claimed. */
  claimable: bigint;
  /** 1-based FIFO position among open requests on its side; null once nothing waits. */
  position: number | null;
  /** Instructions whose rules the request meets (spec §5.5); the program still decides. */
  actions: ("cancel_deposit" | "claim_shares" | "cancel_redeem" | "claim_assets")[];
};

/**
 * The `request_redeem` size rule (ADR 0029) as the program applies it, at
 * NAV now (a PREVIEW): `value` and the `remainder` left in the share account
 * are priced with `assetsFor`. Below `min_request` only a full exit of the
 * canonical share associated token account passes (the app always debits
 * that account, so `canonical` defaults to true). `balance` null: unknown,
 * read as no balance left behind.
 */
export function redeemSizeCheck(
  shares: bigint,
  balance: bigint | null,
  sharesOutstanding: bigint,
  netAssets: bigint,
  caps: Pick<ReserveConfig["caps"], "minRequest" | "maxRequest">,
  canonical = true,
): "RequestTooSmall" | "RequestTooLarge" | null {
  const value = assetsFor(shares, sharesOutstanding, netAssets);
  const left = balance !== null && balance > shares ? balance - shares : 0n;
  return redeemSizeError(value, assetsFor(left, sharesOutstanding, netAssets), canonical, caps.minRequest, caps.maxRequest);
}

export function investorRequests(
  owner: string | null,
  state: Pick<VaultState, "depositHead" | "redeemHead">,
  ledger: Pick<Ledger, "deposits" | "redeems">,
): InvestorRequest[] {
  if (!owner) return [];
  const q = capitalQueue(state, ledger);
  const depPos = new Map(q.deposits.map((x) => [x.address, x.position]));
  const redPos = new Map(q.redeems.map((x) => [x.address, x.position]));
  const deposits = ledger.deposits
    .filter((d) => d.data.owner === owner)
    .map((d): InvestorRequest => {
      const pending = isQueued(d.data);
      const parked = isParked(d.data);
      return {
        side: "deposit",
        address: d.address,
        seq: d.data.seq,
        status: pending ? "pending" : parked ? "parked" : "fulfilled",
        requestedAt: d.data.requestedAt,
        waiting: pending || parked ? d.data.assets : 0n,
        claimable: pending || parked ? 0n : d.data.sharesOut,
        position: depPos.get(d.address) ?? null,
        actions: pending || parked ? ["cancel_deposit"] : ["claim_shares"],
      };
    });
  const redeems = ledger.redeems
    .filter((r) => r.data.owner === owner)
    .map((r): InvestorRequest => {
      const actions: InvestorRequest["actions"] = [];
      const pending = isQueued(r.data);
      // A parked request (ADR 0030) is out of the queue; its owner collects the shares.
      const parked = isParked(r.data);
      if (pending || parked) actions.push("cancel_redeem");
      else actions.push("claim_assets");
      return {
        side: "redeem",
        address: r.address,
        seq: r.data.seq,
        status: pending ? "pending" : parked ? "parked" : "filled",
        requestedAt: r.data.requestedAt,
        waiting: pending || parked ? r.data.shares : 0n,
        claimable: pending || parked ? 0n : r.data.assetsOut,
        position: redPos.get(r.address) ?? null,
        actions,
      };
    });
  return [...deposits, ...redeems].sort((a, b) => Number(b.requestedAt - a.requestedAt) || (a.side < b.side ? -1 : 1));
}
