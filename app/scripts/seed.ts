/**
 * Seed a LOCAL validator into the /demo starting state (docs/spec.md, "Seed
 * scenario"):
 *
 *   - a funded reserve: MUTAV's capital wallet deposits R$30,000 through the
 *     FIFO queue, the admin fulfils it and the shares are claimed;
 *   - two guarantees (R$22,000 of cover against R$30,000; at c = 0.10 they
 *     need R$2,200 of coverage);
 *   - one paid guarantee fee (R$1,000 gross, 20% take to the treasury);
 *   - one month of issuer income (ADR 0017): Nora's R$1,500 lands in the
 *     income inbox, the operator sweeps R$1,200 of it per the statement and
 *     R$300 stays untracked in the inbox, for the /operator form;
 *   - one settled claim (filed → paid → settled by PIX) for the timeline.
 *
 * The under-coverage scenario for demo step 5 is a toggle
 * (`bun scripts/localnet.ts scenario under-covered|normal`), so step 2 can
 * still register guarantees first.
 *
 * Usage (against a validator already running with the program loaded):
 *   bun scripts/seed.ts --url http://127.0.0.1:8899 [--keys-dir DIR] [--admin-keypair PATH] [--operator PUBKEY]
 * Normally run through `bun run localnet:up`.
 *
 * Localnet only: refuses any non-local URL. App-side instructions are built
 * by the app's own composer (lib/server/compose.ts), exactly as the UI builds
 * them; the protocol's deploy composers build `initialize` and the root.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { address, createSolanaRpc, type Address, type KeyPairSigner } from "@solana/kit";
import {
  agencyKey,
  buildAllowlist,
  fetchPendingConfigChange,
  fetchProtocolConfig,
  fetchReserveConfig,
  filingPda,
  pendingConfigPda,
  findIncomeInboxAddress,
  findReserveAddresses,
  getProposeOperatorInstruction,
  operatorKeyPda,
  MUTAV_PROGRAM_ADDRESS,
  TOKEN_PROGRAM_ADDRESS,
} from "@mutav-finance/mutav-protocol-solana";
import { readReserve } from "../lib/server/chain";
import { composeInstructions, withComputeUnitLimit } from "../lib/server/compose";
import { serverEnv } from "../lib/server/env";
import { demoRefsRoot, randomRef, REF } from "../lib/refs";
import { bytesToHex, fromHex } from "../lib/serde";
import type { TxRequest } from "../lib/tx-kinds";
import { assertLocal, defaultKeysDir, localKeys, protocolLib, signAndSend, type Role } from "./lib/local";

const BRL = 1_000_000n;
const log = (s: string) => console.log(`  · ${s}`);

export type SeedResult = {
  url: string;
  programId: string;
  config: string;
  reserveMint: string;
  allowlist: string[];
  keysDir: string;
  keys: Record<Role, { path: string; address: string }>;
  operator: string;
  /** What the operator keeps off-chain: agency label → opaque id, lease → refs_root salt. */
  operatorRefs: { agencyIds: Record<string, string>; refsSalts: Record<string, string> };
};

export function appEnv(url: string, config?: string, allowlist: string[] = []) {
  return serverEnv({
    NEXT_PUBLIC_CLUSTER: "localnet",
    RPC_URL: url,
    PROGRAM_ID: MUTAV_PROGRAM_ADDRESS,
    CONFIG_ADDRESS: config,
    ALLOWLIST: allowlist.join(","),
  });
}

/** Compose with the app's composer, sign with a local key, send. */
/** `rentPayer`: the second signer that pays rent where the program refuses the operator (plan D28). */
async function act(url: string, config: string, allowlist: string[], signer: KeyPairSigner, req: TxRequest, label: string, rentPayer?: KeyPairSigner) {
  const env = appEnv(url, config, allowlist);
  const reserve = await readReserve(env);
  const ixs = withComputeUnitLimit(req, await composeInstructions(req, signer.address, { reserve, allowlist, env, rentPayer: rentPayer?.address }));
  const sig = await signAndSend(createSolanaRpc(url), signer.address, rentPayer && ixs.some((ix) => ix.accounts?.some((m) => m.address === rentPayer.address)) ? [signer, rentPayer] : [signer], ixs);
  log(`${label} (${sig.slice(0, 10)}…)`);
  return sig;
}

export async function seed(opts: { url: string; keysDir?: string; adminKeypair?: string; operator?: string }): Promise<SeedResult> {
  const url = assertLocal(opts.url);
  const p = await protocolLib();
  const keysDir = opts.keysDir ?? defaultKeysDir();
  const k = await localKeys(keysDir, p.run, opts.adminKeypair ? { admin: opts.adminKeypair } : {});
  const rpc = createSolanaRpc(url);
  const s = (r: Role) => k[r].signer;

  console.log("\n== seed: wallets and the test BRS mint");
  for (const r of ["admin", "operator", "pauser", "capital"] as Role[]) await p.airdrop(rpc, s(r).address, 10);
  const cliConfig = join(keysDir, "cli.yml");
  writeFileSync(cliConfig, `json_rpc_url: "${url}"\nwebsocket_url: ""\nkeypair_path: "${k.deployer.path}"\ncommitment: confirmed\n`);
  const spl = (args: string[]) => p.run(["spl-token", "--config", cliConfig, "--fee-payer", k.deployer.path, ...args], { quiet: true });
  // Like Nora's BRS: 6 decimals and a freeze authority (here the local deployer).
  const mint = address(JSON.parse(spl(["create-token", "--decimals", "6", "--enable-freeze", "--output", "json"])).commandOutput.address);
  const ata = async (owner: Address) => {
    spl(["create-account", mint, "--owner", owner]);
    return p.associatedTokenAddress(owner, mint);
  };
  const treasury = await ata(s("treasuryOwner").address);
  const payments = await ata(s("paymentsOwner").address);
  spl(["mint", mint, "10000", await ata(s("operator").address)]);
  spl(["mint", mint, "60000", await ata(s("capital").address)]);
  // ADR 0038 d1: init_reserve takes the 10 BRS locked shares from the admin's account.
  spl(["mint", mint, "10", await ata(s("admin").address)]);
  log(`BRS mint ${mint} (freeze authority: local deployer)`);

  console.log("\n== seed: initialize the reserve (protocol deploy composers)");
  const allowlist = [s("capital").address];
  const cfg = p.parseConfig({
    cluster: "localnet",
    programId: MUTAV_PROGRAM_ADDRESS,
    reserveMint: mint,
    reserveTokenProgram: p.TOKEN_PROGRAM,
    // Localnet: one throwaway key stands in for both multisigs (the admin
    // signs directly); the parser needs their members and threshold.
    squads: { multisig: s("deployer").address, vaultIndex: 0, members: [s("admin").address], threshold: 1, timeLockFloorSecs: 0 },
    upgradeSquads: { multisig: s("deployer").address, vaultIndex: 0, members: [s("admin").address], threshold: 1, timeLockFloorSecs: 0 },
    admin: s("admin").address,
    upgradeAuthority: s("admin").address,
    operator: s("operator").address,
    pauser: s("pauser").address,
    mutavCapitalWallet: s("capital").address,
    treasuryAccount: treasury,
    paymentsAccount: payments,
    // c = 0.10 and the caps of scripts/devnet/devnet.example.json (ADR 0016),
    // so localnet mirrors devnet.
    coverageRatioBps: 1_000,
    feeTakeBps: 2_000,
    // The protocol floors (plan D12) and a rent collector (D29; reclaim stays off).
    minCoverageRatioBps: 1_000,
    maxCoverAdjustBpsCeiling: 5_000,
    rentCollector: s("treasuryOwner").address,
    // The short-delays build (checked below): initialize_protocol writes 60 s.
    configDelaySecs: 60,
    reserveIndex: 0,
    jurisdiction: "BR",
    settleGraceSecs: "2592000",
    caps: {
      maxTvl: "300000000000",
      maxCoverPerGuarantee: "40000000000",
      maxClaimPerCall: "10000000000",
      maxClaimPerPeriod: "20000000000",
      minRequest: "1000000000",
      maxRequest: "100000000000",
      maxNavMoveBps: 10_000,
      // ADR 0038 d2 (founder decision 2026-12-08): R$1.35M per 31 days; the demo registrations (~R$35k) sit far under it.
      maxNewCoverPerPeriod: "1350000000000",
    },
    allowlist,
  });
  // Localnet: the admin key is also the upgrade authority (localnet.ts deploys with it).
  await p.send(rpc, s("admin"), [await p.composeInitializeProtocol(cfg, { upgradeAuthority: s("admin"), payer: s("admin") })]);
  await p.send(rpc, s("admin"), await p.composeCreateProduct(cfg, s("admin")));
  await p.send(rpc, s("admin"), [p.setComputeUnitLimitInstruction(p.INIT_RESERVE_COMPUTE_UNIT_LIMIT), await p.composeInitReserve(cfg, s("admin"))]);
  await p.send(rpc, s("admin"), await p.composeSetNewCoverBudget(cfg, s("admin")));
  await p.send(rpc, s("admin"), [await p.composePromoteReserve(cfg, s("admin"))]);
  const tree = await buildAllowlist(allowlist);
  await p.send(rpc, s("admin"), [await p.composeSetAllowlistRoot(cfg, tree.root, s("admin"))]);
  const reserveAddrs = await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS });
  const config = reserveAddrs.config;
  log(`ProtocolConfig ${reserveAddrs.protocol}, reserve 0 ReserveConfig ${config}, product 1 v1 created`);
  const delay = (await fetchProtocolConfig(rpc, reserveAddrs.protocol)).data.configDelaySecs;
  if (delay > SHORT_DELAY_SECS)
    throw new Error(`config_delay_secs is ${delay} s: build the program with \`anchor build --ignore-keys -p mutav -- --features short-delays\` for localnet (ADR 0038 loosenings would wait ${delay} s)`);

  console.log("\n== seed: MUTAV capital in (request → fulfil → claim shares)");
  // The local deployer pays the operator's rent (plan D28: never the operator key).
  const go = (who: Role, req: TxRequest, label: string) => act(url, config, allowlist, s(who), req, label, who === "operator" ? s("deployer") : undefined);
  // init_reserve starts in the sandbox (plan D6: max TVL R$10k, max request R$1k); raise them to the file's caps.
  // Raising them is a loosening (ADR 0038 d7): proposed now, activated after config_delay_secs (60 s with short-delays).
  await go("admin", { kind: "set_reserve_config", caps: { maxTvl: 300_000n * BRL, maxRequest: 100_000n * BRL } }, "set_reserve_config: propose the caps out of the sandbox");
  await activatePending(url, config, s("pauser"));
  // Product activation waits the config delay from its creation (audit #5 NEW-P2-2); activatePending just waited longer.
  await p.send(rpc, s("admin"), await p.composeActivateProduct(cfg, s("admin")));
  await go("capital", { kind: "request_deposit", assets: 30_000n * BRL }, "request_deposit R$30,000 from the capital wallet");
  await go("admin", { kind: "fulfil_deposits", count: 1 }, "fulfil_deposits (admin)");
  await go("capital", { kind: "claim_shares", seq: 0n }, "claim_shares");

  console.log("\n== seed: three guarantees");
  // Opaque random agency ids, held by the operator (here, this run).
  // Opaque agency ids and refs_root salts, kept by the operator (here, for
  // this run, returned in the seed result) so each refs_root can be re-checked.
  const agencyIds = new Map<string, string>();
  const agencyId = (agency: string) => agencyIds.get(agency) ?? (agencyIds.set(agency, randomRef()), agencyIds.get(agency)!);
  const refsSalts = new Map<string, string>();
  const refsSalt = (lease: string) => refsSalts.get(lease) ?? (refsSalts.set(lease, randomRef()), refsSalts.get(lease)!);
  const lease = async (leaseLabel: string, agency: string, rent: bigint) =>
    go(
      "operator",
      {
        kind: "register_guarantee",
        id: await REF.guaranteeId(leaseLabel),
        agencyId: agencyId(agency),
        refsHash: await demoRefsRoot(leaseLabel, refsSalt(leaseLabel)),
        defaultCover: 3n * rent * BRL,
        exitCover: rent * BRL,
      },
      `register_guarantee ${leaseLabel} (${agency}, rent R$${rent})`,
    );
  await lease("lease-sp-001", "Imobiliária Paulista", 2_500n);
  await lease("lease-rj-001", "Rio Imóveis", 3_000n);
  // Enough cover (R$38,000 in all) that the under-covered scenario (c = 1.0)
  // puts coverage required above the stable assets (about R$29,500).
  await lease("lease-mg-001", "Minas Lar", 4_000n);

  console.log("\n== seed: one guarantee fee");
  await go("operator", { kind: "contribute_fees", invoiceRefHash: await REF.invoice("INV-2026-0001"), amount: 1_000n * BRL }, "contribute_fees R$1,000 (20% take to the treasury)");

  console.log("\n== seed: one month of issuer income (ADR 0017)");
  // Nora pays the income inbox (here: the local mint authority mints into it).
  // The seeded reserve mint is classic SPL Token, so the inbox is derived under it.
  const inbox = await findIncomeInboxAddress({ vaultAuthority: reserveAddrs.vaultAuthority, reserveMint: mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  spl(["mint", mint, "1500", inbox]);
  log(`Nora pays R$1,500 into the income inbox ${inbox}`);
  await go("operator", { kind: "sweep_income", incomeRefHash: await REF.income("NORA-202609-01"), period: 202_609, amount: 1_200n * BRL }, "sweep_income R$1,200 (statement 2026-09); R$300 stays in the inbox");

  console.log("\n== seed: one settled claim (timeline history)");
  // lease-sp-001 is seq 0 of its agency's book (ADR 0036).
  const guarantee = { agencyKey: bytesToHex(await agencyKey(fromHex(agencyId("Imobiliária Paulista")))), agencySeq: 0 };
  const notice = await REF.notice("notice-sp-001-2026-09");
  await go("operator", { kind: "file_claim", ...guarantee, leg: 1, amount: 2_500n * BRL, noticeRefHash: notice, debtCalcHash: await REF.debtCalc("calc-sp-001-2026-09", 2_500n * BRL), accruedUntilTs: Math.floor(Date.now() / 1000) - 86_400 }, "file_claim R$2,500 (default leg)");
  // Filed within 60 days of registration (ADR 0032 rule 4b, plan 2.12c): the admin approves the exact amount first.
  const filing = await filingPda({ reserveConfig: config, agencyKey: fromHex(guarantee.agencyKey), agencySeq: guarantee.agencySeq, noticeRefHash: fromHex(notice) }, { programAddress: MUTAV_PROGRAM_ADDRESS });
  await go("admin", { kind: "approve_claim", ...guarantee, filing }, "approve_claim R$2,500 (registration cooldown)");
  await go("operator", { kind: "pay_claim", ...guarantee, leg: 1, amount: 2_500n * BRL, noticeRefHash: notice }, "pay_claim R$2,500");
  await go("operator", { kind: "settle_payout", ...guarantee, noticeRefHash: notice, pixE2eHash: await REF.pixE2e("E1234567820261006120000demo0001") }, "settle_payout (PIX E2E hash)");

  const operator = s("operator").address as string;
  if (opts.operator) {
    console.log("\n== seed: hand the operator role to your wallet");
    const op = address(opts.operator);
    await p.airdrop(rpc, op, 10);
    spl(["mint", mint, "10000", await ata(op)]);
    const a = reserveAddrs;
    // Two-step handover (ADR 0020, ADR 0033): the admin proposes; the wallet
    // accepts with `accept_operator` within 72 hours (it holds its own key).
    await signAndSend(rpc, s("admin").address, [s("admin")], [
      getProposeOperatorInstruction({ admin: s("admin"), payer: s("admin"), operatorKey: await operatorKeyPda(op, { programAddress: MUTAV_PROGRAM_ADDRESS }), protocol: a.protocol, reserveConfig: config, state: a.state, eventAuthority: a.eventAuthority, program: MUTAV_PROGRAM_ADDRESS, key: op }),
    ]);
    log(`propose_operator: operator = ${op} (funded with 10 SOL and R$10,000 BRS); sign accept_operator from that wallet to take the role`);
  }

  await go("pauser", { kind: "refresh" }, "refresh (publish NAV, coverage and mode)");

  const keys = Object.fromEntries(Object.entries(k).map(([r, v]) => [r, { path: v.path, address: v.signer.address }])) as unknown as SeedResult["keys"];
  return { url, programId: MUTAV_PROGRAM_ADDRESS, config, reserveMint: mint, allowlist, keysDir, keys, operator, operatorRefs: { agencyIds: Object.fromEntries(agencyIds), refsSalts: Object.fromEntries(refsSalts) } };
}

/** Localnet builds use `--features short-delays`: config loosenings wait 60 s. */
const SHORT_DELAY_SECS = 60n;

/** Wait until `target`'s pending config change is ready on the validator's clock, then `refresh` + `activate_config_change` it (permissionless: `signer` pays the fee; the rent goes back to the proposer). */
export async function activatePending(url: string, target: Address, payer: KeyPairSigner) {
  const p = await protocolLib();
  const rpc = createSolanaRpc(url);
  const reserve = (await fetchReserveConfig(rpc, (await findReserveAddresses(0, { programAddress: MUTAV_PROGRAM_ADDRESS })).config)).data;
  const pending = await fetchPendingConfigChange(rpc, await pendingConfigPda(target, { programAddress: MUTAV_PROGRAM_ADDRESS }));
  const readyAt = BigInt(pending.data.readyAt);
  log(`waiting for the pending config change to be ready at ${new Date(Number(readyAt) * 1000).toISOString()}`);
  const deadline = Date.now() + 180_000;
  for (;;) {
    // The Clock sysvar's unix_timestamp (offset 32): what the program compares to ready_at.
    const clock = (await rpc.getAccountInfo(address("SysvarC1ock11111111111111111111111111111111"), { encoding: "base64", commitment: "confirmed" }).send()).value;
    const now = clock ? Buffer.from(clock.data[0], "base64").readBigInt64LE(32) : 0n;
    if (now > readyAt) break;
    if (Date.now() > deadline) throw new Error(`validator clock did not reach ready_at ${readyAt} in 180 s`);
    await Bun.sleep(2_000);
  }
  await p.send(rpc, payer, await p.composeActivateConfigChange({ programId: MUTAV_PROGRAM_ADDRESS, reserveIndex: 0 }, { reserve }, target, pending.data.payer));
  log("activate_config_change (permissionless; after refresh)");
}

/**
 * Demo step 5: raise the coverage ratio to c = 1.0 (the program maximum) so
 * the reserve is under-covered: the seeded remaining cover (about R$35,500)
 * exceeds the stable assets (about R$29,500). Or restore it. Then refresh.
 */
export async function setScenario(url: string, keysDir: string, scenario: "under-covered" | "normal", config: string) {
  assertLocal(url);
  const p = await protocolLib();
  const k = await localKeys(keysDir, p.run);
  // Restores the seeded c = 0.10 (ADR 0016).
  const ratio = scenario === "under-covered" ? 10_000 : 1_000;
  await act(url, config, [], k.admin.signer, { kind: "set_reserve_config", coverageRatioBps: ratio }, `set_reserve_config coverage_ratio_bps = ${ratio}`);
  // Lowering c is a loosening (ADR 0038 d7): it was proposed; activate it after the 60 s delay.
  if (scenario === "normal") await activatePending(url, address(config), k.pauser.signer);
  await act(url, config, [], k.pauser.signer, { kind: "refresh" }, "refresh");
}

if (import.meta.main) {
  const args = Object.fromEntries(
    process.argv.slice(2).reduce<[string, string][]>((acc, a, i, all) => (a.startsWith("--") ? [...acc, [a.slice(2), all[i + 1] ?? ""]] : acc), []),
  );
  const r = await seed({ url: args.url ?? "http://127.0.0.1:8899", keysDir: args["keys-dir"], adminKeypair: args["admin-keypair"], operator: args.operator });
  console.log(JSON.stringify(r, null, 2));
}
