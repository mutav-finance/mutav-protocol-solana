import { afterEach, describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { address, getAddressEncoder, type Address, type ReadonlyUint8Array } from '@solana/kit';
import {
  AGENCY_BOOK_DISCRIMINATOR,
  externalSlotPda,
  findReserveAddresses,
  getExternalSlotDecoder,
  getExternalSlotEncoder,
  getAgencyBookDecoder,
  getAgencyBookSize,
  getPendingConfigChangeEncoder,
  getVaultStateDecoder,
  getVaultStateEncoder,
  getVaultStateSize,
  pendingConfigPda,
  operatorKeyPda,
  guaranteePda,
  VAULT_STATE_DISCRIMINATOR,
  type AgencyBook,
  type VaultState,
  getGuaranteeDecoder,
  getGuaranteeEncoder,
  getGuaranteeSize,
  getProductDecoder,
  getProductEncoder,
  getProductSize,
  getProtocolConfigDecoder,
  getProtocolConfigEncoder,
  getReserveConfigDecoder,
  getReserveConfigEncoder,
  GUARANTEE_DISCRIMINATOR,
  PRODUCT_DISCRIMINATOR,
  productPda,
  protocolPda,
  type Guarantee,
  type PendingAdjustment,
  type Product,
  type ProtocolConfig,
  type ReserveConfig,
} from '../../clients/js/src';
import { blankConfig } from '../../clients/js/test/fakes';
import { programDataAddress } from '../devnet/lib/compose';
import { BPF_LOADER_UPGRADEABLE_ID, executableHash, SHORT_DELAYS_MARKER } from '../devnet/lib/hash';
import { DEFAULT_PUBKEY, squadsVaultAddress, SQUADS_V4_PROGRAM } from '../devnet/lib/squads';
import {
  balanceDelta,
  checkBeneficiaryChanges,
  checkBeneficiaryChangesOnChain,
  checkLimits,
  checkUnsolicited,
  checkUnsolicitedMoves,
  checkImmediateLoosenings,
  FETCH_CONCURRENCY,
  scanReserveState,
  stateScanFindings,
  recoverAgencyKey,
  checkMultisig,
  checkNonces,
  checkOutflows,
  checkPendingAdjustments,
  checkProduct,
  checkProgram,
  checkProtocol,
  checkReserveConfig,
  checkProposals,
  COMPARED_FIELDS,
  WATCH_IGNORED,
  productRulesHash,
  squadsProposalAddress,
  squadsTransactionAddress,
} from '../governance/lib/checks';
import { intentPath, parseExpectedState, type ExpectedState } from '../governance/lib/expected';
import { kitSource, type SignatureInfo, type TxBalances, type WatchSource } from '../governance/lib/source';
import { exitCode, formatReport, runChecks } from '../governance/watch';
import { A, B, blankProtocol, C, multisigBytes } from './fixtures';
import { proposalBytes } from './squads-tx-fixtures';

const RAW = JSON.parse(readFileSync(join(import.meta.dir, '..', '..', 'governance', 'expected-state.devnet.json'), 'utf8'));
const ELF = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 2, 3, 4, 0, 0]);
const NOW = 1_800_000_000;

/** A zeroed account of `size` with its discriminator, decoded. */
function zero<T>(size: number, disc: ReadonlyUint8Array, decode: (b: Uint8Array) => T): T {
  const b = new Uint8Array(size);
  b.set(disc, 0);
  return decode(b);
}

/** Product 1 v1 as the fixture chain holds it (48 h adjustment delay). */
const productBytes = (o: Partial<Product> = {}) =>
  new Uint8Array(
    getProductEncoder().encode({
      ...zero(getProductSize(), PRODUCT_DISCRIMINATOR, (b) => getProductDecoder().decode(b)),
      productId: 1,
      productVersion: 1,
      status: 1,
      adjustDelaySecs: 48n * 3_600n,
      ...o,
    }),
  );

/** The committed file with its layout-pass placeholders filled for the fixture chain. */
const FILLED = await (async () => {
  const r = structuredClone(RAW);
  const programAddress = r.program.id as Address;
  r.protocol.address = await protocolPda({ programAddress });
  r.protocol.rentCollector = A;
  r.protocol.complianceAccount = C;
  const res = await findReserveAddresses(0, { programAddress });
  r.reserveConfig.address = res.config;
  r.reserve.tokenAccount = res.reserve;
  r.product.rulesSha256 = productRulesHash(productBytes());
  r.reserveConfig.mutavCapitalWallet = C;
  r.reserveConfig.investorAllowlistRoot = 'ab'.repeat(32);
  return r;
})();

const SHARE_MINT = (await findReserveAddresses(0, { programAddress: RAW.program.id as Address })).shareMint;

/** The devnet expected state, filled, with the fixture program bytes' hash. */
function expected(): ExpectedState {
  const e = parseExpectedState(structuredClone(FILLED));
  e.program.executableHash = executableHash(ELF);
  return e;
}

function msBytes(m: ExpectedState['multisigs']['admin'], o: Parameters<typeof multisigBytes>[0] = {}, txIndex?: bigint) {
  const b = multisigBytes({
    threshold: m.threshold,
    timeLock: m.timeLockSecs,
    members: m.members.map((x) => [x.key, x.permissions] as [Address, number]),
    ...o,
  });
  // transaction_index sits after discriminator, create_key, config_authority, threshold and time_lock.
  new DataView(b.buffer).setBigUint64(8 + 32 + 32 + 2 + 4, txIndex ?? m.lastKnownTransactionIndex, true);
  return b;
}

function programDataBytes(authority: Address | null, elf = ELF) {
  const b = new Uint8Array(45 + elf.length + 6);
  new DataView(b.buffer).setUint32(0, 3, true);
  if (authority) {
    b[12] = 1;
    b.set(getAddressEncoder().encode(authority), 13);
  }
  b.set(elf, 45);
  return b;
}

function protocolBytes(e: ExpectedState, o: Partial<ProtocolConfig> = {}) {
  const p = e.protocol;
  return new Uint8Array(
    getProtocolConfigEncoder().encode({
      ...blankProtocol(),
      admin: p.admin,
      pauser: p.pauser,
      guardians: [...p.guardians, DEFAULT_PUBKEY, DEFAULT_PUBKEY, DEFAULT_PUBKEY].slice(0, 3),
      paused: p.paused ? 1 : 0,
      feeTakeBps: p.feeTakeBps,
      minCoverageRatioBps: p.minCoverageRatioBps,
      maxCoverAdjustBpsCeiling: p.maxCoverAdjustBpsCeiling,
      configDelaySecs: p.configDelaySecs,
      rentCollector: p.rentCollector,
      complianceAccount: p.complianceAccount,
      reserveCount: p.reserveCount,
      productCount: p.productCount,
      ...o,
    }),
  );
}

type ReserveOverrides = Partial<Omit<ReserveConfig, 'caps'>> & { caps?: Partial<ReserveConfig['caps']> };

function reserveBytes(e: ExpectedState, o: ReserveOverrides = {}) {
  const r = e.reserveConfig;
  const b = blankConfig();
  const { caps, ...rest } = o;
  return new Uint8Array(
    getReserveConfigEncoder().encode({
      ...b,
      reserveIndex: r.reserveIndex,
      jurisdiction: new TextEncoder().encode(r.jurisdiction),
      reserveMint: r.reserveMint,
      operator: r.operator,
      paymentsAccount: r.paymentsAccount,
      treasuryAccount: r.treasuryAccount,
      statusFlags: r.sandboxed ? 1 : 0,
      coverageRatioBps: r.coverageRatioBps,
      maxCoverAdjustUntil: r.maxCoverAdjustUntil,
      productMask: r.productMask,
      riskBandMin: r.riskBandMin,
      riskBandMax: r.riskBandMax,
      closeDelaySecs: r.closeDelaySecs,
      settleGraceSecs: r.settleGraceSecs,
      disabledOps: r.disabledOps,
      reserveAdmin: r.reserveAdmin,
      reserveTokenProgram: r.reserveTokenProgram,
      mutavCapitalWallet: r.mutavCapitalWallet,
      featureFlags: r.featureFlags,
      investorAllowlistRoot: Buffer.from(r.investorAllowlistRoot, 'hex'),
      kycAttester: r.kycAttester,
      attestationProgram: r.attestationProgram,
      requiredAttestationType: Buffer.from(r.requiredAttestationType, 'hex'),
      attesterEpoch: r.attesterEpoch,
      shareMint: SHARE_MINT,
      caps: { ...b.caps, ...r.caps, ...(caps ?? {}) },
      ...rest,
    }),
  );
}

type Fake = {
  accounts: Map<string, { owner: Address; data: Uint8Array }>;
  existing: Set<string>;
  nonces: Record<string, Address[]>;
  sigs: SignatureInfo[];
  txs: Record<string, TxBalances>;
  events?: Record<string, { name: string; event: Record<string, unknown> }[]>;
  adjustments?: { address: Address; data: PendingAdjustment }[];
  books?: { address: Address; data: AgencyBook }[];
  failOn?: keyof WatchSource;
};

function source(f: Fake): WatchSource {
  const guard = (k: keyof WatchSource) => {
    if (f.failOn === k) throw new Error('fetch failed: 429 Too Many Requests');
  };
  return {
    async account(a) {
      guard('account');
      return f.accounts.get(a) ?? null;
    },
    async accounts(addrs) {
      guard('accounts');
      return addrs.map((a) => f.accounts.get(a)?.data ?? null);
    },
    async exist(addrs) {
      guard('exist');
      return addrs.map((a) => f.existing.has(a));
    },
    async nonceAccountsWithAuthority(a) {
      guard('nonceAccountsWithAuthority');
      return f.nonces[a] ?? [];
    },
    async signatures(_a, o) {
      guard('signatures');
      const from = o.before ? f.sigs.findIndex((s) => s.signature === o.before) + 1 : 0;
      return f.sigs.slice(from, from + o.limit);
    },
    async transaction(s) {
      guard('transaction');
      const tx = f.txs[s];
      // As `kitSource`: a listed transaction the RPC does not serve is an error.
      if (!tx) throw new Error(`transaction ${s} not found`);
      return tx;
    },
    async mutavEvents(s) {
      guard('mutavEvents');
      return f.events?.[s] ?? [];
    },
    async pendingAdjustments() {
      guard('pendingAdjustments');
      return f.adjustments ?? [];
    },
    async agencyBooks() {
      guard('agencyBooks');
      return f.books ?? [];
    },
  };
}

/** A chain that matches the expected state exactly. */
async function matching(e: ExpectedState): Promise<Fake> {
  const accounts = new Map<string, { owner: Address; data: Uint8Array }>();
  accounts.set(e.multisigs.admin.address, { owner: SQUADS_V4_PROGRAM, data: msBytes(e.multisigs.admin) });
  accounts.set(e.multisigs.upgrade.address, { owner: SQUADS_V4_PROGRAM, data: msBytes(e.multisigs.upgrade) });
  accounts.set(e.program.id, { owner: BPF_LOADER_UPGRADEABLE_ID, data: new Uint8Array(36) });
  accounts.set(await programDataAddress(e.program.id), { owner: BPF_LOADER_UPGRADEABLE_ID, data: programDataBytes(e.program.upgradeAuthority) });
  accounts.set(e.protocol.address, { owner: e.program.id, data: protocolBytes(e) });
  accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e) });
  accounts.set(await productPda(1, 1, { programAddress: e.program.id }), { owner: e.program.id, data: productBytes() });
  accounts.set(await stateAddress(e), { owner: e.program.id, data: stateBytes() });
  const at = await findReserveAddresses(e.reserveConfig.reserveIndex, { programAddress: e.program.id });
  for (const a of [at.reserve, at.pendingDeposits, at.claims, at.unsolicited]) accounts.set(a, { owner: TOKEN, data: tokenBytes(0n) });
  return { accounts, existing: new Set(), nonces: {}, sigs: [], txs: {} };
}

const TOKEN = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA' as Address;
/** A classic SPL token account holding `amount` (amount at [64..72)). */
function tokenBytes(amount: bigint) {
  const d = new Uint8Array(165);
  new DataView(d.buffer).setBigUint64(64, amount, true);
  return d;
}

const noIntents = () => false;

/** A walk of the reserve state: the 7 d of the beneficiary rule unless `windowSecs` says the 7 h of the short checks. */
const scanned = (f: Fake, e: ExpectedState, o?: { pageSize: number; maxPages: number }, windowSecs = 7 * 86_400) =>
  scanReserveState(source(f), e, NOW, windowSecs, o);

const stateAddress = async (e: ExpectedState) => (await findReserveAddresses(e.reserveConfig.reserveIndex, { programAddress: e.program.id })).state;

/** A zeroed `VaultState` with `o` over it. */
function stateBytes(o: Partial<VaultState> = {}) {
  return new Uint8Array(getVaultStateEncoder().encode({ ...zero(getVaultStateSize(), VAULT_STATE_DISCRIMINATOR, (b) => getVaultStateDecoder().decode(b)), ...o }));
}

const book = (i: number, remainingCoverSum: bigint, exposureLimit: bigint) => ({
  address: B,
  data: { ...zero(getAgencyBookSize(), AGENCY_BOOK_DISCRIMINATOR, (b) => getAgencyBookDecoder().decode(b)), agencyKey: new Uint8Array(16).fill(i), remainingCoverSum, exposureLimit },
});

describe('expected state', () => {
  test('the committed devnet file names its layout-pass placeholders; filled, it parses', () => {
    expect(() => parseExpectedState(RAW)).toThrow('unfilled placeholders');
    expect(() => parseExpectedState(RAW)).toThrow('protocol.address');
    const e = parseExpectedState(FILLED);
    expect(e.cluster).toBe('devnet');
    expect(e.reserveConfig.caps.maxTvl).toBe(1_000_000_000_000n);
    expect(e.protocol.feeTakeBps).toBe(2_000);
  });

  test('refuses mainnet, bad addresses and bad hashes', () => {
    expect(() => parseExpectedState({ ...FILLED, cluster: 'mainnet' })).toThrow('mainnet is refused');
    const bad = structuredClone(FILLED);
    bad.protocol.admin = 'not-an-address';
    expect(() => parseExpectedState(bad)).toThrow('protocol.admin');
    const h = structuredClone(FILLED);
    h.program.executableHash = 'abc';
    expect(() => parseExpectedState(h)).toThrow('executableHash');
    const j = structuredClone(FILLED);
    j.reserveConfig.jurisdiction = 'br';
    expect(() => parseExpectedState(j)).toThrow('jurisdiction');
  });

  test('the admin and upgrade authority are the multisig vaults, both multisigs autonomous (audit #5 S-R4-2)', () => {
    const a = structuredClone(FILLED);
    a.protocol.admin = A;
    expect(() => parseExpectedState(a)).toThrow('protocol.admin');
    const u = structuredClone(FILLED);
    u.program.upgradeAuthority = A;
    expect(() => parseExpectedState(u)).toThrow('program.upgradeAuthority');
    const c = structuredClone(FILLED);
    c.multisigs.upgrade.configAuthority = A;
    expect(() => parseExpectedState(c)).toThrow('multisigs.upgrade.configAuthority');
    const h = structuredClone(FILLED);
    h.reserveConfig.investorAllowlistRoot = 'ab';
    expect(() => parseExpectedState(h)).toThrow('investorAllowlistRoot');
  });

  test('intent path convention', () => {
    expect(intentPath('devnet', 'HrYif2YLwKJc5aMMp6qQjd9WhdkD9JBjajjGyr4a92xR' as Address, 12n)).toBe('governance/intents/devnet/HrYif2YL/12.json');
  });
});

describe('runChecks', () => {
  test('a matching chain has no findings and exits 0', async () => {
    const e = expected();
    const r = await runChecks(source(await matching(e)), e, { nowSecs: NOW, intentExists: noIntents });
    expect(r.errors).toEqual([]);
    expect(r.findings).toEqual([]);
    expect(exitCode(r)).toBe(0);
    expect(formatReport(r, { cluster: 'devnet', rpcHost: 'h', expectedPath: 'p', at: new Date(0) }, (s) => s)).toContain('Result: OK');
  });

  test('an RPC failure exits 2 and is reported, with the URL redacted', async () => {
    const e = expected();
    const f = await matching(e);
    f.failOn = 'account';
    const r = await runChecks(source(f), e, { nowSecs: NOW, intentExists: noIntents });
    expect(exitCode(r)).toBe(2);
    expect(r.errors.map((x) => x.check)).toContain('program');
    const report = formatReport(
      { ...r, errors: [{ check: 'setup', message: 'GET https://rpc.example/TOKEN123 failed' }] },
      { cluster: 'devnet', rpcHost: 'rpc.example', expectedPath: 'p', at: new Date(0) },
      (s) => s.split('https://rpc.example/TOKEN123').join('rpc.example'),
    );
    expect(report).toContain('COULD NOT COMPLETE');
    expect(report).not.toContain('TOKEN123');
  });

  test('a transaction the RPC listed but does not serve fails the event scans (exit 2)', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = [{ signature: 'gone', blockTime: NOW - 60, err: null }];
    const src = source(f);
    src.mutavEvents = async (s) => {
      throw new Error(`transaction ${s} not found`);
    };
    const r = await runChecks(src, e, { nowSecs: NOW, intentExists: noIntents });
    expect(exitCode(r)).toBe(2);
    expect(r.errors.map((x) => x.check)).toEqual(expect.arrayContaining(['reserve state scan', 'unsolicited moves', 'immediate loosenings', 'beneficiary changes']));
  });

  test('two walks of the reserve state serve the three event checks: 7 h for the short ones, then 7 d', async () => {
    const e = expected();
    const f = await matching(e);
    const state = await stateAddress(e);
    // One a day: older than the 7 h window of the moves and loosenings, inside the 7 d of the beneficiary rule.
    f.sigs = Array.from({ length: 4 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - 86_400 * (i + 1), err: null }));
    f.events = Object.fromEntries(f.sigs.map((x, i) => [x.signature, [{ name: 'RefsAmended', event: { agencyKey: new Uint8Array(16).fill(7), agencySeq: i, reason: 3 } }]]));
    const src = source(f);
    const { signatures, mutavEvents } = src;
    const walks: string[] = [];
    const reads: string[] = [];
    src.signatures = async (a, o) => {
      walks.push(a);
      return a === state ? signatures(a, o) : [];
    };
    src.mutavEvents = async (s, p) => {
      reads.push(s);
      return mutavEvents(s, p);
    };
    const r = await runChecks(src, e, { nowSecs: NOW, intentExists: noIntents });
    expect(r.errors).toEqual([]);
    // One page each: the 7 h walk reads no transaction here, the 7 d walk reads each once.
    expect(walks.filter((a) => a === state)).toHaveLength(2);
    expect(reads.sort()).toEqual(['s0', 's1', 's2', 's3']);
    expect(r.ran).toEqual(expect.arrayContaining(['reserve state scan', 'unsolicited moves', 'immediate loosenings', 'beneficiary changes']));
    expect(r.findings.map((x) => [x.check, x.severity])).toEqual([['beneficiary changes', 'CRITICAL']]);
  });

  test('an unserved transaction older than 7 h fails only the 7 d checks: the short ones still report', async () => {
    const e = expected();
    const f = await matching(e);
    // An allowlist root set and a classify an hour ago; the node has dropped a transaction of 6 days ago.
    f.sigs = [
      { signature: 'recent', blockTime: NOW - 3_600, err: null },
      { signature: 'gone', blockTime: NOW - 6 * 86_400, err: null },
    ];
    f.events = { recent: [{ name: 'AllowlistRootUpdated', event: { root: new Uint8Array(32).fill(0xab) } }, { name: 'UnsolicitedClassified', event: { amount: 7_000_000n } }] };
    f.txs = { recent: { accountKeys: [], pre: [], post: [] } };
    const src = source(f);
    const { mutavEvents } = src;
    src.mutavEvents = async (s, p) => {
      if (s === 'gone') throw new Error(`transaction ${s} not found`);
      return mutavEvents(s, p);
    };
    const r = await runChecks(src, e, { nowSecs: NOW, intentExists: noIntents });
    expect(exitCode(r)).toBe(2);
    expect(r.errors).toEqual([
      { check: 'reserve state scan', message: 'transaction gone not found' },
      { check: 'beneficiary changes', message: 'transaction gone not found' },
    ]);
    expect(r.ran).toEqual(expect.arrayContaining(['unsolicited moves', 'immediate loosenings']));
    expect(r.findings.map((x) => [x.check, x.severity])).toEqual([
      ['unsolicited moves', 'HIGH'],
      ['immediate loosenings', 'HIGH'],
    ]);
    expect(r.findings[1]!.message).toContain('set_allowlist_root');
  });

  test('findings without errors exit 1', async () => {
    const e = expected();
    const f = await matching(e);
    f.nonces[e.multisigs.admin.members[0]!.key] = [C];
    const r = await runChecks(source(f), e, { nowSecs: NOW, intentExists: noIntents });
    expect(exitCode(r)).toBe(1);
  });
});

describe('checkMultisig', () => {
  const run = async (o: Parameters<typeof multisigBytes>[0], owner: Address = SQUADS_V4_PROGRAM) => {
    const e = expected();
    const m = e.multisigs.admin;
    const f = await matching(e);
    f.accounts.set(m.address, { owner, data: msBytes(m, o) });
    return (await checkMultisig(source(f), 'admin', m)).findings;
  };

  test('each kind of drift is CRITICAL', async () => {
    const m = expected().multisigs.admin;
    const keys = m.members.map((x) => x.key);
    expect((await run({ threshold: 1 }))[0]).toMatchObject({ severity: 'CRITICAL', message: expect.stringContaining('threshold is 1') });
    expect((await run({ timeLock: 0 }))[0]?.message).toContain('time_lock is 0s');
    expect((await run({ configAuthority: A }))[0]?.message).toContain(`config_authority is ${A}`);
    const perms = await run({ members: [[keys[0]!, 7], [keys[1]!, 1]] });
    expect(perms[0]?.message).toContain('has permissions 1, expected 7');
    const added = await run({ members: [[keys[0]!, 7], [keys[1]!, 7], [A, 7]] });
    expect(added[0]?.message).toContain(`unexpected member ${A}`);
    const removed = await run({ members: [[keys[0]!, 7]] });
    expect(removed[0]?.message).toContain(`member ${keys[1]} is missing`);
    expect((await run({}, A))[0]?.message).toContain('not the Squads v4 program');
    for (const f of [...perms, ...added, ...removed]) expect(f.severity).toBe('CRITICAL');
  });

  test('a vault that does not derive from the multisig is CRITICAL', async () => {
    const e = expected();
    e.multisigs.admin.vault = A;
    const out = (await checkMultisig(source(await matching(e)), 'admin', e.multisigs.admin)).findings;
    expect(out[0]?.message).toContain('derives to');
  });
});

describe('checkProposals', () => {
  test('no new index, no finding', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    expect(await checkProposals(source(await matching(e)), 'devnet', 'admin', m, m.lastKnownTransactionIndex, noIntents)).toEqual([]);
  });

  test('a new index without an intent file is HIGH and names verify-proposal', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    const f = await matching(e);
    const next = m.lastKnownTransactionIndex + 1n;
    f.existing.add(await squadsTransactionAddress(m.address, next));
    f.existing.add(await squadsProposalAddress(m.address, next));
    const out = await checkProposals(source(f), 'devnet', 'admin', m, next, noIntents);
    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({ severity: 'HIGH' });
    expect(out[0]!.message).toContain('unexpected proposal');
    expect(out[0]!.message).toContain(intentPath('devnet', m.address, next));
    expect(out[0]!.message).toContain('bun run verify-proposal');
    expect(out[0]!.message).toContain('transaction account present, proposal account present');
  });

  test('an Approved proposal below the mark is HIGH; Executed, Cancelled and Rejected are not (#147)', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    const f = await matching(e);
    const put = async (i: bigint, status: 'Approved' | 'Executed' | 'Cancelled' | 'Rejected' | 'Active') =>
      f.accounts.set(await squadsProposalAddress(m.address, i), { owner: SQUADS_V4_PROGRAM, data: proposalBytes({ multisig: m.address, index: i, status, approved: [A] }) });
    await put(1n, 'Executed');
    await put(2n, 'Cancelled');
    await put(3n, 'Rejected');
    await put(4n, 'Approved');
    const out = await checkProposals(source(f), 'devnet', 'admin', m, m.lastKnownTransactionIndex, noIntents);
    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({ severity: 'HIGH' });
    expect(out[0]!.message).toContain('admin multisig transaction 4 is Approved');
    await put(4n, 'Executed');
    expect(await checkProposals(source(f), 'devnet', 'admin', m, m.lastKnownTransactionIndex, noIntents)).toEqual([]);
    await put(m.lastKnownTransactionIndex, 'Active');
    expect((await checkProposals(source(f), 'devnet', 'admin', m, m.lastKnownTransactionIndex, noIntents))[0]!.message).toContain('is Active');
  });

  test('a new index reports its proposal status', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    const f = await matching(e);
    const next = m.lastKnownTransactionIndex + 1n;
    const p = await squadsProposalAddress(m.address, next);
    f.existing.add(p);
    f.accounts.set(p, { owner: SQUADS_V4_PROGRAM, data: proposalBytes({ multisig: m.address, index: next, status: 'Approved' }) });
    const out = await checkProposals(source(f), 'devnet', 'admin', m, next, noIntents);
    expect(out).toHaveLength(1);
    expect(out[0]!.message).toContain('proposal account present, Approved');
  });

  test('a new index with its intent committed is still HIGH, as a new proposal', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    const next = m.lastKnownTransactionIndex + 1n;
    const want = intentPath('devnet', m.address, next);
    const out = await checkProposals(source(await matching(e)), 'devnet', 'admin', m, next, (p) => p === want);
    expect(out[0]!.severity).toBe('HIGH');
    expect(out[0]!.message).toContain('new proposal');
    expect(out[0]!.message).toContain('is committed');
  });

  test('a chain index below the acknowledged one is HIGH; long runs are bounded', async () => {
    const e = expected();
    const m = e.multisigs.admin;
    const src = source(await matching(e));
    expect((await checkProposals(src, 'devnet', 'admin', m, m.lastKnownTransactionIndex - 1n, noIntents))[0]!.message).toContain('below lastKnownTransactionIndex');
    const many = await checkProposals(src, 'devnet', 'admin', m, m.lastKnownTransactionIndex + 50n, noIntents);
    expect(many).toHaveLength(21);
    expect(many.at(-1)!.message).toContain('30 more new indexes');
  });

  test('runChecks reads the index from the multisig account', async () => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.multisigs.upgrade.address, { owner: SQUADS_V4_PROGRAM, data: msBytes(e.multisigs.upgrade, {}, e.multisigs.upgrade.lastKnownTransactionIndex + 2n) });
    const r = await runChecks(source(f), e, { nowSecs: NOW, intentExists: noIntents });
    expect(r.findings.filter((x) => x.check === 'proposals upgrade')).toHaveLength(2);
  });
});

describe('checkProgram', () => {
  test('a changed upgrade authority or executable hash is CRITICAL', async () => {
    const e = expected();
    const f = await matching(e);
    const pd = await programDataAddress(e.program.id);
    f.accounts.set(pd, { owner: BPF_LOADER_UPGRADEABLE_ID, data: programDataBytes(A) });
    expect((await checkProgram(source(f), e.program, e.cluster))[0]).toMatchObject({ severity: 'CRITICAL', message: expect.stringContaining(`upgrade authority is ${A}`) });
    f.accounts.set(pd, { owner: BPF_LOADER_UPGRADEABLE_ID, data: programDataBytes(null) });
    expect((await checkProgram(source(f), e.program, e.cluster))[0]!.message).toContain('none (immutable)');
    f.accounts.set(pd, { owner: BPF_LOADER_UPGRADEABLE_ID, data: programDataBytes(e.program.upgradeAuthority, new Uint8Array([9, 9, 9])) });
    expect((await checkProgram(source(f), e.program, e.cluster))[0]!.message).toContain('an upgrade happened');
  });

  test('trailing zeros do not change the hash; a missing program is CRITICAL', async () => {
    const e = expected();
    const f = await matching(e);
    expect(await checkProgram(source(f), e.program, e.cluster)).toEqual([]);
    f.accounts.delete(e.program.id);
    expect((await checkProgram(source(f), e.program, e.cluster))[0]!.message).toContain('not found');
  });

  test('a deployed short-delays build is CRITICAL off localnet and devnet, even at the expected hash (#188)', async () => {
    const e = expected();
    const f = await matching(e);
    const marked = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, ...new TextEncoder().encode(SHORT_DELAYS_MARKER)]);
    f.accounts.set(await programDataAddress(e.program.id), { owner: BPF_LOADER_UPGRADEABLE_ID, data: programDataBytes(e.program.upgradeAuthority, marked) });
    const program = { ...e.program, executableHash: executableHash(marked) };
    expect(await checkProgram(source(f), program, 'devnet')).toEqual([]);
    expect(await checkProgram(source(f), program, 'localnet')).toEqual([]);
    expect(await checkProgram(source(f), program, 'mainnet')).toEqual([
      { severity: 'CRITICAL', check: 'program', message: expect.stringContaining(`ProgramData holds the build-flavour marker ${SHORT_DELAYS_MARKER}`) },
    ]);
  });
});

describe('checkProtocol', () => {
  const run = async (o: Partial<ProtocolConfig>, now = NOW) => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.protocol.address, { owner: e.program.id, data: protocolBytes(e, o) });
    return checkProtocol(source(f), e, now);
  };

  test('roles, guardians, the rent collector and pending handovers or destinations are CRITICAL', async () => {
    for (const o of [
      { admin: A },
      { pauser: A },
      { rentCollector: B },
      { guardians: [A, DEFAULT_PUBKEY, DEFAULT_PUBKEY] },
      { pendingPauser: A, pendingPauserExpiresAt: BigInt(NOW + 10) },
      { pendingAdmin: A, pendingAdminReadyAt: BigInt(NOW + 5), pendingAdminExpiresAt: BigInt(NOW + 10) },
      { pendingRentCollector: B, pendingRentCollectorAt: BigInt(NOW + 5), pendingRentCollectorExpiresAt: BigInt(NOW + 10) },
    ] as Partial<ProtocolConfig>[]) {
      const out = await run(o);
      expect(out).toHaveLength(1);
      expect(out[0]!.severity).toBe('CRITICAL');
    }
  });

  test('off localnet, no guardian set is CRITICAL even when expected (audit #5 NEW-P2-1)', async () => {
    for (const cluster of ['devnet', 'localnet'] as const) {
      const e = { ...expected(), cluster };
      e.protocol = { ...e.protocol, guardians: [] };
      const f = await matching(e);
      f.accounts.set(e.protocol.address, { owner: e.program.id, data: protocolBytes(e) });
      const out = await checkProtocol(source(f), e, NOW);
      if (cluster === 'localnet') expect(out).toEqual([]);
      else expect(out.map((x) => [x.severity, x.message])).toEqual([['CRITICAL', `protocol ${e.protocol.address}: 1 vetoer besides the admin (pauser and guardians): devnet needs at least 2, so a removal always leaves an independent vetoer; appoint a guardian (set_guardians)`]]);
    }
  });

  test('a pending admin names ready_at and the expiry; READY NOW once open; HIGH once expired', async () => {
    const o = { pendingAdmin: A, pendingAdminReadyAt: BigInt(NOW + 5), pendingAdminExpiresAt: BigInt(NOW + 10) };
    const m = (await run(o))[0]!.message;
    expect(m).toContain(`ready_at ${new Date((NOW + 5) * 1000).toISOString()}`);
    expect(m).toContain('cancel_pending(ROLE_ADMIN)');
    expect((await run(o, NOW + 6))[0]!.message).toContain('READY NOW');
    expect((await run(o, NOW + 11))[0]!.severity).toBe('HIGH');
  });

  test('a pending admin is checked as the vault of a time-locked Squads multisig (ADR 0040, A2-NEW-R1-3)', async () => {
    const NEXT = C;
    const pendingAdmin = await squadsVaultAddress(NEXT, 0);
    const message = async (o: { key?: Address; multisig?: Address; timeLock?: number }) => {
      const e = expected();
      const floor = e.multisigs.admin.timeLockSecs;
      if (o.multisig) e.protocol.pendingAdminMultisig = o.multisig;
      const f = await matching(e);
      f.accounts.set(NEXT, { owner: SQUADS_V4_PROGRAM, data: multisigBytes({ timeLock: o.timeLock ?? floor }) });
      f.accounts.set(e.protocol.address, { owner: e.program.id, data: protocolBytes(e, { pendingAdmin: o.key ?? pendingAdmin, pendingAdminReadyAt: BigInt(NOW + 5), pendingAdminExpiresAt: BigInt(NOW + 10) }) });
      const out = await checkProtocol(source(f), e, NOW);
      expect(out).toHaveLength(1);
      expect(out[0]!.severity).toBe('CRITICAL');
      return out[0]!.message;
    };
    const bad = 'NOT shown to be the vault of a time-locked Squads multisig';
    const ok = await message({ multisig: NEXT });
    expect(ok).toContain(`vault 0 of the Squads multisig ${NEXT}`);
    expect(ok).not.toContain(bad);
    expect(await message({})).toContain(`${bad}: set protocol.pendingAdminMultisig`);
    expect(await message({ multisig: NEXT, timeLock: 1 })).toContain(`${bad}: time_lock 1s is below the floor`);
    expect(await message({ multisig: NEXT, key: A })).toContain(`${bad}: vault 0 of multisig ${NEXT} is ${pendingAdmin}`);
    expect(await message({ multisig: B })).toContain(bad);
  });

  test('the pause flag, fee take, floor and ceiling are HIGH', async () => {
    for (const o of [{ paused: 1 }, { feeTakeBps: 0 }, { minCoverageRatioBps: 2_000 }, { maxCoverAdjustBpsCeiling: 1 }, { reserveCount: 2 }, { productCount: 2 }]) {
      const out = await run(o);
      expect(out).toHaveLength(1);
      expect(out[0]!.severity).toBe('HIGH');
    }
  });

  test('an address that is not the PDA, or an account of another program, is CRITICAL', async () => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.protocol.address, { owner: A, data: protocolBytes(e) });
    expect((await checkProtocol(source(f), e, NOW))[0]!.message).toContain('not the program');
    const moved = { ...e, protocol: { ...e.protocol, address: A } };
    expect((await checkProtocol(source(f), moved, NOW))[0]!.message).toContain('not the ProtocolConfig PDA');
  });
});

describe('checkReserveConfig', () => {
  const run = async (o: ReserveOverrides, now = NOW) => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e, o) });
    return checkReserveConfig(source(f), e, now);
  };

  test('operator, mint, money accounts, index, jurisdiction and pending ones are CRITICAL', async () => {
    for (const o of [
      { operator: A },
      { reserveMint: A },
      { paymentsAccount: A },
      { treasuryAccount: A },
      { jurisdiction: new TextEncoder().encode('PT') },
      { pendingOperator: A, pendingOperatorExpiresAt: BigInt(NOW + 10) },
      { pendingPaymentsAccount: A, pendingPaymentsAt: BigInt(NOW + 5), pendingPaymentsExpiresAt: BigInt(NOW + 10) },
      { pendingTreasuryAccount: A, pendingTreasuryAt: BigInt(NOW + 5), pendingTreasuryExpiresAt: BigInt(NOW + 10) },
      { reserveAdmin: A },
      { shareMint: A },
      { reserveTokenProgram: A },
      { mutavCapitalWallet: A },
      { kycAttester: A },
      { attestationProgram: A },
    ] as ReserveOverrides[]) {
      const out = await run(o);
      expect(out).toHaveLength(1);
      expect(out[0]!.severity).toBe('CRITICAL');
    }
    expect((await run({ pendingPaymentsAccount: A, pendingPaymentsAt: BigInt(NOW + 5), pendingPaymentsExpiresAt: BigInt(NOW + 10) }))[0]!.message).toContain(
      'cancel_pending_destination',
    );
  });

  test("max_held_bps above the external slot's cap_bps is HIGH (ADR 0045)", async () => {
    const above = async (maxHeldBps: number, capBps: number | null, adapterCount = 1) => {
      const e = expected();
      const f = await matching(e);
      f.accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e, { maxHeldBps, adapterCount }) });
      if (capBps !== null) {
        const blank = getExternalSlotDecoder().decode(new Uint8Array(512));
        f.accounts.set(await externalSlotPda(e.reserveConfig.address, { programAddress: e.program.id }), { owner: e.program.id, data: new Uint8Array(getExternalSlotEncoder().encode({ ...blank, capBps })) });
      }
      return (await checkReserveConfig(source(f), e, NOW)).filter((x) => x.message.includes('cap_bps')).map((x) => [x.severity, x.message.split(': ')[1]]);
    };
    expect(await above(3_000, 2_000)).toEqual([['HIGH', "max_held_bps 3000 is above the external slot's cap_bps 2000"]]);
    expect(await above(2_000, 2_000)).toEqual([]);
    expect(await above(0, 0)).toEqual([]);
    expect(await above(3_000, null)).toHaveLength(1);
    // No slot, no rule (the value itself is a finding of its own).
    expect(await above(3_000, null, 0)).toEqual([]);
  });

  test('caps, coverage ratio, eligibility, reclaim, grace, disabled ops and the sandbox are HIGH', async () => {
    for (const o of [
      { caps: { maxClaimPerCall: 1n } },
      { caps: { maxNavMoveBps: 1 } },
      { coverageRatioBps: 1000 },
      { productMask: 3n },
      { riskBandMax: 9 },
      { closeDelaySecs: 1n },
      { settleGraceSecs: 1n },
      { disabledOps: 1 },
      { statusFlags: 1 },
      { featureFlags: 1n },
      { investorAllowlistRoot: new Uint8Array(32) },
      { requiredAttestationType: new Uint8Array(32).fill(1) },
      { attesterEpoch: 1 },
    ] as ReserveOverrides[]) {
      const out = await run(o);
      expect(out).toHaveLength(1);
      expect(out[0]!.severity).toBe('HIGH');
    }
    expect((await run({ caps: { maxClaimPerCall: 1n } }))[0]!.message).toContain('caps.maxClaimPerCall is 1, expected 15000000000');
  });

  test('dating (field 114) or posting (field 113) the cover adjustment cap is HIGH', async () => {
    expect((await run({ maxCoverAdjustUntil: 1_900_000_000n }))[0]!.message).toContain('max_cover_adjust_until is 1900000000, expected 0');
    expect((await run({ caps: { maxCoverAdjustBps: 450 } }))[0]!.message).toContain('caps.maxCoverAdjustBps is 450, expected 0');
  });
});

describe('checkProduct', () => {
  const run = async (o: Partial<Product>) => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(await productPda(1, 1, { programAddress: e.program.id }), { owner: e.program.id, data: productBytes(o) });
    return checkProduct(source(f), e);
  };
  test('the status alone (and activated_at) do not change the rules hash; a status change is HIGH', async () => {
    expect(await run({ activatedAt: 123n })).toEqual([]);
    const out = await run({ status: 2 });
    expect(out.map((x) => x.severity)).toEqual(['HIGH']);
  });
  test('other rules are CRITICAL and print the live hash', async () => {
    const out = await run({ claimsTailSecs: 1n });
    expect(out[0]!.severity).toBe('CRITICAL');
    expect(out[0]!.message).toContain(productRulesHash(productBytes({ claimsTailSecs: 1n })));
  });
});

/** A guarantee at `address` with legs 10,000 / 5,000, product 1 v1. */
function guaranteeBytes(seq: number) {
  const g = zero(getGuaranteeSize(), GUARANTEE_DISCRIMINATOR, (b) => getGuaranteeDecoder().decode(b));
  const legs = g.legs.map((l, i) => ({ ...l, cover: [10_000n, 5_000n][i] ?? 0n }));
  return new Uint8Array(getGuaranteeEncoder().encode({ ...g, productId: 1, productVersion: 1, agencySeq: seq, legs } as Guarantee));
}

const G = [A, B, C, 'Sysvar1nstructions1111111111111111111111111' as Address, 'SysvarC1ock11111111111111111111111111111111' as Address];

/** A pending adjustment of guarantee `n` to covers `d` / `x`, proposed at `at`. */
function adjustment(n: number, d: bigint, x: bigint, at: number): { address: Address; data: PendingAdjustment } {
  return {
    address: `PendingAdj${n}` as Address,
    data: { guarantee: G[n]!, covers: [d, x, 0n, 0n], pendingAt: at } as unknown as PendingAdjustment,
  };
}

describe('checkPendingAdjustments', () => {
  const run = async (adj: { address: Address; data: PendingAdjustment }[], cap = 1_000, now = NOW) => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e, { caps: { maxCoverAdjustBps: cap } }) });
    G.forEach((g, i) => f.accounts.set(g, { owner: e.program.id, data: guaranteeBytes(i) }));
    f.adjustments = adj;
    return checkPendingAdjustments(source(f), e, now);
  };
  const at = NOW - 3600;

  test('none pending: no finding, and no guarantee is read', async () => {
    expect(await run([])).toEqual([]);
  });

  test('each pending adjustment is HIGH with its guarantee, step and the product delay', async () => {
    const out = await run([adjustment(1, 10_500n, 5_000n, at)]);
    expect(out).toHaveLength(1);
    expect(out[0]!.severity).toBe('HIGH');
    expect(out[0]!.message).toContain(`guarantee ${B} (agency_seq 1)`);
    expect(out[0]!.message).toContain('leg 1 10000 → 10500, leg 2 5000 → 5000, step 500 bps;');
    expect(out[0]!.message).toContain(`ready_at ${new Date((at + 48 * 3600) * 1000).toISOString()}`);
    expect(out[0]!.message).toContain('cancel-cover-adjustment');
    expect(out[0]!.message).not.toContain('READY NOW');
    expect((await run([adjustment(1, 10_500n, 5_000n, at - 200_000)]))[0]!.message).toContain('READY NOW');
  });

  test('the alert prints the agency key recovered from the books (audit #5 S-R4-1)', async () => {
    const e = expected();
    const f = await matching(e);
    const o = { programAddress: e.program.id };
    const key = new Uint8Array(16).fill(7);
    const at = await guaranteePda(e.reserveConfig.address, key, 1, o);
    f.accounts.set(at, { owner: e.program.id, data: guaranteeBytes(1) });
    f.adjustments = [{ address: 'PendingAdjX' as Address, data: { guarantee: at, covers: [10_500n, 5_000n, 0n, 0n], pendingAt: NOW - 60 } as unknown as PendingAdjustment }];
    const other = { address: 'BookO' as Address, data: { agencyKey: new Uint8Array(16).fill(8), nextAgencySeq: 5 } as unknown as AgencyBook };
    const mine = { address: 'BookM' as Address, data: { agencyKey: key, nextAgencySeq: 2 } as unknown as AgencyBook };
    f.books = [other, mine];
    expect((await checkPendingAdjustments(source(f), e, NOW))[0]!.message).toContain(`--guarantee ${at} --agency-key ${'07'.repeat(16)}`);
    expect(await recoverAgencyKey(e.reserveConfig.address, at, 1, [other], o)).toBeNull();
    // A book whose seq has not reached the guarantee's is skipped.
    expect(await recoverAgencyKey(e.reserveConfig.address, at, 1, [{ data: { agencyKey: key, nextAgencySeq: 1 } }], o)).toBeNull();
    f.books = [other];
    expect((await checkPendingAdjustments(source(f), e, NOW))[0]!.message).toContain('no agency book derives this guarantee');
  });

  test('a pending adjustment of a missing guarantee is HIGH', async () => {
    const e = expected();
    const f = await matching(e);
    f.adjustments = [adjustment(0, 10_500n, 5_000n, at)];
    const out = await checkPendingAdjustments(source(f), e, NOW);
    expect(out[0]!.message).toContain('not a live MUTAV account');
  });

  test('more than 3 in 24 h is CRITICAL; old ones do not count (a rate)', async () => {
    const four = [1, 2, 3, 4].map((n) => adjustment(n, 10_100n, 5_000n, at));
    const out = await run(four);
    expect(out.filter((x) => x.severity === 'HIGH')).toHaveLength(4);
    expect(out.filter((x) => x.severity === 'CRITICAL').map((x) => x.message)).toEqual([expect.stringContaining('4 cover adjustments proposed in the last 24.0 h, above 3')]);
    expect(await run([1, 2, 3].map((n) => adjustment(n, 10_100n, 5_000n, at)))).toHaveLength(3);
    const old = [1, 2, 3, 4].map((n) => adjustment(n, 10_100n, 5_000n, NOW - 90_000));
    expect((await run(old)).some((x) => x.severity === 'CRITICAL')).toBe(false);
  });

  test('more than 3 at the full effective cap within the window is CRITICAL; old ones do not count', async () => {
    const recent = [0, 1, 2, 3].map((n) => adjustment(n + 1, 11_000n, 5_500n, at));
    const out = await run(recent);
    expect(out[0]!.message).toContain('step 1000 bps (the full cap, 1000 bps)');
    const crit = out.filter((x) => x.severity === 'CRITICAL').map((x) => x.message);
    expect(crit.some((m) => m.includes('4 cover adjustments at the full cap (1000 bps) proposed in the last 24.0 h'))).toBe(true);
    const old = [1, 2, 3, 4].map((n) => adjustment(n, 11_000n, 5_500n, NOW - 90_000));
    expect((await run(old)).some((x) => x.severity === 'CRITICAL')).toBe(false);
  });

  test('the cap is the lower of the reserve cap and the protocol ceiling', async () => {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e, { caps: { maxCoverAdjustBps: 2_000 } }) });
    f.accounts.set(e.protocol.address, { owner: e.program.id, data: protocolBytes(e, { maxCoverAdjustBpsCeiling: 1_000 }) });
    G.forEach((g, i) => f.accounts.set(g, { owner: e.program.id, data: guaranteeBytes(i) }));
    f.adjustments = [adjustment(1, 11_000n, 5_000n, at)];
    expect((await checkPendingAdjustments(source(f), e, NOW))[0]!.message).toContain('(the full cap, 1000 bps)');
  });

  test('a missing reserve config is a run error', async () => {
    const e = expected();
    const f = await matching(e);
    f.accounts.delete(e.reserveConfig.address);
    await expect(checkPendingAdjustments(source(f), e, NOW)).rejects.toThrow('not found');
  });

  test('pendingAdjustments defaults to 3 in 24 h and is parsed strictly', () => {
    const r = structuredClone(FILLED);
    delete r.pendingAdjustments;
    expect(parseExpectedState(r).pendingAdjustments).toEqual({ alertCount: 3, windowSecs: 86_400 });
    r.pendingAdjustments = { alertCount: -1, windowSecs: 1 };
    expect(() => parseExpectedState(r)).toThrow('pendingAdjustments.alertCount');
  });
});

describe('checkNonces', () => {
  test('a nonce account with a member as authority is HIGH; none, no finding', async () => {
    const e = expected();
    const f = await matching(e);
    const members = e.multisigs.upgrade.members.map((x) => x.key);
    expect(await checkNonces(source(f), members)).toEqual([]);
    f.nonces[members[1]!] = [B];
    const out = await checkNonces(source(f), [...members, members[1]!]);
    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({ severity: 'HIGH', message: expect.stringContaining(`durable nonce account ${B}`) });
  });
});

describe('checkOutflows', () => {
  const e = expected();
  const acct = e.reserve.tokenAccount;
  const tx = (pre: bigint, post: bigint, extraKeys = 0): TxBalances => ({
    accountKeys: [...Array.from({ length: extraKeys }, (_, i) => `K${i}`), acct],
    pre: [{ accountIndex: extraKeys, amount: String(pre) }],
    post: [{ accountIndex: extraKeys, amount: String(post) }],
  });
  const chain = (rows: [string, number, TxBalances, unknown?][]): Fake => ({
    accounts: new Map(),
    existing: new Set(),
    nonces: {},
    sigs: rows.map(([signature, blockTime, , err]) => ({ signature, blockTime, err: err ?? null })),
    txs: Object.fromEntries(rows.map(([s, , t]) => [s, t])),
  });

  test('balanceDelta reads pre/post token balances, lookup-table keys included', () => {
    expect(balanceDelta(tx(10n, 4n, 3), acct)).toBe(-6n);
    expect(balanceDelta(tx(10n, 14n), acct)).toBe(4n);
    expect(balanceDelta({ accountKeys: ['x'], pre: [], post: [] }, acct)).toBe(0n);
  });

  test('under the threshold: no finding; over: HIGH; old and failed transactions are ignored', async () => {
    const t = e.reserve.outflowAlertThreshold;
    const under = await checkOutflows(source(chain([['s1', NOW - 60, tx(t, 1n)]])), e.reserve, NOW);
    expect(under.findings).toEqual([]);
    expect(under.total).toBe(t - 1n);
    const over = await checkOutflows(
      source(
        chain([
          ['s1', NOW - 60, tx(t, 0n)],
          ['s2', NOW - 120, tx(5n, 4n)],
          ['s3', NOW - 130, tx(100n, 0n), { InstructionError: [0, 'Custom'] }],
          ['old', NOW - e.reserve.outflowWindowSecs - 1, tx(10n * t, 0n)],
        ]),
      ),
      e.reserve,
      NOW,
    );
    expect(over.total).toBe(t + 1n);
    expect(over.scanned).toBe(3);
    expect(over.findings).toHaveLength(1);
    expect(over.findings[0]).toMatchObject({ severity: 'HIGH', message: expect.stringContaining('above the alert threshold') });
  });

  test('inflows do not count; the page bound is HIGH', async () => {
    const rows: [string, number, TxBalances][] = Array.from({ length: 12 }, (_, i) => [`s${i}`, NOW - i, tx(0n, 5n)]);
    const out = await checkOutflows(source(chain(rows)), e.reserve, NOW, { pageSize: 5, maxPages: 2 });
    expect(out.total).toBe(0n);
    expect(out.findings[0]!.message).toContain('page bound');
    const fits = await checkOutflows(source(chain(rows)), e.reserve, NOW, { pageSize: 5, maxPages: 3 });
    expect(fits.findings).toEqual([]);
    expect(fits.scanned).toBe(12);
  });

  test('a missing transaction is a run error', async () => {
    const f = chain([['s1', NOW, tx(1n, 0n)]]);
    f.txs = {};
    await expect(checkOutflows(source(f), e.reserve, NOW)).rejects.toThrow('not found');
  });

  test('transactions are fetched FETCH_CONCURRENCY at a time, never more', async () => {
    const rows: [string, number, TxBalances][] = Array.from({ length: 20 }, (_, i) => [`s${i}`, NOW - i, tx(5n, 0n)]);
    const src = source(chain(rows));
    const { transaction } = src;
    let inFlight = 0;
    let peak = 0;
    src.transaction = async (s) => {
      peak = Math.max(peak, ++inFlight);
      await new Promise((r) => setTimeout(r, 1));
      inFlight--;
      return transaction(s);
    };
    expect((await checkOutflows(src, e.reserve, NOW)).total).toBe(100n);
    expect(FETCH_CONCURRENCY).toBeGreaterThanOrEqual(4);
    expect(FETCH_CONCURRENCY).toBeLessThanOrEqual(8);
    expect(peak).toBe(FETCH_CONCURRENCY);
  });
});

describe('checkBeneficiaryChanges (ADR 0036 decision 15c)', () => {
  const key = (n: number) => new Uint8Array(16).fill(n);
  const ev = (agency: number, i: number, reason = 3, blockTime: number | null = 1_000_000) => ({
    agencyKey: key(agency),
    agencySeq: i,
    reason,
    blockTime,
    signature: `sig${agency}-${i}`,
  });
  const cfg = { alertCount: 3, windowSecs: 86_400 };
  const now = 1_000_000;

  test('more than alertCount beneficiary changes for one agency in the window is CRITICAL', () => {
    const four = [0, 1, 2, 3].map((i) => ev(1, i));
    const f = checkBeneficiaryChanges(four, now, cfg);
    expect(f.map((x) => x.severity)).toEqual(['CRITICAL']);
    expect(f[0]!.message).toContain(Buffer.from(key(1)).toString('hex'));
  });

  test('at the threshold, other reasons, other agencies and old events stay quiet', () => {
    const events = [
      ...[0, 1, 2].map((i) => ev(1, i)),
      ...[0, 1, 2, 3].map((i) => ev(2, i, 1)),
      ...[0, 1].map((i) => ev(3, i)),
      ...[0, 1, 2, 3].map((i) => ev(4, i, 3, now - cfg.windowSecs - 1)),
    ];
    expect(checkBeneficiaryChanges(events, now, cfg)).toEqual([]);
    // A missing block time counts inside the window.
    expect(checkBeneficiaryChanges([...events, ev(1, 9, 3, null)], now, cfg)).toHaveLength(1);
  });
});

describe('checkBeneficiaryChangesOnChain (ADR 0036 decision 15c)', () => {
  const agency = new Uint8Array(16).fill(7);
  const amended = (reason: number) => (i: number) => [{ name: 'RefsAmended', event: { agencyKey: agency, agencySeq: i, reason } }];
  const sigs = (n: number) => Array.from({ length: n }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - 86_400 * (i + 1), err: null }));

  test('runChecks reports more than 3 beneficiary changes for one agency in 7 d as CRITICAL', async () => {
    const e = expected();
    const f = await matching(e);
    // One a day: older than the 7 h outflow window, inside the 7 d rule.
    f.sigs = sigs(4);
    f.events = Object.fromEntries(f.sigs.map((x, i) => [x.signature, amended(3)(i)]));
    const r = await runChecks(source(f), e, { nowSecs: NOW, intentExists: noIntents });
    expect(r.ran).toContain('beneficiary changes');
    const hits = r.findings.filter((x) => x.check === 'beneficiary changes');
    expect(hits.map((x) => x.severity)).toEqual(['CRITICAL']);
  });

  test('other reasons stay quiet', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = sigs(4);
    f.events = Object.fromEntries(f.sigs.map((x, i) => [x.signature, amended(1)(i)]));
    expect(checkBeneficiaryChangesOnChain(await scanned(f, e), NOW)).toEqual([]);
  });

  test('many unrelated state writes newer than the changes do not hide them (re-audit: refresh blinding)', async () => {
    const e = expected();
    const f = await matching(e);
    // 2 000 event-less state writes (a refresh crank) in the last hour, then 4 changes one a day.
    const noise = Array.from({ length: 2000 }, (_, i) => ({ signature: `n${i}`, blockTime: NOW - 60, err: null }));
    f.sigs = [...noise, ...sigs(4)];
    f.events = Object.fromEntries(sigs(4).map((x, i) => [x.signature, amended(3)(i)]));
    const out = checkBeneficiaryChangesOnChain(await scanned(f, e), NOW);
    expect(out.map((x) => x.severity)).toEqual(['CRITICAL']);
  });
});

describe('scanReserveState (the walks the event checks share)', () => {
  test('the safety cap is one HIGH "scan incomplete" that says which windows are covered; a covered scan is quiet', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = Array.from({ length: 3 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - i, err: null }));
    const out = stateScanFindings(await scanned(f, e, { pageSize: 1, maxPages: 2 }), e, NOW);
    expect(out.map((x) => [x.severity, x.check, x.message.includes('stopped at the bound')])).toEqual([['HIGH', 'reserve state scan', true]]);
    expect(out[0]!.message).toContain('scan incomplete: 2 signatures read, window not covered');
    expect(out[0]!.message).toContain(new Date((NOW - 1) * 1000).toISOString());
    // Stopped 1 s back: neither window is covered.
    expect(out[0]!.message).toContain('7.0 h window NOT covered');
    expect(out[0]!.message).toContain('7.0 d window NOT covered');
    // Stopped 8 h back: the short checks saw their whole window, the beneficiary rule did not.
    f.sigs = Array.from({ length: 3 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - i * 8 * 3_600, err: null }));
    const [far] = stateScanFindings(await scanned(f, e, { pageSize: 1, maxPages: 2 }), e, NOW);
    expect(far!.message).toContain('7.0 h window covered');
    expect(far!.message).toContain('7.0 d window NOT covered');
    expect(stateScanFindings(await scanned(f, e), e, NOW)).toEqual([]);
  });

  test('a capped scan still yields the findings of what it read', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = Array.from({ length: 3 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - i, err: null }));
    f.events = { s0: [{ name: 'UnsolicitedClassified', event: { amount: 7_000_000n } }] };
    const scan = await scanned(f, e, { pageSize: 1, maxPages: 2 }, e.reserve.outflowWindowSecs);
    expect(scan.complete).toBe(false);
    expect(checkUnsolicitedMoves(scan, e, NOW).map((x) => [x.severity, x.message.includes('classify_unsolicited moved 7 BRS')])).toEqual([['HIGH', true]]);
  });

  test('it reads back to the start of its window and stops there; failed transactions are not fetched', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = [
      { signature: 'in', blockTime: NOW - 6 * 86_400, err: null },
      { signature: 'failed', blockTime: NOW - 6 * 86_400, err: { failed: true } },
      { signature: 'out', blockTime: NOW - 7 * 86_400 - 1, err: null },
    ];
    f.events = { in: [{ name: 'StateRefreshed', event: {} }], failed: [{ name: 'StateRefreshed', event: {} }], out: [{ name: 'StateRefreshed', event: {} }] };
    const scan = await scanned(f, e);
    expect(scan.events.map((x) => [x.signature, x.blockTime])).toEqual([['in', NOW - 6 * 86_400]]);
    expect(scan).toMatchObject({ read: 2, complete: true });
    expect(await scanned(f, e, undefined, e.reserve.outflowWindowSecs)).toMatchObject({ events: [], read: 0, complete: true });
  });
});

describe('kitSource (transactions)', () => {
  const realFetch = globalThis.fetch;
  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  test('a transaction the RPC listed but does not serve is an error, not "no events"', async () => {
    let calls = 0;
    globalThis.fetch = (async (_url: unknown, init?: { body?: unknown }) => {
      calls++;
      const { id } = JSON.parse(String(init?.body));
      return new Response(JSON.stringify({ jsonrpc: '2.0', id, result: null }), { headers: { 'content-type': 'application/json' } });
    }) as typeof fetch;
    const src = kitSource('http://127.0.0.1:1');
    await expect(src.mutavEvents('sig', expected().program.id)).rejects.toThrow('not found');
    // The same for the balances: every caller of `transaction` fails the run, none skips.
    // A failure is not kept: the next check asks the RPC again.
    await expect(src.transaction('sig')).rejects.toThrow('not found');
    expect(calls).toBe(2);
  });

  test('one getTransaction per signature per run: the balances and the events share it', async () => {
    const calls: string[] = [];
    globalThis.fetch = (async (_url: unknown, init?: { body?: unknown }) => {
      const { id, params } = JSON.parse(String(init?.body));
      calls.push(params[0]);
      const result = {
        slot: 1,
        blockTime: NOW,
        meta: { err: null, innerInstructions: [], preTokenBalances: [], postTokenBalances: [{ accountIndex: 0, uiTokenAmount: { amount: '7' } }] },
        transaction: { signatures: [params[0]], message: { accountKeys: [A] } },
      };
      return new Response(JSON.stringify({ jsonrpc: '2.0', id, result }), { headers: { 'content-type': 'application/json' } });
    }) as typeof fetch;
    const src = kitSource('http://127.0.0.1:1');
    const [tx, events, again] = await Promise.all([src.transaction('sig'), src.mutavEvents('sig', expected().program.id), src.transaction('sig')]);
    expect(tx).toEqual({ accountKeys: [A], pre: [], post: [{ accountIndex: 0, amount: '7' }] });
    expect(again).toEqual(tx);
    expect(events).toEqual([]);
    expect(calls).toEqual(['sig']);
    await src.transaction('other');
    expect(calls).toEqual(['sig', 'other']);
  });

  test('an HTTP 429 (public-RPC rate limit) is retried with backoff, then the call succeeds', async () => {
    let calls = 0;
    globalThis.fetch = (async (_url: unknown, init?: { body?: unknown }) => {
      calls++;
      if (calls === 1) return new Response('rate limited', { status: 429, statusText: 'Too Many Requests' });
      const { id } = JSON.parse(String(init?.body));
      return new Response(JSON.stringify({ jsonrpc: '2.0', id, result: [] }), { headers: { 'content-type': 'application/json' } });
    }) as typeof fetch;
    expect(await kitSource('http://127.0.0.1:1', [0]).signatures(expected().program.id, { limit: 10 })).toEqual([]);
    expect(calls).toBe(2);
  });

  test('429 retries are bounded and other HTTP errors are not retried', async () => {
    let calls = 0;
    let status = 429;
    globalThis.fetch = (async () => {
      calls++;
      return new Response('no', { status, statusText: 'no' });
    }) as unknown as typeof fetch;
    await expect(kitSource('http://127.0.0.1:1', [0, 0]).signatures(expected().program.id, { limit: 10 })).rejects.toThrow();
    expect(calls).toBe(3);
    calls = 0;
    status = 500;
    await expect(kitSource('http://127.0.0.1:1', [0, 0]).signatures(expected().program.id, { limit: 10 })).rejects.toThrow();
    expect(calls).toBe(1);
  });
});

describe('checkLimits (ADR 0038)', () => {
  const DAY = Math.floor(NOW / 86_400);
  const BRS = 1_000_000n;
  /** A chain whose reserve has `caps` and whose state has `st`. */
  async function chain(caps: ReserveOverrides['caps'], st: Partial<VaultState> = {}, books: ReturnType<typeof book>[] = []) {
    const e = expected();
    const f = await matching(e);
    f.accounts.set(e.reserveConfig.address, { owner: e.program.id, data: reserveBytes(e, { caps }) });
    f.accounts.set(await stateAddress(e), { owner: e.program.id, data: stateBytes(st) });
    f.books = books;
    return { e, src: source(f) };
  }
  const ring = (perDay: [number, number][]) => {
    const b = Array<number>(31).fill(0);
    for (const [day, units] of perDay) b[day % 31] = units;
    return { newCoverDayBuckets: b, newCoverDayAnchor: Math.max(...perDay.map(([d]) => d)) };
  };

  test('new cover in the window: HIGH from 70% of the budget; days out of the window do not count; 0 = off', async () => {
    const budget = { maxNewCoverPerPeriod: 1_000n * BRS };
    let { e, src } = await chain(budget, ring([[DAY - 1, 300], [DAY, 399]]));
    expect(await checkLimits(src, e, NOW)).toEqual([]);
    ({ e, src } = await chain(budget, ring([[DAY - 1, 300], [DAY, 400]])));
    const [f] = await checkLimits(src, e, NOW);
    expect(f).toMatchObject({ severity: 'HIGH', check: 'limits' });
    expect(f!.message).toContain('70% of max_new_cover_per_period 1000000000');
    // The same buckets, read 31 days after the newest: all rolled out.
    expect(await checkLimits(src, e, NOW + 31 * 86_400)).toEqual([]);
    ({ e, src } = await chain({ maxNewCoverPerPeriod: 0n }, ring([[DAY, 4_000]])));
    expect(await checkLimits(src, e, NOW)).toEqual([]);
  });

  test('open provisions: HIGH from 70% of max_open_provisions', async () => {
    let { e, src } = await chain({ maxOpenProvisions: 100n }, { provisions: 69n });
    expect(await checkLimits(src, e, NOW)).toEqual([]);
    ({ e, src } = await chain({ maxOpenProvisions: 100n }, { provisions: 70n }));
    expect((await checkLimits(src, e, NOW))[0]?.message).toContain('open provisions 70, 70% of max_open_provisions 100');
  });

  test('agencies near their exposure limit, the closest first; no limit or below 70% is quiet', async () => {
    const { e, src } = await chain({}, {}, [book(1, 69n, 100n), book(2, 80n, 100n), book(3, 120n, 100n), book(4, 10_000n, 0n)]);
    const out = await checkLimits(src, e, NOW);
    expect(out.map((f) => f.message.split(' ')[1])).toEqual(['03'.repeat(16), '02'.repeat(16)]);
    expect(out[0]!.message).toContain('120% of its exposure_limit 100');
  });

  test('runChecks runs it', async () => {
    const e = expected();
    const r = await runChecks(source(await matching(e)), e, { nowSecs: NOW, intentExists: noIntents });
    expect(r.ran).toContain('limits');
  });
});

describe('pending config change (ADR 0038 d7)', () => {
  test('CRITICAL while it can activate, with its params and the veto; HIGH once expired', async () => {
    const e = expected();
    const f = await matching(e);
    const at = await pendingConfigPda(e.reserveConfig.address, { programAddress: e.program.id });
    const data = new Uint8Array(
      getPendingConfigChangeEncoder().encode({
        version: 1,
        bump: 255,
        target: e.reserveConfig.address,
        readyAt: BigInt(NOW + 3_600),
        expiresAt: BigInt(NOW + 3_600 + 72 * 3_600),
        payer: A,
        params: [{ __kind: 'Reserve', fields: [{ __kind: 'MaxTvl', fields: [9n] }] }],
      }),
    );
    f.accounts.set(at, { owner: e.program.id, data });
    const live = (await checkReserveConfig(source(f), e, NOW)).filter((x) => x.check === 'pending config');
    expect(live).toHaveLength(1);
    expect(live[0]!.severity).toBe('CRITICAL');
    expect(live[0]!.message).toContain('MaxTvl');
    expect(live[0]!.message).toContain('cancel_config_change');
    const expired = (await checkReserveConfig(source(f), e, NOW + 3_600 + 72 * 3_600 + 1)).filter((x) => x.check === 'pending config');
    expect(expired[0]!.severity).toBe('HIGH');
  });
  const pendingRole = async (e: ExpectedState, params: never[]) => {
    const at = await pendingConfigPda(e.protocol.address, { programAddress: e.program.id });
    const data = new Uint8Array(
      getPendingConfigChangeEncoder().encode({ version: 1, bump: 255, target: e.protocol.address, readyAt: BigInt(NOW + 3_600), expiresAt: BigInt(NOW + 3_600 + 72 * 3_600), payer: A, params }),
    );
    return [at, { owner: e.program.id, data }] as const;
  };
  test('a protocol role key with an operator-key marker is CRITICAL; a marker another program owns is not (audit #5 AV-P2-2)', async () => {
    const e = expected();
    const f = await matching(e);
    const marker = await operatorKeyPda(e.protocol.pauser, { programAddress: e.program.id });
    f.accounts.set(marker, { owner: DEFAULT_PUBKEY, data: new Uint8Array(0) });
    expect(await checkProtocol(source(f), e, NOW)).toEqual([]);
    f.accounts.set(marker, { owner: e.program.id, data: new Uint8Array(8) });
    const out = await checkProtocol(source(f), e, NOW);
    expect(out.map((x) => x.severity)).toEqual(['CRITICAL']);
    expect(out[0]!.message).toContain(`${e.protocol.pauser} holds a protocol role`);
  });
  test('an account another program owns at the pending-config PDA is HIGH, not a pending change (audit #5 S-R4-4)', async () => {
    const e = expected();
    const f = await matching(e);
    const at = await pendingConfigPda(e.protocol.address, { programAddress: e.program.id });
    f.accounts.set(at, { owner: DEFAULT_PUBKEY, data: new Uint8Array(0) });
    const live = (await checkProtocol(source(f), e, NOW)).filter((x) => x.check === 'pending config');
    expect(live.map((x) => x.severity)).toEqual(['HIGH']);
    expect(live[0]!.message).toContain('not a pending change');
  });
  test('a pending pauser removal on the protocol is CRITICAL and names who may veto (audit #5 NEW-P2-1, R5T-8)', async () => {
    const e = expected();
    const f = await matching(e);
    const [at, acc] = await pendingRole(e, [{ __kind: 'RevokePauser', old: e.protocol.pauser }] as never);
    f.accounts.set(at, acc);
    const live = (await checkProtocol(source(f), e, NOW)).filter((x) => x.check === 'pending config');
    // One guardian left: under the floor of two (NEW-P2-1), its own CRITICAL.
    expect(live).toHaveLength(2);
    expect(live[1]!.message).toContain(`leaves 1 vetoer besides the admin (${e.protocol.guardians[0]}), under the floor of 2`);
    expect(live[0]!.severity).toBe('CRITICAL');
    expect(live[0]!.message).toContain(`changes the vetoers (pauser ${e.protocol.pauser} revoked; only the others can veto)`);
    expect(live[0]!.message).toContain(`the admin or a vetoer other than the pauser ${e.protocol.pauser} vetoes it`);
    expect(live[0]!.message).not.toContain('the pauser, a guardian or the admin');
  });
  test('removing the last vetoer besides the admin is its own CRITICAL (audit #5 R5P-1)', async () => {
    const e = expected();
    e.protocol = { ...e.protocol, pauser: DEFAULT_PUBKEY, guardians: [e.protocol.guardians[0]!] };
    const f = await matching(e);
    const [at, acc] = await pendingRole(e, [{ __kind: 'Guardian', slot: 0, key: DEFAULT_PUBKEY, old: e.protocol.guardians[0]! }] as never);
    f.accounts.set(at, acc);
    const live = (await checkProtocol(source(f), e, NOW)).filter((x) => x.check === 'pending config');
    expect(live.map((x) => x.severity)).toEqual(['CRITICAL', 'CRITICAL']);
    expect(live[1]!.message).toContain('removes the last vetoer besides the admin');
  });
  test('a pending guardian that was used as an operator key is HIGH (audit #5 delta re-review)', async () => {
    const e = expected();
    const f = await matching(e);
    const K = address('7EYnhQoR9YM3N7UoaKRoA44Uy8JeaZV3qyouov87awMs');
    const [at, acc] = await pendingRole(e, [{ __kind: 'Guardian', slot: 1, key: K, old: DEFAULT_PUBKEY }] as never);
    f.accounts.set(at, acc);
    const marked = async () => (await checkProtocol(source(f), e, NOW)).filter((x) => x.message.includes('was used as an operator key'));
    expect(await marked()).toEqual([]);
    f.accounts.set(await operatorKeyPda(K, { programAddress: e.program.id }), { owner: e.program.id, data: new Uint8Array(8) });
    const [x] = await marked();
    expect(x).toMatchObject({ severity: 'HIGH', check: 'pending config' });
    expect(x!.message).toContain(`makes ${K} a guardian (slot 1)`);
  });

});

describe('checkUnsolicited (ADR 0024)', () => {
  const BRS = 1_000_000n;
  async function chain(balances: { reserve?: bigint; unsolicited?: bigint }, st: Partial<VaultState> = {}) {
    const e = expected();
    const f = await matching(e);
    const at = await findReserveAddresses(e.reserveConfig.reserveIndex, { programAddress: e.program.id });
    f.accounts.set(await stateAddress(e), { owner: e.program.id, data: stateBytes(st) });
    f.accounts.set(at.reserve, { owner: TOKEN, data: tokenBytes(balances.reserve ?? 0n) });
    f.accounts.set(at.unsolicited, { owner: TOKEN, data: tokenBytes(balances.unsolicited ?? 0n) });
    return { e, f, at };
  }

  test('an untracked surplus above R$10 in reserve is HIGH; at R$10 it is not', async () => {
    let { e, f } = await chain({ reserve: 1_010n * BRS }, { brsBalance: 1_000n * BRS });
    expect(await checkUnsolicited(source(f), e, NOW)).toEqual([]);
    ({ e, f } = await chain({ reserve: 1_010n * BRS + 1n }, { brsBalance: 1_000n * BRS }));
    const [x] = await checkUnsolicited(source(f), e, NOW);
    expect(x).toMatchObject({ severity: 'HIGH', check: 'unsolicited' });
    expect(x!.message).toContain('run skim');
  });

  /** A transaction taking `acct` from `before` to `amount` (no `before`: the account held no tokens). */
  const at_ = (acct: string, amount: bigint, before?: bigint): TxBalances => ({
    accountKeys: [acct],
    pre: before === undefined ? [] : [{ accountIndex: 0, amount: String(before) }],
    post: [{ accountIndex: 0, amount: String(amount) }],
  });
  const day = 86_400;
  const windowStart = new Date((NOW - 30 * day) * 1000).toISOString();

  test('above R$10 for the whole 30 days is HIGH; a low point inside them is not (audit #5 R5T-6)', async () => {
    const { e, f, at } = await chain({ unsolicited: 50n * BRS });
    // Newest first: 20 → 50 BRS a day ago; the 20 BRS came 40 days ago, in a transaction the walk never reads.
    f.sigs = [
      { signature: 'new', blockTime: NOW - day, err: null },
      { signature: 'old', blockTime: NOW - 40 * day, err: null },
      { signature: 'open', blockTime: NOW - 50 * day, err: null },
    ];
    f.txs = { new: at_(at.unsolicited, 50n * BRS, 20n * BRS) };
    const [x] = await checkUnsolicited(source(f), e, NOW);
    expect(x).toMatchObject({ severity: 'HIGH', check: 'unsolicited' });
    expect(x!.message).toContain(`since before ${windowStart}`);
    expect(x!.message).toContain('past the 30-day return window');
    // At R$5 until yesterday: above the line only since then.
    f.txs.new = at_(at.unsolicited, 50n * BRS, 5n * BRS);
    expect(await checkUnsolicited(source(f), e, NOW)).toEqual([]);
  });

  test('many transfers under R$10 each add up; a balance at most R$10 is not reported', async () => {
    const { e, f, at } = await chain({ unsolicited: 25n * BRS });
    f.sigs = [
      { signature: 'a', blockTime: NOW - 3_600, err: null },
      { signature: 'b', blockTime: NOW - 40 * day, err: null },
      { signature: 'c', blockTime: NOW - 41 * day, err: null },
    ];
    // 9, then 15 forty days ago, then 25 an hour ago: no single transfer above R$10.
    f.txs = { a: at_(at.unsolicited, 25n * BRS, 15n * BRS) };
    expect((await checkUnsolicited(source(f), e, NOW))[0]?.message).toContain('past the 30-day return window');
    f.accounts.set(at.unsolicited, { owner: TOKEN, data: tokenBytes(10n * BRS) });
    expect(await checkUnsolicited(source(f), e, NOW)).toEqual([]);
  });

  test('history older than 30 days is never read: a pruned transaction there cannot fail the run, and old money is still HIGH', async () => {
    const { e, f, at } = await chain({ unsolicited: 50n * BRS });
    // The money came 5 days ago; the node no longer serves the account's older transactions.
    f.sigs = [
      { signature: 'new', blockTime: NOW - 5 * day, err: null },
      { signature: 'pruned', blockTime: NOW - 60 * day, err: null },
      { signature: 'pruned2', blockTime: NOW - 90 * day, err: null },
    ];
    f.txs = { new: at_(at.unsolicited, 50n * BRS, 0n) };
    expect(await checkUnsolicited(source(f), e, NOW)).toEqual([]);
    // Nothing moved for 45 days: the balance now is the balance the 30 days opened with.
    f.sigs = f.sigs.slice(1).map((x) => ({ ...x, blockTime: NOW - 45 * day }));
    f.txs = {};
    const [x] = await checkUnsolicited(source(f), e, NOW);
    expect(x).toMatchObject({ severity: 'HIGH', check: 'unsolicited' });
    expect(x!.message).toContain(`since before ${windowStart}`);
    expect(x!.message).toContain('older history is not read');
  });

  test('inside the 30 days, a transaction the RPC listed but does not serve fails the check: skipped, it could hide a low point', async () => {
    const { e, f, at } = await chain({ unsolicited: 50n * BRS });
    f.sigs = [
      { signature: 'new', blockTime: NOW - day, err: null },
      { signature: 'gone', blockTime: NOW - 20 * day, err: null },
      { signature: 'open', blockTime: NOW - 50 * day, err: null },
    ];
    f.txs = { new: at_(at.unsolicited, 50n * BRS, 40n * BRS) };
    await expect(checkUnsolicited(source(f), e, NOW)).rejects.toThrow('transaction gone not found');
    const r = await runChecks(source(f), e, { nowSecs: NOW, intentExists: noIntents });
    expect(exitCode(r)).toBe(2);
    expect(r.errors.map((x) => x.check)).toContain('unsolicited');
  });

  test('a transaction with no post-balance for the account is never a low point', async () => {
    const { e, f, at } = await chain({ unsolicited: 50n * BRS });
    f.sigs = [
      { signature: 'new', blockTime: NOW - day, err: null },
      { signature: 'other', blockTime: NOW - 2 * day, err: null },
      { signature: 'prior', blockTime: NOW - 3 * day, err: null },
      { signature: 'old', blockTime: NOW - 40 * day, err: null },
    ];
    f.txs = { new: at_(at.unsolicited, 50n * BRS, 30n * BRS), other: at_('11111111111111111111111111111111', 0n), prior: at_(at.unsolicited, 30n * BRS, 20n * BRS) };
    expect((await checkUnsolicited(source(f), e, NOW))[0]?.message).toContain(`since before ${windowStart}`);
  });

  test('the scan pages back 100 at a time; no low point in 500 is HIGH, older than the scan', async () => {
    const { e, f, at } = await chain({ unsolicited: 50n * BRS });
    f.sigs = Array.from({ length: 150 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - (i + 1) * 3_600, err: null }));
    f.txs = Object.fromEntries(f.sigs.map((x, i) => [x.signature, at_(at.unsolicited, i === 149 ? 0n : 50n * BRS, 50n * BRS)]));
    // The low point is on page 2, at 150 h: the balance rose at 149 h, within 30 days.
    expect(await checkUnsolicited(source(f), e, NOW)).toEqual([]);
    f.sigs = Array.from({ length: 600 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW - (i + 1) * 60, err: null }));
    f.txs = Object.fromEntries(f.sigs.map((x) => [x.signature, at_(at.unsolicited, 50n * BRS, 50n * BRS)]));
    expect((await checkUnsolicited(source(f), e, NOW))[0]?.message).toContain('older than the last 500 transactions');
  });

  test('a balance with no readable history is HIGH, older than the scan', async () => {
    const { e, f } = await chain({ unsolicited: 11n * BRS });
    expect((await checkUnsolicited(source(f), e, NOW))[0]?.message).toContain('older than the last 500 transactions');
  });
});

describe('checkUnsolicitedMoves (audit #5 R5P-2)', () => {
  test('every classify and return in the window is HIGH; older ones and other events are not', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = [
      { signature: 'c', blockTime: NOW - 60, err: null },
      { signature: 'r', blockTime: NOW - 120, err: null },
      { signature: 'b', blockTime: NOW - 180, err: null },
      { signature: 'x', blockTime: NOW - 180, err: { failed: true } },
      { signature: 'old', blockTime: NOW - e.reserve.outflowWindowSecs - 1, err: null },
    ];
    f.events = {
      c: [{ name: 'UnsolicitedClassified', event: { amount: 7_000_000n } }],
      r: [{ name: 'UnsolicitedReturned', event: { amount: 1_234_500_000n, source: 0, mint: A, destination: B } }],
      b: [{ name: 'UnsolicitedReturned', event: { amount: 3_000_000n, source: 1, mint: A, destination: DEFAULT_PUBKEY } }, { name: 'StateRefreshed', event: {} }],
      x: [{ name: 'UnsolicitedClassified', event: { amount: 1n } }],
      old: [{ name: 'UnsolicitedClassified', event: { amount: 9n } }],
    };
    const out = checkUnsolicitedMoves(await scanned(f, e), e, NOW);
    expect(out.map((x) => x.severity)).toEqual(['HIGH', 'HIGH', 'HIGH']);
    // Audit #5 R5T-8: BRS and shares in units.
    expect(out[0]!.message).toContain('classify_unsolicited moved 7 BRS');
    expect(out[1]!.message).toContain(`returned 1,234.5 BRS (source 0) to ${B}`);
    expect(out[2]!.message).toContain('burned 3 surplus shares');
  });

  test('foreign tokens and lamports stay in base units, with the mint (audit #5 R5T-8)', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = [{ signature: 'f', blockTime: NOW - 60, err: null }, { signature: 'l', blockTime: NOW - 60, err: null }];
    f.events = {
      f: [{ name: 'UnsolicitedReturned', event: { amount: 42n, source: 2, mint: A, destination: B } }],
      l: [{ name: 'UnsolicitedReturned', event: { amount: 9n, source: 3, mint: DEFAULT_PUBKEY, destination: B } }],
    };
    const out = checkUnsolicitedMoves(await scanned(f, e), e, NOW);
    expect(out[0]!.message).toContain(`returned 42 base units of mint ${A} (source 2)`);
    expect(out[1]!.message).toContain('returned 9 lamports (source 3)');
  });
});

describe('checkImmediateLoosenings (audit #5 NEW-P2-2)', () => {
  test('promote, allowlist root, unpause and a product activation in the window are HIGH', async () => {
    const e = expected();
    const f = await matching(e);
    // The fixture returns the same signatures for the reserve state and the protocol.
    f.sigs = [
      { signature: 'p', blockTime: NOW - 60, err: null },
      { signature: 'u', blockTime: NOW - 120, err: null },
      { signature: 'x', blockTime: NOW - 130, err: { failed: true } },
      { signature: 'old', blockTime: NOW - e.reserve.outflowWindowSecs - 1, err: null },
    ];
    f.events = {
      p: [{ name: 'ReservePromoted', event: {} }, { name: 'AllowlistRootUpdated', event: { root: new Uint8Array(32).fill(0xab) } }],
      u: [{ name: 'Unpaused', event: { by: A } }, { name: 'ProductCreated', event: { product: B } }, { name: 'ProductStatusChanged', event: { product: B, productId: 2, productVersion: 1, status: 1, by: A } }, { name: 'ProductStatusChanged', event: { status: 2 } }],
      x: [{ name: 'Unpaused', event: { by: A } }],
      old: [{ name: 'ReservePromoted', event: {} }],
    };
    const out = await checkImmediateLoosenings(source(f), await scanned(f, e), e, NOW);
    expect(out.map((x) => x.severity)).toEqual(['HIGH', 'HIGH', 'HIGH', 'HIGH', 'HIGH']);
    expect(out[0]!.message).toContain('promote_reserve (p)');
    expect(out[1]!.message).toContain(`set_allowlist_root to ${'ab'.repeat(32)}`);
    expect(out[2]!.message).toContain(`unpause by ${A} (u)`);
    expect(out[3]!.message).toContain(`create_product ${B} (u)`);
    expect(out[3]!.message).toContain('retire it');
    expect(out[4]!.message).toContain(`activate_product 2 v1 (${B})`);
  });

  test('the ProtocolConfig walk stopped at its bound is HIGH (the reserve state has its own finding)', async () => {
    const e = expected();
    const f = await matching(e);
    f.sigs = Array.from({ length: 3 }, (_, i) => ({ signature: `s${i}`, blockTime: NOW, err: null }));
    const out = await checkImmediateLoosenings(source(f), await scanned(f, e), e, NOW, { pageSize: 1, maxPages: 2 });
    expect(out.map((x) => [x.severity, x.message.includes('protocol: scan incomplete: 2 signatures read, window not covered')])).toEqual([['HIGH', true]]);
  });
});

describe('field coverage is exhaustive (audit #5 S-R4-2)', () => {
  const snake = (k: string) => k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
  test('every decoded ProtocolConfig and ReserveConfig field (caps included) is compared or ignored with a reason; matching chain, no finding', async () => {
    const e = expected();
    const f = await matching(e);
    expect(await checkProtocol(source(f), e, NOW)).toEqual([]);
    expect(await checkReserveConfig(source(f), e, NOW)).toEqual([]);
    const p = getProtocolConfigDecoder().decode(f.accounts.get(e.protocol.address)!.data);
    const r = getReserveConfigDecoder().decode(f.accounts.get(e.reserveConfig.address)!.data);
    const keys = [
      ...Object.keys(p).map((k) => `protocol.${snake(k)}`),
      ...Object.keys(r).filter((k) => k !== 'caps').map((k) => `reserve.${snake(k)}`),
      ...Object.keys(r.caps).map((k) => `reserve.caps.${k}`),
    ];
    // The two "sandboxed" and "jurisdiction" style names map onto their raw field.
    const covered = (k: string) => COMPARED_FIELDS.has(k) || k in WATCH_IGNORED || (k === 'reserve.status_flags' && COMPARED_FIELDS.has('reserve.sandboxed'));
    expect(keys.filter((k) => !covered(k))).toEqual([]);
    for (const reason of Object.values(WATCH_IGNORED)) expect(reason.length).toBeGreaterThan(0);
  });

  test("every mutable CONFIG_FIELDS name of the program is watched", async () => {
    const e = expected();
    const f = await matching(e);
    await checkProtocol(source(f), e, NOW);
    await checkReserveConfig(source(f), e, NOW);
    const src = readFileSync(join(import.meta.dir, '../../programs/mutav/src/constants.rs'), 'utf8');
    const table = src.slice(src.indexOf('pub const CONFIG_FIELDS'));
    const mutable = [...table.slice(0, table.indexOf('];')).matchAll(/\bf\(\s*field::\w+,\s*"([^"]+)",?\s*\)/g)].map((m) => m[1]!);
    expect(mutable.length).toBeGreaterThan(40);
    const camelCap = (n: string) => n.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
    const missing = mutable.filter((n) => {
      const name = n.replace(/\[\d\]$/, '');
      if (name.startsWith('caps.')) return !COMPARED_FIELDS.has(`reserve.caps.${camelCap(name.slice(5))}`);
      return !COMPARED_FIELDS.has(`protocol.${name}`) && !COMPARED_FIELDS.has(`reserve.${name}`) && !(name === 'status_flags' && COMPARED_FIELDS.has('reserve.sandboxed'));
    });
    expect(missing).toEqual([]);
  });
});
