import { describe, expect, test } from 'bun:test';
import { AccountRole, createNoopSigner, getAddressEncoder, type Instruction } from '@solana/kit';
import {
  getAddExternalSlotInstruction,
  getAmendRefsInstruction,
  getBookUnsolicitedInstruction,
  getMarkDownExternalInstruction,
  getMoveToCustodyInstruction,
  getPostExternalValueInstruction,
  getSetExternalBoundsInstruction,
  getReturnUnsolicitedInstruction,
  UnsolicitedSource,
  getCreateProductInstruction,
  getInitReserveInstruction,
  getProposeAdminInstruction,
  getProposeConfigChangeInstruction,
  getProposeDestinationInstruction,
  getSetProtocolConfigInstruction,
  getSetReserveConfigInstruction,
  MUTAV_PROGRAM_ADDRESS,
} from '../../clients/js/src';
import { productV1, sandboxCaps } from '../devnet/lib/compose';
import { parseConfig } from '../devnet/lib/config';
import { INSTRUCTIONS_SYSVAR } from '../release/lib/decode';
import { filled } from './fixtures';
import { ASSOCIATED_TOKEN_PROGRAM, BPF_LOADER_UPGRADEABLE, SYSTEM_PROGRAM, TOKEN_PROGRAM } from '../devnet/lib/compose';
import { composeUpgrade } from '../release/upgrade-proposal';
import { COMPUTE_BUDGET_PROGRAM, decodeInstruction, resolveMessage, TOKEN_2022_PROGRAM, type ResolvedInstruction } from '../release/lib/decode';
import { A, B, C, testAddress } from './fixtures';
import { compileMessage } from './squads-tx-fixtures';

const VAULT = testAddress(40);
const le = (v: bigint | number, n: number) => {
  const b = BigInt(v);
  return Array.from({ length: n }, (_, i) => Number((b >> BigInt(8 * i)) & 0xffn));
};
const ro = (address: typeof A) => ({ address, role: AccountRole.READONLY });
const w = (address: typeof A) => ({ address, role: AccountRole.WRITABLE });
const ws = (address: typeof A) => ({ address, role: AccountRole.WRITABLE_SIGNER });

/** Compiles one instruction into a message and decodes it back, as the CLI does. */
const DEFAULT_KEY = '11111111111111111111111111111111' as typeof A;
const roundTrip = (ix: Instruction, mutavProgramIds?: (typeof A)[]) => decodeInstruction(resolveMessage(compileMessage(VAULT, [ix]))[0]!, mutavProgramIds ? { mutavProgramIds } : {});

describe('MUTAV (Codama client)', () => {
  test('set_reserve_config: named args and accounts, the instructions sysvar, high risk', () => {
    const ix = getSetReserveConfigInstruction({
      admin: createNoopSigner(VAULT),
      protocol: testAddress(9),
      reserveConfig: A,
      state: B,
      treasuryAccount: C,
      paymentsAccount: testAddress(7),
      eventAuthority: testAddress(8),
      program: MUTAV_PROGRAM_ADDRESS,
      params: [{ __kind: 'MaxTvl', fields: [5_000_000_000n] }],
    });
    const d = roundTrip(ix);
    expect(d.family).toBe('mutav');
    expect(d.name).toBe('set_reserve_config');
    expect(d.args).toEqual({ params: [{ __kind: 'MaxTvl', fields: ['5000000000'] }] });
    expect(d.accounts.map((a) => [a.name, a.address])).toEqual([
      ['admin', VAULT],
      ['protocol', testAddress(9)],
      ['reserveConfig', A],
      ['state', B],
      ['treasuryAccount', C],
      ['paymentsAccount', testAddress(7)],
      ['instructionsSysvar', INSTRUCTIONS_SYSVAR],
      ['eventAuthority', testAddress(8)],
      ['program', MUTAV_PROGRAM_ADDRESS],
    ]);
    expect(d.accounts[0]).toMatchObject({ signer: true });
    expect(d.risks[0]!.level).toBe('high');
    expect(d.fatal).toBeUndefined();
  });

  test('a wrong instructions sysvar is fatal', () => {
    const ix = getSetProtocolConfigInstruction({
      admin: createNoopSigner(VAULT),
      protocol: A,
      instructionsSysvar: B,
      eventAuthority: testAddress(8),
      program: MUTAV_PROGRAM_ADDRESS,
      params: [{ __kind: 'FeeTakeBps', fields: [1_500] }],
    });
    expect(roundTrip(ix).fatal).toContain('instructionsSysvar');
  });

  test('every new admin instruction decodes with its risk', () => {
    const cfg = parseConfig(filled());
    const admin = createNoopSigner(VAULT);
    const base = { protocol: A, eventAuthority: testAddress(8), program: MUTAV_PROGRAM_ADDRESS };
    const cases: [Instruction, string, string][] = [
      [getSetProtocolConfigInstruction({ ...base, admin, params: [{ __kind: 'FeeTakeBps', fields: [1_500] }] }), 'set_protocol_config', 'high'],
      [getCreateProductInstruction({ ...base, admin, payer: admin, product: B, args: productV1() }), 'create_product', 'high'],
      [getProposeDestinationInstruction({ ...base, admin, reserveConfig: B, state: C, newAccount: testAddress(11), otherAccount: testAddress(12), kind: 1 }), 'propose_destination', 'high'],
      [
        getInitReserveInstruction({
          ...base,
          admin,
          payer: admin,
          operatorKey: testAddress(13),
          reserveMint: cfg.reserveMint,
          reserveConfig: B,
          state: C,
          vaultAuthority: testAddress(13),
          shareMint: testAddress(14),
          reserve: testAddress(15),
          pendingDeposits: testAddress(16),
          pendingRedemptions: testAddress(17),
          lockedShares: testAddress(31),
          lockedSource: testAddress(32),
          claims: testAddress(18),
          unsolicited: testAddress(19),
          incomeInbox: testAddress(20),
          treasuryAccount: cfg.treasuryAccount,
          paymentsAccount: cfg.paymentsAccount,
          reserveTokenProgram: TOKEN_PROGRAM,
          reserveIndex: 0,
          jurisdiction: new TextEncoder().encode('BR'),
          operator: cfg.operator,
          mutavCapitalWallet: cfg.mutavCapitalWallet,
          coverageRatioBps: 2_500,
          caps: sandboxCaps(cfg),
          productMask: 1n,
          riskBandMin: 0,
          riskBandMax: 255,
          settleGraceSecs: cfg.settleGraceSecs,
        }),
        'init_reserve',
        'high',
      ],
    ];
    for (const [ix, name, level] of cases) {
      const d = roundTrip(ix);
      expect(d.name).toBe(name);
      expect(d.risks[0]!.level).toBe(level as never);
      expect(d.fatal).toBeUndefined();
    }
  });

  test('the external slot instructions decode with their risk (ADR 0043)', () => {
    const admin = createNoopSigner(VAULT);
    const base = { protocol: A, reserveConfig: B, state: C, external: testAddress(50), eventAuthority: testAddress(8), program: MUTAV_PROGRAM_ADDRESS };
    const bounds = { capBps: 2_000, haircutBps: 1_000, maxAgeSecs: 86_400, raisePeriodSecs: 86_400, maxRaisePerPeriod: 5n };
    const cases: [Instruction, string, string][] = [
      [getAddExternalSlotInstruction({ ...base, admin, payer: admin }), 'add_external_slot', 'high'],
      [getSetExternalBoundsInstruction({ ...base, admin, bounds }), 'set_external_bounds', 'caution'],
      [getPostExternalValueInstruction({ ...base, admin, loss: 7n, attestationHash: new Uint8Array(32).fill(9) }), 'post_external_value', 'high'],
      [getMarkDownExternalInstruction({ ...base, signer: admin, markdownBps: 500 }), 'mark_down_external', 'caution'],
      [
        getMoveToCustodyInstruction({ ...base, admin, reserve: testAddress(15), custodyAccount: testAddress(51), vaultAuthority: testAddress(13), reserveMint: testAddress(52), amount: 1_000n }),
        'move_to_custody',
        'critical',
      ],
    ];
    for (const [ix, name, level] of cases) {
      const d = roundTrip(ix);
      expect(d.name).toBe(name);
      expect(d.risks[0]!.level).toBe(level as never);
      expect(d.fatal).toBeUndefined();
    }
    expect(roundTrip(cases[2]![0]).args).toMatchObject({ loss: '7', attestationHash: '09'.repeat(32) });

    // The custody destination and the delayed changes: the slot is the remaining account.
    const slot = { address: testAddress(50), role: AccountRole.WRITABLE };
    const dest = getProposeDestinationInstruction({ ...base, admin, newAccount: testAddress(51), otherAccount: testAddress(12), kind: 5 });
    const d = roundTrip({ ...dest, accounts: [...dest.accounts, slot] });
    expect(d.remaining).toMatchObject([{ name: 'remaining[0]', address: testAddress(50), writable: true }]);
    expect(d.risks.some((r) => r.level === 'critical' && r.note.includes('custody account'))).toBe(true);
    const change = getProposeConfigChangeInstruction({
      ...base,
      admin,
      payer: admin,
      pendingConfig: testAddress(21),
      target: B,
      params: [
        { __kind: 'ExternalGain', amount: 300n, attestationHash: new Uint8Array(32).fill(1) },
        { __kind: 'ExternalBounds', fields: [bounds] },
        { __kind: 'ExternalMarkdown', from: 500, to: 0 },
      ],
    });
    const notes = roundTrip({ ...change, accounts: [...change.accounts, slot] }).risks.map((r) => `${r.level}: ${r.note}`);
    expect(notes.some((n) => n.startsWith('critical') && n.includes('by 300 base units'))).toBe(true);
    expect(notes.some((n) => n.startsWith('critical') && n.includes('bounds whole'))).toBe(true);
    expect(notes.some((n) => n.startsWith('high') && n.includes('from 500 to 0 bps'))).toBe(true);
  });

  test('a propose_config_change that removes a guardian or revokes the pauser carries a critical vetoer risk (audit #5 NEW-P2-1)', () => {
    const admin = createNoopSigner(VAULT);
    const ix = getProposeConfigChangeInstruction({
      admin,
      payer: admin,
      protocol: A,
      reserveConfig: B,
      state: C,
      pendingConfig: testAddress(21),
      eventAuthority: testAddress(8),
      program: MUTAV_PROGRAM_ADDRESS,
      target: A,
      params: [{ __kind: 'Guardian', slot: 2, key: DEFAULT_KEY, old: B }, { __kind: 'RevokePauser', old: C }],
    });
    const d = roundTrip(ix);
    expect(d.name).toBe('propose_config_change');
    expect(d.risks.map((r) => r.level)).toEqual(['critical', 'critical']);
    expect(d.risks[1]!.note).toBe(`changes the vetoers of every pending change: guardian slot 2 ${B} → ${DEFAULT_KEY}, pauser ${C} revoked; the removed key cannot veto it`);
    // Two role params in one proposal: the program refuses it, so it is fatal (audit #5 R5P-1).
    expect(d.fatal).toContain('VetoerChangeMustStandAlone');
    const lone = roundTrip(getProposeConfigChangeInstruction({ admin, payer: admin, protocol: A, reserveConfig: B, state: C, pendingConfig: testAddress(21), eventAuthority: testAddress(8), program: MUTAV_PROGRAM_ADDRESS, target: A, params: [{ __kind: 'RevokePauser', old: C }] }));
    expect(lone.fatal).toBeUndefined();
  });

  test('book_unsolicited BACKSTOP and return_unsolicited carry their ADR 0024 notes', () => {
    const admin = createNoopSigner(VAULT);
    const base = { admin, protocol: A, reserveConfig: B, state: C, eventAuthority: testAddress(8), program: MUTAV_PROGRAM_ADDRESS };
    const book = getBookUnsolicitedInstruction({
      ...base,
      payer: admin,
      shareMint: testAddress(27),
      receipt: testAddress(21),
      unsolicited: testAddress(22),
      reserve: testAddress(23),
      vaultAuthority: testAddress(24),
      reserveMint: testAddress(25),
      tokenProgram: TOKEN_PROGRAM,
      amount: 5n,
      refHash: new Uint8Array(32).fill(9),
      kind: 3,
    });
    const b = roundTrip(book);
    expect(b.name).toBe('book_unsolicited');
    expect(b.risks[1]!.note).toContain('BACKSTOP: MUTAV money, no shares');
    const ret = getReturnUnsolicitedInstruction({
      ...base,
      vaultAuthority: testAddress(24),
      from: testAddress(22),
      to: testAddress(26),
      mint: testAddress(25),
      tokenProgram: TOKEN_PROGRAM,
      source: UnsolicitedSource.Unsolicited,
      amount: 5n,
      refHash: new Uint8Array(32).fill(9),
    });
    const r = roundTrip(ret);
    expect(r.name).toBe('return_unsolicited');
    expect(r.risks.map((x) => x.level)).toEqual(['high', 'high']);
    expect(r.risks[1]!.note).toContain(`Unsolicited return of 5 to ${testAddress(26)}, which the program requires to be the compliance account`);
    // No `to`: a burn of surplus shares.
    const burn = roundTrip(getReturnUnsolicitedInstruction({ ...base, vaultAuthority: testAddress(24), from: testAddress(22), mint: testAddress(25), tokenProgram: TOKEN_PROGRAM, source: UnsolicitedSource.PendingRedemptionsSurplus, amount: 5n, refHash: new Uint8Array(32) }));
    expect(burn.risks[1]!.note).toContain('burns 5 surplus shares');
  });

  test('amend_refs (an operator instruction) decodes its args and is flagged: the admin vault never signs it', () => {
    const ix = getAmendRefsInstruction({
      operator: createNoopSigner(VAULT),
      reserveConfig: A,
      state: B,
      book: C,
      guarantee: testAddress(11),
      eventAuthority: testAddress(12),
      program: MUTAV_PROGRAM_ADDRESS,
      agencyKey: new Uint8Array(16).fill(7),
      agencySeq: 3,
      expectedRefsRoot: new Uint8Array(32).fill(1),
      newRefsRoot: new Uint8Array(32).fill(2),
      reason: 3,
    });
    const d = roundTrip(ix);
    expect(d.name).toBe('amend_refs');
    expect(d.args).toMatchObject({ agencySeq: 3, reason: 3 });
    expect(d.risks[0]!.note).toContain('not an admin instruction');
  });

  test('propose_admin is critical; a deployed program id decodes when named', () => {
    const deployed = testAddress(30);
    const ix = getProposeAdminInstruction({ admin: createNoopSigner(VAULT), protocol: A, eventAuthority: B, program: deployed, key: C }, { programAddress: deployed });
    expect(roundTrip(ix).family).toBe('raw'); // not the declared ID: unknown program
    const d = roundTrip(ix, [deployed]);
    expect(d.name).toBe('propose_admin');
    expect(d.args).toEqual({ key: C });
    expect(d.risks[0]!.level).toBe('critical');
  });

  test('trailing data or an unknown discriminator is raw and fatal (never pinnable)', () => {
    const ix = getProposeAdminInstruction({ admin: createNoopSigner(VAULT), protocol: A, eventAuthority: B, program: MUTAV_PROGRAM_ADDRESS, key: C });
    const extra = roundTrip({ ...ix, data: new Uint8Array([...ix.data, 0]) });
    expect(extra.family).toBe('raw');
    expect(extra.error).toContain('trailing');
    expect(extra.fatal).toContain('malformed instruction for a known program');
    expect(extra.unknownTag).toBeUndefined();
    const unknown = roundTrip({ ...ix, data: new Uint8Array(16) });
    expect(unknown.family).toBe('raw');
    expect(unknown.fatal).toContain('malformed instruction for a known program');
  });
});

describe('BPF Loader Upgradeable', () => {
  test('ExtendProgramChecked and Upgrade with named accounts', async () => {
    const ixs = await composeUpgrade({ programId: A, buffer: B, vault: VAULT, spill: VAULT, soLen: 2000, programDataLen: 45 + 1000 });
    const [ext, up] = ixs.map((ix) => roundTrip(ix));
    expect(ext!.name).toBe('ExtendProgramChecked');
    expect(ext!.args).toEqual({ additionalBytes: 1000 });
    expect(ext!.accounts.map((a) => a.name)).toEqual(['programData', 'program', 'authority', 'systemProgram', 'payer']);
    expect(up!.name).toBe('Upgrade');
    expect(up!.accounts.find((a) => a.name === 'buffer')!.address).toBe(B);
    expect(up!.accounts.find((a) => a.name === 'authority')!.address).toBe(VAULT);
    expect(up!.risks[0]!.level).toBe('critical');
  });

  test('SetAuthority and SetAuthorityChecked are critical; Close names its optional accounts', () => {
    const set = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [w(A), { address: VAULT, role: AccountRole.READONLY_SIGNER }, ro(C)], data: new Uint8Array(le(4, 4)) });
    expect(set.name).toBe('SetAuthority');
    expect(set.accounts.map((a) => a.name)).toEqual(['account', 'currentAuthority', 'newAuthority']);
    expect(set.risks[0]!.level).toBe('critical');
    const checked = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [w(A), { address: VAULT, role: AccountRole.READONLY_SIGNER }, { address: C, role: AccountRole.READONLY_SIGNER }], data: new Uint8Array(le(7, 4)) });
    expect(checked.name).toBe('SetAuthorityChecked');
    const close = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [w(A), w(B)], data: new Uint8Array(le(5, 4)) });
    expect(close.name).toBe('Close');
    expect(close.accounts.map((a) => a.name)).toEqual(['account', 'recipient']);
  });

  test('Write reports offset, length and a hash of the bytes', () => {
    const d = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [w(A), { address: VAULT, role: AccountRole.READONLY_SIGNER }], data: new Uint8Array([...le(1, 4), ...le(16, 4), ...le(3, 8), 1, 2, 3]) });
    expect(d.name).toBe('Write');
    expect(d.args).toMatchObject({ offset: 16, length: 3 });
  });

  test('an unknown tag, short accounts or a trailing byte is raw and fatal', async () => {
    const tag = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [], data: new Uint8Array(le(42, 4)) });
    expect(tag.family).toBe('raw');
    expect(tag.fatal).toContain('malformed instruction for a known program');
    expect(tag.unknownTag).toBeUndefined();
    const short = roundTrip({ programAddress: BPF_LOADER_UPGRADEABLE, accounts: [w(A)], data: new Uint8Array(le(3, 4)) });
    expect(short.error).toContain('at least 7');
    expect(short.fatal).toBeDefined();
    // bincode allow_trailing_bytes: the runtime runs this as a plain Upgrade.
    const up = (await composeUpgrade({ programId: A, buffer: B, vault: VAULT, spill: VAULT, soLen: 100, programDataLen: 145 })).find((ix) => ix.data![0] === 3);
    const padded = roundTrip({ ...up!, data: new Uint8Array([...up!.data!, 0]) });
    expect(padded.family).toBe('raw');
    expect(padded.fatal).toContain('malformed instruction for a known program');
  });
});

describe('System', () => {
  test('Transfer with lamports', () => {
    const d = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [ws(VAULT), w(A)], data: new Uint8Array([...le(2, 4), ...le(1_000_000_000n, 8)]) });
    expect(d).toMatchObject({ family: 'system', name: 'Transfer', args: { lamports: '1000000000' } });
    expect(d.fatal).toBeUndefined();
  });
  test('CreateAccount names its owner', () => {
    const d = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [ws(VAULT), { address: A, role: AccountRole.WRITABLE_SIGNER }], data: new Uint8Array([...le(0, 4), ...le(1, 8), ...le(165, 8), ...getAddressEncoder().encode(TOKEN_PROGRAM)]) });
    expect(d.args).toEqual({ lamports: '1', space: '165', owner: TOKEN_PROGRAM });
  });
  test.each([
    ['AdvanceNonceAccount', [...le(4, 4)], 3],
    ['WithdrawNonceAccount', [...le(5, 4), ...le(1, 8)], 5],
    ['InitializeNonceAccount', [...le(6, 4), ...getAddressEncoder().encode(VAULT)], 3],
    ['AuthorizeNonceAccount', [...le(7, 4), ...getAddressEncoder().encode(VAULT)], 2],
    ['UpgradeNonceAccount', [...le(12, 4)], 1],
  ])('%s is fatal', (name, data, n) => {
    const accounts = [w(A), ro(B), ws(VAULT), ro(C), ro(testAddress(9))].slice(0, n as number);
    const d = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts, data: new Uint8Array(data as number[]) });
    expect(d.name).toBe(name as string);
    expect(d.fatal).toContain('durable nonce');
  });
  test('a decoded kind with a trailing byte is fatal; an undecoded kind is raw and pinnable', () => {
    const padded = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [ws(VAULT), w(A)], data: new Uint8Array([...le(2, 4), ...le(1, 8), 0]) });
    expect(padded.family).toBe('raw');
    expect(padded.fatal).toContain('malformed instruction for a known program');
    // CreateAccountWithSeed (3) is not decoded.
    const seed = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [ws(VAULT), w(A)], data: new Uint8Array([...le(3, 4), 1, 2, 3]) });
    expect(seed).toMatchObject({ family: 'raw', unknownTag: true });
    expect(seed.fatal).toBeUndefined();
    const mint = roundTrip({ programAddress: TOKEN_PROGRAM, accounts: [w(A)], data: new Uint8Array([0, 6]) });
    expect(mint).toMatchObject({ family: 'raw', unknownTag: true });
    expect(roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [], data: new Uint8Array([2, 0]) }).fatal).toBeDefined(); // tag unreadable
  });
  test('a nonce instruction stays fatal when its accounts do not decode', () => {
    const d = roundTrip({ programAddress: SYSTEM_PROGRAM, accounts: [], data: new Uint8Array(le(4, 4)) });
    expect(d.family).toBe('raw');
    expect(d.fatal).toContain('durable nonce');
  });
});

describe('SPL Token, Token-2022, ATA, Compute Budget', () => {
  test('TransferChecked on both token programs', () => {
    for (const p of [TOKEN_PROGRAM, TOKEN_2022_PROGRAM]) {
      const d = roundTrip({ programAddress: p, accounts: [w(A), ro(B), w(C), { address: VAULT, role: AccountRole.READONLY_SIGNER }], data: new Uint8Array([12, ...le(250, 8), 6]) });
      expect(d).toMatchObject({ name: 'TransferChecked', args: { amount: '250', decimals: 6 } });
      expect(d.accounts.map((a) => a.name)).toEqual(['source', 'mint', 'destination', 'authority']);
    }
  });
  test('Approve and SetAuthority are critical', () => {
    expect(roundTrip({ programAddress: TOKEN_PROGRAM, accounts: [w(A), ro(B), ws(VAULT)], data: new Uint8Array([4, ...le(1, 8)]) }).risks[0]!.level).toBe('critical');
    const s = roundTrip({ programAddress: TOKEN_PROGRAM, accounts: [w(A), ws(VAULT)], data: new Uint8Array([6, 2, 1, ...getAddressEncoder().encode(B)]) });
    expect(s.args).toEqual({ authorityType: 'AccountOwner', newAuthority: B });
    const none = roundTrip({ programAddress: TOKEN_PROGRAM, accounts: [w(A), ws(VAULT)], data: new Uint8Array([6, 3, 0]) });
    expect(none.args).toEqual({ authorityType: 'CloseAccount', newAuthority: null });
  });
  test('ATA Create (empty data) and CreateIdempotent', () => {
    const accounts = [ws(VAULT), w(A), ro(B), ro(C), ro(SYSTEM_PROGRAM), ro(TOKEN_PROGRAM)];
    expect(roundTrip({ programAddress: ASSOCIATED_TOKEN_PROGRAM, accounts, data: new Uint8Array() }).name).toBe('Create');
    const d = roundTrip({ programAddress: ASSOCIATED_TOKEN_PROGRAM, accounts, data: new Uint8Array([1]) });
    expect(d.name).toBe('CreateIdempotent');
    expect(d.accounts[0]).toMatchObject({ name: 'payer', address: VAULT });
  });
  test('Compute Budget', () => {
    expect(roundTrip({ programAddress: COMPUTE_BUDGET_PROGRAM, data: new Uint8Array([2, ...le(400_000, 4)]) })).toMatchObject({ name: 'SetComputeUnitLimit', args: { units: 400000 } });
    expect(roundTrip({ programAddress: COMPUTE_BUDGET_PROGRAM, data: new Uint8Array([3, ...le(5, 8)]) }).args).toEqual({ microLamports: '5' });
    const short = roundTrip({ programAddress: COMPUTE_BUDGET_PROGRAM, data: new Uint8Array([2, 1]) });
    expect(short.family).toBe('raw');
    expect(short.fatal).toBeDefined();
  });
});

describe('raw', () => {
  test('an unknown program is raw with its data hash and every account', () => {
    const d = roundTrip({ programAddress: testAddress(50), accounts: [w(A), ws(VAULT)], data: new Uint8Array([1, 2, 3]) });
    expect(d.family).toBe('raw');
    expect(d.dataSha256).toBe('039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81');
    expect(d.accounts.map((a) => [a.address, a.signer, a.writable])).toEqual([
      [A, false, true],
      [VAULT, true, true],
    ]);
  });
  test('an account from an address lookup table is raw', () => {
    const ix: ResolvedInstruction = { programId: SYSTEM_PROGRAM, accounts: [null], data: new Uint8Array(le(2, 4)) };
    expect(decodeInstruction(ix).error).toContain('address lookup table');
  });
});
