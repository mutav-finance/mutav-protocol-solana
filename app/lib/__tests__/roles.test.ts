import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { ACCOUNT_ROLES, FLOW_ROLES, INSTRUCTION_ROLE, instructionsBy, roleOf, rolesOf, rolesOfWallet } from "../roles";
import { ADMIN_KINDS, SIGNER_GROUP, expectedSigner, type SignerGroup, type TxKind } from "../tx-kinds";

const PROGRAM = join(__dirname, "../../../programs/mutav/src");

/** `pub fn <name>(` entries of the program module in lib.rs: the pilot binary's instructions. */
const programInstructions = () =>
  [...readFileSync(join(PROGRAM, "lib.rs"), "utf8").matchAll(/pub fn (\w+)\s*\(\s*ctx: Context</g)].map((m) => m[1]!).sort();

/** The signer constraint in an instruction's accounts struct, as the program states it. */
/** Where each instruction's accounts struct lives, when the file or struct is shared. */
const SOURCE: Record<string, { file: string; struct: string }> = {
  initialize_protocol: { file: "init", struct: "InitializeProtocol" },
  init_reserve: { file: "init", struct: "InitReserve" },
  promote_reserve: { file: "init", struct: "PromoteReserve" },
  create_product: { file: "products", struct: "CreateProduct" },
  activate_product: { file: "products", struct: "SetProductStatus" },
  retire_product: { file: "products", struct: "SetProductStatus" },
  set_protocol_config: { file: "set_config", struct: "SetProtocolConfig" },
  set_reserve_config: { file: "set_config", struct: "SetReserveConfig" },
  propose_operator: { file: "roles", struct: "ProposeOperator" },
  cancel_pending_operator: { file: "roles", struct: "OperatorRoleUpdate" },
  accept_operator: { file: "roles", struct: "AcceptOperator" },
  propose_destination: { file: "destinations", struct: "ProposeDestination" },
  activate_pending_destination: { file: "destinations", struct: "ActivatePendingDestination" },
  cancel_pending_destination: { file: "destinations", struct: "CancelPendingDestination" },
  close_claim_filing: { file: "reclaim", struct: "CloseClaimFiling" },
  close_guarantee_account: { file: "reclaim", struct: "CloseGuaranteeAccount" },
  withdraw_excess_rent: { file: "reclaim", struct: "WithdrawExcessRent" },
  pause: { file: "pause", struct: "Pause" },
  unpause: { file: "pause", struct: "Unpause" },
  propose_role: { file: "roles", struct: "AdminRoleUpdate" },
  propose_admin: { file: "roles", struct: "AdminRoleUpdate" },
  cancel_pending: { file: "roles", struct: "CancelPending" },
  set_guardians: { file: "roles", struct: "AdminRoleUpdate" },
  accept_role: { file: "roles", struct: "AcceptRole" },
  accept_admin: { file: "roles", struct: "AcceptAdmin" },
  revoke_operator: { file: "revoke_operator", struct: "RevokeOperator" },
  revoke_pauser: { file: "revoke_operator", struct: "RevokePauser" },
  adjust_cover: { file: "adjust_cover", struct: "AdjustCover" },
  finalize_cover_adjustment: { file: "adjust_cover", struct: "FinalizeCoverAdjustment" },
  cancel_cover_adjustment: { file: "adjust_cover", struct: "CancelCoverAdjustment" },
  set_agency_exposure_limit: { file: "config_change", struct: "SetAgencyExposureLimit" },
  propose_config_change: { file: "config_change", struct: "ProposeConfigChange" },
  activate_config_change: { file: "config_change", struct: "ActivateConfigChange" },
  cancel_config_change: { file: "config_change", struct: "CancelConfigChange" },
  classify_unsolicited: { file: "unsolicited", struct: "ClassifyUnsolicited" },
  book_unsolicited: { file: "unsolicited", struct: "BookUnsolicited" },
  return_unsolicited: { file: "unsolicited", struct: "ReturnUnsolicited" },
  add_external_slot: { file: "external", struct: "AddExternalSlot" },
  set_external_bounds: { file: "external", struct: "ManageExternal" },
  post_external_value: { file: "external", struct: "ManageExternal" },
  mark_down_external: { file: "external_value", struct: "MarkDownExternal" },
  move_to_custody: { file: "custody", struct: "MoveToCustody" },
  return_from_custody: { file: "custody", struct: "ReturnFromCustody" },
};

/**
 * Instructions whose signer is checked in the handler, not the accounts
 * struct: the admin, or a veto by the pauser or a guardian (`can_veto`), or by
 * a guardian alone (`cancel_pending_operator`, ADR 0040).
 */
const HANDLER_CHECKED: Record<string, "admin-or-veto"> = {
  cancel_pending: "admin-or-veto",
  cancel_pending_destination: "admin-or-veto",
  activate_product: "admin-or-veto",
  retire_product: "admin-or-veto",
  cancel_config_change: "admin-or-veto",
  cancel_pending_operator: "admin-or-veto", // a guardian only, ADR 0040
};

function signerCheck(ix: string): "admin" | "admin-or-veto" | "operator" | "operator-or-veto" | "pauser-or-admin" | "veto" | "owner" | "upgrade-authority" | "proposed" | "none" {
  if (HANDLER_CHECKED[ix]) return HANDLER_CHECKED[ix];
  const { file, struct } = SOURCE[ix] ?? { file: ix, struct: null };
  const dir = ["admin", "operator", "capital", "public"].find((d) => readdirSync(join(PROGRAM, "instructions", d)).includes(`${file}.rs`));
  const whole = readFileSync(join(PROGRAM, "instructions", dir!, `${file}.rs`), "utf8");
  let src = whole;
  if (struct) {
    const at = whole.indexOf(`pub struct ${struct}<`);
    const end = whole.indexOf("\n}\n", at);
    src = whole.slice(at, end);
  }
  if (/is_pauser_or_admin|can_pause/.test(src)) return "pauser-or-admin";
  // Operator, pauser or a guardian (ADR 0032; audit #3 A-R3-11).
  if (/can_veto/.test(src) && /is_operator\(/.test(src)) return "operator-or-veto";
  if (/is_operator\(/.test(src)) return "operator";
  // The pauser or a guardian alone (`veto_approval`, ADR 0039).
  if (/can_veto/.test(src)) return "veto";
  if (/upgrade_authority/.test(src)) return "upgrade-authority";
  if (/pub new_key: Signer|pub new_admin: Signer|pub new_operator: Signer/.test(src)) return "proposed";
  // `cancel_deposit` / `cancel_redeem`: the request's owner, or the admin (ADR 0023).
  if (/pub owner: Signer|signer\.key\(\) == (deposit|redeem)_request\.owner/.test(src)) return "owner";
  if (/protocol\.admin == admin\.key\(\)|admin\.key\(\) == protocol\.admin/.test(src)) return "admin";
  return "none";
}

describe("role map", () => {
  it("covers exactly the instructions in the pilot binary", () => {
    expect(Object.keys(INSTRUCTION_ROLE).sort()).toEqual(programInstructions());
  });

  it("matches each instruction's signer check in the program", () => {
    const expected = { admin: "admin", "admin-or-veto": "admin", "upgrade-authority": "admin", "pauser-or-admin": "admin", veto: "admin", operator: "operator", "operator-or-veto": ["operator", "admin"], owner: "investor", proposed: "admin", none: "anyone" } as const;
    for (const ix of programInstructions()) {
      expect([ix, INSTRUCTION_ROLE[ix as keyof typeof INSTRUCTION_ROLE]]).toEqual([ix, expected[signerCheck(ix)]]);
    }
  });

  it("agrees with the signer the UI warns about for every composable kind", () => {
    const kinds: TxKind[] = ["register_guarantee", "contribute_fees", "sweep_income", "file_claim", "pay_claim", "settle_payout", "close_guarantee", "fulfil_deposits", "fulfil_redeems", "set_protocol_config", "set_reserve_config", "set_allowlist_root", "set_roles", "propose_destination", "propose_admin", "accept_admin", "create_product", "activate_product", "retire_product", "record_liability_end", "amend_refs", "revoke_operator", "unpause", "clear_fulfil_halt", "pause", "request_deposit", "cancel_deposit", "claim_shares", "request_redeem", "cancel_redeem", "claim_assets", "refresh", "accept_role", "cancel_pending", "approve_claim", "approve_claims", "park_deposit", "park_redeem", "advance_queue_head", "cancel_cover_adjustment"];
    // The proposed key counts on the admin side (ADR 0020).
    const map = { operator: "operator", admin: "admin", "pauser-or-admin": "admin", "operator, pauser or guardian": "operator", "admin, pauser or guardian": "admin", investor: "investor", anyone: "anyone", "proposed key": "admin" } as const;
    for (const k of kinds) expect([k, roleOf(k)]).toEqual([k, map[expectedSigner(k)]]);
  });

  it("lists the cover adjustment veto for the operator and for the pauser and guardians (admin side)", () => {
    expect(rolesOf("cancel_cover_adjustment")).toEqual(["operator", "admin"]);
    expect(instructionsBy("admin")).toContain("cancel_cover_adjustment");
    expect(roleOf("cancel_cover_adjustment")).toBe("operator");
    expect(ACCOUNT_ROLES.pauser.note).toContain("cancel_cover_adjustment");
  });

  it("lists each role's instructions", () => {
    expect(instructionsBy("operator")).toEqual(["open_agency_book", "register_guarantee", "adjust_cover", "cancel_cover_adjustment", "record_liability_end", "amend_refs", "close_guarantee", "contribute_fees", "sweep_income", "file_claim", "pay_claim", "settle_payout", "record_late_settlement"]);
    expect(instructionsBy("investor")).toEqual(["request_deposit", "cancel_deposit", "claim_shares", "request_redeem", "cancel_redeem", "claim_assets"]);
    expect(instructionsBy("anyone")).toEqual(["activate_pending_destination", "activate_config_change", "refresh", "advance_queue_head", "skim", "finalize_cover_adjustment", "close_claim_filing", "close_guarantee_account", "withdraw_excess_rent", "return_from_custody"]);
  });

  it("maps a wallet to its configured roles; the pauser counts as the admin side", () => {
    const c = { admin: "A", operator: "O", pauser: "P", mutavCapitalWallet: "C" } as never;
    expect(rolesOfWallet("A", c)).toEqual(["admin"]);
    expect(rolesOfWallet("P", c)).toEqual(["admin"]);
    expect(rolesOfWallet("O", c)).toEqual(["operator"]);
    expect(rolesOfWallet("C", c)).toEqual(["investor"]);
    expect(rolesOfWallet("X", c)).toEqual([]);
    expect(rolesOfWallet(null, c)).toEqual([]);
  });

  it("attributes money flows and accounts", () => {
    expect(FLOW_ROLES.fee.by).toBe("operator");
    expect(FLOW_ROLES.income.by).toBe("operator");
    expect(ACCOUNT_ROLES.incomeInbox.role).toBeNull();
    expect(FLOW_ROLES.deposit).toEqual({ by: "admin", requestedBy: "investor" });
    expect(ACCOUNT_ROLES.config.role).toBe("admin");
    expect(ACCOUNT_ROLES.capital.role).toBe("investor");
    expect(ACCOUNT_ROLES.program.role).toBeNull();
  });

  // Julia 2026-12-10: only admin-multisig kinds are export-only; the connected wallet signs the rest.
  describe("signer groups (/admin wallet path)", () => {
    /** The program instruction(s) each app kind composes, where the name differs. */
    const IX: Partial<Record<TxKind, string[]>> = {
      set_roles: ["propose_operator", "propose_role"],
      cancel_pending: ["cancel_pending", "cancel_pending_operator"],
      approve_claims: ["approve_claim"],
      park_deposit: ["cancel_deposit"],
      park_redeem: ["cancel_redeem"],
      activate_destination: ["activate_pending_destination"],
      cancel_destination: ["cancel_pending_destination"],
      veto_config_change: ["cancel_config_change"],
      veto_admin: ["cancel_pending"],
      accept_role: ["accept_operator", "accept_role"],
    };
    /** The program checks each group may meet: admin kinds admit the admin; role kinds a non-admin key; anyone kinds no signer. */
    const ALLOWED: Record<SignerGroup, string[]> = {
      admin: ["admin", "admin-or-veto", "owner"],
      role: ["pauser-or-admin", "admin-or-veto", "operator-or-veto", "proposed"],
      anyone: ["none"],
      operator: ["operator", "operator-or-veto"],
      investor: ["owner"],
    };
    it.each(Object.entries(SIGNER_GROUP))("%s (%s) matches the program's signer check", (kind, group) => {
      for (const ix of IX[kind as TxKind] ?? [kind]) {
        expect(programInstructions()).toContain(ix);
        expect(ALLOWED[group]).toContain(signerCheck(ix));
      }
    });
    it("admin-multisig kinds are exactly the Squads-exported set", () => {
      expect([...ADMIN_KINDS].sort()).toEqual(Object.keys(SIGNER_GROUP).filter((k) => SIGNER_GROUP[k as TxKind] === "admin").sort());
    });
    it("pins the /admin wallet kinds", () => {
      const by = (g: SignerGroup) => Object.keys(SIGNER_GROUP).filter((k) => SIGNER_GROUP[k as TxKind] === g).sort();
      expect(by("role")).toEqual(["accept_admin", "accept_role", "cancel_cover_adjustment", "cancel_destination", "pause", "revoke_operator", "veto_admin", "veto_config_change"]);
      expect(by("anyone")).toEqual(["activate_config_change", "activate_destination", "advance_queue_head", "refresh", "skim"]);
    });
  });
});
