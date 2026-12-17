import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AccountRole, address, createNoopSigner, getAddressEncoder, type Address, type Instruction } from '@solana/kit';
import {
  externalSlotPda,
  getAcceptAdminInstruction,
  getActivateConfigChangeInstruction,
  getCancelConfigChangeInstruction,
  getAddExternalSlotInstruction,
  getExternalSlotDecoder,
  getExternalSlotEncoder,
  getPendingConfigChangeEncoder,
  getProposeAdminInstruction,
  getProposeConfigChangeInstruction,
  withOperatorKeyMarkers,
  getProtocolConfigEncoder,
  getReserveConfigEncoder,
  getReturnUnsolicitedInstruction,
  getSetExternalBoundsInstruction,
  getSetReserveConfigInstruction,
  MUTAV_PROGRAM_ADDRESS,
  pendingConfigPda,
  returnRefHash,
  UnsolicitedSource,
  type TransferTransaction,
} from '../../clients/js/src';
import { blankConfig } from '../../clients/js/test/fakes';
import { blankProtocol } from './fixtures';
import { BPF_LOADER_UPGRADEABLE, programDataAddress, SYSTEM_PROGRAM, TOKEN_PROGRAM } from '../devnet/lib/compose';
import { DEVNET_GENESIS, MAINNET_GENESIS } from '../devnet/lib/cluster';
import { BUFFER_HEADER, executableHash, SHORT_DELAYS_MARKER } from '../devnet/lib/hash';
import { squadsVaultAddress, SQUADS_V4_PROGRAM } from '../devnet/lib/squads';
import { decodeInstruction, resolveMessage, sha256Hex, type DecodedInstruction } from '../release/lib/decode';
import { parseExpectedState } from '../governance/lib/expected';
import { compareVault, intentPath, parseIntent, type Intent } from '../release/lib/intent';
import { squadsProposalAddress, squadsTransactionAddress, type ConfigAction, type VaultTransactionMessage } from '../release/lib/squads-tx';
import type { Account } from '../release/lib/upgrade-check';
import { checkUpgradeBuffer, containsBytes } from '../release/lib/upgrade-check';
import { composeUpgrade } from '../release/upgrade-proposal';
import { main, parseIndex, verify, type VerifyDeps } from '../release/verify-proposal';
import { multisigBytes, programData, testAddress } from './fixtures';
import { compileMessage, configTransactionBytes, proposalBytes, vaultTransactionBytes } from './squads-tx-fixtures';

const EXAMPLES = join(import.meta.dir, '..', '..', 'governance', 'intents', 'examples');
const example = (f: string) => JSON.parse(readFileSync(join(EXAMPLES, f), 'utf8'));
const MS = address('5842jNQd5C7pWXFxcDu3kQ5XtgqH5st25tf2ZBjYaKg8'); // testAddress(60), the examples' multisig
const MEMBER = testAddress(0); // fixtures A, a member of multisigBytes()
/** expected-state for the examples: devnet's file, on localnet, with the declared program ID and MS as the admin multisig (300 s). */
function expectedState(over: { programId?: Address; admin?: Address; timeLockSecs?: number } = {}) {
  const e = JSON.parse(readFileSync(join(import.meta.dir, '..', '..', 'governance', 'expected-state.devnet.json'), 'utf8'));
  e.cluster = 'localnet';
  // The layout-pass placeholders (filled at the devnet redeploy): verify-proposal reads only program and multisigs.
  const fill = (v: any): any =>
    typeof v === 'string' && v.startsWith('<FILL') ? (/sha256|root/i.test(v) ? 'ab'.repeat(32) : MS) : Array.isArray(v) ? v.map(fill) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fill(x)])) : v;
  Object.assign(e, fill(e));
  e.program.id = over.programId ?? '8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9';
  e.multisigs.admin.address = over.admin ?? MS;
  e.multisigs.admin.timeLockSecs = over.timeLockSecs ?? 300;
  return e;
}
const le = (v: bigint | number, n: number) => Array.from({ length: n }, (_, i) => Number((BigInt(v) >> BigInt(8 * i)) & 0xffn));

/** The example's set_reserve_config, built with the Codama client from the example's own accounts. */
async function exampleSetConfig(over: { config?: Address; maxTvl?: bigint } = {}): Promise<Instruction> {
  const a = example('set-reserve-config-max-tvl.json').transaction.instructions[0].accounts;
  return getSetReserveConfigInstruction({
    admin: createNoopSigner(await squadsVaultAddress(MS, 0)),
    protocol: a.protocol,
    reserveConfig: over.config ?? a.reserveConfig,
    state: a.state,
    treasuryAccount: a.treasuryAccount,
    paymentsAccount: a.paymentsAccount,
    eventAuthority: a.eventAuthority,
    program: a.program,
    params: [{ __kind: 'MaxTvl', fields: [over.maxTvl ?? 5_000_000_000n] }],
  });
}

async function transfer(lamports = 1n): Promise<Instruction> {
  return {
    programAddress: SYSTEM_PROGRAM,
    accounts: [
      { address: await squadsVaultAddress(MS, 0), role: AccountRole.WRITABLE_SIGNER },
      { address: testAddress(70), role: AccountRole.WRITABLE },
    ],
    data: new Uint8Array([...le(2, 4), ...le(lamports, 8)]),
  };
}

type Chain = {
  txs?: Record<string, TransferTransaction>;
  index?: bigint;
  multisig?: Uint8Array;
  tx?: Uint8Array | null;
  proposal?: Uint8Array | null;
  extra?: [Address, Account][];
  genesis?: string;
  expected?: unknown;
};

/** Runs the CLI against an in-memory chain; returns the exit code and the printed report. */
async function run(intent: unknown, chain: Chain, args: Record<string, string> = {}, so?: Uint8Array) {
  const index = chain.index ?? 5n;
  const reads = new Map<string, Account>();
  reads.set(MS, { owner: SQUADS_V4_PROGRAM, data: chain.multisig ?? multisigBytes({ timeLock: 600 }) });
  if (chain.tx) reads.set(await squadsTransactionAddress(MS, index), { owner: SQUADS_V4_PROGRAM, data: chain.tx });
  const proposal = chain.proposal === undefined ? proposalBytes({ multisig: MS, index, approved: [] }) : chain.proposal;
  if (proposal) reads.set(await squadsProposalAddress(MS, index), { owner: SQUADS_V4_PROGRAM, data: proposal });
  for (const [k, v] of chain.extra ?? []) reads.set(k, v);
  const out: string[] = [];
  const files: Record<string, Uint8Array> = {
    'intent.json': new TextEncoder().encode(JSON.stringify(intent)),
  };
  const cluster = args.cluster ?? 'localnet';
  files[`governance/expected-state.${cluster}.json`] = new TextEncoder().encode(JSON.stringify({ ...((chain.expected ?? expectedState()) as object), cluster }));
  if (so) files['mutav.so'] = so;
  const deps: VerifyDeps = {
    genesis: { genesisHash: async () => chain.genesis ?? 'LocalGenesis11111111111111111111111111111111' },
    account: async (_url, a) => reads.get(a) ?? null,
    transaction: async (_url, s) => chain.txs?.[s] ?? null,
    readLocal: (p) => {
      const f = files[p];
      if (!f) throw new Error(`ENOENT ${p}`);
      return f;
    },
    print: (l) => out.push(l),
  };
  const code = await main({ cluster: 'localnet', rpc: 'http://127.0.0.1:8899', multisig: MS, index: String(index), intent: 'intent.json', ...(so ? { so: 'mutav.so' } : {}), ...args }, deps);
  return { code, out: out.join('\n') };
}

const vaultTx = async (ixs: Instruction[], o: { index?: bigint; message?: VaultTransactionMessage; ephemeral?: number[] } = {}) =>
  vaultTransactionBytes({ multisig: MS, creator: MEMBER, index: o.index ?? 5n, ephemeralSignerBumps: o.ephemeral, message: o.message ?? compileMessage(await squadsVaultAddress(MS, 0), ixs) });

describe('vault transactions', () => {
  test('an approve_claim batch lists every approval and its total', async () => {
    const { composeApproveClaims } = await import('../devnet/approve-claims');
    const { parseConfig } = await import('../devnet/lib/config');
    const { filled } = await import('./fixtures');
    const { filingPda, findReserveAddresses, guaranteePda } = await import('../../clients/js/src');
    const vault = await squadsVaultAddress(MS, 0);
    const cfg = { ...parseConfig(filled()), admin: vault };
    const o = { programAddress: cfg.programId };
    const { config } = await findReserveAddresses(cfg.reserveIndex, o);
    const key = new Uint8Array(16).fill(0xab);
    const claims = await Promise.all(
      [0, 1, 2, 3].map(async (i) => {
        const noticeRefHash = new Uint8Array(32).fill(i + 1);
        const filing = await filingPda({ reserveConfig: config, agencyKey: key, agencySeq: i, noticeRefHash }, o);
        const data = { status: 0, revision: 1, provision: 20_000_000_000n + BigInt(i), approvedAmount: 0n, filedAt: 0, guarantee: await guaranteePda(config, key, i, o), noticeRefHash };
        return { agencyKey: 'ab'.repeat(16), agencySeq: i, filing, data, coverAdjustedAt: 0 } as never;
      }),
    );
    const ixs = await composeApproveClaims(cfg, createNoopSigner(vault), 10_000_000_000n, claims);
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx: await vaultTx(ixs) });
    expect(r.out).toContain('approve_claim batch: 4 approval(s), 80000000006 base units in all');
    for (const c of claims as unknown as { filing: string }[]) expect(r.out).toContain(`filing ${c.filing} amount`);
    expect(r.out.match(/#\d mutav\.approve_claim /g)).toHaveLength(4);
  });

  test('the example intent MATCHes its transaction: exit 0, digest printed', async () => {
    const tx = await vaultTx([await exampleSetConfig()]);
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx });
    expect(r.out).toContain('MATCH: the on-chain transaction is exactly the intent');
    expect(r.out).toContain(`hex ${sha256Hex(tx)}`);
    expect(r.out).toContain('mutav.set_reserve_config');
    expect(r.out).toContain('arg params = [{"__kind":"MaxTvl","fields":["5000000000"]}]');
    expect(r.out).toContain('Never sign a member transaction');
    expect(r.code).toBe(0);
  });

  test('an extra instruction is a MISMATCH', async () => {
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx: await vaultTx([await exampleSetConfig(), await transfer()]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('instruction #1: unexpected extra system.Transfer');
  });

  test('a changed arg is a MISMATCH naming the field', async () => {
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx: await vaultTx([await exampleSetConfig({ maxTvl: 6_000_000_000n })]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('instruction #0 arg params[0].fields[0]: expected "5000000000", got "6000000000"');
  });

  test('a changed account is a MISMATCH', async () => {
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx: await vaultTx([await exampleSetConfig({ config: testAddress(90) })]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain(`instruction #0 account reserveConfig: expected 5ByKsfsdfVR3ecWU3XDy3GrJ8r3UkwZqeJKgcZn9Kezq, got ${testAddress(90)}`);
  });

  test('reordered instructions are a MISMATCH, and say so', async () => {
    const intent = example('set-reserve-config-max-tvl.json');
    intent.transaction.instructions.push({ program: 'system', name: 'Transfer', args: { lamports: 1 }, accounts: { from: '$vault', to: testAddress(70) } });
    expect((await run(intent, { tx: await vaultTx([await exampleSetConfig(), await transfer()]) })).code).toBe(0);
    const r = await run(intent, { tx: await vaultTx([await transfer(), await exampleSetConfig()]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('in a different order');
  });

  test('a missing instruction is a MISMATCH', async () => {
    const intent = example('set-reserve-config-max-tvl.json');
    intent.transaction.instructions.push({ program: 'system', name: 'Transfer', args: { lamports: 1 }, accounts: { from: '$vault', to: testAddress(70) } });
    const r = await run(intent, { tx: await vaultTx([await exampleSetConfig()]) });
    expect(r.out).toContain('instruction #1: missing system.Transfer');
  });

  test('a durable nonce fails even when the intent lists it', async () => {
    const vault = await squadsVaultAddress(MS, 0);
    const nonce: Instruction = {
      programAddress: SYSTEM_PROGRAM,
      accounts: [
        { address: testAddress(71), role: AccountRole.WRITABLE },
        { address: address('SysvarRecentB1ockHashes11111111111111111111'), role: AccountRole.READONLY },
        { address: vault, role: AccountRole.READONLY_SIGNER },
      ],
      data: new Uint8Array(le(4, 4)),
    };
    const intent = example('set-reserve-config-max-tvl.json');
    intent.transaction.instructions.unshift({
      program: 'system',
      name: 'AdvanceNonceAccount',
      accounts: { nonceAccount: testAddress(71), recentBlockhashes: 'SysvarRecentB1ockHashes11111111111111111111', nonceAuthority: '$vault' },
    });
    const r = await run(intent, { tx: await vaultTx([nonce, await exampleSetConfig()]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('DURABLE NONCE INSTRUCTION IN THE VAULT MESSAGE');
    expect(r.out).toContain('AdvanceNonceAccount: durable-nonce instruction');
  });

  test('an undecodable instruction fails unless the intent allows it by program id and data hash', async () => {
    const data = new Uint8Array([9, 9, 9]);
    const metadata = address('ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S');
    const vault = await squadsVaultAddress(MS, 0);
    const raw: Instruction = { programAddress: metadata, accounts: [{ address: vault, role: AccountRole.READONLY_SIGNER }, { address: testAddress(72), role: AccountRole.WRITABLE }], data };
    const tx = await vaultTx([await exampleSetConfig(), raw]);
    const bare = await run(example('set-reserve-config-max-tvl.json'), { tx });
    expect(bare.code).toBe(1);
    expect(bare.out).toContain('RAW ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S');
    expect(bare.out).toContain('Program Metadata');
    const intent = example('set-reserve-config-max-tvl.json');
    const entry = {
      program: 'raw',
      programId: metadata,
      dataSha256: sha256Hex(data),
      reason: 'Program Metadata IDL write',
      accounts: [
        // Flags are the message's: the vault is the payer, so always a writable signer.
        { address: '$vault', signer: true, writable: true },
        { address: testAddress(72), signer: false, writable: true },
      ],
    };
    intent.transaction.instructions.push(entry);
    expect((await run(intent, { tx })).code).toBe(0);
    intent.transaction.instructions[1] = { ...entry, dataSha256: sha256Hex(new Uint8Array([9, 9, 8])) };
    expect((await run(intent, { tx })).out).toContain('data sha256');
  });

  /** Pads one instruction with a trailing byte (the runtime ignores it) and pins it raw, bypassing parseIntent. */
  async function paddedRaw(ix: Instruction) {
    const vault = await squadsVaultAddress(MS, 0);
    const padded: Instruction = { ...ix, data: new Uint8Array([...ix.data!, 0]) };
    const tx = await vaultTx([padded]);
    const [d] = resolveMessage(compileMessage(vault, [padded])).map((r) => decodeInstruction(r));
    const entry = {
      program: 'raw' as const,
      programId: ix.programAddress,
      dataSha256: sha256Hex(new Uint8Array(padded.data!)),
      reason: 'padded',
      accounts: d!.accounts.map((a) => ({ address: a.address === vault ? '$vault' : a.address, signer: a.signer, writable: a.writable })),
    };
    return { tx, entry, d: d! };
  }
  const intentObj = (instructions: unknown[]): Intent =>
    ({ version: 'mutav-proposal-intent/v1', cluster: 'localnet', multisig: MS, index: 5n, title: 't', mutavProgramId: address('8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9'), minTimeLockSecs: 300, transaction: { kind: 'vault', vaultIndex: 0, ephemeralSigners: 0, instructions } }) as Intent;
  const reader = async (tx: Uint8Array) => {
    const reads = new Map<string, Account>([
      [MS, { owner: SQUADS_V4_PROGRAM, data: multisigBytes({ timeLock: 600 }) }],
      [await squadsTransactionAddress(MS, 5n), { owner: SQUADS_V4_PROGRAM, data: tx }],
    ]);
    return async (a: Address) => reads.get(a) ?? null;
  };

  test('a loader Upgrade with one trailing byte fails even when a raw entry pins it', async () => {
    const vault = await squadsVaultAddress(MS, 0);
    const up = (await composeUpgrade({ programId: address('8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9'), buffer: testAddress(80), vault, spill: vault, soLen: 100, programDataLen: 145 })).find((ix) => ix.data![0] === 3)!;
    const { tx, entry, d } = await paddedRaw(up);
    expect(d.fatal).toContain('malformed instruction for a known program');
    expect(compareVault([entry], [d], vault).join()).toContain('cannot be pinned raw');
    const r = await verify({ intent: intentObj([entry]), multisig: MS, index: 5n, expected: parseExpectedState(expectedState()), read: await reader(tx) });
    expect(r.failures.join('\n')).toContain('malformed instruction for a known program');
    expect(r.failures.join('\n')).toContain('BPF Loader Upgradeable instruction does not decode cleanly');
    expect(r.lines.join('\n')).toContain('MALFORMED INSTRUCTION FOR A KNOWN PROGRAM');
    // Through the CLI the raw loader entry is refused when the intent is read.
    const cli = await run({ ...example('set-reserve-config-max-tvl.json'), transaction: { kind: 'vault', vaultIndex: 0, instructions: [entry] } }, { tx });
    expect(cli.code).toBe(2);
    expect(cli.out).toContain('must be named, never listed raw');
  });

  test('a MUTAV set_reserve_config with one trailing byte fails even when a raw entry pins it', async () => {
    const { tx, entry, d } = await paddedRaw(await exampleSetConfig());
    expect(d.fatal).toContain('trailing');
    const r = await verify({ intent: intentObj([entry]), multisig: MS, index: 5n, expected: parseExpectedState(expectedState()), read: await reader(tx) });
    expect(r.failures.join('\n')).toContain('malformed instruction for a known program');
    expect(r.failures.join('\n')).toContain('cannot be pinned raw');
  });

  test('a System instruction of a kind the tool does not decode can be pinned raw', async () => {
    const vault = await squadsVaultAddress(MS, 0);
    const data = new Uint8Array([...le(3, 4), 1, 2, 3]); // CreateAccountWithSeed: not decoded
    const ix: Instruction = { programAddress: SYSTEM_PROGRAM, accounts: [{ address: vault, role: AccountRole.WRITABLE_SIGNER }, { address: testAddress(70), role: AccountRole.WRITABLE }], data };
    const tx = await vaultTx([ix]);
    const intent = example('set-reserve-config-max-tvl.json');
    intent.transaction.instructions = [
      { program: 'raw', programId: SYSTEM_PROGRAM, dataSha256: sha256Hex(data), reason: 'CreateAccountWithSeed', accounts: [{ address: '$vault', signer: true, writable: true }, { address: testAddress(70), signer: false, writable: true }] },
    ];
    const r = await run(intent, { tx });
    expect(r.out).toContain('MATCH: the on-chain transaction is exactly the intent');
    expect(r.code).toBe(0);
    // A decoded kind (Transfer) with a trailing byte cannot be pinned the same way.
    const { tx: tx2, entry } = await paddedRaw(await transfer());
    intent.transaction.instructions = [entry];
    const bad = await run(intent, { tx: tx2 });
    expect(bad.code).toBe(1);
    expect(bad.out).toContain('malformed instruction for a known program');
  });

  test('a signer other than the vault is a MISMATCH', async () => {
    const ix = await transfer();
    const other: Instruction = { ...ix, accounts: [{ address: testAddress(73), role: AccountRole.WRITABLE_SIGNER }, ix.accounts![1]!] };
    const intent = example('set-reserve-config-max-tvl.json');
    intent.transaction.instructions = [{ program: 'system', name: 'Transfer', args: { lamports: 1 }, accounts: { from: testAddress(73), to: testAddress(70) } }];
    const r = await run(intent, { tx: await vaultTx([other]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain(`message signer ${testAddress(73)} is neither the vault nor an ephemeral signer`);
  });

  test('address lookup tables and unexpected ephemeral signers are refused', async () => {
    const vault = await squadsVaultAddress(MS, 0);
    const m = compileMessage(vault, [await exampleSetConfig()]);
    m.addressTableLookups = [{ accountKey: testAddress(74), writableIndexes: [0], readonlyIndexes: [] }];
    const r = await run(example('set-reserve-config-max-tvl.json'), { tx: await vaultTx([], { message: m, ephemeral: [250] }) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('address lookup table');
    expect(r.out).toContain('1 ephemeral signer(s); the intent expects 0');
  });

  test('the transaction must be the one the intent names', async () => {
    const tx = await vaultTx([await exampleSetConfig()]);
    const r = await run({ ...example('set-reserve-config-max-tvl.json'), index: 4 }, { tx });
    expect(r.code).toBe(1);
    expect(r.out).toContain('the intent is for index 4, not --index 5');
    const none = await run(example('set-reserve-config-max-tvl.json'), { tx: null });
    expect(none.code).toBe(1);
    expect(none.out).toContain('no transaction account at index 5');
  });
});

describe('multisig and proposal', () => {
  test('a controlled multisig or a time lock below the floor is a MISMATCH', async () => {
    const tx = await vaultTx([await exampleSetConfig()]);
    const controlled = await run(example('set-reserve-config-max-tvl.json'), { tx, multisig: multisigBytes({ configAuthority: testAddress(75), timeLock: 600 }) });
    expect(controlled.code).toBe(1);
    expect(controlled.out).toContain('config_authority');
    const short = await run(example('set-reserve-config-max-tvl.json'), { tx, multisig: multisigBytes({ timeLock: 60 }) });
    expect(short.code).toBe(1);
    expect(short.out).toContain('time lock 60s is below the floor 300s');
  });

  test('the time-lock floor is required in the intent', () => {
    const { minTimeLockSecs: _m, ...i } = example('set-reserve-config-max-tvl.json');
    expect(() => parseIntent(i)).toThrow('missing "minTimeLockSecs"');
    expect(() => parseIntent({ ...example('set-reserve-config-max-tvl.json'), minTimeLockSecs: -1 })).toThrow('intent.minTimeLockSecs');
  });

  test('the program ID and the time-lock floor come from expected-state, not the intent (#145)', async () => {
    const tx = await vaultTx([await exampleSetConfig()]);
    // An intent naming another program than expected-state is refused when read.
    const other = await run({ ...example('set-reserve-config-max-tvl.json'), mutavProgramId: testAddress(30) }, { tx });
    expect(other.code).toBe(2);
    expect(other.out).toContain(`intent.mutavProgramId: ${testAddress(30)} is not the program in expected-state`);
    // An intent that lowers its own floor does not lower expected-state's.
    const low = await run({ ...example('set-reserve-config-max-tvl.json'), minTimeLockSecs: 0 }, { tx, multisig: multisigBytes({ timeLock: 60 }) });
    expect(low.code).toBe(1);
    expect(low.out).toContain('time lock 60s is below the floor 300s');
    const lowSet = await run({ ...example('set-time-lock.json'), minTimeLockSecs: 0 }, { index: 6n, tx: configTransactionBytes({ multisig: MS, creator: MEMBER, index: 6n, actions: [{ name: "SetTimeLock", args: { newTimeLock: 60 } }] as ConfigAction[] }) });
    expect(lowSet.out).toContain('SetTimeLock sets the time lock to 60s, below the floor 300s');
    // A multisig expected-state does not list is refused.
    const unknown = await run(example('set-reserve-config-max-tvl.json'), { tx, expected: expectedState({ admin: testAddress(31) }) });
    expect(unknown.code).toBe(1);
    expect(unknown.out).toContain('is neither the admin nor the upgrade multisig in expected-state');
    // A devnet-style program ID from expected-state may never be pinned raw, in the intent or in the comparison.
    const id = testAddress(30);
    const raw = { ...example('set-reserve-config-max-tvl.json'), transaction: { kind: 'vault', vaultIndex: 0, instructions: [{ program: 'raw', programId: id, dataSha256: 'a'.repeat(64), reason: 'r', accounts: [] }] } };
    expect(() => parseIntent(raw, id)).toThrow('must be named, never listed raw');
    const want = { program: 'raw' as const, programId: id, dataSha256: 'a'.repeat(64), accounts: [], reason: 'r' };
    const got: DecodedInstruction = { family: 'raw', programId: id, name: 'raw', args: {}, accounts: [], remaining: [], dataHex: '', dataSha256: 'a'.repeat(64), risks: [] };
    expect(compareVault([want], [got], MS)).toEqual([]);
    expect(compareVault([want], [got], MS, id).join()).toContain('is never accepted');
  });

  test('proposal status and approvals are reported; stale and absent proposals warn', async () => {
    const tx = await vaultTx([await exampleSetConfig()]);
    const approved = await run(example('set-reserve-config-max-tvl.json'), { tx, proposal: proposalBytes({ multisig: MS, index: 5n, status: 'Approved', timestamp: 1_700_000_000n, approved: [MEMBER, testAddress(76)] }) });
    expect(approved.out).toContain('proposal: Approved since 2023-11-14T22:13:20.000Z, approvals 2 of 2');
    expect(approved.out).toContain(`approved by ${testAddress(76)} (NOT a member)`);
    expect(approved.out).toContain('executable from 2023-11-14T22:23:20.000Z');
    expect(approved.code).toBe(0);
    // multisigBytes(): stale_transaction_index 3.
    const stale = await run({ ...example('set-reserve-config-max-tvl.json'), index: 3 }, { index: 3n, tx: await vaultTx([await exampleSetConfig()], { index: 3n }) });
    expect(stale.out).toContain('warning: index 3 is stale (at or below 3)');
    expect(stale.code).toBe(0); // the content matches; the warning says it can no longer be approved
    const absent = await run(example('set-reserve-config-max-tvl.json'), { tx, proposal: null });
    expect(absent.out).toContain('no Proposal account exists');
  });
});

describe('config transactions', () => {
  const ct = (actions: ConfigAction[]) => configTransactionBytes({ multisig: MS, creator: MEMBER, index: 6n, actions });

  test('the SetTimeLock example MATCHes, every action flagged critical', async () => {
    const r = await run(example('set-time-lock.json'), { index: 6n, tx: ct([{ name: 'SetTimeLock', args: { newTimeLock: 86400 } }]) });
    expect(r.out).toContain('squads.SetTimeLock');
    expect(r.out).toContain('[CRITICAL]');
    expect(r.out).toContain('arg newTimeLock = 86400');
    expect(r.code).toBe(0);
  });

  test('another argument or an extra AddMember is a MISMATCH', async () => {
    const changed = await run(example('set-time-lock.json'), { index: 6n, tx: ct([{ name: 'SetTimeLock', args: { newTimeLock: 0 } }]) });
    expect(changed.out).toContain('action #0 SetTimeLock arg newTimeLock: expected 86400, got 0');
    const extra = await run(example('set-time-lock.json'), {
      index: 6n,
      tx: ct([
        { name: 'SetTimeLock', args: { newTimeLock: 86400 } },
        { name: 'AddMember', args: { newMember: testAddress(77), permissions: 7 } },
      ]),
    });
    expect(extra.code).toBe(1);
    expect(extra.out).toContain('action #1: unexpected extra AddMember');
  });

  test('a SetTimeLock below the floor fails, in the intent and on chain', async () => {
    const low = example('set-time-lock.json');
    low.transaction.actions[0].args.newTimeLock = 60;
    expect(() => parseIntent(low)).toThrow('at or above minTimeLockSecs (300)');
    // The chain sets 60 s while the intent says 86400: the floor is reported on top of the arg diff.
    const r = await run(example('set-time-lock.json'), { index: 6n, tx: ct([{ name: 'SetTimeLock', args: { newTimeLock: 60 } }]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain("action #0 SetTimeLock sets the time lock to 60s, below the floor 300s");
    // A vault intent checked against a config SetTimeLock still gets the floor check.
    const v = await run({ ...example('set-reserve-config-max-tvl.json'), index: 6 }, { index: 6n, tx: ct([{ name: 'SetTimeLock', args: { newTimeLock: 0 } }]) });
    expect(v.out).toContain("sets the time lock to 0s, below the floor 300s");
  });

  test('a config transaction checked against a vault intent is a MISMATCH', async () => {
    const r = await run({ ...example('set-reserve-config-max-tvl.json'), index: 6 }, { index: 6n, tx: ct([{ name: 'ChangeThreshold', args: { newThreshold: 1 } }]) });
    expect(r.code).toBe(1);
    expect(r.out).toContain('the transaction is a config transaction; the intent expects vault');
  });
});

describe('upgrades (S9, S14)', () => {
  const PROGRAM = address('8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9');
  const BUFFER = testAddress(80);
  /** A fake build that embeds the program ID, as declare_id! does. */
  const ELF = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, ...getAddressEncoder().encode(PROGRAM), 1, 2, 3]);
  const OTHER_ELF = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, ...getAddressEncoder().encode(testAddress(81)), 1, 2, 3]);
  const bufferAccount = (authority: Address, program: Uint8Array = ELF): Account => {
    const b = new Uint8Array(BUFFER_HEADER + program.length + 5);
    new DataView(b.buffer).setUint32(0, 1, true);
    b[4] = 1;
    b.set(getAddressEncoder().encode(authority), 5);
    b.set(program, BUFFER_HEADER);
    return { owner: BPF_LOADER_UPGRADEABLE, data: b };
  };

  async function setup(o: { buffer?: Account; hash?: string; program?: Uint8Array<ArrayBuffer> } = {}) {
    const vault = await squadsVaultAddress(MS, 0);
    const ixs = await composeUpgrade({ programId: PROGRAM, buffer: BUFFER, vault, spill: vault, soLen: 100, programDataLen: 45 + 100 });
    const pd = await programDataAddress(PROGRAM);
    const intent = {
      version: 'mutav-proposal-intent/v1',
      cluster: 'localnet',
      multisig: MS,
      index: 5,
      title: 'upgrade',
      minTimeLockSecs: 300,
      transaction: {
        kind: 'vault',
        vaultIndex: 0,
        instructions: [
          {
            program: 'loader',
            name: 'Upgrade',
            accounts: { programData: pd, program: PROGRAM, buffer: BUFFER, spill: '$vault', rent: 'SysvarRent111111111111111111111111111111111', clock: 'SysvarC1ock11111111111111111111111111111111', authority: '$vault' },
          },
        ],
      },
      upgrade: { programId: PROGRAM, buffer: BUFFER, spill: vault, expectedHash: o.hash ?? executableHash(ELF) },
    };
    const chain: Chain = {
      tx: await vaultTx(ixs),
      extra: [
        [BUFFER, o.buffer ?? bufferAccount(vault, o.program)],
        [pd, { owner: BPF_LOADER_UPGRADEABLE, data: programData(vault) }],
      ],
    };
    return { intent, chain, vault };
  }

  test('a buffer of the reproduced build, held by the vault: MATCH', async () => {
    const { intent, chain } = await setup();
    const r = await run(intent, chain, {}, ELF);
    expect(r.out).toContain(`local build (--so) executable hash ${executableHash(ELF)}`);
    expect(r.code).toBe(0);
  });

  test('without --so an upgrade fails and says how to build', async () => {
    const { intent, chain } = await setup();
    const r = await run(intent, chain);
    expect(r.code).toBe(1);
    expect(r.out).toContain('solana-verify build --arch v3 --cargo-build-sbf-args="--tools-version v1.57"');
    expect(r.out).toContain('-- --features short-delays');
  });

  test('a local build with other bytes fails', async () => {
    const { intent, chain } = await setup();
    const r = await run(intent, chain, {}, new Uint8Array([...ELF, 4]));
    expect(r.code).toBe(1);
    expect(r.out).toContain("your local build hashes to");
  });

  test('a buffer with other bytes, or held by someone else, fails', async () => {
    const { intent, chain } = await setup({ buffer: bufferAccount(testAddress(82)) });
    const r = await run(intent, chain, {}, ELF);
    expect(r.out).toContain(`buffer authority is ${testAddress(82)}`);
    const other = await setup({ program: new Uint8Array([...ELF, 9]) });
    expect((await run(other.intent, other.chain, {}, ELF)).out).toContain('buffer hash is');
  });

  test('a buffer built for another program ID fails (S14), even when every hash agrees', async () => {
    const { intent, chain } = await setup({ program: OTHER_ELF, hash: executableHash(OTHER_ELF) });
    const r = await run(intent, chain, {}, OTHER_ELF);
    expect(r.code).toBe(1);
    expect(r.out).toContain('do not contain the program ID');
  });

  test('a short-delays buffer is refused off localnet and devnet, even when every hash agrees (#188)', async () => {
    const marked = new Uint8Array([...ELF, ...new TextEncoder().encode(SHORT_DELAYS_MARKER)]);
    const { intent, chain, vault } = await setup({ program: marked, hash: executableHash(marked) });
    // The tool's own clusters may run it.
    expect((await run(intent, chain, {}, marked)).code).toBe(0);
    const p = { upgrade: intent.upgrade, vault, buffer: bufferAccount(vault, marked), programData: { owner: BPF_LOADER_UPGRADEABLE, data: programData(vault) }, so: marked };
    expect(checkUpgradeBuffer({ ...p, cluster: 'devnet' }).failures).toEqual([]);
    expect(checkUpgradeBuffer({ ...p, cluster: 'mainnet' }).failures).toEqual([expect.stringContaining(`the buffer holds the build-flavour marker ${SHORT_DELAYS_MARKER}`)]);
  });

  test('an Upgrade from another buffer than the intent names fails', async () => {
    const { intent, chain } = await setup();
    const vault = await squadsVaultAddress(MS, 0);
    const ixs = await composeUpgrade({ programId: PROGRAM, buffer: testAddress(83), vault, spill: vault, soLen: 100, programDataLen: 145 });
    const r = await run(intent, { ...chain, tx: await vaultTx(ixs) }, {}, ELF);
    expect(r.code).toBe(1);
    expect(r.out).toContain(`Upgrade buffer is ${testAddress(83)}, expected ${BUFFER}`);
  });

  test('a loader SetAuthority beside an Upgrade is refused by the validator', async () => {
    const { intent, chain } = await setup();
    (intent.transaction.instructions as unknown[]).push({ program: 'loader', name: 'SetAuthority', accounts: { account: PROGRAM, currentAuthority: '$vault' } });
    const r = await run(intent, chain, {}, ELF);
    expect(r.code).toBe(2);
    expect(r.out).toContain('may hold only the loader Upgrade and at most one ExtendProgram');
  });

  test('an upgrade intent is an allowlist: any other instruction, or a second Extend, is refused (#146)', async () => {
    const extend = { program: 'loader', name: 'ExtendProgramChecked', args: { additionalBytes: 1 }, accounts: {} };
    for (const extra of [
      [{ program: 'system', name: 'Transfer', args: { lamports: 1 }, accounts: {} }],
      [{ program: 'loader', name: 'Write', args: {}, accounts: {} }],
      [extend, extend],
    ]) {
      const { intent, chain } = await setup();
      (intent.transaction.instructions as unknown[]).unshift(...extra);
      const r = await run(intent, chain, {}, ELF);
      expect(r.code).toBe(2);
      expect(r.out).toContain('may hold only the loader Upgrade and at most one ExtendProgram');
    }
    const { intent } = await setup();
    (intent.transaction.instructions as unknown[]).unshift(extend);
    expect(() => parseIntent(intent)).not.toThrow();
  });

  test('on chain, a loader Write or any other instruction beside an Upgrade fails (#146)', async () => {
    const { intent, chain, vault } = await setup();
    const ixs = await composeUpgrade({ programId: PROGRAM, buffer: BUFFER, vault, spill: vault, soLen: 100, programDataLen: 145 });
    const write: Instruction = {
      programAddress: BPF_LOADER_UPGRADEABLE,
      accounts: [{ address: BUFFER, role: AccountRole.WRITABLE }, { address: vault, role: AccountRole.READONLY_SIGNER }],
      data: new Uint8Array([...le(1, 4), ...le(0, 4), ...le(1, 8), 0xff]),
    };
    for (const [extra, name] of [[write, 'loader.Write'], [await transfer(), 'system.Transfer']] as const) {
      const r = await run(intent, { ...chain, tx: await vaultTx([...ixs, extra]) }, {}, ELF);
      expect(r.code).toBe(1);
      expect(r.out).toContain(`${name} beside an Upgrade is refused`);
    }
  });

  test('containsBytes', () => {
    expect(containsBytes(new Uint8Array([1, 2, 3, 2, 3, 4]), new Uint8Array([2, 3, 4]))).toBe(true);
    expect(containsBytes(new Uint8Array([1, 2, 3]), new Uint8Array([3, 4]))).toBe(false);
  });
});

describe('cluster and arguments', () => {
  test('mainnet is refused, by flag and by genesis hash', async () => {
    expect((await run(example('set-reserve-config-max-tvl.json'), {}, { cluster: 'mainnet' })).out).toContain('mainnet is refused');
    const g = await run(example('set-reserve-config-max-tvl.json'), { genesis: MAINNET_GENESIS });
    expect(g.code).toBe(2);
    expect(g.out).toContain('serves mainnet');
  });
  test('the intent cluster must be --cluster; devnet needs devnet genesis', async () => {
    expect((await run(example('set-reserve-config-max-tvl.json'), {}, { cluster: 'devnet' })).out).toContain('the intent is for localnet, not --cluster devnet');
    const devIntent = { ...example('set-reserve-config-max-tvl.json'), cluster: 'devnet' };
    const r = await run(devIntent, { genesis: DEVNET_GENESIS }, { cluster: 'devnet', rpc: 'https://api.devnet.solana.com' });
    expect(r.out).not.toContain('could not run');
  });
  test('bad --index, --intent or --so are refused before any read', async () => {
    expect(() => parseIndex('0')).toThrow('--index');
    expect(() => parseIndex('1.5')).toThrow('--index');
    expect(parseIndex('18446744073709551615')).toBe(18446744073709551615n);
    expect((await run(example('set-reserve-config-max-tvl.json'), {}, { intent: 'intent.txt' })).out).toContain('.json');
    expect((await run(example('set-reserve-config-max-tvl.json'), {}, { so: 'mutav.json' })).out).toContain('--so must be');
  });
});

describe('intent validation', () => {
  test('the committed examples are valid', () => {
    for (const f of ['set-reserve-config-max-tvl.json', 'set-time-lock.json']) expect(() => parseIntent(example(f))).not.toThrow();
  });
  test('unknown keys, bad addresses and a zero index are listed together', () => {
    const e = () => parseIntent({ ...example('set-reserve-config-max-tvl.json'), index: 0, multisig: 'nope', extra: 1 });
    expect(e).toThrow('unknown key "extra"');
    expect(e).toThrow('intent.multisig: not a base58 address');
    expect(e).toThrow('intent.index');
  });
  test('$any is allowed only for payer accounts', () => {
    const i = example('set-reserve-config-max-tvl.json');
    i.transaction.instructions[0].accounts.reserveConfig = '$any';
    expect(() => parseIntent(i)).toThrow('"$any" is allowed only for');
    const ata = example('set-reserve-config-max-tvl.json');
    ata.transaction.instructions = [{ program: 'ata', name: 'CreateIdempotent', accounts: { payer: '$any' } }];
    expect(() => parseIntent(ata)).not.toThrow();
  });
  test('a raw entry for the loader or the MUTAV program is refused', () => {
    for (const programId of [BPF_LOADER_UPGRADEABLE, '8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9', testAddress(30)]) {
      const i = { ...example('set-reserve-config-max-tvl.json'), mutavProgramId: testAddress(30) };
      i.transaction = { kind: 'vault', vaultIndex: 0, instructions: [{ program: 'raw', programId, dataSha256: 'a'.repeat(64), reason: 'r', accounts: [] }] };
      expect(() => parseIntent(i)).toThrow('must be named, never listed raw');
    }
  });
  test('null and the string "null" differ', () => {
    const want = parseIntent({ ...example('set-time-lock.json'), transaction: { kind: 'vault', vaultIndex: 0, instructions: [{ program: 'spl-token', name: 'SetAuthority', args: { newAuthority: null } }] } });
    const t = want.transaction as Extract<typeof want.transaction, { kind: 'vault' }>;
    const got: DecodedInstruction = { family: 'spl-token', programId: address('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA'), name: 'SetAuthority', args: { newAuthority: null }, accounts: [], remaining: [], dataHex: '', dataSha256: '', risks: [] };
    expect(compareVault(t.instructions, [got], MS)).toEqual([]);
    expect(compareVault(t.instructions, [{ ...got, args: { newAuthority: 'null' } }], MS).length).toBe(1);
  });
  test('raw entries need a data hash and a reason; mainnet and non-object input are refused', () => {
    const i = example('set-reserve-config-max-tvl.json');
    i.transaction.instructions = [{ program: 'raw', programId: SYSTEM_PROGRAM, dataSha256: 'xyz', accounts: [] }];
    expect(() => parseIntent(i)).toThrow('dataSha256');
    expect(() => parseIntent(i)).toThrow('missing "reason"');
    expect(() => parseIntent({ ...example('set-time-lock.json'), cluster: 'mainnet' })).toThrow('mainnet is not supported');
    expect(() => parseIntent([1, 2, 3])).toThrow('must be a JSON object');
  });
  test('an Upgrade needs the upgrade block, and the block needs an Upgrade', () => {
    const i = example('set-reserve-config-max-tvl.json');
    i.transaction.instructions = [{ program: 'loader', name: 'Upgrade', accounts: {} }];
    expect(() => parseIntent(i)).toThrow('needs the "upgrade" block');
    const j = example('set-reserve-config-max-tvl.json');
    j.upgrade = { programId: SYSTEM_PROGRAM, buffer: SYSTEM_PROGRAM, spill: SYSTEM_PROGRAM, expectedHash: 'a'.repeat(64) };
    expect(() => parseIntent(j)).toThrow('no loader Upgrade instruction');
  });
  test('the documented path convention', () => {
    expect(intentPath({ cluster: 'devnet', multisig: MS, index: 12n })).toBe('governance/intents/devnet/5842jNQd/12.json');
  });
  test('numbers and decimal strings compare equal; booleans and other types do not', () => {
    const want = parseIntent({ ...example('set-time-lock.json'), transaction: { kind: 'vault', vaultIndex: 0, instructions: [{ program: 'compute-budget', name: 'SetComputeUnitLimit', args: { units: '1000' } }] } });
    const t = want.transaction as Extract<typeof want.transaction, { kind: 'vault' }>;
    const got: DecodedInstruction = { family: 'compute-budget', programId: address('ComputeBudget111111111111111111111111111111'), name: 'SetComputeUnitLimit', args: { units: 1000 }, accounts: [], remaining: [], dataHex: '', dataSha256: '', risks: [] };
    expect(compareVault(t.instructions, [{ ...got, args: { units: 1000 } }], MS)).toEqual([]);
    expect(compareVault(t.instructions, [{ ...got, args: { units: true } as never }], MS).length).toBe(1);
  });
});

describe('audit #5 follow-up checks', () => {
  const intent = example('set-reserve-config-max-tvl.json');
  const PROTO = testAddress(90);
  const [G0, G1, PAUSER] = [testAddress(91), testAddress(92), testAddress(93)];
  const DEFAULT = address('11111111111111111111111111111111');
  const protocolAccount = async (guardians: Address[], pauser: Address): Promise<[Address, Account]> => [
    PROTO,
    { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(getProtocolConfigEncoder().encode({ ...blankProtocol(), admin: await squadsVaultAddress(MS, 0), pauser, guardians })) },
  ];
  const propose = async (params: never[]) => {
    const admin = createNoopSigner(await squadsVaultAddress(MS, 0));
    return getProposeConfigChangeInstruction(
      { admin, payer: admin, protocol: PROTO, reserveConfig: testAddress(94), state: testAddress(95), pendingConfig: testAddress(96), eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS, target: PROTO, params },
      { programAddress: MUTAV_PROGRAM_ADDRESS },
    );
  };

  test('removing the last vetoer besides the admin fails; with another left it is reported (R5P-1)', async () => {
    const remove = await propose([{ __kind: 'Guardian', slot: 0, key: DEFAULT, old: G0 }] as never);
    let r = await run(intent, { tx: await vaultTx([remove]), extra: [await protocolAccount([G0, DEFAULT, DEFAULT], DEFAULT)] });
    expect(r.out).toContain('removes the last vetoer besides the admin');
    r = await run(intent, { tx: await vaultTx([remove]), extra: [await protocolAccount([G0, G1, DEFAULT], PAUSER)] });
    expect(r.out).not.toContain('removes the last vetoer');
    expect(r.out).toContain(`vetoers left besides the admin after it activates: ${PAUSER}, ${G1}`);
    expect(r.out).not.toContain('under the floor');
    // NEW-P2-1: one left is under the floor of two: appoint the replacement first.
    r = await run(intent, { tx: await vaultTx([remove]), extra: [await protocolAccount([G0, DEFAULT, DEFAULT], PAUSER)] });
    expect(r.out).toContain('leaves 1 vetoer besides the admin, under the floor of 2: appoint the replacement first');
  });

  test('a change already pending on the target is a warning, unless the message clears it first (R5T-5)', async () => {
    const change = await propose([{ __kind: 'Protocol', fields: [{ __kind: 'FeeTakeBps', fields: [2_500] }] }] as never);
    const slot = await pendingConfigPda(PROTO, { programAddress: MUTAV_PROGRAM_ADDRESS });
    const held: [Address, Account] = [slot, { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(8) }];
    let r = await run(intent, { tx: await vaultTx([change]), extra: [held] });
    expect(r.out).toContain(`warning: a config change is already pending on ${PROTO} (${slot})`);
    r = await run(intent, { tx: await vaultTx([change]) });
    expect(r.out).not.toContain('already pending');
    r = await run(intent, { tx: await vaultTx([change]), extra: [[slot, { owner: DEFAULT, data: new Uint8Array(0) }]] });
    expect(r.out).not.toContain('already pending');
  });

  test("a role key's operator marker is computed, never trusted (AV-P2-2)", async () => {
    const K = testAddress(110);
    const bare = getProposeAdminInstruction({ admin: createNoopSigner(await squadsVaultAddress(MS, 0)), protocol: PROTO, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS, key: K }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    let r = await run(intent, { tx: await vaultTx([await withOperatorKeyMarkers(bare, [K], { programAddress: MUTAV_PROGRAM_ADDRESS })]) });
    expect(r.out).not.toContain('are not the operator markers');
    r = await run(intent, { tx: await vaultTx([await withOperatorKeyMarkers(bare, [testAddress(111)], { programAddress: MUTAV_PROGRAM_ADDRESS })]) });
    expect(r.out).toContain(`propose_admin: remaining accounts`);
    expect(r.out).toContain(`are not the operator markers of ${K}`);
  });

  test('a proposed admin must be the vault of a time-locked Squads v4 multisig (ADR 0040, A2-NEW-R1-3)', async () => {
    const NEXT = testAddress(120);
    const key = await squadsVaultAddress(NEXT, 0);
    const tx = async (k: Address) => {
      const bare = getProposeAdminInstruction({ admin: createNoopSigner(await squadsVaultAddress(MS, 0)), protocol: PROTO, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS, key: k }, { programAddress: MUTAV_PROGRAM_ADDRESS });
      const ix = await withOperatorKeyMarkers(bare, [k], { programAddress: MUTAV_PROGRAM_ADDRESS });
      const message = compileMessage(await squadsVaultAddress(MS, 0), [ix]);
      const d = decodeInstruction(resolveMessage(message)[0]!, { mutavProgramIds: [MUTAV_PROGRAM_ADDRESS] });
      // The intent lists exactly what is on chain: only the Squads check can tell a bad key apart.
      const matching = structuredClone(intent);
      matching.transaction.instructions = [{ program: 'mutav', name: d.name, args: d.args, accounts: Object.fromEntries(d.accounts.map((a) => [a.name, a.address])), remainingAccounts: d.remaining.map((a) => a.address) }];
      return { intent: matching, tx: await vaultTx([ix]) };
    };
    const good = await tx(key);
    const on = (account: Account): [Address, Account][] => [[NEXT, account]];
    const squads = (o: Parameters<typeof multisigBytes>[0]) => on({ owner: SQUADS_V4_PROGRAM, data: multisigBytes(o) });
    const flag = { 'new-admin-multisig': NEXT };
    const check = (extra: [Address, Account][], args: Record<string, string> = flag, t = good) => run(t.intent, { tx: t.tx, extra }, args);

    let r: Awaited<ReturnType<typeof run>>;
    const refused = async (extra: [Address, Account][], why: string, args = flag as Record<string, string>, t = good) => {
      r = await check(extra, args, t);
      expect(r.out).toContain(why);
      expect(r.out).not.toContain('MATCH: the on-chain');
      expect(r.code).toBe(1);
    };
    // The address alone never passes: a vault does not name its multisig.
    await refused(squads({ timeLock: 300 }), 'pass --new-admin-multisig', {});

    // At the floor (300 s, expected-state): MATCH, and the new multisig's facts are printed.
    r = await check(squads({ timeLock: 300 }));
    expect(r.out).toContain(`new protocol admin ${key}: vault 0 of Squads multisig ${NEXT}, threshold 2 of 3, time lock 300s`);
    expect(r.code).toBe(0);

    await refused(squads({ timeLock: 299 }), 'time_lock 299s is below the floor 300s');
    await refused(squads({ configAuthority: testAddress(121) }), 'config_authority is');
    await refused([], `multisig ${NEXT} not found`);
    await refused(on({ owner: SYSTEM_PROGRAM, data: multisigBytes({}) }), 'not owned by the Squads v4 program');
    await refused(on({ owner: SQUADS_V4_PROGRAM, data: new Uint8Array(8) }), 'discriminator mismatch');
    // A plain key, or the multisig account itself instead of its vault.
    await refused(squads({}), `vault 0 of multisig ${NEXT} is ${key}`, flag, await tx(testAddress(122)));
    await refused(squads({}), `vault 0 of multisig ${NEXT} is ${key}`, flag, await tx(NEXT));
  });

  test('accept_admin by a vault and activate_config_change with Guardian params carry the right markers (delta re-review)', async () => {
    const vault = await squadsVaultAddress(MS, 0);
    const accept = getAcceptAdminInstruction({ newAdmin: createNoopSigner(vault), protocol: PROTO, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS }, { programAddress: MUTAV_PROGRAM_ADDRESS });
    let r = await run(intent, { tx: await vaultTx([await withOperatorKeyMarkers(accept, [vault], { programAddress: MUTAV_PROGRAM_ADDRESS })]) });
    expect(r.out).not.toContain('are not the operator markers');
    r = await run(intent, { tx: await vaultTx([accept]) });
    expect(r.out).toContain(`accept_admin: remaining accounts none are not the operator markers of ${vault}`);

    const [K, PENDING] = [testAddress(112), testAddress(113)];
    const activate = getActivateConfigChangeInstruction(
      { protocol: PROTO, reserveConfig: testAddress(94), state: testAddress(95), treasuryAccount: testAddress(98), paymentsAccount: testAddress(99), pendingConfig: PENDING, payer: vault, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS },
      { programAddress: MUTAV_PROGRAM_ADDRESS },
    );
    const pending = (params: never[]): [Address, Account] => [
      PENDING,
      { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(getPendingConfigChangeEncoder().encode({ version: 1, bump: 255, target: PROTO, readyAt: 0n, expiresAt: 0n, payer: vault, params })) },
    ];
    const guardian = pending([{ __kind: 'Guardian', slot: 0, key: K, old: G0 }] as never);
    r = await run(intent, { tx: await vaultTx([await withOperatorKeyMarkers(activate, [K], { programAddress: MUTAV_PROGRAM_ADDRESS })]), extra: [guardian] });
    expect(r.out).not.toContain('are not the operator markers');
    r = await run(intent, { tx: await vaultTx([activate]), extra: [guardian] });
    expect(r.out).toContain(`activate_config_change: remaining accounts none are not the operator markers of ${K}`);
    // A removal (default key) needs no marker; a change without Guardian params is not checked.
    r = await run(intent, { tx: await vaultTx([activate]), extra: [pending([{ __kind: 'Guardian', slot: 0, key: DEFAULT, old: G0 }] as never)] });
    expect(r.out).not.toContain('are not the operator markers');
    r = await run(intent, { tx: await vaultTx([activate]), extra: [pending([{ __kind: 'RevokePauser', old: PAUSER }] as never)] });
    expect(r.out).not.toContain('operator markers');
    r = await run(intent, { tx: await vaultTx([activate]) });
    expect(r.out).toContain(`the pending change ${PENDING} cannot be read`);
  });

  test("max_held_bps stays at or below the external slot's cap_bps (ADR 0045)", async () => {
    const RC = testAddress(94);
    const o = { programAddress: MUTAV_PROGRAM_ADDRESS };
    const admin = createNoopSigner(await squadsVaultAddress(MS, 0));
    const SLOT = await externalSlotPda(RC, o);
    const base = { admin, protocol: PROTO, reserveConfig: RC, state: testAddress(95), external: SLOT, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS };
    const bounds = (capBps: number) => ({ capBps, haircutBps: 0, maxAgeSecs: 1, raisePeriodSecs: 1, maxRaisePerPeriod: 1n });
    const change = (params: unknown[]) => getProposeConfigChangeInstruction({ ...base, payer: admin, pendingConfig: testAddress(96), target: RC, params: params as never }, o);
    const held = (x: number) => ({ __kind: 'Reserve', fields: [{ __kind: 'MaxHeldBps', fields: [x] }] });
    const cap = (x: number) => ({ __kind: 'ExternalBounds', fields: [bounds(x)] });
    const setHeld = (x: number) => getSetReserveConfigInstruction({ ...base, treasuryAccount: testAddress(98), paymentsAccount: testAddress(99), params: [{ __kind: 'MaxHeldBps', fields: [x] }] }, o);
    const setCap = (x: number) => getSetExternalBoundsInstruction({ ...base, bounds: bounds(x) }, o);
    const addSlot = getAddExternalSlotInstruction({ ...base, payer: admin }, o);
    const reserve = (maxHeldBps: number): [Address, Account] => [RC, { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(getReserveConfigEncoder().encode({ ...blankConfig(), maxHeldBps })) }];
    const slot = (capBps: number): [Address, Account] => {
      const blank = getExternalSlotDecoder().decode(new Uint8Array(512));
      return [SLOT, { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(getExternalSlotEncoder().encode({ ...blank, capBps })) }];
    };
    const PENDING_RC = await pendingConfigPda(RC, o);
    const waiting = (params: unknown[]): [Address, Account] => [
      PENDING_RC,
      { owner: MUTAV_PROGRAM_ADDRESS, data: new Uint8Array(getPendingConfigChangeEncoder().encode({ version: 1, bump: 255, target: RC, readyAt: 0n, expiresAt: 1n, payer: RC, params: params as never })) },
    ];
    const onPending = { ...base, pendingConfig: PENDING_RC, payer: testAddress(96) };
    const cancel = getCancelConfigChangeInstruction({ ...onPending, authority: admin }, o);
    const activate = getActivateConfigChangeInstruction({ ...onPending, treasuryAccount: testAddress(98), paymentsAccount: testAddress(99) }, o);
    const live = [reserve(2_000), slot(2_000)];
    const cases: [Instruction[], [Address, Account][], string | null][] = [
      // One of the two against the other's live value.
      [[change([held(2_001)])], live, 'max_held_bps 2001 is above'],
      [[change([held(2_000)])], [reserve(0), slot(2_000)], null],
      [[setCap(1_999)], live, "cap_bps 1999"],
      [[setHeld(1_000)], live, null],
      [[setHeld(1_000)], [reserve(2_000), slot(500)], 'max_held_bps 1000 is above'],
      // Both in one proposal, in one change or in two instructions.
      [[change([held(3_000), cap(3_000)])], live, null],
      [[change([held(3_000), cap(2_999)])], live, 'max_held_bps 3000 is above'],
      [[setCap(500), setHeld(500)], live, null],
      // A new slot has a cap of 0: max_held_bps 0 passes, anything else does not.
      [[addSlot], [reserve(0)], null],
      [[addSlot], [reserve(1)], 'max_held_bps 1 is above'],
      // Right now and once the change is activated are two states, and both must hold.
      [[setCap(1_000), change([cap(3_000)])], live, 'once it has run, max_held_bps 2000 is above'],
      [[setCap(500), change([held(500)])], live, 'once it has run, max_held_bps 2000 is above'],
      [[setCap(1_000), setHeld(1_000), change([held(2_000)])], live, 'is activated, max_held_bps 2000 is above'],
      [[setCap(1_000), setHeld(1_000), change([held(2_000), cap(2_000)])], live, null],
      // A change already waiting on chain counts, unless the message cancels it.
      [[setCap(2_000)], [reserve(2_000), slot(3_000), waiting([held(3_000)])], 'is activated, max_held_bps 3000 is above'],
      [[cancel, setCap(2_000)], [reserve(2_000), slot(3_000), waiting([held(3_000)])], null],
      [[activate], [reserve(2_000), slot(2_000), waiting([held(3_000)])], 'once it has run, max_held_bps 3000 is above'],
      [[activate], [reserve(2_000), slot(3_000), waiting([held(3_000)])], null],
      // No slot: no rule. A reserve that cannot be read fails.
      [[change([held(5_000)])], [reserve(0)], null],
      [[setCap(1)], [slot(2)], `the reserve config ${RC} cannot be read`],
    ];
    for (const [ixs, extra, want] of cases) {
      const { out } = await run(intent, { tx: await vaultTx(ixs), extra });
      if (want) expect(out).toContain(want);
      else expect(out).not.toMatch(/is above the external slot|cannot be read to compare/);
    }
  });

  test('two propose_config_change in one message fail (R5T-5)', async () => {
    const one = await propose([{ __kind: 'RevokePauser', old: PAUSER }] as never);
    const r = await run(intent, { tx: await vaultTx([one, one]), extra: [await protocolAccount([G0, DEFAULT, DEFAULT], PAUSER)] });
    expect(r.out).toContain('2 propose_config_change in one transaction');
  });

  test('a return needs --transfer-sig; its ref_hash and transfer are checked (R5T-2)', async () => {
    const { getBase58Decoder } = await import('@solana/kit');
    const sig = getBase58Decoder().decode(new Uint8Array(64).fill(9));
    const vault = await squadsVaultAddress(MS, 0);
    // SENDER owns SENDER_TA, the token account that sent the 9 BRS.
    const [AUTH, FROM, MINT, SENDER, SENDER_TA] = [testAddress(100), testAddress(101), testAddress(102), testAddress(103), testAddress(104)];
    const ret = (refHash: Uint8Array, to: Address = SENDER_TA) =>
      getReturnUnsolicitedInstruction(
        { admin: createNoopSigner(vault), protocol: PROTO, reserveConfig: testAddress(94), state: testAddress(95), vaultAuthority: AUTH, from: FROM, to, mint: MINT, tokenProgram: TOKEN_PROGRAM, systemProgram: SYSTEM_PROGRAM, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS, source: UnsolicitedSource.Unsolicited, amount: 5n, refHash },
        { programAddress: MUTAV_PROGRAM_ADDRESS },
      );
    const bal = (i: number, owner: Address, amount: string) => ({ accountIndex: i, mint: MINT, owner, uiTokenAmount: { amount } });
    const tx: TransferTransaction = {
      blockTime: Math.floor(Date.now() / 1000) - 3_600,
      meta: { err: null, preBalances: [0, 0], postBalances: [0, 0], preTokenBalances: [bal(0, SENDER, '9'), bal(1, AUTH, '0')], postTokenBalances: [bal(0, SENDER, '0'), bal(1, AUTH, '9')] },
      transaction: { message: { accountKeys: [SENDER_TA, testAddress(105)] } },
    };
    const good = await vaultTx([ret(await returnRefHash(sig))]);
    let r = await run(intent, { tx: good });
    expect(r.out).toContain('pass --transfer-sig');
    r = await run(intent, { tx: good, txs: { [sig]: tx } }, { 'transfer-sig': sig });
    expect(r.out).toContain('checks out (reference, amount, 30 days)');
    expect(r.out).not.toContain('return_unsolicited: ref_hash');
    r = await run(intent, { tx: await vaultTx([ret(new Uint8Array(32))]), txs: { [sig]: tx } }, { 'transfer-sig': sig });
    expect(r.out).toContain('is not sha256 of --transfer-sig');
    // More than the transfer brought in.
    const big = getReturnUnsolicitedInstruction(
      { admin: createNoopSigner(vault), protocol: PROTO, reserveConfig: testAddress(94), state: testAddress(95), vaultAuthority: AUTH, from: FROM, to: SENDER_TA, mint: MINT, tokenProgram: TOKEN_PROGRAM, systemProgram: SYSTEM_PROGRAM, eventAuthority: testAddress(97), program: MUTAV_PROGRAM_ADDRESS, source: UnsolicitedSource.Unsolicited, amount: 10n, refHash: await returnRefHash(sig) },
      { programAddress: MUTAV_PROGRAM_ADDRESS },
    );
    r = await run(intent, { tx: await vaultTx([big]), txs: { [sig]: tx } }, { 'transfer-sig': sig });
    expect(r.out).toContain('the return (10) is above what the transfer brought in (9)');
    r = await run(intent, { tx: good, txs: {} }, { 'transfer-sig': sig });
    expect(r.out).toContain('the transfer transaction was not found');
  });
});
