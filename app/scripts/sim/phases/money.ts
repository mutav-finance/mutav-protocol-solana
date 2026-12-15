/** P5: fees, income and money nobody asked for, rows 39, 40 and 61 to 64. PF: the cases that need a frozen account, on a mint the runner owns. */
import type { Address, Instruction } from "@solana/kit";
import {
  findFeeReceiptPda, findIncomeReceiptPda, getBookUnsolicitedInstruction, getClassifyUnsolicitedInstruction, getContributeFeesInstruction, getReturnUnsolicitedInstruction, getSkimInstruction,
  getSweepIncomeInstruction, INCOME_KIND_BACKSTOP, INCOME_KIND_FEE, INCOME_KIND_UNSOLICITED, LOCKED_MIN_SHARES, MODE_NORMAL, MODE_UNDER_COVERED, SKIM_CLAIMS, SKIM_PENDING_DEPOSITS, SKIM_RESERVE,
  takeSplit, UnsolicitedSource, unsolicitedReceiptPda,
} from "@mutav-finance/mutav-protocol-solana";
import { DEST_PAYMENTS } from "../../../../scripts/devnet/lib/compose";
import { proposeDestination } from "../actions";
import { ataOf, balance, topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, hash32, PROGRAM, type Reserve } from "../reserve";
import type { Actor } from "../run";
import { createAta, freeze, mintTo, thaw, transferSol, transferToken } from "../token-ix";
import { adjust } from "./guarantees";

export async function payFees(r: Reserve, invoice: string, amount: bigint, o: { by?: Actor; treasury?: Address } = {}): Promise<Instruction> {
  const by = r.k[o.by ?? "operator"];
  const invoiceRefHash = await hash32(`invoice/${invoice}`);
  const [feeReceipt] = await findFeeReceiptPda({ reserveConfig: r.addresses.config, invoiceRefHash }, PROGRAM);
  const treasuryAccount = o.treasury ?? (await r.view()).config.treasuryAccount;
  return getContributeFeesInstruction({ ...r.a, operator: by, payer: r.k.rentPayer, feeReceipt, source: await ataOf(by.address, r.mint), treasuryAccount, invoiceRefHash, amount });
}
export async function sweepIncome(r: Reserve, statement: string, amount: bigint, o: { by?: Actor; period?: number } = {}): Promise<Instruction> {
  const incomeRefHash = await hash32(`statement/${statement}`);
  const [incomeReceipt] = await findIncomeReceiptPda({ reserveConfig: r.addresses.config, incomeRefHash }, PROGRAM);
  return getSweepIncomeInstruction({ ...r.a, operator: r.k[o.by ?? "operator"], payer: r.k.rentPayer, incomeReceipt, incomeRefHash, period: o.period ?? 202_612, amount });
}
export async function book(r: Reserve, ref: string, amount: bigint, kind: number): Promise<Instruction> {
  const refHash = await hash32(`booking/${ref}`);
  return getBookUnsolicitedInstruction({ ...r.a, admin: r.k.admin, payer: r.k.admin, receipt: await unsolicitedReceiptPda(r.addresses.config, refHash, PROGRAM), amount, refHash, kind });
}
export const skim = (r: Reserve, account: number, source: Address): Instruction => getSkimInstruction({ ...r.a, source, account });
export const classify = (r: Reserve, amount: bigint): Instruction => getClassifyUnsolicitedInstruction({ ...r.a, admin: r.k.admin, amount });
/** `to` left out burns surplus shares. */
export async function giveBack(r: Reserve, source: UnsolicitedSource, from: Address, amount: bigint, o: { to?: Address; mint?: Address } = {}): Promise<Instruction> {
  return getReturnUnsolicitedInstruction({ ...r.a, admin: r.k.admin, from, source, amount, refHash: await hash32(`return/${from}`), ...(o.to && { to: o.to }), ...(o.mint && { mint: o.mint }) });
}
/** Sends the settlement asset from the bank straight to one of the reserve's accounts: money nobody asked for. */
export async function sendTo(r: Reserve, to: Address, amount: bigint, what: string) {
  const bank = r.k.deployer;
  await r.sim.act(`${Number(amount) / 1e6} sent to ${what}`, "deployer", transferToken(await ataOf(bank.address, r.mint), r.mint, to, bank, amount));
}

export async function P5(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  const r = await freshReserve(sim);
  const state = async () => (await r.view()).state;
  const fee = at(1_000) + 3n;
  if (!sim.isDone("39.fee")) await topUp(sim, "operator", fee * 2n, r.mint);
  /** Sends once: the step it feeds marks it done. */
  const feed = async (step: string, to: Address, amount: bigint, what: string) => {
    if (!sim.isDone(step) && (await balance(sim, to)) < amount) await sendTo(r, to, amount, what);
  };

  // Nobody but the locked minimum holds shares: income would go to no one. A backstop still passes.
  await feed("63.backstop-without-holders", r.a.unsolicited, at(500), "the unsolicited account");
  await sim.refused("39.no-holders", "operator", () => payFees(r, "none", fee), "NoSharesOutstanding");
  await sim.refused("40.no-holders", "operator", () => sweepIncome(r, "none", 1n), "NoSharesOutstanding");
  await sim.refused("63.no-holders", "admin", () => book(r, "none", at(500), INCOME_KIND_UNSOLICITED), "NoSharesOutstanding");
  await sim.ok("63.backstop-without-holders", "admin", () => book(r, "early-backstop", at(500), INCOME_KIND_BACKSTOP));
  await r.depositInto("capital", "capital", at(20_000));

  // 39 contribute_fees.
  await sim.refused("39.zero", "operator", () => payFees(r, "zero", 0n), "InvalidParameter");
  await sim.refused("39.wrong-treasury", "operator", async () => payFees(r, "wrong", fee, { treasury: (await r.view()).config.paymentsAccount }), "InvalidTreasuryAccount");
  await sim.ok("39.fee", "operator", () => payFees(r, "1", fee));
  await sim.refused("39.same-invoice", "operator", () => payFees(r, "1", fee), "AlreadyInUse");
  await sim.check("39.take-rounds-down", "the take rounds down and the net reaches the reserve", async () => {
    const { protocol, state: s } = await r.view();
    const { take, net } = takeSplit(fee, protocol.feeTakeBps);
    return (s.feeTakeTotal === take && s.feesInTotal === net) || `take ${s.feeTakeTotal} of ${take}, net ${s.feesInTotal} of ${net}`;
  });

  // 40 sweep_income, then 62 what the statement does not name.
  await feed("40.statement", r.inbox, at(1_500), "the income inbox");
  await sim.refused("40.above-the-inbox", "operator", async () => sweepIncome(r, "big", (await balance(sim, r.inbox)) + 1n), "IncomeExceedsInbox");
  await sim.refused("40.month-13", "operator", () => sweepIncome(r, "month", 1n, { period: 202_613 }), "InvalidParameter");
  await sim.ok("40.statement", "operator", () => sweepIncome(r, "2026-12", at(1_200)));
  await sim.refused("40.same-statement", "operator", () => sweepIncome(r, "2026-12", 1n), "AlreadyInUse");
  await sim.refused("62.above-the-inbox", "admin", async () => classify(r, (await balance(sim, r.inbox)) + 1n), "IncomeExceedsInbox");
  await sim.refused("62.zero", "admin", () => classify(r, 0n), "InvalidParameter");
  await sim.ok("62.classify", "admin", async () => classify(r, await balance(sim, r.inbox)));

  // 61 skim, from all three accounts.
  await sim.refused("61.nothing", "outsider", () => skim(r, SKIM_RESERVE, r.a.reserve), "NothingToSkim");
  await sim.refused("61.unknown-account", "outsider", () => skim(r, 3, r.a.reserve), "InvalidParameter");
  await sim.refused("61.another-source", "outsider", () => skim(r, SKIM_RESERVE, r.a.claims), "InvalidParameter");
  const s = await state();
  for (const [name, account, source, tracked] of [["reserve", SKIM_RESERVE, r.a.reserve, s.brsBalance], ["pending-deposits", SKIM_PENDING_DEPOSITS, r.a.pendingDeposits, s.pendingDepositsTotal], ["claims", SKIM_CLAIMS, r.a.claims, s.claimableAssetsTotal]] as const) {
    if (!sim.isDone(`61.${name}`) && (await balance(sim, source)) === tracked) await sendTo(r, source, at(100), name);
    await sim.ok(`61.${name}`, "outsider", () => skim(r, account, source));
  }

  // 63 book_unsolicited.
  await sim.refused("63.another-kind", "admin", () => book(r, "fee", 1n, INCOME_KIND_FEE), "InvalidIncomeKind");
  await sim.refused("63.above-the-balance", "admin", async () => book(r, "big", (await balance(sim, r.a.unsolicited)) + 1n, INCOME_KIND_UNSOLICITED), "UnsolicitedExceedsBalance");
  await sim.ok("63.unsolicited", "admin", () => book(r, "gift", at(200), INCOME_KIND_UNSOLICITED));
  await sim.refused("63.same-reference", "admin", () => book(r, "gift", 1n, INCOME_KIND_UNSOLICITED), "AlreadyInUse");

  // 64 return_unsolicited, from its four sources.
  const compliance = k.compliance.address;
  const { Unsolicited, PendingRedemptionsSurplus, Foreign, Lamports } = UnsolicitedSource;
  const home = await topUp(sim, "compliance", 0n, r.mint);
  const stranger = await topUp(sim, "outsider", 0n, r.mint);
  const refusedReturn = (id: string, build: () => Promise<Instruction>, error: string) => sim.refused(`64.${id}`, "admin", build, error);
  await refusedReturn("not-to-compliance", () => giveBack(r, Unsolicited, r.a.unsolicited, 1n, { to: stranger, mint: r.mint }), "InvalidParameter");
  await refusedReturn("above-the-balance", async () => giveBack(r, Unsolicited, r.a.unsolicited, (await balance(sim, r.a.unsolicited)) + 1n, { to: home, mint: r.mint }), "UnsolicitedExceedsBalance");
  await refusedReturn("from-the-reserve", () => giveBack(r, Unsolicited, r.a.reserve, 1n, { to: home, mint: r.mint }), "InvalidReturnSource");
  await sim.ok("64.unsolicited", "admin", async () => giveBack(r, Unsolicited, r.a.unsolicited, await balance(sim, r.a.unsolicited), { to: home, mint: r.mint }));

  const shares = at(300);
  const surplus = async () => (await balance(sim, r.a.pendingRedemptions)) - (await state()).pendingRedeemShares;
  if (!sim.isDone("64.burn-shares") && (await surplus()) === 0n) await sim.act("shares sent to the redemption escrow", "capital", transferToken(await r.shareAccount("capital"), r.a.shareMint, r.a.pendingRedemptions, k.capital, shares));
  const shareHome = await topUp(sim, "compliance", 0n, r.a.shareMint);
  await refusedReturn("above-the-share-surplus", async () => giveBack(r, PendingRedemptionsSurplus, r.a.pendingRedemptions, (await surplus()) + 1n, { to: shareHome, mint: r.a.shareMint }), "UnsolicitedExceedsBalance");
  // A sliver: the compliance wallet is no holder the wind-down could redeem.
  await sim.ok("64.shares", "admin", () => giveBack(r, PendingRedemptionsSurplus, r.a.pendingRedemptions, 1_000n, { to: shareHome, mint: r.a.shareMint }));
  await refusedReturn("burn-without-a-refresh", async () => giveBack(r, PendingRedemptionsSurplus, r.a.pendingRedemptions, await surplus(), { mint: r.a.shareMint }), "RefreshRequired");
  await sim.ok("64.burn-shares", "admin", async () => [await r.refresh(), await giveBack(r, PendingRedemptionsSurplus, r.a.pendingRedemptions, await surplus(), { mint: r.a.shareMint })]);

  const foreign = k.testMint.address;
  const foreignAccount = await ataOf(r.a.vaultAuthority, foreign);
  if (!sim.isDone("64.foreign")) await sim.act("a foreign token sent to the reserve", "deployer", [await createAta(k.deployer, r.a.vaultAuthority, foreign), mintTo(foreign, foreignAccount, k.deployer, 5n)]);
  const foreignHome = await topUp(sim, "compliance", 0n, foreign);
  await refusedReturn("settlement-asset-as-foreign", () => giveBack(r, Foreign, r.inbox, 1n, { to: home, mint: r.mint }), "InvalidReturnSource");
  await sim.ok("64.foreign", "admin", () => giveBack(r, Foreign, foreignAccount, 5n, { to: foreignHome, mint: foreign }));

  const keep = await sim.rpc.getMinimumBalanceForRentExemption(0n).send();
  const spare = async () => ((await sim.account(r.a.vaultAuthority))?.lamports ?? 0n) - keep;
  if (!sim.isDone("64.lamports") && (await spare()) <= 0n) await sim.act("lamports sent to the vault authority", "deployer", transferSol(k.deployer, r.a.vaultAuthority, keep + 100_000n));
  await refusedReturn("lamports-above-the-spare", async () => giveBack(r, Lamports, r.a.vaultAuthority, (await spare()) + 1n, { to: compliance }), "UnsolicitedExceedsBalance");
  await refusedReturn("lamports-from-a-token-account", () => giveBack(r, Lamports, r.a.reserve, 1n, { to: compliance }), "InvalidReturnSource");
  await sim.ok("64.lamports", "admin", async () => giveBack(r, Lamports, r.a.vaultAuthority, await spare(), { to: compliance }));

  await r.exitChecks([]);
  await sim.check("63.sources", "the balance is exactly what each way in brought", async () => {
    const x = await state();
    const sum = x.depositedAssetsTotal + x.feesInTotal + x.incomeTotal + x.unsolicitedTotal + x.backstopTotal;
    return (sum === x.brsBalance && x.depositedAssetsTotal === LOCKED_MIN_SHARES + at(20_000)) || `${sum} in, ${x.brsBalance} held`;
  });
  await sim.check("57.no-halt", "the NAV guard did not trip on booked income", async () => !(await state()).fulfilHalted);
  await r.windDown([]);
}

export async function PF(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  const mint = k.testMint.address;
  const bank = await ataOf(k.deployer.address, mint);
  if (!sim.isDone("2.init")) await sim.act("test tokens for the bank", "deployer", [await createAta(k.deployer, k.deployer.address, mint), mintTo(mint, bank, k.deployer, at(100_000))]);
  const r = await freshReserve(sim, { mint, deposits: [["capital", at(20_000)]] });
  const set = async (what: string, account: Address, frozen: boolean) => sim.act(`${frozen ? "freeze" : "thaw"} ${what}`, "deployer", (frozen ? freeze : thaw)(account, mint, k.deployer), { tolerate: true });
  const state = async () => (await r.view()).state;
  const [g, spare] = [{ agency: "frozen", product: 2 }, { agency: "spare", product: 2 }];

  await r.newGuarantee(g, [at(5_000)]);
  await r.newGuarantee(spare, [at(1_000)]);
  await sim.ok("41.claim", "operator", () => r.fileClaim(g, { amount: at(500), notice: "frozen" }));
  await sim.ok("42.claim", "admin", () => r.approve(g, "frozen"));
  if (!sim.isDone("48.queued")) await topUp(sim, "investorA", at(1_000), mint);
  await sim.ok("48.queued", "investorA", () => r.requestDeposit("investorA", at(1_000)));
  // Twice the minimum: the filed claim already lowered what a share is worth.
  await sim.ok("52.queued", "capital", () => r.requestRedeem("capital", at(2_000)));
  if (!sim.isDone("40.inbox-frozen")) for (const to of [r.inbox, r.a.unsolicited]) if ((await balance(sim, to)) === 0n) await sendTo(r, to, at(100), "an untracked account");
  // A 10% guard: the filed claim stays inside it, the frozen reserve's NAV of 0 trips it.
  await sim.ok("8.nav-guard", "admin", () => r.set([{ __kind: "MaxNavMoveBps", fields: [1_000] }]));

  // The reserve account frozen: every gate and payment that would touch it refuses by name.
  if (!sim.isDone("14.reserve-frozen")) await set("the reserve account", r.a.reserve, true);
  const frozen = (id: string, by: Actor, build: () => Instruction | Promise<Instruction>, error = "ReserveFrozen") => sim.refused(id, by, build, error);
  await frozen("32.reserve-frozen", "operator", () => r.register({ ...g, seq: 1 }, [1n]));
  await frozen("33.reserve-frozen", "operator", () => adjust(r, spare, [at(1_000) + 1n]));
  await frozen("41.reserve-frozen-still-files", "operator", () => r.fileClaim(g, { amount: 1n, notice: "still-files" }), "ok");
  await frozen("50.reserve-frozen", "admin", () => r.fulfilDeposits(1));
  await frozen("54.reserve-frozen", "admin", () => r.fulfilRedeems(1));
  await frozen("44.reserve-frozen", "operator", () => r.pay(g, "frozen"));
  await frozen("61.reserve-frozen", "outsider", () => skim(r, SKIM_RESERVE, r.a.reserve));
  await frozen("40.reserve-frozen", "operator", () => sweepIncome(r, "frozen", 1n));
  await frozen("63.reserve-frozen", "admin", () => book(r, "frozen", 1n, INCOME_KIND_UNSOLICITED));
  await sim.ok("57.reserve-frozen", "outsider", () => r.refresh());
  await sim.check("57.frozen-counts-0", "a frozen reserve counts 0: under-covered, halted, NAV at its floor", async () => {
    const s = await state();
    return (s.mode === MODE_UNDER_COVERED && s.fulfilHalted && s.navPerShare === 1n) || `mode ${s.mode}, halted ${s.fulfilHalted}, NAV ${s.navPerShare}`;
  });
  await frozen("14.reserve-frozen", "admin", () => r.clearHalt());
  await set("the reserve account", r.a.reserve, false);
  await sim.ok("57.thawed", "outsider", () => r.refresh());
  await sim.check("57.thawed-normal", "the thawed reserve counts again", async () => (await state()).mode === MODE_NORMAL);
  await sim.ok("14.thawed", "admin", () => r.clearHalt());

  // The inbox, the unsolicited account and a proposed destination, each frozen alone.
  if (!sim.isDone("62.inbox-frozen")) await set("the income inbox", r.inbox, true);
  await frozen("40.inbox-frozen", "operator", () => sweepIncome(r, "frozen", 1n), "InvalidIncomeSource");
  await frozen("62.inbox-frozen", "admin", () => classify(r, 1n));
  await set("the income inbox", r.inbox, false);
  const home = await topUp(sim, "compliance", 0n, mint);
  if (!sim.isDone("64.unsolicited-frozen")) await set("the unsolicited account", r.a.unsolicited, true);
  await frozen("64.unsolicited-frozen", "admin", () => giveBack(r, UnsolicitedSource.Unsolicited, r.a.unsolicited, 1n, { to: home, mint }));
  await set("the unsolicited account", r.a.unsolicited, false);
  const candidate = await topUp(sim, "spareOwner", 0n, mint);
  if (!sim.isDone("28.frozen")) await set("a proposed payments account", candidate, true);
  await frozen("28.frozen", "admin", () => proposeDestination(r, DEST_PAYMENTS, candidate), "InvalidPaymentsAccount");
  await set("a proposed payments account", candidate, false);

  await sim.ok("50.thawed", "admin", () => r.fulfilDeposits(1));
  await sim.ok("51.thawed", "investorA", () => r.claimShares("investorA", 1n));
  await sim.ok("54.thawed", "admin", () => r.fulfilRedeems(1));
  await sim.ok("55.thawed", "capital", () => r.claimAssets("capital", 0n));
  await sim.ok("44.thawed", "operator", () => r.pay(g, "frozen"));
  await r.exitChecks(["frozen", "spare"]);
  await r.windDown([g, spare]);
}
