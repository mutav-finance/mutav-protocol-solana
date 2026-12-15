/**
 * Task 12 dry run against a throwaway `solana-test-validator`:
 *
 *   anchor build --ignore-keys -p mutav -- --features short-delays && bun scripts/devnet/dry-run.ts [--program-keypair <path>]
 *
 * It needs the `short-delays` test build (localnet and devnet only, never
 * deployed anywhere else), the build devnet runs: the config delay, the
 * destination delay and the admin handover delay are 60 s there, so the real
 * path runs in minutes. A default build is refused after `init_reserve`.
 * Rebuild without the feature before `cargo test -p mutav-tests`.
 *
 * `--program-keypair` defaults to target/deploy/mutav-keypair.json; it must
 * be the keypair of the declared program id (e.g.
 * ~/.config/solana/mutav/mutav-keypair.json). It is only handed to the
 * Solana CLI, which deploys to the local validator.
 *
 * deploy (deploy.ts) → initialize_protocol → create_product(1, 1) (its
 * activation waits the config delay, audit #5 NEW-P2-2) → init_reserve(0) (sandbox) →
 * init.ts's real promote step, refused while the roles and the root are not set
 * (audit #5 S-R4-5) → propose_operator, whose accept is refused before the
 * config delay (ADR 0040), then cancelled, so the first operator stays (a set
 * pauser is replaced only after the config delay too, audit #5 NEW-P2-1, so
 * the pauser stays) → set_guardians (one guardian) → set_allowlist_root →
 * destinations.ts (compliance): propose_destination(4), after which
 * activation is not yet composable and promote is still refused on
 * compliance_account → wait the 60 s destination delay on the validator's
 * clock → activate_pending_destination(4) → the promote step again, run as a
 * devnet config with one guardian and the compliance account, which now
 * passes → promote_reserve →
 * set_reserve_config (caps out of the sandbox) → post-deploy checks, plus one
 * allowlisted `request_deposit` to prove the root and proofs match the program
 * (plan §7.2).
 *
 * The Squads vault is stood in for by a throwaway in-memory key (no Squads
 * program locally): the same composers that write the devnet proposals build
 * these instructions, and the stand-in signs them here. Squads checks are
 * unit-tested on fixture data (scripts/test/squads.test.ts) and run for real
 * by verify.ts at the devnet deploy.
 *
 * The script starts the validator in a temp dir outside the repo, and always
 * stops it and deletes the dir, then asserts no validator is left running.
 */
import {
  address,
  generateKeyPairSigner,
  type Address,
  type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import {
  MUTAV_PROGRAM_ADDRESS,
  buildAllowlist,
  findDepositRequestPda,
  findReserveAddresses,
  getRequestDepositInstruction,
} from '../../clients/js/src';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { opt, parseArgs } from './lib/cli';
import { parseConfig, type DeployConfig } from './lib/config';
import {
  associatedTokenAddress,
  composeAcceptRole,
  composeActivateDestinations,
  composeCreateProduct,
  composeDestinationChanges,
  composeInitializeProtocol,
  composeInitReserve,
  composeProposeRoles,
  composeSetNewCoverBudget,
  composeSetAllowlistRoot,
  composeSetCaps,
  composeSetGuardians,
  ROLE_OPERATOR,
  programDataAddress,
  TOKEN_PROGRAM,
} from './lib/compose';
import { postDeployChecks } from './lib/checks';
import { CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT, INIT_RESERVE_COMPUTE_UNIT_LIMIT, setComputeUnitLimitInstruction } from './lib/compute';
import { run } from './lib/exec';
import { airdrop, assertNoProcess, LocalCluster, send, tempDir, type LocalRpc } from './lib/local';
import { accountData, fetchChain } from './lib/rpc';
import { deploy } from './deploy';
import { composeStep } from './init';

const RPC_PORT = 28899;
const URL = `http://127.0.0.1:${RPC_PORT}`;
const BRL = 1_000_000n;

/** `config_delay_secs`, `DESTINATION_DELAY_SECS` and `ADMIN_HANDOVER_DELAY_SECS` of the `short-delays` build. */
const SHORT_DELAY_SECS = 60n;

const step = (s: string) => console.log(`\n== ${s}`);

/** The Clock sysvar's `unix_timestamp` (offset 32): what the program compares to a ready time. */
async function chainNow(rpc: LocalRpc): Promise<bigint> {
  const clock = await accountData(rpc, address('SysvarC1ock11111111111111111111111111111111'), { commitment: 'confirmed' });
  if (!clock) throw new Error('the Clock sysvar is missing');
  return Buffer.from(clock).readBigInt64LE(32);
}

/** Waits until the validator's clock is past `readyAt`. */
async function waitUntil(rpc: LocalRpc, readyAt: bigint) {
  const deadline = Date.now() + 180_000;
  while ((await chainNow(rpc)) <= readyAt) {
    if (Date.now() > deadline) throw new Error(`the validator clock did not reach ${readyAt} in 180 s`);
    await Bun.sleep(2_000);
  }
}

/**
 * `spl-token` against the local validator. Its CLI config (in the temp dir)
 * names the deployer keypair file as the default signer: mint authority and
 * fee payer of the test mint.
 */
function splToken(cliConfig: string, deployer: string, args: string[]): string {
  return run(['spl-token', '--config', cliConfig, '--fee-payer', deployer, ...args], { quiet: true });
}

async function newSigners(n: number) {
  return Promise.all(Array.from({ length: n }, () => generateKeyPairSigner()));
}

export async function dryRun(programKeypair?: string) {
  const tmp = tempDir('mutav-dryrun-');
  const deployer = join(tmp.dir, 'deployer.json');
  run(['solana-keygen', 'new', '--no-bip39-passphrase', '--silent', '--force', '-o', deployer], { quiet: true });
  const deployerPubkey = run(['solana-keygen', 'pubkey', deployer], { quiet: true }).trim();
  const cliConfig = join(tmp.dir, 'cli.yml');
  writeFileSync(cliConfig, `json_rpc_url: "${URL}"\nwebsocket_url: ""\nkeypair_path: "${deployer}"\ncommitment: confirmed\n`);

  const validator = new LocalCluster(
    URL,
    [
      'solana-test-validator',
      '--ledger', join(tmp.dir, 'ledger'),
      '--reset',
      '--quiet',
      '--bind-address', '127.0.0.1',
      '--rpc-port', String(RPC_PORT),
      '--faucet-port', '29900',
      '--gossip-port', '28001',
      '--dynamic-port-range', '28002-28040',
      '--mint', deployerPubkey,
    ],
    join(tmp.dir, 'validator.log'),
  );

  try {
    step('start solana-test-validator');
    await validator.start();
    const rpc = validator.rpc;
    console.log(`validator pid ${validator.pid} at ${URL}`);

    // Stand-ins: the Squads vault, roles, money-account owners, investor.
    const [vault, op1, pause1, op2, capital, treasuryOwner, paymentsOwner, investor, guardian, compliance] = await newSigners(10);
    for (const s of [vault!, investor!]) await airdrop(rpc, s.address, 10);

    step('test BRS mint (classic SPL, 6 dp) and money accounts');
    const mint = address(
      JSON.parse(splToken(cliConfig, deployer, ['create-token', '--decimals', '6', '--output', 'json'])).commandOutput.address,
    );
    const ata = async (owner: Address) => {
      splToken(cliConfig, deployer, ['create-account', mint, '--owner', owner]);
      return associatedTokenAddress(owner, mint);
    };
    const treasury = await ata(treasuryOwner!.address);
    const payments = await ata(paymentsOwner!.address);

    // The same config shape as devnet.example.json, filled for this run.
    const standIn = { multisig: (await generateKeyPairSigner()).address, vaultIndex: 0, members: [vault!.address], threshold: 1, timeLockFloorSecs: 0 };
    const cfg: DeployConfig = parseConfig({
      cluster: 'localnet',
      programId: MUTAV_PROGRAM_ADDRESS,
      reserveMint: mint,
      reserveTokenProgram: TOKEN_PROGRAM,
      // One throwaway key stands in for both Squads vaults (no Squads program locally).
      squads: standIn,
      upgradeSquads: standIn,
      admin: vault!.address,
      upgradeAuthority: vault!.address,
      operator: op1!.address,
      pauser: pause1!.address,
      mutavCapitalWallet: capital!.address,
      treasuryAccount: treasury,
      paymentsAccount: payments,
      reserveIndex: 0,
      jurisdiction: 'BR',
      coverageRatioBps: 10_000,
      feeTakeBps: 2_000,
      minCoverageRatioBps: 1_000,
      maxCoverAdjustBpsCeiling: 5_000,
      rentCollector: capital!.address,
      // The short-delays build (checked after init_reserve): initialize_protocol writes 60 s.
      configDelaySecs: Number(SHORT_DELAY_SECS),
      settleGraceSecs: 30 * 86_400,
      caps: {
        maxTvl: '50000000000',
        maxCoverPerGuarantee: '30000000000',
        maxClaimPerCall: '10000000000',
        maxClaimPerPeriod: '20000000000',
        minRequest: '1000000000',
        maxRequest: '30000000000',
        maxNavMoveBps: 10_000,
        // ADR 0038 d2, founder decision 2026-12-08: R$1.35M per 31 days.
        maxNewCoverPerPeriod: '1350000000000',
      },
      allowlist: [capital!.address, investor!.address],
    });
    step('deploy (scripts/devnet/deploy.ts)');
    const { programId } = await deploy({
      url: URL,
      confirmCluster: undefined,
      payer: deployer,
      upgradeAuthority: vault!.address,
      cfg,
      localStandIn: true,
      ...(programKeypair ? { programKeypair } : {}),
    });

    const sendAs = (signer: TransactionSigner, ixs: Instruction[]) => send(rpc, signer, ixs);

    step('initialize_protocol (signed by the upgrade authority = vault stand-in)');
    await sendAs(vault!, [await composeInitializeProtocol(cfg, { upgradeAuthority: vault!, payer: vault! })]);

    step('create_product(1, 1) (activation waits the config delay: not run here)');
    await sendAs(vault!, await composeCreateProduct(cfg, vault!));

    step('init_reserve(0), in its sandbox');
    await sendAs(vault!, [setComputeUnitLimitInstruction(INIT_RESERVE_COMPUTE_UNIT_LIMIT), await composeInitReserve(cfg, vault!)]);
    await sendAs(vault!, await composeSetNewCoverBudget(cfg, vault!));
    const a = await findReserveAddresses(0, { programAddress: programId });
    const built = (await fetchChain(rpc, cfg)).protocol.configDelaySecs;
    if (built !== SHORT_DELAY_SECS) {
      throw new Error(`config_delay_secs is ${built} s: the dry run needs the short-delays build (\`anchor build --ignore-keys -p mutav -- --features short-delays\`); the default build's 48 h destination delay cannot pass here`);
    }

    // Audit #5 S-R4-5: init.ts's real promote step, as a devnet config with one guardian (the vetoer floor and
    // the guardian check apply off localnet). Before the roles, the guardian and the root it must refuse.
    // A devnet file names a compliance account (config.ts requires it); here a wallet never funded.
    const devnet: DeployConfig = { ...cfg, cluster: 'devnet', guardians: [guardian!.address], complianceAccount: compliance!.address };
    step('promote step before the roles and the root: refused');
    const refused = await composeStep(rpc, devnet, 'promote').then(
      () => null,
      (e: Error) => e.message,
    );
    if (!refused?.includes('refusing to promote')) throw new Error(`the promote step did not refuse: ${refused ?? 'it composed promote_reserve'}`);
    console.log(refused.split('\n').slice(0, 4).join('\n'));

    // The pauser is not rotated: replacing a set pauser waits the config delay (audit #5 NEW-P2-1).
    // ADR 0040: accept_operator waits config_delay_secs (60 s in this build), so the rotation is proposed,
    // its early accept refused and the proposal cancelled; the first operator stays.
    step('propose_operator, accept refused before the config delay, then cancel (ADR 0020, ADR 0040)');
    await airdrop(rpc, op2!.address, 1);
    const before = await fetchChain(rpc, cfg);
    const proposedOpAt = await chainNow(rpc);
    await sendAs(vault!, await composeProposeRoles({ ...devnet, operator: op2!.address }, before, vault!));
    const pendingOp = (await fetchChain(rpc, cfg)).reserve;
    const readyAt = pendingOp.pendingOperatorExpiresAt - 72n * 3_600n; // HANDOVER_WINDOW_SECS (program constant)
    if (pendingOp.pendingOperator !== op2!.address) throw new Error(`pending operator is ${pendingOp.pendingOperator}`);
    // The clock was read before the proposal landed, so this is a floor with no slack.
    if (readyAt < proposedOpAt + SHORT_DELAY_SECS) throw new Error(`accept_operator opens at ${readyAt}, before the config delay`);
    const earlyAccept = await sendAs(op2!, [await composeAcceptRole(devnet, before.reserve, ROLE_OPERATOR, op2!)]).then(
      () => null,
      (e: Error) => e.message,
    );
    if (!earlyAccept || !/HandoverNotReady|0x17bd/.test(earlyAccept)) throw new Error(`accept_operator was not refused before the delay: ${earlyAccept ?? 'it landed'}`);
    console.log(`accept_operator refused until ${readyAt} (HandoverNotReady)`);
    await sendAs(vault!, await composeProposeRoles(devnet, await fetchChain(rpc, cfg), vault!));
    if ((await fetchChain(rpc, cfg)).reserve.pendingOperator !== address('11111111111111111111111111111111')) throw new Error('the pending operator was not cancelled');

    step('set_guardians (one guardian: with the pauser, two vetoers besides the admin)');
    await sendAs(vault!, await composeSetGuardians(devnet, (await fetchChain(rpc, cfg)).protocol, vault!));

    step('set_allowlist_root');
    const tree = await buildAllowlist(cfg.allowlist);
    await sendAs(vault!, [await composeSetAllowlistRoot(cfg, tree.root, vault!)]);

    // Runbook (audit #5 delta re-review): destinations.ts (compliance) → wait the destination delay → activate → promote.
    step('destinations.ts (compliance): propose_destination(4), then promote refused until it is activated');
    const proposedAt = await chainNow(rpc);
    const props = await composeDestinationChanges(devnet, await fetchChain(rpc, cfg), vault!);
    if (props.instructions.length !== 1) throw new Error(`expected one propose_destination(compliance), got ${props.instructions.length} instruction(s)`);
    await sendAs(vault!, props.instructions);
    const proposed = (await fetchChain(rpc, cfg)).protocol;
    if (proposed.pendingComplianceAccount !== compliance!.address) throw new Error(`pending compliance account is ${proposed.pendingComplianceAccount}`);
    // DESTINATION_DELAY_SECS = 60 s in this build (program constant), from a clock read before the proposal.
    if (proposed.pendingComplianceAt < proposedAt + SHORT_DELAY_SECS) throw new Error(`the compliance account is ready at ${proposed.pendingComplianceAt}, before the destination delay`);
    const early = await composeActivateDestinations(devnet, await fetchChain(rpc, cfg), proposed.pendingComplianceAt - 1n);
    if (early.length !== 0) throw new Error('activate_pending_destination(compliance) composed before the destination delay');
    const waiting = await composeStep(rpc, devnet, 'promote').then(
      () => null,
      (e: Error) => e.message,
    );
    if (!waiting?.includes('compliance_account')) throw new Error(`promote did not refuse the unset compliance account: ${waiting ?? 'it composed promote_reserve'}`);
    console.log(`pending compliance account ${compliance!.address}, ready at ${proposed.pendingComplianceAt}: activation and promote wait`);

    step('wait the destination delay, then activate_pending_destination(compliance) (permissionless)');
    await waitUntil(rpc, proposed.pendingComplianceAt);
    const activate = await composeActivateDestinations(devnet, await fetchChain(rpc, cfg), await chainNow(rpc));
    if (activate.length !== 1) throw new Error(`expected one activate_pending_destination(compliance), got ${activate.length} instruction(s)`);
    await sendAs(vault!, activate);
    const installed = (await fetchChain(rpc, cfg)).protocol.complianceAccount;
    if (installed !== compliance!.address) throw new Error(`compliance_account is ${installed}, expected ${compliance!.address}`);

    step('promote step (init.ts), with the compliance account: passes, then promote_reserve');
    const promote = await composeStep(rpc, devnet, 'promote');
    await sendAs(vault!, promote.ixs);

    step('set_reserve_config (sparse: the sandbox caps to the file, max_tvl raised)');
    const raised = { ...cfg, caps: { ...cfg.caps, maxTvl: 100_000n * BRL } };
    await sendAs(vault!, [setComputeUnitLimitInstruction(CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT), ...(await composeSetCaps(raised, await fetchChain(rpc, cfg), vault!))]);

    step('post-deploy checks');
    const pd = await accountData(rpc, await programDataAddress(programId));
    const chain = await fetchChain(rpc, cfg);
    const failures = postDeployChecks(pd!, chain, {
      upgradeAuthority: vault!.address,
      admin: vault!.address,
      operator: op1!.address,
      pauser: pause1!.address,
      allowlistRoot: tree.root,
      sandboxed: false,
      // The dry run deploys the short-delays build; any cluster but localnet and devnet refuses it (#188).
      cluster: 'localnet',
    });
    if (chain.reserve.caps.maxTvl !== 100_000n * BRL) failures.push('caps.maxTvl not updated');
    if (chain.reserve.caps.maxNavMoveBps !== 10_000) failures.push('caps.maxNavMoveBps not written');
    if (chain.reserve.caps.maxNewCoverPerPeriod !== cfg.caps.maxNewCoverPerPeriod) failures.push('caps.maxNewCoverPerPeriod not written');
    if (failures.length) throw new Error(`post-deploy checks failed:\n  ${failures.join('\n  ')}`);
    console.log('upgrade authority == vault; feature_flags == 0; promoted; roles, caps, root as configured');

    step('allowlisted request_deposit (root and proof accepted by the program)');
    const investorBrs = await ata(investor!.address);
    splToken(cliConfig, deployer, ['mint', mint, '1000', investorBrs]);
    const seq = chain.state.nextDepositSeq;
    await sendAs(investor!, [
      getRequestDepositInstruction(
        {
          owner: investor!,
          protocol: a.protocol,
          reserveConfig: a.config,
          state: a.state,
          depositRequest: (await findDepositRequestPda({ config: a.config, seq }, { programAddress: programId }))[0],
          source: investorBrs,
          pendingDeposits: a.pendingDeposits,
          reserveMint: mint,
          tokenProgram: TOKEN_PROGRAM,
          eventAuthority: a.eventAuthority,
          program: programId,
          assets: 1_000n * BRL,
          minSharesOut: 0n,
          eligibility: { __kind: 'Merkle', proof: tree.proofs.get(investor!.address)! },
        },
        { programAddress: programId },
      ),
    ]);
    const after = await fetchChain(rpc, cfg);
    if (after.state.pendingDepositsTotal !== 1_000n * BRL) throw new Error('deposit not escrowed');
    console.log('pending_deposits_total = 1,000 BRS');
    console.log('\nDRY RUN PASSED');
  } finally {
    step('stop validator');
    await validator.stop();
    tmp.remove();
    assertNoProcess(`solana-test-validator.*${RPC_PORT}`);
    console.log('validator stopped; no solana-test-validator left on this port');
  }
}

if (import.meta.main) await dryRun(opt(parseArgs(), 'program-keypair'));
