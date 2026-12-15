import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { address, type Address } from '@solana/kit';
import { programData } from './fixtures';
import { checkDestinationKey, checkProgramHash, postDeployChecks } from '../devnet/lib/checks';
import { checkBuildFlavour, executableHash, isShortDelaysBuild, programDataHash, SHORT_DELAYS_MARKER } from '../devnet/lib/hash';
import { chainNow, requireShortDelaysBuild, waitUntil, type LocalRpc } from '../devnet/lib/local';
import { blankConfig } from '../../clients/js/test/fakes';
import { blankProtocol } from './fixtures';
import { programDataUpgradeAuthority, type ProtocolConfig, type ReserveConfig } from '../../clients/js/src';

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

  test('off localnet and devnet a deployed short-delays build is a failure, whatever config_delay_secs holds (#188)', () => {
    // The upgrade case: config_delay_secs stays at its 48 h, only the deployed bytes changed.
    const upgraded = new Uint8Array([...programData(VAULT), ...new TextEncoder().encode(`\x7fELF..${SHORT_DELAYS_MARKER}..`)]);
    const c = chain({ configDelaySecs: 172_800n });
    const flavour = (cluster: string, pd: Uint8Array = upgraded) => postDeployChecks(pd, c, { ...e, cluster }).filter((m) => m.includes(SHORT_DELAYS_MARKER));
    expect(flavour('mainnet')).toEqual([
      `the deployed program holds the build-flavour marker ${SHORT_DELAYS_MARKER}: a short-delays build is not allowed on mainnet, only on localnet and devnet (#188)`,
    ]);
    expect(flavour('mainnet', programData(VAULT))).toEqual([]);
    expect(flavour('devnet')).toEqual([]);
    expect(flavour('localnet')).toEqual([]);
    // No cluster given: refused, not skipped.
    expect(postDeployChecks(upgraded, c, e).filter((m) => m.includes(SHORT_DELAYS_MARKER))).toEqual([expect.stringContaining('not allowed on an unnamed cluster')]);
    expect(postDeployChecks(programData(VAULT), c, e)).toEqual([]);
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

describe('checkBuildFlavour (#188)', () => {
  const marker = new TextEncoder().encode(SHORT_DELAYS_MARKER);
  const ELF = [0x7f, 0x45, 0x4c, 0x46, 1, 2, 3];
  const shortDelays = new Uint8Array([...ELF, ...marker, 0, 9, 9, 0, 0]);
  const defaultBuild = new Uint8Array([...ELF, 0, 9, 9, 0, 0]);

  test('localnet and devnet may run a short-delays build', () => {
    for (const cluster of ['local', 'localnet', 'devnet']) expect(checkBuildFlavour(shortDelays, cluster, 'mutav.so')).toEqual([]);
  });

  test('every other cluster refuses it: an allowlist, so a cluster nobody listed is refused', () => {
    for (const cluster of ['mainnet', 'mainnet-beta', 'testnet', 'Devnet', '']) {
      expect(checkBuildFlavour(shortDelays, cluster, 'mutav.so')).toEqual([
        `mutav.so holds the build-flavour marker ${SHORT_DELAYS_MARKER}: a short-delays build is not allowed on ${cluster}, only on localnet and devnet (#188)`,
      ]);
    }
  });

  test('a default build passes on every cluster', () => {
    for (const cluster of ['local', 'localnet', 'devnet', 'mainnet', 'testnet']) expect(checkBuildFlavour(defaultBuild, cluster, 'mutav.so')).toEqual([]);
  });

  /** An RPC that serves one account's bytes for every address (`getAccountInfo`, base64). */
  const serving = (data: Uint8Array | null) =>
    ({
      getAccountInfo: () => ({
        send: async () => ({
          value: data && { data: [Buffer.from(data).toString('base64'), 'base64'], executable: false, lamports: 1n, owner: '11111111111111111111111111111111', space: BigInt(data.length) },
        }),
      }),
    }) as unknown as LocalRpc;

  test('the local harness reads the flavour from the deployed bytes, never from config_delay_secs', async () => {
    expect(isShortDelaysBuild(shortDelays)).toBe(true);
    expect(isShortDelaysBuild(defaultBuild)).toBe(false);
    await requireShortDelaysBuild(serving(shortDelays), VAULT, 'the dry run');
    await expect(requireShortDelaysBuild(serving(defaultBuild), VAULT, 'the dry run')).rejects.toThrow(
      `holds no ${SHORT_DELAYS_MARKER} marker: the dry run needs the short-delays build`,
    );
    await expect(requireShortDelaysBuild(serving(null), VAULT, 'the dry run')).rejects.toThrow('has no ProgramData account');
  });

  test('the local harness waits on the Clock sysvar (unix_timestamp at offset 32)', async () => {
    const clock = new Uint8Array(40);
    new DataView(clock.buffer).setBigInt64(32, 1_700_000_060n, true);
    expect(await chainNow(serving(clock))).toBe(1_700_000_060n);
    await waitUntil(serving(clock), 1_700_000_059n);
    await expect(waitUntil(serving(clock), 1_700_000_060n, 0)).rejects.toThrow('the validator clock did not reach 1700000060 in 0 s');
    await expect(chainNow(serving(null))).rejects.toThrow('the Clock sysvar is missing');
  });

  test('the marker is found anywhere, in a view too, and a cut marker is not one', () => {
    const padded = new Uint8Array([...new Uint8Array(45), ...shortDelays]);
    expect(checkBuildFlavour(padded.subarray(45), 'mainnet', 'x')).toHaveLength(1);
    expect(checkBuildFlavour(new Uint8Array([...marker]), 'mainnet', 'x')).toHaveLength(1);
    // A view that ends before the marker does must not read past its end.
    expect(checkBuildFlavour(padded.subarray(0, padded.length - 6), 'mainnet', 'x')).toEqual([]);
    expect(checkBuildFlavour(new Uint8Array([...marker.subarray(0, -1), 0x21]), 'mainnet', 'x')).toEqual([]);
  });

  test('the program embeds exactly this marker, only behind the short-delays feature', () => {
    const lib = readFileSync(join(import.meta.dir, '..', '..', 'programs', 'mutav', 'src', 'lib.rs'), 'utf8');
    expect(lib).toContain(
      `#[cfg(all(feature = "short-delays", not(feature = "no-entrypoint")))]\n#[used]\n#[no_mangle]\npub static MUTAV_BUILD_FLAVOUR: &str = "${SHORT_DELAYS_MARKER}\\0";\n`,
    );
    expect(lib.split('MUTAV_BUILD_FLAVOUR=')).toHaveLength(2);
  });
});
