/** P4: guarantees, rows 31 to 38 and 12. The coverage gate stops new cover at exactly the limit, for registrations and adjustments. */
import {
  adjustmentPda, getAmendRefsInstruction, getCancelCoverAdjustmentInstruction, getRecordLiabilityEndInstruction, getSetAgencyExposureLimitInstruction, MODE_NORMAL, MODE_UNDER_COVERED,
} from "@mutav-finance/mutav-protocol-solana";
import { composeAdjustCover, composeFinalizeCoverAdjustment, productV1 } from "../../../../scripts/devnet/lib/compose";
import { activateWhenReady, newProduct, NO_ADJUSTMENTS } from "../actions";
import { BRS } from "../amounts";
import { topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, hash32, PROGRAM, reserveParam, STATUS, type G, type Reserve } from "../reserve";
import type { Actor } from "../run";

const DAY = 86_400n;
const END = { returned: 1, guarantorNotice: 2 } as const;

/** Every bit of `product_mask` up to and including the products given. */
const maskOf = (...products: number[]) => products.reduce((m, p) => m | (1n << BigInt(p - 1)), 0n);

export const adjust = async (r: Reserve, g: G, covers: bigint[], by: Actor = "operator") =>
  composeAdjustCover(r.target, { operator: r.k[by], payer: r.k.rentPayer }, await r.ref(g), [0, 1, 2, 3].map((i) => covers[i] ?? 0n), await hash32(`adjusted/${g.agency}`));
export const finalizeAdjustment = async (r: Reserve, g: G) => composeFinalizeCoverAdjustment(r.target, await r.ref(g), r.k.rentPayer.address);
export async function cancelAdjustment(r: Reserve, g: G, by: Actor) {
  const a = await r.g(g);
  return getCancelCoverAdjustmentInstruction({ ...a, authority: r.k[by], pending: await adjustmentPda(a.guarantee, PROGRAM), payer: r.k.rentPayer.address });
}
export const recordEnd = async (r: Reserve, g: G, reason: number, ts: number, by: Actor = "operator") => getRecordLiabilityEndInstruction({ ...(await r.g(g)), operator: r.k[by], reason, ts });
export async function amend(r: Reserve, g: G, o: { expected?: Uint8Array; reason?: number; by?: Actor } = {}) {
  return getAmendRefsInstruction({ ...(await r.g(g)), operator: r.k[o.by ?? "operator"], expectedRefsRoot: o.expected ?? (await r.refsRoot(g)), newRefsRoot: await hash32(`amended/${g.agency}`), reason: o.reason ?? 1 });
}
const setExposure = async (r: Reserve, agency: string, limit: bigint) => {
  const { agencyKey, book } = await r.g({ agency });
  return getSetAgencyExposureLimitInstruction({ ...r.a, admin: r.k.admin, agencyKey, book, limit });
};

export async function P4(sim: Sim) {
  const { at, caps } = sim.amounts;
  const draft = await newProduct(sim, "draft", (productId) => ({ ...productV1(), productId }));
  const rigid = await newProduct(sim, "no-adjustments", (productId) => ({ ...productV1(), productId, ...NO_ADJUSTMENTS }));
  // Product 1 is active but off the mask.
  const r = await freshReserve(sim, { productMask: maskOf(2, draft, rigid), riskBandMax: 100, deposits: [["capital", at(20_000)], ["investorA", at(10_000)]] });
  const small = at(1_000);
  const state = async () => (await r.view()).state;
  const fast = (agency: string): G => ({ agency, product: 2 });

  // 31 open_agency_book.
  await sim.refused("31.payer-is-the-operator", "operator", () => r.openBook("x", "operator", { payer: "operator" }), "InvalidParameter");
  await sim.refused("31.zero-key", "operator", () => r.openBook("x", "operator", { key: new Uint8Array(16) }), "InvalidParameter");
  await sim.ok("31.x", "operator", () => r.openBook("x"));
  await sim.refused("31.twice", "operator", () => r.openBook("x"), "AlreadyInUse");

  // 32 register_guarantee: every refusal before the ones that need a full reserve.
  const x = fast("x");
  const register = (id: string, g: G, covers: bigint[], error: string, o: { riskBand?: number } = {}) => sim.refused(`32.${id}`, "operator", () => r.register(g, covers, "operator", o), error);
  await register("wrong-sequence", { ...x, seq: 1 }, [small], "AgencySeqMismatch");
  await register("draft-product", { agency: "x", product: draft }, [small], "ProductNotActive");
  await register("product-off-the-mask", { agency: "x", product: 1 }, [small], "NotEligible");
  await register("risk-band", x, [small], "NotEligible", { riskBand: 101 });
  await register("unused-leg", x, [small, 0n, 1n], "InvalidParameter");
  await register("no-cover", x, [0n, 0n], "InvalidParameter");
  await register("above-the-guarantee-cap", x, [caps.maxCoverPerGuarantee as bigint, 1n], "GuaranteeCapExceeded");

  // 12 the agency's exposure limit: one unit over, then exactly it.
  const limit = at(5_000);
  await sim.ok("12.first-limit", "admin", () => setExposure(r, "x", limit));
  await register("above-the-exposure-limit", x, [limit + 1n], "AgencyExposureLimitExceeded");
  await sim.ok("32.x", "operator", () => r.register(x, [limit]));
  await sim.refused("12.raise", "admin", () => setExposure(r, "x", limit + 1n), "LooseningNeedsDelay");
  await sim.refused("12.off", "admin", () => setExposure(r, "x", 0n), "LooseningNeedsDelay");
  await sim.ok("12.below-the-exposure", "admin", () => setExposure(r, "x", limit - 1n));
  await register("limit-below-the-exposure", { ...x, seq: 1 }, [1n], "AgencyExposureLimitExceeded");
  await r.change("exposure-limit", async () => [{ __kind: "AgencyExposureLimit", agencyKey: await r.agencyKey("x"), limit: 0n }]);

  // 32 the 31-day budget counts whole BRS: one over, then exactly it. Raised again through the delay.
  const used = async () => BigInt((await state()).newCoverDayBuckets.reduce((t, b) => t + b, 0)) * BRS;
  await sim.ok("31.y", "operator", () => r.openBook("y"));
  await sim.ok("8.budget", "admin", async () => r.set([{ __kind: "MaxNewCoverPerPeriod", fields: [(await used()) + at(2_000)] }]));
  await register("above-the-budget", fast("y"), [at(2_000) + 1n], "NewCoverBudgetExceeded");
  await sim.ok("32.y", "operator", () => r.register(fast("y"), [at(2_000)]));
  await activateWhenReady(sim, "no-adjustments", rigid);
  const stiff: G = { agency: "stiff", product: rigid };
  await r.change("budget-back", () => [reserveParam({ __kind: "MaxNewCoverPerPeriod", fields: [sim.amounts.newCoverBudget] })]);
  await r.newGuarantee(stiff, [small]);

  // 33 adjust_cover. The cap is off, then undated, then usable.
  const adjusted = fast("adjusted");
  await r.newGuarantee(adjusted, [at(10_000)]);
  const up = (bps: bigint, extra = 0n) => [at(10_000) + (at(10_000) * bps) / 10_000n + extra];
  const refusedAdjust = (id: string, g: G, covers: bigint[], error: string) => sim.refused(`33.${id}`, "operator", () => adjust(r, g, covers), error);
  await refusedAdjust("cap-0", adjusted, up(100n), "CoverAdjustmentOff");
  await r.change("adjustment-cap", () => [reserveParam({ __kind: "MaxCoverAdjustBps", fields: [500] })]);
  await refusedAdjust("cap-undated", adjusted, up(100n), "CoverAdjustmentCapExpired");
  await r.change("adjustment-date", async () => [reserveParam({ __kind: "MaxCoverAdjustUntil", fields: [(await r.view()).now + 6n * DAY] })]);
  await refusedAdjust("step-over-the-cap", adjusted, up(500n, 1n), "CoverAdjustmentOutOfBounds");
  await refusedAdjust("no-rise", adjusted, up(0n), "CoverAdjustmentOutOfBounds");
  await refusedAdjust("product-without-adjustments", stiff, [small + 1n], "CoverAdjustmentOff");
  await sim.ok("41.open-claim", "operator", () => r.fileClaim(adjusted, { amount: small, notice: "open" }));
  await refusedAdjust("open-claim", adjusted, up(500n), "OpenClaims");
  await sim.refused("38.open-claim", "operator", () => r.close(adjusted, "void"), "OpenClaims");
  await sim.ok("47.open-claim", "admin", () => r.withdraw(adjusted, "open"));
  // 35 proposed and cancelled by each of the three who may; 34 refuses before the product's day.
  for (const by of ["operator", "pauser", "guardian1"] as const) {
    await sim.ok(`33.then-${by}-cancels`, "operator", () => adjust(r, adjusted, up(500n)));
    if (by === "operator") {
      // The pending record exists already, so account creation fails before the program's own AdjustmentPending.
      await refusedAdjust("already-pending", adjusted, up(500n), "AlreadyInUse");
      await sim.refused("34.at-once", "outsider", () => finalizeAdjustment(r, adjusted), "AdjustmentNotReady");
      await sim.refused("37.adjustment-pending", "operator", () => amend(r, adjusted), "AdjustmentPending");
      await sim.refused("38.adjustment-not-passed", "operator", () => r.close(adjusted, "void"), "AdjustmentPending");
    }
    await sim.ok(`35.by-${by}`, by, () => cancelAdjustment(r, adjusted, by));
  }
  await sim.refused("35.nothing-pending", "operator", () => cancelAdjustment(r, adjusted, "operator"), "AccountNotInitialized");

  // 37 amend_refs.
  await sim.refused("37.stale-root", "operator", async () => amend(r, adjusted, { expected: await hash32("another") }), "RefsRootMismatch");
  for (const reason of [0, 5]) await sim.refused(`37.reason-${reason}`, "operator", () => amend(r, adjusted, { reason }), "InvalidParameter");
  await sim.ok("37.amend", "operator", () => amend(r, adjusted));

  // 36 record_liability_end: the end only moves earlier; a guarantor's notice runs 120 s on product 2.
  const ending = fast("ending");
  await r.newGuarantee(ending, [small]);
  const now = async () => Number(await sim.chainNow());
  await sim.refused("36.unknown-reason", "operator", async () => recordEnd(r, ending, 3, await now()), "InvalidParameter");
  await sim.refused("36.future-date", "operator", async () => recordEnd(r, ending, END.returned, (await now()) + 3_600), "InvalidParameter");
  await sim.refused("36.zero-date", "operator", () => recordEnd(r, ending, END.returned, 0), "InvalidParameter");
  await sim.ok("36.notice", "operator", () => recordEnd(r, ending, END.guarantorNotice, 0));
  await sim.check("36.ending", "the guarantee is ENDING until the notice runs out", async () => (await r.guarantee(ending)).status === STATUS.ending);
  if (!sim.isDone("36.notice-ran-out")) await sim.until(BigInt((await r.guarantee(ending)).liabilityEndTs), "the guarantor's notice");
  await sim.ok("36.notice-ran-out", "operator", () => recordEnd(r, ending, END.guarantorNotice, 0));
  await sim.check("36.ended", "a later record does not move the end, and the guarantee is ENDED", async () => (await r.guarantee(ending)).status === STATUS.ended);
  const earlier = Number(await sim.once("earlier-end", async () => (await now()) - 7_200));
  await sim.ok("36.earlier", "operator", () => recordEnd(r, ending, END.returned, earlier));
  await sim.check("36.moved-earlier", "an earlier end replaces it", async () => (await r.guarantee(ending)).liabilityEndTs === earlier);
  await sim.refused("38.tail-open", "operator", () => r.close(ending, "released"), "ClaimsTailOpen");

  // 38 close_guarantee.
  await sim.refused("38.released-while-active", "operator", () => r.close(stiff, "released"), "InvalidGuaranteeStatus");
  await sim.ok("38.void", "operator", () => r.close(stiff, "void"));
  await sim.refused("37.closed", "operator", () => amend(r, stiff), "InvalidGuaranteeStatus");
  await sim.ok("33.to-close", "operator", () => adjust(r, fast("y"), [at(2_000) + (at(2_000) * 500n) / 10_000n]));
  await sim.ok("38.with-its-adjustment", "operator", () => r.close(fast("y"), "void", "operator", { withPending: true }));

  // Queued before the reserve is full: a deposit and a redemption.
  if (!sim.isDone("48.queued")) await topUp(sim, "investorB", at(1_000), r.mint);
  await sim.ok("48.queued", "investorB", () => r.requestDeposit("investorB", at(1_000)));
  await sim.ok("52.queued", "investorA", async () => r.requestRedeem("investorA", (await r.sharesOf("investorA")) / 2n));

  // 32 the coverage gate: one unit over the limit, then exactly met. Then no adjustment and no redemption fits either.
  const full = fast("full");
  await sim.ok("31.full", "operator", () => r.openBook("full"));
  await sim.refused("32.coverage-one-over", "operator", async () => r.register(full, [r.maxNewCover(await r.view()) + 1n]), "InsufficientFreeCapital");
  await sim.ok("32.coverage-exactly-met", "operator", async () => r.register(full, [r.maxNewCover(await r.view())]));
  await sim.check("32.no-free-capital", "coverage required equals the stable assets", async () => r.coverage(await r.view()).freeCapital === 0n || String(r.coverage(await r.view()).freeCapital));
  await refusedAdjust("coverage-limit", adjusted, up(500n), "InsufficientFreeCapital");
  await sim.refused("54.no-free-capital", "admin", () => r.fulfilRedeems(1), "InsufficientFreeCapital");

  // Under-covered by raising the ratio to 100%, and back through the delay.
  await sim.ok("8.ratio-100", "admin", () => r.set([{ __kind: "CoverageRatioBps", fields: [10_000] }]));
  await sim.check("57.under-covered", "the mode flips to under-covered", async () => (await state()).mode === MODE_UNDER_COVERED);
  await sim.refused("32.under-covered", "operator", () => r.register({ ...x, seq: 1 }, [1n]), "UnderCovered");
  await refusedAdjust("under-covered", adjusted, up(500n), "UnderCovered");
  await sim.refused("54.under-covered", "admin", () => r.fulfilRedeems(1), "UnderCovered");
  await sim.ok("50.under-covered", "admin", () => r.fulfilDeposits(1));
  await sim.ok("51.under-covered", "investorB", () => r.claimShares("investorB", 2n));
  await r.change("ratio-back", () => [reserveParam({ __kind: "CoverageRatioBps", fields: [2_500] })]);
  await sim.ok("57.mode-back", "outsider", () => r.refresh());
  await sim.check("57.normal", "the mode flips back", async () => (await state()).mode === MODE_NORMAL);
  await sim.ok("53.queued", "investorA", () => r.cancelRedeem("investorA", "investorA", 0n));

  await r.exitChecks(["x", "y", "stiff", "adjusted", "ending", "full"]);
  await r.windDown([x, fast("y"), stiff, adjusted, ending, full]);
}
