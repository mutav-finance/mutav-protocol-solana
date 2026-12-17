/**
 * P10: the protocol admin and the upgrade authority held by round 1's Squads
 * multisigs. The runner never signs for a member: it writes each proposal as
 * `/admin` exports it, with a draft intent, stops, and checks the chain when
 * it is run again after people executed it. On localnet there is no Squads:
 * the same instructions are built and checked as exports, then the throwaway
 * protocol admin sends them.
 */
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createNoopSigner, type Address, type Instruction } from "@solana/kit";
import { getAcceptAdminInstruction, productPda, programDataUpgradeAuthority, withOperatorKeyMarkers } from "@mutav-finance/mutav-protocol-solana";
import { DEST_PAYMENTS, programDataAddress } from "../../../../scripts/devnet/lib/compose";
import { programDataHash } from "../../../../scripts/devnet/lib/hash";
import { decodeSquadsMultisig } from "../../../../scripts/devnet/lib/squads";
import { productRulesHash } from "../../../../scripts/governance/lib/checks";
import { parseExpectedState } from "../../../../scripts/governance/lib/expected";
import { assertOnlyVaultSigns, composeVaultExport, proposalIntent } from "../../../lib/server/squads";
import { serverEnv } from "../../../lib/server/env";
import { bytesToHex } from "../../../lib/serde";
import { acceptAdmin, cancelDestination, cancelPendingRole, pause, proposeAdmin, proposeDestination, proposeOperator, proposePauser, unpause } from "../actions";
import { topUp } from "../bank";
import type { Sim } from "../engine";
import { REPO_ROOT } from "../guard";
import { freshReserve, NONE, PROGRAM, protocolAccounts, protocolConfig, reserveParam, type G, type Reserve } from "../reserve";
import { veto } from "./claims";

/** Not a failure: the phase goes on when people have executed what it wrote. */
export class WaitingForSigners extends Error {
  override name = "WaitingForSigners";
}

type Multisig = { address: Address; vaultIndex: number; vault: Address };
/** Round 1's multisigs, from the committed record (addresses only). */
const governance = () => JSON.parse(readFileSync(join(REPO_ROOT, "governance", "expected-state.devnet.json"), "utf8")) as { multisigs: { admin: Multisig; upgrade: Multisig } } & Record<string, unknown>;

/** `ixs` with the throwaway protocol admin's place taken by the vault: what the multisig executes. */
export const asVault = (ixs: Instruction[], admin: Address, vault: Address): Instruction[] =>
  ixs.map((ix) => ({ ...ix, accounts: ix.accounts?.map((m) => ({ address: m.address === admin ? vault : m.address, role: m.role })) }) as Instruction);

/**
 * What round 1's multisigs wait today, in seconds (founder decision, 2026-12-15): below ADR 0020's
 * devnet floors, for this throwaway program only. A real deploy keeps those floors (`config.ts`).
 */
export const SIM_TIME_LOCKS = { admin: 60, upgrade: 120 } as const;

type Step = { id: string; title: string; build: () => Promise<Instruction[]>; done: () => Promise<boolean> };

export async function P10(sim: Sim) {
  const { at, caps } = sim.amounts;
  const { keys: k } = sim;
  const { admin: adminMs, upgrade: upgradeMs } = governance().multisigs;
  const vault = adminMs.vault;
  const live = sim.session.cluster === "devnet";
  const dir = join(sim.run.dir, "p10");
  mkdirSync(dir, { recursive: true });

  if (live) await timeLocks(sim, adminMs, upgradeMs);

  // A reserve with one of each thing the proposals act on.
  const r = await freshReserve(sim, { deposits: [["capital", at(20_000)], ["investorA", at(10_000)]] });
  const main: G = { agency: "main" };
  await r.newGuarantee(main, [at(10_000)]);
  const small = ["one", "two", "three", "four"];
  for (const notice of [...small, "vetoed"]) await sim.ok(`41.${notice}`, "operator", () => r.fileClaim(main, { amount: at(500), notice }));
  if (!sim.isDone("48.queued")) await topUp(sim, "investorB", at(1_000), r.mint);
  await sim.ok("48.queued", "investorB", () => r.requestDeposit("investorB", at(1_000)));
  // Twice the minimum: the filed claims already lowered what a share is worth.
  await sim.ok("52.queued", "investorA", () => r.requestRedeem("investorA", at(2_000)));

  /** One proposal: exported and waited for on devnet, sent by the throwaway key on localnet. */
  const propose = async (s: Step) => {
    if (sim.isDone(s.id)) return;
    if (!live) {
      await sim.check(`${s.id}-export`, `"${s.title}" needs no signer but the vault`, async () => {
        assertOnlyVaultSigns(asVault(await s.build(), k.admin.address, vault), vault);
        return true;
      });
      await sim.ok(s.id, "admin", s.build);
      return;
    }
    if (await s.done()) return sim.check(s.id, `"${s.title}" executed by the admin multisig`, () => true);
    const ixs = asVault(await s.build(), k.admin.address, vault);
    const env = serverEnv({ NEXT_PUBLIC_CLUSTER: "devnet", RPC_URL: sim.session.url, PROGRAM_ID: sim.session.programId, RESERVE_INDEX: String(r.index), SQUADS_MULTISIG: adminMs.address });
    const { tx, index } = await composeVaultExport(env, ixs);
    const expected = join(dir, "expected-state.json");
    const intent = join(dir, `${s.id}.intent.json`);
    writeFileSync(expected, JSON.stringify(await expectedState(sim, r), null, 2) + "\n");
    writeFileSync(join(dir, `${s.id}.base58`), tx + "\n");
    writeFileSync(intent, JSON.stringify({ ...proposalIntent(env, index, s.title, ixs), minTimeLockSecs: SIM_TIME_LOCKS.admin }, null, 2) + "\n");
    throw new WaitingForSigners(
      `P10 needs the admin multisig: ${s.title}\n` +
        `  1. Create a proposal from ${join(dir, `${s.id}.base58`)} (Squads app, TX Builder, "Import base58 encoded tx"). It takes index ${index} if nobody creates another first; otherwise run this phase again.\n` +
        `  2. Each member checks it, in ${REPO_ROOT}:\n` +
        `     bun run verify-proposal --cluster devnet --rpc "$RPC_URL" --multisig ${adminMs.address} --index ${index} --intent ${intent} --expected ${expected}\n` +
        (s.id === "8.via-squads" ? `     The same command with another proposal's intent must end without a MATCH: try it once, and write the result down.\n` : "") +
        // ADR 0040: verify-proposal refuses a protocol admin that is not a time-locked Squads vault, and this key is not one.
        (s.id === "20.back" ? `     It must end with exactly one difference: the new protocol admin is not the vault of a Squads multisig. That is true here, and allowed only for this throwaway program; any other difference means do not approve.\n` : "") +
        `  3. Approve twice, wait for the time lock, execute.\n` +
        `  4. Run this phase again: it checks the result on chain and goes on.`,
    );
  };

  // 20, 21 the handover to the vault. Nobody here can sign for it, so its two attempts are simulated.
  const base = await protocolAccounts();
  const accept = () => withOperatorKeyMarkers(getAcceptAdminInstruction({ ...base, newAdmin: createNoopSigner(vault) }), [vault], PROGRAM);
  await sim.ok("20.vault", "admin", () => proposeAdmin(sim, vault));
  await sim.simulatedAs("21.vault-early", vault, "admin vault", accept, "HandoverNotReady");
  if (!sim.isDone("21.vault-ready")) await sim.until((await protocolConfig(sim)).pendingAdminReadyAt, "the handover to the vault");
  await sim.simulatedAs("21.vault-ready", vault, "admin vault", accept, "ok");
  if (live) {
    await propose({ id: "21.vault", title: "accept_admin: the vault becomes the protocol admin", build: async () => [await accept()], done: async () => (await protocolConfig(sim)).admin === vault });
    for (const [row, build] of [["8", () => r.set([{ __kind: "MaxTvl", fields: [caps.maxTvl as bigint] }])], ["15", () => proposeOperator(r, k.operator2.address)], ["25", () => pause(sim, "admin")], ["42", () => r.approve(main, "one")], ["50", () => r.fulfilDeposits(1)]] as const) {
      await sim.refused(`${row}.throwaway-protocol-admin`, "admin", build, "Unauthorized");
    }
  } else await sim.ok("22.vault", "admin", () => cancelPendingRole(sim, "admin", 3));

  // Each kind of protocol-admin action once, through the multisig.
  const lower = at(900_000);
  const view = () => r.view();
  await propose({ id: "8.via-squads", title: "Lower max_tvl", build: () => r.set([{ __kind: "MaxTvl", fields: [lower] }]), done: async () => (await view()).config.caps.maxTvl === lower });
  await propose({
    id: "9.via-squads", title: "Propose max_tvl back up", build: async () => [await r.propose([reserveParam({ __kind: "MaxTvl", fields: [caps.maxTvl as bigint] })])],
    done: async () => (await r.pending()) !== null,
  });
  if (!sim.isDone("10.via-squads")) await r.untilReady();
  await sim.ok("10.via-squads", "outsider", () => r.activate());
  await propose({ id: "50.via-squads", title: "Fill one deposit", build: async () => [await r.fulfilDeposits(1)], done: async () => (await view()).state.depositHead > 2n });
  const approved = async (notice: string) => ((await r.filing(main, notice))?.approvedAmount ?? 0n) !== 0n;
  await propose({ id: "42.via-squads", title: "Approve four claims", build: () => Promise.all(small.map((n) => r.approve(main, n))), done: async () => (await Promise.all(small.map(approved))).every(Boolean) });
  await propose({ id: "42.via-squads-vetoed", title: "Approve one claim, which a guardian then vetoes", build: async () => [await r.approve(main, "vetoed")], done: () => approved("vetoed") });
  await sim.ok("43.after-squads", "guardian1", () => veto(r, main, "vetoed", "guardian1"));
  await propose({ id: "54.via-squads", title: "Fill one redemption", build: async () => [await r.fulfilRedeems(1)], done: async () => (await view()).state.redeemHead > 0n });
  const candidate = await topUp(sim, "spareOwner", 0n, r.mint);
  await propose({ id: "28.via-squads", title: "Propose a payments account, which a guardian then vetoes", build: async () => [await proposeDestination(r, DEST_PAYMENTS, candidate)], done: async () => (await view()).config.pendingPaymentsAt !== 0n });
  await sim.ok("30.after-squads", "guardian1", () => cancelDestination(r, DEST_PAYMENTS, "guardian1"));
  await sim.ok("25.before-squads", "guardian1", () => pause(sim, "guardian1"));
  await propose({ id: "26.via-squads", title: "Unpause", build: async () => [await unpause(sim)], done: async () => (await protocolConfig(sim)).paused === 0 });

  if (live) await upgrade(sim, r, upgradeMs, dir);
  // A claim still pays, whoever holds the authorities and whichever build runs.
  for (const n of small) await sim.ok(`44.${n}`, "operator", () => r.pay(main, n));

  // The vault hands the role back, so the wind-down and the sweep need no more signatures.
  if (live) {
    await propose({ id: "20.back", title: "propose_admin: hand the role back to the simulation's key", build: async () => [await proposeAdmin(sim, k.admin.address)], done: async () => (await protocolConfig(sim)).pendingAdmin === k.admin.address || (await protocolConfig(sim)).admin === k.admin.address });
    if (!sim.isDone("21.back")) await sim.until((await protocolConfig(sim)).pendingAdminReadyAt, "the handover back");
    await sim.ok("21.back", "admin", () => acceptAdmin(sim, "admin"));
  }
  await sim.ok("47.vetoed", "admin", () => r.withdraw(main, "vetoed"));
  await sim.ok("51.via-squads", "investorB", () => r.claimShares("investorB", 2n));
  await sim.ok("55.via-squads", "investorA", () => r.claimAssets("investorA", 0n));
  await r.exitChecks(["main"]);
  await r.windDown([main]);

  // The protocol's own 72 h timers for P11: an expired protocol admin and, with the seat emptied first, an expired pauser.
  if ((await protocolConfig(sim)).pauser !== NONE) await r.change("empty-pauser-seat", () => [{ __kind: "RevokePauser", old: k.pauser.address }], "protocol");
  await sim.ok("18.to-expire", "admin", () => proposePauser(sim, k.pauser2.address));
  await sim.ok("20.to-expire", "admin", () => proposeAdmin(sim, k.admin2.address));
  const p = await protocolConfig(sim);
  if (p.pendingAdmin !== NONE) sim.timer("protocol-handovers", p.pendingAdminExpiresAt, "the protocol-admin and pauser proposals expire");
}

/** Each multisig must still wait: the proposals go through a time lock, however short. */
async function timeLocks(sim: Sim, admin: Multisig, upgrade: Multisig) {
  for (const [name, m, floor] of [["admin", admin, SIM_TIME_LOCKS.admin], ["upgrade", upgrade, SIM_TIME_LOCKS.upgrade]] as const) {
    if (sim.isDone(`0.time-lock-${name}`)) continue;
    const account = await sim.account(m.address);
    if (!account) throw new Error(`the ${name} multisig ${m.address} is not on this cluster`);
    const { timeLock } = decodeSquadsMultisig(account.data);
    if (timeLock < floor) throw new WaitingForSigners(`P10 needs the ${name} multisig ${m.address} at a time lock of at least ${floor} s; it has ${timeLock} s. Its members raise it in the Squads app, then run this phase again.`);
    await sim.check(`0.time-lock-${name}`, `the ${name} multisig waits at least ${floor} s`, () => true);
  }
}

/** The upgrade authority to its vault, one upgrade through it, and the watch. The Solana CLI and the members sign; nothing here does. */
async function upgrade(sim: Sim, r: Reserve, ms: Multisig, dir: string) {
  const at = await programDataAddress(r.a.program);
  const programData = async () => (await sim.account(at))!.data;
  const key = join(sim.run.keysDir, "deployer.json");
  const program = sim.session.programId;
  const authority = programDataUpgradeAuthority(await programData());
  if (authority !== ms.vault) {
    throw new WaitingForSigners(
      `P10 hands the upgrade authority of ${program} to the upgrade vault ${ms.vault}. Run, with RPC_URL set to the run's RPC:\n` +
        `  solana program set-upgrade-authority ${program} --upgrade-authority ${key} --new-upgrade-authority ${ms.vault} --skip-new-upgrade-authority-signer-check --keypair ${key} --url "$RPC_URL"\n` +
        `Then run this phase again.`,
    );
  }
  await sim.check("0.upgrade-authority", "the upgrade vault holds the upgrade authority", () => true);
  // What P1 to P9 ran, recorded at build time: a hash read here could already be the new binary's.
  const before = sim.run.state.values["build/hash"];
  if (!before) throw new Error("the run has no build hash: build it with `sim build`");
  if (!sim.isDone("0.upgraded") && programDataHash(await programData()) === before) {
    throw new WaitingForSigners(
      `P10 runs one upgrade of ${program} through the upgrade multisig ${ms.address} (its time lock is at least ${SIM_TIME_LOCKS.upgrade} s). Build the next short-delays binary in ${REPO_ROOT} (the fix under test, or a rebuild with a harmless change), then, with RPC_URL set:\n` +
        `  solana program write-buffer target/deploy/mutav.so --buffer-authority ${key} --keypair ${key} --url "$RPC_URL"\n` +
        `  solana program set-buffer-authority <BUFFER> --buffer-authority ${key} --new-buffer-authority ${ms.vault} --keypair ${key} --url "$RPC_URL"\n` +
        `  bun scripts/release/upgrade-proposal.ts --url "$RPC_URL" --confirm-cluster devnet --program ${program} --buffer <BUFFER> --multisig ${ms.address} --expected-hash <sha256 of the binary> --out ${join(dir, "upgrade-proposal.json")}\n` +
        `Members check, approve and execute it. Then run this phase again: every account must still decode, and the claims still pay.`,
    );
  }
  await sim.check("0.upgraded", "another binary runs, and the reserve and its protocol still decode", async () => programDataHash(await programData()) !== before && (await r.view()).config.reserveIndex === r.index);
  const expected = join(dir, "expected-state.json");
  writeFileSync(expected, JSON.stringify(await expectedState(sim, r), null, 2) + "\n");
  sim.say(
    `\n  By hand, in ${REPO_ROOT}, and noted in the findings:\n` +
      `  - the governance watch is clean, then reports one value changed in the file on purpose:\n    bun run governance-watch --expected ${expected} --url "$RPC_URL" --confirm-cluster devnet\n` +
      `  - the app shows the runner's numbers: in app/, PROGRAM_ID=${program} RESERVE_INDEX=${r.index} SQUADS_MULTISIG=${governance().multisigs.admin.address} bun run start\n`,
  );
}

/** What the watch and verify-proposal compare with: the committed multisigs, and the simulation's state as the chain has it now. */
export async function expectedState(sim: Sim, r: Reserve) {
  const { config: c, protocol: p } = await r.view();
  const { multisigs, pendingAdjustments, reserve } = governance();
  const data = (await sim.account(await programDataAddress(r.a.program)))!.data;
  const product = (await sim.account(await productPda(1, 1, PROGRAM)))!.data;
  const onChain = async (m: Multisig) => {
    const s = decodeSquadsMultisig((await sim.account(m.address))!.data);
    return { ...m, timeLockSecs: s.timeLock, lastKnownTransactionIndex: s.transactionIndex };
  };
  const state = {
    _comment: "Written by the devnet simulation (app/scripts/simulate.ts), from the chain. Never commit it.",
    cluster: "devnet",
    multisigs: { admin: await onChain(multisigs.admin), upgrade: await onChain(multisigs.upgrade) },
    program: { id: r.a.program, upgradeAuthority: multisigs.upgrade.vault, executableHash: programDataHash(data) },
    protocol: { ...p, address: r.addresses.protocol, admin: multisigs.admin.vault, guardians: p.guardians.filter((g) => g !== NONE), paused: p.paused !== 0 },
    reserveConfig: {
      ...c, address: r.addresses.config, jurisdiction: new TextDecoder().decode(Uint8Array.from(c.jurisdiction)), sandboxed: (c.statusFlags & 1) !== 0,
      investorAllowlistRoot: bytesToHex(Uint8Array.from(c.investorAllowlistRoot)), requiredAttestationType: bytesToHex(Uint8Array.from(c.requiredAttestationType)),
    },
    product: { productId: 1, version: 1, status: product[15], rulesSha256: productRulesHash(product) },
    reserve: { ...(reserve as object), tokenAccount: r.a.reserve },
    pendingAdjustments,
  };
  const json = JSON.parse(JSON.stringify(state, (_, v) => (typeof v === "bigint" ? String(v) : v)));
  parseExpectedState(json);
  return json as Record<string, unknown>;
}
