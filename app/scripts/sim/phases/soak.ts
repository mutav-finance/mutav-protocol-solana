/**
 * P11: what only real time shows (plan §7.4). `P11-start` opens a reserve and
 * starts the timers right after P1; `P11` checks each one once it is due, so
 * it is run several times over about four days. On localnet only the "too
 * early" refusals run: a local validator's clock is real time too.
 */
import { DEST_PAYMENTS } from "../../../../scripts/devnet/lib/compose";
import { acceptAdmin, acceptOperator, acceptPauser, activateDestination, cancelDestination, cancelPendingOperator, cancelPendingRole, pause, proposeDestination, proposeOperator, unpause } from "../actions";
import { ataOf, topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, NONE, protocolConfig, Reserve, reserveParam, type G } from "../reserve";
import { adjust, cancelAdjustment, finalizeAdjustment, recordEnd } from "./guarantees";

const HOUR = 3_600n;
const DAY = 24n * HOUR;
const [A, B, C, D]: [G, G, G, G] = [{ agency: "a", product: 2 }, { agency: "b", product: 2 }, { agency: "c", product: 2 }, { agency: "d", product: 2 }];
const ALL = [A, B, C, D];

export async function P11start(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  const r = await freshReserve(sim, { deposits: [["capital", at(10_000)]] });
  // Before the reserve's own pending change below: one change per reserve at a time.
  await r.change("adjustments-on", async () => [reserveParam({ __kind: "MaxCoverAdjustBps", fields: [1_000] }), reserveParam({ __kind: "MaxCoverAdjustUntil", fields: [(await r.view()).now + 10n * DAY] })]);
  for (const g of ALL) await r.newGuarantee(g, [at(2_000)]);

  // A finalizes in 24 h and once more in a second window; B is left to expire.
  for (const g of [A, B]) {
    await sim.ok(`33.${g.agency}`, "operator", () => adjust(r, g, [at(2_100)]));
    const from = BigInt(await sim.once(`proposed-${g.agency}`, () => sim.chainNow()));
    sim.timer(`adjustment-${g.agency}`, from + 24n * HOUR, `the cover adjustment of ${g.agency} can be finalized`);
    sim.timer(`adjustment-${g.agency}-expires`, from + 30n * HOUR, `it expires: run P11 for ${g.agency} before this`);
  }
  // C and D ended: their claims tail runs to an hour into the next UTC day.
  for (const g of [C, D]) await sim.ok(`36.${g.agency}`, "operator", async () => recordEnd(r, g, 1, Number(await sim.chainNow()) - 60));
  const now = BigInt(await sim.once("ended-at", () => sim.chainNow()));
  sim.timer("claims-tail", (now / DAY + 1n) * DAY + HOUR, "the claims tail of c and d is over");

  // Three proposals left to expire, 72 h after each opens.
  const candidate = await topUp(sim, "spareOwner", 0n, r.mint);
  await sim.ok("15.to-expire", "admin", () => proposeOperator(r, k.operator2.address));
  await sim.ok("28.to-expire", "admin", () => proposeDestination(r, DEST_PAYMENTS, candidate));
  await sim.ok("9.to-expire", "admin", () => r.propose([reserveParam({ __kind: "MaxTvl", fields: [sim.amounts.caps.maxTvl as bigint + 1n] })]));
  sim.timer("reserve-proposals", (await r.pending())!.expiresAt, "the operator, destination and config proposals of this reserve have expired");
  await r.exitChecks(ALL.map((g) => g.agency), { mayPend: true });
}

export async function P11(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  const index = sim.run.state.values["P11-start/reserve"];
  if (index === undefined) throw new Error("P11-start has not run: it opens the reserve and starts the timers");
  sim.reserve = Number(index);
  const r = await Reserve.at(sim, sim.reserve);
  const timers = sim.run.state.timers;
  const now = await sim.chainNow();
  const due = (timer: string) => {
    const t = timers[timer];
    return t !== undefined && now > BigInt(t.due);
  };
  let waiting = false;
  /** Runs `steps` once `timer` is due; until then the phase stays open. */
  const when = async (timer: string, steps: () => Promise<void>) => {
    if (due(timer)) return steps();
    waiting = true;
    const t = timers[timer];
    sim.say(`  not due: ${t ? `${t.what} (${new Date(t.due * 1000).toISOString()})` : `${timer} has no timer yet`}`);
  };
  const candidate = await ataOf(k.spareOwner.address, r.mint);

  if (sim.session.cluster === "localnet") {
    await sim.refused("34.too-early", "outsider", () => finalizeAdjustment(r, A), "AdjustmentNotReady");
    await sim.refused("38.too-early", "operator", () => r.close(C, "released"), "ClaimsTailOpen");
    // Nothing waits for days here: the proposals go, so the next phases start clean.
    await sim.ok("35.a", "operator", () => cancelAdjustment(r, A, "operator"));
    await sim.ok("35.b", "operator", () => cancelAdjustment(r, B, "operator"));
    await sim.ok("17.to-expire", "admin", () => cancelPendingOperator(r, "admin"));
    await sim.ok("30.to-expire", "admin", () => cancelDestination(r, DEST_PAYMENTS, "admin"));
    await sim.ok("11.to-expire", "admin", () => r.cancelChange("admin"));
    const p = await protocolConfig(sim);
    if (p.pendingAdmin !== NONE) await sim.act("cancel the protocol-admin proposal", "admin", await cancelPendingRole(sim, "admin", 3));
    if (p.pendingPauser !== NONE) await sim.act("cancel the pauser proposal", "admin", await cancelPendingRole(sim, "admin", 2));
    await r.exitChecks(ALL.map((g) => g.agency));
    return r.windDown(ALL);
  }

  // These steps pause and unpause: not while the multisig is the protocol admin.
  const { admin } = await protocolConfig(sim);
  if (admin !== k.admin.address) throw new Error(`the protocol admin is ${admin}: finish P10, which hands the role back, before P11`);

  // +24 h. A missed window is checked as the expiry it is, then A is proposed again: one more day, not a fresh run.
  const raiseA = (missed: number): Promise<void> => {
    const timer = missed ? `P11/adjustment-a-${missed}` : "P11-start/adjustment-a";
    return when(timer, async () => {
      if (!sim.isDone("34.a") && (sim.isDone(`34.a-missed-${missed}`) || due(`${timer}-expires`))) {
        const next = missed + 1;
        await sim.refused(`34.a-missed-${missed}`, "outsider", () => finalizeAdjustment(r, A), "AdjustmentExpired");
        await sim.ok(`35.a-missed-${missed}`, "operator", () => cancelAdjustment(r, A, "operator"));
        await sim.ok(`33.a-again-${next}`, "operator", () => adjust(r, A, [at(2_100)]));
        const from = BigInt(await sim.once(`proposed-a-${next}`, () => sim.chainNow()));
        sim.timer(`adjustment-a-${next}`, from + 24n * HOUR, "the cover adjustment of a, proposed again, can be finalized");
        sim.timer(`adjustment-a-${next}-expires`, from + 30n * HOUR, "it expires: run P11 before this");
        return raiseA(next);
      }
      // The pause is checked after the delay and before the expiry has passed, so only now does it show.
      const n = missed ? `-${missed}` : "";
      await sim.ok(`25.soak${n}`, "guardian1", () => pause(sim, "guardian1"));
      await sim.refused(`34.paused${n}`, "outsider", () => finalizeAdjustment(r, A), "Paused");
      await sim.ok(`26.soak${n}`, "admin", () => unpause(sim));
      await sim.ok("34.a", "outsider", () => finalizeAdjustment(r, A));
      await sim.check("34.cover-raised", "the new cover is in force", async () => (await r.guarantee(A)).legs[0]!.cover === at(2_100));
      await sim.refused("33.too-soon", "operator", () => adjust(r, A, [at(2_100) + 1n]), "CoverAdjustTooSoon");
      // The second window opens 30 h after the first proposal.
      sim.timer("second-window", BigInt((await r.guarantee(A)).coverAnniversaryAt) + 30n * HOUR, "the second adjustment window of a opens");
    });
  };
  await raiseA(0);
  await when("P11-start/adjustment-b-expires", async () => {
    await sim.refused("34.expired", "outsider", () => finalizeAdjustment(r, B), "AdjustmentExpired");
    await sim.ok("35.expired", "operator", () => cancelAdjustment(r, B, "operator"));
  });
  await when("P11/second-window", async () => {
    await sim.ok("33.second-window", "operator", () => adjust(r, A, [at(2_200)]));
    const from = BigInt(await sim.once("second-proposal", () => sim.chainNow()));
    sim.timer("second-adjustment", from + 24n * HOUR, "the second adjustment of a can be finalized (it expires 6 h later)");
  });
  await when("P11/second-adjustment", () => sim.ok("34.second", "outsider", () => finalizeAdjustment(r, A)));

  await when("P11-start/claims-tail", async () => {
    await sim.refused("41.tail-ended", "operator", () => r.fileClaim(D, { amount: at(500), notice: "late", accruedUntil: 1 }), "ClaimsTailEnded");
    await sim.ok("38.after-the-tail", "operator", () => r.close(C, "released"));
  });

  // +72 h: each proposal has expired, anyone clears the config change, and a new proposal takes the others' place.
  await when("P11-start/reserve-proposals", async () => {
    await sim.refused("16.expired", "operator2", () => acceptOperator(r, "operator2"), "HandoverExpired");
    await sim.refused("29.expired", "outsider", () => activateDestination(r, DEST_PAYMENTS, candidate), "HandoverExpired");
    await sim.refused("10.expired", "outsider", () => r.activate(), "HandoverExpired");
    await sim.ok("11.expired-by-anyone", "outsider", () => r.cancelChange("outsider"));
    await sim.ok("15.replaces-the-expired", "admin", () => proposeOperator(r, k.operator2.address));
    await sim.ok("17.replaced", "admin", () => cancelPendingOperator(r, "admin"));
    await sim.ok("28.replaces-the-expired", "admin", () => proposeDestination(r, DEST_PAYMENTS, candidate));
    await sim.ok("30.replaced", "admin", () => cancelDestination(r, DEST_PAYMENTS, "admin"));
  });
  await when("P10/protocol-handovers", async () => {
    await sim.refused("21.expired", "admin2", () => acceptAdmin(sim, "admin2"), "HandoverExpired");
    // A phase run again after P10 filled the seat and cancelled this proposal.
    const pauserPending = (await protocolConfig(sim)).pendingPauser !== NONE || sim.isDone("19.expired");
    if (pauserPending) await sim.refused("19.expired", "pauser2", () => acceptPauser(sim, "pauser2"), "HandoverExpired");
    await sim.ok("22.expired-admin", "admin", () => cancelPendingRole(sim, "admin", 3));
    if (pauserPending) await sim.ok("22.expired-pauser", "admin", () => cancelPendingRole(sim, "admin", 2));
  });
  if (waiting) throw new TimersRunning();
  await r.exitChecks(ALL.map((g) => g.agency));
  await r.windDown(ALL);
}

/** Not a failure: P11 stays open until its last timer is due. */
export class TimersRunning extends Error {
  override name = "TimersRunning";
  constructor() {
    super("P11 has timers running; run it again when the next one is due (sim status lists them)");
  }
}
