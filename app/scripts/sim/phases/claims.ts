/** P6: claims from filing to settlement, rows 41 to 47. P7: a claim that halts the fills, then claims worth the whole reserve. */
import { getSettlePayoutInstruction, INCOME_KIND_BACKSTOP, MODE_NORMAL, MODE_UNDER_COVERED, NAV_SCALE } from "@mutav-finance/mutav-protocol-solana";
import { composeCloseClaimFiling, composeCloseGuaranteeAccount, composeRecordLateSettlement, composeVetoApproval, productV1 } from "../../../../scripts/devnet/lib/compose";
import { activateWhenReady, newProduct, pause, retireProduct, unpause } from "../actions";
import { balance, topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, hash32, NONE, reserveParam, STATUS, type G, type Reserve } from "../reserve";
import type { Actor } from "../run";
import { adjust, recordEnd } from "./guarantees";
import { book, sendTo } from "./money";

const ZERO_HASH = new Uint8Array(32);

export const settle = async (r: Reserve, g: G, notice: string, o: { zero?: boolean; by?: Actor } = {}) =>
  getSettlePayoutInstruction({ ...(await r.f(g, notice)), operator: r.k[o.by ?? "operator"], settlementHash: o.zero ? ZERO_HASH : await hash32(`pix/${notice}`) });
export const lateSettlement = async (r: Reserve, g: G, notice: string, o: { zero?: boolean; by?: Actor } = {}) =>
  composeRecordLateSettlement(r.target, r.k[o.by ?? "operator"], await r.filingRef(g, notice), o.zero ? ZERO_HASH : await hash32(`pix/${notice}`));
export const veto = async (r: Reserve, g: G, notice: string, by: Actor) => composeVetoApproval(r.target, r.k[by], await r.filingRef(g, notice));
export const reclaimFiling = async (r: Reserve, g: G, notice: string) => composeCloseClaimFiling(r.target, (await r.view()).protocol.rentCollector, await r.filingRef(g, notice));
export const reclaimGuarantee = async (r: Reserve, g: G) => composeCloseGuaranteeAccount(r.target, (await r.view()).protocol.rentCollector, await r.ref(g));

export async function P6(sim: Sim) {
  const { at } = sim.amounts;
  const retired = await newProduct(sim, "to-retire", (productId) => ({ ...productV1(), productId }));
  const r = await freshReserve(sim, { productMask: 0b11n | (1n << BigInt(retired - 1)), deposits: [["capital", at(40_000)], ["investorA", at(20_000)]] });
  const state = async () => (await r.view()).state;
  const payments = (await r.view()).config.paymentsAccount;

  const main: G = { agency: "main" };
  const [short, large, ended, onRetired]: G[] = [{ agency: "short" }, { agency: "large" }, { agency: "ended" }, { agency: "retired", product: retired }];
  await r.newGuarantee(main, [at(10_000), at(17_000)]);
  await r.newGuarantee(short!, [at(2_000)]);
  await r.newGuarantee(large!, [at(100_000)]);
  await r.newGuarantee(ended!, [at(2_000)]);
  await activateWhenReady(sim, "to-retire", retired);
  await r.newGuarantee(onRetired!, [at(2_000)]);

  const file = (id: string, g: G, c: Parameters<Reserve["fileClaim"]>[1]) => sim.ok(`41.${id}`, "operator", () => r.fileClaim(g, c));
  const refusedFile = (id: string, g: G, c: Omit<Parameters<Reserve["fileClaim"]>[1], "notice">, error: string) => sim.refused(`41.${id}`, "operator", () => r.fileClaim(g, { ...c, notice: id }), error);
  const refusedPay = (id: string, g: G, notice: string, error: string, o: Parameters<Reserve["pay"]>[2] = {}) => sim.refused(`44.${id}`, "operator", () => r.pay(g, notice, o), error);

  // 41 file_claim: what it refuses.
  const first = at(2_500);
  await refusedFile("above-the-cover-left", main, { amount: at(10_000) + 1n }, "ExceedsRemainingCover");
  await refusedFile("category-not-on-the-leg", main, { amount: first, category: 3 }, "CategoryNotAllowed");
  await refusedFile("asset-not-returned", main, { amount: first, leg: 2, category: 3 }, "AssetNotReturned");
  await refusedFile("unknown-leg", main, { amount: first, leg: 5 }, "InvalidParameter");
  await refusedFile("zero", main, { amount: 0n }, "InvalidParameter");
  await sim.ok("36.ended", "operator", async () => recordEnd(r, ended!, 1, Number(await sim.chainNow()) - 86_400));
  await refusedFile("accrued-past-the-end", ended!, { amount: first / 2n }, "AccruedAfterLiabilityEnd");
  await sim.ok("8.provisions-cap", "admin", () => r.set([{ __kind: "MaxOpenProvisions", fields: [first] }]));
  await refusedFile("above-the-provisions-cap", main, { amount: first + 1n }, "OpenProvisionsCapExceeded");
  await file("first", main, { amount: first, notice: "first" });
  await sim.refused("41.same-notice", "operator", () => r.fileClaim(main, { amount: 1n, notice: "first" }), "AlreadyInUse");
  await r.change("provisions-cap-off", () => [reserveParam({ __kind: "MaxOpenProvisions", fields: [0n] })]);

  // (1) A claim inside 60 days of registration: refused without an approval, paid at once with one.
  await refusedPay("not-filed", main, "never", "ClaimNotFiled");
  await refusedPay("needs-approval", main, "first", "ClaimNeedsApproval");
  await sim.refused("43.no-approval", "pauser", () => veto(r, main, "first", "pauser"), "ClaimNotApproved");
  await sim.refused("45.not-paid", "operator", () => settle(r, main, "first"), "ClaimNotPaid");
  await sim.refused("46.live-filing", "operator", () => lateSettlement(r, main, "first"), "FilingStillOpen");
  await sim.refused("42.wrong-amount", "admin", () => r.approve(main, "first", { amount: first + 1n }), "ExpectedAmountMismatch");
  await sim.refused("42.wrong-revision", "admin", () => r.approve(main, "first", { revision: 1 }), "ClaimRevisionMismatch");
  await sim.ok("42.first", "admin", () => r.approve(main, "first"));
  await refusedPay("wrong-amount", main, "first", "ExpectedAmountMismatch", { amount: first - 1n });
  await refusedPay("another-payments-account", main, "first", "InvalidPaymentsAccount", { account: (await r.view()).config.treasuryAccount });
  const before = BigInt(await sim.once("payments-before", () => balance(sim, payments)));
  await sim.ok("44.first", "operator", () => r.pay(main, "first"));
  await sim.check("44.exact", "the payments account received exactly the provision", async () => (await balance(sim, payments)) === before + first);
  await refusedPay("twice", main, "first", "ClaimNotFiled");
  await sim.refused("42.paid", "admin", () => r.approve(main, "first"), "ClaimNotFiled");
  await sim.refused("43.paid", "pauser", () => veto(r, main, "first", "pauser"), "ClaimNotFiled");
  await sim.refused("47.paid", "admin", () => r.withdraw(main, "first"), "ClaimNotFiled");
  await sim.refused("33.earlier-payment", "operator", () => adjust(r, main, [at(10_000) + 1n, at(17_000)]), "GuaranteeHasPayments");
  await sim.refused("38.void-after-a-payment", "operator", () => r.close(main, "void"), "GuaranteeHasPayments");

  // 45, 46 settlements.
  await sim.refused("45.zero-hash", "operator", () => settle(r, main, "first", { zero: true }), "InvalidParameter");
  await sim.ok("45.first", "operator", () => settle(r, main, "first"));
  await sim.refused("45.twice", "operator", () => settle(r, main, "first"), "PayoutAlreadySettled");
  await sim.refused("46.zero-hash", "operator", () => lateSettlement(r, main, "never", { zero: true }), "InvalidParameter");
  await sim.ok("46.never-filed", "operator", () => lateSettlement(r, main, "never"));

  // (2) Above the per-call cap: refused, then approved and paid at once while the 31-day window has room.
  await file("large-call", main, { amount: at(16_000), leg: 2, notice: "large-call" });
  await refusedPay("above-the-call-cap", main, "large-call", "ClaimCallCapExceeded");
  await sim.ok("42.large-call", "admin", () => r.approve(main, "large-call"));
  await sim.ok("44.large-call", "operator", () => r.pay(main, "large-call"));

  // (3) Over the window's cap: an approved payment waits, and a veto starts the wait again.
  await file("over-the-window", main, { amount: at(5_000), notice: "over-the-window" });
  await sim.ok("42.over-1", "admin", () => r.approve(main, "over-the-window"));
  await refusedPay("approval-not-ready", main, "over-the-window", "ApprovalNotReady");
  const firstApproval = BigInt(await sim.once("first-approval", async () => (await r.filing(main, "over-the-window"))!.approvedAt));
  if (!sim.isDone("43.by-guardian")) await sim.until(firstApproval + 30n, "half the delay, before the veto");
  await sim.ok("43.by-guardian", "guardian1", () => veto(r, main, "over-the-window", "guardian1"));
  await refusedPay("vetoed", main, "over-the-window", "ClaimNeedsApproval");
  await sim.ok("42.over-2", "admin", () => r.approve(main, "over-the-window"));
  await sim.ok("43.by-pauser", "pauser", () => veto(r, main, "over-the-window", "pauser"));
  await sim.ok("42.over-3", "admin", () => r.approve(main, "over-the-window"));
  if (!sim.isDone("44.wait-restarted")) await sim.until(firstApproval + (await r.view()).protocol.configDelaySecs, "the first approval's delay, which no longer counts");
  await refusedPay("wait-restarted", main, "over-the-window", "ApprovalNotReady");
  if (!sim.isDone("44.over-the-window")) await r.untilPayable(main, "over-the-window");
  await sim.ok("44.over-the-window", "operator", () => r.pay(main, "over-the-window"));

  // (5) Withdrawn, then filed again under a new notice.
  await file("mistake", main, { amount: at(1_000), notice: "mistake" });
  await sim.refused("47.wrong-amount", "admin", () => r.withdraw(main, "mistake", { amount: at(1_000) - 1n }), "ExpectedAmountMismatch");
  await sim.refused("47.wrong-revision", "admin", () => r.withdraw(main, "mistake", { revision: 1 }), "ClaimRevisionMismatch");
  await sim.ok("47.mistake", "admin", () => r.withdraw(main, "mistake"));
  await sim.refused("42.withdrawn", "admin", () => r.approve(main, "mistake"), "ClaimNotFiled");
  await file("refiled", main, { amount: at(1_000), notice: "refiled" });

  // 6 a retired product takes no new guarantee, and its old ones still take claims. (6) A guarantee paid out in full is released.
  await sim.ok("6.with-a-guarantee", "admin", () => retireProduct(sim, "admin", retired));
  await sim.refused("32.retired-product", "operator", () => r.register({ ...onRetired!, seq: 1 }, [at(1_000)]), "ProductNotActive");
  await file("on-a-retired-product", onRetired!, { amount: at(500), notice: "on-a-retired-product" });
  await file("the-whole-cover", short!, { amount: at(2_000), notice: "the-whole-cover" });
  await sim.ok("42.three-at-once", "admin", async () => [await r.approve(main, "refiled"), await r.approve(onRetired!, "on-a-retired-product"), await r.approve(short!, "the-whole-cover")]);
  if (!sim.isDone("44.the-whole-cover")) await r.untilPayable(short!, "the-whole-cover");
  await sim.ok("44.refiled", "operator", () => r.pay(main, "refiled"));
  await sim.ok("44.on-a-retired-product", "operator", () => r.pay(onRetired!, "on-a-retired-product"));
  await sim.ok("44.the-whole-cover", "operator", () => r.pay(short!, "the-whole-cover"));
  await sim.check("44.exhausted", "the guarantee is exhausted", async () => (await r.guarantee(short!)).status === STATUS.exhausted);
  await refusedFile("exhausted", short!, { amount: 1n }, "GuaranteeNotActive");
  await sim.ok("38.released", "operator", () => r.close(short!, "released"));
  await refusedFile("closed", short!, { amount: 1n }, "GuaranteeNotActive");

  // 58, 59 nothing is reclaimed: no rent collector before P8 sets one, reclaim off after.
  const why = (await r.view()).protocol.rentCollector === NONE ? "RentCollectorNotSet" : "ReclaimDisabled";
  await sim.refused("58.not-yet", "outsider", () => reclaimFiling(r, short!, "the-whole-cover"), why);
  await sim.refused("59.not-yet", "outsider", () => reclaimGuarantee(r, short!), why);

  // (8) More than the balance: the only thing that stops an approved payment, with a frozen reserve (PF).
  await sim.ok("41.above-the-balance", "operator", async () => r.fileClaim(large!, { amount: (await state()).brsBalance + 1n, notice: "above-the-balance" }));
  await sim.ok("42.above-the-balance", "admin", () => r.approve(large!, "above-the-balance"));
  if (!sim.isDone("44.above-the-balance")) await r.untilPayable(large!, "above-the-balance");
  await refusedPay("above-the-balance", large!, "above-the-balance", "InsufficientLiquidBalance");
  await sim.ok("47.above-the-balance", "admin", () => r.withdraw(large!, "above-the-balance"));

  // (4) Filed, approved and paid while paused, under-covered and halted.
  await sim.ok("8.ratio-100-guard-1", "admin", () => r.set([{ __kind: "CoverageRatioBps", fields: [10_000] }, { __kind: "MaxNavMoveBps", fields: [100] }]));
  await sim.check("57.worst-state", "the reserve is under-covered and halted", async () => {
    const s = await state();
    return (s.mode === MODE_UNDER_COVERED && s.fulfilHalted) || `mode ${s.mode}, halted ${s.fulfilHalted}`;
  });
  await sim.ok("25.paused", "pauser", () => pause(sim, "pauser"));
  await file("paused", main, { amount: at(1_000), notice: "paused" });
  await sim.ok("42.paused", "admin", () => r.approve(main, "paused"));
  if (!sim.isDone("44.paused-under-covered-halted")) await r.untilPayable(main, "paused");
  await sim.ok("44.paused-under-covered-halted", "operator", () => r.pay(main, "paused"));
  await sim.ok("26.paused", "admin", () => unpause(sim));

  await r.exitChecks(["main", "short", "large", "ended", "retired"]);
  await r.windDown([main, short!, large!, ended!, onRetired!]);
}

export async function P7(sim: Sim) {
  const { at } = sim.amounts;
  const r = await freshReserve(sim, { caps: { maxNavMoveBps: 100 }, deposits: [["capital", at(20_000)], ["investorA", at(10_000)]] });
  const state = async () => (await r.view()).state;
  const all: G = { agency: "all" };
  // Enough cover for claims worth the whole reserve, the locked shares included.
  await r.newGuarantee(all, async () => [(await state()).brsBalance + at(1_000)]);
  if (!sim.isDone("48.queued")) await topUp(sim, "investorB", at(1_000), r.mint);
  await sim.ok("48.queued", "investorB", () => r.requestDeposit("investorB", at(1_000)));
  await sim.ok("52.queued", "investorA", () => r.requestRedeem("investorA", at(1_000)));
  await sim.refused("14.not-halted", "admin", () => r.clearHalt(), "InvalidParameter");

  // A claim of 1% and more of NAV halts both fills until the protocol admin accepts the new NAV.
  await sim.ok("41.large", "operator", () => r.fileClaim(all, { amount: at(5_000), notice: "large" }));
  await sim.ok("57.halts", "outsider", () => r.refresh());
  await sim.check("57.halted", "the refresh raised the halt", async () => (await state()).fulfilHalted);
  await sim.refused("50.halted", "admin", () => r.fulfilDeposits(1), "FulfilHalted");
  await sim.refused("54.halted", "admin", () => r.fulfilRedeems(1), "FulfilHalted");
  await sim.refused("14.nav-out-of-bounds", "admin", () => r.clearHalt({ min: 2n * NAV_SCALE, max: 3n * NAV_SCALE }), "NavOutOfBounds");
  await sim.ok("14.accepted", "admin", () => r.clearHalt());

  // Claims worth everything: no fill at all, and requests can still leave the queue.
  await sim.ok("41.everything", "operator", async () => r.fileClaim(all, { amount: r.coverage(await r.view()).netAssets, notice: "everything" }));
  await sim.ok("42.both", "admin", async () => [await r.approve(all, "large"), await r.approve(all, "everything")]);
  await sim.ok("57.underwater", "outsider", () => r.refresh());
  await sim.refused("54.underwater", "admin", () => r.fulfilRedeems(1), "UnderCovered");
  await sim.ok("14.underwater", "admin", () => r.clearHalt());
  await sim.refused("50.underwater", "admin", () => r.fulfilDeposits(1), "ReserveUnderwater");
  await sim.ok("49.underwater", "investorB", () => r.cancelDeposit("investorB", "investorB", 2n));

  // 63 MUTAV's backstop: money in, no shares out.
  const shares = BigInt(await sim.once("shares-before", async () => (await state()).sharesOutstanding));
  const backstop = at(30_000);
  if (!sim.isDone("63.backstop") && (await balance(sim, r.a.unsolicited)) < backstop) await sendTo(r, r.a.unsolicited, backstop, "the unsolicited account");
  await sim.ok("63.backstop", "admin", () => book(r, "backstop", backstop, INCOME_KIND_BACKSTOP));
  await sim.check("63.no-shares", "the backstop minted no shares", async () => (await state()).sharesOutstanding === shares);
  await sim.ok("57.recovered", "outsider", () => r.refresh());
  await sim.check("57.normal-again", "covered again, and a booked backstop does not trip the guard", async () => {
    const s = await state();
    return (s.mode === MODE_NORMAL && !s.fulfilHalted) || `mode ${s.mode}, halted ${s.fulfilHalted}`;
  });
  await sim.ok("44.large", "operator", () => r.pay(all, "large"));
  if (!sim.isDone("44.everything")) await r.untilPayable(all, "everything");
  await sim.ok("44.everything", "operator", () => r.pay(all, "everything"));
  await sim.ok("54.recovered", "admin", () => r.fulfilRedeems(1));
  await sim.ok("55.recovered", "investorA", () => r.claimAssets("investorA", 0n));
  await r.exitChecks(["all"]);
  await r.windDown([all]);
}
