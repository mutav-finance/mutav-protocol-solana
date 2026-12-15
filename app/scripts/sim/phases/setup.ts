/** P1 (protocol, products, reserve 0) and P2 (every parameter, config changes, retiring products). */
import type { Address, Instruction } from "@solana/kit";
import {
  configParamsDiff, findProgramDataAddress, getInitializeProtocolInstruction, getReturnUnsolicitedInstruction, LOCKED_MIN_SHARES, reserveParamLoosens, TOKEN_PROGRAM_ADDRESS, UnsolicitedSource,
  type PendingParam, type ProtocolParam, type ReserveConfig, type ReserveParam,
} from "@mutav-finance/mutav-protocol-solana";
import { DEST_COMPLIANCE, productV1 } from "../../../../scripts/devnet/lib/compose";
import {
  activateDestination, activateProduct, activateWhenReady, createProduct, destinationReadyAt, fastProduct, installOperator, newProduct, proposeDestination, retireProduct, revokeOperator, setGuardians, setProtocol,
} from "../actions";
import { needs } from "../amounts";
import { ataOf, balance, settlementMint, topUp } from "../bank";
import type { Sim } from "../engine";
import { CAPITAL_PROVIDERS, hash32, NONE, protocolAccounts, PROGRAM, Reserve, reserveParam } from "../reserve";
import type { KeyName } from "../run";
import { createAccount, createAta, initializeMint, initializeNonce, initializePermanentDelegate, MINT_SPACE, mintTo, NONCE_SPACE, PERMANENT_DELEGATE_MINT_SPACE, TOKEN_2022, transferSol } from "../token-ix";

const DAY = 86_400n;

/** The mints and the nonce account the runner owns. Safe to repeat: what exists is left alone. */
async function ownAccounts(sim: Sim) {
  const { keys: k } = sim;
  const bank = k.deployer;
  const create = async (name: KeyName, space: number, owner: Address, init: Instruction[]) => {
    if (await sim.account(k[name].address)) return;
    const rent = await sim.rpc.getMinimumBalanceForRentExemption(BigInt(space)).send();
    await sim.act(`create ${name}`, "deployer", [createAccount(bank, k[name], rent, space, owner), ...init]);
  };
  // The protocol admin is its authority: one more signer would not fit beside `init_reserve`.
  await create("nonce", NONCE_SPACE, NONE, [initializeNonce(k.nonce.address, k.admin.address)]);
  // The freeze cases' mint: BRS is not ours to freeze.
  await create("testMint", MINT_SPACE, TOKEN_PROGRAM_ADDRESS, [initializeMint(k.testMint.address, 6, bank.address)]);
  await create("mint9", MINT_SPACE, TOKEN_PROGRAM_ADDRESS, [initializeMint(k.mint9.address, 9, bank.address)]);
  await create("mint2022", PERMANENT_DELEGATE_MINT_SPACE, TOKEN_2022, [initializePermanentDelegate(k.mint2022.address, k.outsider.address), initializeMint(k.mint2022.address, 6, bank.address, TOKEN_2022)]);
  if (sim.session.cluster === "localnet") {
    await create("settlementMint", MINT_SPACE, TOKEN_PROGRAM_ADDRESS, [initializeMint(k.settlementMint.address, 6, bank.address)]);
    const mint = settlementMint(sim);
    const at = await ataOf(bank.address, mint);
    const want = needs(sim.run.config.scale).peakBrs * 2n;
    if ((await balance(sim, at)) < want) await sim.act("stand-in BRS for the bank", "deployer", [await createAta(bank, bank.address, mint), mintTo(mint, at, bank, want)]);
  }
  for (const [mint, program] of [[k.mint9.address, TOKEN_PROGRAM_ADDRESS], [k.mint2022.address, TOKEN_2022]] as const) await sim.act("the protocol admin's account for a refused mint", "deployer", await createAta(bank, k.admin.address, mint, program));
}

export async function P1(sim: Sim) {
  const { keys: k } = sim;
  const { at } = sim.amounts;
  const base = await protocolAccounts();
  await ownAccounts(sim);

  // 1 initialize_protocol. The rent collector stays unset until P8, so P6 can see it missing.
  const programData = await findProgramDataAddress(PROGRAM);
  const initialize = (o: Partial<{ pauser: Address; feeTakeBps: number; minCoverageRatioBps: number }> = {}) =>
    getInitializeProtocolInstruction({
      ...base, payer: k.deployer, upgradeAuthority: k.deployer, programData, admin: k.admin.address, pauser: k.pauser.address, feeTakeBps: 2_000, minCoverageRatioBps: 1_000, maxCoverAdjustBpsCeiling: 5_000, rentCollector: NONE, ...o,
    });
  await sim.refused("1.fee-take-3001", "deployer", () => initialize({ feeTakeBps: 3_001 }), "InvalidParameter");
  await sim.refused("1.floor-999", "deployer", () => initialize({ minCoverageRatioBps: 999 }), "InvalidParameter");
  await sim.refused("1.pauser-is-the-protocol-admin", "deployer", () => initialize({ pauser: k.admin.address }), "RolesNotDistinct");
  await sim.ok("1.initialize", "deployer", () => initialize());
  await sim.refused("1.twice", "deployer", () => initialize(), "AlreadyInUse");

  // 4, 5 products 1 (the pilot's) and 2 (the fast one).
  const v1 = productV1();
  const bad = (id: string, change: Partial<typeof v1>) => sim.refused(`4.${id}`, "admin", () => createProduct(sim, { ...v1, ...change }), "InvalidParameter");
  await bad("id-gap", { productId: 3 });
  await bad("version-0", { version: 0 });
  await bad("version-2-without-1", { version: 2 });
  await bad("tail-0", { claimsTailSecs: 0n });
  await bad("adjust-delay-under-24h", { adjustDelaySecs: DAY - 1n });
  await bad("unknown-category", { legs: v1.legs.map((l, i) => (i === 0 ? { ...l, categoryMask: 1 << 8 } : l)) });
  await bad("no-end-reason", { endReasonRules: new Uint8Array(8) });
  await sim.ok("4.product-1", "admin", () => createProduct(sim, v1));
  await sim.ok("4.product-2", "admin", () => createProduct(sim, fastProduct(2)));
  await sim.refused("5.early", "admin", () => activateProduct(sim, 2), "LooseningNeedsDelay");

  // 2 init_reserve(0), with caps as small as the deploy scripts start from.
  sim.reserve = 0;
  const mint = settlementMint(sim);
  const r = await Reserve.at(sim, 0);
  const [treasury, payments] = [await topUp(sim, "treasuryOwner", 0n, mint), await topUp(sim, "paymentsOwner", 0n, mint)];
  const operatorAccount = await topUp(sim, "operator", 0n, mint);
  if (!sim.isDone("2.init")) {
    await topUp(sim, "admin", LOCKED_MIN_SHARES, mint);
    await topUp(sim, "outsider", 0n, mint);
    // Enough for the rent, so that only the locked shares are missing below.
    await sim.act("outsider can pay the reserve's rent", "deployer", transferSol(k.deployer, k.outsider.address, 100_000_000n));
  }
  const small = { maxTvl: at(10_000), maxRequest: at(1_000), stressBuffer: at(10_000) };
  const init = { mint, caps: small, productMask: 0b1n };
  const wrongIndex = await Reserve.at(sim, 5);
  await sim.refused("2.wrong-index", "admin", () => wrongIndex.init(init), "InvalidParameter");
  await sim.refused("2.lower-case-jurisdiction", "admin", () => r.init({ ...init, jurisdiction: "br" }), "InvalidParameter");
  const nine = await Reserve.at(sim, 0, k.mint9.address);
  await sim.refused("2.nine-decimals", "admin", () => nine.init({ ...init, mint: k.mint9.address, treasury, payments }), "InvalidMint");
  const delegated = await Reserve.at(sim, 0, k.mint2022.address, TOKEN_2022);
  await sim.refused("2.permanent-delegate", "admin", () => delegated.init({ ...init, mint: k.mint2022.address, treasury, payments }), "UnsupportedMintExtension");
  await sim.refused("2.treasury-is-payments", "admin", () => r.init({ ...init, payments: treasury }), "InvalidParameter");
  await sim.refused("2.payments-owned-by-the-operator", "admin", () => r.init({ ...init, payments: operatorAccount }), "InvalidPaymentsAccount");
  await sim.refused("2.ratio-below-the-floor", "admin", () => r.init({ ...init, coverageRatioBps: 999 }), "InvalidParameter");
  await sim.refused("2.payer-without-the-locked-shares", "admin", () => r.init({ ...init, payer: k.outsider }), "TokenInsufficientFunds");
  await sim.ok("2.init", "admin", () => r.init(init));
  await sim.ok("8.new-cover-budget", "admin", () => r.set([{ __kind: "MaxNewCoverPerPeriod", fields: [sim.amounts.newCoverBudget] }]));
  await sim.ok("13.root", "admin", () => r.setAllowlist(CAPITAL_PROVIDERS));

  // 3 promote_reserve, and what it refuses.
  await sim.ok("31.sandbox", "operator", () => r.openBook("sandbox"));
  await sim.refused("32.sandboxed", "operator", () => r.register({ agency: "sandbox" }, [at(1_000)]), "ReserveSandboxed");
  await sim.ok("27.before-promotion", "pauser", () => revokeOperator(r, "pauser"));
  await sim.refused("3.no-operator", "admin", () => r.promote(), "InvalidParameter");
  await installOperator(r, "before-promotion", "operator");

  // 23 set_guardians: two seats filled, the third left for P8.
  const guards = (a: Address, b: Address) => [a, b, NONE];
  await sim.refused("23.duplicate", "admin", () => setGuardians(sim, guards(k.guardian1.address, k.guardian1.address)), "RolesNotDistinct");
  await sim.refused("23.was-an-operator", "admin", () => setGuardians(sim, guards(k.guardian1.address, k.operator.address)), "RolesNotDistinct");
  await sim.refused("23.missing-marker", "admin", () => setGuardians(sim, guards(k.guardian1.address, k.guardian2.address), { markers: false }), "InvalidParameter");
  await sim.ok("23.guardians", "admin", () => setGuardians(sim, guards(k.guardian1.address, k.guardian2.address)));
  await sim.refused("23.replace-a-set-one", "admin", () => setGuardians(sim, guards(k.guardian3.address, k.guardian2.address)), "LooseningNeedsDelay");

  // 28, 29 the compliance account; 64 refuses until it is set.
  const compliance = k.compliance.address;
  await sim.refused(
    "64.compliance-unset", "admin",
    async () => getReturnUnsolicitedInstruction({ ...r.a, admin: k.admin, from: r.a.unsolicited, to: await ataOf(compliance, mint), mint, source: UnsolicitedSource.Unsolicited, amount: 1n, refHash: await hash32("none") }),
    "ComplianceAccountNotSet",
  );
  await sim.ok("28.compliance", "admin", () => proposeDestination(r, DEST_COMPLIANCE, compliance));
  await sim.refused("29.early", "outsider", () => activateDestination(r, DEST_COMPLIANCE, compliance), "DestinationNotReady");
  if (!sim.isDone("29.compliance")) await sim.until(await destinationReadyAt(r, DEST_COMPLIANCE), "the compliance account's delay");
  await sim.ok("29.compliance", "outsider", () => activateDestination(r, DEST_COMPLIANCE, compliance));

  await sim.ok("3.promote", "admin", () => r.promote());
  await sim.refused("3.twice", "admin", () => r.promote(), "InvalidParameter");
  await activateWhenReady(sim, "product-1", 1);
  await activateWhenReady(sim, "product-2", 2);
  await sim.refused("5.twice", "admin", () => activateProduct(sim, 1), "ProductNotActive");

  // 9, 10 out of the small caps: raised through the delay, then the stress buffer, which is a tightening.
  await r.change("pilot-caps", async () => loosenings((await r.view()).config, pilot(sim, (await r.view()).config)).filter((p) => p.__kind !== "StressBuffer").map(reserveParam));
  await sim.ok("8.stress-buffer", "admin", () => r.set([{ __kind: "StressBuffer", fields: [sim.amounts.caps.stressBuffer as bigint] }]));
  await sim.check("8.pilot-values", "reserve 0 holds the scaled pilot values", async () => isPilot(sim, (await r.view()).config));
  await r.exitChecks(["sandbox"]);
}

// ---------------------------------------------------------------- P2

/** `c` with the scaled pilot values: what P1 leaves and P2 restores. */
const pilot = (sim: Sim, c: ReserveConfig): ReserveConfig => ({
  ...c, coverageRatioBps: 2_500, productMask: 0b1n, riskBandMin: 0, riskBandMax: 255, disabledOps: 0, maxCoverAdjustUntil: 0n, closeDelaySecs: 0n, settleGraceSecs: 30n * DAY, maxHeldBps: 0, maxValueAgeSecs: 0,
  mutavCapitalWallet: sim.keys.capital.address,
  caps: { ...c.caps, ...(sim.amounts.caps as Partial<ReserveConfig["caps"]>), maxCoverAdjustBps: 0, maxNewCoverPerPeriod: sim.amounts.newCoverBudget, maxOpenProvisions: 0n },
});
const loosenings = (c: ReserveConfig, want: ReserveConfig) => configParamsDiff(c, want).filter((p) => reserveParamLoosens(p, c));
const tightenings = (c: ReserveConfig, want: ReserveConfig) => configParamsDiff(c, want).filter((p) => !reserveParamLoosens(p, c));
const isPilot = (sim: Sim, c: ReserveConfig) => configParamsDiff(c, pilot(sim, c)).map((p) => p.__kind).join(", ") || true;

/** One tightening of every param that has one from the pilot values. */
export const tighter = (c: ReserveConfig): ReserveParam[] => [
  { __kind: "CoverageRatioBps", fields: [c.coverageRatioBps + 1] },
  { __kind: "MaxTvl", fields: [c.caps.maxTvl - 1n] },
  { __kind: "MaxCoverPerGuarantee", fields: [c.caps.maxCoverPerGuarantee - 1n] },
  { __kind: "MaxClaimPerCall", fields: [c.caps.maxClaimPerCall - 1n] },
  { __kind: "MaxClaimPerPeriod", fields: [c.caps.maxClaimPerPeriod - 1n] },
  { __kind: "MinRequest", fields: [c.caps.minRequest + 1n] },
  { __kind: "MaxRequest", fields: [c.caps.maxRequest - 1n] },
  { __kind: "MaxNavMoveBps", fields: [c.caps.maxNavMoveBps - 1] },
  { __kind: "StressBuffer", fields: [c.caps.stressBuffer + 1n] },
  { __kind: "ProductMask", fields: [0n] },
  { __kind: "RiskBandMin", fields: [1] },
  { __kind: "RiskBandMax", fields: [254] },
  { __kind: "DisabledOps", fields: [1] },
  { __kind: "MaxNewCoverPerPeriod", fields: [c.caps.maxNewCoverPerPeriod - 1n] },
  { __kind: "MaxOpenProvisions", fields: [c.caps.maxTvl] },
];

/** One loosening of each of the 25 params, from a config `tighter` was applied to. */
export const looser = (c: ReserveConfig, wallet: Address, now: bigint): ReserveParam[] => [
  { __kind: "CoverageRatioBps", fields: [c.coverageRatioBps - 1] },
  { __kind: "FeatureFlags", fields: [1n] },
  { __kind: "MutavCapitalWallet", fields: [wallet] },
  { __kind: "MaxTvl", fields: [c.caps.maxTvl + 1n] },
  { __kind: "MaxCoverPerGuarantee", fields: [c.caps.maxCoverPerGuarantee + 1n] },
  { __kind: "MaxClaimPerCall", fields: [c.caps.maxClaimPerCall + 1n] },
  { __kind: "MaxClaimPerPeriod", fields: [c.caps.maxClaimPerPeriod + 1n] },
  { __kind: "MinRequest", fields: [c.caps.minRequest - 1n] },
  { __kind: "MaxRequest", fields: [c.caps.maxRequest + 1n] },
  { __kind: "MaxNavMoveBps", fields: [c.caps.maxNavMoveBps + 1] },
  { __kind: "StressBuffer", fields: [c.caps.stressBuffer - 1n] },
  { __kind: "MaxQueueWaitSecs", fields: [1n] },
  { __kind: "MaxReinstateAge", fields: [1n] },
  { __kind: "MaxCoverAdjustBps", fields: [c.caps.maxCoverAdjustBps + 1] },
  { __kind: "MaxCoverAdjustUntil", fields: [now + DAY] },
  { __kind: "ProductMask", fields: [c.productMask | 1n] },
  { __kind: "RiskBandMin", fields: [c.riskBandMin - 1] },
  { __kind: "RiskBandMax", fields: [c.riskBandMax + 1] },
  { __kind: "CloseDelaySecs", fields: [30n * DAY] },
  { __kind: "SettleGraceSecs", fields: [c.settleGraceSecs + 1n] },
  { __kind: "DisabledOps", fields: [0] },
  { __kind: "MaxNewCoverPerPeriod", fields: [c.caps.maxNewCoverPerPeriod + 1n] },
  { __kind: "MaxOpenProvisions", fields: [c.caps.maxOpenProvisions + 1n] },
  { __kind: "MaxHeldBps", fields: [c.maxHeldBps + 1] },
  { __kind: "MaxValueAgeSecs", fields: [c.maxValueAgeSecs + 1] },
];

export async function P2(sim: Sim) {
  const { keys: k } = sim;
  sim.reserve = 0;
  const r = await Reserve.at(sim, 0);
  const now = async () => (await r.view()).now;

  // 8 each param that can, tightened at once.
  for (const kind of tighter((await r.view()).config).map((p) => p.__kind)) await sim.ok(`8.tighten-${kind}`, "admin", async () => r.set(tighter((await r.view()).config).filter((p) => p.__kind === kind)));
  // 8 every param refused in its loosening direction.
  const tight = (await r.view()).config;
  for (const p of looser(tight, k.spareKey.address, await now())) await sim.refused(`8.loosen-${p.__kind}`, "admin", () => r.set([p]), "LooseningNeedsDelay");
  const c = tight.caps;
  for (const p of [{ __kind: "CoverageRatioBps", fields: [tight.coverageRatioBps + 1] }, { __kind: "MaxNavMoveBps", fields: [c.maxNavMoveBps - 1] }, { __kind: "StressBuffer", fields: [c.stressBuffer + 1n] }] as ReserveParam[]) {
    await sim.refused(`8.no-refresh-${p.__kind}`, "admin", () => r.set([p], { refresh: false }), "RefreshRequired");
  }
  await sim.refused("8.period-below-call", "admin", () => r.set([{ __kind: "MaxClaimPerPeriod", fields: [c.maxClaimPerCall - 1n] }]), "InvalidParameter");
  await sim.refused("8.min-above-max-request", "admin", () => r.set([{ __kind: "MinRequest", fields: [c.maxRequest + 1n] }]), "InvalidParameter");
  await sim.refused("8.empty", "admin", () => r.set([]), "InvalidParameter");

  // 9 proposals that can never be.
  const one: PendingParam = reserveParam({ __kind: "MaxTvl", fields: [c.maxTvl + 1n] });
  await sim.refused("9.nine-params", "admin", () => r.propose(loosenings(tight, pilot(sim, tight)).slice(0, 9).map(reserveParam)), "InvalidParameter");
  await sim.refused("9.wrong-target", "admin", () => r.propose([one], k.outsider.address), "InvalidParameter");
  await sim.refused("9.protocol-param-on-a-reserve", "admin", () => r.propose([{ __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [2_001] }] }]), "InvalidParameter");
  await sim.refused(
    "9.vetoer-change-bundled", "admin",
    () => r.propose([{ __kind: "RevokePauser", old: k.pauser.address }, { __kind: "Protocol", fields: [{ __kind: "FeeTakeBps", fields: [2_001] }] }], "protocol"),
    "VetoerChangeMustStandAlone",
  );
  await sim.refused("9.never-valid", "admin", () => r.propose([reserveParam({ __kind: "MaxNavMoveBps", fields: [10_001] })]), "InvalidParameter");
  await sim.refused("9.redemption-stop", "admin", () => r.propose([reserveParam({ __kind: "DisabledOps", fields: [2] })]), "InvalidParameter");
  await sim.refused("9.unsupported-feature", "admin", () => r.propose([reserveParam({ __kind: "FeatureFlags", fields: [1n] })]), "FeatureNotSupported");

  // 9, 11 proposed and vetoed by each vetoer, cancelled by the protocol admin.
  for (const by of ["pauser", "guardian1", "admin"] as const) {
    await sim.ok(`9.then-${by}-cancels`, "admin", () => r.propose([one]));
    await sim.ok(`11.by-${by}`, by, () => r.cancelChange(by));
  }

  // 9, 10 the pilot values back, at most 8 params at a time.
  await sim.ok("9.restore-0", "admin", async () => r.propose(loosenings((await r.view()).config, pilot(sim, (await r.view()).config)).slice(0, 8).map(reserveParam)));
  await sim.refused("9.while-pending", "admin", () => r.propose([one]), "AlreadyInUse");
  await sim.refused("10.early", "outsider", () => r.activate(), "ConfigChangeNotReady");
  if (!sim.isDone("10.restore-0")) await r.untilReady();
  await sim.refused("10.no-refresh", "outsider", () => r.activate("reserve", { refresh: false }), "RefreshRequired");
  await sim.ok("10.restore-0", "outsider", () => r.activate());
  await r.change("restore-1", async () => loosenings((await r.view()).config, pilot(sim, (await r.view()).config)).slice(0, 8).map(reserveParam));

  // 10 the params a proposal alone can change, away from the pilot values and back.
  await r.change("the-others", async () => [
    reserveParam({ __kind: "MutavCapitalWallet", fields: [k.spareKey.address] }), reserveParam({ __kind: "MaxQueueWaitSecs", fields: [1n] }), reserveParam({ __kind: "MaxReinstateAge", fields: [1n] }),
    reserveParam({ __kind: "MaxCoverAdjustBps", fields: [500] }), reserveParam({ __kind: "MaxCoverAdjustUntil", fields: [(await now()) + 10n * DAY] }), reserveParam({ __kind: "CloseDelaySecs", fields: [30n * DAY] }),
    reserveParam({ __kind: "SettleGraceSecs", fields: [31n * DAY] }), reserveParam({ __kind: "MaxHeldBps", fields: [100] }),
  ]);
  await r.change("value-age", () => [reserveParam({ __kind: "MaxValueAgeSecs", fields: [300] })]);
  await sim.refused("8.no-refresh-MaxValueAgeSecs", "admin", () => r.set([{ __kind: "MaxValueAgeSecs", fields: [299] }], { refresh: false }), "RefreshRequired");
  await sim.ok("8.back-at-once", "admin", async () => r.set(tightenings((await r.view()).config, pilot(sim, (await r.view()).config))));
  await r.change("back-through-the-delay", async () => loosenings((await r.view()).config, pilot(sim, (await r.view()).config)).map(reserveParam));
  await sim.check("8.pilot-values", "reserve 0 is back on the scaled pilot values", async () => isPilot(sim, (await r.view()).config));

  // 7 set_protocol_config, and the same values back through a proposal.
  const p = (await r.view()).protocol;
  const protocol = (__kind: ProtocolParam["__kind"], v: number | bigint) => ({ __kind, fields: [v] }) as ProtocolParam;
  const refusedProtocol = (id: string, params: ProtocolParam[], error: string) => sim.refused(`7.${id}`, "admin", () => setProtocol(sim, params), error);
  await refusedProtocol("loosen-fee-take", [protocol("FeeTakeBps", p.feeTakeBps + 1)], "LooseningNeedsDelay");
  await refusedProtocol("loosen-floor", [protocol("MinCoverageRatioBps", p.minCoverageRatioBps - 1)], "LooseningNeedsDelay");
  await refusedProtocol("loosen-adjust-ceiling", [protocol("MaxCoverAdjustBpsCeiling", p.maxCoverAdjustBpsCeiling + 1)], "LooseningNeedsDelay");
  await refusedProtocol("loosen-config-delay", [protocol("ConfigDelaySecs", p.configDelaySecs - 1n)], "LooseningNeedsDelay");
  await refusedProtocol("delay-over-30-days", [protocol("ConfigDelaySecs", 30n * DAY + 1n)], "InvalidParameter");
  await refusedProtocol("duplicate", [protocol("FeeTakeBps", 1_900), protocol("FeeTakeBps", 1_800)], "DuplicateParam");
  await refusedProtocol("empty", [], "InvalidParameter");
  await sim.refused("9.delay-under-60s", "admin", () => r.propose([{ __kind: "Protocol", fields: [protocol("ConfigDelaySecs", 59n)] }], "protocol"), "InvalidParameter");
  await sim.ok("7.tighten-all", "admin", () => setProtocol(sim, [protocol("FeeTakeBps", 1_900), protocol("MinCoverageRatioBps", 1_100), protocol("MaxCoverAdjustBpsCeiling", 4_900), protocol("ConfigDelaySecs", 61n)]));
  const restored = [protocol("FeeTakeBps", 2_000), protocol("MinCoverageRatioBps", 1_000), protocol("MaxCoverAdjustBpsCeiling", 5_000), protocol("ConfigDelaySecs", 60n)];
  await r.change("protocol-restored", () => restored.map((x): PendingParam => ({ __kind: "Protocol", fields: [x] })), "protocol");

  // 6 retire_product by each role that may; a draft can be retired too.
  for (const by of ["admin", "pauser", "guardian1"] as const) {
    const id = await newProduct(sim, `to-retire-${by}`, (productId) => ({ ...productV1(), productId }));
    await sim.ok(`6.by-${by}`, by, () => retireProduct(sim, by, id));
    if (by === "admin") await sim.refused("6.twice", "admin", () => retireProduct(sim, "admin", id), "InvalidParameter");
  }
  await r.exitChecks(["sandbox"]);
}
