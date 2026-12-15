/**
 * What a Squads vault transaction will do, decoded for the approvers (A3):
 * every MUTAV admin instruction with its arguments checked against the chain
 * now, every Compute Budget instruction by name, and anything else flagged as
 * a foreign instruction with its program id. Pure: the server reads the facts
 * (token accounts, NAV, the ALLOWLIST root) and passes them in.
 */
import { getAddressDecoder } from "@solana/kit";
import {
  getActivatePendingDestinationInstructionDataDecoder,
  getProposeConfigChangeInstructionDataDecoder,
  getSetAgencyExposureLimitInstructionDataDecoder,
  getWithdrawFilingInstructionDataDecoder,
  getClassifyUnsolicitedInstructionDataDecoder,
  getBookUnsolicitedInstructionDataDecoder,
  getReturnUnsolicitedInstructionDataDecoder,
  UnsolicitedSource,
  protocolParamLoosens,
  reserveParamLoosens,
  type PendingParam,
  type PendingConfigChange,
  getActivateProductInstructionDataDecoder,
  getAdvanceQueueHeadInstructionDataDecoder,
  getApproveClaimInstructionDataDecoder,
  getCancelPendingDestinationInstructionDataDecoder,
  getCancelPendingInstructionDataDecoder,
  getCreateProductInstructionDataDecoder,
  getProposeDestinationInstructionDataDecoder,
  getProposeOperatorInstructionDataDecoder,
  getRetireProductInstructionDataDecoder,
  getClearFulfilHaltInstructionDataDecoder,
  getFulfilDepositsInstructionDataDecoder,
  getFulfilRedeemsInstructionDataDecoder,
  getProposeAdminInstructionDataDecoder,
  getProposeRoleInstructionDataDecoder,
  getSetAllowlistRootInstructionDataDecoder,
  getSetGuardiansInstructionDataDecoder,
  identifyMutavInstruction,
  MutavInstruction,
  type NavBounds,
  ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
} from "@mutav-finance/mutav-protocol-solana";
import { configChangeNote, configChangeRisk, configFieldValues, PROTOCOL_FIELD, RESERVE_FIELD, setConfigValues, setConfigWrites, type ConfigSnapshot } from "./config-diff";
import { BRS_DECIMALS, fmtBrs, fmtDuration, fmtNav, fmtTime, fmtUnits } from "./format";
import { bytesToHex } from "./serde";

export const COMPUTE_BUDGET_PROGRAM = "ComputeBudget111111111111111111111111111111";

/** One fact an approver reads; `warn` ones are shown as red flags. */
export type ProposalDetail = { label: string; value: string; warn?: boolean };

export type DecodedInstruction = {
  /** `foreign`: neither MUTAV nor Compute Budget. */
  program: "mutav" | "compute-budget" | "foreign";
  programId: string;
  name: string;
  details: ProposalDetail[];
};

/** A vault-transaction instruction with its accounts resolved (null: not resolvable, e.g. through a lookup table). */
export type RawInstruction = { programId: string | null; accounts: (string | null)[]; data: Uint8Array };

/** SPL token account facts (layout: mint [0..32), owner [32..64), delegate [72..108), state [108], close authority [129..165)). */
export type TokenAccountFacts = {
  exists: boolean;
  /** The program that owns the account (should be the reserve's token program). */
  programOwner: string | null;
  mint: string | null;
  owner: string | null;
  delegate: string | null;
  closeAuthority: string | null;
  frozen: boolean;
};

export function tokenAccountFacts(info: { owner: string; data: Uint8Array } | null): TokenAccountFacts {
  if (!info || info.data.length < 165) {
    return { exists: !!info, programOwner: info?.owner ?? null, mint: null, owner: null, delegate: null, closeAuthority: null, frozen: false };
  }
  const d = info.data;
  const dv = new DataView(d.buffer, d.byteOffset, d.byteLength);
  const ad = getAddressDecoder();
  return {
    exists: true,
    programOwner: info.owner,
    mint: ad.decode(d.subarray(0, 32)),
    owner: ad.decode(d.subarray(32, 64)),
    delegate: dv.getUint32(72, true) === 1 ? ad.decode(d.subarray(76, 108)) : null,
    frozen: d[108] === 2,
    closeAuthority: dv.getUint32(129, true) === 1 ? ad.decode(d.subarray(133, 165)) : null,
  };
}

export type DecodeContext = {
  programId: string;
  /** The reserve's ReserveConfig PDA: an instruction aimed at another reserve is flagged. */
  configAddress?: string | null;
  /** The ProtocolConfig PDA: a protocol-level instruction aimed at another is flagged. */
  protocolAddress?: string | null;
  /** On-chain configs now (config-write diffs, token account checks). */
  config?: ConfigSnapshot;
  /** NAV per share now (NAV_SCALE): fills check `conversion`, clear_fulfil_halt `published`. */
  nav?: { conversion: bigint; published: bigint };
  /** Hex root of the server's ALLOWLIST (null: ALLOWLIST is empty). Undefined: not computed. */
  allowlistRoot?: string | null;
  /** Token accounts named by a payments / treasury `propose_destination`, by address. */
  tokenAccounts?: Record<string, TokenAccountFacts>;
  /** PAYMENTS_OWNER, when set. */
  paymentsOwner?: string | null;
  /** Each proposed agency's exposure limit now, by hex agency key; null: the reserve has no book for it yet (audit #5 R5T-4). */
  exposureLimits?: Record<string, bigint | null>;
  /**
   * The two pending-config PDAs (protocol, this reserve) by address, so a cancel names its target
   * without a fetch (audit #5 A-R3-1). `pending`: what the slot holds now (null: empty); read only
   * for live proposals, undefined otherwise.
   */
  pendingSlots?: Record<string, { target: "protocol" | "reserve"; pending?: PendingConfigChange | null }>;
};

/** The hex agency keys a reserve `propose_config_change` sets an exposure limit for (the server reads their books). */
export function exposureLimitKeys(ix: RawInstruction, programId: string): string[] {
  if (ix.programId !== programId) return [];
  try {
    if (identifyMutavInstruction(ix.data) !== MutavInstruction.ProposeConfigChange) return [];
    return getProposeConfigChangeInstructionDataDecoder()
      .decode(ix.data)
      .params.flatMap((p) => (p.__kind === "AgencyExposureLimit" ? [bytesToHex(Uint8Array.from(p.agencyKey))] : []));
  } catch {
    return [];
  }
}

/**
 * The context to decode one proposal with. A proposal that can no longer
 * execute (Executed, Cancelled, Rejected, stale) keeps its recorded NAV bounds
 * but drops the NAV-now check: "execute fails with NavOutOfBounds" is
 * meaningless for a fill that already ran.
 */
export function contextForProposal(ctx: DecodeContext, live: boolean): DecodeContext {
  if (live) return ctx;
  // A finished cancel names its target, but what is pending now says nothing about it.
  const pendingSlots = ctx.pendingSlots && Object.fromEntries(Object.entries(ctx.pendingSlots).map(([k, v]) => [k, { target: v.target }]));
  return { ...ctx, nav: undefined, pendingSlots };
}

const MUTAV_NAMES = Object.fromEntries(
  Object.entries(MutavInstruction).filter(([, v]) => typeof v === "number").map(([k, v]) => [v as number, k]),
) as Record<number, string>;

const ROLE_NAMES: Record<number, string> = { 1: "operator", 2: "pauser", 3: "admin" };
const roleName = (r: number) => ROLE_NAMES[r] ?? `unknown role ${r}`;

const COMPUTE_BUDGET_NAMES = ["RequestUnits", "RequestHeapFrame", "SetComputeUnitLimit", "SetComputeUnitPrice", "SetLoadedAccountsDataSizeLimit"];

/**
 * The MUTAV instructions the admin vault signs, with where their reserve
 * (`ReserveConfig`) or, for protocol-level ones, their `ProtocolConfig`
 * account sits (ADR 0033 account order). Any other MUTAV instruction in a
 * proposal is flagged.
 */
type Target = { reserve: number } | { protocol: number };
const CONFIG_AT = new Map<MutavInstruction, Target>([
  [MutavInstruction.AcceptAdmin, { protocol: 1 }],
  [MutavInstruction.ProposeRole, { protocol: 1 }],
  [MutavInstruction.CancelPending, { protocol: 1 }],
  [MutavInstruction.ProposeAdmin, { protocol: 1 }],
  [MutavInstruction.SetGuardians, { protocol: 1 }],
  [MutavInstruction.SetProtocolConfig, { protocol: 1 }],
  [MutavInstruction.Pause, { protocol: 1 }],
  [MutavInstruction.Unpause, { protocol: 1 }],
  [MutavInstruction.RevokePauser, { protocol: 1 }],
  [MutavInstruction.ActivateProduct, { protocol: 1 }],
  [MutavInstruction.RetireProduct, { protocol: 1 }],
  [MutavInstruction.CreateProduct, { protocol: 2 }],
  [MutavInstruction.ProposeOperator, { reserve: 2 }],
  [MutavInstruction.CancelPendingOperator, { reserve: 2 }],
  [MutavInstruction.ProposeDestination, { reserve: 2 }],
  [MutavInstruction.CancelPendingDestination, { reserve: 2 }],
  [MutavInstruction.ActivatePendingDestination, { reserve: 1 }],
  [MutavInstruction.SetAllowlistRoot, { reserve: 2 }],
  [MutavInstruction.SetReserveConfig, { reserve: 2 }],
  [MutavInstruction.PromoteReserve, { reserve: 2 }],
  [MutavInstruction.FulfilDeposits, { reserve: 2 }],
  [MutavInstruction.FulfilRedeems, { reserve: 2 }],
  [MutavInstruction.ClearFulfilHalt, { reserve: 2 }],
  [MutavInstruction.RevokeOperator, { reserve: 2 }],
  [MutavInstruction.ApproveClaim, { reserve: 2 }],
  [MutavInstruction.CancelDeposit, { reserve: 3 }],
  [MutavInstruction.CancelRedeem, { reserve: 3 }],
  [MutavInstruction.Refresh, { reserve: 1 }],
  [MutavInstruction.AdvanceQueueHead, { reserve: 0 }],
  // ADR 0038 (A-R3-1, #190). Propose always passes the reserve whose event log
  // records it at 3 (protocol at 2); its `target` argument is checked below.
  [MutavInstruction.ProposeConfigChange, { reserve: 3 }],
  [MutavInstruction.CancelConfigChange, { reserve: 2 }],
  [MutavInstruction.ActivateConfigChange, { reserve: 1 }],
  [MutavInstruction.SetAgencyExposureLimit, { reserve: 2 }],
  [MutavInstruction.WithdrawFiling, { reserve: 2 }],
  // ADR 0024.
  [MutavInstruction.ClassifyUnsolicited, { reserve: 2 }],
  [MutavInstruction.BookUnsolicited, { reserve: 2 }],
  [MutavInstruction.ReturnUnsolicited, { reserve: 2 }],
]);

/** `propose_destination` kinds (ADR 0034 §7). */
const DESTINATION: Record<number, "payments" | "treasury" | "rent collector" | "compliance account"> = { 1: "payments", 2: "treasury", 3: "rent collector", 4: "compliance account" };
const destinationName = (k: number) => DESTINATION[k] ?? `unknown destination ${k}`;

/** The token account a payments / treasury `propose_destination` points at (`new_account`, accounts[4]), or null. */
export function newMoneyAccount(ix: RawInstruction, programId: string): string | null {
  if (ix.programId !== programId) return null;
  try {
    if (identifyMutavInstruction(ix.data) !== MutavInstruction.ProposeDestination) return null;
    const kind = getProposeDestinationInstructionDataDecoder().decode(ix.data).kind;
    if (kind !== 1 && kind !== 2) return null;
  } catch {
    return null;
  }
  return ix.accounts[4] ?? null;
}

function navCheck(bounds: NavBounds, nav: bigint | undefined, which: string): ProposalDetail[] {
  const out: ProposalDetail[] = [{ label: "NAV bounds", value: `${fmtNav(bounds.min)} – ${fmtNav(bounds.max)}` }];
  if (nav === undefined) return out;
  const inside = nav >= bounds.min && nav <= bounds.max;
  out.push({ label: `${which} NAV now`, value: `${fmtNav(nav)} (${inside ? "inside the bounds" : "OUTSIDE the bounds: execute fails with NavOutOfBounds"})`, warn: !inside });
  return out;
}

function moneyAccountDetails(account: string | null, side: "payments" | "treasury", ctx: DecodeContext): ProposalDetail[] {
  if (!account) return [{ label: `new ${side} account`, value: "not resolvable", warn: true }];
  // Where money goes: always a red flag to check (A-R3-3).
  const out: ProposalDetail[] = [{ label: `new ${side} account`, value: account, warn: true }];
  const c = ctx.config?.config;
  const other = side === "payments" ? c?.treasuryAccount : c?.paymentsAccount;
  if (other && account === other) out.push({ label: "same account", value: `it is also the ${side === "payments" ? "treasury" : "payments"} account`, warn: true });
  const f = ctx.tokenAccounts?.[account];
  if (!f) return out;
  if (!f.exists) return [...out, { label: "account", value: "does not exist", warn: true }];
  if (f.mint === null) return [...out, { label: "account", value: `not an SPL token account (owned by ${f.programOwner})`, warn: true }];
  if (c && f.programOwner !== c.reserveTokenProgram) out.push({ label: "token program", value: `${f.programOwner}, not the reserve's ${c.reserveTokenProgram}`, warn: true });
  const ownerIsOperator = !!c && f.owner === c.operator;
  out.push({ label: "SPL owner", value: ownerIsOperator ? `${f.owner} (the operator key: a compromised operator could take these funds)` : (f.owner ?? "—"), warn: ownerIsOperator });
  if (side === "payments" && ctx.paymentsOwner && f.owner !== ctx.paymentsOwner) out.push({ label: "expected owner", value: `${ctx.paymentsOwner} (PAYMENTS_OWNER)`, warn: true });
  const wrongMint = !!c && f.mint !== c.reserveMint;
  out.push({ label: "mint", value: wrongMint ? `${f.mint} (not the reserve mint ${c!.reserveMint})` : f.mint, warn: wrongMint });
  out.push({ label: "delegate", value: f.delegate ?? "none", warn: f.delegate !== null });
  if (f.closeAuthority) out.push({ label: "close authority", value: f.closeAuthority, warn: true });
  if (f.frozen) out.push({ label: "state", value: "frozen", warn: true });
  return out;
}

const DEFAULT_KEY = "11111111111111111111111111111111";
const keyOrEmpty = (k: string) => (k === DEFAULT_KEY ? "empty" : k);

/** One `propose_config_change` param as from → to against the chain now (A-R3-1, #190). */
function pendingParamDetail(p: PendingParam, ctx: DecodeContext, delay: string): ProposalDetail {
  if (p.__kind === "AgencyExposureLimit") {
    const key = bytesToHex(Uint8Array.from(p.agencyKey));
    const lim = (v: bigint) => (v === 0n ? "0 (off)" : fmtBrs(v));
    const now = ctx.exposureLimits?.[key];
    // R5T-4: the book is read; a tightening is accepted too and waits the delay (set_agency_exposure_limit applies it at once).
    if (now === null) return { label: `agency ${key} exposure limit`, value: `→ ${lim(p.limit)}: no book in this reserve yet: activation fails unless the operator opens it first`, warn: true };
    if (now === p.limit) return { label: `agency ${key} exposure limit`, value: `${lim(now)} → ${lim(p.limit)}: same as on-chain now`, warn: true };
    const loosens = now === undefined ? null : now !== 0n && (p.limit === 0n || p.limit > now);
    const effect = loosens === null ? `(limit now not read): ${delay}` : loosens ? `loosens, ${delay}` : `tightens, accepted and applied after the delay (set_agency_exposure_limit would apply it at once)`;
    return { label: `agency ${key} exposure limit`, value: `${now === undefined ? "" : `${lim(now)} `}→ ${lim(p.limit)}: ${effect}`, warn: true };
  }
  // Role params take a vetoer away (audit #5 NEW-P2-1). Each binds the key it removes (`old`): that key may not
  // veto it, and activation refuses it once the chain holds another key there.
  if (p.__kind === "Guardian") {
    const now = ctx.config?.protocol.guardians[p.slot];
    const stale = now !== undefined && now !== p.old ? ` (the slot now holds ${keyOrEmpty(now)}: activation will refuse it)` : "";
    return { label: `guardian slot ${p.slot}`, value: `${keyOrEmpty(p.old)} → ${keyOrEmpty(p.key)}${stale}: removes or replaces a vetoer, ${delay}; the removed key may not veto it`, warn: true };
  }
  if (p.__kind === "RevokePauser") {
    const now = ctx.config?.protocol.pauser;
    const stale = now !== undefined && now !== p.old ? ` (the pauser is now ${keyOrEmpty(now)}: activation will refuse it)` : "";
    return { label: "pauser", value: `${keyOrEmpty(p.old)} → empty${stale} (the pending pauser is cleared too): removes a vetoer, ${delay}; the pauser may not veto it`, warn: true };
  }
  // The external holdings slot (ADR 0043). Its on-chain values are not read here: compare by hand.
  if (p.__kind === "ExternalGain") {
    return { label: "external value", value: `+${fmtBrs(p.amount)} on attestation ${bytesToHex(Uint8Array.from(p.attestationHash))}: raises a posted value, ${delay}; deposit fills wait while it is pending`, warn: true };
  }
  if (p.__kind === "ExternalBounds") {
    const b = p.fields[0];
    return { label: "external slot bounds", value: `cap ${b.capBps} bps, haircut ${b.haircutBps} bps, maximum age ${b.maxAgeSecs} s, raise limit ${fmtBrs(b.maxRaisePerPeriod)} per ${b.raisePeriodSecs} s (written whole; on-chain values not read): ${delay}`, warn: true };
  }
  if (p.__kind === "ExternalMarkdown") {
    return { label: "external slot markdown", value: `${p.from} → ${p.to} bps: undoes an emergency markdown, ${delay}`, warn: true };
  }
  const param = p.fields[0];
  const field = p.__kind === "Reserve" ? RESERVE_FIELD[p.fields[0].__kind] : PROTOCOL_FIELD[p.fields[0].__kind];
  const to = String(param.fields[0]);
  if (!ctx.config) return { label: field, value: `→ ${to} (on-chain value not read): ${delay}`, warn: true };
  const from = configFieldValues(ctx.config)[field] ?? "—";
  // R5T-4: compared on the raw values, so an unchanged field never reads "tightens".
  if (from === to) return { label: field, value: `${from} → ${to}: same as on-chain now`, warn: true };
  const loosens = p.__kind === "Reserve" ? reserveParamLoosens(p.fields[0], ctx.config.config) : protocolParamLoosens(p.fields[0], ctx.config.protocol);
  // R5T-4: the program accepts a tightening here too; it waits the delay like a loosening.
  return { label: field, value: `${from} → ${to}: ${loosens ? `loosens, ${delay}` : "tightens against on-chain now: accepted and applied after the delay (set_*_config would apply it at once)"}`, warn: true };
}

/**
 * What a `cancel_config_change` vetoes (audit #5 A-R3-1): its target, named by comparing the slot
 * with the two derived PDAs, and, for a live proposal, what the slot holds now. The cancel acts on
 * whatever is pending at execution, not on what was pending when it was proposed.
 */
function cancelConfigDetails(slot: string | null, ctx: DecodeContext): ProposalDetail[] {
  if (!slot) return [{ label: "vetoes", value: "the pending config change (not resolvable)", warn: true }];
  const known = ctx.pendingSlots?.[slot];
  if (!known) {
    const read = ctx.pendingSlots !== undefined;
    return [{ label: "vetoes", value: `the pending config change ${slot}${read ? " (not this protocol's or this reserve's slot)" : ""}`, warn: read }];
  }
  const out: ProposalDetail[] = [{ label: "vetoes", value: `the pending change to ${known.target === "protocol" ? "the protocol config" : "this reserve's config"} (${slot})` }];
  if (known.pending === undefined) return out;
  if (known.pending === null) return [...out, { label: "pending now", value: "nothing pending: this cancel will fail", warn: true }];
  const pc = known.pending;
  const delay = "acts on whatever is pending at execution";
  return [
    ...out,
    ...pc.params.map((p) => {
      const d = pendingParamDetail(p, ctx, delay);
      return { ...d, label: `pending: ${d.label}`, warn: false };
    }),
    { label: "pending ready at", value: fmtTime(pc.readyAt) },
    { label: "pending expires at", value: fmtTime(pc.expiresAt) },
    { label: "note", value: "the cancel acts on whatever is pending at execution, not on what is shown here" },
  ];
}

function mutavDetails(kind: MutavInstruction, ix: RawInstruction, ctx: DecodeContext): ProposalDetail[] {
  const d = ix.data;
  switch (kind) {
    case MutavInstruction.ProposeRole: {
      const a = getProposeRoleInstructionDataDecoder().decode(d);
      return [
        { label: "role", value: roleName(a.role) },
        // A role key is authority: shown open and flagged (A-R3-3).
        { label: "new key", value: a.key, warn: true },
        // Only into an empty seat: replacing a set pauser waits the config delay (audit #5 NEW-P2-1).
        ...(ctx.config && ctx.config.protocol.pauser !== DEFAULT_KEY
          ? [{ label: "effect", value: `the pauser ${ctx.config.protocol.pauser} is set: the program refuses this (revoke it first with propose_config_change, after the config delay)`, warn: true }]
          : []),
      ];
    }
    case MutavInstruction.CancelPending:
      return [{ label: "role", value: roleName(getCancelPendingInstructionDataDecoder().decode(d).role) }];
    case MutavInstruction.ProposeAdmin:
      return [
        { label: "role", value: "admin" },
        { label: "new key", value: getProposeAdminInstructionDataDecoder().decode(d).key, warn: true },
      ];
    case MutavInstruction.ProposeOperator:
      return [
        { label: "role", value: "operator (this reserve)" },
        { label: "new key", value: getProposeOperatorInstructionDataDecoder().decode(d).key, warn: true },
      ];
    case MutavInstruction.ProposeDestination: {
      const kind = getProposeDestinationInstructionDataDecoder().decode(d).kind;
      const delay = [{ label: "takes effect", value: "after the destination delay, when anyone activates it, within 72 h after it is ready; the pauser or a guardian may veto it" }];
      if (kind === 1 || kind === 2) return [...moneyAccountDetails(ix.accounts[4] ?? null, kind === 1 ? "payments" : "treasury", ctx), ...delay];
      return [{ label: `new ${destinationName(kind)}`, value: ix.accounts[4] ?? "not resolvable", warn: true }, ...delay];
    }
    case MutavInstruction.CancelPendingDestination:
      return [{ label: "vetoes", value: `the pending ${destinationName(getCancelPendingDestinationInstructionDataDecoder().decode(d).kind)} change` }];
    case MutavInstruction.ActivatePendingDestination:
      return [{ label: "installs", value: `the pending ${destinationName(getActivatePendingDestinationInstructionDataDecoder().decode(d).kind)} account ${ix.accounts[3] ?? ""}`.trim(), warn: true }];
    case MutavInstruction.CreateProduct: {
      const a = getCreateProductInstructionDataDecoder().decode(d).args;
      return [
        { label: "product", value: `${a.productId} v${a.version} (created as DRAFT)` },
        { label: "claims tail", value: fmtDuration(a.claimsTailSecs) },
        { label: "guarantor notice", value: fmtDuration(a.guarantorNoticeSecs) },
        { label: "terms hash", value: bytesToHex(Uint8Array.from(a.termsHash)) },
      ];
    }
    case MutavInstruction.ActivateProduct: {
      const a = getActivateProductInstructionDataDecoder().decode(d);
      return [{ label: "product", value: `${a.productId} v${a.version} → ACTIVE: new guarantees may use it`, warn: true }];
    }
    case MutavInstruction.RetireProduct: {
      const a = getRetireProductInstructionDataDecoder().decode(d);
      return [{ label: "product", value: `${a.productId} v${a.version} → RETIRED: no new guarantee may use it` }];
    }
    case MutavInstruction.SetAllowlistRoot: {
      const root = bytesToHex(Uint8Array.from(getSetAllowlistRootInstructionDataDecoder().decode(d).root));
      const out: ProposalDetail[] = [{ label: "root", value: root }];
      if (ctx.allowlistRoot === undefined) return out;
      const match = ctx.allowlistRoot !== null && ctx.allowlistRoot === root;
      out.push({
        label: "server ALLOWLIST",
        value: match ? "matches this root" : ctx.allowlistRoot === null ? "ALLOWLIST is empty: no proof can be built for this root" : `DIFFERS: ALLOWLIST hashes to ${ctx.allowlistRoot}`,
        warn: !match,
      });
      return out;
    }
    case MutavInstruction.FulfilDeposits: {
      const a = getFulfilDepositsInstructionDataDecoder().decode(d);
      return [
        { label: "count", value: String(a.count) },
        // 12 fixed accounts (layout pass: protocol, instructions sysvar), then the queue.
        { label: "queue accounts", value: String(Math.max(0, ix.accounts.length - 12)) },
        ...navCheck(a.navBounds, ctx.nav?.conversion, "conversion"),
      ];
    }
    case MutavInstruction.FulfilRedeems: {
      const a = getFulfilRedeemsInstructionDataDecoder().decode(d);
      return [
        { label: "count", value: String(a.count) },
        { label: "max assets", value: fmtBrs(a.maxAssets) },
        // 15 fixed accounts, then the queue.
        { label: "queue accounts", value: String(Math.max(0, ix.accounts.length - 15)) },
        ...navCheck(a.navBounds, ctx.nav?.conversion, "conversion"),
      ];
    }
    case MutavInstruction.ClearFulfilHalt:
      return navCheck(getClearFulfilHaltInstructionDataDecoder().decode(d).navBounds, ctx.nav?.published, "published");
    case MutavInstruction.SetProtocolConfig:
    case MutavInstruction.SetReserveConfig: {
      // Every value open; loosening a risk cap is a red flag (A-R3-3).
      if (!ctx.config) {
        return setConfigValues(d).map((c) => {
          const risk = configChangeRisk(c.field, null, c.to);
          const note = risk ?? configChangeNote(c.field, c.to);
          return { label: c.field, value: `→ ${c.to} (on-chain value not read)${note ? `: ${note}` : ""}`, warn: !!risk };
        });
      }
      // Every written field, also those equal to on-chain now: the proposal still writes them.
      const writes = setConfigWrites(d, ctx.config);
      if (writes.length === 0) return [{ label: "changes", value: "writes no field" }];
      return writes.map((c) => {
        if (c.same) return { label: c.field, value: `${c.to} (same as on-chain now)` };
        const risk = configChangeRisk(c.field, c.from, c.to);
        const note = risk ?? configChangeNote(c.field, c.to);
        return { label: c.field, value: `${c.from} → ${c.to}${note ? ` (${note})` : ""}`, warn: !!risk };
      });
    }
    case MutavInstruction.Unpause:
      // Lifts the emergency stop: flagged so approvers confirm the cause is fixed.
      return [{ label: "effect", value: "lifts the pause: capital requests and fills, new guarantees and allocations resume; confirm the cause of the pause is fixed", warn: true }];
    case MutavInstruction.RevokePauser:
      // A set pauser is removed only through propose_config_change (audit #5 NEW-P2-1).
      return [{ label: "effect", value: "clears the pending pauser; refused while a pauser is set (removing it waits the config delay)", warn: true }];
    case MutavInstruction.SetGuardians: {
      const want = getSetGuardiansInstructionDataDecoder().decode(d).guardians;
      const have = ctx.config?.protocol.guardians;
      // Only filling empty slots applies at once (audit #5 NEW-P2-1).
      return want.map((k, i) => {
        const from = have?.[i];
        const removes = from !== undefined && from !== DEFAULT_KEY && from !== k;
        return {
          label: `guardian slot ${i}`,
          value: `${from === undefined ? "(on-chain value not read)" : keyOrEmpty(from)} → ${keyOrEmpty(k)}${removes ? ": removes or replaces a vetoer, the program refuses it (propose it with the config delay)" : ""}`,
          warn: true,
        };
      });
    }
    case MutavInstruction.ApproveClaim: {
      const a = getApproveClaimInstructionDataDecoder().decode(d);
      return [
        { label: "claim filing", value: ix.accounts[5] ?? "not resolvable", warn: !ix.accounts[5] },
        { label: "guarantee", value: `${bytesToHex(Uint8Array.from(a.agencyKey))}#${a.agencySeq}` },
        { label: "notice ref hash", value: bytesToHex(Uint8Array.from(a.noticeRefHash)) },
        { label: "amount", value: `${fmtBrs(a.amount)} (must equal the filing's provision)` },
        { label: "expected revision", value: String(a.expectedRevision) },
      ];
    }
    case MutavInstruction.CancelDeposit:
    case MutavInstruction.CancelRedeem: {
      // The vault signs as admin, so the program parks the request (ADR 0030).
      return [
        { label: "request", value: ix.accounts[5] ?? "not resolvable", warn: !ix.accounts[5] },
        { label: "owner", value: ix.accounts[1] ?? "not resolvable", warn: !ix.accounts[1] },
        { label: "effect", value: "parks the request: nothing moves; only the owner collects the escrow" },
      ];
    }
    case MutavInstruction.ProposeConfigChange: {
      const a = getProposeConfigChangeInstructionDataDecoder().decode(d);
      const which =
        a.target === ctx.protocolAddress ? "the protocol config" : a.target === ctx.configAddress ? "this reserve's config" : `${a.target} (not this protocol's or this reserve's config)`;
      const known = a.target === ctx.protocolAddress || a.target === ctx.configAddress;
      const secs = ctx.config?.protocol.configDelaySecs;
      const delay = `applies after config_delay_secs${secs === undefined ? "" : ` (${fmtDuration(secs)})`}, when anyone activates it; the admin, the pauser or a guardian may veto it`;
      // Audit #5 R5P-1: a role param must stand alone, or the program refuses the proposal.
      const mixed = a.params.length > 1 && a.params.some((p) => p.__kind === "Guardian" || p.__kind === "RevokePauser");
      return [
        { label: "target", value: which, warn: !known && (!!ctx.protocolAddress || !!ctx.configAddress) },
        ...a.params.map((p) => pendingParamDetail(p, ctx, delay)),
        ...(mixed ? [{ label: "refused", value: "a guardian or pauser change must be the only param of its proposal: the program refuses this one (VetoerChangeMustStandAlone)", warn: true }] : []),
      ];
    }
    case MutavInstruction.CancelConfigChange:
      return [...cancelConfigDetails(ix.accounts[4] ?? null, ctx), { label: "rent back to", value: ix.accounts[5] ?? "not resolvable" }];
    case MutavInstruction.ActivateConfigChange:
      return [{ label: "applies", value: `the pending config change ${ix.accounts[6] ?? "(not resolvable)"}`, warn: true }];
    case MutavInstruction.SetAgencyExposureLimit: {
      const a = getSetAgencyExposureLimitInstructionDataDecoder().decode(d);
      return [
        { label: "agency", value: bytesToHex(Uint8Array.from(a.agencyKey)) },
        // The program refuses a raise or 0 here (it goes through propose_config_change).
        { label: "exposure limit", value: `→ ${fmtBrs(a.limit)} (a first or lower limit: applies at once)` },
      ];
    }
    case MutavInstruction.WithdrawFiling: {
      const a = getWithdrawFilingInstructionDataDecoder().decode(d);
      return [
        { label: "claim filing", value: ix.accounts[6] ?? "not resolvable", warn: !ix.accounts[6] },
        { label: "guarantee", value: `${bytesToHex(Uint8Array.from(a.agencyKey))}#${a.agencySeq}` },
        { label: "notice ref hash", value: bytesToHex(Uint8Array.from(a.noticeRefHash)) },
        { label: "amount", value: `${fmtBrs(a.amount)} (must equal the filing's provision; released, not paid)` },
        { label: "expected revision", value: String(a.expectedRevision) },
      ];
    }
    case MutavInstruction.ClassifyUnsolicited: {
      const a = getClassifyUnsolicitedInstructionDataDecoder().decode(d);
      return [
        { label: "amount", value: `${fmtBrs(a.amount)} from the income inbox to unsolicited` },
        { label: "check", value: "every issuer statement of the period is swept first: issuer income is never classified", warn: true },
      ];
    }
    case MutavInstruction.BookUnsolicited: {
      const a = getBookUnsolicitedInstructionDataDecoder().decode(d);
      const kind = a.kind === 3 ? "BACKSTOP: MUTAV money, no shares" : a.kind === 2 ? "UNSOLICITED" : `unknown kind ${a.kind} (refused)`;
      return [
        { label: "kind", value: kind, warn: a.kind !== 2 },
        { label: "amount", value: `${fmtBrs(a.amount)} into the reserve: raises NAV for every holder, no fee take` },
        {
          label: "ref hash",
          value: `${bytesToHex(Uint8Array.from(a.refHash))} (${a.kind === 3 ? `sha256("mutav:backstop:" ‖ hex sha256 of the founders' signed decision record)` : `sha256("mutav:unsolicited:" ‖ the original transfer's base58 signature)`})`,
        },
      ];
    }
    case MutavInstruction.ReturnUnsolicited: {
      const a = getReturnUnsolicitedInstructionDataDecoder().decode(d);
      // `to` (account 6) absent is encoded as the program id: a burn.
      const to = ix.accounts[6];
      const burn = !to || to === ix.programId;
      const source = UnsolicitedSource[a.source] ?? `unknown source ${a.source}`;
      // R5T-8: amounts in units (BRS and shares both have 6 decimals), the mint of a foreign token shown.
      const amount =
        a.source === UnsolicitedSource.Lamports
          ? `${a.amount} lamports`
          : a.source === UnsolicitedSource.Foreign
            ? `${a.amount} base units of mint ${ix.accounts[7] ?? "not resolvable"}`
            : a.source === UnsolicitedSource.PendingRedemptionsSurplus
              ? `${fmtUnits(a.amount, BRS_DECIMALS, 6)} shares`
              : fmtBrs(a.amount);
      return [
        { label: "source", value: `${source} (from ${ix.accounts[5] ?? "not resolvable"})` },
        { label: "amount", value: amount, warn: a.source === UnsolicitedSource.Foreign },
        burn
          ? { label: "burns", value: "surplus shares in pending_redemptions: raises NAV for every holder" }
          : { label: "destination", value: `${to}: the program accepts only the compliance account or its token account (audit #5 R5T-2); MUTAV screens and refunds the sender off-chain` },
        { label: "ref hash", value: `${bytesToHex(Uint8Array.from(a.refHash))} (sha256 of the original transfer's signature)` },
      ];
    }
    case MutavInstruction.AdvanceQueueHead: {
      const a = getAdvanceQueueHeadInstructionDataDecoder().decode(d);
      return [
        { label: "queue", value: String(a.queue) },
        { label: "max", value: String(a.max) },
      ];
    }
    default:
      return [];
  }
}

/** One vault-transaction instruction, decoded for the approvers. */
export function decodeInstruction(ix: RawInstruction, ctx: DecodeContext): DecodedInstruction {
  if (ix.programId === null) {
    return { program: "foreign", programId: "(address lookup table)", name: "foreign instruction", details: [{ label: "program", value: "not resolvable from the proposal", warn: true }] };
  }
  if (ix.programId === COMPUTE_BUDGET_PROGRAM) {
    const tag = ix.data[0];
    const known = tag !== undefined && tag >= 1 && tag < COMPUTE_BUDGET_NAMES.length;
    const name = known ? COMPUTE_BUDGET_NAMES[tag]! : "unknown";
    const details: ProposalDetail[] = known ? [] : [{ label: "data", value: `unknown Compute Budget instruction${tag === undefined ? "" : ` (tag ${tag})`}`, warn: true }];
    if (tag === 2 && ix.data.length >= 5) details.push({ label: "units", value: String(new DataView(ix.data.buffer, ix.data.byteOffset).getUint32(1, true)) });
    if (tag === 3 && ix.data.length >= 9) details.push({ label: "micro-lamports per unit", value: String(new DataView(ix.data.buffer, ix.data.byteOffset).getBigUint64(1, true)) });
    return { program: "compute-budget", programId: ix.programId, name, details };
  }
  // CreateIdempotent ahead of a token return_unsolicited (the compliance account's ATA): payer, ata, owner, mint.
  if (ix.programId === ASSOCIATED_TOKEN_PROGRAM_ADDRESS && ix.data.length === 1 && ix.data[0] === 1) {
    const [payer, ata, owner, mint] = ix.accounts;
    return { program: "foreign", programId: ix.programId, name: "create associated token account (idempotent)", details: [{ label: "owner", value: owner ?? "not resolvable" }, { label: "mint", value: mint ?? "not resolvable" }, { label: "account", value: ata ?? "not resolvable" }, { label: "payer", value: payer ?? "not resolvable" }] };
  }
  if (ix.programId !== ctx.programId) {
    return { program: "foreign", programId: ix.programId, name: "foreign instruction", details: [{ label: "program", value: ix.programId, warn: true }] };
  }
  let kind: MutavInstruction;
  try {
    kind = identifyMutavInstruction(ix.data);
  } catch {
    return { program: "mutav", programId: ix.programId, name: "unknown", details: [{ label: "data", value: "not a known MUTAV instruction", warn: true }] };
  }
  const name = MUTAV_NAMES[kind] ?? "unknown";
  const details: ProposalDetail[] = [];
  const at = CONFIG_AT.get(kind);
  if (at === undefined) details.push({ label: "instruction", value: "not an admin instruction: the reserve admin vault does not normally sign it", warn: true });
  if (at && "reserve" in at && ctx.configAddress && ix.accounts[at.reserve] !== ctx.configAddress) {
    details.push({ label: "reserve", value: `${ix.accounts[at.reserve] ?? "not resolvable"}, not this reserve's ${ctx.configAddress}`, warn: true });
  }
  if (at && "protocol" in at && ctx.protocolAddress && ix.accounts[at.protocol] !== ctx.protocolAddress) {
    details.push({ label: "protocol", value: `${ix.accounts[at.protocol] ?? "not resolvable"}, not this protocol's ${ctx.protocolAddress}`, warn: true });
  }
  if (ix.accounts.some((a) => a === null)) details.push({ label: "accounts", value: "some are not resolvable (address lookup table)", warn: true });
  try {
    details.push(...mutavDetails(kind, ix, ctx));
  } catch {
    details.push({ label: "arguments", value: "could not be decoded", warn: true });
  }
  return { program: "mutav", programId: ix.programId, name, details };
}

export const SQUADS_CONFIG_CHANGE = "Squads config change";

/** Squads v4 member permissions (bit mask), as `@sqds/multisig` defines them. */
export const SQUADS_PERMISSIONS = [
  [1, "Initiate"],
  [2, "Vote"],
  [4, "Execute"],
] as const;

export const squadsPermissions = (mask: number): string => {
  const names = SQUADS_PERMISSIONS.filter(([bit]) => (mask & bit) !== 0).map(([, n]) => n);
  const unknown = mask & ~7;
  return `${names.join(", ") || "none"}${unknown ? ` + unknown bits 0x${unknown.toString(16)}` : ""} (mask ${mask})`;
};

const SPENDING_PERIODS = ["one time", "per day", "per week", "per month"];

/**
 * One Squads v4 `ConfigAction` with its arguments, as plain values (the
 * server converts the SDK's web3.js types; `lib/server/squads.ts`). The set
 * is `ConfigActionRecord` in `@sqds/multisig` 2.1.x.
 */
export type SquadsConfigAction =
  | { kind: "AddMember"; key: string; permissions: number }
  | { kind: "RemoveMember"; key: string }
  | { kind: "ChangeThreshold"; threshold: number }
  | { kind: "SetTimeLock"; seconds: number }
  | { kind: "AddSpendingLimit"; createKey: string; vaultIndex: number; mint: string; amount: bigint; period: number; members: string[]; destinations: string[] }
  | { kind: "RemoveSpendingLimit"; spendingLimit: string }
  | { kind: "SetRentCollector"; rentCollector: string | null }
  | { kind: "Unknown"; name: string };

/** The multisig now, to show each config action as old → new. */
export type MultisigNow = { threshold: number; timeLock: number; members: { key: string; permissions: number }[] };

/** Every argument of one config action. All are red flags: a config change can hand over the vault. */
export function configActionDetails(a: SquadsConfigAction, now?: MultisigNow): ProposalDetail[] {
  const w = (label: string, value: string): ProposalDetail => ({ label, value, warn: true });
  switch (a.kind) {
    case "AddMember": {
      const already = now?.members.some((m) => m.key === a.key);
      return [w("AddMember: key", `${a.key}${already ? " (already a member)" : ""}`), w("AddMember: permissions", squadsPermissions(a.permissions))];
    }
    case "RemoveMember": {
      const known = now ? now.members.some((m) => m.key === a.key) : true;
      return [w("RemoveMember: key", `${a.key}${known ? "" : " (not a member now)"}`)];
    }
    case "ChangeThreshold": {
      const from = now ? `${now.threshold} → ` : "";
      const one = a.threshold <= 1 ? " (one key alone controls the vault)" : "";
      return [w("ChangeThreshold: threshold", `${from}${a.threshold}${one}`)];
    }
    case "SetTimeLock": {
      const from = now ? `${fmtDuration(BigInt(now.timeLock))} → ` : "";
      const none = a.seconds === 0 ? " (no delay: approved proposals execute at once)" : "";
      return [w("SetTimeLock: time lock", `${from}${fmtDuration(BigInt(a.seconds))} (${a.seconds} s)${none}`)];
    }
    case "AddSpendingLimit":
      return [
        w("AddSpendingLimit: effect", "the listed members may move vault funds up to the amount with no vote"),
        w("AddSpendingLimit: vault index", String(a.vaultIndex)),
        w("AddSpendingLimit: mint", a.mint),
        w("AddSpendingLimit: amount (base units)", a.amount.toString()),
        w("AddSpendingLimit: period", SPENDING_PERIODS[a.period] ?? `unknown period ${a.period}`),
        w("AddSpendingLimit: members", a.members.join(", ") || "none"),
        w("AddSpendingLimit: destinations", a.destinations.join(", ") || "any destination"),
        w("AddSpendingLimit: create key", a.createKey),
      ];
    case "RemoveSpendingLimit":
      return [w("RemoveSpendingLimit: spending limit", a.spendingLimit)];
    case "SetRentCollector":
      return [w("SetRentCollector: rent collector", a.rentCollector ?? "none (rent stays in the accounts)")];
    case "Unknown":
      return [w("unknown config action", a.name)];
  }
}

/**
 * A proposal whose transaction is a Squads ConfigTransaction (not a vault
 * transaction): it changes the multisig itself. Every action is decoded with
 * its arguments and flagged (NEW-R3-2). `actions` null: the account could not
 * be decoded.
 */
export function squadsConfigChange(squadsProgram: string, actions: SquadsConfigAction[] | null, now?: MultisigNow): DecodedInstruction {
  const head: ProposalDetail = { label: "changes", value: "the multisig itself (members, threshold, time lock or spending limits)", warn: true };
  if (actions === null) return { program: "foreign", programId: squadsProgram, name: SQUADS_CONFIG_CHANGE, details: [head, { label: "actions", value: "could not be decoded", warn: true }] };
  if (actions.length === 0) return { program: "foreign", programId: squadsProgram, name: SQUADS_CONFIG_CHANGE, details: [head, { label: "actions", value: "none", warn: true }] };
  return { program: "foreign", programId: squadsProgram, name: SQUADS_CONFIG_CHANGE, details: [head, ...actions.flatMap((a) => configActionDetails(a, now))] };
}

export const EMPTY_VAULT_TRANSACTION = "empty vault transaction";
export const UNKNOWN_TRANSACTION_ACCOUNT = "unknown transaction account";

/**
 * A vault transaction with no instruction: executing it does nothing, and
 * this app never proposes one. Flagged: it may be a mis-decoded account.
 */
export function emptyVaultTransaction(squadsProgram: string): DecodedInstruction {
  return {
    program: "foreign",
    programId: squadsProgram,
    name: EMPTY_VAULT_TRANSACTION,
    details: [{ label: "instructions", value: "none: this app never proposes an empty vault transaction; check the proposal in the Squads app before voting", warn: true }],
  };
}

/** The proposal's transaction account is neither a Squads vault nor config transaction: nothing about it can be read. */
export function unknownTransactionAccount(owner: string, reason: string): DecodedInstruction {
  return {
    program: "foreign",
    programId: owner,
    name: UNKNOWN_TRANSACTION_ACCOUNT,
    details: [{ label: "account", value: `${reason}: what it would do cannot be shown; do not approve`, warn: true }],
  };
}

/** Program ids of the foreign instructions in a decoded proposal. */
export const foreignPrograms = (ixs: DecodedInstruction[]): string[] => ixs.filter((i) => i.program === "foreign").map((i) => i.programId);
