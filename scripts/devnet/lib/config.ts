/**
 * Deploy configuration (one JSON file per reserve and cluster). See
 * `devnet.example.json`. Values marked `<FILL: …>` are founder inputs; the
 * loader refuses any left unfilled.
 *
 * Bounds mirror the program's (`instructions/admin/mod.rs`) so a bad file
 * fails here, before a proposal is built; the program checks them again.
 */
import { readFileSync } from 'node:fs';
import { address, type Address } from '@solana/kit';
import type { CapsInputArgs } from '../../../clients/js/src';

/** A Squads v4 multisig as the deploy expects to find it on-chain. */
export type MultisigConfig = {
  multisig: Address;
  vaultIndex: number;
  /** Exactly these members, each with the vote permission. */
  members: Address[];
  /** Exactly this threshold. */
  threshold: number;
  /** The multisig's `time_lock` must be at least this. */
  timeLockFloorSecs: number;
};

/** Devnet time-lock floors (governance decision: admin 5 min, upgrade 1 h). */
export const DEVNET_TIME_LOCK_FLOORS = { admin: 300, upgrade: 3_600 } as const;

export type DeployConfig = {
  cluster: 'localnet' | 'devnet';
  programId: Address;
  reserveMint: Address;
  reserveTokenProgram: Address;
  /** Admin multisig: its vault is `ProtocolConfig.admin` (short time lock). */
  squads: MultisigConfig;
  /** Upgrade multisig: its vault is the program upgrade authority (long time lock; spec §12 Q15). */
  upgradeSquads: MultisigConfig;
  /** `ProtocolConfig.admin`: the admin multisig's vault. */
  admin: Address;
  /**
   * Optional: the key an in-flight admin handover (`propose_admin`) is meant
   * for. Any other pending admin is cancelled by roles.ts, and verify.ts
   * fails while one is pending.
   */
  nextAdmin?: Address;
  /** Program upgrade authority: the upgrade multisig's vault. */
  upgradeAuthority: Address;
  operator: Address;
  pauser: Address;
  mutavCapitalWallet: Address;
  treasuryAccount: Address;
  paymentsAccount: Address;
  /** The reserve's `reserve_index` (`init_reserve`; the pilot is 0). */
  reserveIndex: number;
  /** ISO 3166-1 alpha-2, upper case (`init_reserve`). */
  jurisdiction: string;
  coverageRatioBps: number;
  /** Protocol-wide (`ProtocolConfig.fee_take_bps`, ADR 0033). */
  feeTakeBps: number;
  /** Protocol floor under every reserve's `coverage_ratio_bps` (plan D12; 1,000). */
  minCoverageRatioBps: number;
  /** Protocol ceiling over every reserve's cover adjustment cap (plan D12; 5,000). */
  maxCoverAdjustBpsCeiling: number;
  /** `ProtocolConfig.rent_collector` (plan D29); the default key leaves reclaim off. */
  rentCollector: Address;
  /**
   * `ProtocolConfig.compliance_account` (audit #5 R5T-2): where every unsolicited return goes. Set
   * after init through `propose_destination(DEST_COMPLIANCE)`; required on devnet, optional locally.
   */
  complianceAccount?: Address;
  /** Optional: the external slot's custody token account (ADR 0043), set through `propose_destination(DEST_CUSTODY)` once the slot exists. */
  custodyAccount?: Address;
  /** `ProtocolConfig.config_delay_secs` (ADR 0038 d7); verify.ts compares it (audit #5 S-R4-4). */
  configDelaySecs: bigint;
  /** `ReserveConfig.settle_grace_secs` (plan D8; 30 days). */
  settleGraceSecs: bigint;
  caps: Omit<CapsInputArgs, 'stressBuffer' | 'maxQueueWaitSecs' | 'maxReinstateAge'> & {
    maxTvl: bigint;
    maxCoverPerGuarantee: bigint;
    maxClaimPerCall: bigint;
    /** Per 31-day window (ADR 0019). */
    maxClaimPerPeriod: bigint;
    minRequest: bigint;
    maxRequest: bigint;
    maxNavMoveBps: number;
    /**
     * New cover per 31 days (ADR 0038 d2), base units; `0` = off. Required, so a
     * deploy never starts at 0 by omission. `init_reserve` has no field for it:
     * the reserve step sets it right after (compose `composeSetNewCoverBudget`).
     */
    maxNewCoverPerPeriod: bigint;
    /** ADR 0019 carves. Absent: `init_reserve` writes 0 (off) and `caps.ts` keeps the chain's value. */
    stressBuffer?: bigint;
    maxQueueWaitSecs?: bigint;
    maxReinstateAge?: bigint;
  };
  /** Owners allowlisted for `request_deposit` / `request_redeem`. */
  allowlist: Address[];
  /**
   * Optional pause-only guardian keys (`set_guardians`, up to 3). Absent or
   * empty means no guardian: verify.ts fails on any guardian set on-chain.
   */
  guardians?: Address[];
};

const FILL = /^<FILL/;
/** `MIN_SETTLE_GRACE_SECS` / `MAX_SETTLE_GRACE_SECS` (programs/mutav/src/constants.rs). */
export const MIN_SETTLE_GRACE_SECS = 7 * 86_400;
export const MAX_SETTLE_GRACE_SECS = 365 * 86_400;
const DEFAULT_KEY = address('11111111111111111111111111111111');

function walkPlaceholders(v: unknown, path: string, out: string[]) {
  if (typeof v === 'string' && FILL.test(v)) out.push(`${path}: ${v}`);
  else if (Array.isArray(v)) v.forEach((x, i) => walkPlaceholders(x, `${path}[${i}]`, out));
  else if (v && typeof v === 'object') {
    for (const [k, x] of Object.entries(v)) if (!k.startsWith('_')) walkPlaceholders(x, path ? `${path}.${k}` : k, out);
  }
}

const big = (v: unknown, path: string) => {
  if (typeof v === 'number' && Number.isSafeInteger(v)) return BigInt(v);
  if (typeof v === 'string' && /^-?\d+$/.test(v)) return BigInt(v);
  throw new Error(`${path} must be an integer (use a string above 2^53)`);
};
const optBig = (v: unknown, path: string) => (v === undefined || v === null ? undefined : big(v, path));
const int = (v: unknown, path: string, max: number) => {
  if (typeof v !== 'number' || !Number.isInteger(v) || v < 0 || v > max) {
    throw new Error(`${path} must be an integer in [0, ${max}]`);
  }
  return v;
};
const addr = (v: unknown, path: string) => {
  if (typeof v !== 'string') throw new Error(`${path} must be an address`);
  try {
    return address(v);
  } catch {
    throw new Error(`${path} is not a valid address: ${v}`);
  }
};

function multisigConfig(raw: any, path: string): MultisigConfig {
  const multisig = addr(raw?.multisig, `${path}.multisig`);
  if (!Array.isArray(raw?.members) || raw.members.length === 0) throw new Error(`${path}.members must list the multisig's members`);
  const members = raw.members.map((m: unknown, i: number) => addr(m, `${path}.members[${i}]`));
  if (new Set(members).size !== members.length) throw new Error(`${path}.members must be distinct`);
  const threshold = int(raw?.threshold, `${path}.threshold`, 65_535);
  if (threshold < 1 || threshold > members.length) throw new Error(`${path}.threshold must be in [1, ${members.length}] (the member count)`);
  return {
    multisig,
    vaultIndex: int(raw?.vaultIndex, `${path}.vaultIndex`, 255),
    members,
    threshold,
    timeLockFloorSecs: int(raw?.timeLockFloorSecs, `${path}.timeLockFloorSecs`, 2 ** 32 - 1),
  };
}

/** Parse and validate a config object. Throws listing every unfilled placeholder. */
export function parseConfig(raw: any): DeployConfig {
  const missing: string[] = [];
  walkPlaceholders(raw, '', missing);
  if (missing.length) throw new Error(`config has unfilled founder inputs:\n  ${missing.join('\n  ')}`);

  if (raw.cluster !== 'localnet' && raw.cluster !== 'devnet') throw new Error('cluster must be localnet or devnet');
  const bps = (v: unknown, p: string) => int(v, p, 10_000);
  const c: DeployConfig = {
    cluster: raw.cluster,
    programId: addr(raw.programId, 'programId'),
    reserveMint: addr(raw.reserveMint, 'reserveMint'),
    reserveTokenProgram: addr(raw.reserveTokenProgram, 'reserveTokenProgram'),
    squads: multisigConfig(raw.squads, 'squads'),
    upgradeSquads: multisigConfig(raw.upgradeSquads, 'upgradeSquads'),
    admin: addr(raw.admin, 'admin'),
    ...(raw.nextAdmin === undefined || raw.nextAdmin === null ? {} : { nextAdmin: addr(raw.nextAdmin, 'nextAdmin') }),
    upgradeAuthority: addr(raw.upgradeAuthority, 'upgradeAuthority'),
    operator: addr(raw.operator, 'operator'),
    pauser: addr(raw.pauser, 'pauser'),
    mutavCapitalWallet: addr(raw.mutavCapitalWallet, 'mutavCapitalWallet'),
    treasuryAccount: addr(raw.treasuryAccount, 'treasuryAccount'),
    paymentsAccount: addr(raw.paymentsAccount, 'paymentsAccount'),
    reserveIndex: raw.reserveIndex === undefined ? 0 : int(raw.reserveIndex, 'reserveIndex', 2 ** 32 - 1),
    jurisdiction: String(raw.jurisdiction),
    coverageRatioBps: int(raw.coverageRatioBps, 'coverageRatioBps', 65_535),
    feeTakeBps: int(raw.feeTakeBps, 'feeTakeBps', 65_535),
    minCoverageRatioBps: int(raw.minCoverageRatioBps, 'minCoverageRatioBps', 65_535),
    maxCoverAdjustBpsCeiling: int(raw.maxCoverAdjustBpsCeiling, 'maxCoverAdjustBpsCeiling', 65_535),
    rentCollector: addr(raw.rentCollector, 'rentCollector'),
    ...(raw.complianceAccount === undefined || raw.complianceAccount === null ? {} : { complianceAccount: addr(raw.complianceAccount, 'complianceAccount') }),
    ...(raw.custodyAccount === undefined || raw.custodyAccount === null ? {} : { custodyAccount: addr(raw.custodyAccount, 'custodyAccount') }),
    configDelaySecs: big(raw.configDelaySecs, 'configDelaySecs'),
    settleGraceSecs: big(raw.settleGraceSecs, 'settleGraceSecs'),
    caps: {
      maxTvl: big(raw.caps?.maxTvl, 'caps.maxTvl'),
      maxCoverPerGuarantee: big(raw.caps?.maxCoverPerGuarantee, 'caps.maxCoverPerGuarantee'),
      maxClaimPerCall: big(raw.caps?.maxClaimPerCall, 'caps.maxClaimPerCall'),
      maxClaimPerPeriod: big(raw.caps?.maxClaimPerPeriod, 'caps.maxClaimPerPeriod'),
      minRequest: big(raw.caps?.minRequest, 'caps.minRequest'),
      maxRequest: big(raw.caps?.maxRequest, 'caps.maxRequest'),
      maxNavMoveBps: bps(raw.caps?.maxNavMoveBps, 'caps.maxNavMoveBps'),
      maxNewCoverPerPeriod: big(raw.caps?.maxNewCoverPerPeriod, 'caps.maxNewCoverPerPeriod'),
      // ADR 0019 carves; absent means "not set by this file" (see the type).
      stressBuffer: optBig(raw.caps?.stressBuffer, 'caps.stressBuffer'),
      maxQueueWaitSecs: optBig(raw.caps?.maxQueueWaitSecs, 'caps.maxQueueWaitSecs'),
      maxReinstateAge: optBig(raw.caps?.maxReinstateAge, 'caps.maxReinstateAge'),
    },
    allowlist: (raw.allowlist ?? []).map((a: unknown, i: number) => addr(a, `allowlist[${i}]`)),
    ...(raw.guardians === undefined || raw.guardians === null
      ? {}
      : { guardians: (Array.isArray(raw.guardians) ? raw.guardians : [raw.guardians]).map((a: unknown, i: number) => addr(a, `guardians[${i}]`)) }),
  };

  // Program bounds (validate_protocol_config, validate_reserve_config, validate_role_key).
  if (!/^[A-Z]{2}$/.test(c.jurisdiction)) throw new Error('jurisdiction must be two upper-case letters (ISO 3166-1 alpha-2)');
  if (c.feeTakeBps > 3_000) throw new Error('feeTakeBps must be <= 3000 (program maximum, 30%)');
  if (c.minCoverageRatioBps < 1_000 || c.minCoverageRatioBps > 10_000) {
    throw new Error('minCoverageRatioBps must be in [1000, 10000] (program bounds; ADR 0016, ADR 0033)');
  }
  if (c.maxCoverAdjustBpsCeiling > 5_000) throw new Error('maxCoverAdjustBpsCeiling must be <= 5000 (MAX_COVER_ADJUST_BPS)');
  if (c.coverageRatioBps < c.minCoverageRatioBps || c.coverageRatioBps > 10_000) {
    throw new Error(`coverageRatioBps must be in [minCoverageRatioBps (${c.minCoverageRatioBps}), 10000] (0.10 <= c <= 1.0; ADR 0016, ADR 0022)`);
  }
  if (c.settleGraceSecs < BigInt(MIN_SETTLE_GRACE_SECS) || c.settleGraceSecs > BigInt(MAX_SETTLE_GRACE_SECS)) {
    throw new Error(`settleGraceSecs must be in [${MIN_SETTLE_GRACE_SECS}, ${MAX_SETTLE_GRACE_SECS}] (7 to 365 days)`);
  }
  if (c.caps.stressBuffer !== undefined && c.caps.stressBuffer > c.caps.maxTvl) throw new Error('caps.stressBuffer must be <= caps.maxTvl');
  if (c.caps.maxNewCoverPerPeriod < 0n || c.caps.maxNewCoverPerPeriod >= 2n ** 64n) throw new Error('caps.maxNewCoverPerPeriod must fit in a u64');
  if (c.caps.minRequest > c.caps.maxRequest) throw new Error('caps.minRequest must be <= caps.maxRequest');
  const roles = [c.admin, c.operator, c.pauser];
  if (new Set(roles).size !== 3) throw new Error('admin, operator and pauser must be distinct');
  if (c.treasuryAccount === c.paymentsAccount) throw new Error('treasuryAccount and paymentsAccount must differ');
  if (c.allowlist.length === 0) throw new Error('allowlist is empty (a zero root allowlists nobody)');
  // set_guardians bounds: three slots, distinct, none an admin/operator/pauser key.
  if (c.guardians) {
    if (c.guardians.length > 3) throw new Error('guardians holds at most 3 keys');
    if (new Set(c.guardians).size !== c.guardians.length) throw new Error('guardians must be distinct');
    if (c.guardians.includes(DEFAULT_KEY)) throw new Error('guardians must not hold the default key (leave the slot out instead)');
    if (c.guardians.some((g) => roles.includes(g))) throw new Error('a guardian must not be the admin, operator or pauser key');
  }

  // Governance (two multisigs, devnet time-lock floors). The localnet dry run
  // stands one throwaway key in for both.
  if (c.cluster === 'devnet') {
    if (!c.complianceAccount) throw new Error('complianceAccount is required on devnet (audit #5 R5T-2)');
    if (c.squads.multisig === c.upgradeSquads.multisig) throw new Error('squads and upgradeSquads must be different multisigs (admin and upgrade)');
    if (c.admin === c.upgradeAuthority) throw new Error('admin and upgradeAuthority must be different vaults');
    if (c.squads.timeLockFloorSecs < DEVNET_TIME_LOCK_FLOORS.admin) {
      throw new Error(`squads.timeLockFloorSecs must be >= ${DEVNET_TIME_LOCK_FLOORS.admin} on devnet`);
    }
    if (c.upgradeSquads.timeLockFloorSecs < DEVNET_TIME_LOCK_FLOORS.upgrade) {
      throw new Error(`upgradeSquads.timeLockFloorSecs must be >= ${DEVNET_TIME_LOCK_FLOORS.upgrade} on devnet`);
    }
    for (const k of ['squads', 'upgradeSquads'] as const) {
      if (c[k].threshold < 2) throw new Error(`${k}.threshold must be >= 2 on devnet`);
    }
  }
  return c;
}

export function loadConfig(path: string): DeployConfig {
  return parseConfig(JSON.parse(readFileSync(path, 'utf8')));
}
