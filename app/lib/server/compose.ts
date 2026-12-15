/**
 * Instruction composition for every action the app offers, through the
 * protocol client's generated builders. Signer accounts are filled with
 * no-op signers for the *address* that must sign (the connected wallet, or the
 * Squads vault inside a proposal); nothing here holds or reads a key.
 */
import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createNoopSigner,
  createTransactionMessage,
  fetchEncodedAccount,
  getAddressEncoder,
  getBase64EncodedWireTransaction,
  getProgramDerivedAddress,
  isAddress,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
  type Address,
  type Instruction,
} from "@solana/kit";
import {
  adjustmentPda,
  agencyKey as deriveAgencyKey,
  bookPda,
  buildAllowlist,
  capsInputFromConfig,
  configParamsDiff,
  configParamsNeedRefresh,
  getProposeConfigChangeInstruction,
  MAX_PENDING_PARAMS,
  pendingConfigPda,
  returnRefHash,
  returnTransferProblems,
  type TransferTransaction,
  protocolParamLoosens,
  reserveParamLoosens,
  type PendingParam,
  conversionNav,
  fetchMaybeAgencyBook,
  fetchMaybePendingConfigChange,
  getActivateConfigChangeInstruction,
  getCancelConfigChangeInstruction,
  getSetAgencyExposureLimitInstruction,
  getWithdrawFilingInstruction,
  fetchPendingAdjustment,
  filingPda,
  getAcceptAdminInstruction,
  getAcceptOperatorInstruction,
  getAcceptRoleInstruction,
  getActivatePendingDestinationInstruction,
  getActivateProductInstruction,
  getAdvanceQueueHeadInstruction,
  getApproveClaimInstruction,
  fetchClaimFiling,
  fetchDepositRequest,
  fetchRedeemRequest,
  isQueued,
  type ClaimFiling,
  getCancelPendingDestinationInstruction,
  getCancelPendingInstruction,
  getCancelPendingOperatorInstruction,
  getCancelCoverAdjustmentInstruction,
  getCreateProductInstruction,
  getOpenAgencyBookInstruction,
  getProposeAdminInstruction,
  getProposeDestinationInstruction,
  getProposeOperatorInstruction,
  getProposeRoleInstruction,
  getAmendRefsInstruction,
  getRecordLiabilityEndInstruction,
  getRetireProductInstruction,
  getSetProtocolConfigInstruction,
  getSetReserveConfigInstruction,
  guaranteePda,
  publishedNav,
  navBoundsAround,
  coverageFromAccounts,
  productPda,
  type NavBounds,
  type Product,
  type ProtocolParam,
  type ReserveConfig,
  fetchGuarantee,
  getCancelDepositInstruction,
  getCancelRedeemInstruction,
  getClaimAssetsInstruction,
  getRequestRedeemInstruction,
  findDepositRequestPda,
  findFeeReceiptPda,
  findIncomeInboxAddress,
  findIncomeReceiptPda,
  unsolicitedReceiptPda,
  isValidIncomePeriod,
  findRedeemRequestPda,
  getClaimSharesInstruction,
  getClearFulfilHaltInstruction,
  getCloseGuaranteeInstruction,
  getContributeFeesInstruction,
  getFileClaimInstruction,
  getFulfilDepositsInstruction,
  getFulfilRedeemsInstruction,
  getPauseInstruction,
  getPayClaimInstruction,
  getRefreshInstruction,
  getRegisterGuaranteeInstruction,
  getRequestDepositInstruction,
  getSetAllowlistRootInstruction,
  getRevokeOperatorInstruction,
  getSettlePayoutInstruction,
  getSweepIncomeInstruction,
  getSkimInstruction,
  getClassifyUnsolicitedInstruction,
  getBookUnsolicitedInstruction,
  getReturnUnsolicitedInstruction,
  UnsolicitedSource,
  getUnpauseInstruction,
  operatorKeyPda,
  withOperatorKeyMarkers,
} from "@mutav-finance/mutav-protocol-solana";
import { ALLOWLIST_TEXT, checkAllowlist } from "../allowlist";
import { allowlistedFillCount } from "../queue";
import { capsError, generalConfigError, rolesError } from "../admin";
import { isConfigWrite, pendingSetConfig, pendingSetConfigText, setConfigChanges, type ConfigChange, type ConfigSnapshot } from "../config-diff";
import { fromHex } from "../serde";
import { fmtTime } from "../format";
import { operatorReadyAt } from "../operator";
import { CLAIM_FILED, closeRefusal, GUARANTEE_ACTIVE, GUARANTEE_CLOSED, GUARANTEE_ENDED, GUARANTEE_ENDING } from "../view";
import type { ConfigTarget, GuaranteeKey, TxRequest } from "../tx-kinds";
import { ADMIN_KINDS, EDITABLE_CAPS, MAX_APPROVALS_PER_PROPOSAL } from "../tx-kinds";
import type { Ledger, ReserveView } from "../view";
import { READ, rpcFor } from "./chain";
import { serverEnv, type ServerEnv } from "./env";
import { COMPUTE_BUDGET_PROGRAM } from "./relay";

export const SYSTEM_PROGRAM = address("11111111111111111111111111111111");
export const TOKEN_PROGRAM = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
export const ASSOCIATED_TOKEN_PROGRAM = address("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

/** `advance_queue_head` queue ids (`QUEUE_DEPOSIT`, `QUEUE_REDEEM`). */
export const QUEUE_ID = { deposit: 1, redeem: 2 } as const;
/** Request accounts an `advance_queue_head` reads by default, and at most. */
export const ADVANCE_DEFAULT_MAX = 16;
export const ADVANCE_MAX = 24;

/** `close_guarantee` reasons and the role ids (ADR 0020). */
const CLOSE_RELEASED = 1;
const ROLE_OPERATOR = 1;
const ROLE_PAUSER = 2;
const ROLE_ADMIN = 3;
/** `Guarantee.flags`: a `PendingAdjustment` exists. */
const G_FLAG_PENDING_ADJ = 2;
/** `Product.status` ACTIVE. */
const PRODUCT_ACTIVE = 1;
/** `ClaimFiling.category` 1, the unpaid obligation (ADR 0035). */
const CAT_UNPAID_OBLIGATION = 1;
/** The default (unset) key. */
const DEFAULT_KEY = SYSTEM_PROGRAM;
/** Default NAV tolerance of a fill or halt-clear proposal: ±1%. */
export const DEFAULT_NAV_TOLERANCE_BPS = 100;

export async function associatedTokenAddress(owner: Address, mint: Address, tokenProgram: Address = TOKEN_PROGRAM) {
  const e = getAddressEncoder();
  const [ata] = await getProgramDerivedAddress({
    programAddress: ASSOCIATED_TOKEN_PROGRAM,
    seeds: [e.encode(owner), e.encode(tokenProgram), e.encode(mint)],
  });
  return ata;
}

/** SPL token account `amount`: u64 LE at [64..72); null when the account does not exist. */
export async function tokenAmount(env: ServerEnv, account: Address): Promise<bigint | null> {
  const a = await fetchEncodedAccount(rpcFor(env), account, READ);
  if (!a.exists || (a.data as Uint8Array).length < 72) return null;
  const d = a.data as Uint8Array;
  return new DataView(d.buffer, d.byteOffset, d.byteLength).getBigUint64(64, true);
}

/** Associated Token Account program `CreateIdempotent` (instruction 1). */
export async function createAtaIdempotent(payer: Address, owner: Address, mint: Address, tokenProgram: Address = TOKEN_PROGRAM): Promise<Instruction> {
  return {
    programAddress: ASSOCIATED_TOKEN_PROGRAM,
    accounts: [
      { address: payer, role: AccountRole.WRITABLE_SIGNER },
      { address: await associatedTokenAddress(owner, mint, tokenProgram), role: AccountRole.WRITABLE },
      { address: owner, role: AccountRole.READONLY },
      { address: mint, role: AccountRole.READONLY },
      { address: SYSTEM_PROGRAM, role: AccountRole.READONLY },
      { address: tokenProgram, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([1]),
  };
}

const bytes32 = (hex: string, what: string) => {
  const b = fromHex(hex);
  if (b.length !== 32) throw new Error(`${what} must be 32 bytes of hex`);
  return b;
};

const withRemaining = (ix: Instruction, accounts: { address: Address; role: AccountRole }[]): Instruction => ({
  ...ix,
  accounts: [...(ix.accounts ?? []), ...accounts],
});

/** Mirror of the program's `COVER_ADJUST_CLAIM_COOLDOWN_SECS` (60 days, ADR 0032 rule 4b). */
const COVER_ADJUST_CLAIM_COOLDOWN_SECS = 60 * 86_400;

export type ComposeContext = {
  reserve: ReserveView;
  /**
   * The pending deposit queue (fills check head owners). Requests and filings
   * found here are used instead of a chain read (`park_*`, `approve_claim`);
   * the build route passes only the deposit queue, so those re-read the chain.
   */
  ledger?: Partial<Pick<Ledger, "deposits" | "redeems" | "filings">>;
  /** Allowlisted owners, to build the Merkle proof for `request_deposit` / `request_redeem`. */
  allowlist?: string[];
  /**
   * `request_redeem` only: the balance of the signer's share associated token
   * account (null = no account). Left out, compose reads that same account
   * (the one the instruction passes as `owner_shares`); tests inject it.
   */
  ownerShares?: bigint | null;
  /** Server env for re-reads (defaults to process.env). */
  env?: ServerEnv;
  /**
   * The separate rent payer of `register_guarantee` (and the book it opens)
   * and `file_claim`, a second signer: the program refuses the operator key
   * as payer (plan D28). Left out, those kinds are refused here.
   */
  rentPayer?: Address;
};

export class ComposeError extends Error {
  override name = "ComposeError";
}

/**
 * The instructions for `req`, signed by `signer` (the connected wallet, or
 * the Squads vault for an admin action inside a proposal).
 */
export async function composeInstructions(req: TxRequest, signerAddress: Address, ctx: ComposeContext): Promise<Instruction[]> {
  const r = ctx.reserve;
  const programAddress = address(r.programId);
  const o = { programAddress };
  const config = address(r.addresses.config);
  const a = {
    protocol: address(r.addresses.protocol),
    state: address(r.addresses.state),
    reserve: address(r.addresses.reserve),
    pendingDeposits: address(r.addresses.pendingDeposits),
    pendingRedemptions: address(r.addresses.pendingRedemptions),
    claims: address(r.addresses.claims),
    unsolicited: address(r.addresses.unsolicited),
    vaultAuthority: address(r.addresses.vaultAuthority),
    shareMint: address(r.addresses.shareMint),
    eventAuthority: address(r.addresses.eventAuthority),
  };
  const mint = r.config.reserveMint;
  const tokenProgram = r.config.reserveTokenProgram;
  const signer = createNoopSigner(signerAddress);
  const ev = { eventAuthority: a.eventAuthority, program: programAddress };
  const rentPayer = () => {
    if (!ctx.rentPayer || ctx.rentPayer === signerAddress) throw new ComposeError("a separate rent payer must sign this with the operator: the program refuses the operator key as payer (plan D28)");
    return createNoopSigner(ctx.rentPayer);
  };
  /** Accounts of a reserve-level instruction. */
  const reserveAcc = { reserveConfig: config, state: a.state, ...ev };
  /** Accounts of a protocol-and-reserve instruction. */
  const both = { protocol: a.protocol, ...reserveAcc };
  /** Accounts of a protocol-level instruction. */
  const proto = { protocol: a.protocol, ...ev };
  /**
   * `propose_config_change` of a loosening (ADR 0038 d7): the signer's vault pays the rent and gets it back.
   * One per target: refused while one is pending (it would fail after the vote, audit #5 R5T-5). A role
   * param stands alone in its proposal (R5P-1): the composers never mix it with another param.
   */
  const proposeConfigChange = async (target: Address, params: PendingParam[]) => {
    const pendingConfig = await pendingConfigPda(target, o);
    const p = await fetchMaybePendingConfigChange(rpcFor(ctx.env ?? serverEnv()), pendingConfig, READ);
    if (p.exists) {
      const which = target === a.protocol ? "protocol" : "reserve";
      throw new ComposeError(`a ${which} config change is already pending (ready_at ${fmtTime(p.data.readyAt)}, expires ${fmtTime(p.data.expiresAt)}): activate or cancel it first`);
    }
    return getProposeConfigChangeInstruction({ ...both, admin: signer, payer: signer, pendingConfig, target, params }, o);
  };
  const refreshIx = () =>
    getRefreshInstruction(
      { ...both, reserve: a.reserve, pendingDeposits: a.pendingDeposits, pendingRedemptions: a.pendingRedemptions, claims: a.claims },
      o,
    );
  // The NAV the admin sees now, ± a tolerance (ADR 0023): a proposal that
  // executes after a larger move is refused with `NavOutOfBounds`. Fills
  // check the conversion NAV; `clear_fulfil_halt` checks the published NAV
  // (`published`), so its default bounds centre on that one.
  const navBounds = (draft?: { min: bigint; max: bigint }, published = false): NavBounds => {
    if (draft) {
      if (draft.min > draft.max) throw new ComposeError("NAV bounds: min must be ≤ max");
      return draft;
    }
    const sol = coverageFromAccounts(r.config, r.state);
    if (published && r.state.sharesOutstanding === 0n) throw new ComposeError("no shares outstanding: the program refuses to publish a NAV");
    const nav = published ? publishedNav(sol.netAssets, r.state.sharesOutstanding) : conversionNav(r.state.sharesOutstanding, sol.netAssets);
    return navBoundsAround(nav, DEFAULT_NAV_TOLERANCE_BPS);
  };
  /** A guarantee named by its book and seq: the PDAs the instructions take. */
  const keyed = async (k: { agencyKey: string; agencySeq: number }) => {
    const agencyKey = agencyKeyBytes(k.agencyKey);
    if (!Number.isInteger(k.agencySeq) || k.agencySeq < 0 || k.agencySeq > 0xffff_ffff) throw new ComposeError("agencySeq must be a u32");
    return {
      agencyKey,
      agencySeq: k.agencySeq,
      book: await bookPda(config, agencyKey, o),
      guarantee: await guaranteePda(config, agencyKey, k.agencySeq, o),
    };
  };
  /** The guarantee and its product, re-read from the chain (never from the browser). */
  const guaranteeAndProduct = async (k: { agencyKey: string; agencySeq: number }) => {
    const g = await keyed(k);
    const acc = await fetchGuarantee(rpcFor(ctx.env ?? serverEnv()), g.guarantee, READ);
    const product = await productPda(acc.data.productId, acc.data.productVersion, o);
    return { ...g, data: acc.data, product, rules: productRules(r, acc.data.productId, acc.data.productVersion) };
  };

  /**
   * ADR 0021: the admin approves the exact amount (the filing's provision)
   * of the revision it read. Both come from the chain, not the browser; the
   * filing must be the PDA of the named guarantee and its notice.
   */
  const approveClaim = async (req: { filing: string } & GuaranteeKey): Promise<Instruction> => {
    const g = await keyed(req);
    const filing = await claimFilingAccount(ctx, req.filing);
    const f = filing.data;
    if (f.guarantee !== g.guarantee) throw new ComposeError(`filing ${req.filing} belongs to guarantee ${f.guarantee}, not ${g.guarantee}`);
    const noticeRefHash = Uint8Array.from(f.noticeRefHash);
    const claimFiling = await filingPda({ reserveConfig: config, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash }, o);
    if (claimFiling !== req.filing) throw new ComposeError(`${req.filing} is not the claim filing PDA of its guarantee and notice`);
    if (f.status !== CLAIM_FILED) throw new ComposeError("only a filed, unpaid claim takes an approval");
    if (f.provision <= r.config.caps.maxClaimPerCall) {
      // ADR 0032 rule 4b: a claim filed within the cooldown after the cover moved (registration or an adjustment) needs it at any amount.
      const at = (await fetchGuarantee(rpcFor(ctx.env ?? serverEnv()), g.guarantee, READ)).data.coverAdjustedAt;
      if (at === 0 || f.filedAt >= at + COVER_ADJUST_CLAIM_COOLDOWN_SECS)
        throw new ComposeError("this claim is within the operator's limit per payment and outside the cover cooldown: pay_claim pays it without an approval");
    }
    if (f.approvedAmount === f.provision) throw new ComposeError("this claim is already approved for its provision");
    return getApproveClaimInstruction(
      { ...both, admin: signer, guarantee: g.guarantee, claimFiling, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash, amount: f.provision, expectedRevision: f.revision },
      o,
    );
  };

  /** The live pending config change of `target`, re-read from the chain. */
  const pendingOf = async (target: ConfigTarget) => {
    if (target !== "protocol" && target !== "reserve") throw new ComposeError("target must be protocol or reserve");
    const t = target === "protocol" ? a.protocol : config;
    const pendingConfig = await pendingConfigPda(t, o);
    const p = await fetchMaybePendingConfigChange(rpcFor(ctx.env ?? serverEnv()), pendingConfig, READ);
    if (!p.exists) throw new ComposeError(`no ${target} config change is pending`);
    return { pendingConfig, data: p.data };
  };

  switch (req.kind) {
    // ── public ──────────────────────────────────────────────────────────────
    case "refresh": {
      // `refresh` takes no remaining accounts (no settlement deadline, ADR 0019).
      return [refreshIx()];
    }
    case "skim": {
      // ADR 0024: permissionless; the program pins `source` to the account named.
      const source = [a.reserve, a.pendingDeposits, a.claims][req.account];
      if (!source) throw new ComposeError("account must be 0 (reserve), 1 (pending_deposits) or 2 (claims)");
      return [getSkimInstruction({ ...reserveAcc, source, unsolicited: a.unsolicited, vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram, account: req.account }, o)];
    }
    case "classify_unsolicited": {
      if (typeof req.amount !== "bigint" || req.amount <= 0n) throw new ComposeError("amount must be a positive base-unit amount");
      const incomeInbox = await findIncomeInboxAddress({ vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram });
      return [getClassifyUnsolicitedInstruction({ ...both, admin: signer, incomeInbox, unsolicited: a.unsolicited, vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram, amount: req.amount }, o)];
    }
    case "book_unsolicited": {
      // ADR 0024: no shares, no take; a backstop is MUTAV's own money (ADR 0022).
      if (typeof req.amount !== "bigint" || req.amount <= 0n) throw new ComposeError("amount must be a positive base-unit amount");
      const refHash = bytes32(req.refHash, "refHash");
      const receipt = await unsolicitedReceiptPda(config, refHash, o);
      return [
        getBookUnsolicitedInstruction(
          { ...both, admin: signer, shareMint: a.shareMint, receipt, unsolicited: a.unsolicited, reserve: a.reserve, vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram, payer: signer, systemProgram: SYSTEM_PROGRAM, amount: req.amount, refHash, kind: req.backstop ? 3 : 2 },
          o,
        ),
      ];
    }
    case "return_unsolicited": {
      // ADR 0024: never from the income inbox or `reserve`. Audit #5 R5T-2
      // (design B): the money goes only to the protocol's compliance account
      // (lamports) or its associated token account (tokens); MUTAV screens
      // and refunds the sender off-chain. The original transfer is read as a
      // record check: it brought at least the amount in, at most 30 days
      // ago; `ref_hash = sha256(signature)`. verify-proposal --transfer-sig
      // runs the same check.
      if (typeof req.amount !== "bigint" || req.amount <= 0n) throw new ComposeError("amount must be a positive base-unit amount");
      let refHash: Uint8Array;
      try {
        refHash = await returnRefHash(req.transferSig);
      } catch {
        throw new ComposeError("transferSig must be the original transfer's transaction signature (base58)");
      }
      const burn = req.burn === true;
      if (burn && req.source !== "pending_redemptions_surplus") throw new ComposeError("only surplus shares may be burned; every other return goes to the compliance account");
      const compliance = r.protocol.complianceAccount;
      if (!burn && compliance === SYSTEM_PROGRAM) throw new ComposeError("no compliance account is set: propose one first (destination 4, 48 h delay)");
      const own = (x: string | undefined, what: string) => {
        if (!x || !isAddress(x)) throw new ComposeError(`${what} must be an address`);
        return address(x);
      };
      const sources = {
        unsolicited: () => ({ source: UnsolicitedSource.Unsolicited, from: a.unsolicited, mint, tokenProgram }),
        pending_redemptions_surplus: () => ({ source: UnsolicitedSource.PendingRedemptionsSurplus, from: a.pendingRedemptions, mint: a.shareMint, tokenProgram: TOKEN_PROGRAM }),
        foreign: () => ({ source: UnsolicitedSource.Foreign, from: own(req.from, "from"), mint: own(req.mint, "mint"), tokenProgram: TOKEN_PROGRAM }),
        lamports: () => ({ source: UnsolicitedSource.Lamports, from: own(req.from, "from"), mint: undefined, tokenProgram: undefined }),
      };
      const src = Object.hasOwn(sources, req.source) ? sources[req.source]() : null;
      if (!src) throw new ComposeError("unknown source");
      const tx = (await rpcFor(ctx.env ?? serverEnv())
        .getTransaction(req.transferSig as never, { encoding: "json", maxSupportedTransactionVersion: 0, ...READ } as never)
        .send()) as unknown as TransferTransaction | null;
      const to = burn ? undefined : src.mint && src.tokenProgram ? await associatedTokenAddress(compliance, src.mint, src.tokenProgram) : compliance;
      const problems = returnTransferProblems(tx, {
        burn,
        amount: req.amount,
        ...(src.mint ? { mint: src.mint } : {}),
        received: src.mint ? [a.vaultAuthority] : [src.from],
        nowSecs: Number(r.now),
      });
      if (problems.length) throw new ComposeError(`transfer ${req.transferSig}: ${problems.join("; ")}`);
      // A token return needs the compliance account's ATA: create it if absent,
      // the signer's vault paying (as book_unsolicited pays its receipt). About
      // 25-30k CU more, well inside SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT.
      const ata = to && src.mint && src.tokenProgram ? [await createAtaIdempotent(signerAddress, compliance, src.mint, src.tokenProgram)] : [];
      return [
        ...ata,
        getReturnUnsolicitedInstruction(
          { ...both, admin: signer, vaultAuthority: a.vaultAuthority, from: src.from, to, mint: src.mint, tokenProgram: src.tokenProgram, systemProgram: SYSTEM_PROGRAM, source: src.source, amount: req.amount, refHash },
          o,
        ),
      ];
    }
    case "advance_queue_head": {
      // Permissionless (spec §5.8): no signer. The request PDAs from the head,
      // read-only, in seq order; the program stops at the first live one.
      const max = req.max ?? ADVANCE_DEFAULT_MAX;
      if (!Number.isInteger(max) || max < 1 || max > ADVANCE_MAX) throw new ComposeError(`max must be an integer in [1, ${ADVANCE_MAX}]`);
      const deposit = req.queue === "deposit";
      if (!deposit && req.queue !== "redeem") throw new ComposeError("queue must be deposit or redeem");
      const [head, next] = deposit ? [r.state.depositHead, r.state.nextDepositSeq] : [r.state.redeemHead, r.state.nextRedeemSeq];
      const seqs = queueSeqs(head, next, max);
      if (seqs.length === 0) throw new ComposeError(`the ${req.queue} queue is empty: its head is already at the tail`);
      const pdas = await Promise.all(seqs.map(async (seq) => (deposit ? await findDepositRequestPda({ config, seq }, o) : await findRedeemRequestPda({ config, seq }, o))[0]));
      const ix = getAdvanceQueueHeadInstruction({ ...reserveAcc, queue: QUEUE_ID[req.queue], max: seqs.length }, o);
      return [withRemaining(ix, pdas.map((p) => ({ address: p, role: AccountRole.READONLY })))];
    }
    case "activate_destination": {
      // Permissionless once ready (ADR 0034 §7); the program re-runs the checks.
      const d = destinationState(r, req.destination);
      if (d.readyAt === 0n) throw new ComposeError(`no ${d.name} change is pending`);
      if (r.now < d.readyAt) throw new ComposeError(`the ${d.name} change is ready at ${d.readyAt} (now ${r.now})`);
      if (r.now > d.expiresAt) throw new ComposeError(`the ${d.name} change expired at ${d.expiresAt}; the admin proposes it again`);
      return [getActivatePendingDestinationInstruction({ ...both, newAccount: d.pending, otherAccount: await destinationOther(d, d.pending, o), kind: req.destination }, o)];
    }

    // ── operator ────────────────────────────────────────────────────────────
    case "register_guarantee": {
      // ADR 0036 decision 2: the agency key from the agency id; the book is
      // opened first when missing, and the seq is the book's next.
      const agencyKey = await deriveAgencyKey(bytes32(req.agencyId, "agencyId"));
      const book = await bookPda(config, agencyKey, o);
      const existing = await fetchMaybeAgencyBook(rpcFor(ctx.env ?? serverEnv()), book, READ);
      const agencySeq = existing.exists ? existing.data.nextAgencySeq : 0;
      const p = pickProduct(r, req.productId, req.productVersion);
      const covers = [req.defaultCover, req.exitCover, 0n, 0n];
      if (covers.some((c) => c < 0n)) throw new ComposeError("covers must be ≥ 0");
      const out: Instruction[] = [];
      if (!existing.exists) out.push(getOpenAgencyBookInstruction({ operator: signer, payer: rentPayer(), reserveConfig: config, state: a.state, book, ...ev, agencyKey }, o));
      out.push(
        getRegisterGuaranteeInstruction(
          {
            ...both,
            operator: signer,
            payer: rentPayer(),
            book,
            product: address(p.address),
            guarantee: await guaranteePda(config, agencyKey, agencySeq, o),
            reserve: a.reserve,
            agencyKey,
            agencySeq,
            guaranteeId: bytes32(req.id, "id"),
            productId: p.data.productId,
            productVersion: p.data.productVersion,
            riskBand: req.riskBand ?? r.config.riskBandMin,
            refsRoot: bytes32(req.refsHash, "refsHash"),
            covers,
          },
          o,
        ),
      );
      return out;
    }
    case "record_liability_end": {
      const g = await guaranteeAndProduct(req);
      if (![GUARANTEE_ACTIVE, GUARANTEE_ENDING, GUARANTEE_ENDED].includes(g.data.status)) throw new ComposeError("only an active, ending or ended guarantee takes a liability end");
      const rules = g.rules?.endReasonRules[req.reason] ?? 0;
      if (!Number.isInteger(req.reason) || req.reason < 1 || req.reason > 7 || (rules & END_DEFINED) === 0) {
        throw new ComposeError(`reason ${req.reason} is not an end reason of product ${g.data.productId} v${g.data.productVersion}`);
      }
      const byNotice = (rules & END_BY_GUARANTOR_NOTICE) !== 0;
      const ts = byNotice ? 0 : (req.ts ?? Number(r.now));
      if (!byNotice && (ts <= 0 || BigInt(ts) > r.now)) throw new ComposeError("the end date must be in the past (now or earlier)");
      return [
        getRecordLiabilityEndInstruction(
          { ...reserveAcc, operator: signer, book: g.book, guarantee: g.guarantee, product: g.product, agencyKey: g.agencyKey, agencySeq: g.agencySeq, reason: req.reason, ts },
          o,
        ),
      ];
    }
    case "amend_refs": {
      // ADR 0036 decision 15c: never on a closed guarantee, never while a
      // cover adjustment is pending (its finalize would overwrite the root).
      const g = await guaranteeAndProduct(req);
      if (g.data.status === GUARANTEE_CLOSED) throw new ComposeError("a closed guarantee's documents cannot change");
      if (g.data.flags & G_FLAG_PENDING_ADJ) throw new ComposeError("a cover adjustment is pending: cancel or finalize it first");
      if (![1, 2, 3, 4].includes(req.reason)) throw new ComposeError("reason must be 1 addendum, 2 correction, 3 beneficiary change or 4 other");
      const expectedRefsRoot = bytes32(req.expectedRefsRoot, "expectedRefsRoot");
      if (!expectedRefsRoot.every((b, i) => b === g.data.refsRoot[i])) throw new ComposeError("the guarantee's documents changed since you read them");
      return [
        getAmendRefsInstruction(
          {
            ...reserveAcc,
            operator: signer,
            book: g.book,
            guarantee: g.guarantee,
            agencyKey: g.agencyKey,
            agencySeq: g.agencySeq,
            expectedRefsRoot,
            newRefsRoot: bytes32(req.newRefsRoot, "newRefsRoot"),
            reason: req.reason,
          },
          o,
        ),
      ];
    }
    case "close_guarantee": {
      const g = await guaranteeAndProduct(req);
      const reason = req.reason ?? CLOSE_RELEASED;
      const refusal = closeRefusal(g.data, reason, g.rules, r.now);
      if (refusal) throw new ComposeError(refusal);
      // A pending cover adjustment is closed with the guarantee, its rent back to its payer.
      let pending: { pending?: Address; payer?: Address } = {};
      if (g.data.flags & G_FLAG_PENDING_ADJ) {
        const at = await adjustmentPda(g.guarantee, o);
        const adj = await fetchPendingAdjustment(rpcFor(ctx.env ?? serverEnv()), at, READ);
        pending = { pending: at, payer: adj.data.payer };
      }
      return [
        getCloseGuaranteeInstruction(
          { ...both, operator: signer, book: g.book, guarantee: g.guarantee, product: g.product, ...pending, agencyKey: g.agencyKey, agencySeq: g.agencySeq, reason },
          o,
        ),
      ];
    }
    case "contribute_fees": {
      const invoiceRefHash = bytes32(req.invoiceRefHash, "invoiceRefHash");
      const [feeReceipt] = await findFeeReceiptPda({ reserveConfig: config, invoiceRefHash }, o);
      return [
        getContributeFeesInstruction(
          {
            ...both,
            operator: signer,
            // Audit #5 F-P2-1: the share supply gates inflows.
            shareMint: a.shareMint,
            feeReceipt,
            source: await associatedTokenAddress(signerAddress, mint, tokenProgram),
            reserve: a.reserve,
            treasuryAccount: r.config.treasuryAccount,
            reserveMint: mint,
            tokenProgram,
            payer: signer,
            systemProgram: SYSTEM_PROGRAM,
            invoiceRefHash,
            amount: req.amount,
          },
          o,
        ),
      ];
    }
    case "sweep_income": {
      // ADR 0017: the vault authority moves the statement's amount from the
      // income inbox into the reserve; the operator signs the instruction.
      if (!isValidIncomePeriod(req.period)) throw new ComposeError("period must be a YYYYMM month");
      const incomeRefHash = bytes32(req.incomeRefHash, "incomeRefHash");
      const [incomeReceipt] = await findIncomeReceiptPda({ reserveConfig: config, incomeRefHash }, o);
      return [
        getSweepIncomeInstruction(
          {
            ...reserveAcc,
            operator: signer,
            shareMint: a.shareMint,
            incomeReceipt,
            incomeInbox: await findIncomeInboxAddress({ vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram }),
            reserve: a.reserve,
            vaultAuthority: a.vaultAuthority,
            reserveMint: mint,
            tokenProgram,
            payer: signer,
            systemProgram: SYSTEM_PROGRAM,
            incomeRefHash,
            period: req.period,
            amount: req.amount,
          },
          o,
        ),
      ];
    }
    case "file_claim": {
      const g = await guaranteeAndProduct(req);
      const noticeRefHash = bytes32(req.noticeRefHash, "noticeRefHash");
      const claimFiling = await filingPda({ reserveConfig: config, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash }, o);
      const now = Number(r.now);
      if (!Number.isInteger(req.accruedUntilTs) || req.accruedUntilTs <= 0 || req.accruedUntilTs > now) {
        throw new ComposeError("accrued-until must be a past date (now or earlier)");
      }
      return [
        getFileClaimInstruction(
          {
            ...both,
            operator: signer,
            payer: rentPayer(),
            book: g.book,
            guarantee: g.guarantee,
            product: g.product,
            claimFiling,
            agencyKey: g.agencyKey,
            agencySeq: g.agencySeq,
            leg: req.leg,
            category: req.category ?? CAT_UNPAID_OBLIGATION,
            amount: req.amount,
            noticeRefHash,
            accruedUntilTs: req.accruedUntilTs,
            requestCompleteTs: now,
            debtCalcHash: bytes32(req.debtCalcHash, "debtCalcHash"),
          },
          o,
        ),
      ];
    }
    case "pay_claim": {
      const g = await keyed(req);
      const noticeRefHash = bytes32(req.noticeRefHash, "noticeRefHash");
      return [
        getPayClaimInstruction(
          {
            ...both,
            operator: signer,
            book: g.book,
            guarantee: g.guarantee,
            claimFiling: await filingPda({ reserveConfig: config, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash }, o),
            reserve: a.reserve,
            paymentsAccount: r.config.paymentsAccount,
            vaultAuthority: a.vaultAuthority,
            reserveMint: mint,
            tokenProgram,
            agencyKey: g.agencyKey,
            agencySeq: g.agencySeq,
            noticeRefHash,
            expectedAmount: req.amount,
          },
          o,
        ),
      ];
    }
    case "settle_payout": {
      const g = await keyed(req);
      const noticeRefHash = bytes32(req.noticeRefHash, "noticeRefHash");
      return [
        getSettlePayoutInstruction(
          {
            ...reserveAcc,
            operator: signer,
            guarantee: g.guarantee,
            claimFiling: await filingPda({ reserveConfig: config, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash }, o),
            agencyKey: g.agencyKey,
            agencySeq: g.agencySeq,
            noticeRefHash,
            settlementHash: bytes32(req.pixE2eHash, "pixE2eHash"),
          },
          o,
        ),
      ];
    }

    // ── investor (allowlisted owner; MUTAV's capital wallet in the pilot) ───
    case "request_deposit": {
      const proof = await allowlistProof(ctx, signerAddress);
      const seq = r.state.nextDepositSeq;
      return [
        getRequestDepositInstruction(
          {
            ...both,
            owner: signer,
            depositRequest: (await findDepositRequestPda({ config, seq }, o))[0],
            source: await associatedTokenAddress(signerAddress, mint, tokenProgram),
            pendingDeposits: a.pendingDeposits,
            reserveMint: mint,
            tokenProgram,
            systemProgram: SYSTEM_PROGRAM,
            assets: req.assets,
            minSharesOut: priceLimit(req.minSharesOut),
            eligibility: { __kind: "Merkle", proof },
          },
          o,
        ),
      ];
    }
    case "cancel_deposit": {
      return [
        getCancelDepositInstruction(
          {
            ...both,
            signer,
            owner: signerAddress,
            depositRequest: (await findDepositRequestPda({ config, seq: req.seq }, o))[0],
            destination: await associatedTokenAddress(signerAddress, mint, tokenProgram),
            pendingDeposits: a.pendingDeposits,
            vaultAuthority: a.vaultAuthority,
            reserveMint: mint,
            tokenProgram,
          },
          o,
        ),
      ];
    }
    case "request_redeem": {
      // Entry is gated, exit is not (ADR 0023): the program checks eligibility
      // only when the owner's share account is empty (request_redeem.rs), so
      // a holder sends an empty proof, listed or not. The balance is read from
      // the same account the instruction passes as `owner_shares`.
      const ownerShares = await associatedTokenAddress(signerAddress, a.shareMint);
      const held = ctx.ownerShares !== undefined ? ctx.ownerShares : await tokenAmount(ctx.env ?? serverEnv(), ownerShares);
      const proof = (held ?? 0n) > 0n ? [] : await allowlistProof(ctx, signerAddress);
      const seq = r.state.nextRedeemSeq;
      return [
        getRequestRedeemInstruction(
          {
            ...both,
            owner: signer,
            redeemRequest: (await findRedeemRequestPda({ config, seq }, o))[0],
            ownerShares,
            pendingRedemptions: a.pendingRedemptions,
            shareMint: a.shareMint,
            shareTokenProgram: TOKEN_PROGRAM,
            systemProgram: SYSTEM_PROGRAM,
            shares: req.shares,
            minAssetsOut: priceLimit(req.minAssetsOut),
            eligibility: { __kind: "Merkle", proof },
          },
          o,
        ),
      ];
    }
    case "cancel_redeem": {
      return [
        getCancelRedeemInstruction(
          {
            ...both,
            // The investor cancels its own request (the admin parks it instead: park_redeem).
            signer,
            owner: signerAddress,
            redeemRequest: (await findRedeemRequestPda({ config, seq: req.seq }, o))[0],
            ownerShares: await associatedTokenAddress(signerAddress, a.shareMint),
            pendingRedemptions: a.pendingRedemptions,
            vaultAuthority: a.vaultAuthority,
            shareMint: a.shareMint,
            shareTokenProgram: TOKEN_PROGRAM,
          },
          o,
        ),
      ];
    }
    case "claim_assets": {
      // The program creates the owner's token account if needed (ADR 0023).
      return [
        getClaimAssetsInstruction(
          {
            ...reserveAcc,
            owner: signer,
            redeemRequest: (await findRedeemRequestPda({ config, seq: req.seq }, o))[0],
            destination: await associatedTokenAddress(signerAddress, mint, tokenProgram),
            claims: a.claims,
            vaultAuthority: a.vaultAuthority,
            reserveMint: mint,
            tokenProgram,
          },
          o,
        ),
      ];
    }
    case "claim_shares": {
      return [
        getClaimSharesInstruction(
          {
            ...reserveAcc,
            owner: signer,
            depositRequest: (await findDepositRequestPda({ config, seq: req.seq }, o))[0],
            shareMint: a.shareMint,
            ownerShares: await associatedTokenAddress(signerAddress, a.shareMint),
            vaultAuthority: a.vaultAuthority,
            shareTokenProgram: TOKEN_PROGRAM,
          },
          o,
        ),
      ];
    }

    // ── admin (direct on localnet, or inside a Squads proposal) ─────────────
    case "fulfil_deposits": {
      // Head owners must still be on the current allowlist (the admin cancels
      // a de-listed owner's deposit instead of filling it): fill up to the
      // first one that is not.
      const { count, end } = await allowlistedDepositFill(ctx, req.count);
      const seqs = queueSeqs(r.state.depositHead, end, count === 0 ? 0 : req.count);
      const ix = getFulfilDepositsInstruction(
        { ...both, admin: signer, pendingDeposits: a.pendingDeposits, reserve: a.reserve, vaultAuthority: a.vaultAuthority, reserveMint: mint, tokenProgram, count, navBounds: navBounds(req.navBounds) },
        o,
      );
      const pdas = await Promise.all(seqs.map(async (seq) => (await findDepositRequestPda({ config, seq }, o))[0]));
      return [withRemaining(ix, pdas.map((p) => ({ address: p, role: AccountRole.WRITABLE })))];
    }
    case "fulfil_redeems": {
      const seqs = queueSeqs(r.state.redeemHead, r.state.nextRedeemSeq, req.count);
      const ix = getFulfilRedeemsInstruction(
        {
          ...both,
          admin: signer,
          reserve: a.reserve,
          claims: a.claims,
          pendingRedemptions: a.pendingRedemptions,
          shareMint: a.shareMint,
          vaultAuthority: a.vaultAuthority,
          reserveMint: mint,
          tokenProgram,
          shareTokenProgram: TOKEN_PROGRAM,
          count: req.count,
          maxAssets: req.maxAssets,
          navBounds: navBounds(req.navBounds),
        },
        o,
      );
      const pdas = await Promise.all(seqs.map(async (seq) => (await findRedeemRequestPda({ config, seq }, o))[0]));
      return [withRemaining(ix, pdas.map((p) => ({ address: p, role: AccountRole.WRITABLE })))];
    }
    case "pause":
      return [getPauseInstruction({ ...proto, signer }, o)];
    case "revoke_operator":
      return [getRevokeOperatorInstruction({ ...both, signer }, o)];
    case "set_roles": {
      const bad = rolesError(req, r.protocol.admin);
      if (bad) throw new ComposeError(bad);
      // Two-step handovers (ADR 0020, ADR 0033): the operator is the
      // reserve's (`propose_operator`), the pauser the protocol's
      // (`propose_role`); the new key signs its accept itself. A key already
      // pending is refused; another unexpired pending key is cancelled first,
      // in the same proposal (a propose refuses while one waits).
      const out: Instruction[] = [];
      const c = r.config;
      const p = r.protocol;
      if (req.operator !== c.operator) {
        const live = c.pendingOperator !== DEFAULT_KEY && r.now <= c.pendingOperatorExpiresAt;
        if (live && c.pendingOperator === req.operator) throw new ComposeError(`the operator key ${req.operator} is already proposed, awaiting accept_operator`);
        if (live) out.push(getCancelPendingOperatorInstruction({ ...both, admin: signer }, o));
        // The admin pays the key's permanent operator marker (audit #5 AV-P2-2).
        out.push(getProposeOperatorInstruction({ ...both, admin: signer, payer: signer, operatorKey: await operatorKeyPda(address(req.operator), o), systemProgram: SYSTEM_PROGRAM, key: address(req.operator) }, o));
      }
      if (req.pauser !== p.pauser) {
        const live = p.pendingPauser !== DEFAULT_KEY && r.now <= p.pendingPauserExpiresAt;
        if (live && p.pendingPauser === req.pauser) throw new ComposeError(`the pauser key ${req.pauser} is already proposed, awaiting accept_role`);
        if (live) out.push(getCancelPendingInstruction({ ...proto, authority: signer, role: ROLE_PAUSER }, o));
        // Replacing a set pauser takes a vetoer away (audit #5 NEW-P2-1): its revocation is proposed with the
        // config delay, vetoable by the guardians and the admin but not by it; the new key is proposed once it activates.
        if (p.pauser !== DEFAULT_KEY) out.push(await proposeConfigChange(a.protocol, [{ __kind: "RevokePauser", old: p.pauser }]));
        else out.push(await withOperatorKeyMarkers(getProposeRoleInstruction({ ...proto, admin: signer, role: ROLE_PAUSER, key: address(req.pauser) }, o), [address(req.pauser)], o));
      }
      if (out.length === 0) throw new ComposeError("operator and pauser already hold these keys");
      return out;
    }
    case "propose_admin": {
      if (!isAddress(req.key)) throw new ComposeError("the new admin is not an address");
      if (req.key === r.protocol.admin) throw new ComposeError("this key is already the admin");
      const p = r.protocol;
      const live = p.pendingAdmin !== DEFAULT_KEY && r.now <= p.pendingAdminExpiresAt;
      if (live && p.pendingAdmin === req.key) throw new ComposeError(`${req.key} is already proposed: it accepts from ${p.pendingAdminReadyAt}`);
      const out: Instruction[] = [];
      if (live) out.push(getCancelPendingInstruction({ ...proto, authority: signer, role: ROLE_ADMIN }, o));
      out.push(await withOperatorKeyMarkers(getProposeAdminInstruction({ ...proto, admin: signer, key: address(req.key) }, o), [address(req.key)], o));
      return out;
    }
    case "accept_admin": {
      const refusal = acceptAdminRefusal(r.protocol, signerAddress, r.now);
      if (refusal) throw new ComposeError(refusal);
      return [await withOperatorKeyMarkers(getAcceptAdminInstruction({ ...proto, newAdmin: signer }, o), [signerAddress], o)];
    }
    case "propose_destination": {
      if (!isAddress(req.account)) throw new ComposeError("the destination is not an address");
      const d = destinationState(r, req.destination);
      if (req.account === d.current) throw new ComposeError(`${req.account} is already the ${d.name} account`);
      if (req.destination <= 2 && req.account === d.other) throw new ComposeError("the payments account must differ from the treasury account (spec §2.1)");
      const live = d.readyAt !== 0n && r.now <= d.expiresAt;
      if (live && d.pending === req.account) throw new ComposeError(`${req.account} is already proposed as the ${d.name} account: anyone activates it from ${d.readyAt}`);
      const out: Instruction[] = [];
      if (live) out.push(getCancelPendingDestinationInstruction({ ...both, authority: signer, kind: req.destination }, o));
      out.push(getProposeDestinationInstruction({ ...both, admin: signer, newAccount: address(req.account), otherAccount: await destinationOther(d, address(req.account), o), kind: req.destination }, o));
      return out;
    }
    case "cancel_destination": {
      const d = destinationState(r, req.destination);
      if (d.readyAt === 0n) throw new ComposeError(`no ${d.name} change is pending`);
      return [getCancelPendingDestinationInstruction({ ...both, authority: signer, kind: req.destination }, o)];
    }
    case "create_product": {
      const prev = r.products.find((x) => x.data.productId === req.productId && x.data.productVersion === req.version - 1);
      if (!prev) throw new ComposeError(`product ${req.productId} v${req.version - 1} is not read here: a new version copies the one before (a new product id comes from the deploy scripts)`);
      const p = prev.data;
      return [
        getCreateProductInstruction(
          {
            ...proto,
            admin: signer,
            payer: signer,
            product: await productPda(req.productId, req.version, o),
            previous: address(prev.address),
            args: {
              productId: req.productId,
              version: req.version,
              kind: p.kind,
              legs: p.legs.map((l) => ({ meaning: l.meaning, categoryMask: l.categoryMask })),
              categoryRules: p.categoryRules,
              adjustEnabled: p.adjustEnabled,
              adjustIntervalSecs: p.adjustIntervalSecs,
              adjustWindowSecs: p.adjustWindowSecs,
              adjustDelaySecs: p.adjustDelaySecs,
              adjustProposalLifetimeSecs: p.adjustProposalLifetimeSecs,
              claimsTailSecs: req.claimsTailSecs ?? p.claimsTailSecs,
              paymentTermSecs: p.paymentTermSecs,
              guarantorNoticeSecs: req.guarantorNoticeSecs ?? p.guarantorNoticeSecs,
              termsHash: req.termsHash ? bytes32(req.termsHash, "termsHash") : p.termsHash,
              endReasonRules: p.endReasonRules,
              // A new version keeps the leaf format; a new format is its own decision (ADR 0036 15b).
              refSchema: p.refSchema,
            },
          },
          o,
        ),
      ];
    }
    case "activate_product":
    case "retire_product": {
      const product = await productPda(req.productId, req.version, o);
      const input = { ...proto, authority: signer, product, productId: req.productId, version: req.version };
      return [req.kind === "activate_product" ? getActivateProductInstruction(input, o) : getRetireProductInstruction(input, o)];
    }
    case "unpause":
      return [getUnpauseInstruction({ ...proto, admin: signer }, o)];
    case "approve_claim":
      return [await approveClaim(req)];
    case "approve_claims": {
      if (!Array.isArray(req.claims) || req.claims.length === 0) throw new ComposeError("no claim to approve");
      if (req.claims.length > MAX_APPROVALS_PER_PROPOSAL) throw new ComposeError(`at most ${MAX_APPROVALS_PER_PROPOSAL} approvals fit one proposal (the member's create transaction size); propose the rest in another`);
      if (new Set(req.claims.map((c) => c.filing)).size !== req.claims.length) throw new ComposeError("a filing is listed twice");
      const out: Instruction[] = [];
      for (const c of req.claims) out.push(await approveClaim(c));
      return out;
    }
    case "activate_config_change": {
      // Permissionless once ready, before it expires (ADR 0038 d7); the program re-runs every check.
      const { pendingConfig, data: p } = await pendingOf(req.target);
      if (r.now < p.readyAt) throw new ComposeError(`the ${req.target} config change is ready at ${p.readyAt} (now ${r.now})`);
      if (r.now > p.expiresAt) throw new ComposeError(`the ${req.target} config change expired at ${p.expiresAt}; the admin proposes it again`);
      const exposure = p.params.find((x) => x.__kind === "AgencyExposureLimit");
      const book = exposure && exposure.__kind === "AgencyExposureLimit" ? await bookPda(config, exposure.agencyKey, o) : undefined;
      const ix = getActivateConfigChangeInstruction(
        { ...both, treasuryAccount: r.config.treasuryAccount, paymentsAccount: r.config.paymentsAccount, book, pendingConfig, payer: p.payer },
        o,
      );
      // A reserve change may move the coverage figures: refresh first, as the set_config bundle does.
      // A guardian change carries the new key's operator marker (audit #5 AV-P2-2).
      const guardians = p.params.flatMap((x) => (x.__kind === "Guardian" ? [x.key] : []));
      return req.target === "reserve" ? [refreshIx(), ix] : [await withOperatorKeyMarkers(ix, guardians, o)];
    }
    case "cancel_config_change":
    case "veto_config_change": {
      const { pendingConfig, data: p } = await pendingOf(req.target);
      // Others veto a vetoer's removal, not that vetoer (audit #5 NEW-P2-1): the program refuses it until expiry.
      const own = p.params.some((x) => (x.__kind === "Guardian" && x.old === signerAddress && x.key !== signerAddress) || (x.__kind === "RevokePauser" && x.old === signerAddress));
      if (own && r.now < p.expiresAt) throw new ComposeError("this change removes your key: another guardian, the pauser or the admin may veto it, not you");
      return [getCancelConfigChangeInstruction({ ...both, authority: signer, pendingConfig, payer: p.payer }, o)];
    }
    case "withdraw_filing": {
      // ADR 0038 d5: releases exactly the provision of a filed, unpaid claim, at the revision read here.
      const g = await keyed(req);
      const f = (await claimFilingAccount(ctx, req.filing)).data;
      if (f.guarantee !== g.guarantee) throw new ComposeError(`filing ${req.filing} belongs to guarantee ${f.guarantee}, not ${g.guarantee}`);
      const noticeRefHash = Uint8Array.from(f.noticeRefHash);
      const claimFiling = await filingPda({ reserveConfig: config, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash }, o);
      if (claimFiling !== req.filing) throw new ComposeError(`${req.filing} is not the claim filing PDA of its guarantee and notice`);
      if (f.status !== CLAIM_FILED) throw new ComposeError("only a filed, unpaid claim can be withdrawn");
      return [
        getWithdrawFilingInstruction(
          { ...both, admin: signer, book: g.book, guarantee: g.guarantee, claimFiling, agencyKey: g.agencyKey, agencySeq: g.agencySeq, noticeRefHash, amount: f.provision, expectedRevision: f.revision },
          o,
        ),
      ];
    }
    case "set_agency_exposure_limit": {
      // ADR 0038 d3: a first or lower limit applies at once; a raise or 0 (off) waits the config delay.
      const agencyKey = agencyKeyBytes(req.agencyKey);
      if (typeof req.limit !== "bigint" || req.limit < 0n || req.limit > 0xffff_ffff_ffff_ffffn) throw new ComposeError("limit must be a u64 in base units");
      const book = await bookPda(config, agencyKey, o);
      const b = await fetchMaybeAgencyBook(rpcFor(ctx.env ?? serverEnv()), book, READ);
      if (!b.exists) throw new ComposeError(`agency ${req.agencyKey} has no book in this reserve`);
      const old = b.data.exposureLimit;
      if (req.limit === old) throw new ComposeError(`the limit is already ${old}`);
      const loosens = old !== 0n && (req.limit === 0n || req.limit > old);
      if (loosens) return [await proposeConfigChange(config, [{ __kind: "AgencyExposureLimit", agencyKey, limit: req.limit }])];
      return [getSetAgencyExposureLimitInstruction({ ...both, admin: signer, book, agencyKey, limit: req.limit }, o)];
    }
    case "park_deposit": {
      // ADR 0030: the admin's cancel parks the request; `owner` is the
      // request's owner (the program binds it), not the signer.
      const [depositRequest] = await findDepositRequestPda({ config, seq: req.seq }, o);
      const q = await requestAccount(ctx, "deposit", depositRequest);
      if (!isQueued(q)) throw new ComposeError(`deposit seq ${req.seq} is not pending: only a pending request can be parked`);
      const owner = address(q.owner);
      return [
        getCancelDepositInstruction(
          {
            ...both,
            signer,
            owner,
            depositRequest,
            destination: await associatedTokenAddress(owner, mint, tokenProgram),
            pendingDeposits: a.pendingDeposits,
            vaultAuthority: a.vaultAuthority,
            reserveMint: mint,
            tokenProgram,
          },
          o,
        ),
      ];
    }
    case "park_redeem": {
      const [redeemRequest] = await findRedeemRequestPda({ config, seq: req.seq }, o);
      const q = await requestAccount(ctx, "redeem", redeemRequest);
      if (!isQueued(q)) throw new ComposeError(`redeem seq ${req.seq} is not pending: only a pending request can be parked`);
      const owner = address(q.owner);
      return [
        getCancelRedeemInstruction(
          {
            ...both,
            signer,
            owner,
            redeemRequest,
            ownerShares: await associatedTokenAddress(owner, a.shareMint),
            pendingRedemptions: a.pendingRedemptions,
            vaultAuthority: a.vaultAuthority,
            shareMint: a.shareMint,
            shareTokenProgram: TOKEN_PROGRAM,
          },
          o,
        ),
      ];
    }
    case "clear_fulfil_halt":
      return [getClearFulfilHaltInstruction({ ...both, admin: signer, reserve: a.reserve, navBounds: navBounds(req.navBounds, true) }, o)];
    case "set_protocol_config": {
      const bad = generalConfigError(req);
      if (bad) throw new ComposeError(bad);
      // Sparse: one param per field that differs from on-chain.
      const p = r.protocol;
      const params: ProtocolParam[] = [];
      if (req.feeTakeBps !== undefined && req.feeTakeBps !== p.feeTakeBps) params.push({ __kind: "FeeTakeBps", fields: [req.feeTakeBps] });
      if (req.minCoverageRatioBps !== undefined && req.minCoverageRatioBps !== p.minCoverageRatioBps) params.push({ __kind: "MinCoverageRatioBps", fields: [req.minCoverageRatioBps] });
      if (req.maxCoverAdjustBpsCeiling !== undefined && req.maxCoverAdjustBpsCeiling !== p.maxCoverAdjustBpsCeiling) {
        params.push({ __kind: "MaxCoverAdjustBpsCeiling", fields: [req.maxCoverAdjustBpsCeiling] });
      }
      if (params.length === 0) throw new ComposeError("nothing to change: every field already has this value");
      // ADR 0038 d7: tightening at once; loosening proposed, active after config_delay_secs unless vetoed.
      const tight = params.filter((x) => !protocolParamLoosens(x, p));
      const loose = params.filter((x) => protocolParamLoosens(x, p));
      const out: Instruction[] = tight.length ? [getSetProtocolConfigInstruction({ ...proto, admin: signer, params: tight }, o)] : [];
      if (loose.length) out.push(await proposeConfigChange(a.protocol, loose.map((x) => ({ __kind: "Protocol", fields: [x] }) as PendingParam)));
      return out;
    }
    case "set_reserve_config": {
      // Write only what changed; carry every other field over as it is on-chain.
      const c = r.config;
      const caps = settable(c).caps;
      // A-R3-10: only the editable caps; a locked carve sent in the body is refused.
      const locked = Object.keys(req.caps ?? {}).filter((k) => !(EDITABLE_CAPS as readonly string[]).includes(k));
      if (locked.length) throw new ComposeError(`caps.${locked.join(", caps.")}: not editable from the app`);
      const bad = generalConfigError(req) ?? capsError({ ...caps, ...(req.caps ?? {}) });
      if (bad) throw new ComposeError(bad);
      if (req.coverageRatioBps !== undefined && req.coverageRatioBps < r.protocol.minCoverageRatioBps) {
        throw new ComposeError(`coverage_ratio_bps must be ≥ the protocol floor ${r.protocol.minCoverageRatioBps}`);
      }
      // Sparse (ADR 0026): one param per field that differs from on-chain.
      const params = configParamsDiff(settable(c), {
        ...settable(c),
        coverageRatioBps: req.coverageRatioBps ?? c.coverageRatioBps,
        // `req.caps` holds only EDITABLE_CAPS (checked above); the cover adjustment cap is carried (CONFIG_FIELD_NOT_EDITED).
        caps: { ...caps, ...(req.caps ?? {}), ...(req.maxNavMoveBps !== undefined ? { maxNavMoveBps: req.maxNavMoveBps } : {}) },
      });
      if (params.length === 0) throw new ComposeError("nothing to change: every field already has this value");
      // ADR 0038 d7: tightening at once; loosening proposed, active after config_delay_secs unless vetoed.
      const tight = params.filter((x) => !reserveParamLoosens(x, c));
      const loose = params.filter((x) => reserveParamLoosens(x, c));
      if (loose.length > MAX_PENDING_PARAMS) throw new ComposeError(`at most ${MAX_PENDING_PARAMS} risk-increasing fields per proposal`);
      const out: Instruction[] = [];
      if (tight.length) {
        const setConfig = getSetReserveConfigInstruction({ ...both, admin: signer, treasuryAccount: c.treasuryAccount, paymentsAccount: c.paymentsAccount, params: tight }, o);
        // c, the NAV-move bound and the stress buffer need a refresh in the same
        // slot before set_reserve_config, and one after it so the mode reflects
        // the new values at once.
        out.push(...(configParamsNeedRefresh(tight) ? [refreshIx(), setConfig, refreshIx()] : [setConfig]));
      }
      if (loose.length) out.push(await proposeConfigChange(config, loose.map((x) => ({ __kind: "Reserve", fields: [x] }) as PendingParam)));
      return out;
    }
    case "set_allowlist_root": {
      // A9: the root comes from the server's ALLOWLIST, the same list the
      // proofs are built from; a list sent by the browser must match it.
      const listed = ctx.allowlist ?? [];
      if (listed.length === 0) throw new ComposeError("ALLOWLIST is empty on the server: set it (public wallet addresses) and redeploy before proposing a root");
      if (req.owners && !sameSet(req.owners, listed)) {
        throw new ComposeError("the wallets sent differ from the server's ALLOWLIST: proofs are built from ALLOWLIST, so change ALLOWLIST and redeploy, then propose its root");
      }
      const tree = await buildAllowlist(listed.map((x) => address(x)));
      return [getSetAllowlistRootInstruction({ ...both, admin: signer, root: tree.root }, o)];
    }
    case "cancel_pending":
      return req.role === ROLE_OPERATOR
        ? [getCancelPendingOperatorInstruction({ ...both, admin: signer }, o)]
        : [getCancelPendingInstruction({ ...proto, authority: signer, role: req.role }, o)];
    case "veto_admin":
      // ADR 0034 decision 7: the pauser or a guardian vetoes a pending admin directly; the program checks the signer.
      if (r.protocol.pendingAdmin === DEFAULT_KEY) throw new ComposeError("no admin handover is pending");
      return [getCancelPendingInstruction({ ...proto, authority: signer, role: ROLE_ADMIN }, o)];
    case "cancel_cover_adjustment": {
      // The veto (ADR 0032; audit #3 NEW-R3-6). The program also refuses when nothing is pending.
      const p = r.protocol;
      if (![r.config.operator, p.pauser, ...p.guardians].filter((k) => k !== DEFAULT_KEY).includes(signerAddress)) {
        throw new ComposeError("only the operator, the pauser or a guardian may cancel a cover adjustment: connect that wallet");
      }
      const g = await keyed(req);
      const pending = await adjustmentPda(g.guarantee, o);
      const adj = await fetchPendingAdjustment(rpcFor(ctx.env ?? serverEnv()), pending, READ);
      return [
        getCancelCoverAdjustmentInstruction(
          { ...both, authority: signer, book: g.book, guarantee: g.guarantee, pending, payer: adj.data.payer, agencyKey: g.agencyKey, agencySeq: g.agencySeq },
          o,
        ),
      ];
    }
    case "accept_role": {
      if (req.role === ROLE_OPERATOR) {
        const c = r.config;
        if (c.pendingOperator === DEFAULT_KEY) throw new ComposeError("no operator handover is pending");
        if (c.pendingOperator !== signerAddress) throw new ComposeError(`the connected wallet is not the proposed operator key ${c.pendingOperator}`);
        if (r.now > c.pendingOperatorExpiresAt) throw new ComposeError("the operator proposal expired; the admin proposes it again");
        const readyAt = operatorReadyAt(c.pendingOperatorExpiresAt);
        if (r.now < readyAt) throw new ComposeError(`accept_operator opens at ${readyAt} (the config delay after propose_operator, ADR 0040); now ${r.now}`);
        // The operator check needs the money accounts (the new operator owns neither, ADR 0020).
        return [getAcceptOperatorInstruction({ ...both, newOperator: signer, treasuryAccount: c.treasuryAccount, paymentsAccount: c.paymentsAccount }, o)];
      }
      const p = r.protocol;
      if (p.pendingPauser === DEFAULT_KEY) throw new ComposeError("no pauser handover is pending");
      if (p.pendingPauser !== signerAddress) throw new ComposeError(`the connected wallet is not the proposed pauser key ${p.pendingPauser}`);
      if (r.now > p.pendingPauserExpiresAt) throw new ComposeError("the pauser proposal expired; the admin proposes it again");
      return [await withOperatorKeyMarkers(getAcceptRoleInstruction({ ...proto, newKey: signer, role: ROLE_PAUSER }, o), [signerAddress], o)];
    }
  }
}

/** A 16-byte agency key from hex. */
function agencyKeyBytes(hex: string): Uint8Array {
  const b = fromHex(hex);
  if (b.length !== 16) throw new ComposeError("agencyKey must be 16 bytes of hex");
  return b;
}

/** `Product.end_reason_rules` bits (ADR 0036). */
const END_BY_GUARANTOR_NOTICE = 1 << 1;
const END_DEFINED = 1 << 7;

/** The reserve's product `id` v`version` as read with the reserve, or null. */
function productRules(r: ReserveView, id: number, version: number): Product | null {
  return r.products.find((p) => p.data.productId === id && p.data.productVersion === version)?.data ?? null;
}

/** The product a registration uses: the one named, else the newest active one. */
function pickProduct(r: ReserveView, id?: number, version?: number) {
  const active = r.products.filter((p) => p.data.status === PRODUCT_ACTIVE);
  const p =
    id !== undefined
      ? active.find((x) => x.data.productId === id && (version === undefined || x.data.productVersion === version))
      : [...active].sort((a, b) => b.data.productVersion - a.data.productVersion)[0];
  if (!p) throw new ComposeError(id !== undefined ? `product ${id}${version ? ` v${version}` : ""} is not active on this reserve` : "no active product on this reserve");
  return p;
}

/** Why `accept_admin` by `key` cannot go through now, or null when it can (24 h after the proposal, within its expiry). */
export function acceptAdminRefusal(p: Pick<ReserveView["protocol"], "pendingAdmin" | "pendingAdminReadyAt" | "pendingAdminExpiresAt">, key: Address, now: bigint): string | null {
  if (p.pendingAdmin === DEFAULT_KEY) return "no admin handover is pending";
  if (p.pendingAdmin !== key) return `the connected wallet is not the proposed admin ${p.pendingAdmin}`;
  if (now < p.pendingAdminReadyAt) return `accept_admin opens at ${p.pendingAdminReadyAt} (24 h after propose_admin); now ${now}`;
  if (now > p.pendingAdminExpiresAt) return `the admin handover expired at ${p.pendingAdminExpiresAt}; the admin proposes it again`;
  return null;
}

export type Destination = { kind: 1 | 2 | 3 | 4; name: "payments" | "treasury" | "rent collector" | "compliance account"; current: Address; pending: Address; readyAt: bigint; expiresAt: bigint; other: Address };

/** One destination's state (ADR 0034 §7): payments and treasury on the reserve, the rent collector on the protocol. */
export function destinationState(r: Pick<ReserveView, "config" | "protocol" | "programId">, kind: 1 | 2 | 3 | 4): Destination {
  const c = r.config;
  const p = r.protocol;
  if (kind === 1) return { kind, name: "payments", current: c.paymentsAccount, pending: c.pendingPaymentsAccount, readyAt: c.pendingPaymentsAt, expiresAt: c.pendingPaymentsExpiresAt, other: c.treasuryAccount };
  if (kind === 2) return { kind, name: "treasury", current: c.treasuryAccount, pending: c.pendingTreasuryAccount, readyAt: c.pendingTreasuryAt, expiresAt: c.pendingTreasuryExpiresAt, other: c.paymentsAccount };
  if (kind === 3) return { kind, name: "rent collector", current: p.rentCollector, pending: p.pendingRentCollector, readyAt: p.pendingRentCollectorAt, expiresAt: p.pendingRentCollectorExpiresAt, other: address(r.programId) };
  if (kind === 4) return { kind, name: "compliance account", current: p.complianceAccount, pending: p.pendingComplianceAccount, readyAt: p.pendingComplianceAt, expiresAt: p.pendingComplianceExpiresAt, other: address(r.programId) };
  throw new ComposeError("destination must be 1 (payments), 2 (treasury), 3 (rent collector) or 4 (compliance account)");
}

/** `other_account` of propose/activate for `key`: the other money account (kinds 1–2), unused (3), the key's `OperatorKey` marker (4, must not exist). */
async function destinationOther(d: Destination, key: Address, o: { programAddress: Address }): Promise<Address> {
  return d.kind === 4 ? operatorKeyPda(key, o) : d.other;
}

/** The `set_reserve_config` fields as stored (the shape `configParamsDiff` compares). */
function settable(c: ReserveConfig) {
  return {
    coverageRatioBps: c.coverageRatioBps,
    featureFlags: c.featureFlags,
    mutavCapitalWallet: c.mutavCapitalWallet,
    maxCoverAdjustUntil: c.maxCoverAdjustUntil,
    productMask: c.productMask,
    riskBandMin: c.riskBandMin,
    riskBandMax: c.riskBandMax,
    closeDelaySecs: c.closeDelaySecs,
    settleGraceSecs: c.settleGraceSecs,
    disabledOps: c.disabledOps,
    caps: {
      ...capsInputFromConfig(c.caps),
      maxCoverAdjustBps: c.caps.maxCoverAdjustBps,
      maxNewCoverPerPeriod: c.caps.maxNewCoverPerPeriod,
      maxOpenProvisions: c.caps.maxOpenProvisions,
    },
  };
}

/**
 * The Merkle proof for `request_deposit` / `request_redeem`, built from
 * ALLOWLIST and verified against the on-chain root. Refuses otherwise: the
 * program would reject the request with `NotAllowlisted`.
 */
async function allowlistProof(ctx: ComposeContext, owner: Address): Promise<Uint8Array[]> {
  const listed = ctx.allowlist ?? [];
  const check = await checkAllowlist(ctx.reserve.config.investorAllowlistRoot, listed, owner);
  if (check.state === "not-listed" || !listed.includes(owner)) throw new ComposeError("the connected wallet is not in ALLOWLIST, so no Merkle proof can be built");
  if (!check.proof) throw new ComposeError(ALLOWLIST_TEXT[check.state]);
  return check.proof;
}

/** A price limit as the program stores it: 0 = none (ADR 0023). */
function priceLimit(v: bigint | undefined): bigint {
  if (v === undefined) return 0n;
  if (v < 0n || v > 0xffff_ffff_ffff_ffffn) throw new ComposeError("price limit out of range");
  return v;
}

const sameSet = (a: readonly string[], b: readonly string[]) => {
  const x = new Set(a.map((s) => s.trim()));
  const y = new Set(b);
  return x.size === y.size && [...x].every((k) => y.has(k));
};

/**
 * How many deposits to fill, and the seq to stop before: the pending
 * requests from the head up to the first whose owner is not on the current
 * allowlist (ALLOWLIST, verified against the on-chain root). Refuses when
 * the head itself is de-listed: park it first.
 */
async function allowlistedDepositFill(ctx: ComposeContext, count: number): Promise<{ count: number; end: bigint }> {
  const r = ctx.reserve;
  const end = r.state.nextDepositSeq;
  if (!ctx.ledger?.deposits) return { count, end };
  const listed = ctx.allowlist ?? [];
  const root = Uint8Array.from(r.config.investorAllowlistRoot);
  if (listed.length > 0 && !root.every((x) => x === 0)) {
    const tree = await buildAllowlist(listed.map((x) => address(x)));
    if (!tree.root.every((x, i) => x === root[i])) throw new ComposeError(ALLOWLIST_TEXT["list-mismatch"]);
  }
  const fill = allowlistedFillCount(r.state, { deposits: ctx.ledger.deposits, redeems: [] }, listed, count);
  if (!fill.blocked) return { count, end };
  if (fill.count === 0) {
    throw new ComposeError(`deposit seq ${fill.blocked.seq} at the head belongs to ${fill.blocked.owner}, who is not on the current allowlist: park it (park_deposit, the admin's cancel_deposit) before filling`);
  }
  return { count: fill.count, end: fill.blocked.seq };
}

/** Seqs from the head, skipping none, at most `count`. */
export function queueSeqs(head: bigint, next: bigint, count: number): bigint[] {
  const n = Math.max(0, Math.min(count, Number(next - head)));
  return Array.from({ length: n }, (_, i) => head + BigInt(i));
}

/** The claim filing, from the context's ledger or re-read from the chain. */
async function claimFilingAccount(ctx: ComposeContext, filing: string): Promise<{ address: string; data: ClaimFiling }> {
  const known = ctx.ledger?.filings?.find((f) => f.address === filing);
  if (known) return known;
  if (!isAddress(filing)) throw new ComposeError("filing is not an address");
  return fetchClaimFiling(rpcFor(ctx.env ?? serverEnv()), address(filing), READ);
}

/** A capital request's owner and status, from the context's ledger or re-read from the chain. */
async function requestAccount(ctx: ComposeContext, side: "deposit" | "redeem", at: Address): Promise<{ owner: string; status: number }> {
  const rows = side === "deposit" ? ctx.ledger?.deposits : ctx.ledger?.redeems;
  const known = rows?.find((x) => x.address === at);
  if (known) return known.data;
  const rpc = rpcFor(ctx.env ?? serverEnv());
  return (side === "deposit" ? await fetchDepositRequest(rpc, at, READ) : await fetchRedeemRequest(rpc, at, READ)).data;
}


// ── Compute-unit limits ─────────────────────────────────────────────────────
//
// The program is built with `opt-level = "z"`: a smaller ProgramData for
// more compute units per instruction. A one-instruction transaction gets the
// runtime's 200,000-CU default, so the calls that can come near it carry an
// explicit `SetComputeUnitLimit`: about 1.5x the worst case measured in
// LiteSVM (docs/technical-resources/compute-units.md). No priority fee is
// set, so a limit costs nothing.

export const MAX_COMPUTE_UNIT_LIMIT = 1_400_000;

/** Per kind, for a transaction the connected wallet signs directly. */
export const COMPUTE_UNIT_LIMITS: Partial<Record<TxRequest["kind"], number>> = {
  // 8 whole fills: 148,402 CU.
  fulfil_deposits: 225_000,
  // 8 whole fills: 163,349 CU.
  fulfil_redeems: 250_000,
  // 49,753 CU.
  refresh: 75_000,
  // refresh + set_reserve_config (every field) + refresh: 228,609 CU
  // (CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT in scripts/devnet/lib/compute.ts).
  set_reserve_config: 345_000,
  // Worst case 96,657 CU (approved, exhausting, both book totals clamped).
  // About 1.7x, not 1.5x: running out of compute must never act as a
  // refusal of a claim payment (PAY_CLAIM_COMPUTE_UNIT_LIMIT).
  pay_claim: 170_000,
};

/**
 * The compute a Squads `vault_transaction_execute` needs, whatever the
 * proposal holds (members execute in the Squads app, #152; the scripts'
 * payloads carry it as `executeComputeUnitLimit`): the worst admin call measured through Squads is
 * 203,548 CU (refresh + set_config + refresh), `initialize` through the
 * upgrade multisig 210,469.
 */
export const SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT = 320_000;

// A full batch takes 251,158 CU through Squads: inside SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT (0.78).

/** A proposal holding the refresh, `set_reserve_config`, refresh bundle: 345,000 + Squads overhead 60,000. */
export const SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT = 405_000;

/** Compute Budget `SetComputeUnitLimit` (instruction 2, `u32` units). */
export function setComputeUnitLimitInstruction(units: number): Instruction {
  if (!Number.isInteger(units) || units < 1 || units > MAX_COMPUTE_UNIT_LIMIT) {
    throw new Error(`compute-unit limit must be an integer in [1, ${MAX_COMPUTE_UNIT_LIMIT}], got ${units}`);
  }
  const data = new Uint8Array(5);
  data[0] = 2;
  new DataView(data.buffer).setUint32(1, units, true);
  return { programAddress: address(COMPUTE_BUDGET_PROGRAM), accounts: [], data };
}

/** `ixs` for a direct transaction, behind `SetComputeUnitLimit` when `req`'s kind has a limit. */
export function withComputeUnitLimit(req: TxRequest, ixs: Instruction[]): Instruction[] {
  const units = COMPUTE_UNIT_LIMITS[req.kind];
  return units === undefined ? ixs : [setComputeUnitLimitInstruction(units), ...ixs];
}

/** Is this kind an admin action (so it may be wrapped in a Squads proposal)? */
export const isAdminKind = (req: TxRequest) => ADMIN_KINDS.has(req.kind);

/**
 * An unsigned v0 transaction paid by `feePayer`, as base64 wire bytes. The
 * wallet adds every signature.
 */
export function unsignedTransaction(feePayer: Address, ixs: Instruction[], lifetime: { blockhash: string; lastValidBlockHeight: bigint }): string {
  const msg = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime as never, m),
    (m) => appendTransactionMessageInstructions(ixs, m),
  );
  return getBase64EncodedWireTransaction(compileTransaction(msg));
}

/** For the UI: which accounts an instruction touches, and how. */
export function describeInstructions(ixs: Instruction[], snapshot?: ConfigSnapshot) {
  return ixs.map((ix) => {
    const accounts = (ix.accounts ?? []).map((m) => ({
      address: m.address as string,
      writable: m.role === AccountRole.WRITABLE || m.role === AccountRole.WRITABLE_SIGNER,
      signer: m.role === AccountRole.READONLY_SIGNER || m.role === AccountRole.WRITABLE_SIGNER,
    }));
    let changes: ConfigChange[] | undefined;
    // Callers pass only MUTAV instructions with a config (the build route's composed set).
    if (snapshot && ix.data && ix.data.length >= 8) {
      try {
        if (isConfigWrite(new Uint8Array(ix.data))) changes = setConfigChanges(new Uint8Array(ix.data), snapshot);
      } catch {
        changes = undefined;
      }
    }
    return { program: ix.programAddress as string, accounts, ...(changes ? { changes } : {}) };
  });
}

/**
 * Refuses a second config write while one is live in the multisig: both were
 * composed against the same on-chain values, so the later one could undo a
 * field the earlier one changes when both run.
 */
export function refuseOverlappingSetConfig(proposals: Parameters<typeof pendingSetConfig>[0]) {
  const pending = pendingSetConfig(proposals);
  if (pending !== null) throw new ComposeError(pendingSetConfigText(pending));
}
