/** P12: reclaim refusals, excess rent, one last replay of every reserve's events, and the sweep. Rows 58 to 60. */
import { operatorKeyPda } from "@mutav-finance/mutav-protocol-solana";
import { composeWithdrawExcessRent, DEST_RENT_COLLECTOR } from "../../../../scripts/devnet/lib/compose";
import { installDestination } from "../actions";
import type { Sim } from "../engine";
import { replay } from "../events";
import { freshReserve, NONE, PROGRAM, protocolConfig, Reserve, reserveParam, type G } from "../reserve";
import { transferSol } from "../token-ix";
import { reclaimFiling, reclaimGuarantee } from "./claims";

export async function P12(sim: Sim) {
  const { at } = sim.amounts;
  const { keys: k } = sim;
  const r = await freshReserve(sim, { deposits: [["capital", at(10_000)]] });
  // P8 sets the collector; a run that skipped it sets it here.
  if ((await protocolConfig(sim)).rentCollector === NONE) await installDestination(r, "rent-collector", DEST_RENT_COLLECTOR, k.rentCollector.address);

  // One closed guarantee with a withdrawn filing, and one still live with the same.
  const [closed, live]: [G, G] = [{ agency: "closed" }, { agency: "live" }];
  for (const g of [closed, live]) {
    await r.newGuarantee(g, [at(1_000)]);
    await sim.ok(`41.${g.agency}`, "operator", () => r.fileClaim(g, { amount: at(500), notice: g.agency }));
    await sim.ok(`47.${g.agency}`, "admin", () => r.withdraw(g, g.agency));
  }
  await sim.ok("38.closed", "operator", () => r.close(closed, "void"));

  // 58, 59 off, then on with the shortest delay the program takes: 30 days.
  await sim.refused("58.reclaim-off", "outsider", () => reclaimFiling(r, closed, "closed"), "ReclaimDisabled");
  await sim.refused("59.reclaim-off", "outsider", () => reclaimGuarantee(r, closed), "ReclaimDisabled");
  await r.change("reclaim-on", () => [reserveParam({ __kind: "CloseDelaySecs", fields: [30n * 86_400n] })]);
  await sim.refused("58.guarantee-live", "outsider", () => reclaimFiling(r, live, "live"), "GuaranteeNotClosed");
  await sim.refused("59.guarantee-live", "outsider", () => reclaimGuarantee(r, live), "GuaranteeNotClosed");
  await sim.refused("58.delay-not-passed", "outsider", () => reclaimFiling(r, closed, "closed"), "CloseDelayNotElapsed");
  await sim.refused("59.delay-not-passed", "outsider", () => reclaimGuarantee(r, closed), "CloseDelayNotElapsed");

  // 60 withdraw_excess_rent.
  const excess = async (target = r.a.state) => composeWithdrawExcessRent(r.target, (await protocolConfig(sim)).rentCollector, target);
  await sim.refused("60.nothing-above-rent", "outsider", () => excess(), "InvalidParameter");
  // A request's rent is its owner's, so nothing is taken from it.
  await sim.ok("52.holds-its-rent", "capital", () => r.requestRedeem("capital", at(2_000)));
  const request = await r.redemption(0n);
  if (!sim.isDone("60.type-not-on-the-list")) await sim.act("lamports sent to a request", "deployer", transferSol(k.deployer, request, 100_000n));
  await sim.refused("60.type-not-on-the-list", "outsider", () => excess(request), "InvalidParameter");
  await sim.ok("53.holds-its-rent", "capital", () => r.cancelRedeem("capital", "capital", 0n));
  // An operator-key marker gives back what was sent to it and stays.
  const marker = await operatorKeyPda(k.operator.address, PROGRAM);
  if (!sim.isDone("60.operator-key")) await sim.act("lamports sent to an operator-key marker", "deployer", transferSol(k.deployer, marker, 100_000n));
  await sim.ok("60.operator-key", "outsider", () => excess(marker));
  await sim.check("60.marker-stays", "the marker is still there", async () => (await sim.account(marker)) !== null);
  if (!sim.isDone("60.excess")) await sim.act("lamports sent to the reserve's state", "deployer", transferSol(k.deployer, r.a.state, 100_000n));
  await sim.ok("60.excess", "outsider", () => excess());

  await r.exitChecks(["closed", "live"]);
  await r.windDown([closed, live]);

  // Every reserve of the run, from its first event to its last.
  const count = (await protocolConfig(sim)).reserveCount;
  for (let i = 0; i < count; i++) {
    const each = await Reserve.at(sim, i);
    await sim.check(`57.replay-${i}`, `every event of reserve ${i} replays to its hash`, () => replay(sim, each));
  }
}
