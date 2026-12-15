/**
 * Post-deploy checks (plan Task 12): read-only, pure over decoded data, so
 * they run the same against a local validator, a fork or devnet.
 */
import { address, getAddressDecoder, type Address } from '@solana/kit';
import type { ProtocolConfig, ReserveConfig } from '../../../clients/js/src';
import { checkBuildFlavour, programDataHash } from './hash';
import { independentVetoersAfter, MIN_INDEPENDENT_VETOERS } from '../../release/lib/decode';

const DEFAULT_ADDRESS = address('11111111111111111111111111111111');

/**
 * The deployed bytecode is the verified build: the ProgramData program
 * bytes (header stripped, trailing zeros trimmed, as `solana-verify
 * get-program-hash` computes them) hash to `expected`.
 */
export function checkProgramHash(programData: Uint8Array, expected: string): string[] {
  const got = programDataHash(programData);
  return got === expected ? [] : [`program hash is ${got}, expected ${expected} (solana-verify get-program-hash)`];
}

/**
 * Upgrade authority from a BPF Loader Upgradeable `ProgramData` account:
 * `u32 tag (3) | u64 slot | Option<Pubkey>`. `null` means immutable.
 */
export function programDataUpgradeAuthority(data: Uint8Array): Address | null {
  const dv = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data.length < 45 || dv.getUint32(0, true) !== 3) throw new Error('not a ProgramData account');
  const tag = data[12];
  if (tag === 0) return null;
  if (tag !== 1) throw new Error('bad Option tag in ProgramData');
  return getAddressDecoder().decode(data.subarray(13, 45));
}

const TOKEN_2022_PROGRAM = 'TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb';
/** Base Mint and Account sizes; Token-2022 puts its account type byte right after an Account's 165. */
const MINT_LEN = 82;
const ACCOUNT_LEN = 165;
const ACCOUNT_TYPE_MINT = 1;

/**
 * Mint-sized: a classic SPL mint is exactly 82 bytes; a Token-2022 mint is
 * 82 bytes, or longer than 165 with account type byte 1 (Mint). A 165-byte
 * token account (or a Token-2022 account with extensions) is refused.
 */
function isMintSized(owner: Address, data: Uint8Array): boolean {
  if (data.length === MINT_LEN) return true;
  if (owner !== TOKEN_2022_PROGRAM) return false;
  return data.length > ACCOUNT_LEN && data[ACCOUNT_LEN] === ACCOUNT_TYPE_MINT;
}

/** Every cap is sized for BRS base units (6 dp); a 9-dp mint would shrink them 1000x. */
export const RESERVE_DECIMALS = 6;

/**
 * A protocol destination key (`rent_collector`, `compliance_account`) as read from the chain (audit #5
 * AV-P2-4): never an account of this program. `initialize_protocol` writes `rent_collector` unchecked, so
 * init and verify check it off-chain; `propose_destination` checks it on-chain later. The default key
 * (unset) passes.
 */
export function checkDestinationKey(label: string, key: Address, account: { owner: Address } | null, programId: Address): string[] {
  if (key === DEFAULT_ADDRESS || !account) return [];
  return account.owner === programId ? [`${label} ${key} is an account of the program ${programId}`] : [];
}

/**
 * The reserve mint as read from the chain: owned by the configured token
 * program, mint-sized, initialised, with 6 decimals. Returns the failures.
 */
export function checkReserveMint(
  account: { owner: Address; data: Uint8Array } | null,
  cfg: { reserveMint: Address; reserveTokenProgram: Address },
): string[] {
  if (!account) return [`reserve mint ${cfg.reserveMint} not found`];
  const out: string[] = [];
  if (account.owner !== cfg.reserveTokenProgram) {
    out.push(`reserve mint ${cfg.reserveMint} is owned by ${account.owner}, not reserveTokenProgram ${cfg.reserveTokenProgram}`);
  }
  // SPL Token / Token-2022 base Mint layout: decimals at 44, is_initialized at 45.
  if (!isMintSized(account.owner, account.data)) {
    return [...out, `reserve mint ${cfg.reserveMint} is not a mint (${account.data.length} bytes)`];
  }
  if (account.data[45] !== 1) out.push(`reserve mint ${cfg.reserveMint} is not initialised`);
  const decimals = account.data[44]!;
  if (decimals !== RESERVE_DECIMALS) out.push(`reserve mint ${cfg.reserveMint} has decimals ${decimals}, expected ${RESERVE_DECIMALS}`);
  return out;
}

export type Expected = {
  upgradeAuthority: Address;
  admin: Address;
  operator?: Address;
  pauser?: Address;
  allowlistRoot?: Uint8Array;
  /** The guardians the config names (none when empty); the on-chain set must match. */
  guardians?: Address[];
  /** Whether the reserve should still be in its sandbox (before `promote_reserve`). Unchecked when absent. */
  sandboxed?: boolean;
  /**
   * The config's cluster: any but localnet needs two vetoers besides the admin (audit #5 NEW-P2-1). Absent: that
   * check and the config-delay floor are skipped, but a `short-delays` program is refused (#188), so name it.
   */
  cluster?: string;
};

/** The least `config_delay_secs` a deploy off localnet and devnet may hold (24 h, the default build's floor; audit #5 D-P2-1). */
export const MAINNET_MIN_CONFIG_DELAY_SECS = 86_400n;

/** `ReserveConfig.status_flags` bit set by `init_reserve`, cleared by `promote_reserve` (ADR 0033 §7). */
export const RESERVE_SANDBOX = 1;

/** Returns the failed checks; empty means all pass. */
export function postDeployChecks(
  programData: Uint8Array,
  chain: { protocol: ProtocolConfig; reserve: ReserveConfig; pendingConfig?: { protocol: boolean; reserve: boolean } },
  e: Expected,
): string[] {
  const { protocol: p, reserve: r } = chain;
  const out: string[] = [];
  for (const t of ['protocol', 'reserve'] as const) {
    if (chain.pendingConfig?.[t]) out.push(`a ${t} config change is pending (["pending_config", ${t} config]): activate or cancel_config_change it first`);
  }
  const ua = programDataUpgradeAuthority(programData);
  if (ua !== e.upgradeAuthority) out.push(`upgrade authority is ${ua ?? 'none (immutable)'}, expected ${e.upgradeAuthority}`);
  if (r.featureFlags !== 0n) out.push(`feature_flags is ${r.featureFlags}, expected 0`);
  if (p.admin !== e.admin) out.push(`admin is ${p.admin}, expected ${e.admin}`);
  if (r.reserveAdmin !== DEFAULT_ADDRESS) {
    out.push(`reserve_admin is ${r.reserveAdmin}, expected unset (plan D5)`);
  }
  if (e.operator && r.operator !== e.operator) out.push(`operator is ${r.operator}, expected ${e.operator}`);
  if (e.pauser && p.pauser !== e.pauser) out.push(`pauser is ${p.pauser}, expected ${e.pauser}`);
  if (e.allowlistRoot) {
    const got = Buffer.from(r.investorAllowlistRoot as Uint8Array).toString('hex');
    const want = Buffer.from(e.allowlistRoot).toString('hex');
    if (got !== want) out.push(`allowlist root is ${got}, expected ${want}`);
  }
  // A pending handover or destination could change a role or a money account after the checks pass.
  for (const [role, key] of [
    ['operator', r.pendingOperator],
    ['pauser', p.pendingPauser],
    ['admin', p.pendingAdmin],
  ] as const) {
    if (key !== DEFAULT_ADDRESS) out.push(`pending ${role} handover to ${key}: accept or cancel_pending it first`);
  }
  for (const [name, key, at] of [
    ['payments', r.pendingPaymentsAccount, r.pendingPaymentsAt],
    ['treasury', r.pendingTreasuryAccount, r.pendingTreasuryAt],
    ['rent collector', p.pendingRentCollector, p.pendingRentCollectorAt],
    ['compliance account', p.pendingComplianceAccount, p.pendingComplianceAt],
  ] as const) {
    if (at !== 0n) out.push(`pending ${name} destination ${key}: activate or cancel_pending_destination it first`);
  }
  if (e.guardians) {
    const set = (xs: readonly Address[]) => xs.filter((x) => x !== DEFAULT_ADDRESS).sort();
    const got = set(p.guardians);
    const want = set(e.guardians);
    if (JSON.stringify(got) !== JSON.stringify(want)) {
      out.push(`guardians are [${got.join(', ')}], expected [${want.join(', ')}]`);
    }
  }
  // Audit #5 NEW-P2-1: a vetoer may not veto its own removal and role fills are instant, so safety needs two
  // independent vetoers besides the admin. The program cannot know the cluster: the deploy checks enforce it.
  if (e.cluster && e.cluster !== 'localnet') {
    const left = independentVetoersAfter(p, []);
    if (left.length < MIN_INDEPENDENT_VETOERS) {
      out.push(`${left.length} vetoer${left.length === 1 ? '' : 's'} besides the admin (pauser and guardians): a ${e.cluster} deploy needs at least ${MIN_INDEPENDENT_VETOERS} (set_guardians), so a removal always leaves an independent vetoer`);
    }
  }
  // Audit #5 D-P2-1: off localnet and devnet the delay setting itself must be at least 24 h. It is a setting the
  // protocol admin can change, so it does not tell the build flavour: the deployed bytes do, just below (S-R4-6, #188).
  if (e.cluster && e.cluster !== 'localnet' && e.cluster !== 'devnet' && p.configDelaySecs < MAINNET_MIN_CONFIG_DELAY_SECS) {
    out.push(`config_delay_secs is ${p.configDelaySecs}, below ${MAINNET_MIN_CONFIG_DELAY_SECS} on ${e.cluster}: a short-delays build or a lowered delay`);
  }
  // #188: an upgrade to a short-delays build leaves config_delay_secs as it was; only the deployed bytes show it.
  // Fails closed: with no cluster given, a short-delays program is refused.
  out.push(...checkBuildFlavour(programData, e.cluster ?? 'an unnamed cluster', 'the deployed program'));
  if (p.paused) out.push('protocol is paused');
  if (r.disabledOps !== 0) out.push(`disabled_ops is ${r.disabledOps}, expected 0`);
  if (e.sandboxed !== undefined) {
    const sandboxed = (r.statusFlags & RESERVE_SANDBOX) !== 0;
    if (sandboxed !== e.sandboxed) out.push(e.sandboxed ? 'reserve is out of its sandbox, expected sandboxed' : 'reserve is still in its sandbox: promote_reserve first');
  }
  return out;
}
