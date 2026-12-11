import { describe, expect, test } from 'bun:test';
import { address, type Address } from '@solana/kit';
import { programData } from './fixtures';
import { checkDestinationKey, checkProgramHash, postDeployChecks, programDataUpgradeAuthority } from '../devnet/lib/checks';
import { executableHash, programDataHash } from '../devnet/lib/hash';
import { blankConfig } from '../../clients/js/test/fakes';
import { blankProtocol } from './fixtures';
import type { ProtocolConfig, ReserveConfig } from '../../clients/js/src';

const VAULT: Address = address('9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM');
const OTHER: Address = address('2JgjeWXmFMtYhbqFrBy4xR4yLTeRKt9Qs5MvVr9ZJmKz');

describe('programDataUpgradeAuthority', () => {
  test('reads the authority, or null when immutable', () => {
    expect(programDataUpgradeAuthority(programData(VAULT))).toBe(VAULT);
    expect(programDataUpgradeAuthority(programData(null))).toBeNull();
  });
  test('refuses other loader states', () => {
    const b = programData(VAULT);
    b[0] = 2; // Program, not ProgramData
    expect(() => programDataUpgradeAuthority(b)).toThrow('ProgramData');
  });
});

describe('postDeployChecks', () => {
  const D = address('11111111111111111111111111111111');
  const chain = (p: Partial<ProtocolConfig> = {}, r: Partial<ReserveConfig> = {}) => ({
    protocol: { ...blankProtocol(), admin: VAULT, ...p },
    reserve: { ...blankConfig(), ...r },
  });
  const e = { upgradeAuthority: VAULT, admin: VAULT };

  test('a fresh reserve under the vault passes', () => {
    expect(postDeployChecks(programData(VAULT), chain(), e)).toEqual([]);
  });

  test('each failure is reported', () => {
    const f = postDeployChecks(
      programData(OTHER),
      chain({ paused: 1 }, { featureFlags: 1n, disabledOps: 4, reserveAdmin: OTHER }),
      { ...e, allowlistRoot: new Uint8Array(32).fill(1) },
    ).join('\n');
    for (const s of ['upgrade authority', 'feature_flags', 'allowlist root', 'paused', 'disabled_ops', 'reserve_admin']) expect(f).toContain(s);
  });

  test('guardians must equal the config set (slot order ignored; none when empty)', () => {
    const c = (guardians: Address[]) => chain({ guardians });
    expect(postDeployChecks(programData(VAULT), c([D, OTHER, D]), { ...e, guardians: [OTHER] })).toEqual([]);
    expect(postDeployChecks(programData(VAULT), c([D, D, D]), { ...e, guardians: [] })).toEqual([]);
    expect(postDeployChecks(programData(VAULT), c([OTHER, D, D]), { ...e, guardians: [] })[0]).toContain('guardians are');
    expect(postDeployChecks(programData(VAULT), c([D, D, D]), { ...e, guardians: [OTHER] })[0]).toContain(`expected [${OTHER}]`);
  });

  test('off localnet and devnet the config delay is at least 24 h (audit #5 D-P2-1)', () => {
    const c = (configDelaySecs: bigint) => chain({ configDelaySecs });
    expect(postDeployChecks(programData(VAULT), c(60n), { ...e, cluster: 'mainnet' }).filter((m) => m.startsWith('config_delay_secs'))).toEqual([
      'config_delay_secs is 60, below 86400 on mainnet: a short-delays build or a lowered delay',
    ]);
    expect(postDeployChecks(programData(VAULT), c(86_400n), { ...e, cluster: 'mainnet' }).filter((m) => m.startsWith('config_delay_secs'))).toEqual([]);
    expect(postDeployChecks(programData(VAULT), c(60n), { ...e, cluster: 'devnet' }).filter((m) => m.startsWith('config_delay_secs'))).toEqual([]);
  });

  test('off localnet two vetoers besides the admin are set (audit #5 NEW-P2-1)', () => {
    const c = (guardians: Address[]) => chain({ guardians });
    const pauser = chain().protocol.pauser;
    expect(postDeployChecks(programData(VAULT), c([D, D, D]), { ...e, cluster: 'devnet' })).toEqual([
      `${pauser === D ? 0 : 1} vetoer${pauser === D ? 's' : ''} besides the admin (pauser and guardians): a devnet deploy needs at least 2 (set_guardians), so a removal always leaves an independent vetoer`,
    ]);
    expect(postDeployChecks(programData(VAULT), c([D, OTHER, D]), { ...e, cluster: 'devnet' })).toEqual(pauser === D ? [expect.stringContaining('1 vetoer besides')] : []);
    expect(postDeployChecks(programData(VAULT), c([D, D, D]), { ...e, cluster: 'localnet' })).toEqual([]);
  });

  test('a pending config change on either target fails (audit #5 S-R4-4)', () => {
    for (const t of ['protocol', 'reserve'] as const) {
      const c = { ...chain(), pendingConfig: { protocol: t === 'protocol', reserve: t === 'reserve' } };
      expect(postDeployChecks(programData(VAULT), c, e)).toEqual([`a ${t} config change is pending (["pending_config", ${t} config]): activate or cancel_config_change it first`]);
    }
    expect(postDeployChecks(programData(VAULT), { ...chain(), pendingConfig: { protocol: false, reserve: false } }, e)).toEqual([]);
  });

  test('any pending handover fails, live or expired', () => {
    for (const [c, label] of [
      [chain({}, { pendingOperator: OTHER }), 'pending operator'],
      [chain({ pendingPauser: OTHER }), 'pending pauser'],
      [chain({ pendingAdmin: OTHER }), 'pending admin'],
    ] as const) {
      expect(postDeployChecks(programData(VAULT), c, e)).toEqual([`${label} handover to ${OTHER}: accept or cancel_pending it first`]);
    }
  });

  test('any pending destination fails', () => {
    for (const [c, label] of [
      [chain({}, { pendingPaymentsAccount: OTHER, pendingPaymentsAt: 5n }), 'payments'],
      [chain({}, { pendingTreasuryAccount: OTHER, pendingTreasuryAt: 5n }), 'treasury'],
      [chain({ pendingRentCollector: OTHER, pendingRentCollectorAt: 5n }), 'rent collector'],
    ] as const) {
      expect(postDeployChecks(programData(VAULT), c, e)).toEqual([`pending ${label} destination ${OTHER}: activate or cancel_pending_destination it first`]);
    }
  });

  test('the sandbox flag is checked only when asked', () => {
    const sandboxed = chain({}, { statusFlags: 1 });
    expect(postDeployChecks(programData(VAULT), sandboxed, e)).toEqual([]);
    expect(postDeployChecks(programData(VAULT), sandboxed, { ...e, sandboxed: true })).toEqual([]);
    expect(postDeployChecks(programData(VAULT), sandboxed, { ...e, sandboxed: false })[0]).toContain('promote_reserve first');
    expect(postDeployChecks(programData(VAULT), chain(), { ...e, sandboxed: true })[0]).toContain('expected sandboxed');
  });
});

describe('checkProgramHash', () => {
  const ELF = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 0, 2]);
  /** ProgramData holding `program`, zero-padded like a deploy with headroom. */
  const deployed = (program: Uint8Array) => {
    const b = programData(VAULT);
    const out = new Uint8Array(45 + program.length + 32);
    out.set(b.subarray(0, 45));
    out.set(program, 45);
    return out;
  };

  test('executableHash is sha256 of the bytes with trailing zeros trimmed', () => {
    const abc = new Uint8Array([0x61, 0x62, 0x63, 0, 0, 0]);
    expect(executableHash(abc)).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
  });

  test('header stripped and trailing zeros trimmed, like solana-verify get-program-hash', () => {
    expect(programDataHash(deployed(ELF))).toBe(executableHash(ELF));
    expect(checkProgramHash(deployed(ELF), executableHash(ELF))).toEqual([]);
  });

  test('other bytecode fails', () => {
    const other = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 0, 3]);
    expect(checkProgramHash(deployed(other), executableHash(ELF))[0]).toContain('program hash is');
  });

  test('refuses an account that is not ProgramData', () => {
    const b = deployed(ELF);
    b[0] = 1;
    expect(() => checkProgramHash(b, executableHash(ELF))).toThrow('ProgramData');
  });
});

describe('checkDestinationKey (audit #5 AV-P2-4)', () => {
  const PROGRAM = address('8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9');
  const KEY = address('Vote111111111111111111111111111111111111111');
  test('an account of the program is refused; a wallet, a missing account and the default key pass', () => {
    expect(checkDestinationKey('rentCollector', KEY, { owner: PROGRAM }, PROGRAM)).toEqual([`rentCollector ${KEY} is an account of the program ${PROGRAM}`]);
    expect(checkDestinationKey('rentCollector', KEY, { owner: address('11111111111111111111111111111111') }, PROGRAM)).toEqual([]);
    expect(checkDestinationKey('rentCollector', KEY, null, PROGRAM)).toEqual([]);
    expect(checkDestinationKey('rentCollector', address('11111111111111111111111111111111'), { owner: PROGRAM }, PROGRAM)).toEqual([]);
  });
});
