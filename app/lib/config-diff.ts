/**
 * What a `set_protocol_config` or `set_reserve_config` changes (ADR 0033:
 * the fee take and the protocol floors are protocol-wide, the rest per
 * reserve). Both are sparse (ADR 0026), but two live proposals can still
 * set the same field, and the later one wins; the server refuses an
 * overlapping proposal and approvers see the diff.
 */
import {
  getSetProtocolConfigInstructionDataDecoder,
  getSetReserveConfigInstructionDataDecoder,
  identifyMutavInstruction,
  MutavInstruction,
  type ProtocolConfig,
  type ProtocolParam,
  type ReserveConfig,
  type ReserveParam,
} from "@mutav-finance/mutav-protocol-solana";
import { bytesToHex } from "./serde";

export type ConfigChange = { field: string; from: string; to: string };

/** The two config accounts a config write is diffed against. */
export type ConfigSnapshot = { protocol: ProtocolConfig; config: ReserveConfig };

const snake = (k: string) => k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

function show(v: unknown): string {
  if (v instanceof Uint8Array) return bytesToHex(v);
  if (Array.isArray(v)) return `[${v.map(show).join(", ")}]`;
  return String(v);
}

/** Leaf fields of a decoded struct, `reserved` padding skipped. */
function leaves(o: Record<string, unknown>, prefix = ""): [string, unknown][] {
  const out: [string, unknown][] = [];
  for (const [k, v] of Object.entries(o)) {
    if (k === "reserved" || k === "discriminator") continue;
    const name = prefix ? `${prefix}.${snake(k)}` : snake(k);
    if (v && typeof v === "object" && !(v instanceof Uint8Array) && !Array.isArray(v)) out.push(...leaves(v as Record<string, unknown>, name));
    else out.push([name, v]);
  }
  return out;
}

/** `set_protocol_config` params, in program field names (`ProtocolConfig`). */
export const PROTOCOL_FIELD: Record<ProtocolParam["__kind"], string> = {
  FeeTakeBps: "fee_take_bps",
  MinCoverageRatioBps: "min_coverage_ratio_bps",
  MaxCoverAdjustBpsCeiling: "max_cover_adjust_bps_ceiling",
  ConfigDelaySecs: "config_delay_secs",
};

/** `set_reserve_config` params, in program field names (`ReserveConfig`). */
export const RESERVE_FIELD: Record<ReserveParam["__kind"], string> = {
  CoverageRatioBps: "coverage_ratio_bps",
  FeatureFlags: "feature_flags",
  MutavCapitalWallet: "mutav_capital_wallet",
  MaxTvl: "caps.max_tvl",
  MaxCoverPerGuarantee: "caps.max_cover_per_guarantee",
  MaxClaimPerCall: "caps.max_claim_per_call",
  MaxClaimPerPeriod: "caps.max_claim_per_period",
  MinRequest: "caps.min_request",
  MaxRequest: "caps.max_request",
  MaxNavMoveBps: "caps.max_nav_move_bps",
  StressBuffer: "caps.stress_buffer",
  MaxQueueWaitSecs: "caps.max_queue_wait_secs",
  MaxReinstateAge: "caps.max_reinstate_age",
  MaxCoverAdjustBps: "caps.max_cover_adjust_bps",
  MaxCoverAdjustUntil: "max_cover_adjust_until",
  ProductMask: "product_mask",
  RiskBandMin: "risk_band_min",
  RiskBandMax: "risk_band_max",
  CloseDelaySecs: "close_delay_secs",
  SettleGraceSecs: "settle_grace_secs",
  DisabledOps: "disabled_ops",
  MaxNewCoverPerPeriod: "caps.max_new_cover_per_period",
  MaxOpenProvisions: "caps.max_open_provisions",
};

/**
 * Every config field a diff can show, in program names: the reserve's leaves
 * (`caps.max_tvl`) and the protocol's three settable fields.
 */
export function configFieldValues(s: ConfigSnapshot): Record<string, string> {
  const out = Object.fromEntries(leaves(s.config as unknown as Record<string, unknown>).map(([k, v]) => [k, show(v)]));
  out.fee_take_bps = show(s.protocol.feeTakeBps);
  out.min_coverage_ratio_bps = show(s.protocol.minCoverageRatioBps);
  out.max_cover_adjust_bps_ceiling = show(s.protocol.maxCoverAdjustBpsCeiling);
  out.config_delay_secs = show(s.protocol.configDelaySecs);
  return out;
}

/** Is this MUTAV instruction data a config write (`set_protocol_config` or `set_reserve_config`)? */
export function isConfigWrite(data: Uint8Array): boolean {
  if (data.length < 8) return false;
  try {
    const k = identifyMutavInstruction(data);
    return k === MutavInstruction.SetProtocolConfig || k === MutavInstruction.SetReserveConfig;
  } catch {
    return false;
  }
}

/** The values a sparse config write writes, in program field names, without the on-chain values. */
export function setConfigValues(data: Uint8Array): { field: string; to: string }[] {
  if (identifyMutavInstruction(data) === MutavInstruction.SetProtocolConfig) {
    return getSetProtocolConfigInstructionDataDecoder().decode(data).params.map((p) => ({ field: PROTOCOL_FIELD[p.__kind], to: show(p.fields[0]) }));
  }
  return getSetReserveConfigInstructionDataDecoder().decode(data).params.map((p) => ({ field: RESERVE_FIELD[p.__kind], to: show(p.fields[0]) }));
}

/** The program field names a sparse config write writes, in order. */
export const setConfigFields = (data: Uint8Array): string[] => setConfigValues(data).map((x) => x.field);

/** Every field a sparse config write writes, against the snapshot, including those equal to the on-chain value (`same`). */
export function setConfigWrites(data: Uint8Array, s: ConfigSnapshot): (ConfigChange & { same: boolean })[] {
  const now = configFieldValues(s);
  return setConfigValues(data).map(({ field, to }) => ({ field, from: now[field] ?? "—", to, same: now[field] === to }));
}

/** The fields a sparse config write would change against the snapshot. A param equal to the on-chain value changes nothing and is left out. */
export function setConfigChanges(data: Uint8Array, s: ConfigSnapshot): ConfigChange[] {
  return setConfigWrites(data, s)
    .filter((c) => !c.same)
    .map(({ field, from, to }) => ({ field, from, to }));
}

/**
 * Risk settings a raise loosens (A-R3-3). `fee_take_bps`: a higher take moves
 * more of each guarantee fee out of the reserve to the treasury
 * (`contribute_fees`). `caps.max_request`: larger single requests.
 */
const LOOSER_WHEN_HIGHER = new Set(["fee_take_bps", "max_cover_adjust_bps_ceiling", "risk_band_max", "close_delay_secs", "settle_grace_secs", "caps.max_tvl", "caps.max_cover_per_guarantee", "caps.max_claim_per_call", "caps.max_claim_per_period", "caps.max_request", "caps.max_nav_move_bps", "caps.max_cover_adjust_bps", "max_cover_adjust_until"]);
/** Risk settings a cut loosens (A-R3-3). `caps.min_request`: smaller requests, more of them in the queue. */
const LOOSER_WHEN_LOWER = new Set(["coverage_ratio_bps", "min_coverage_ratio_bps", "caps.stress_buffer", "caps.min_request", "config_delay_secs"]);
/** Caps whose `0` means off (ADR 0038 d2, d5): turning one off or raising it loosens. */
const OFF_WHEN_ZERO = new Set(["caps.max_new_cover_per_period", "caps.max_open_provisions"]);
/**
 * Fields flagged on any change: a wallet, the feature switches, and the carved
 * fields whose `0` means off (a change from 0 turns on the exit fallback,
 * ADR 0025, reinstatement, ADR 0020, or cover adjustments, ADR 0032).
 */
const FLAG_ANY_CHANGE: Record<string, string> = {
  mutav_capital_wallet: "changes a wallet",
  feature_flags: "changes a feature switch",
  "caps.max_queue_wait_secs": "changes the exit fallback wait (0 = off)",
  "caps.max_reinstate_age": "changes the reinstatement window (0 = never)",
  "caps.max_cover_adjust_bps": "changes the cover adjustment cap, the posted index (0 = adjustments off)",
  product_mask: "changes which products this reserve accepts",
  disabled_ops: "changes which operations are switched off",
  risk_band_min: "changes the lowest risk band accepted",
};

const big = (v: string): bigint | null => {
  try {
    return BigInt(v);
  } catch {
    return null;
  }
};

/**
 * Why a `set_config` change is a red flag, or null (A-R3-3): it loosens a
 * risk setting (raises a limit or the fee take, lowers the coverage ratio,
 * the stress buffer or the minimum request), or it changes the capital
 * wallet, the feature flags or a carved fallback. `from` null: the
 * on-chain value is not known, so every risk field it writes is flagged.
 */
export function configChangeRisk(field: string, from: string | null, to: string, nowSecs = Math.floor(Date.now() / 1000)): string | null {
  // A-R3-12: a date already past stays past at execute (the clock only moves on), so it switches nothing on.
  if (pastAdjustDate(field, to, nowSecs)) return null;
  const any = FLAG_ANY_CHANGE[field];
  if (any) return from === to ? null : any;
  if (OFF_WHEN_ZERO.has(field)) {
    const f = from === null ? null : big(from);
    const t = big(to);
    if (f === null || t === null) return "risk cap: on-chain value not compared";
    if (f !== 0n && t === 0n) return "turns a risk cap off (0 = off)";
    if (f !== 0n && t > f) return "loosens a risk cap (raised)";
    return null;
  }
  const higher = LOOSER_WHEN_HIGHER.has(field);
  const lower = LOOSER_WHEN_LOWER.has(field);
  if (!higher && !lower) return null;
  const f = from === null ? null : big(from);
  const t = big(to);
  if (f === null || t === null) return "risk cap: on-chain value not compared";
  if (higher && t > f && field === "max_cover_adjust_until") return f === 0n ? "dates the cover adjustment cap: turns adjustments on (0 = off)" : "lengthens the cover adjustment cap's validity";
  if (higher && t > f) return field === "fee_take_bps" ? "raises MUTAV's take: more of each guarantee fee goes to the treasury, less to the reserve" : "loosens a risk cap (raised)";
  if (lower && t < f) return "loosens a risk cap (lowered)";
  return null;
}

const pastAdjustDate = (field: string, to: string, nowSecs: number) => {
  const t = field === "max_cover_adjust_until" ? big(to) : null;
  return t !== null && t !== 0n && t < BigInt(nowSecs);
};

/** The note shown instead of a risk when field 114 is written with a date already past (A-R3-12), or null. */
export const configChangeNote = (field: string, to: string, nowSecs = Math.floor(Date.now() / 1000)) =>
  pastAdjustDate(field, to, nowSecs) ? "date already past: keeps adjustments off" : null;

/** A proposal as /api/squads lists it. */
type ProposalLike = { index: bigint; status: string; instructions: string[]; stale?: boolean };

/**
 * Can this proposal still execute? Approved (or Executing) always can, even
 * below the multisig's stale index; Draft and Active can be voted on only
 * while not stale (Squads v4).
 */
export function isLiveProposal(p: Pick<ProposalLike, "status" | "stale">): boolean {
  if (p.status === "Approved" || p.status === "Executing") return true;
  return (p.status === "Draft" || p.status === "Active") && !p.stale;
}

/**
 * The first live proposal that already writes `set_config`, or null (A3: the
 * caller passes EVERY live proposal, not the last few). A second one is diffed
 * against the values before the first runs, so it could undo a field the
 * first changes.
 */
export function pendingSetConfig(proposals: readonly ProposalLike[]): bigint | null {
  const p = proposals.find((x) => isLiveProposal(x) && (x.instructions.includes("SetReserveConfig") || x.instructions.includes("SetProtocolConfig")));
  return p ? p.index : null;
}

// ── Stale-carry check (A3) ──────────────────────────────────────────────────
//
// A set_config proposal records, in its Squads memo, the on-chain value of
// each field it writes at the time it was proposed. At execute, a field whose
// on-chain value has moved since means another change landed in between:
// executing would silently overwrite it, so the app refuses.
//
// APP-SIDE ONLY: the Squads program does not know about it. A member who
// executes from the Squads UI (or any other client) bypasses the check, so
// approvers still read the diff before approving.

const MEMO_PREFIX = "mutav set_config|";
/** Keep the memo small: the create transaction must stay under 1,232 bytes. */
export const MAX_BASELINE_MEMO = 240;

/**
 * `mutav set_config|caps.max_tvl=100;fee_take_bps=2000`, or null when the
 * baseline would not fit (the caller refuses to build such a proposal: its
 * execute could never pass the stale-carry check).
 */
export function baselineMemo(fields: string[], snapshot: ConfigSnapshot): string | null {
  const now = configFieldValues(snapshot);
  const memo = MEMO_PREFIX + fields.map((f) => `${f}=${now[f] ?? ""}`).join(";");
  return memo.length <= MAX_BASELINE_MEMO ? memo : null;
}

/** The baseline must name exactly the fields the set_config writes; else it cannot vouch for the proposal. */
export function baselineCovers(baseline: Record<string, string>, fields: string[]): boolean {
  const keys = Object.keys(baseline);
  const want = new Set(fields);
  return fields.length > 0 && keys.length === want.size && keys.every((k) => want.has(k));
}

/** The baseline a memo records, or null when it records none. */
export function parseBaselineMemo(memo: string | null | undefined): Record<string, string> | null {
  if (!memo || !memo.startsWith(MEMO_PREFIX)) return null;
  const out: Record<string, string> = {};
  for (const pair of memo.slice(MEMO_PREFIX.length).split(";")) {
    const i = pair.indexOf("=");
    if (i > 0) out[pair.slice(0, i)] = pair.slice(i + 1);
  }
  return out;
}

/** Fields whose on-chain value moved since the baseline was recorded. */
export function staleCarry(baseline: Record<string, string>, snapshot: ConfigSnapshot): ConfigChange[] {
  const now = configFieldValues(snapshot);
  return Object.entries(baseline)
    .filter(([f, v]) => (now[f] ?? "") !== v)
    .map(([field, from]) => ({ field, from, to: now[field] ?? "—" }));
}

export const staleCarryText = (index: bigint, moved: ConfigChange[]) =>
  `proposal #${index} was built against older values: ${moved.map((m) => `${m.field} was ${m.from}, is ${m.to} now`).join("; ")}. Executing it would overwrite that change: reject or cancel #${index} and propose again`;

export const pendingSetConfigText = (index: bigint) =>
  `execute, reject or cancel proposal #${index} first: it also writes a config (set_protocol_config or set_reserve_config), and a second proposal built now is diffed against the values before #${index} runs, so it could undo a field #${index} changes`;
