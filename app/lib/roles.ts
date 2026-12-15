/**
 * Who does what. The three roles the pilot site separates, and which of them
 * the program accepts as signer for each instruction.
 *
 * Source of truth: the program's instruction accounts (`programs/mutav/src/
 * instructions/*`: the `Signer` and its `config.admin` / `is_operator` /
 * `is_pauser_or_admin` / `has_one = owner` constraints) and spec §2 "Roles and
 * keys". Only instructions in the pilot binary (`programs/mutav/src/lib.rs`)
 * are listed. The program checks signers; this map only labels the UI.
 */
import type { ProtocolConfig, ReserveConfig } from "@mutav-finance/mutav-protocol-solana";
import type { TxKind } from "./tx-kinds";

/**
 * - `admin`: the Reserve Admin, a Squads v4 multisig vault (`config.admin`).
 *   The pauser key (`config.pauser`) and the guardians sit on this side: the
 *   pauser may `pause`, `revoke_operator` and veto (`cancel_cover_adjustment`,
 *   `veto_approval`, the admin and destination hand-overs); only a guardian
 *   vetoes an operator hand-over (ADR 0040).
 * - `operator`: MUTAV's operator key (`config.operator`).
 * - `investor`: the capital provider, an allowlisted wallet that owns its
 *   requests. In the pilot it is MUTAV's capital wallet (`config.mutav_capital_wallet`).
 * - `anyone`: permissionless cranks.
 */
export type Role = "admin" | "operator" | "investor" | "anyone";

export const ROLES: readonly Role[] = ["admin", "operator", "investor", "anyone"];

export type RoleMeta = {
  label: string;
  /** Who holds it, in one line. */
  holder: string;
  /** What it is for, in one line. */
  duty: string;
  /** CSS custom property of the role colour (defined per front in globals.css). */
  color: string;
  /** The 6px-square badge mark (STYLE.md): filled in the role colour, or hollow for "Anyone". The label always shows, so a role never reads from colour alone. */
  marker: "solid" | "hollow";
};

export const ROLE_META: Record<Role, RoleMeta> = {
  admin: {
    label: "Reserve Admin",
    holder: "Squads v4 multisig, time-locked (plus a separate pauser key)",
    duty: "Sets config and caps, fulfils the capital queue, pauses and unpauses.",
    color: "var(--color-role-admin)",
    marker: "solid",
  },
  operator: {
    label: "Operator",
    holder: "MUTAV's operator key",
    duty: "Issues guarantees, books guarantee fees and issuer income, files, pays and settles claims.",
    color: "var(--color-role-operator)",
    marker: "solid",
  },
  investor: {
    label: "Investor",
    holder: "An allowlisted capital wallet",
    duty: "Requests deposits and redemptions, then claims its shares or assets.",
    color: "var(--color-role-investor)",
    marker: "solid",
  },
  anyone: {
    label: "Anyone",
    holder: "Any wallet",
    duty: "Runs the permissionless cranks.",
    color: "var(--color-text-3)",
    marker: "hollow",
  },
};

/** Every instruction in the pilot binary, by the role whose signature the program checks. */
export const INSTRUCTION_ROLE = {
  // Protocol admin (`protocol.admin == signer`, ADR 0033), spec §5.1 / §5.6.
  // `initialize_protocol` is signed by the upgrade authority.
  initialize_protocol: "admin",
  init_reserve: "admin",
  promote_reserve: "admin",
  set_protocol_config: "admin",
  set_reserve_config: "admin",
  // Products (ADR 0035): the admin creates and activates; the admin, the
  // pauser or a guardian retires (checked in the handler).
  create_product: "admin",
  activate_product: "admin",
  retire_product: "admin",
  // Role handover (ADR 0020, ADR 0033): the admin proposes, cancels and sets
  // guardians; the proposed key accepts (counted on the admin side).
  propose_operator: "admin",
  accept_operator: "admin",
  cancel_pending_operator: "admin",
  propose_role: "admin",
  accept_role: "admin",
  propose_admin: "admin",
  accept_admin: "admin",
  // The admin, or a veto by the pauser or a guardian (checked in the handler).
  cancel_pending: "admin",
  set_guardians: "admin",
  revoke_pauser: "admin",
  // Destinations (ADR 0034 §7): the admin proposes; anyone activates after
  // the delay; the admin, the pauser or a guardian vetoes.
  propose_destination: "admin",
  activate_pending_destination: "anyone",
  cancel_pending_destination: "admin",
  set_allowlist_root: "admin",
  clear_fulfil_halt: "admin",
  // Approves the exact amount of a claim above the per-call cap (ADR 0021).
  approve_claim: "admin",
  // The pauser or a guardian clears an approval (ADR 0039): the admin side.
  veto_approval: "admin",
  // ADR 0038: the reverse gear for a filing, one agency's exposure limit,
  // and a loosening config change under delay (anyone activates it; the
  // admin, the pauser or a guardian vetoes; anyone clears an expired one).
  withdraw_filing: "admin",
  set_agency_exposure_limit: "admin",
  propose_config_change: "admin",
  activate_config_change: "anyone",
  cancel_config_change: "admin",
  // ADR 0024: unsolicited money and backstops.
  classify_unsolicited: "admin",
  book_unsolicited: "admin",
  return_unsolicited: "admin",
  // ADR 0043: the external holdings slot, built inert. The protocol admin
  // adds it, tightens its bounds, posts a lower value and sends the
  // settlement asset to custody; the admin, the pauser or a guardian marks
  // it down (no time lock).
  add_external_slot: "admin",
  set_external_bounds: "admin",
  post_external_value: "admin",
  move_to_custody: "admin",
  mark_down_external: "admin",
  unpause: "admin",
  fulfil_deposits: "admin",
  fulfil_redeems: "admin",
  // Pauser, admin (or, for `pause`, a guardian): the admin side, no time lock.
  pause: "admin",
  revoke_operator: "admin",
  // Operator (`is_operator`), spec §5.2–5.4.
  open_agency_book: "operator",
  register_guarantee: "operator",
  adjust_cover: "operator",
  // Operator, pauser or a guardian (ADR 0032): the operator corrects with
  // it; the pauser and guardians (the admin side) veto with it (audit #3
  // A-R3-11; runbook: docs/security/incident-response.md#veto-a-cover-adjustment).
  cancel_cover_adjustment: ["operator", "admin"],
  record_liability_end: "operator",
  amend_refs: "operator",
  close_guarantee: "operator",
  contribute_fees: "operator",
  sweep_income: "operator",
  file_claim: "operator",
  pay_claim: "operator",
  settle_payout: "operator",
  record_late_settlement: "operator",
  // Owner of the request (allowlisted), spec §5.5.
  request_deposit: "investor",
  cancel_deposit: "investor",
  claim_shares: "investor",
  request_redeem: "investor",
  cancel_redeem: "investor",
  claim_assets: "investor",
  // Permissionless, spec §5.8.
  refresh: "anyone",
  advance_queue_head: "anyone",
  skim: "anyone",
  // Applies a pending cover adjustment after its delay (ADR 0032).
  finalize_cover_adjustment: "anyone",
  // Record reclaim (ADR 0036 §6), off by default: anyone, rent to the rent collector.
  close_claim_filing: "anyone",
  close_guarantee_account: "anyone",
  withdraw_excess_rent: "anyone",
  // ADR 0043: signed by the pinned custody account's own token authority,
  // which is none of the protocol's roles.
  return_from_custody: "anyone",
} as const satisfies Record<string, Role | readonly Role[]>;

export type Instruction = keyof typeof INSTRUCTION_ROLE;

/** Every role that may sign `ix`, the first being the one it is labelled with. */
export const rolesOf = (ix: Instruction): readonly Role[] => {
  const r: Role | readonly Role[] = INSTRUCTION_ROLE[ix];
  return typeof r === "string" ? [r] : r;
};

/** Instructions signed only by the pauser key or the admin (no time lock). */
export const PAUSER_OR_ADMIN: ReadonlySet<Instruction> = new Set(["pause", "revoke_operator"]);

/**
 * `set_roles` composes `propose_operator` / `propose_role` for each changed key (ADR 0020);
 * `activate_destination` / `cancel_destination` are `activate_pending_destination` /
 * `cancel_pending_destination` (ADR 0034);
 * `park_deposit` / `park_redeem` are the admin's `cancel_deposit` /
 * `cancel_redeem` (ADR 0030); `approve_claims` is a batch of `approve_claim`; `veto_config_change` is
 * `cancel_config_change` and `veto_admin` is `cancel_pending(3)`, each signed directly by the pauser or a guardian.
 */
export const roleOf = (ix: Instruction | TxKind): Role =>
  ix === "set_roles" || ix === "park_deposit" || ix === "park_redeem" || ix === "cancel_destination" || ix === "approve_claims" || ix === "veto_config_change" || ix === "veto_admin"
    ? "admin"
    : ix === "activate_destination"
      ? "anyone"
      : rolesOf(ix as Instruction)[0]!;

/** The instructions each role may sign, in the order above. */
export function instructionsBy(role: Role): Instruction[] {
  return (Object.keys(INSTRUCTION_ROLE) as Instruction[]).filter((ix) => rolesOf(ix).includes(role));
}

/** The roles a wallet holds in this config. The pauser key counts as the admin side. */
export function rolesOfWallet(address: string | null, c: Pick<ProtocolConfig, "admin" | "pauser"> & Pick<ReserveConfig, "operator" | "mutavCapitalWallet">): Role[] {
  if (!address) return [];
  const out: Role[] = [];
  if (address === c.admin || address === c.pauser) out.push("admin");
  if (address === c.operator) out.push("operator");
  if (address === c.mutavCapitalWallet) out.push("investor");
  return out;
}

/**
 * Who moves money in each kind of flow on /reserve: the role that signs the
 * instruction that moved it, and the role that started it, when different.
 */
export const FLOW_ROLES = {
  fee: { by: "operator" },
  /** Issuer income: Nora pays the income inbox; the operator sweeps each statement (ADR 0017). */
  income: { by: "operator" },
  claim: { by: "operator" },
  deposit: { by: "admin", requestedBy: "investor" },
  redemption: { by: "admin", requestedBy: "investor" },
} as const satisfies Record<string, { by: Role; requestedBy?: Role }>;

/** The role behind each address listed on /reserve and /admin; null for program-owned accounts. */
export type AccountRole = { role: Role | null; note: string };

export const ACCOUNT_ROLES = {
  admin: { role: "admin", note: "signs every admin instruction" },
  pauser: { role: "admin", note: "pause, revoke_operator and the cover adjustment veto (cancel_cover_adjustment) only" },
  operator: { role: "operator", note: "signs every operator instruction" },
  capital: { role: "investor", note: "allowlisted capital wallet" },
  /** Written only by admin instructions (spec §3.1). */
  config: { role: "admin", note: "written only by admin instructions" },
  /** Set by the admin; receives the take of the operator's contribute_fees (and of sweep_income, 0 in the pilot). */
  treasury: { role: "operator", note: "receives the fee take of contribute_fees" },
  /** The vault authority's associated token account for BRS: Nora pays issuer income here; only sweep_income moves it (ADR 0017). */
  incomeInbox: { role: null, note: "program-owned; Nora pays issuer income here, outside NAV until swept" },
  /** Set by the admin; receives the operator's pay_claim. */
  payments: { role: "operator", note: "receives pay_claim" },
  program: { role: null, note: "program-owned" },
} as const satisfies Record<string, AccountRole>;
