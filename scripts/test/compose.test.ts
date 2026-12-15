import { describe, expect, test } from 'bun:test';
import { AccountRole, address, createNoopSigner, type Address, type Instruction, type ReadonlyUint8Array } from '@solana/kit';
import {
  ACCEPT_OPERATOR_DISCRIMINATOR,
  ACCEPT_ROLE_DISCRIMINATOR,
  CANCEL_PENDING_OPERATOR_DISCRIMINATOR,
  getCancelPendingInstructionDataDecoder,
  getProposeOperatorInstructionDataDecoder,
  getSetGuardiansInstructionDataDecoder,
  getProposeConfigChangeInstructionDataDecoder,
  getSetProtocolConfigInstructionDataDecoder,
  getSetReserveConfigInstructionDataDecoder,
  getProposeDestinationInstructionDataDecoder,
  getActivatePendingDestinationInstructionDataDecoder,
  CANCEL_PENDING_DESTINATION_DISCRIMINATOR,
  PROPOSE_OPERATOR_DISCRIMINATOR,
  REFRESH_DISCRIMINATOR,
  PROPOSE_CONFIG_CHANGE_DISCRIMINATOR,
  SET_PROTOCOL_CONFIG_DISCRIMINATOR,
  SET_RESERVE_CONFIG_DISCRIMINATOR,
  getProposeRoleInstructionDataDecoder,
  externalSlotPda,
  operatorKeyPda,
  reservePda,
  type ExternalSlot,
  type PendingParam,
  type ProtocolConfig,
  type ReserveConfig,
} from '../../clients/js/src';
import { blankConfig } from '../../clients/js/test/fakes';
import {
  composeAcceptAdmin,
  composeAcceptRole,
  composeProposeAdmin,
  composeProposeRoles,
  composeRoleChanges,
  composeConfigLoosenings,
  composeSetCaps,
  composeSetGuardians,
  composeSetNewCoverBudget,
  acceptAdminRefusal,
  composeActivateConfigChange,
  composeActivateDestinations,
  composeCancelConfigChange,
  composeDestinationChanges,
  DEST_CUSTODY,
  DEST_PAYMENTS,
  DEST_RENT_COLLECTOR,
  sandboxCaps,
  ROLE_ADMIN,
  ROLE_OPERATOR,
  ROLE_PAUSER,
  SANDBOX_MAX_REQUEST,
  SANDBOX_MAX_TVL,
  type Chain,
} from '../devnet/lib/compose';
import { parseConfig } from '../devnet/lib/config';
import { rolesTitle } from '../devnet/roles';
import { blankProtocol, filled, testAddress } from './fixtures';

const DEFAULT = address('11111111111111111111111111111111');
const cfg = parseConfig(filled());
const admin = createNoopSigner(cfg.admin);
const NOW = 1_000_000n;

type Flat = Partial<{
  admin: Address;
  pendingAdmin: Address;
  pendingAdminExpiresAt: bigint;
  operator: Address;
  pauser: Address;
  pendingOperator: Address;
  pendingOperatorExpiresAt: bigint;
  pendingPauser: Address;
  pendingPauserExpiresAt: bigint;
  guardians: Address[];
}>;

/** The chain with other operator / pauser keys than the file, nothing pending. */
const chain = (o: Flat = {}): Chain => {
  const f = {
    admin: cfg.admin,
    pendingAdmin: DEFAULT,
    pendingAdminExpiresAt: 0n,
    operator: testAddress(200),
    pauser: testAddress(201),
    pendingOperator: DEFAULT,
    pendingOperatorExpiresAt: 0n,
    pendingPauser: DEFAULT,
    pendingPauserExpiresAt: 0n,
    guardians: [DEFAULT, DEFAULT, DEFAULT],
    ...o,
  };
  const protocol: ProtocolConfig = {
    ...blankProtocol(),
    admin: f.admin,
    pendingAdmin: f.pendingAdmin,
    pendingAdminExpiresAt: f.pendingAdminExpiresAt,
    pauser: f.pauser,
    pendingPauser: f.pendingPauser,
    pendingPauserExpiresAt: f.pendingPauserExpiresAt,
    guardians: f.guardians,
    reserveCount: 1,
  };
  const reserve: ReserveConfig = {
    ...blankConfig(),
    operator: f.operator,
    pendingOperator: f.pendingOperator,
    pendingOperatorExpiresAt: f.pendingOperatorExpiresAt,
    treasuryAccount: testAddress(202),
    paymentsAccount: testAddress(203),
  };
  return { protocol, reserve };
};

const disc = (ix: Instruction) => Buffer.from(ix.data!.subarray(0, 8)).toString('hex');
const is = (ix: Instruction, d: ReadonlyUint8Array) => disc(ix) === Buffer.from(d).toString('hex');

const kinds = (ixs: readonly Instruction[]) =>
  ixs.map((ix) => {
    if (is(ix, PROPOSE_OPERATOR_DISCRIMINATOR)) return `propose:${ROLE_OPERATOR}:${getProposeOperatorInstructionDataDecoder().decode(ix.data!).key}`;
    if (is(ix, CANCEL_PENDING_OPERATOR_DISCRIMINATOR)) return `cancel:${ROLE_OPERATOR}`;
    if (is(ix, PROPOSE_CONFIG_CHANGE_DISCRIMINATOR)) {
      const [p] = getProposeConfigChangeInstructionDataDecoder().decode(ix.data!).params;
      return p?.__kind === 'RevokePauser' ? `revoke:${p.old}` : `config:${p?.__kind}`;
    }
    try {
      const d = getProposeRoleInstructionDataDecoder().decode(ix.data!);
      return `propose:${d.role}:${d.key}`;
    } catch {
      return `cancel:${getCancelPendingInstructionDataDecoder().decode(ix.data!).role}`;
    }
  });

describe('composeProposeRoles', () => {
  test('nothing pending: one propose per changed role; a set pauser is revoked first, with the config delay (audit #5 NEW-P2-1)', async () => {
    const ixs = await composeProposeRoles(cfg, chain(), admin, NOW);
    expect(kinds(ixs)).toEqual([`propose:${ROLE_OPERATOR}:${cfg.operator}`, `revoke:${testAddress(201)}`]);
    const empty = await composeProposeRoles(cfg, chain({ pauser: DEFAULT }), admin, NOW);
    expect(kinds(empty)).toEqual([`propose:${ROLE_OPERATOR}:${cfg.operator}`, `propose:${ROLE_PAUSER}:${cfg.pauser}`]);
  });

  test('the requested key already pending is refused', async () => {
    const c = chain({ pendingOperator: cfg.operator as Address, pendingOperatorExpiresAt: NOW + 10n });
    await expect(composeProposeRoles(cfg, c, admin, NOW)).rejects.toThrow('awaiting its accept');
  });

  test('another unexpired pending key is cancelled first, in the same proposal', async () => {
    const c = chain({ pauser: DEFAULT, pendingPauser: testAddress(210), pendingPauserExpiresAt: NOW });
    const ixs = await composeProposeRoles(cfg, c, admin, NOW);
    expect(kinds(ixs)).toEqual([
      `propose:${ROLE_OPERATOR}:${cfg.operator}`,
      `cancel:${ROLE_PAUSER}`,
      `propose:${ROLE_PAUSER}:${cfg.pauser}`,
    ]);
  });

  test('an expired pending key is simply replaced', async () => {
    const c = chain({
      pendingOperator: cfg.operator as Address,
      pendingOperatorExpiresAt: NOW - 1n,
      pauser: DEFAULT,
      pendingPauser: testAddress(210),
      pendingPauserExpiresAt: NOW - 1n,
    });
    const ixs = await composeProposeRoles(cfg, c, admin, NOW);
    expect(kinds(ixs)).toEqual([`propose:${ROLE_OPERATOR}:${cfg.operator}`, `propose:${ROLE_PAUSER}:${cfg.pauser}`]);
  });
});

describe('composeProposeRoles: stray pending handovers', () => {
  const matching = (o: Flat = {}) => chain({ operator: cfg.operator, pauser: cfg.pauser, ...o });

  test('roles that match with nothing pending: empty', async () => {
    expect(await composeProposeRoles(cfg, matching(), admin, NOW)).toEqual([]);
  });

  test('a matching key with a live or expired pending slot gets cancel_pending', async () => {
    const c = matching({
      pendingOperator: testAddress(211),
      pendingOperatorExpiresAt: NOW + 10n,
      pendingPauser: testAddress(212),
      pendingPauserExpiresAt: NOW - 10n,
    });
    expect(kinds(await composeProposeRoles(cfg, c, admin, NOW))).toEqual([`cancel:${ROLE_OPERATOR}`, `cancel:${ROLE_PAUSER}`]);
  });

  test('a pending admin the config does not name is refused without --cancel-admin (live or expired)', async () => {
    const live = matching({ pendingAdmin: testAddress(213), pendingAdminExpiresAt: NOW + 10n });
    await expect(composeProposeRoles(cfg, live, admin, NOW)).rejects.toThrow('--cancel-admin');
    await expect(composeProposeRoles(cfg, live, admin, NOW)).rejects.toThrow('in flight');
    const expired = matching({ pendingAdmin: testAddress(213), pendingAdminExpiresAt: NOW - 10n });
    await expect(composeProposeRoles(cfg, expired, admin, NOW)).rejects.toThrow('expired');
  });

  test('with cancelAdmin the pending admin is cancelled and named', async () => {
    const c = matching({ pendingAdmin: testAddress(213), pendingAdminExpiresAt: NOW + 10n, pendingPauser: testAddress(212) });
    const r = await composeRoleChanges(cfg, c, admin, NOW, { cancelAdmin: true });
    expect(kinds(r.instructions)).toEqual([`cancel:${ROLE_PAUSER}`, `cancel:${ROLE_ADMIN}`]);
    expect(r.cancelled).toEqual(['pauser', 'admin']);
    expect(rolesTitle(cfg, r.cancelled)).toContain('cancel_pending: pauser, admin');
    expect(rolesTitle(cfg, [])).not.toContain('cancel_pending');
  });

  test('a pending admin the config names as nextAdmin is kept', async () => {
    const c = matching({ pendingAdmin: testAddress(213), pendingAdminExpiresAt: NOW + 10n });
    expect(await composeProposeRoles({ ...cfg, nextAdmin: testAddress(213) }, c, admin, NOW)).toEqual([]);
  });

  test('a chain admin other than the config is refused', async () => {
    await expect(composeProposeRoles(cfg, matching({ admin: testAddress(214) }), admin, NOW)).rejects.toThrow('propose_admin');
  });
});

describe('guardians', () => {
  const onChain = (guardians: Address[]) => chain({ guardians }).protocol;
  test('the same set on-chain (any slot order): nothing to propose', async () => {
    const g = [testAddress(220), testAddress(221)];
    expect(await composeSetGuardians({ ...cfg, guardians: g }, onChain([DEFAULT, g[1]!, g[0]!]), admin)).toEqual([]);
    expect(await composeSetGuardians(cfg, onChain([DEFAULT, DEFAULT, DEFAULT]), admin)).toEqual([]);
  });
  const proposed = (ix: Instruction) => getProposeConfigChangeInstructionDataDecoder().decode(ix.data!).params;
  test('filling empty slots: set_guardians with all three slots, padded with the default key', async () => {
    const ixs = await composeSetGuardians({ ...cfg, guardians: [testAddress(220), testAddress(221)] }, onChain([testAddress(220), DEFAULT, DEFAULT]), admin);
    expect(ixs).toHaveLength(1);
    expect(getSetGuardiansInstructionDataDecoder().decode(ixs[0]!.data!).guardians).toEqual([testAddress(220), testAddress(221), DEFAULT]);
  });
  test('replacing a set guardian is proposed with the config delay (audit #5 NEW-P2-1)', async () => {
    const ixs = await composeSetGuardians({ ...cfg, guardians: [testAddress(220), testAddress(221)] }, onChain([testAddress(222), DEFAULT, DEFAULT]), admin);
    expect(ixs).toHaveLength(2);
    expect(getSetGuardiansInstructionDataDecoder().decode(ixs[0]!.data!).guardians).toEqual([testAddress(222), testAddress(221), DEFAULT]);
    expect(proposed(ixs[1]!)).toEqual([{ __kind: 'Guardian', slot: 0, key: testAddress(220), old: testAddress(222) }]);
  });
  test('no guardians in the config proposes clearing the set ones; moving a guardian waits too', async () => {
    const ixs = await composeSetGuardians(cfg, onChain([testAddress(222), DEFAULT, DEFAULT]), admin);
    expect(ixs).toHaveLength(1);
    expect(proposed(ixs[0]!)).toEqual([{ __kind: 'Guardian', slot: 0, key: DEFAULT, old: testAddress(222) }]);
    const moved = await composeSetGuardians({ ...cfg, guardians: [testAddress(223), testAddress(222)] }, onChain([testAddress(222), DEFAULT, DEFAULT]), admin);
    expect(moved).toHaveLength(1);
    // One vetoer change per proposal (audit #5 R5P-1): the replacement first; slot 1 is filled on the next run.
    expect(proposed(moved[0]!)).toEqual([{ __kind: 'Guardian', slot: 0, key: testAddress(223), old: testAddress(222) }]);
  });
  test('the config refuses more than 3, duplicates, the default key and role keys', () => {
    const g = (guardians: unknown) => () => parseConfig({ ...filled(), guardians });
    expect(g([testAddress(1), testAddress(2), testAddress(3), testAddress(4)])).toThrow('at most 3');
    expect(g([testAddress(1), testAddress(1)])).toThrow('distinct');
    expect(g([DEFAULT])).toThrow('default key');
    expect(g([cfg.operator])).toThrow('admin, operator or pauser');
    expect(parseConfig({ ...filled(), guardians: [testAddress(230)] }).guardians).toEqual([testAddress(230)]);
  });
  test('the title names set_guardians', () => {
    expect(rolesTitle(cfg, [], true)).toContain('set_guardians');
  });
});

describe('nextAdmin in the config', () => {
  test('is optional and parsed as an address', () => {
    expect(cfg.nextAdmin).toBeUndefined();
    expect(parseConfig({ ...filled(), nextAdmin: testAddress(215) }).nextAdmin).toBe(testAddress(215));
    expect(() => parseConfig({ ...filled(), nextAdmin: 'nope' })).toThrow('nextAdmin');
  });
});

describe('composeAcceptRole', () => {
  test('the operator accepts with accept_operator, checked against the money accounts; the pauser with accept_role', async () => {
    const op = await composeAcceptRole(cfg, chain().reserve, ROLE_OPERATOR, createNoopSigner(cfg.operator));
    expect(is(op, ACCEPT_OPERATOR_DISCRIMINATOR)).toBe(true);
    const names = op.accounts!.map((m) => m.address);
    expect(names).toContain(testAddress(202));
    expect(names).toContain(testAddress(203));
    const pa = await composeAcceptRole(cfg, chain().reserve, ROLE_PAUSER, createNoopSigner(cfg.pauser));
    expect(is(pa, ACCEPT_ROLE_DISCRIMINATOR)).toBe(true);
    await expect(composeAcceptRole(cfg, chain().reserve, ROLE_ADMIN, createNoopSigner(cfg.pauser))).rejects.toThrow('accept_admin');
  });
});

describe('protocol-role instructions carry the new keys\' operator markers (audit #5 AV-P2-2)', () => {
  const tail = async (ix: Instruction, keys: Address[]) => {
    const want = await Promise.all(keys.map((k) => operatorKeyPda(k, { programAddress: cfg.programId })));
    expect(ix.accounts!.slice(-keys.length).map((m) => m.address)).toEqual(want);
  };
  test('propose_role(PAUSER), accept_role, set_guardians, propose_admin, accept_admin', async () => {
    const proposed = await composeProposeRoles({ ...cfg, operator: testAddress(200) }, chain({ pauser: DEFAULT }), admin, NOW);
    expect(proposed).toHaveLength(1);
    await tail(proposed[0]!, [cfg.pauser]);
    await tail(await composeAcceptRole(cfg, chain().reserve, ROLE_PAUSER, createNoopSigner(cfg.pauser)), [cfg.pauser]);
    const g = await composeSetGuardians({ ...cfg, guardians: [testAddress(220)] }, chain().protocol, admin);
    await tail(g[0]!, [testAddress(220)]);
    await tail(await composeProposeAdmin(cfg, testAddress(230), admin), [testAddress(230)]);
    await tail(await composeAcceptAdmin(cfg, createNoopSigner(testAddress(230))), [testAddress(230)]);
  });
});

describe('composeSetCaps', () => {
  /** The chain a correct deploy from `f` leaves. */
  const onChain = (f = cfg): Chain => {
    const c = chain();
    c.protocol = { ...c.protocol, feeTakeBps: f.feeTakeBps, minCoverageRatioBps: f.minCoverageRatioBps, maxCoverAdjustBpsCeiling: f.maxCoverAdjustBpsCeiling };
    c.reserve = {
      ...c.reserve,
      coverageRatioBps: f.coverageRatioBps,
      settleGraceSecs: f.settleGraceSecs,
      mutavCapitalWallet: f.mutavCapitalWallet,
      caps: { ...c.reserve.caps, ...f.caps, stressBuffer: f.caps.stressBuffer ?? 0n, maxQueueWaitSecs: f.caps.maxQueueWaitSecs ?? 0n, maxReinstateAge: f.caps.maxReinstateAge ?? 0n },
    };
    return c;
  };
  const names = (ixs: readonly Instruction[]) =>
    ixs.map((ix) =>
      is(ix, SET_RESERVE_CONFIG_DISCRIMINATOR)
        ? 'set_reserve_config'
        : is(ix, REFRESH_DISCRIMINATOR)
          ? 'refresh'
          : is(ix, SET_PROTOCOL_CONFIG_DISCRIMINATOR)
            ? 'set_protocol_config'
            : is(ix, PROPOSE_CONFIG_CHANGE_DISCRIMINATOR)
              ? 'propose_config_change'
              : disc(ix),
    );

  test('a chain that matches: nothing', async () => {
    expect(await composeSetCaps(cfg, onChain(), admin)).toEqual([]);
  });

  test('a carve missing from the file keeps the chain value', async () => {
    const raw = filled();
    delete raw.caps.stressBuffer;
    delete raw.caps.maxQueueWaitSecs;
    delete raw.caps.maxReinstateAge;
    const f = parseConfig(raw);
    const c = onChain(f);
    c.reserve.caps = { ...c.reserve.caps, stressBuffer: 7n, maxQueueWaitSecs: 8n, maxReinstateAge: 9n };
    expect(await composeSetCaps(f, c, admin)).toEqual([]);
  });

  test('a change that needs a refresh is wrapped: refresh, set_reserve_config, refresh', async () => {
    const ixs = await composeSetCaps({ ...cfg, coverageRatioBps: cfg.coverageRatioBps + 100 }, onChain(), admin);
    expect(names(ixs)).toEqual(['refresh', 'set_reserve_config', 'refresh']);
  });

  test('refresh takes the external slot on a reserve with one (ADR 0043)', async () => {
    const c = onChain();
    const ixs = await composeSetCaps({ ...cfg, coverageRatioBps: cfg.coverageRatioBps + 100 }, { ...c, reserve: { ...c.reserve, adapterCount: 1 } }, admin);
    const o = { programAddress: cfg.programId };
    const slot = { address: await externalSlotPda(await reservePda(cfg.reserveIndex, o), o), role: AccountRole.READONLY };
    for (const refresh of [ixs[0]!, ixs[2]!]) expect(refresh.accounts!.at(-1)).toEqual(slot);
    expect(ixs[1]!.accounts).not.toContainEqual(slot);
  });

  test('a change that needs none is set_reserve_config alone', async () => {
    const ixs = await composeSetCaps({ ...cfg, caps: { ...cfg.caps, maxTvl: cfg.caps.maxTvl - 1n } }, onChain(), admin);
    expect(names(ixs)).toEqual(['set_reserve_config']);
  });

  test('the fee take, floor and ceiling go to set_protocol_config first', async () => {
    const ixs = await composeSetCaps({ ...cfg, feeTakeBps: 1_500, maxCoverAdjustBpsCeiling: 4_000, caps: { ...cfg.caps, maxTvl: cfg.caps.maxTvl - 1n } }, onChain(), admin);
    expect(names(ixs)).toEqual(['set_protocol_config', 'set_reserve_config']);
    expect(getSetProtocolConfigInstructionDataDecoder().decode(ixs[0]!.data!).params).toEqual([
      { __kind: 'FeeTakeBps', fields: [1_500] },
      { __kind: 'MaxCoverAdjustBpsCeiling', fields: [4_000] },
    ]);
  });

  test('out of the sandbox: every sandbox cap is raised to the file in one bundle', async () => {
    const c = onChain();
    c.reserve.caps = { ...c.reserve.caps, ...sandboxCaps(cfg) };
    const ixs = await composeSetCaps(cfg, c, admin);
    expect(names(ixs)).toEqual(['refresh', 'set_reserve_config', 'refresh']);
    // Raising them is a loosening (ADR 0038 d7): proposed, activated after the delay.
    const loose = await composeConfigLoosenings(cfg, c, admin);
    expect(names(loose)).toEqual(['propose_config_change']);
  });

  test('the new-cover budget (ADR 0038 d2): lowered at once, raised through a proposal (d7)', async () => {
    const lower = { ...cfg, caps: { ...cfg.caps, maxNewCoverPerPeriod: cfg.caps.maxNewCoverPerPeriod - 1n } };
    const set = await composeSetCaps(lower, onChain(), admin);
    expect(names(set)).toEqual(['set_reserve_config']);
    expect(getSetReserveConfigInstructionDataDecoder().decode(set[0]!.data!).params).toEqual([{ __kind: 'MaxNewCoverPerPeriod', fields: [lower.caps.maxNewCoverPerPeriod] }]);
    const raise = { ...cfg, caps: { ...cfg.caps, maxNewCoverPerPeriod: cfg.caps.maxNewCoverPerPeriod + 1n } };
    expect(await composeSetCaps(raise, onChain(), admin)).toEqual([]);
    expect(names(await composeConfigLoosenings(raise, onChain(), admin))).toEqual(['propose_config_change']);
    // Turning it off is a loosening too.
    const off = { ...cfg, caps: { ...cfg.caps, maxNewCoverPerPeriod: 0n } };
    expect(await composeSetCaps(off, onChain(), admin)).toEqual([]);
  });

  test('loosenings are proposed, never set at once (ADR 0038 d7)', async () => {
    const f = { ...cfg, feeTakeBps: cfg.feeTakeBps + 1, settleGraceSecs: cfg.settleGraceSecs + 1n, caps: { ...cfg.caps, maxTvl: cfg.caps.maxTvl + 1n } };
    expect(await composeSetCaps(f, onChain(), admin)).toEqual([]);
    expect(names(await composeConfigLoosenings(f, onChain(), admin))).toEqual(['propose_config_change', 'propose_config_change']);
  });
});

describe('composeSetNewCoverBudget (ADR 0038 d2)', () => {
  test('sets the file budget after init_reserve; nothing when the file sets 0 (off)', async () => {
    expect(cfg.caps.maxNewCoverPerPeriod).toBe(1_350_000n * 1_000_000n);
    const ixs = await composeSetNewCoverBudget(cfg, admin);
    expect(ixs.length).toBe(1);
    expect(getSetReserveConfigInstructionDataDecoder().decode(ixs[0]!.data!).params).toEqual([{ __kind: 'MaxNewCoverPerPeriod', fields: [cfg.caps.maxNewCoverPerPeriod] }]);
    expect(await composeSetNewCoverBudget({ ...cfg, caps: { ...cfg.caps, maxNewCoverPerPeriod: 0n } }, admin)).toEqual([]);
  });
});

describe('sandboxCaps (plan D6)', () => {
  test('caps max_tvl, max_request and the stress buffer at the sandbox limits, keeps the rest', () => {
    const s = sandboxCaps(cfg);
    expect(s.maxTvl).toBe(SANDBOX_MAX_TVL);
    expect(s.maxRequest).toBe(SANDBOX_MAX_REQUEST);
    expect(s.minRequest <= s.maxRequest).toBe(true);
    expect(s.stressBuffer <= s.maxTvl).toBe(true);
    expect(s.maxCoverPerGuarantee).toBe(cfg.caps.maxCoverPerGuarantee);
    expect(s.maxQueueWaitSecs).toBe(0n);
    // Not an init_reserve field: set unclamped by composeSetNewCoverBudget.
    expect(s).not.toHaveProperty('maxNewCoverPerPeriod');
  });
});

describe('destinations (ADR 0034 §7)', () => {
  /** The chain holding the file's destinations. */
  const at = (): Chain => {
    const c = chain();
    c.reserve = { ...c.reserve, paymentsAccount: cfg.paymentsAccount, treasuryAccount: cfg.treasuryAccount };
    c.protocol = { ...c.protocol, rentCollector: cfg.rentCollector, complianceAccount: cfg.complianceAccount! };
    return c;
  };
  test('the file matches: nothing to propose', async () => {
    expect((await composeDestinationChanges(cfg, at(), admin, NOW)).instructions).toEqual([]);
  });
  test('a different account is proposed; one already pending for it waits', async () => {
    const c = at();
    c.reserve.paymentsAccount = testAddress(240);
    const r = await composeDestinationChanges(cfg, c, admin, NOW);
    expect(r.instructions.map((ix) => getProposeDestinationInstructionDataDecoder().decode(ix.data!).kind)).toEqual([DEST_PAYMENTS]);
    expect(r.instructions[0]!.accounts!.map((m) => m.address)).toContain(cfg.paymentsAccount);
    c.reserve = { ...c.reserve, pendingPaymentsAccount: cfg.paymentsAccount, pendingPaymentsAt: NOW + 10n, pendingPaymentsExpiresAt: NOW + 100n };
    const w = await composeDestinationChanges(cfg, c, admin, NOW);
    expect(w.instructions).toEqual([]);
    expect(w.waiting.map((d) => d.name)).toEqual(['payments']);
  });
  test('a live pending one for another account is cancelled first; a stray one on a matching destination is cancelled', async () => {
    const c = at();
    c.protocol = { ...c.protocol, rentCollector: testAddress(241), pendingRentCollector: testAddress(242), pendingRentCollectorAt: NOW, pendingRentCollectorExpiresAt: NOW + 1n };
    c.reserve = { ...c.reserve, pendingTreasuryAccount: testAddress(243), pendingTreasuryAt: NOW, pendingTreasuryExpiresAt: NOW + 1n };
    const ixs = (await composeDestinationChanges(cfg, c, admin, NOW)).instructions;
    expect(ixs.map((ix) => (is(ix, CANCEL_PENDING_DESTINATION_DISCRIMINATOR) ? 'cancel' : 'propose'))).toEqual(['cancel', 'cancel', 'propose']);
  });
  test('activation: only the file\'s pending account, ready and not expired', async () => {
    const c = at();
    c.protocol = { ...c.protocol, rentCollector: testAddress(241), pendingRentCollector: cfg.rentCollector, pendingRentCollectorAt: NOW, pendingRentCollectorExpiresAt: NOW + 5n };
    const ok = await composeActivateDestinations(cfg, c, NOW);
    expect(ok.map((ix) => getActivatePendingDestinationInstructionDataDecoder().decode(ix.data!).kind)).toEqual([DEST_RENT_COLLECTOR]);
    expect(await composeActivateDestinations(cfg, c, NOW - 1n)).toEqual([]);
    expect(await composeActivateDestinations(cfg, c, NOW + 6n)).toEqual([]);
  });
  test('the compliance account passes the new key\'s OperatorKey marker as other_account, at propose and activate', async () => {
    const c = at();
    c.protocol = { ...c.protocol, complianceAccount: testAddress(244) };
    const marker = await operatorKeyPda(cfg.complianceAccount!, { programAddress: cfg.programId });
    const [p] = (await composeDestinationChanges(cfg, c, admin, NOW)).instructions;
    expect(p!.accounts!.slice(4, 6).map((m) => m.address)).toEqual([cfg.complianceAccount!, marker]);
    c.protocol = { ...c.protocol, pendingComplianceAccount: cfg.complianceAccount!, pendingComplianceAt: NOW, pendingComplianceExpiresAt: NOW + 5n };
    const [a] = await composeActivateDestinations(cfg, c, NOW);
    expect(a!.accounts!.slice(3, 5).map((m) => m.address)).toEqual([cfg.complianceAccount!, marker]);
  });
  test('the custody account (kind 5) is proposed, cancelled and activated with the external slot as the writable last account', async () => {
    const f = { ...cfg, custodyAccount: testAddress(245) };
    expect(composeDestinationChanges(f, at(), admin, NOW)).rejects.toThrow('no external slot');
    const slot = (o: Partial<ExternalSlot>): Chain => ({ ...at(), external: { custodyAccount: DEFAULT, pendingCustodyAccount: DEFAULT, pendingCustodyAt: 0n, pendingCustodyExpiresAt: 0n, ...o } as ExternalSlot });
    const last = { address: await slotOf(), role: AccountRole.WRITABLE };
    const [p] = (await composeDestinationChanges(f, slot({}), admin, NOW)).instructions;
    expect(getProposeDestinationInstructionDataDecoder().decode(p!.data!).kind).toBe(DEST_CUSTODY);
    expect(p!.accounts!.at(-1)).toEqual(last);
    const other = slot({ pendingCustodyAccount: testAddress(246), pendingCustodyAt: NOW, pendingCustodyExpiresAt: NOW + 5n });
    const [cancel, again] = (await composeDestinationChanges(f, other, admin, NOW)).instructions;
    expect([is(cancel!, CANCEL_PENDING_DESTINATION_DISCRIMINATOR), cancel!.accounts!.at(-1), again!.accounts!.at(-1)]).toEqual([true, last, last]);
    const [a] = await composeActivateDestinations(f, slot({ pendingCustodyAccount: f.custodyAccount, pendingCustodyAt: NOW, pendingCustodyExpiresAt: NOW + 5n }), NOW);
    expect(a!.accounts!.at(-1)).toEqual(last);
  });
});

const slotOf = async () => {
  const o = { programAddress: cfg.programId };
  return externalSlotPda(await reservePda(cfg.reserveIndex, o), o);
};

describe('a pending config change is activated and cancelled with what its params need', () => {
  const target = testAddress(247);
  const gain: PendingParam = { __kind: 'ExternalGain', amount: 5n, attestationHash: new Uint8Array(32).fill(1) };
  const plain: PendingParam = { __kind: 'Reserve', fields: [{ __kind: 'MaxTvl', fields: [1n] }] };
  const ends = (ixs: readonly Instruction[]) => ixs.map((ix) => ix.accounts!.at(-1));

  test('an external-slot param adds the slot, writable; another param adds nothing', async () => {
    const slot = { address: await slotOf(), role: AccountRole.WRITABLE };
    const activate = async (params: PendingParam[]) => (await composeActivateConfigChange(cfg, chain(), target, admin.address, params))[1]!;
    const cancel = (params: PendingParam[]) => composeCancelConfigChange(cfg, target, admin, admin.address, params);
    expect(ends([await activate([plain, gain]), await cancel([gain])])).toEqual([slot, slot]);
    for (const ix of [await activate([plain]), await cancel([plain])]) expect(ix.accounts).not.toContainEqual(slot);
  });

  test('a guardian param adds the new key\'s operator marker', async () => {
    const [, ix] = await composeActivateConfigChange(cfg, chain(), target, admin.address, [{ __kind: 'Guardian', slot: 0, key: testAddress(248), old: testAddress(249) }]);
    expect(ix!.accounts!.at(-1)!.address).toBe(await operatorKeyPda(testAddress(248), { programAddress: cfg.programId }));
  });
});

describe('acceptAdminRefusal (24 h delay)', () => {
  const p = { ...chain().protocol, pendingAdmin: testAddress(250), pendingAdminReadyAt: NOW, pendingAdminExpiresAt: NOW + 10n };
  test('only the pending key, inside its window', () => {
    expect(acceptAdminRefusal(p, testAddress(250), NOW)).toBeNull();
    expect(acceptAdminRefusal(p, testAddress(251), NOW)).toContain('pending admin is');
    expect(acceptAdminRefusal(p, testAddress(250), NOW - 1n)).toContain('opens at');
    expect(acceptAdminRefusal(p, testAddress(250), NOW + 11n)).toContain('expired');
  });
});
