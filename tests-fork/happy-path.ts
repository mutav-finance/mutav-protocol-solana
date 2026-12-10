/**
 * Task 13 (cut to one happy path): a Surfpool fork of devnet with Nora's
 * real BRS mint `BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4`.
 *
 *   anchor build && bun tests-fork/happy-path.ts [--program-keypair <path>]
 *
 * 1. deploy the program into the fork and run the init sequence (plan
 *    §7.2): `initialize_protocol` → `create_product(1, 1)` +
 *    `activate_product` → `init_reserve(0)` with the real mint (the mint
 *    guard must accept it: classic SPL Token, 6 dp) → `promote_reserve` →
 *    caps out of the sandbox → allowlist root;
 * 2. deposit → fulfil → claim shares;
 * 3. open the agency book → register → guarantee fee → file → pay → settle.
 *
 * Surfpool reads devnet accounts lazily over RPC and executes everything
 * locally: no devnet transaction is sent. BRS balances come from the
 * `surfnet_setTokenAccount` cheatcode (nobody can mint real BRS). Every
 * signer is a throwaway in-memory key; the vault, operator and investor are
 * stand-ins. The script starts Surfpool in a temp dir and always stops it.
 *
 * Built later (plan, Rescheduled): admin fulfil through a Squads proposal,
 * partial head fills, allocate/deallocate (adapters), and the no-op upgrade
 * through a timelocked proposal.
 */
import { join } from 'node:path';
import {
  AccountRole,
  address,
  fetchEncodedAccount,
  generateKeyPairSigner,
  type Address,
  type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import {
  agencyKey as deriveAgencyKey,
  ANY_NAV,
  bookPda,
  buildAllowlist,
  fetchClaimFiling,
  fetchGuarantee,
  filingPda,
  findDepositRequestPda,
  findFeeReceiptPda,
  findReserveAddresses,
  getClaimSharesInstruction,
  getContributeFeesInstruction,
  getFileClaimInstruction,
  getFulfilDepositsInstruction,
  getOpenAgencyBookInstruction,
  getPayClaimInstruction,
  getRegisterGuaranteeInstruction,
  getRequestDepositInstruction,
  getSettlePayoutInstruction,
  guaranteePda,
  MUTAV_PROGRAM_ADDRESS,
  productPda,
} from '../clients/js/src';
import { opt, parseArgs } from '../scripts/devnet/lib/cli';
import {
  associatedTokenAddress,
  composeCreateProduct,
  composeInitializeProtocol,
  composeInitReserve,
  composePromoteReserve,
  composeSetAllowlistRoot,
  composeSetCaps,
  TOKEN_PROGRAM,
} from '../scripts/devnet/lib/compose';
import { parseConfig } from '../scripts/devnet/lib/config';
import {
  CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT,
  INIT_RESERVE_COMPUTE_UNIT_LIMIT,
  PAY_CLAIM_COMPUTE_UNIT_LIMIT,
  setComputeUnitLimitInstruction,
} from '../scripts/devnet/lib/compute';
import { airdrop, assertNoProcess, LocalCluster, run, send, tempDir, type LocalRpc } from '../scripts/devnet/lib/local';
import { fetchChain } from '../scripts/devnet/lib/rpc';
import { deploy } from '../scripts/devnet/deploy';

export const BRS_DEVNET_MINT = address('BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4');
const PORT = 38899;
const URL = `http://127.0.0.1:${PORT}`;
const BRL = 1_000_000n;
const step = (s: string) => console.log(`\n== ${s}`);

function check(cond: boolean, what: string) {
  if (!cond) throw new Error(`check failed: ${what}`);
  console.log(`  ok: ${what}`);
}

/** Surfpool cheatcode: create or overwrite `owner`'s ATA for `mint` with `amount`. */
async function setTokenBalance(owner: Address, mint: Address, amount: bigint): Promise<Address> {
  const res = await fetch(URL, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      jsonrpc: '2.0',
      id: 1,
      method: 'surfnet_setTokenAccount',
      params: [owner, mint, { amount: Number(amount) }, TOKEN_PROGRAM],
    }),
  });
  const body = (await res.json()) as { error?: { message: string } };
  if (body.error) throw new Error(`surfnet_setTokenAccount: ${body.error.message}`);
  return associatedTokenAddress(owner, mint);
}

async function tokenAmount(rpc: LocalRpc, account: Address): Promise<bigint> {
  const { value } = await rpc.getTokenAccountBalance(account).send();
  return BigInt(value.amount);
}

const bytes32 = (label: string) => {
  const b = new Uint8Array(32);
  b.set(new TextEncoder().encode(label).subarray(0, 32));
  return b;
};

export async function forkHappyPath(programKeypair?: string) {
  const tmp = tempDir('mutav-fork-');
  const deployer = join(tmp.dir, 'deployer.json');
  run(['solana-keygen', 'new', '--no-bip39-passphrase', '--silent', '--force', '-o', deployer], { quiet: true });
  const deployerPubkey = run(['solana-keygen', 'pubkey', deployer], { quiet: true }).trim();

  const surfpool = new LocalCluster(
    URL,
    [
      'surfpool', 'start',
      '--network', 'devnet',
      '--port', String(PORT),
      '--ws-port', String(PORT + 1),
      '--no-tui', '--no-studio', '--no-deploy', '--yes',
      '--airdrop', deployerPubkey,
      '--airdrop-amount', String(100_000_000_000),
    ],
    join(tmp.dir, 'surfpool.log'),
    tmp.dir, // run outside the repo, so Surfpool finds no Anchor workspace or runbooks
  );

  try {
    step('start Surfpool (fork of devnet)');
    await surfpool.start();
    const rpc = surfpool.rpc;
    console.log(`surfpool pid ${surfpool.pid} at ${URL}`);

    step("Nora's devnet BRS mint, read through the fork");
    const mintAcc = await fetchEncodedAccount(rpc, BRS_DEVNET_MINT);
    check(mintAcc.exists, 'mint exists on devnet');
    if (!mintAcc.exists) return;
    check(mintAcc.programAddress === TOKEN_PROGRAM, 'mint is owned by the classic SPL Token program');
    const { value: parsed } = await rpc.getAccountInfo(BRS_DEVNET_MINT, { encoding: 'jsonParsed' }).send();
    const info = (parsed!.data as { parsed: { info: Record<string, unknown> } }).parsed.info;
    console.log(`  mint authority ${info.mintAuthority}, freeze authority ${info.freezeAuthority}, decimals ${info.decimals}`);
    check(info.decimals === 6, 'BRS has 6 decimals');

    const [vault, operator, pauser, capital, treasuryOwner, paymentsOwner, investor, rentPayer] = await Promise.all(
      Array.from({ length: 8 }, () => generateKeyPairSigner()),
    );
    // The rent payer of book, guarantee and filing accounts must not be the operator (plan D28).
    for (const s of [vault!, operator!, investor!, rentPayer!]) await airdrop(rpc, s.address, 10);

    const treasury = await setTokenBalance(treasuryOwner!.address, BRS_DEVNET_MINT, 0n);
    const payments = await setTokenBalance(paymentsOwner!.address, BRS_DEVNET_MINT, 0n);
    const standIn = { multisig: (await generateKeyPairSigner()).address, vaultIndex: 0, members: [vault!.address], threshold: 1, timeLockFloorSecs: 0 };
    const cfg = parseConfig({
      cluster: 'localnet',
      programId: MUTAV_PROGRAM_ADDRESS,
      reserveMint: BRS_DEVNET_MINT,
      reserveTokenProgram: TOKEN_PROGRAM,
      // One throwaway key stands in for both Squads vaults (no Squads program locally).
      squads: standIn,
      upgradeSquads: standIn,
      admin: vault!.address,
      upgradeAuthority: vault!.address,
      operator: operator!.address,
      pauser: pauser!.address,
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
      configDelaySecs: 172_800,
      settleGraceSecs: 30 * 86_400,
      caps: {
        maxTvl: '100000000000', maxCoverPerGuarantee: '30000000000', maxClaimPerCall: '10000000000',
        maxClaimPerPeriod: '20000000000', minRequest: '1000000000', maxRequest: '30000000000', maxNavMoveBps: 10_000,
        maxNewCoverPerPeriod: '1350000000000',
      },
      allowlist: [capital!.address, investor!.address],
    });
    step('deploy into the fork');
    const { programId } = await deploy({
      url: URL,
      confirmCluster: undefined,
      payer: deployer,
      upgradeAuthority: vault!.address,
      cfg,
      localStandIn: true,
      ...(programKeypair ? { programKeypair } : {}),
    });
    const po = { programAddress: programId };

    const sendAs = (s: TransactionSigner, ixs: Instruction[]) => send(rpc, s, ixs);
    step('initialize_protocol, product 1 v1, init_reserve(0) with the real BRS mint (mint guard), promote_reserve');
    await sendAs(vault!, [await composeInitializeProtocol(cfg, { upgradeAuthority: vault!, payer: vault! })]);
    await sendAs(vault!, await composeCreateProduct(cfg, vault!));
    await sendAs(vault!, [setComputeUnitLimitInstruction(INIT_RESERVE_COMPUTE_UNIT_LIMIT), await composeInitReserve(cfg, vault!)]);
    await sendAs(vault!, [await composePromoteReserve(cfg, vault!)]);
    await sendAs(vault!, [setComputeUnitLimitInstruction(CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT), ...(await composeSetCaps(cfg, await fetchChain(rpc, cfg), vault!))]);
    const a = await findReserveAddresses(0, po);
    let r = await fetchChain(rpc, cfg);
    check(r.reserve.reserveMint === BRS_DEVNET_MINT, 'reserve 0 holds the real BRS mint');
    check((r.reserve.statusFlags & 1) === 0, 'reserve 0 is out of its sandbox');
    check(r.reserve.caps.maxTvl === cfg.caps.maxTvl, 'caps raised to the file');

    const tree = await buildAllowlist(cfg.allowlist);
    await sendAs(vault!, [await composeSetAllowlistRoot(cfg, tree.root, vault!)]);

    step('deposit → fulfil → claim shares');
    const deposit = 2_000n * BRL;
    const investorBrs = await setTokenBalance(investor!.address, BRS_DEVNET_MINT, deposit);
    const seq = r.state.nextDepositSeq;
    const [depositRequest] = await findDepositRequestPda({ config: a.config, seq }, po);
    await sendAs(investor!, [
      getRequestDepositInstruction(
        {
          owner: investor!, protocol: a.protocol, reserveConfig: a.config, state: a.state, depositRequest, source: investorBrs,
          pendingDeposits: a.pendingDeposits, reserveMint: BRS_DEVNET_MINT, tokenProgram: TOKEN_PROGRAM,
          eventAuthority: a.eventAuthority, program: programId, assets: deposit, minSharesOut: 0n,
          eligibility: { __kind: 'Merkle', proof: tree.proofs.get(investor!.address)! },
        },
        po,
      ),
    ]);
    const fulfil = getFulfilDepositsInstruction(
      {
        admin: vault!, protocol: a.protocol, reserveConfig: a.config, state: a.state, pendingDeposits: a.pendingDeposits, reserve: a.reserve,
        vaultAuthority: a.vaultAuthority, reserveMint: BRS_DEVNET_MINT, tokenProgram: TOKEN_PROGRAM,
        eventAuthority: a.eventAuthority, program: programId, count: 1, navBounds: ANY_NAV,
      },
      po,
    );
    await sendAs(vault!, [{ ...fulfil, accounts: [...fulfil.accounts, { address: depositRequest, role: AccountRole.WRITABLE }] }]);
    const investorShares = await setTokenBalance(investor!.address, a.shareMint, 0n);
    await sendAs(investor!, [
      getClaimSharesInstruction(
        {
          owner: investor!, reserveConfig: a.config, state: a.state, depositRequest, shareMint: a.shareMint,
          ownerShares: investorShares, vaultAuthority: a.vaultAuthority, eventAuthority: a.eventAuthority, program: programId,
        },
        po,
      ),
    ]);
    r = await fetchChain(rpc, cfg);
    check((await tokenAmount(rpc, investorShares)) === deposit, 'investor holds 2,000 shares (NAV 1.0)');
    check(r.state.brsBalance === deposit, 'reserve tracks 2,000 BRS');
    check((await tokenAmount(rpc, a.reserve)) === deposit, 'reserve token account holds 2,000 BRS');

    step('open book → register → guarantee fee → file → pay → settle');
    const agencyKey = await deriveAgencyKey(bytes32('fork-agency-1'));
    const agencySeq = 0;
    const book = await bookPda(a.config, agencyKey, po);
    const guarantee = await guaranteePda(a.config, agencyKey, agencySeq, po);
    const product = await productPda(1, 1, po);
    const op = { operator: operator!, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: programId };
    const keyed = { agencyKey, agencySeq };
    await sendAs(operator!, [getOpenAgencyBookInstruction({ ...op, payer: rentPayer!, book, agencyKey }, po)]);
    await sendAs(operator!, [
      getRegisterGuaranteeInstruction(
        {
          ...op, ...keyed, protocol: a.protocol, payer: rentPayer!, book, product, guarantee, reserve: a.reserve,
          guaranteeId: bytes32('fork-guarantee-1'), productId: 1, productVersion: 1, riskBand: 0,
          refsRoot: bytes32('refs'), covers: [1_000n * BRL, 500n * BRL, 0n, 0n],
        },
        po,
      ),
    ]);
    const fee = 100n * BRL;
    const operatorBrs = await setTokenBalance(operator!.address, BRS_DEVNET_MINT, fee);
    const invoice = bytes32('invoice-1');
    await sendAs(operator!, [
      getContributeFeesInstruction(
        {
          ...op, protocol: a.protocol, shareMint: a.shareMint, feeReceipt: (await findFeeReceiptPda({ reserveConfig: a.config, invoiceRefHash: invoice }, po))[0],
          source: operatorBrs, reserve: a.reserve, treasuryAccount: treasury, reserveMint: BRS_DEVNET_MINT,
          tokenProgram: TOKEN_PROGRAM, payer: operator!, invoiceRefHash: invoice, amount: fee,
        },
        po,
      ),
    ]);
    check((await tokenAmount(rpc, treasury)) === 20n * BRL, 'take (20%) went to the treasury');

    const notice = bytes32('notice-1');
    const claim = 400n * BRL;
    const now = Math.floor(Date.now() / 1000);
    const claimFiling = await filingPda({ reserveConfig: a.config, agencyKey, agencySeq, noticeRefHash: notice }, po);
    await sendAs(operator!, [
      getFileClaimInstruction(
        {
          ...op, ...keyed, protocol: a.protocol, payer: rentPayer!, book, guarantee, product, claimFiling,
          leg: 1, category: 1, amount: claim, noticeRefHash: notice,
          accruedUntilTs: now, requestCompleteTs: now, debtCalcHash: bytes32('debt-calc-1'),
        },
        po,
      ),
    ]);
    await sendAs(operator!, [
      setComputeUnitLimitInstruction(PAY_CLAIM_COMPUTE_UNIT_LIMIT),
      getPayClaimInstruction(
        {
          ...op, ...keyed, protocol: a.protocol, book, guarantee, claimFiling, reserve: a.reserve,
          paymentsAccount: payments, vaultAuthority: a.vaultAuthority, reserveMint: BRS_DEVNET_MINT,
          tokenProgram: TOKEN_PROGRAM, noticeRefHash: notice, expectedAmount: claim,
        },
        po,
      ),
    ]);
    check((await tokenAmount(rpc, payments)) === claim, 'claim payment reached the payments account');
    await sendAs(operator!, [
      getSettlePayoutInstruction({ ...op, ...keyed, guarantee, claimFiling, noticeRefHash: notice, settlementHash: bytes32('pix-e2e-1') }, po),
    ]);
    const g = await fetchGuarantee(rpc, guarantee);
    const p = await fetchClaimFiling(rpc, claimFiling);
    check(g.data.legs[0]!.paid === claim, 'guarantee records the paid default leg');
    check(p.data.status === 3, 'claim paid and settled');
    r = await fetchChain(rpc, cfg);
    check(r.state.brsBalance === deposit + fee - 20n * BRL - claim, 'reserve = deposit + fee − take − claim');
    check(r.reserve.featureFlags === 0n, 'feature flags stay 0');
    console.log('\nFORK HAPPY PATH PASSED');
  } finally {
    step('stop Surfpool');
    await surfpool.stop();
    tmp.remove();
    assertNoProcess(`surfpool start.*${PORT}`);
    console.log('surfpool stopped; none left on this port');
  }
}

if (import.meta.main) await forkHappyPath(opt(parseArgs(), 'program-keypair'));
