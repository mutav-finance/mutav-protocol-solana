/**
 * /admin section map and the program bounds the general and per-flow
 * `set_config` controls check before composing (the program checks them last).
 */
import { isAddress } from "@solana/kit";
import { MIN_COVERAGE_RATIO_BPS } from "@mutav-finance/mutav-protocol-solana";

/** Program maximum for `fee_take_bps` (`MAX_FEE_TAKE_BPS`, 30%); a test checks it against constants.rs. */
export const MAX_FEE_TAKE_BPS = 3_000;

/** The /admin sections, in page order. `#reserve-assets` is kept as an alias of `#allocation`. */
export const ADMIN_SECTIONS = [
  { id: "general", label: "General controls" },
  { id: "money", label: "Money in & out" },
  { id: "allocation", label: "Allocation" },
] as const;
export const ALLOCATION_ALIAS = "reserve-assets";

/**
 * Where each `set_protocol_config` / `set_reserve_config` field is edited on
 * /admin: every parameter lives with what it governs, in exactly one card.
 */
export const CONFIG_FIELD_HOME = {
  coverageRatioBps: "general-coverage",
  minCoverageRatioBps: "general-coverage",
  maxCoverAdjustBpsCeiling: "general-coverage",
  maxTvl: "general-coverage",
  maxCoverPerGuarantee: "general-coverage",
  minRequest: "money-deposits",
  maxRequest: "money-deposits",
  feeTakeBps: "money-fees",
  maxClaimPerCall: "money-claims",
  maxClaimPerPeriod: "money-claims",
  maxNavMoveBps: "general-emergency",
} as const;

/**
 * Config fields the pilot app deliberately does not edit, and why. With
 * CONFIG_FIELD_HOME this covers every field the two config writes take; a test derives
 * that list from the program, so a field cannot drop out of /admin unnoticed.
 */
export const CONFIG_FIELD_NOT_EDITED: Record<string, string> = {
  featureFlags: "SUPPORTED_FEATURES = 0 in the pilot binary: no feature can be switched on",
  mutavCapitalWallet: "the allowlisted capital wallet; fixed for the pilot",
  stressBuffer: "locked by ADR 0028 (R$19k, DEVNET_LOCKED): the floor inside coverage required, max(c × cover, provisions + min(buffer, unprovisioned)) (ADR 0022)",
  maxQueueWaitSecs: "the exit fallback is off (0) until it is built (ADR 0025)",
  maxReinstateAge: "edited with reinstate_guarantee, a later upgrade (ADR 0020)",
  maxCoverAdjustBps: "the cover adjustment cap stays off (0) in the pilot until counsel confirms the guarantee contract's readjustment clause (ADR 0032)",
  maxCoverAdjustUntil: "the cap's date, posted with the cap (ADR 0032); 0 keeps adjustments off",
  productMask: "the pilot reserve accepts product 1 only; a new product id comes with the deploy scripts",
  riskBandMin: "risk bands are event-only in the pilot (0–255 accepted)",
  riskBandMax: "risk bands are event-only in the pilot (0–255 accepted)",
  closeDelaySecs: "record reclaim stays off (0) until the reclaim replay test lands (ADR 0036 §6)",
  settleGraceSecs: "the late-settlement grace is set at init_reserve; not tuned from the app",
  disabledOps: "operation switches are an incident tool for the deploy scripts, not the pilot console",
  maxNewCoverPerPeriod: "the new-cover budget (ADR 0038 d2) is R$1.35M per 31 days, set at init_reserve; changed with the deploy scripts (lower at once, raise after the config delay)",
  maxOpenProvisions: "the open-provisions cap (ADR 0038 d5) stays off (0) until its value is decided; set with the deploy scripts",
  configDelaySecs: "the delay of a loosening config change (ADR 0038 d7, 48 h); changed only with the deploy scripts",
};

// ── General controls ────────────────────────────────────────────────────────

/** The bound `validate_roles` enforces: set, distinct from the admin and from each other. */
export function rolesError(req: { operator: string; pauser: string }, admin: string): string | null {
  if (!isAddress(req.operator) || !isAddress(req.pauser)) return "operator and pauser must be addresses";
  if (req.operator === "11111111111111111111111111111111" || req.pauser === "11111111111111111111111111111111") return "operator and pauser must be set";
  if (req.operator === admin || req.pauser === admin || req.operator === req.pauser) return "operator, pauser and admin must be three distinct keys";
  return null;
}

/** The bounds `validate_params` puts on the general `set_config` fields. */
export function generalConfigError(req: { coverageRatioBps?: number; feeTakeBps?: number; maxNavMoveBps?: number }): string | null {
  const n = req.maxNavMoveBps;
  if (n !== undefined && (!Number.isInteger(n) || n < 0 || n > 10_000)) return "max_nav_move_bps must be 0–10000";
  const c = req.coverageRatioBps;
  if (c !== undefined && (!Number.isInteger(c) || c < MIN_COVERAGE_RATIO_BPS || c > 10_000)) return `coverage_ratio_bps must be ${MIN_COVERAGE_RATIO_BPS}–10000 (0.10 ≤ c ≤ 1.0, ADRs 0016, 0022)`;
  const f = req.feeTakeBps;
  if (f !== undefined && (!Number.isInteger(f) || f < 0 || f > MAX_FEE_TAKE_BPS)) return `fee_take_bps must be 0–${MAX_FEE_TAKE_BPS}`;
  return null;
}

/** Bounds on the caps after the change is merged over the on-chain values (`validate_params`). */
export function capsError(caps: { minRequest: bigint; maxRequest: bigint }): string | null {
  if (caps.minRequest > caps.maxRequest) return "min_request must be ≤ max_request";
  return null;
}
