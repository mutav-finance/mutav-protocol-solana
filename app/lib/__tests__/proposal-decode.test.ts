import { describe, expect, it } from "vitest";
import { configChangeRisk } from "../config-diff";
import { address, createNoopSigner, getAddressEncoder, type Address, type Instruction } from "@solana/kit";
import {
  buildAllowlist,
  getAdvanceQueueHeadInstruction,
  getBookUnsolicitedInstruction,
  getReturnUnsolicitedInstruction,
  UnsolicitedSource,
  getApproveClaimInstruction,
  getCancelDepositInstruction,
  getCancelRedeemInstruction,
  getCancelPendingInstruction,
  getCancelConfigChangeInstruction,
  getClearFulfilHaltInstruction,
  getFulfilDepositsInstruction,
  getFulfilRedeemsInstruction,
  getActivateProductInstruction,
  getCancelPendingDestinationInstruction,
  getCancelPendingOperatorInstruction,
  getCreateProductInstruction,
  getProposeAdminInstruction,
  getProposeConfigChangeInstruction,
  getProposeDestinationInstruction,
  getProposeOperatorInstruction,
  getProposeRoleInstruction,
  getRefreshInstruction,
  getRevokePauserInstruction,
  getSetAllowlistRootInstruction,
  getSetGuardiansInstruction,
  getSetProtocolConfigInstruction,
  getSetReserveConfigInstruction as getSetConfigInstruction,
  getUnpauseInstruction,
  MUTAV_PROGRAM_ADDRESS,
  NAV_SCALE,
  PAY_CLAIM_DISCRIMINATOR,
  type ReserveConfig,
} from "@mutav-finance/mutav-protocol-solana";
import { COMPUTE_BUDGET_PROGRAM, contextForProposal, decodeInstruction, squadsConfigChange, squadsPermissions, SQUADS_CONFIG_CHANGE, type SquadsConfigAction, foreignPrograms, newMoneyAccount, tokenAccountFacts, type DecodeContext, type RawInstruction, type TokenAccountFacts } from "../proposal-decode";
import { bytesToHex } from "../serde";
import { config as baseConfig, protocol } from "./fixtures";

const a = (s: string) => address(s);
const PROGRAM = MUTAV_PROGRAM_ADDRESS as Address;
const CONFIG = a("HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo");
const OTHER_CONFIG = a("9b4N73CtqN6PWE9tvocRvGjJnSfiy94oev4wbR31xMeU");
const PROTOCOL = a("Config1111111111111111111111111111111111111");
const VAULT = a("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");
const MINT = a("BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4");
const TOKEN = a("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const OPERATOR = a("4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T");
const OWNER = a("7EYnhQoR9YM3N7UoaKRoA44Uy8JeaZV3qyouov87awMs");
const NEW_KEY = a("Vote111111111111111111111111111111111111111");
const TREASURY = a("SysvarRent111111111111111111111111111111111");
const PAYMENTS = a("SysvarC1ock11111111111111111111111111111111");
const NEW_ACCOUNT = a("Stake11111111111111111111111111111111111111");
const ANY = a("11111111111111111111111111111111");
const SQUADS = "SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf";

const config = { ...baseConfig(), reserveMint: MINT, reserveTokenProgram: TOKEN, operator: OPERATOR, treasuryAccount: TREASURY, paymentsAccount: PAYMENTS } as unknown as ReserveConfig;
/** The two configs a diff reads (ADR 0033). */
const snap = { protocol: protocol(), config };
const admin = createNoopSigner(VAULT);
const common = { protocol: PROTOCOL, reserveConfig: CONFIG, state: ANY, eventAuthority: ANY, program: PROGRAM };
const o = { programAddress: PROGRAM };
const raw = (ix: Instruction): RawInstruction => ({ programId: ix.programAddress, accounts: (ix.accounts ?? []).map((m) => m.address), data: new Uint8Array(ix.data ?? []) });
const ctx = (over: Partial<DecodeContext> = {}): DecodeContext => ({ programId: PROGRAM, configAddress: CONFIG, protocolAddress: PROTOCOL, config: snap, ...over });
const detail = (d: ReturnType<typeof decodeInstruction>, label: string) => d.details.find((x) => x.label === label);
const warns = (d: ReturnType<typeof decodeInstruction>) => d.details.filter((x) => x.warn).map((x) => x.label);

const NAV = NAV_SCALE;
const bounds = { min: NAV - NAV / 100n, max: NAV + NAV / 100n };

function splAccount(f: { mint: Address; owner: Address; delegate?: Address; closeAuthority?: Address; frozen?: boolean }): Uint8Array {
  const d = new Uint8Array(165);
  const e = getAddressEncoder();
  const dv = new DataView(d.buffer);
  d.set(e.encode(f.mint), 0);
  d.set(e.encode(f.owner), 32);
  if (f.delegate) {
    dv.setUint32(72, 1, true);
    d.set(e.encode(f.delegate), 76);
  }
  d[108] = f.frozen ? 2 : 1;
  if (f.closeAuthority) {
    dv.setUint32(129, 1, true);
    d.set(e.encode(f.closeAuthority), 133);
  }
  return d;
}

describe("A3 proposal decoding: roles", () => {
  it("propose_role shows the role and flags the new key (A-R3-3)", () => {
    const d = decodeInstruction(raw(getProposeRoleInstruction({ ...common, admin, role: 2, key: NEW_KEY }, o)), ctx());
    expect(d).toMatchObject({ program: "mutav", name: "ProposeRole" });
    expect(detail(d, "role")?.value).toBe("pauser");
    expect(detail(d, "new key")).toEqual({ label: "new key", value: NEW_KEY, warn: true });
    expect(warns(d)).toEqual(["new key"]);
  });
  it("cancel_pending shows the role", () => {
    const d = decodeInstruction(raw(getCancelPendingInstruction({ ...common, authority: admin, role: 2 }, o)), ctx());
    expect(detail(d, "role")?.value).toBe("pauser");
  });
  it("propose_admin shows the new admin key as a red flag", () => {
    const d = decodeInstruction(raw(getProposeAdminInstruction({ ...common, admin, key: NEW_KEY }, o)), ctx());
    expect(detail(d, "role")?.value).toBe("admin");
    expect(detail(d, "new key")).toEqual({ label: "new key", value: NEW_KEY, warn: true });
  });
  it("set_guardians shows each slot from → to, flagged (A-R3-3)", () => {
    const d = decodeInstruction(raw(getSetGuardiansInstruction({ ...common, admin, guardians: [NEW_KEY, OWNER, ANY] }, o)), ctx());
    expect(detail(d, "guardian slot 0")).toEqual({ label: "guardian slot 0", value: `empty → ${NEW_KEY}`, warn: true });
    expect(detail(d, "guardian slot 1")!.value).toBe(`empty → ${OWNER}`);
    expect(detail(d, "guardian slot 2")!.value).toBe("empty → empty");
  });
  it("set_guardians replacing a set guardian is shown as refused (audit #5 NEW-P2-1)", () => {
    const c = ctx({ config: { ...snap, protocol: protocol({ guardians: [OWNER, ANY, ANY] }) } });
    const d = decodeInstruction(raw(getSetGuardiansInstruction({ ...common, admin, guardians: [NEW_KEY, ANY, ANY] }, o)), c);
    expect(detail(d, "guardian slot 0")!.value).toMatch(new RegExp(`^${OWNER} → ${NEW_KEY}: removes or replaces a vetoer, the program refuses it`));
  });
  it("propose_operator is the reserve's: the new key flagged", () => {
    const d = decodeInstruction(raw(getProposeOperatorInstruction({ ...common, admin, payer: admin, operatorKey: ANY, key: NEW_KEY }, o)), ctx());
    expect(d.name).toBe("ProposeOperator");
    expect(warns(d)).toEqual(["new key"]);
  });
  it("flags an instruction aimed at another reserve or another protocol config", () => {
    const d = decodeInstruction(raw(getCancelPendingOperatorInstruction({ ...common, reserveConfig: OTHER_CONFIG, admin }, o)), ctx());
    expect(warns(d)).toContain("reserve");
    const p = decodeInstruction(raw(getCancelPendingInstruction({ ...common, protocol: OTHER_CONFIG, authority: admin, role: 2 }, o)), ctx());
    expect(warns(p)).toContain("protocol");
    expect(warns(decodeInstruction(raw(getCancelPendingInstruction({ ...common, authority: admin, role: 2 }, o)), ctx()))).toEqual([]);
  });
});

describe("A3 proposal decoding: destinations (propose_destination, ADR 0034)", () => {
  const payments = raw(getProposeDestinationInstruction({ ...common, admin, newAccount: NEW_ACCOUNT, otherAccount: TREASURY, kind: 1 }, o));
  const treasury = raw(getProposeDestinationInstruction({ ...common, admin, newAccount: NEW_ACCOUNT, otherAccount: PAYMENTS, kind: 2 }, o));
  const facts = (f: Parameters<typeof splAccount>[0], programOwner: string = TOKEN): Record<string, TokenAccountFacts> => ({
    [NEW_ACCOUNT]: tokenAccountFacts({ owner: programOwner, data: splAccount(f) }),
  });

  it("names the account to read for both instructions", () => {
    expect(newMoneyAccount(payments, PROGRAM)).toBe(NEW_ACCOUNT);
    expect(newMoneyAccount(treasury, PROGRAM)).toBe(NEW_ACCOUNT);
    expect(newMoneyAccount(raw(getCancelPendingInstruction({ ...common, authority: admin, role: 2 }, o)), PROGRAM)).toBeNull();
    // The rent collector is not a token account.
    expect(newMoneyAccount(raw(getProposeDestinationInstruction({ ...common, admin, newAccount: NEW_ACCOUNT, otherAccount: PROGRAM, kind: 3 }, o)), PROGRAM)).toBeNull();
  });
  it("shows the SPL owner, mint and delegate of a clean account; only the account change itself is flagged (A-R3-3)", () => {
    const d = decodeInstruction(payments, ctx({ tokenAccounts: facts({ mint: MINT, owner: OWNER }), paymentsOwner: OWNER }));
    expect(d.name).toBe("ProposeDestination");
    expect(detail(d, "new payments account")?.value).toBe(NEW_ACCOUNT);
    expect(detail(d, "SPL owner")?.value).toBe(OWNER);
    expect(detail(d, "mint")?.value).toBe(MINT);
    expect(detail(d, "delegate")?.value).toBe("none");
    expect(warns(d)).toEqual(["new payments account"]);
  });
  it("flags a delegate, a close authority, a foreign mint, an operator owner and a freeze", () => {
    const d = decodeInstruction(treasury, ctx({ tokenAccounts: facts({ mint: ANY, owner: OPERATOR, delegate: NEW_KEY, closeAuthority: NEW_KEY, frozen: true }) }));
    expect(d.name).toBe("ProposeDestination");
    expect(warns(d)).toEqual(expect.arrayContaining(["SPL owner", "mint", "delegate", "close authority", "state"]));
  });
  it("flags an owner other than PAYMENTS_OWNER, a missing account and the wrong token program", () => {
    expect(warns(decodeInstruction(payments, ctx({ tokenAccounts: facts({ mint: MINT, owner: NEW_KEY }), paymentsOwner: OWNER })))).toContain("expected owner");
    expect(warns(decodeInstruction(payments, ctx({ tokenAccounts: { [NEW_ACCOUNT]: tokenAccountFacts(null) } })))).toContain("account");
    expect(warns(decodeInstruction(payments, ctx({ tokenAccounts: facts({ mint: MINT, owner: OWNER }, ANY) })))).toContain("token program");
  });
  it("flags payments set to the treasury account", () => {
    const same = raw(getProposeDestinationInstruction({ ...common, admin, newAccount: TREASURY, otherAccount: TREASURY, kind: 1 }, o));
    expect(warns(decodeInstruction(same, ctx()))).toContain("same account");
  });
  it("the rent collector, the veto and the permissionless activation", () => {
    const rent = decodeInstruction(raw(getProposeDestinationInstruction({ ...common, admin, newAccount: NEW_ACCOUNT, otherAccount: PROGRAM, kind: 3 }, o)), ctx());
    expect(detail(rent, "new rent collector")).toEqual({ label: "new rent collector", value: NEW_ACCOUNT, warn: true });
    const veto = decodeInstruction(raw(getCancelPendingDestinationInstruction({ ...common, authority: admin, kind: 2 }, o)), ctx());
    expect(detail(veto, "vetoes")?.value).toBe("the pending treasury change");
  });
});

describe("A3 proposal decoding: allowlist root", () => {
  it("compares the root with the server's ALLOWLIST root", async () => {
    const tree = await buildAllowlist([OWNER]);
    const ix = raw(getSetAllowlistRootInstruction({ ...common, admin, root: tree.root }, o));
    const root = bytesToHex(tree.root);
    const match = decodeInstruction(ix, ctx({ allowlistRoot: root }));
    expect(detail(match, "root")?.value).toBe(root);
    expect(detail(match, "server ALLOWLIST")).toEqual({ label: "server ALLOWLIST", value: "matches this root", warn: false });
    const other = decodeInstruction(ix, ctx({ allowlistRoot: bytesToHex((await buildAllowlist([NEW_KEY])).root) }));
    expect(detail(other, "server ALLOWLIST")?.warn).toBe(true);
    expect(detail(other, "server ALLOWLIST")?.value).toMatch(/^DIFFERS/);
    expect(detail(decodeInstruction(ix, ctx({ allowlistRoot: null })), "server ALLOWLIST")?.warn).toBe(true);
  });
});

describe("A3 proposal decoding: fills", () => {
  const accounts = { ...common, admin, state: ANY, reserve: ANY, vaultAuthority: ANY, reserveMint: MINT, tokenProgram: TOKEN };
  it("fulfil_deposits: count and NAV bounds against the conversion NAV now", () => {
    const ix = raw(getFulfilDepositsInstruction({ ...accounts, pendingDeposits: ANY, count: 3, navBounds: bounds }, o));
    const inside = decodeInstruction(ix, ctx({ nav: { conversion: NAV, published: 0n } }));
    expect(detail(inside, "count")?.value).toBe("3");
    expect(detail(inside, "conversion NAV now")?.warn).toBe(false);
    const outside = decodeInstruction(ix, ctx({ nav: { conversion: 2n * NAV, published: NAV } }));
    expect(detail(outside, "conversion NAV now")).toMatchObject({ warn: true });
    expect(detail(outside, "conversion NAV now")?.value).toMatch(/OUTSIDE/);
  });
  it("fulfil_deposits already executed: recorded NAV bounds, no check against the NAV now", () => {
    const ix = raw(getFulfilDepositsInstruction({ ...accounts, pendingDeposits: ANY, count: 3, navBounds: bounds }, o));
    const live = ctx({ nav: { conversion: 2n * NAV, published: NAV } });
    const done = decodeInstruction(ix, contextForProposal(live, false));
    expect(detail(done, "NAV bounds")).toBeDefined();
    expect(detail(done, "conversion NAV now")).toBeUndefined();
    expect(contextForProposal(live, true)).toBe(live);
    expect(detail(decodeInstruction(ix, contextForProposal(live, true)), "conversion NAV now")?.warn).toBe(true);
  });
  it("fulfil_redeems: count, max assets and NAV bounds", () => {
    const ix = raw(getFulfilRedeemsInstruction({ ...accounts, claims: ANY, pendingRedemptions: ANY, shareMint: ANY, shareTokenProgram: TOKEN, count: 2, maxAssets: 5_000_000n, navBounds: bounds }, o));
    const d = decodeInstruction(ix, ctx({ nav: { conversion: NAV, published: NAV } }));
    expect(detail(d, "count")?.value).toBe("2");
    expect(detail(d, "max assets")?.value).toMatch(/^R\$\s5/);
    expect(detail(d, "NAV bounds")).toBeDefined();
  });
  it("clear_fulfil_halt checks the published NAV", () => {
    const ix = raw(getClearFulfilHaltInstruction({ ...common, admin, state: ANY, reserve: ANY, navBounds: bounds }, o));
    const d = decodeInstruction(ix, ctx({ nav: { conversion: NAV, published: 3n * NAV } }));
    expect(detail(d, "published NAV now")?.warn).toBe(true);
  });
});

describe("A3 proposal decoding: set_protocol_config and set_reserve_config", () => {
  const setProtocol = (params: Parameters<typeof getSetProtocolConfigInstruction>[0]["params"]) => raw(getSetProtocolConfigInstruction({ ...common, admin, params }, o));
  it("lists each changed field old → new, protocol fields against ProtocolConfig", () => {
    const d = decodeInstruction(setProtocol([{ __kind: "FeeTakeBps", fields: [1_500] }]), ctx());
    expect(d.name).toBe("SetProtocolConfig");
    expect(detail(d, "fee_take_bps")?.value).toBe("2000 → 1500");
    expect(warns(d)).toEqual([]);
    const r = decodeInstruction(setConfig([{ __kind: "MaxClaimPerCall", fields: [config.caps.maxClaimPerCall / 2n] }]), ctx());
    expect(r.name).toBe("SetReserveConfig");
    // Lowering the protocol floor loosens every reserve's coverage ratio.
    expect(warns(decodeInstruction(setProtocol([{ __kind: "MinCoverageRatioBps", fields: [500] }]), ctx()))).toEqual(["min_coverage_ratio_bps"]);
  });
  const setConfig = (params: Parameters<typeof getSetConfigInstruction>[0]["params"]) =>
    raw(getSetConfigInstruction({ ...common, admin, treasuryAccount: TREASURY, paymentsAccount: PAYMENTS, params }, o));
  it("flags a raised risk cap and a lowered coverage ratio, not a tightening (A-R3-3)", () => {
    const c = config.caps.maxClaimPerCall;
    const raised = decodeInstruction(setConfig([{ __kind: "MaxClaimPerCall", fields: [c * 1000n] }]), ctx());
    expect(warns(raised)).toEqual(["caps.max_claim_per_call"]);
    expect(detail(raised, "caps.max_claim_per_call")?.value).toMatch(/loosens a risk cap \(raised\)/);
    const lowered = decodeInstruction(setConfig([{ __kind: "MaxClaimPerCall", fields: [c / 2n] }]), ctx());
    expect(warns(lowered)).toEqual([]);
    const ratio = decodeInstruction(setConfig([{ __kind: "CoverageRatioBps", fields: [config.coverageRatioBps - 1] }]), ctx());
    expect(warns(ratio)).toEqual(["coverage_ratio_bps"]);
    const tvl = decodeInstruction(setConfig([{ __kind: "MaxTvl", fields: [config.caps.maxTvl + 1n] }]), ctx());
    expect(warns(tvl)).toEqual(["caps.max_tvl"]);
  });
  it("without the on-chain config, shows every value open and flags the risk fields", () => {
    const p = decodeInstruction(setProtocol([{ __kind: "FeeTakeBps", fields: [1_500] }]), ctx({ config: undefined }));
    expect(detail(p, "fee_take_bps")).toEqual({ label: "fee_take_bps", value: "→ 1500 (on-chain value not read): risk cap: on-chain value not compared", warn: true });
    const d = decodeInstruction(setConfig([{ __kind: "MaxClaimPerPeriod", fields: [5n] }]), ctx({ config: undefined }));
    expect(detail(d, "caps.max_claim_per_period")?.warn).toBe(true);
    expect(detail(d, "caps.max_claim_per_period")?.value).toContain("→ 5");
  });
  it("flags a raised fee take: more of each guarantee fee leaves the reserve for the treasury", () => {
    const take = snap.protocol.feeTakeBps;
    const d = decodeInstruction(setProtocol([{ __kind: "FeeTakeBps", fields: [take + 500] }]), ctx());
    expect(warns(d)).toEqual(["fee_take_bps"]);
    expect(detail(d, "fee_take_bps")?.value).toMatch(new RegExp(`^${take} → ${take + 500} \\(raises MUTAV's take: .*treasury, less to the reserve\\)$`));
  });
  it("flags a raised max_request and a lowered min_request, not the reverse", () => {
    const { minRequest, maxRequest } = config.caps;
    expect(warns(decodeInstruction(setConfig([{ __kind: "MaxRequest", fields: [maxRequest + 1n] }]), ctx()))).toEqual(["caps.max_request"]);
    expect(warns(decodeInstruction(setConfig([{ __kind: "MaxRequest", fields: [maxRequest - 1n] }]), ctx()))).toEqual([]);
    expect(warns(decodeInstruction(setConfig([{ __kind: "MinRequest", fields: [minRequest - 1n] }]), ctx()))).toEqual(["caps.min_request"]);
    expect(warns(decodeInstruction(setConfig([{ __kind: "MinRequest", fields: [minRequest + 1n] }]), ctx()))).toEqual([]);
  });
  it("flags any change to the carved fallbacks (0 → non-zero turns one on)", () => {
    const d = decodeInstruction(setConfig([{ __kind: "MaxQueueWaitSecs", fields: [config.caps.maxQueueWaitSecs + 86_400n] }, { __kind: "MaxReinstateAge", fields: [config.caps.maxReinstateAge + 1n] }]), ctx());
    expect(warns(d)).toEqual(["caps.max_queue_wait_secs", "caps.max_reinstate_age"]);
    expect(detail(d, "caps.max_queue_wait_secs")?.value).toMatch(/exit fallback/);
    expect(detail(d, "caps.max_reinstate_age")?.value).toMatch(/reinstatement/);
  });
  it("flags any change to the cover adjustment cap, field 113 (0 → non-zero turns adjustments on)", () => {
    const on = decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustBps", fields: [450] }]), ctx());
    expect(warns(on)).toEqual(["caps.max_cover_adjust_bps"]);
    expect(detail(on, "caps.max_cover_adjust_bps")?.value).toMatch(/^0 → 450 \(changes the cover adjustment cap.*\(0 = adjustments off\)\)$/);
    const off = decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustBps", fields: [0] }]), { ...ctx(), config: { ...snap, config: { ...config, caps: { ...config.caps, maxCoverAdjustBps: 450 } } } });
    expect(warns(off)).toEqual(["caps.max_cover_adjust_bps"]);
  });
  it("flags dating the cap (field 114, 0 → a date) and lengthening it, not shortening it", () => {
    const on = decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustUntil", fields: [1_900_000_000n] }]), ctx());
    expect(warns(on)).toEqual(["max_cover_adjust_until"]);
    expect(detail(on, "max_cover_adjust_until")?.value).toMatch(/turns adjustments on/);
    const dated = { ...ctx(), config: { ...snap, config: { ...config, maxCoverAdjustUntil: 1_900_000_000n } } };
    const longer = decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustUntil", fields: [1_900_000_001n] }]), dated);
    expect(detail(longer, "max_cover_adjust_until")?.value).toMatch(/lengthens/);
    expect(warns(decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustUntil", fields: [1_800_000_000n] }]), dated))).toEqual([]);
  });
  it("a field 114 date already past keeps adjustments off, unflagged (A-R3-12)", () => {
    const past = decodeInstruction(setConfig([{ __kind: "MaxCoverAdjustUntil", fields: [1_000_000_000n] }]), ctx());
    expect(warns(past)).toEqual([]);
    expect(detail(past, "max_cover_adjust_until")?.value).toBe("0 → 1000000000 (date already past: keeps adjustments off)");
    expect(configChangeRisk("max_cover_adjust_until", "0", "1900000000", 1_950_000_000)).toBeNull();
    expect(configChangeRisk("max_cover_adjust_until", "0", "1900000000", 1_850_000_000)).toMatch(/turns adjustments on/);
  });
  it("lists a written field equal to on-chain now, labelled, not hidden", () => {
    const d = decodeInstruction(setConfig([{ __kind: "CoverageRatioBps", fields: [config.coverageRatioBps] }, { __kind: "MaxTvl", fields: [config.caps.maxTvl + 1n] }]), ctx());
    expect(detail(d, "coverage_ratio_bps")).toEqual({ label: "coverage_ratio_bps", value: `${config.coverageRatioBps} (same as on-chain now)` });
    expect(warns(d)).toEqual(["caps.max_tvl"]);
  });
});

describe("A3 proposal decoding: unpause and revoke_pauser", () => {
  it("flags unpause signed by the vault", () => {
    const d = decodeInstruction(raw(getUnpauseInstruction({ ...common, admin }, o)), ctx());
    expect(d.name).toBe("Unpause");
    expect(warns(d)).toEqual(["effect"]);
    expect(detail(d, "effect")?.value).toMatch(/lifts the pause/);
  });
  it("flags revoke_pauser signed by the vault", () => {
    const d = decodeInstruction(raw(getRevokePauserInstruction({ ...common, admin }, o)), ctx());
    expect(d.name).toBe("RevokePauser");
    expect(warns(d)).toEqual(["effect"]);
    expect(detail(d, "effect")?.value).toMatch(/refused while a pauser is set/);
  });
});

describe("A3 proposal decoding: foreign instructions", () => {
  it("flags a non-MUTAV, non-Compute Budget instruction with its program id", () => {
    const transfer: RawInstruction = { programId: ANY, accounts: [VAULT, OWNER], data: new Uint8Array([2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]) };
    const d = decodeInstruction(transfer, ctx());
    expect(d).toMatchObject({ program: "foreign", programId: ANY, name: "foreign instruction" });
    expect(foreignPrograms([d])).toEqual([ANY]);
  });
  it("flags an instruction whose program sits behind a lookup table", () => {
    expect(decodeInstruction({ programId: null, accounts: [], data: new Uint8Array() }, ctx()).program).toBe("foreign");
  });
  it("decodes Compute Budget instructions without flagging them", () => {
    const data = new Uint8Array(5);
    data[0] = 2;
    new DataView(data.buffer).setUint32(1, 200_000, true);
    const d = decodeInstruction({ programId: COMPUTE_BUDGET_PROGRAM, accounts: [], data }, ctx());
    expect(d).toMatchObject({ program: "compute-budget", name: "SetComputeUnitLimit" });
    expect(detail(d, "units")?.value).toBe("200000");
    expect(foreignPrograms([d])).toEqual([]);
  });
  it("flags data the MUTAV program does not know", () => {
    expect(warns(decodeInstruction({ programId: PROGRAM, accounts: [], data: new Uint8Array(8) }, ctx()))).toEqual(["data"]);
  });
});

describe("A3 proposal decoding: outside the admin set", () => {
  it("flags a MUTAV instruction the admin vault does not normally sign", () => {
    const d = decodeInstruction({ programId: PROGRAM, accounts: [CONFIG], data: new Uint8Array(PAY_CLAIM_DISCRIMINATOR) }, ctx());
    expect(d.name).toBe("PayClaim");
    expect(warns(d)).toContain("instruction");
  });
  it("accepts the refresh of a set_reserve_config bundle, aimed at this reserve", () => {
    const d = decodeInstruction(raw(getRefreshInstruction({ ...common, reserve: ANY, pendingDeposits: ANY, pendingRedemptions: ANY, claims: ANY }, o)), ctx());
    expect(warns(d)).toEqual([]);
  });
  it("flags an unknown Compute Budget instruction", () => {
    const d = decodeInstruction({ programId: COMPUTE_BUDGET_PROGRAM, accounts: [], data: new Uint8Array([9]) }, ctx());
    expect(d.name).toBe("unknown");
    expect(warns(d)).toEqual(["data"]);
  });
  it("flags a Squads config change whose actions cannot be decoded", () => {
    const d = squadsConfigChange(SQUADS, null);
    expect(d).toMatchObject({ program: "foreign", programId: SQUADS, name: SQUADS_CONFIG_CHANGE });
    expect(d.details.every((x) => x.warn)).toBe(true);
    expect(d.details[1]).toEqual({ label: "actions", value: "could not be decoded", warn: true });
  });
});

describe("A3 proposal decoding: claims and the capital queue (ADR 0021, ADR 0030)", () => {
  const FILING = a("Stake11111111111111111111111111111111111111");
  const GUARANTEE = a("Vote111111111111111111111111111111111111111");
  const REQUEST = a("SysvarRent111111111111111111111111111111111");
  it("approve_claim is an admin instruction: amount, revision and filing shown, nothing flagged", () => {
    const ix = getApproveClaimInstruction({ ...common, admin, guarantee: GUARANTEE, claimFiling: FILING, agencyKey: new Uint8Array(16).fill(1), agencySeq: 5, noticeRefHash: new Uint8Array(32).fill(7), amount: 20_000_000_000n, expectedRevision: 3 }, o);
    const d = decodeInstruction(raw(ix), ctx());
    expect(d).toMatchObject({ program: "mutav", name: "ApproveClaim" });
    expect(warns(d)).toEqual([]);
    expect(detail(d, "claim filing")?.value).toBe(FILING);
    expect(detail(d, "expected revision")?.value).toBe("3");
    expect(detail(d, "notice ref hash")?.value).toBe("07".repeat(32));
    expect(detail(d, "guarantee")?.value).toBe(`${"01".repeat(16)}#5`);
  });
  it("the admin's cancel_deposit / cancel_redeem park the request: owner shown, reserve checked at index 3", () => {
    const acc = { ...common, signer: admin, owner: OWNER, pendingDeposits: ANY, pendingRedemptions: ANY, vaultAuthority: ANY, reserveMint: MINT, tokenProgram: TOKEN, destination: ANY, ownerShares: ANY, shareMint: ANY, shareTokenProgram: TOKEN };
    for (const ix of [getCancelDepositInstruction({ ...acc, depositRequest: REQUEST }, o), getCancelRedeemInstruction({ ...acc, redeemRequest: REQUEST }, o)]) {
      const d = decodeInstruction(raw(ix), ctx());
      expect(warns(d)).toEqual([]);
      expect(detail(d, "owner")?.value).toBe(OWNER);
      expect(detail(d, "request")?.value).toBe(REQUEST);
      const other = decodeInstruction(raw({ ...ix, accounts: ix.accounts.map((m, i) => (i === 3 ? { ...m, address: OTHER_CONFIG } : m)) } as Instruction), ctx());
      expect(warns(other)).toContain("reserve");
    }
  });
  it("advance_queue_head is accepted with its config at index 0", () => {
    const d = decodeInstruction(raw(getAdvanceQueueHeadInstruction({ ...common, queue: 2, max: 4 }, o)), ctx());
    expect(warns(d)).toEqual([]);
    expect(detail(d, "queue")?.value).toBe("2");
  });
});

describe("products (ADR 0035)", () => {
  it("create_product shows the product and its timings; activate_product is flagged", () => {
    const args = { productId: 1, version: 2, kind: 1, legs: [0, 1, 2, 3].map(() => ({ meaning: 0, categoryMask: 0 })), categoryRules: new Uint8Array(32), adjustEnabled: 0, adjustIntervalSecs: 0n, adjustWindowSecs: 0n, adjustDelaySecs: 0n, adjustProposalLifetimeSecs: 0n, claimsTailSecs: 86_400n, paymentTermSecs: 0n, guarantorNoticeSecs: 0n, termsHash: new Uint8Array(32), endReasonRules: new Uint8Array(8), refSchema: 1 };
    const c = decodeInstruction(raw(getCreateProductInstruction({ ...common, admin, payer: admin, product: ANY, previous: ANY, args }, o)), ctx());
    expect(detail(c, "product")?.value).toBe("1 v2 (created as DRAFT)");
    expect(warns(c)).toEqual([]);
    const act = decodeInstruction(raw(getActivateProductInstruction({ ...common, authority: admin, product: ANY, productId: 1, version: 2 }, o)), ctx());
    expect(warns(act)).toEqual(["product"]);
  });
});

describe("NEW-R3-2 Squads config actions: every action decoded with its arguments, all flagged", () => {
  const M1 = "Vote111111111111111111111111111111111111111";
  const M2 = "Stake11111111111111111111111111111111111111";
  const now = { threshold: 2, timeLock: 86_400, members: [{ key: M1, permissions: 7 }, { key: M2, permissions: 7 }] };
  const one = (a: SquadsConfigAction) => squadsConfigChange(SQUADS, [a], now);
  const values = (d: ReturnType<typeof one>) => Object.fromEntries(d.details.map((x) => [x.label, x.value]));
  const allWarn = (d: ReturnType<typeof one>) => expect(d.details.every((x) => x.warn === true)).toBe(true);

  it("AddMember: key and permissions", () => {
    const d = one({ kind: "AddMember", key: OWNER, permissions: 7 });
    allWarn(d);
    expect(d.name).toBe(SQUADS_CONFIG_CHANGE);
    expect(values(d)["AddMember: key"]).toBe(OWNER);
    expect(values(d)["AddMember: permissions"]).toBe("Initiate, Vote, Execute (mask 7)");
  });
  it("AddMember: an existing member is named", () => {
    expect(values(one({ kind: "AddMember", key: M1, permissions: 2 }))["AddMember: key"]).toBe(`${M1} (already a member)`);
  });
  it("RemoveMember: key, and a key that is not a member", () => {
    const d = one({ kind: "RemoveMember", key: M2 });
    allWarn(d);
    expect(values(d)["RemoveMember: key"]).toBe(M2);
    expect(values(one({ kind: "RemoveMember", key: OWNER }))["RemoveMember: key"]).toBe(`${OWNER} (not a member now)`);
  });
  it("ChangeThreshold: old → new, and a threshold of 1 called out", () => {
    const d = one({ kind: "ChangeThreshold", threshold: 1 });
    allWarn(d);
    expect(values(d)["ChangeThreshold: threshold"]).toBe("2 → 1 (one key alone controls the vault)");
    expect(values(squadsConfigChange(SQUADS, [{ kind: "ChangeThreshold", threshold: 3 }]))["ChangeThreshold: threshold"]).toBe("3");
  });
  it("SetTimeLock: old → new in seconds, and zero called out", () => {
    const d = one({ kind: "SetTimeLock", seconds: 0 });
    allWarn(d);
    expect(values(d)["SetTimeLock: time lock"]).toBe("1d 00h → 0s (0 s) (no delay: approved proposals execute at once)");
    expect(values(one({ kind: "SetTimeLock", seconds: 3_600 }))["SetTimeLock: time lock"]).toBe("1d 00h → 1h 00m (3600 s)");
  });
  it("AddSpendingLimit: every field", () => {
    const d = one({ kind: "AddSpendingLimit", createKey: ANY, vaultIndex: 0, mint: MINT, amount: 5_000_000n, period: 1, members: [M1], destinations: [] });
    allWarn(d);
    const v = values(d);
    expect(v["AddSpendingLimit: mint"]).toBe(MINT);
    expect(v["AddSpendingLimit: amount (base units)"]).toBe("5000000");
    expect(v["AddSpendingLimit: period"]).toBe("per day");
    expect(v["AddSpendingLimit: members"]).toBe(M1);
    expect(v["AddSpendingLimit: destinations"]).toBe("any destination");
    expect(v["AddSpendingLimit: vault index"]).toBe("0");
    expect(v["AddSpendingLimit: create key"]).toBe(ANY);
    expect(v["AddSpendingLimit: effect"]).toMatch(/no vote/);
  });
  it("RemoveSpendingLimit: the spending limit account", () => {
    const d = one({ kind: "RemoveSpendingLimit", spendingLimit: NEW_ACCOUNT });
    allWarn(d);
    expect(values(d)["RemoveSpendingLimit: spending limit"]).toBe(NEW_ACCOUNT);
  });
  it("SetRentCollector: a key or none", () => {
    const d = one({ kind: "SetRentCollector", rentCollector: OWNER });
    allWarn(d);
    expect(values(d)["SetRentCollector: rent collector"]).toBe(OWNER);
    expect(values(one({ kind: "SetRentCollector", rentCollector: null }))["SetRentCollector: rent collector"]).toMatch(/^none/);
  });
  it("an unknown action is named and flagged", () => {
    const d = one({ kind: "Unknown", name: "Mystery" });
    allWarn(d);
    expect(values(d)["unknown config action"]).toBe("Mystery");
  });
  it("several actions in one proposal are all listed, in order", () => {
    const d = squadsConfigChange(SQUADS, [{ kind: "AddMember", key: OWNER, permissions: 7 }, { kind: "ChangeThreshold", threshold: 1 }], now);
    expect(d.details.map((x) => x.label)).toEqual(["changes", "AddMember: key", "AddMember: permissions", "ChangeThreshold: threshold"]);
    allWarn(d);
  });
  it("permissions name each bit and any unknown one", () => {
    expect(squadsPermissions(2)).toBe("Vote (mask 2)");
    expect(squadsPermissions(0)).toBe("none (mask 0)");
    expect(squadsPermissions(9)).toBe("Initiate + unknown bits 0x8 (mask 9)");
  });
});

describe("A-R3-1 (#190): propose_config_change shows every pending param from → to", () => {
  const propose = (target: Address, params: Parameters<typeof getProposeConfigChangeInstruction>[0]["params"]) =>
    raw(getProposeConfigChangeInstruction({ ...common, admin, payer: admin, pendingConfig: ANY, target, params }, o));

  it("reserve, protocol and agency limit params, each flagged as a loosening after the config delay", () => {
    const d = decodeInstruction(
      propose(CONFIG, [
        { __kind: "Reserve", fields: [{ __kind: "MaxTvl", fields: [config.caps.maxTvl + 1n] }] },
        { __kind: "AgencyExposureLimit", agencyKey: new Uint8Array(16).fill(1), limit: 0n },
      ]),
      ctx({ exposureLimits: { ["01".repeat(16)]: 500n } }),
    );
    expect(d.name).toBe("ProposeConfigChange");
    expect(detail(d, "target")).toEqual({ label: "target", value: "this reserve's config", warn: false });
    expect(detail(d, "caps.max_tvl")!.value).toMatch(new RegExp(`^${config.caps.maxTvl} → ${config.caps.maxTvl + 1n}: loosens, applies after config_delay_secs`));
    // R5T-4: the limit now is read from the book.
    expect(detail(d, `agency ${"01".repeat(16)} exposure limit`)!.value).toMatch(/^R\$\s0\.00 → 0 \(off\): loosens/);
    const lower = decodeInstruction(propose(CONFIG, [{ __kind: "AgencyExposureLimit", agencyKey: new Uint8Array(16).fill(1), limit: 100n }]), ctx({ exposureLimits: { ["01".repeat(16)]: 500n } }));
    expect(detail(lower, `agency ${"01".repeat(16)} exposure limit`)!.value).toMatch(/tightens, accepted and applied after the delay/);
    expect(warns(d)).toEqual(["caps.max_tvl", `agency ${"01".repeat(16)} exposure limit`]);

    const p = decodeInstruction(propose(PROTOCOL, [{ __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [2_500] }] }]), ctx());
    expect(detail(p, "target")!.value).toBe("the protocol config");
    expect(detail(p, "fee_take_bps")).toMatchObject({ value: expect.stringMatching(/^2000 → 2500: loosens/), warn: true });
    // A tightening is accepted too and waits the delay (audit #5 R5T-4).
    const t = decodeInstruction(propose(PROTOCOL, [{ __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [1_000] }] }]), ctx());
    expect(detail(t, "fee_take_bps")!.value).toMatch(/tightens against on-chain now: accepted and applied after the delay/);
  });

  it("guardian and pauser removals show the bound key → new, after the config delay, not vetoable by the removed key (audit #5 NEW-P2-1)", () => {
    const c = ctx({ config: { ...snap, protocol: protocol({ pauser: OPERATOR, guardians: [OWNER, ANY, ANY] }) } });
    const d = decodeInstruction(
      propose(PROTOCOL, [
        { __kind: "Guardian", slot: 0, key: ANY, old: OWNER },
        { __kind: "Guardian", slot: 2, key: NEW_KEY, old: ANY },
        { __kind: "RevokePauser", old: OPERATOR },
      ]),
      c,
    );
    expect(detail(d, "guardian slot 0")!.value).toMatch(new RegExp(`^${OWNER} → empty: removes or replaces a vetoer, applies after config_delay_secs.*the removed key may not veto it`));
    expect(detail(d, "guardian slot 2")!.value).toMatch(new RegExp(`^empty → ${NEW_KEY}`));
    expect(detail(d, "pauser")!.value).toMatch(new RegExp(`^${OPERATOR} → empty .*removes a vetoer.*the pauser may not veto it`));
    // Mixed role params: the program refuses the proposal (audit #5 R5P-1).
    expect(warns(d)).toEqual(["guardian slot 0", "guardian slot 2", "pauser", "refused"]);
    expect(detail(d, "refused")!.value).toMatch(/VetoerChangeMustStandAlone/);
    const lone = decodeInstruction(propose(PROTOCOL, [{ __kind: "RevokePauser", old: OPERATOR }]), c);
    expect(detail(lone, "refused")).toBeUndefined();
    // A bound key no longer in place: activation will refuse it.
    const stale = decodeInstruction(propose(PROTOCOL, [{ __kind: "Guardian", slot: 1, key: NEW_KEY, old: OWNER }, { __kind: "RevokePauser", old: OWNER }]), c);
    expect(detail(stale, "guardian slot 1")!.value).toMatch(/the slot now holds empty: activation will refuse it/);
    expect(detail(stale, "pauser")!.value).toMatch(new RegExp(`the pauser is now ${OPERATOR}: activation will refuse it`));
  });

  it("an agency with no book yet, and a value equal to on-chain now, are labelled, not 'tightens' (audit #5 R5T-4)", () => {
    const k = "01".repeat(16);
    const lim = (limit: bigint, now: bigint | null) =>
      detail(decodeInstruction(propose(CONFIG, [{ __kind: "AgencyExposureLimit", agencyKey: new Uint8Array(16).fill(1), limit }]), ctx({ exposureLimits: { [k]: now } })), `agency ${k} exposure limit`)!.value;
    expect(lim(100n, null)).toMatch(/no book in this reserve yet: activation fails unless the operator opens it first/);
    expect(lim(100n, 100n)).toMatch(/same as on-chain now$/);
    const same = decodeInstruction(propose(PROTOCOL, [{ __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [2_000] }] }]), ctx());
    expect(detail(same, "fee_take_bps")!.value).toBe("2000 → 2000: same as on-chain now");
  });

  it("flags a target that is neither this reserve's nor this protocol's config", () => {
    const d = decodeInstruction(propose(OTHER_CONFIG, [{ __kind: "Reserve", fields: [{ __kind: "MaxTvl", fields: [1n] }] }]), ctx());
    expect(detail(d, "target")!.warn).toBe(true);
  });
});

describe("audit #5 A-R3-1: cancel_config_change names its target and shows the pending slot", () => {
  const PSLOT = a("Sysvar1nstructions1111111111111111111111111");
  const RSLOT = a("SysvarS1otHashes111111111111111111111111111");
  const cancel = (slot: Address) => raw(getCancelConfigChangeInstruction({ ...common, authority: admin, pendingConfig: slot, payer: ANY }, o));
  const pending = { discriminator: new Uint8Array(8), version: 1, bump: 255, target: PROTOCOL, readyAt: 1_800_000_000n, expiresAt: 1_800_259_200n, payer: ANY, params: [{ __kind: "Protocol" as const, fields: [{ __kind: "FeeTakeBps" as const, fields: [2_500] as [number] }] as const }] };
  const slots = (p?: typeof pending | null) => ({ [PSLOT]: { target: "protocol" as const, pending: p as never }, [RSLOT]: { target: "reserve" as const, pending: null } });

  it("names the target from the derived PDAs; a live proposal shows what is pending, with ready and expiry times", () => {
    const d = decodeInstruction(cancel(PSLOT), ctx({ pendingSlots: slots(pending) }));
    expect(detail(d, "vetoes")!.value).toBe(`the pending change to the protocol config (${PSLOT})`);
    expect(detail(d, "pending: fee_take_bps")!.value).toMatch(/^2000 → 2500: loosens/);
    expect(detail(d, "pending ready at")!.value).toMatch(/^2027-01-15 /);
    expect(detail(d, "note")!.value).toMatch(/whatever is pending at execution/);
    expect(warns(d)).toEqual([]);
  });
  it("an empty slot: the cancel will fail; another slot is flagged; a finished proposal only names the target", () => {
    expect(detail(decodeInstruction(cancel(RSLOT), ctx({ pendingSlots: slots() })), "pending now")).toEqual({ label: "pending now", value: "nothing pending: this cancel will fail", warn: true });
    expect(detail(decodeInstruction(cancel(ANY), ctx({ pendingSlots: slots() })), "vetoes")!.warn).toBe(true);
    const done = decodeInstruction(cancel(PSLOT), contextForProposal(ctx({ pendingSlots: slots(pending) }), false));
    expect(done.details.map((x) => x.label)).toEqual(["vetoes", "rent back to"]);
  });
});

describe("ADR 0024: unsolicited money and backstops", () => {
  const acc = { vaultAuthority: ANY, unsolicited: ANY, reserve: ANY, reserveMint: MINT, tokenProgram: TOKEN };
  it("book_unsolicited BACKSTOP says MUTAV money, no shares, and flags the kind", () => {
    const ix = getBookUnsolicitedInstruction({ ...common, ...acc, admin, payer: admin, shareMint: ANY, receipt: ANY, amount: 5_000_000n, refHash: new Uint8Array(32).fill(1), kind: 3 }, o);
    const d = decodeInstruction(raw(ix), ctx());
    expect(detail(d, "kind")).toEqual({ label: "kind", value: "BACKSTOP: MUTAV money, no shares", warn: true });
    expect(detail(d, "ref hash")!.value).toContain("decision record");
    expect(warns(d)).toEqual(["kind"]);
  });
  it("return_unsolicited names its compliance destination; a burn names no destination", () => {
    const base = { ...common, admin, vaultAuthority: ANY, from: ANY, mint: MINT, tokenProgram: TOKEN, amount: 7n, refHash: new Uint8Array(32) };
    const d = decodeInstruction(raw(getReturnUnsolicitedInstruction({ ...base, to: OWNER, source: UnsolicitedSource.Unsolicited }, o)), ctx());
    expect(detail(d, "destination")!.value).toContain(`${OWNER}: the program accepts only the compliance account`);
    // R5T-8: BRS in units, shares in units, a foreign mint named.
    expect(detail(d, "amount")!.value).toMatch(/^R\$\s0\.00$/);
    const foreign = decodeInstruction(raw(getReturnUnsolicitedInstruction({ ...base, to: OWNER, source: UnsolicitedSource.Foreign }, o)), ctx());
    expect(detail(foreign, "amount")!.value).toBe(`7 base units of mint ${MINT}`);
    const burn = decodeInstruction(raw(getReturnUnsolicitedInstruction({ ...base, source: UnsolicitedSource.PendingRedemptionsSurplus }, o)), ctx());
    expect(detail(burn, "burns")).toBeDefined();
    expect(detail(burn, "amount")!.value).toBe("0.000007 shares");
    expect(detail(burn, "destination")).toBeUndefined();
  });
});
