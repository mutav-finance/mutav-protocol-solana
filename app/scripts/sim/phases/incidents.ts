/** P8: the pause, the operator, pauser and protocol-admin handovers, the guardians and the money destinations. Rows 15 to 30. */
import type { Address, Instruction } from "@solana/kit";
import { getAdvanceQueueHeadInstruction, type PendingParam } from "@mutav-finance/mutav-protocol-solana";
import { composeRevokePauser, DEST_COMPLIANCE, DEST_PAYMENTS, DEST_RENT_COLLECTOR, DEST_TREASURY, ROLE_ADMIN, ROLE_OPERATOR, ROLE_PAUSER } from "../../../../scripts/devnet/lib/compose";
import {
  acceptAdmin, acceptOperator, acceptPauser, activateDestination, cancelDestination, cancelPendingOperator, cancelPendingRole, destinationReadyAt, guardiansWith, installDestination, installOperator, pause,
  proposeAdmin, proposeDestination, proposeOperator, proposePauser, proposeRole, revokeOperator, setGuardians, unpause, untilOperatorReady,
} from "../actions";
import { ataOf, topUp } from "../bank";
import type { Sim } from "../engine";
import { freshReserve, NONE, protocolConfig, reserveParam, type G, type Reserve } from "../reserve";
import type { Actor } from "../run";
import { approveDelegate, revokeDelegate, setCloseAuthority } from "../token-ix";
import { lateSettlement, settle } from "./claims";
import { adjust, amend, recordEnd } from "./guarantees";
import { payFees, sweepIncome } from "./money";

const g: G = { agency: "live", product: 2 };

export async function P8(sim: Sim) {
  const { at } = sim.amounts;
  const r = await freshReserve(sim, { deposits: [["capital", at(20_000)]] });
  await r.newGuarantee(g, [at(5_000)]);
  // One request of each kind waiting, and one filled deposit not collected yet.
  for (const who of ["investorA", "investorB"] as const) if (!sim.isDone(`48.${who}`)) await topUp(sim, who, at(1_000), r.mint);
  await sim.ok("48.investorB", "investorB", () => r.requestDeposit("investorB", at(1_000)));
  await sim.ok("50.investorB", "admin", () => r.fulfilDeposits(1));
  await sim.ok("48.investorA", "investorA", () => r.requestDeposit("investorA", at(1_000)));
  await sim.ok("52.capital", "capital", () => r.requestRedeem("capital", at(1_000)));

  await pauses(sim, r);
  await operators(sim, r);
  await destinations(sim, r);
  await guardians(sim, r);
  await pauserAndProtocolAdmin(sim, r);

  await sim.ok("49.investorA", "investorA", () => r.cancelDeposit("investorA", "investorA", 2n));
  await sim.ok("53.capital", "capital", () => r.cancelRedeem("capital", "capital", 0n));
  await r.exitChecks(["live"]);
  await r.windDown([g]);
}

async function pauses(sim: Sim, r: Reserve) {
  const { at } = sim.amounts;
  if (!sim.isDone("39.while-paused")) await topUp(sim, "operator", at(1_000), r.mint);
  await sim.ok("25.by-pauser", "pauser", () => pause(sim, "pauser"));
  // Six of the eight gated instructions. `finalize_cover_adjustment` checks its delay first, so its pause needs the soak (P11); `move_to_custody` needs a slot (P9).
  const paused = (id: string, by: Actor, build: () => Promise<Instruction>) => sim.refused(`${id}.paused`, by, build, "Paused");
  await paused("48", "capital", () => r.requestDeposit("capital", at(1_000)));
  await paused("52", "capital", () => r.requestRedeem("capital", at(1_000)));
  await paused("50", "admin", () => r.fulfilDeposits(1));
  await paused("54", "admin", () => r.fulfilRedeems(1));
  await paused("32", "operator", () => r.register({ ...g, seq: 1 }, [at(1_000)]));
  await paused("33", "operator", () => adjust(r, g, [at(5_000) + 1n]));
  // Everything else runs.
  await sim.ok("39.while-paused", "operator", () => payFees(r, "paused", at(1_000)));
  await sim.ok("41.while-paused", "operator", () => r.fileClaim(g, { amount: at(500), notice: "paused" }));
  await sim.ok("42.while-paused", "admin", () => r.approve(g, "paused"));
  await sim.ok("44.while-paused", "operator", () => r.pay(g, "paused"));
  await sim.ok("45.while-paused", "operator", () => settle(r, g, "paused"));
  await sim.ok("51.while-paused", "investorB", () => r.claimShares("investorB", 1n));
  await sim.ok("56.while-paused", "outsider", () => r.withRequests(getAdvanceQueueHeadInstruction({ ...r.a, queue: 1, max: 1 }), "deposit"));
  await sim.ok("57.while-paused", "outsider", () => r.refresh());
  await sim.ok("26.after-pauser", "admin", () => unpause(sim));
  for (const by of ["guardian1", "admin"] as const) {
    await sim.ok(`25.by-${by}`, by, () => pause(sim, by));
    await sim.ok(`26.after-${by}`, "admin", () => unpause(sim));
  }
}

/** The 12 operator-only instructions, each signed by `by`. */
const operatorOnly = (r: Reserve, by: Actor): [string, () => Promise<Instruction>][] => [
  ["31", () => r.openBook("never", by)],
  ["32", () => r.register({ ...g, seq: 1 }, [1n], by)],
  ["33", () => adjust(r, g, [1n], by)],
  ["36", () => recordEnd(r, g, 1, 1, by)],
  ["37", () => amend(r, g, { by })],
  ["38", () => r.close(g, "void", by)],
  ["39", () => payFees(r, "never", 1n, { by })],
  ["40", () => sweepIncome(r, "never", 1n, { by })],
  ["41", () => r.fileClaim(g, { amount: 1n, notice: "never" }, by)],
  ["44", () => r.pay(g, "paused", { by })],
  ["45", () => settle(r, g, "paused", { by })],
  ["46", () => lateSettlement(r, g, "never", { by })],
];

async function operators(sim: Sim, r: Reserve) {
  const { keys: k } = sim;
  const revoked = async () => {
    const { config } = await r.view();
    return (config.operator === NONE && config.pendingOperator === NONE) || `operator ${config.operator}, pending ${config.pendingOperator}`;
  };

  // 15, 16, 17 the two-step handover and who may stop it.
  for (const who of ["admin", "pauser", "guardian1"] as const) await sim.refused(`15.key-of-${who}`, "admin", () => proposeOperator(r, k[who].address), "RolesNotDistinct");
  await sim.refused("17.nothing-pending", "admin", () => cancelPendingOperator(r, "admin"), "NoPendingHandover");
  await sim.ok("15.for-the-guardian", "admin", () => proposeOperator(r, k.operator2.address));
  await sim.refused("15.already-pending", "admin", () => proposeOperator(r, k.operator2.address), "HandoverPending");
  await sim.refused("16.early", "operator2", () => acceptOperator(r, "operator2"), "HandoverNotReady");
  await sim.ok("17.by-guardian", "guardian1", () => cancelPendingOperator(r, "guardian1"));
  await sim.refused("16.nothing-pending", "operator2", () => acceptOperator(r, "operator2"), "NoPendingHandover");
  // The owner of the payments account may be proposed, and never accepts.
  await sim.ok("15.payments-owner", "admin", () => proposeOperator(r, k.paymentsOwner.address));
  if (!sim.isDone("16.owns-the-payments-account")) await untilOperatorReady(r);
  await sim.refused("16.owns-the-payments-account", "paymentsOwner", () => acceptOperator(r, "paymentsOwner"), "InvalidPaymentsAccount");
  await sim.ok("17.by-protocol-admin", "admin", () => cancelPendingOperator(r, "admin"));

  // The compromise drill: the pauser revokes, which also drops a pending key; the old key can do nothing.
  await sim.ok("15.pending-at-the-revocation", "admin", () => proposeOperator(r, k.operator2.address));
  await sim.ok("27.by-pauser", "pauser", () => revokeOperator(r, "pauser"));
  await sim.check("27.pauser-cleared-both", "no operator, live or pending", revoked);
  for (const [row, build] of operatorOnly(r, "operator")) await sim.refused(`${row}.revoked-operator`, "operator", build, "Unauthorized");
  await installOperator(r, "after-the-pauser", "operator2");
  for (const [row, build] of operatorOnly(r, "operator")) await sim.refused(`${row}.replaced-operator`, "operator", build, "Unauthorized");
  await sim.ok("27.by-protocol-admin", "admin", () => revokeOperator(r, "admin"));
  await installOperator(r, "after-the-protocol-admin", "operator2");

  // ===== ADR 0044: a guardian may revoke the operator. Needs the program of feat/guardian-revoke-operator (#213). =====
  await sim.ok("15.pending-at-the-guardian-revocation", "admin", () => proposeOperator(r, k.operator.address));
  await sim.refused("27.guardian-rule-outsider", "outsider", () => revokeOperator(r, "outsider"), "Unauthorized");
  await sim.ok("27.guardian-rule-guardian", "guardian1", () => revokeOperator(r, "guardian1"));
  await sim.check("27.guardian-cleared-both", "no operator, live or pending", revoked);
  // ====================================================================================================================
  await installOperator(r, "after-the-guardian", "operator");
}

async function destinations(sim: Sim, r: Reserve) {
  const { keys: k } = sim;
  const candidate = await topUp(sim, "spareOwner", 0n, r.mint);
  const refused = (id: string, kind: number, account: Address, error: string) => sim.refused(`28.${id}`, "admin", () => proposeDestination(r, kind, account), error);

  // 28 what may not become the payments account.
  if (!sim.isDone("28.delegate")) await sim.act("the candidate gets a delegate", "spareOwner", approveDelegate(candidate, k.outsider.address, k.spareOwner));
  await refused("delegate", DEST_PAYMENTS, candidate, "InvalidPaymentsAccount");
  await sim.act("and loses it", "spareOwner", revokeDelegate(candidate, k.spareOwner));
  if (!sim.isDone("28.close-authority")) await sim.act("the candidate gets a close authority", "spareOwner", setCloseAuthority(candidate, k.outsider.address, k.spareOwner), { tolerate: true });
  await refused("close-authority", DEST_PAYMENTS, candidate, "InvalidPaymentsAccount");
  await sim.act("and loses it", "outsider", setCloseAuthority(candidate, null, k.outsider), { tolerate: true });
  await refused("wrong-mint", DEST_PAYMENTS, await topUp(sim, "spareOwner", 0n, k.testMint.address), "InvalidMint");
  await refused("owned-by-the-operator", DEST_PAYMENTS, await ataOf(k.operator.address, r.mint), "InvalidPaymentsAccount");
  await refused("owned-by-the-capital-wallet", DEST_PAYMENTS, await ataOf(k.capital.address, r.mint), "InvalidParameter");
  await refused("the-treasury-account", DEST_PAYMENTS, (await r.view()).config.treasuryAccount, "InvalidParameter");
  await refused("unknown-kind", 6, candidate, "InvalidParameter");
  await refused("compliance-not-a-wallet", DEST_COMPLIANCE, r.mint, "InvalidParameter");
  await refused("compliance-was-an-operator", DEST_COMPLIANCE, k.operator.address, "RolesNotDistinct");

  // 30 each of the three who may stop one.
  await sim.refused("30.nothing-pending", "admin", () => cancelDestination(r, DEST_PAYMENTS, "admin"), "NoPendingDestination");
  for (const by of ["pauser", "guardian1", "admin"] as const) {
    await sim.ok(`28.then-${by}-cancels`, "admin", () => proposeDestination(r, DEST_PAYMENTS, candidate));
    if (by === "pauser") await refused("already-pending", DEST_PAYMENTS, candidate, "DestinationPending");
    await sim.ok(`30.by-${by}`, by, () => cancelDestination(r, DEST_PAYMENTS, by));
  }

  // 29 checked again when it is activated.
  await sim.ok("28.payments", "admin", () => proposeDestination(r, DEST_PAYMENTS, candidate));
  await sim.refused("29.another-account", "outsider", async () => activateDestination(r, DEST_PAYMENTS, await ataOf(k.outsider.address, r.mint)), "InvalidParameter");
  if (!sim.isDone("29.gained-a-delegate")) {
    await sim.until(await destinationReadyAt(r, DEST_PAYMENTS), "the destination's delay");
    await sim.act("the pending account gets a delegate", "spareOwner", approveDelegate(candidate, k.outsider.address, k.spareOwner));
  }
  await sim.refused("29.gained-a-delegate", "outsider", () => activateDestination(r, DEST_PAYMENTS, candidate), "InvalidPaymentsAccount");
  await sim.act("and loses it", "spareOwner", revokeDelegate(candidate, k.spareOwner));
  await sim.ok("29.payments", "outsider", () => activateDestination(r, DEST_PAYMENTS, candidate));
  await installDestination(r, "treasury", DEST_TREASURY, await topUp(sim, "rentCollector", 0n, r.mint));
  await installDestination(r, "rent-collector", DEST_RENT_COLLECTOR, k.rentCollector.address);
  await installDestination(r, "compliance", DEST_COMPLIANCE, k.compliance.address);
}

async function guardians(sim: Sim, r: Reserve) {
  const { keys: k } = sim;
  const guardian = (slot: number, key: Address, old: Address): PendingParam => ({ __kind: "Guardian", slot, key, old });
  const seats = async () => (await protocolConfig(sim)).guardians;

  // The third seat starts empty; a run of this phase before this one left it taken.
  const taken = await sim.once("third-seat", async () => (await seats())[2]!);
  if (taken !== NONE) await r.change("empty-the-seat", () => [guardian(2, NONE, taken as Address)], "protocol");
  await sim.refused("9.stale-guardian", "admin", () => r.propose([guardian(0, k.guardian4.address, k.guardian4.address)], "protocol"), "StaleRoleTarget");
  // 10 the seat is filled while a change that expects it empty waits.
  await sim.ok("9.fill-the-seat", "admin", () => r.propose([guardian(2, k.guardian4.address, NONE)], "protocol"));
  await sim.ok("23.fill-the-seat-first", "admin", async () => setGuardians(sim, guardiansWith(await seats(), 2, k.guardian3.address)));
  if (!sim.isDone("10.stale-guardian")) await r.untilReady("protocol");
  await sim.refused("10.stale-guardian", "outsider", () => r.activate("protocol"), "StaleRoleTarget");
  await sim.ok("11.stale-guardian", "admin", () => r.cancelChange("admin", "protocol"));

  // 11 a guardian cannot veto its own replacement; another one can.
  const replace = (key: Address) => r.propose([guardian(0, key, k.guardian1.address)], "protocol");
  await sim.ok("9.replace-guardian", "admin", () => replace(k.guardian4.address));
  await sim.refused("11.own-removal", "guardian1", () => r.cancelChange("guardian1", "protocol"), "CannotVetoOwnRemoval");
  await sim.ok("11.by-another-guardian", "guardian2", () => r.cancelChange("guardian2", "protocol"));
  // 10 the new key becomes an operator key while it waits.
  await sim.ok("9.future-operator", "admin", () => replace(k.spareKey.address));
  await sim.ok("15.marks-the-key", "admin", () => proposeOperator(r, k.spareKey.address));
  if (!sim.isDone("10.became-an-operator")) await r.untilReady("protocol");
  await sim.refused("10.became-an-operator", "outsider", () => r.activate("protocol"), "RolesNotDistinct");
  await sim.ok("11.future-operator", "admin", () => r.cancelChange("admin", "protocol"));
  await sim.ok("17.marked-key", "admin", () => cancelPendingOperator(r, "admin"));
  // Replaced for real, and back.
  await r.change("guardian-replaced", () => [guardian(0, k.guardian4.address, k.guardian1.address)], "protocol");
  await r.change("guardian-back", () => [guardian(0, k.guardian1.address, k.guardian4.address)], "protocol");
}

async function pauserAndProtocolAdmin(sim: Sim, r: Reserve) {
  const { keys: k } = sim;
  const untilAdminReady = async () => sim.until((await protocolConfig(sim)).pendingAdminReadyAt, "the protocol-admin handover");

  // 20, 22 a proposed protocol admin, and the three who may stop it.
  for (const who of ["pauser", "guardian1", "operator"] as const) await sim.refused(`20.key-of-${who}`, "admin", () => proposeAdmin(sim, k[who].address), "RolesNotDistinct");
  await sim.refused("22.nothing-pending", "admin", () => cancelPendingRole(sim, "admin", ROLE_ADMIN), "NoPendingHandover");
  await sim.refused("21.nothing-pending", "admin2", () => acceptAdmin(sim, "admin2"), "NoPendingHandover");
  for (const by of ["pauser", "guardian1", "admin"] as const) {
    await sim.ok(`20.then-${by}-cancels`, "admin", () => proposeAdmin(sim, k.admin2.address));
    if (by === "pauser") {
      await sim.refused("20.already-pending", "admin", () => proposeAdmin(sim, k.admin2.address), "HandoverPending");
      await sim.refused("21.early", "admin2", () => acceptAdmin(sim, "admin2"), "HandoverNotReady");
    }
    await sim.ok(`22.by-${by}`, by, () => cancelPendingRole(sim, by, ROLE_ADMIN));
  }

  // 18, 24 while a pauser is set nothing replaces it at once.
  await sim.refused("18.pauser-is-set", "admin", () => proposePauser(sim, k.pauser2.address), "LooseningNeedsDelay");
  await sim.refused("18.operator-role", "admin", () => proposeRole(sim, ROLE_OPERATOR, k.pauser2.address), "InvalidParameter");
  await sim.refused("18.was-an-operator", "admin", () => proposePauser(sim, k.operator.address), "RolesNotDistinct");
  await sim.refused("24.pauser-is-set", "admin", () => composeRevokePauser(r.target, k.admin), "LooseningNeedsDelay");

  // The compromise drill: the pauser cannot veto its own removal, a guardian can; then it goes.
  const remove = (key: Address): PendingParam[] => [{ __kind: "RevokePauser", old: key }];
  await sim.ok("9.revoke-pauser-vetoed", "admin", () => r.propose(remove(k.pauser.address), "protocol"));
  await sim.refused("11.pauser-own-removal", "pauser", () => r.cancelChange("pauser", "protocol"), "CannotVetoOwnRemoval");
  await sim.ok("11.guardian-keeps-the-pauser", "guardian1", () => r.cancelChange("guardian1", "protocol"));
  await r.change("revoke-pauser", () => remove(k.pauser.address), "protocol");
  await sim.refused("25.revoked-pauser", "pauser", () => pause(sim, "pauser"), "Unauthorized");

  // 18, 19, 22, 24 the seat is empty: proposed, cancelled, cleared, proposed again.
  await sim.ok("18.pauser2", "admin", () => proposePauser(sim, k.pauser2.address));
  await sim.refused("18.already-pending", "admin", () => proposePauser(sim, k.pauser2.address), "HandoverPending");
  await sim.refused("22.guardian-on-the-pauser-role", "guardian1", () => cancelPendingRole(sim, "guardian1", ROLE_PAUSER), "Unauthorized");
  await sim.ok("22.pauser-role", "admin", () => cancelPendingRole(sim, "admin", ROLE_PAUSER));
  await sim.refused("19.nothing-pending", "pauser2", () => acceptPauser(sim, "pauser2"), "NoPendingHandover");
  await sim.ok("18.pauser2-again", "admin", () => proposePauser(sim, k.pauser2.address));
  await sim.ok("24.clears-the-pending-one", "admin", () => composeRevokePauser(r.target, k.admin));
  await sim.check("24.cleared", "no pauser is pending", async () => (await protocolConfig(sim)).pendingPauser === NONE);

  // 21 the protocol admin handed over with a pauser pending: the new one starts with none, the old one can do nothing.
  await sim.ok("18.pending-at-the-handover", "admin", () => proposePauser(sim, k.pauser2.address));
  await sim.ok("20.handover", "admin", () => proposeAdmin(sim, k.admin2.address));
  if (!sim.isDone("21.handover")) await untilAdminReady();
  await sim.ok("21.handover", "admin2", () => acceptAdmin(sim, "admin2"));
  await sim.check("21.cleared", "the new protocol admin is in and the pending pauser is gone", async () => {
    const p = await protocolConfig(sim);
    return (p.admin === k.admin2.address && p.pendingPauser === NONE) || `admin ${p.admin}, pending pauser ${p.pendingPauser}`;
  });
  const old: [string, () => Promise<Instruction | Instruction[]>][] = [
    ["8", () => r.set([{ __kind: "MaxTvl", fields: [1n] }])], ["9", () => r.propose([reserveParam({ __kind: "MaxQueueWaitSecs", fields: [1n] })])], ["13", () => r.setAllowlist(["capital"])],
    ["15", () => proposeOperator(r, k.operator2.address)], ["25", () => pause(sim, "admin")], ["26", () => unpause(sim)], ["50", () => r.fulfilDeposits(1)],
  ];
  for (const [row, build] of old) await sim.refused(`${row}.old-protocol-admin`, "admin", build, "Unauthorized");
  await sim.ok("20.handover-back", "admin2", () => proposeAdmin(sim, k.admin.address, "admin2"));
  if (!sim.isDone("21.handover-back")) await untilAdminReady();
  await sim.ok("21.handover-back", "admin", () => acceptAdmin(sim, "admin"));
  await sim.ok("18.pauser", "admin", () => proposePauser(sim, k.pauser.address));
  await sim.ok("19.pauser", "pauser", () => acceptPauser(sim, "pauser"));
}
