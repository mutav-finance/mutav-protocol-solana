/**
 * The run's money. The deployer wallet is the bank: the founder funds it, every
 * phase draws from it and hands back what it can, and the sweep empties it.
 */
import type { Address, Instruction } from "@solana/kit";
import { findOwnerTokenAddress, TOKEN_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";
import type { Sim } from "./engine";
import { ACTORS, type Actor } from "./run";
import { closeTokenAccount, createAta, transferSol, transferToken } from "./token-ix";

/** The real devnet BRS, which the runner can neither mint nor freeze. */
export const DEVNET_BRS = "BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4" as Address;
/** The run's settlement mint: devnet's BRS, or the stand-in P1 creates on localnet. */
export const settlementMint = (sim: Sim): Address => (sim.session.cluster === "devnet" ? DEVNET_BRS : sim.keys.settlementMint.address);

export const ataOf = (owner: Address, mint: Address, tokenProgram: Address = TOKEN_PROGRAM_ADDRESS) => findOwnerTokenAddress({ owner, mint, tokenProgram });

/** A token account's balance; `0n` when it does not exist. */
export async function balance(sim: Sim, account: Address): Promise<bigint> {
  const a = await sim.account(account);
  return a && a.data.length >= 72 ? Buffer.from(a.data).readBigUInt64LE(64) : 0n;
}

/** `who`'s token account for `mint`, created when missing and topped up to `amount` from the bank. */
export async function topUp(sim: Sim, who: Actor, amount: bigint, mint: Address): Promise<Address> {
  const bank = sim.keys.deployer;
  const to = await ataOf(sim.keys[who].address, mint);
  const exists = (await sim.account(to)) !== null;
  const has = exists ? await balance(sim, to) : 0n;
  const ixs: Instruction[] = [];
  if (!exists) ixs.push(await createAta(bank, sim.keys[who].address, mint));
  if (has < amount) ixs.push(transferToken(await ataOf(bank.address, mint), mint, to, bank, amount - has));
  if (ixs.length) await sim.act(`${who} holds ${Number(amount) / 1e6}`, "deployer", ixs);
  return to;
}

/** SOL each wallet holds while a phase runs: the ones that pay account rent need more. */
const SOL_FLOAT: Partial<Record<Actor, number>> = { admin: 0.15, rentPayer: 0.08, capital: 0.03, investorA: 0.03, investorB: 0.03 };
const floatOf = (who: Actor) => BigInt(Math.round((SOL_FLOAT[who] ?? 0.01) * 1e9));

/** Tops every wallet that fell under half its float back up, eight to a transaction. */
export async function topUpSol(sim: Sim) {
  const low: Instruction[] = [];
  for (const who of ACTORS) {
    if (who === "deployer") continue;
    const has = (await sim.account(sim.keys[who].address))?.lamports ?? 0n;
    if (has < floatOf(who) / 2n) low.push(transferSol(sim.keys.deployer, sim.keys[who].address, floatOf(who) - has));
  }
  for (let i = 0; i < low.length; i += 8) await sim.act("SOL for the wallets that run low", "deployer", low.slice(i, i + 8));
}

/** Every wallet's balance of `mint`, the bank's included. */
export async function held(sim: Sim, mint: Address): Promise<bigint> {
  let total = 0n;
  for (const who of ACTORS) total += await balance(sim, await ataOf(sim.keys[who].address, mint));
  return total;
}

/** Moves every wallet's balance of `mint` back to the bank. */
export async function collect(sim: Sim, mint: Address) {
  const bank = await ataOf(sim.keys.deployer.address, mint);
  for (const who of ACTORS) {
    if (who === "deployer") continue;
    const from = await ataOf(sim.keys[who].address, mint);
    const amount = await balance(sim, from);
    if (amount > 0n) await sim.act(`${who} returns ${Number(amount) / 1e6}`, who, transferToken(from, mint, bank, sim.keys[who], amount), { tolerate: true });
  }
}

/** What a plain transfer costs: the sweep leaves exactly this behind to pay for itself. */
const FEE = 5_000n;

/**
 * Sends all BRS to `returnBrs` and all SOL to `returnSol`, closing the token
 * accounts for their rent. The bank goes last. Reads every balance first, so
 * running it again finishes what an interrupted one left.
 */
export async function sweep(sim: Sim, to: { returnBrs: Address; returnSol: Address }) {
  const mint = settlementMint(sim);
  const { deployer } = sim.keys;
  await sim.act("the return wallet's token account", "deployer", await createAta(deployer, to.returnBrs, mint));
  const dest = await ataOf(to.returnBrs, mint);
  for (const who of [...ACTORS.filter((a) => a !== "deployer"), "deployer" as const]) {
    const signer = sim.keys[who];
    const from = await ataOf(signer.address, mint);
    if (await sim.account(from)) {
      const amount = await balance(sim, from);
      const ixs = amount > 0n ? [transferToken(from, mint, dest, signer, amount), closeTokenAccount(from, signer.address, signer)] : [closeTokenAccount(from, signer.address, signer)];
      await sim.act(`${who} sends back ${Number(amount) / 1e6} BRS`, who, ixs, { tolerate: true });
    }
    const lamports = (await sim.account(signer.address))?.lamports ?? 0n;
    if (lamports > FEE) await sim.sweepSol(who, to.returnSol, lamports - FEE);
  }
}
