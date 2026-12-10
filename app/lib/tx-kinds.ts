/**
 * The transactions the app can compose, as sent from the browser to
 * /api/tx/build. 32-byte references travel as hex; amounts as bigint.
 * Shared by the server composer and the client forms.
 */
/**
 * A guarantee on the layout pass (ADR 0036): its agency key (16 bytes of
 * hex, the book) and its `agency_seq` in that book. The account stores
 * neither id nor agency, so every guarantee instruction names it this way.
 */
export type GuaranteeKey = { agencyKey: string; agencySeq: number };

/**
 * `approve_claims`: the most approvals one proposal holds. The member's
 * create transaction binds at four (1,161 of 1,232 bytes, measured by
 * tests/tests/compute.rs `approve_claim_batch_capacity`); mirror of
 * scripts/devnet/lib/compute.ts.
 */
export const MAX_APPROVALS_PER_PROPOSAL = 4;


export type OperatorTx =
  /**
   * `agencyId` (32 bytes of hex) derives the agency key; the book is opened
   * in the same transaction when missing, and the seq is the book's next.
   * Covers by leg of the rental product: `defaultCover` leg 1, `exitCover`
   * leg 2. Product: the reserve's newest active one unless named.
   */
  | {
      kind: "register_guarantee";
      id: string;
      agencyId: string;
      /** `refs_root`: the salted commitment to the lease documents (ADR 0036). */
      refsHash: string;
      defaultCover: bigint;
      exitCover: bigint;
      productId?: number;
      productVersion?: number;
      riskBand?: number;
    }
  /**
   * Why and when the liability ends (ADR 0012, ADR 0036): `reason` indexes the
   * product's `end_reason_rules` (rental v1: 1 keys returned at `ts`, 2
   * guarantor notice from now). Starts the claims tail.
   */
  | ({ kind: "record_liability_end"; reason: number; ts?: number } & GuaranteeKey)
  /**
   * D26 (strict ADR 0012): `reason` 2 VOID only from ACTIVE with nothing
   * paid; 1 RELEASED (default) from EXHAUSTED, or ENDING / ENDED once the
   * claims tail has run out. Never ACTIVE → RELEASED.
   */
  | ({ kind: "close_guarantee"; reason?: 1 | 2 } & GuaranteeKey)
  | { kind: "contribute_fees"; invoiceRefHash: string; amount: bigint }
  /** ADR 0017: sweep one issuer income statement from the income inbox into the reserve. `period` is YYYYMM. */
  | { kind: "sweep_income"; incomeRefHash: string; period: number; amount: bigint }
  /**
   * `category` 1 unpaid obligation (default), 2 charges, 3 damage … (ADR 0035).
   * `debtCalcHash`: the commitment to the liquidated amount (the debt
   * calculation); `accruedUntilTs`: the last day the debt accrued to (unix
   * seconds, not in the future). Both required: the program records them as given.
   */
  | ({ kind: "file_claim"; leg: 1 | 2; category?: number; amount: bigint; noticeRefHash: string; accruedUntilTs: number; debtCalcHash: string } & GuaranteeKey)
  /**
   * ADR 0036 decision 15c: replace the guarantee's `refs_root` (no cover or
   * money effect). `expectedRefsRoot` is the root the operator saw; a stale
   * one is refused. `reason` 1 addendum, 2 correction, 3 beneficiary change, 4 other.
   */
  | ({ kind: "amend_refs"; expectedRefsRoot: string; newRefsRoot: string; reason: 1 | 2 | 3 | 4 } & GuaranteeKey)
  /** Pays exactly the filing's provision: `amount` is sent as `expected_amount` (ADR 0021). */
  | ({ kind: "pay_claim"; leg?: 1 | 2; amount: bigint; noticeRefHash: string } & GuaranteeKey)
  | ({ kind: "settle_payout"; noticeRefHash: string; pixE2eHash: string } & GuaranteeKey);

/** The allowlisted capital provider's instructions (spec §5.5); `seq` names the owner's request. */
export type InvestorTx =
  /** `minSharesOut`: the owner's price limit (ADR 0023); 0 or absent = none. */
  | { kind: "request_deposit"; assets: bigint; minSharesOut?: bigint }
  | { kind: "cancel_deposit"; seq: bigint }
  | { kind: "claim_shares"; seq: bigint }
  /** `minAssetsOut`: the owner's price limit (ADR 0023); 0 or absent = none. */
  | { kind: "request_redeem"; shares: bigint; minAssetsOut?: bigint }
  | { kind: "cancel_redeem"; seq: bigint }
  | { kind: "claim_assets"; seq: bigint };

export type PublicTx =
  | { kind: "refresh" }
  /**
   * Permissionless crank (spec §5.8, ADR 0026): moves a queue head over dead
   * seqs (parked or closed requests). No signer; the connected wallet pays the fee.
   * `max`: request accounts read, 1–24 (default 16).
   */
  | { kind: "advance_queue_head"; queue: "deposit" | "redeem"; max?: number }
  /** Applies the pending config change of `target` once ready, before it expires (ADR 0038 d7). Any wallet. */
  | { kind: "activate_config_change"; target: ConfigTarget }
  /** Moves the untracked surplus of `reserve`, `pending_deposits` or `claims` into `unsolicited` (ADR 0024). Any wallet. */
  | { kind: "skim"; account: SkimAccount };

/** `skim(account)`: 0 `reserve`, 1 `pending_deposits`, 2 `claims`. */
export type SkimAccount = 0 | 1 | 2;

/** Where `return_unsolicited` takes money from (ADR 0024 §3). */
export type UnsolicitedSourceDraft = "unsolicited" | "pending_redemptions_surplus" | "foreign" | "lamports";

/** Which config a pending change applies to: the `ProtocolConfig` or this reserve's `ReserveConfig`. */
export type ConfigTarget = "protocol" | "reserve";

/**
 * The veto of a pending cover adjustment (ADR 0032; audit #3 NEW-R3-6),
 * signed directly by the operator, the pauser or a guardian. `id`: the
 * guarantee id, 32 bytes of hex.
 */
export type CoverVetoTx = { kind: "cancel_cover_adjustment" } & GuaranteeKey;

/**
 * Signed by the proposed key itself: the operator or pauser (ADR 0020,
 * 1 = operator `accept_operator`, 2 = pauser `accept_role`), or the admin
 * (`accept_admin`, from `pending_admin_ready_at`, 24 h after the proposal,
 * until it expires).
 */
export type RoleTx = { kind: "accept_role"; role: 1 | 2 } | { kind: "accept_admin" };

/**
 * Destinations (ADR 0034 §7): 1 payments, 2 treasury (reserve), 3 rent
 * collector and 4 compliance account (protocol; audit #5 R5T-2). Proposed by the admin; anyone activates it after its
 * delay and before it expires (72 h after ready); the admin, the pauser or a
 * guardian vetoes it.
 */
export type DestinationKind = 1 | 2 | 3 | 4;
export type DestinationTx =
  | { kind: "activate_destination"; destination: DestinationKind }
  | { kind: "cancel_destination"; destination: DestinationKind }
  /**
   * The direct veto of a pending config change (ADR 0038 d7) by the pauser
   * key or a guardian: `cancel_config_change`, signed by the connected
   * wallet. The admin's veto is the Squads proposal `cancel_config_change`.
   */
  | { kind: "veto_config_change"; target: ConfigTarget }
  /**
   * The direct veto of a pending admin handover (ADR 0034 decision 7) by the
   * pauser key or a guardian: `cancel_pending(3)`, signed by the connected
   * wallet. The admin's own cancel is the Squads proposal `cancel_pending`.
   */
  | { kind: "veto_admin" };

/** `PriceParams` fields the admin may change through `set_config` (spec §7). Addresses travel as base58. */
export type PriceDraft = Partial<{
  tesouroPriceAccount: string;
  p0: bigint;
  t0: bigint;
  yMaxBps: number;
  maxStalenessSecs: bigint;
  maxDeviationBps: number;
  maxNavMoveBps: number;
}>;

/** NAV per share range (`NAV_SCALE`) a fill or halt clear may run at (ADR 0023). */
export type NavBoundsDraft = { min: bigint; max: bigint };

/** The caps the /admin forms edit; compose takes no other key from a request (audit #3 A-R3-10). */
export const EDITABLE_CAPS = ["maxTvl", "maxCoverPerGuarantee", "maxClaimPerCall", "maxClaimPerPeriod", "minRequest", "maxRequest"] as const;
export type EditableCap = (typeof EDITABLE_CAPS)[number];

export type AdminTx =
  /** `navBounds` defaults to the current NAV ± `DEFAULT_NAV_TOLERANCE_BPS`. */
  | { kind: "fulfil_deposits"; count: number; navBounds?: NavBoundsDraft }
  | { kind: "fulfil_redeems"; count: number; maxAssets: bigint; navBounds?: NavBoundsDraft }
  | { kind: "pause" }
  | { kind: "unpause" }
  | { kind: "clear_fulfil_halt"; navBounds?: NavBoundsDraft }
  /** Protocol-wide settings (ADR 0033): `set_protocol_config`. */
  | {
      kind: "set_protocol_config";
      /** MUTAV's take from each guarantee fee, `≤ MAX_FEE_TAKE_BPS` (3_000). */
      feeTakeBps?: number;
      /** The floor every reserve's `coverage_ratio_bps` must keep. */
      minCoverageRatioBps?: number;
      /** The ceiling of every reserve's cover adjustment cap. */
      maxCoverAdjustBpsCeiling?: number;
    }
  | {
      kind: "set_reserve_config";
      coverageRatioBps?: number;
      /**
       * Only `EDITABLE_CAPS`; compose refuses any other key. The locked
       * carves (`stressBuffer`, ADR 0028; `maxQueueWaitSecs`,
       * `maxReinstateAge`; `maxCoverAdjustBps`, field 113) are carried from
       * the chain, so the app never proposes a change to them.
       */
      caps?: Partial<Record<EditableCap, bigint>>;
      /** `caps.max_nav_move_bps`, the NAV-move guard (spec §7), 0–10_000. */
      maxNavMoveBps?: number;
    }
  /** The root of the server's ALLOWLIST (A9); `owners`, when sent, must be that same list or the server refuses. */
  | { kind: "set_allowlist_root"; owners?: string[] }
  /** Clear a pending handover before it is accepted (1 operator, 2 pauser, 3 admin). */
  | { kind: "cancel_pending"; role: 1 | 2 | 3 }
  /** Propose the next admin: it accepts from 24 h later, within 72 h (ADR 0034 decision 7). */
  | { kind: "propose_admin"; key: string }
  /** Propose a new destination account (see `DestinationTx`). */
  | { kind: "propose_destination"; destination: DestinationKind; account: string }
  /**
   * A new version of an existing product, with its rules copied from the
   * version before (a new product id comes from the deploy scripts); the
   * timing fields and the terms hash may change.
   */
  | { kind: "create_product"; productId: number; version: number; claimsTailSecs?: bigint; guarantorNoticeSecs?: bigint; termsHash?: string }
  | { kind: "activate_product"; productId: number; version: number }
  | { kind: "retire_product"; productId: number; version: number }
  /** Propose new operator and pauser keys (distinct from the admin and each other); each new key then signs `accept_role` (ADR 0020). */
  | { kind: "set_roles"; operator: string; pauser: string }
  /** Pauser key or admin, no time lock: clears the operator at once. */
  | { kind: "revoke_operator" }
  /**
   * Approve the exact amount of a filed claim above `max_claim_per_call`
   * (ADR 0021). `filing` is the ClaimFiling address; the server re-reads it and
   * binds the amount to its provision and the revision to its revision.
   */
  | ({ kind: "approve_claim"; filing: string } & GuaranteeKey)
  /**
   * The daily batch (Julia 2026-12-08): up to `MAX_APPROVALS_PER_PROPOSAL`
   * approve_claim in one Squads proposal, each checked as `approve_claim`.
   */
  | { kind: "approve_claims"; claims: ({ filing: string } & GuaranteeKey)[] }
  /**
   * Park a pending request (ADR 0030): `cancel_deposit` / `cancel_redeem`
   * signed by the admin, owner = the request's owner. Nothing moves; the owner
   * collects the escrow later.
   */
  | { kind: "park_deposit"; seq: bigint }
  | { kind: "park_redeem"; seq: bigint }
  /** Veto the pending config change of `target` (ADR 0038 d7); its rent goes back to its payer. */
  | { kind: "cancel_config_change"; target: ConfigTarget }
  /**
   * Withdraw a filed, unpaid claim (ADR 0038 d5): releases exactly its
   * provision, pays nothing. The server binds the amount and revision to the
   * filing on chain.
   */
  | ({ kind: "withdraw_filing"; filing: string } & GuaranteeKey)
  /**
   * One agency's exposure limit (ADR 0038 d3), in base units. A first limit
   * or a lower one applies at once; a raise or `0` (off) is proposed with
   * `propose_config_change` and waits the config delay.
   */
  | { kind: "set_agency_exposure_limit"; agencyKey: string; limit: bigint }
  /** Moves BRS from the income inbox to `unsolicited`, after every issuer statement of the period was swept (ADR 0024). */
  | { kind: "classify_unsolicited"; amount: bigint }
  /**
   * Books BRS from `unsolicited` into the reserve (ADR 0024): no shares, no
   * fee take. `refHash` (hex) commits to the original transfer, or for a
   * backstop to the founders' signed decision record.
   */
  | { kind: "book_unsolicited"; amount: bigint; refHash: string; backstop: boolean }
  /**
   * Sends unsolicited money to MUTAV's compliance account (audit #5 R5T-2,
   * design B), which screens and refunds the sender off-chain. `transferSig`
   * names the original transfer (ADR 0024; checked on the server, `ref_hash`
   * = sha256 of the signature bytes). `from` and `mint` name the account
   * for `foreign` (a token account of the vault authority) and `lamports` (a
   * program account or the vault authority). `burn` burns surplus shares
   * (`pending_redemptions_surplus` only).
   */
  | { kind: "return_unsolicited"; source: UnsolicitedSourceDraft; amount: bigint; transferSig: string; burn?: boolean; from?: string; mint?: string };

export type TxRequest = OperatorTx | InvestorTx | PublicTx | RoleTx | AdminTx | CoverVetoTx | DestinationTx;
export type TxKind = TxRequest["kind"];

/**
 * Who signs each kind on chain, and so how this app sends it (Julia
 * 2026-12-10). Checked against the program's signer constraints in
 * lib/__tests__/signer-groups.test.ts; `satisfies` makes an unclassified kind
 * a type error.
 * - `admin`: only the admin (the Squads multisig off localnet). /admin
 *   exports it for the Squads app; /api/tx/build refuses it off localnet.
 * - `role`: a role key (pauser, guardian, proposed key; the admin may also
 *   sign some). The connected wallet signs it on every cluster.
 * - `anyone`: permissionless. The connected wallet signs it on every cluster.
 * - `operator`, `investor`: signed by those keys on their own pages.
 */
export type SignerGroup = "admin" | "role" | "anyone" | "operator" | "investor";
export const SIGNER_GROUP = {
  fulfil_deposits: "admin",
  fulfil_redeems: "admin",
  unpause: "admin",
  clear_fulfil_halt: "admin",
  set_protocol_config: "admin",
  set_reserve_config: "admin",
  set_allowlist_root: "admin",
  set_roles: "admin",
  // Roles 1 and 2 are the admin's alone; the pauser's or a guardian's veto of role 3 is `veto_admin`.
  cancel_pending: "admin",
  propose_admin: "admin",
  propose_destination: "admin",
  create_product: "admin",
  activate_product: "admin",
  // shortcut: the pause set may also retire (plan D14) but /admin only exports it; pause already stops new guarantees.
  retire_product: "admin",
  approve_claim: "admin",
  approve_claims: "admin",
  park_deposit: "admin",
  park_redeem: "admin",
  cancel_config_change: "admin",
  withdraw_filing: "admin",
  set_agency_exposure_limit: "admin",
  classify_unsolicited: "admin",
  book_unsolicited: "admin",
  return_unsolicited: "admin",
  pause: "role",
  revoke_operator: "role",
  cancel_cover_adjustment: "role",
  cancel_destination: "role",
  veto_config_change: "role",
  veto_admin: "role",
  accept_role: "role",
  accept_admin: "role",
  refresh: "anyone",
  advance_queue_head: "anyone",
  skim: "anyone",
  activate_config_change: "anyone",
  activate_destination: "anyone",
  register_guarantee: "operator",
  record_liability_end: "operator",
  amend_refs: "operator",
  close_guarantee: "operator",
  contribute_fees: "operator",
  sweep_income: "operator",
  file_claim: "operator",
  pay_claim: "operator",
  settle_payout: "operator",
  request_deposit: "investor",
  cancel_deposit: "investor",
  claim_shares: "investor",
  request_redeem: "investor",
  cancel_redeem: "investor",
  claim_assets: "investor",
} as const satisfies Record<TxKind, SignerGroup>;

const kindsIn = (g: SignerGroup): ReadonlySet<TxKind> => new Set((Object.keys(SIGNER_GROUP) as TxKind[]).filter((k) => SIGNER_GROUP[k] === g));
/** Only the admin multisig signs these: exported for the Squads app, never wallet-signed off localnet. */
export const ADMIN_KINDS = kindsIn("admin");
export const OPERATOR_KINDS = kindsIn("operator");

/** Which configured role the program checks as signer, for the UI warning. */
export function expectedSigner(kind: TxKind): "operator" | "admin" | "pauser-or-admin" | "operator, pauser or guardian" | "admin, pauser or guardian" | "investor" | "anyone" | "proposed key" {
  if (kind === "accept_role" || kind === "accept_admin") return "proposed key";
  if (kind === "cancel_cover_adjustment") return "operator, pauser or guardian";
  if (kind === "cancel_destination" || kind === "veto_config_change" || kind === "veto_admin") return "admin, pauser or guardian";
  if (kind === "activate_destination" || kind === "activate_config_change") return "anyone";
  if (OPERATOR_KINDS.has(kind)) return "operator";
  if (ADMIN_KINDS.has(kind)) return "admin";
  if (kind === "pause" || kind === "revoke_operator") return "pauser-or-admin";
  if (kind === "refresh" || kind === "advance_queue_head" || kind === "skim") return "anyone";
  return "investor";
}

/**
 * Sentence-case names for the instructions the consoles send, shown on tabs
 * and buttons with the instruction name as a small mono sub-label.
 */
export const IX_LABEL: Record<string, string> = {
  register_guarantee: "Register guarantee",
  contribute_fees: "Guarantee fee",
  sweep_income: "Issuer income",
  file_claim: "File claim",
  pay_claim: "Pay claim",
  settle_payout: "Settle payout",
  close_guarantee: "Close guarantee",
  record_liability_end: "Record liability end",
  amend_refs: "Amend documents",
  pause: "Pause",
  unpause: "Unpause",
  revoke_operator: "Revoke operator",
  clear_fulfil_halt: "Reopen queue fills",
  set_protocol_config: "Change protocol settings",
  set_reserve_config: "Change reserve settings",
  propose_role: "Propose keys",
  accept_role: "Accept role",
  cancel_pending: "Cancel handover",
  propose_admin: "Propose admin",
  accept_admin: "Accept admin",
  propose_destination: "Propose destination",
  activate_destination: "Activate destination",
  cancel_destination: "Veto destination",
  create_product: "New product version",
  activate_product: "Activate product",
  retire_product: "Retire product",
  set_allowlist_root: "Set allowlist root",
  fulfil_deposits: "Fill deposits",
  fulfil_redeems: "Fill redemptions",
  park_deposit: "Set aside request",
  park_redeem: "Set aside request",
  advance_queue_head: "Advance queue head",
  approve_claim: "Approve claim",
  approve_claims: "Approve claims",
  cancel_cover_adjustment: "Veto cover adjustment",
  propose_config_change: "Propose config change",
  activate_config_change: "Apply config change",
  cancel_config_change: "Veto config change",
  veto_config_change: "Veto config change",
  veto_admin: "Veto admin handover",
  withdraw_filing: "Withdraw claim",
  set_agency_exposure_limit: "Set agency exposure limit",
  skim: "Skim untracked BRS",
  classify_unsolicited: "Classify inbox money",
  book_unsolicited: "Book unsolicited money",
  return_unsolicited: "Return unsolicited money",
};

/** The human label for an instruction name, or the name itself. */
export const ixLabel = (ix: string) => IX_LABEL[ix] ?? ix;
