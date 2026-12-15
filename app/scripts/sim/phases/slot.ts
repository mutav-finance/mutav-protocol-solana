/**
 * P9: the external holdings slot (ADRs 0041, 0043), rows 65 to 70 and what
 * changes in the gates once a reserve has one. No instruction removes a slot,
 * so it lives on its own reserve. The bounds are test values, not proposals.
 */
import type { Address } from "@solana/kit";
import { assetsFor, countedPar, EXTERNAL_RAISE_PENDING, settlementFloor, UnsolicitedSource, type ExternalBounds, type PendingParam } from "@mutav-finance/mutav-protocol-solana";
import { composeAddExternalSlot, composeMarkDownExternal, composeMoveToCustody, composePostExternalValue, composeReturnFromCustody, composeSetExternalBounds, DEST_CUSTODY } from "../../../../scripts/devnet/lib/compose";
import { cancelDestination, installDestination, pause, proposeDestination, unpause } from "../actions";
import { topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, hash32, largest, NONE, protocolConfig, reserveParam, type G, type View } from "../reserve";
import type { Actor } from "../run";
import { approveDelegate, revokeDelegate } from "../token-ix";
import { giveBack } from "./money";

const INERT: ExternalBounds = { capBps: 0, haircutBps: 0, maxAgeSecs: 0, raisePeriodSecs: 0, maxRaisePerPeriod: 0n };
const MAX_AGE = 300;
const RAISE_PERIOD = 120;

export async function P9(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  // A ratio of 100%, so one more guarantee can bring the reserve to the edge of its coverage.
  const r = await freshReserve(sim, { coverageRatioBps: 10_000, deposits: [["capital", at(100_000)]] });
  const main: G = { agency: "main" };
  await r.newGuarantee(main, [at(40_000)]);
  if (!sim.isDone("48.waiting")) await topUp(sim, "investorB", at(2_000), r.mint);
  await sim.ok("48.waiting", "investorB", () => r.requestDeposit("investorB", at(1_000)));

  const slot = async () => (await r.view()).slot!;
  const boundsOf = async (): Promise<ExternalBounds> => {
    const { capBps, haircutBps, maxAgeSecs, raisePeriodSecs, maxRaisePerPeriod } = await slot();
    return { capBps, haircutBps, maxAgeSecs, raisePeriodSecs, maxRaisePerPeriod };
  };
  const netAssets = async () => r.coverage(await r.view()).netAssets;
  const custody = await topUp(sim, "custodian", 0n, r.mint);
  const move = (amount: bigint, account: Address = custody) => composeMoveToCustody(r.target, k.admin, { ...r.asset, custodyAccount: account, amount });
  const bring = (amount: bigint, by: Actor = "custodian", account: Address = custody) => composeReturnFromCustody(r.target, k[by], { ...r.asset, custodyAccount: account, amount });
  const post = async (loss: bigint) => composePostExternalValue(r.target, k.admin, loss, await hash32("attestation"));
  const markDown = (by: Actor, bps: number) => composeMarkDownExternal(r.target, k[by], bps);
  const setBounds = (b: ExternalBounds) => composeSetExternalBounds(r.target, k.admin, b);
  const refusedMove = (id: string, amount: bigint | (() => Promise<bigint>), error: string) => sim.refused(`67.${id}`, "admin", async () => move(typeof amount === "bigint" ? amount : await amount()), error);
  /** The waiting deposit, tried against every state of the slot. `"ok"`: it would fill, and is left waiting. */
  const fill = (id: string, result: string) => sim.refused(`50.${id}`, "admin", () => r.fulfilDeposits(1), result);
  /** A zero loss restarts the value's age, so what follows does not depend on how long the waits took. */
  const confirm = (id: string) => sim.ok(`69.confirm-${id}`, "admin", () => post(0n));

  // 65 the slot: inert, permanent, and from here on every gate needs it.
  const net = BigInt(await sim.once("net-before", netAssets));
  await sim.ok("65.add", "admin", () => composeAddExternalSlot(r.target, k.admin));
  await sim.check("65.inert", "a new slot moves neither NAV nor coverage", async () => (await netAssets()) === net);
  await sim.refused("65.twice", "admin", () => composeAddExternalSlot(r.target, k.admin), "AlreadyInUse");
  await sim.refused("57.slot-missing", "outsider", () => r.refresh(0), "AssetSlotMismatch");
  const foreign = k.testMint.address;
  const foreignHome = await topUp(sim, "compliance", 0n, foreign);
  await sim.refused("64.foreign-with-a-slot", "admin", () => giveBack(r, UnsolicitedSource.Foreign, r.inbox, 1n, { to: foreignHome, mint: foreign }), "FeatureNotSupported");

  // 28 kind 5: who may never own the custody account.
  const refusedCustody = (id: string, account: Address, error = "InvalidCustodyAccount") => sim.refused(`28.custody-${id}`, "admin", () => proposeDestination(r, DEST_CUSTODY, account), error);
  await sim.refused("28.custody-without-the-slot", "admin", () => proposeDestination(r, DEST_CUSTODY, custody, { slot: false }), "AssetSlotMismatch");
  for (const who of ["admin", "operator", "capital", "pauser", "guardian1"] as const) await refusedCustody(`of-${who}`, await topUp(sim, who, 0n, r.mint));
  await refusedCustody("is-the-treasury", (await r.view()).config.treasuryAccount);
  if (!sim.isDone("28.custody-with-a-delegate")) await sim.act("the custody account gets a delegate", "custodian", approveDelegate(custody, k.outsider.address, k.custodian));
  await refusedCustody("with-a-delegate", custody);
  await sim.act("and loses it", "custodian", revokeDelegate(custody, k.custodian));
  await refusedCustody("wrong-mint", await topUp(sim, "custodian", 0n, foreign), "InvalidMint");
  await refusedMove("no-custody-account", at(1_000), "InvalidCustodyAccount");
  await sim.ok("28.custody-vetoed", "admin", () => proposeDestination(r, DEST_CUSTODY, custody));
  await sim.ok("30.custody-vetoed", "guardian1", () => cancelDestination(r, DEST_CUSTODY, "guardian1"));
  await installDestination(r, "custody", DEST_CUSTODY, custody);
  await refusedMove("no-bounds", at(1_000), "ExternalValueStale");

  // 66 the bounds only open through the delay. A first opening holds deposit fills back, and a veto lets them go.
  const open: ExternalBounds = { capBps: 4_000, haircutBps: 1_000, maxAgeSecs: MAX_AGE, raisePeriodSecs: RAISE_PERIOD, maxRaisePerPeriod: at(1_000) };
  const opening = (b: ExternalBounds): PendingParam[] => [{ __kind: "ExternalBounds", fields: [b] }, reserveParam({ __kind: "MaxHeldBps", fields: [3_000] }), reserveParam({ __kind: "MaxValueAgeSecs", fields: [MAX_AGE] })];
  await sim.refused("66.haircut-above-100", "admin", () => setBounds({ ...INERT, haircutBps: 10_001 }), "InvalidParameter");
  await sim.refused("66.from-inert", "admin", () => setBounds(open), "LooseningNeedsDelay");
  await fill("inert-slot", "ok");
  await sim.ok("9.opening-vetoed", "admin", () => r.propose(opening(open)));
  await fill("first-opening-pending", "ExternalRaisePending");
  await sim.refused("11.without-the-slot", "pauser", () => r.cancelChange("pauser", "reserve", { slot: false }), "AssetSlotMismatch");
  await sim.ok("11.opening-vetoed", "pauser", () => r.cancelChange("pauser"));
  const flagClear = (id: string) => sim.check(`11.flag-clear-${id}`, "no raise is pending", async () => ((await slot()).flags & EXTERNAL_RAISE_PENDING) === 0);
  await flagClear("after-a-veto");
  await fill("after-the-veto", "ok");
  await r.change("opening", () => opening(open));
  await flagClear("after-an-activation");
  const looser: [string, Partial<ExternalBounds>][] = [["cap", { capBps: 4_001 }], ["haircut", { haircutBps: 999 }], ["age", { maxAgeSecs: MAX_AGE + 1 }], ["raise-period", { raisePeriodSecs: RAISE_PERIOD - 1 }], ["raise-limit", { maxRaisePerPeriod: at(1_000) + 1n }]];
  for (const [id, change] of looser) await sim.refused(`66.loosen-${id}`, "admin", () => setBounds({ ...open, ...change }), "LooseningNeedsDelay");

  // 67 move_to_custody: every refusal, each limit one unit over and exactly met, then a move that leaves NAV alone.
  await refusedMove("zero", 0n, "InvalidParameter");
  await sim.ok("25.before-a-move", "pauser", () => pause(sim, "pauser"));
  await refusedMove("paused", at(1_000), "Paused");
  await sim.ok("26.before-a-move", "admin", () => unpause(sim));
  await refusedMove("one-below-the-floor", async () => floorRoom(await r.view()) + 1n, "SettlementFloorBreached");
  await refusedMove("exactly-the-floor", async () => floorRoom(await r.view()), "ok");
  await sim.ok("66.tighten-the-cap", "admin", () => setBounds({ ...open, capBps: 2_000 }));
  await refusedMove("one-over-the-cap", async () => capRoom(await r.view()) + 1n, "ExternalCapExceeded");
  await refusedMove("exactly-the-cap", async () => capRoom(await r.view()), "ok");
  const edge: G = { agency: "edge" };
  await r.newGuarantee(edge, async () => [r.maxNewCover(await r.view())]);
  await refusedMove("under-covered-after-the-haircut", at(5_000), "UnderCovered");
  await sim.ok("38.edge", "operator", () => r.close(edge, "void"));
  await sim.ok("67.move", "admin", () => move(at(10_000)));
  await sim.check("67.nav-unchanged", "the move left NAV where it was", async () => (await netAssets()) === net || `${await netAssets()}, was ${net}`);
  await fill("fully-counted", "ok");

  // 50, 67 a stale value: no deposit fill and no move; redemptions still fill, and a confirmation makes it count again.
  if (!sim.isDone("50.stale")) await sim.until((await slot()).postedAt + BigInt(MAX_AGE) + 1n, "the posted value to go stale");
  await fill("stale", "ExternalValueStale");
  await refusedMove("stale", at(1_000), "ExternalValueStale");
  await sim.ok("52.while-stale", "capital", () => r.requestRedeem("capital", at(2_000)));
  await sim.ok("54.while-stale", "admin", () => r.fulfilRedeems(1));
  await sim.ok("55.while-stale", "capital", () => r.claimAssets("capital", 0n));
  await confirm("after-stale");
  await fill("confirmed", "ok");

  // 70 the markdown only rises at once, by each of the three; lowering it waits, and names the one it lowers.
  await sim.refused("70.not-higher", "pauser", () => markDown("pauser", 0), "InvalidParameter");
  await sim.refused("70.above-100", "pauser", () => markDown("pauser", 10_001), "InvalidParameter");
  await sim.ok("70.by-pauser", "pauser", () => markDown("pauser", 1_000));
  await sim.refused("70.equal", "guardian1", () => markDown("guardian1", 1_000), "InvalidParameter");
  await fill("marked-down", "ExternalMarkedDown");
  await refusedMove("marked-down", at(1_000), "ExternalMarkedDown");
  await sim.ok("70.by-guardian", "guardian1", () => markDown("guardian1", 2_000));
  await sim.ok("70.by-protocol-admin", "admin", () => markDown("admin", 3_000));
  await sim.ok("9.lower-the-markdown", "admin", () => r.propose([{ __kind: "ExternalMarkdown", from: 3_000, to: 0 }]));
  await fill("lowering-pending", "ExternalRaisePending");
  await sim.ok("70.newer", "guardian1", () => markDown("guardian1", 3_500));
  if (!sim.isDone("10.markdown-changed")) await r.untilReady();
  await sim.refused("10.markdown-changed", "outsider", () => r.activate(), "ExternalMarkdownChanged");
  await sim.ok("11.markdown-changed", "admin", () => r.cancelChange("admin"));
  await r.change("markdown-lowered", () => [{ __kind: "ExternalMarkdown", from: 3_500, to: 0 }]);
  await flagClear("after-the-lowering");

  // 50 over its cap, and a reserve that counts no external value.
  await confirm("before-the-cap");
  await sim.ok("66.cap-below-the-value", "admin", async () => setBounds({ ...(await boundsOf()), capBps: 100 }));
  await fill("over-the-cap", "ExternalCapExceeded");
  await sim.ok("8.value-age-0", "admin", () => r.set([{ __kind: "MaxValueAgeSecs", fields: [0] }]));
  await fill("reserve-age-0", "ExternalValueStale");

  // 9, 10 gains: within the limit of the window, one over it, and two across its edge (a known limitation).
  const gain = async (amount: bigint): Promise<PendingParam> => ({ __kind: "ExternalGain", amount, attestationHash: await hash32("gain") });
  await sim.refused("9.gain-over-the-limit", "admin", async () => r.propose([await gain(at(1_000) + 1n)]), "ExternalRaiseLimitExceeded");
  const value = BigInt(await sim.once("value-before-the-gain", async () => (await slot()).value));
  await sim.ok("9.gain", "admin", async () => r.propose([{ __kind: "ExternalBounds", fields: [{ ...open, capBps: 2_000 }] }, reserveParam({ __kind: "MaxValueAgeSecs", fields: [MAX_AGE] }), await gain(at(500))]));
  await fill("gain-pending", "ExternalRaisePending");
  if (!sim.isDone("10.gain")) await r.untilReady();
  await sim.ok("10.gain", "outsider", () => r.activate());
  await sim.check("10.gain-booked", "the gain is booked and counted", async () => (await slot()).value === value + at(500));
  if (!sim.isDone("9.next-window")) await sim.until((await slot()).raiseWindowStart + BigInt(RAISE_PERIOD), "the raise window to end");
  await r.change("next-window", async () => [await gain(at(1_000))]);
  await sim.ok("69.loss", "admin", () => post(at(300)));
  await sim.check("69.loss-booked", "the loss is booked at once", async () => (await slot()).value === value + at(1_200) || String((await slot()).value));
  await sim.ok("50.waiting", "admin", () => r.fulfilDeposits(1));
  await sim.ok("51.waiting", "investorB", () => r.claimShares("investorB", 1n));

  // 54 a redemption one unit of shares over the settlement floor, then the most that fits. A claim payment goes below it.
  const mostShares = async () => {
    const v = await r.view();
    const { liquidBudget, netAssets: n } = r.coverage(v);
    return largest((x) => assetsFor(x, v.state.sharesOutstanding, n) <= liquidBudget, v.state.sharesOutstanding);
  };
  await confirm("before-the-floor");
  await sim.ok("52.over-the-floor", "capital", async () => r.requestRedeem("capital", (await mostShares()) + 1n));
  await sim.refused("54.over-the-floor", "admin", () => r.fulfilRedeems(1), "InsufficientLiquidBalance");
  await sim.ok("53.over-the-floor", "capital", () => r.cancelRedeem("capital", "capital", 1n));
  await sim.ok("52.exactly-the-floor", "capital", async () => r.requestRedeem("capital", await mostShares()));
  await sim.ok("54.exactly-the-floor", "admin", () => r.fulfilRedeems(1));
  await sim.ok("55.exactly-the-floor", "capital", () => r.claimAssets("capital", 2n));
  // The fill kept the floor of the total before it, so the balance is above the floor of what is left: raise the floor up to the balance.
  await sim.ok("8.floor-up-to-the-balance", "admin", async () => {
    const { state, slot: x } = await r.view();
    const total = state.brsBalance + x!.value;
    return r.set([{ __kind: "MaxHeldBps", fields: [Number((x!.value * 10_000n + total - 1n) / total)] }]);
  });
  await sim.check("8.at-the-floor", "the balance is at the settlement floor, within a basis point", async () => {
    const v = await r.view();
    const room = floorRoom(v);
    return (room >= 0n && room * 10_000n <= v.state.brsBalance + v.slot!.value) || `${room} above it`;
  });
  await sim.ok("41.below-the-floor", "operator", () => r.fileClaim(main, { amount: at(2_000), notice: "below-the-floor" }));
  await sim.ok("42.below-the-floor", "admin", () => r.approve(main, "below-the-floor"));
  await sim.ok("44.below-the-floor", "operator", () => r.pay(main, "below-the-floor"));
  await sim.check("44.paid-below-the-floor", "the claim payment took the balance below the settlement floor", async () => floorRoom(await r.view()) < 0n);

  // 68 return_from_custody: paused and marked down, then more than is booked.
  await sim.refused("68.zero", "custodian", () => bring(0n), "InvalidParameter");
  await sim.refused("68.wrong-authority", "outsider", () => bring(1n, "outsider"), "TokenOwnerMismatch");
  const other = await topUp(sim, "outsider", 0n, r.mint);
  await sim.refused("68.another-account", "outsider", () => bring(1n, "outsider", other), "InvalidCustodyAccount");
  await sim.ok("70.before-a-return", "pauser", () => markDown("pauser", 100));
  await sim.ok("25.before-a-return", "pauser", () => pause(sim, "pauser"));
  await sim.ok("68.partial", "custodian", () => bring(at(2_000)));
  await sim.ok("26.before-a-return", "admin", () => unpause(sim));
  // 69 a loss above the value floors it at 0, and an empty slot holds no fill back.
  await sim.ok("69.write-off", "admin", async () => post((await slot()).value + 1n));
  await sim.check("69.floors-at-0", "the value is 0", async () => (await slot()).value === 0n);
  if (!sim.isDone("48.written-off")) await topUp(sim, "investorB", at(1_000), r.mint);
  await sim.ok("48.written-off", "investorB", () => r.requestDeposit("investorB", at(1_000)));
  await fill("written-off", "ok");
  await sim.ok("49.written-off", "investorB", () => r.cancelDeposit("investorB", "investorB", 2n));
  const low = BigInt(await sim.once("net-after-the-write-off", netAssets));
  await sim.ok("68.above-the-booked-value", "custodian", () => bring(at(5_000)));
  await sim.check("68.nav-rises", "a return above the booked value raises NAV at once (a known limitation)", async () => (await netAssets()) === low + at(5_000));

  // 67 the custody owner becomes a guardian: nothing more goes out, and the money still comes back.
  const seat = (await sim.once("third-seat", async () => (await protocolConfig(sim)).guardians[2] ?? NONE)) as Address;
  const guardian = (key: Address, old: Address): PendingParam[] => [{ __kind: "Guardian", slot: 2, key, old }];
  await r.change("custodian-is-a-guardian", () => guardian(k.custodian.address, seat), "protocol");
  await refusedMove("custody-owner-is-a-guardian", at(1_000), "InvalidCustodyAccount");
  await sim.ok("68.by-a-guardian", "custodian", () => bring(at(1_000)));
  await r.change("custodian-is-no-guardian", () => guardian(seat, k.custodian.address), "protocol");

  await r.exitChecks(["main", "edge"]);
  await r.windDown([main, edge]);
}

/** What can still leave for custody before the settlement floor; negative when the balance is below it already. */
function floorRoom(v: View): bigint {
  const total = v.state.brsBalance + (v.slot?.value ?? 0n);
  return v.state.brsBalance - settlementFloor(10_000 - v.config.maxHeldBps, total, v.state.provisions, v.config.caps.maxClaimPerPeriod);
}

/** What can still leave for custody before part of the value is over the slot's cap. */
function capRoom(v: View): bigint {
  const x = v.slot!;
  return largest((m) => countedPar(x.value + m, x.markdownBps, x.capBps, v.state.brsBalance - m) === x.value + m, v.state.brsBalance);
}
