/**
 * Builders shared by the phases for what belongs to no single reserve:
 * protocol roles, guardians, products, protocol parameters and destinations.
 * Like reserve.ts, they take wrong keys and accounts on purpose.
 */
import type { Address, Instruction } from "@solana/kit";
import {
  fetchProduct, getAcceptAdminInstruction, getAcceptOperatorInstruction, getAcceptRoleInstruction, getActivatePendingDestinationInstruction, getActivateProductInstruction,
  getCancelPendingDestinationInstruction, getCancelPendingInstruction, getCancelPendingOperatorInstruction, getCreateProductInstruction, getPauseInstruction, getProposeAdminInstruction,
  getProposeDestinationInstruction, getProposeOperatorInstruction, getProposeRoleInstruction, getRetireProductInstruction, getRevokeOperatorInstruction, getSetGuardiansInstruction,
  getSetProtocolConfigInstruction, getUnpauseInstruction, operatorKeyPda, productPda, withOperatorKeyMarkers, type CreateProductArgs, type ProtocolParam,
} from "@mutav-finance/mutav-protocol-solana";
import { DEST_COMPLIANCE, DEST_PAYMENTS, DEST_TREASURY, productV1, ROLE_PAUSER, withCustodySlot } from "../../../scripts/devnet/lib/compose";
import type { Sim } from "./engine";
import { NONE, PROGRAM, protocolAccounts, protocolConfig, type Reserve } from "./reserve";
import type { Actor } from "./run";

// ---------------------------------------------------------------- products

const HOUR = 3_600n;
/**
 * The simulation's second product (plan §4): the pilot's legs, categories and
 * end reasons with the shortest timings the program takes, so a second
 * adjustment window, an expired proposal and the end of a claims tail are
 * reachable in days.
 */
export const fastProduct = (productId: number): CreateProductArgs => ({
  ...productV1(),
  productId,
  adjustIntervalSecs: 30n * HOUR,
  adjustWindowSecs: 30n * HOUR,
  adjustDelaySecs: 24n * HOUR,
  adjustProposalLifetimeSecs: 30n * HOUR,
  claimsTailSecs: HOUR,
  guarantorNoticeSecs: 120n,
});
export const NO_ADJUSTMENTS = { adjustEnabled: 0, adjustIntervalSecs: 0n, adjustWindowSecs: 0n, adjustDelaySecs: 0n, adjustProposalLifetimeSecs: 0n };

export async function createProduct(sim: Sim, args: CreateProductArgs): Promise<Instruction> {
  const { admin } = sim.keys;
  return getCreateProductInstruction({ ...(await protocolAccounts()), admin, payer: admin, product: await productPda(args.productId, args.version, PROGRAM), args });
}
export async function activateProduct(sim: Sim, productId: number): Promise<Instruction> {
  return getActivateProductInstruction({ ...(await protocolAccounts()), authority: sim.keys.admin, product: await productPda(productId, 1, PROGRAM), productId, version: 1 });
}
export async function retireProduct(sim: Sim, by: Actor, productId: number): Promise<Instruction> {
  return getRetireProductInstruction({ ...(await protocolAccounts()), authority: sim.keys[by], product: await productPda(productId, 1, PROGRAM), productId, version: 1 });
}
/** Creates the next product: step 4 under `id`. Returns its number. */
export async function newProduct(sim: Sim, id: string, args: (productId: number) => CreateProductArgs): Promise<number> {
  const productId = Number(await sim.once(`product-${id}`, async () => (await protocolConfig(sim)).productCount + 1));
  await sim.ok(`4.${id}`, "admin", () => createProduct(sim, args(productId)));
  return productId;
}
/** Waits the config delay from the product's creation, then activates it: step 5 under `id`. */
export async function activateWhenReady(sim: Sim, id: string, productId: number) {
  if (sim.isDone(`5.${id}`)) return;
  const at = await productPda(productId, 1, PROGRAM);
  const { createdAt } = (await sim.read((o) => fetchProduct(sim.rpc, at, o))).data;
  await sim.until(createdAt + (await protocolConfig(sim)).configDelaySecs, `product ${productId}'s activation`);
  await sim.ok(`5.${id}`, "admin", () => activateProduct(sim, productId));
}

// ---------------------------------------------------------------- protocol parameters, pause, roles

export const setProtocol = async (sim: Sim, params: ProtocolParam[]): Promise<Instruction> => getSetProtocolConfigInstruction({ ...(await protocolAccounts()), admin: sim.keys.admin, params });
export const pause = async (sim: Sim, by: Actor): Promise<Instruction> => getPauseInstruction({ ...(await protocolAccounts()), signer: sim.keys[by] });
export const unpause = async (sim: Sim, by: Actor = "admin"): Promise<Instruction> => getUnpauseInstruction({ ...(await protocolAccounts()), admin: sim.keys[by] });

/** `markers: false` leaves the new keys' operator markers out. */
export async function setGuardians(sim: Sim, guardians: Address[], o: { markers?: boolean } = {}): Promise<Instruction> {
  const ix = getSetGuardiansInstruction({ ...(await protocolAccounts()), admin: sim.keys.admin, guardians });
  return o.markers === false ? ix : withOperatorKeyMarkers(ix, guardians, PROGRAM);
}

export async function proposeOperator(r: Reserve, key: Address): Promise<Instruction> {
  return getProposeOperatorInstruction({ ...r.a, admin: r.k.admin, payer: r.k.admin, operatorKey: await operatorKeyPda(key, PROGRAM), key });
}
export async function acceptOperator(r: Reserve, by: Actor): Promise<Instruction> {
  const { config } = await r.view();
  return getAcceptOperatorInstruction({ ...r.a, newOperator: r.k[by], treasuryAccount: config.treasuryAccount, paymentsAccount: config.paymentsAccount });
}
export const cancelPendingOperator = (r: Reserve, by: Actor): Instruction => getCancelPendingOperatorInstruction({ ...r.a, admin: r.k[by] });
export const revokeOperator = (r: Reserve, by: Actor): Instruction => getRevokeOperatorInstruction({ ...r.a, signer: r.k[by] });
/** Waits until the reserve's proposed operator may accept: its window opens 72 h before it closes. */
export async function untilOperatorReady(r: Reserve) {
  await r.sim.until((await r.view()).config.pendingOperatorExpiresAt - 72n * HOUR, "the operator handover");
}
/** Proposes `who` as the operator, waits and accepts: steps 15 and 16 under `id`. */
export async function installOperator(r: Reserve, id: string, who: Actor) {
  if (r.sim.isDone(`16.${id}`)) return;
  await r.sim.ok(`15.${id}`, "admin", () => proposeOperator(r, r.k[who].address));
  await untilOperatorReady(r);
  await r.sim.ok(`16.${id}`, who, () => acceptOperator(r, who));
}

export async function proposeRole(sim: Sim, role: number, key: Address): Promise<Instruction> {
  return withOperatorKeyMarkers(getProposeRoleInstruction({ ...(await protocolAccounts()), admin: sim.keys.admin, role, key }), [key], PROGRAM);
}
export const proposePauser = (sim: Sim, key: Address) => proposeRole(sim, ROLE_PAUSER, key);
export async function acceptPauser(sim: Sim, by: Actor): Promise<Instruction> {
  return withOperatorKeyMarkers(getAcceptRoleInstruction({ ...(await protocolAccounts()), newKey: sim.keys[by], role: ROLE_PAUSER }), [sim.keys[by].address], PROGRAM);
}
export async function proposeAdmin(sim: Sim, key: Address, by: Actor = "admin"): Promise<Instruction> {
  return withOperatorKeyMarkers(getProposeAdminInstruction({ ...(await protocolAccounts()), admin: sim.keys[by], key }), [key], PROGRAM);
}
export async function acceptAdmin(sim: Sim, by: Actor): Promise<Instruction> {
  return withOperatorKeyMarkers(getAcceptAdminInstruction({ ...(await protocolAccounts()), newAdmin: sim.keys[by] }), [sim.keys[by].address], PROGRAM);
}
export const cancelPendingRole = async (sim: Sim, by: Actor, role: number): Promise<Instruction> => getCancelPendingInstruction({ ...(await protocolAccounts()), authority: sim.keys[by], role });

/** P10 ends with the pauser's seat empty, for P11's timer. A phase run again after it needs the pauser back; that ends the timer. */
export async function fillPauserSeat(sim: Sim) {
  const p = await protocolConfig(sim);
  if (p.pauser !== NONE) return;
  if (p.pendingPauser !== NONE) await sim.act("the pending pauser is cancelled", "admin", await cancelPendingRole(sim, "admin", ROLE_PAUSER));
  await sim.act("the pauser is proposed again", "admin", await proposePauser(sim, sim.keys.pauser.address));
  await sim.act("and accepts", "pauser", await acceptPauser(sim, "pauser"));
}

// ---------------------------------------------------------------- destinations

/** The account a destination instruction reads beside the new one: the other money account, or the new key's operator marker. */
async function otherAccount(r: Reserve, kind: number, account: Address): Promise<Address> {
  const { config } = await r.view();
  if (kind === DEST_PAYMENTS) return config.treasuryAccount;
  if (kind === DEST_TREASURY) return config.paymentsAccount;
  return kind === DEST_COMPLIANCE ? operatorKeyPda(account, PROGRAM) : r.a.program;
}
/** `slot: false` leaves a custody destination's slot out. */
export async function proposeDestination(r: Reserve, kind: number, account: Address, o: { slot?: boolean } = {}): Promise<Instruction> {
  const ix = getProposeDestinationInstruction({ ...r.a, admin: r.k.admin, newAccount: account, otherAccount: await otherAccount(r, kind, account), kind });
  return o.slot === false ? ix : withCustodySlot(r.target, kind, ix);
}
export async function activateDestination(r: Reserve, kind: number, account: Address): Promise<Instruction> {
  return withCustodySlot(r.target, kind, getActivatePendingDestinationInstruction({ ...r.a, newAccount: account, otherAccount: await otherAccount(r, kind, account), kind }));
}
export async function cancelDestination(r: Reserve, kind: number, by: Actor): Promise<Instruction> {
  return withCustodySlot(r.target, kind, getCancelPendingDestinationInstruction({ ...r.a, authority: r.k[by], kind }));
}
/** When the pending destination of `kind` opens; `0n` when none is pending. */
export async function destinationReadyAt(r: Reserve, kind: number): Promise<bigint> {
  const { config: c, protocol: p, slot } = await r.view();
  return [0n, c.pendingPaymentsAt, c.pendingTreasuryAt, p.pendingRentCollectorAt, p.pendingComplianceAt, slot?.pendingCustodyAt ?? 0n][kind]!;
}
/** Proposes, waits and activates: steps 28 and 29 under `id`. */
export async function installDestination(r: Reserve, id: string, kind: number, account: Address) {
  if (r.sim.isDone(`29.${id}`)) return;
  await r.sim.ok(`28.${id}`, "admin", () => proposeDestination(r, kind, account));
  await r.sim.until(await destinationReadyAt(r, kind), "the destination's delay");
  await r.sim.ok(`29.${id}`, "outsider", () => activateDestination(r, kind, account));
}

/** The guardian slots with `slot` holding `key`. */
export const guardiansWith = (guardians: readonly Address[], slot: number, key: Address) => guardians.map((g, i) => (i === slot ? key : g));
export { NONE };
