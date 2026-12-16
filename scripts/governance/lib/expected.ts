/**
 * `governance/expected-state.<cluster>.json`: what the governance watcher
 * expects to find on-chain. The repo is the source of truth; the watcher
 * keeps no state of its own. Parsing is strict: a malformed file is a run
 * error (exit 2), never a silent pass.
 */
import { address, type Address } from '@solana/kit';

export type ExpectedMember = { key: Address; permissions: number };

export type ExpectedMultisig = {
  address: Address;
  vaultIndex: number;
  vault: Address;
  members: ExpectedMember[];
  threshold: number;
  timeLockSecs: number;
  configAuthority: Address;
  /** The highest transaction index the repo has acknowledged (intent committed and outcome recorded). */
  lastKnownTransactionIndex: bigint;
};

export type ExpectedCaps = {
  maxTvl: bigint;
  maxCoverPerGuarantee: bigint;
  maxClaimPerCall: bigint;
  maxClaimPerPeriod: bigint;
  minRequest: bigint;
  maxRequest: bigint;
  maxNavMoveBps: number;
  stressBuffer: bigint;
  maxQueueWaitSecs: bigint;
  maxReinstateAge: bigint;
  /** Field 113 (ADR 0032): `0` = cover adjustments off; any change alerts. */
  maxCoverAdjustBps: number;
  /** ADR 0038 d2: new cover per 31 days; `0` = off. */
  maxNewCoverPerPeriod: bigint;
  /** ADR 0038 d5: open claim provisions; `0` = off. */
  maxOpenProvisions: bigint;
};

export type ExpectedState = {
  cluster: 'localnet' | 'devnet';
  multisigs: { admin: ExpectedMultisig; upgrade: ExpectedMultisig };
  program: { id: Address; upgradeAuthority: Address; executableHash: string };
  /** `ProtocolConfig` (ADR 0033): roles and protocol-wide parameters. */
  protocol: {
    address: Address;
    admin: Address;
    /** Set while a protocol-admin handover is pending: the Squads v4 multisig whose vault 0 is the proposed key (ADR 0040). */
    pendingAdminMultisig?: Address;
    pauser: Address;
    guardians: Address[];
    paused: boolean;
    feeTakeBps: number;
    minCoverageRatioBps: number;
    maxCoverAdjustBpsCeiling: number;
    /** ADR 0038 d7: the delay of a loosening config change. */
    configDelaySecs: bigint;
    /** The default key = unset (reclaim off). */
    rentCollector: Address;
    /** Where every unsolicited return goes (audit #5 R5T-2, `DEST_COMPLIANCE`). */
    complianceAccount: Address;
    /** Reserves and products created so far (audit #5 S-R4-2). */
    reserveCount: number;
    productCount: number;
  };
  /** The watched reserve's `ReserveConfig` (reserve 0, the pilot). */
  reserveConfig: {
    address: Address;
    reserveIndex: number;
    /** ISO 3166-1 alpha-2. */
    jurisdiction: string;
    reserveMint: Address;
    operator: Address;
    paymentsAccount: Address;
    treasuryAccount: Address;
    /** `RESERVE_SANDBOX` still set (before `promote_reserve`). */
    sandboxed: boolean;
    coverageRatioBps: number;
    /** Field 114 (ADR 0032): the cover adjustment cap's date; `0` = off. Any change alerts. */
    maxCoverAdjustUntil: bigint;
    productMask: bigint;
    riskBandMin: number;
    riskBandMax: number;
    /** `0` = reclaim off (plan D7). */
    closeDelaySecs: bigint;
    settleGraceSecs: bigint;
    disabledOps: number;
    caps: ExpectedCaps;
    // Audit #5 S-R4-2. The share mint is checked against its PDA instead.
    reserveAdmin: Address;
    reserveTokenProgram: Address;
    mutavCapitalWallet: Address;
    featureFlags: bigint;
    /** 64 hex characters. */
    investorAllowlistRoot: string;
    kycAttester: Address;
    attestationProgram: Address;
    /** 64 hex characters. */
    requiredAttestationType: string;
    attesterEpoch: number;
  };
  /**
   * The product the reserve sells (product 1 v1, plan D10): its status and
   * the sha256 of its immutable bytes (the account data with `status` and
   * `activated_at` zeroed; the watcher prints the live hash on a mismatch).
   */
  product: { productId: number; version: number; status: number; rulesSha256: string };
  reserve: { tokenAccount: Address; outflowAlertThreshold: bigint; outflowWindowSecs: number };
  /**
   * Pending cover adjustments (ADR 0032, audit #3 NEW-R3-6): each one is HIGH;
   * more than `alertCount` proposed within `windowSecs`, or more than
   * `alertCount` proposed at the full cap within it, is CRITICAL (a rate, not
   * an absolute count: audit #4 S-1). Optional; defaults 3 in 24 h.
   */
  pendingAdjustments: { alertCount: number; windowSecs: number };
};

export const DEFAULT_PENDING_ADJUSTMENTS = { alertCount: 3, windowSecs: 86_400 };

type Json = Record<string, unknown>;

function obj(v: unknown, at: string): Json {
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error(`${at} must be an object`);
  return v as Json;
}

function addr(v: unknown, at: string): Address {
  if (typeof v !== 'string') throw new Error(`${at} must be a base58 address`);
  try {
    return address(v);
  } catch {
    throw new Error(`${at} is not a valid address: ${v}`);
  }
}

function int(v: unknown, at: string, max = Number.MAX_SAFE_INTEGER): number {
  if (typeof v !== 'number' || !Number.isInteger(v) || v < 0 || v > max) throw new Error(`${at} must be an integer in [0, ${max}]`);
  return v;
}

/** u64 values (and the i64 caps, which are `>= 0` by spec) are strings (JSON numbers lose precision past 2^53); small integers are accepted too. */
function u64(v: unknown, at: string): bigint {
  if (typeof v === 'number' && Number.isSafeInteger(v) && v >= 0) return BigInt(v);
  if (typeof v !== 'string' || !/^\d{1,20}$/.test(v)) throw new Error(`${at} must be a decimal u64 string`);
  const b = BigInt(v);
  if (b > 0xffff_ffff_ffff_ffffn) throw new Error(`${at} exceeds u64`);
  return b;
}

function hex32(v: unknown, at: string): string {
  const h = typeof v === 'string' ? v.toLowerCase() : '';
  if (!/^[0-9a-f]{64}$/.test(h)) throw new Error(`${at} must be 64 hex characters`);
  return h;
}

function bool(v: unknown, at: string): boolean {
  if (typeof v !== 'boolean') throw new Error(`${at} must be true or false`);
  return v;
}

function multisig(v: unknown, at: string): ExpectedMultisig {
  const m = obj(v, at);
  if (!Array.isArray(m.members) || m.members.length === 0) throw new Error(`${at}.members must be a non-empty array`);
  return {
    address: addr(m.address, `${at}.address`),
    vaultIndex: int(m.vaultIndex, `${at}.vaultIndex`, 255),
    vault: addr(m.vault, `${at}.vault`),
    members: m.members.map((x, i) => {
      const e = obj(x, `${at}.members[${i}]`);
      return { key: addr(e.key, `${at}.members[${i}].key`), permissions: int(e.permissions, `${at}.members[${i}].permissions`, 7) };
    }),
    threshold: int(m.threshold, `${at}.threshold`, 0xffff),
    timeLockSecs: int(m.timeLockSecs, `${at}.timeLockSecs`, 0xffff_ffff),
    configAuthority: addr(m.configAuthority, `${at}.configAuthority`),
    lastKnownTransactionIndex: u64(m.lastKnownTransactionIndex, `${at}.lastKnownTransactionIndex`),
  };
}

/** Every `<FILL…>` placeholder left in the file (keys starting with `_` are comments). */
function placeholders(v: unknown, path: string, out: string[]) {
  if (typeof v === 'string' && v.startsWith('<FILL')) out.push(`${path}: ${v}`);
  else if (Array.isArray(v)) v.forEach((x, i) => placeholders(x, `${path}[${i}]`, out));
  else if (v && typeof v === 'object') {
    for (const [k, x] of Object.entries(v)) if (!k.startsWith('_')) placeholders(x, path ? `${path}.${k}` : k, out);
  }
}

function caps(v: unknown, at: string): ExpectedCaps {
  const c = obj(v, at);
  return {
    maxTvl: u64(c.maxTvl, `${at}.maxTvl`),
    maxCoverPerGuarantee: u64(c.maxCoverPerGuarantee, `${at}.maxCoverPerGuarantee`),
    maxClaimPerCall: u64(c.maxClaimPerCall, `${at}.maxClaimPerCall`),
    maxClaimPerPeriod: u64(c.maxClaimPerPeriod, `${at}.maxClaimPerPeriod`),
    minRequest: u64(c.minRequest, `${at}.minRequest`),
    maxRequest: u64(c.maxRequest, `${at}.maxRequest`),
    maxNavMoveBps: int(c.maxNavMoveBps, `${at}.maxNavMoveBps`, 0xffff),
    stressBuffer: u64(c.stressBuffer, `${at}.stressBuffer`),
    maxQueueWaitSecs: u64(c.maxQueueWaitSecs, `${at}.maxQueueWaitSecs`),
    maxReinstateAge: u64(c.maxReinstateAge, `${at}.maxReinstateAge`),
    maxCoverAdjustBps: int(c.maxCoverAdjustBps, `${at}.maxCoverAdjustBps`, 0xffff),
    maxNewCoverPerPeriod: u64(c.maxNewCoverPerPeriod, `${at}.maxNewCoverPerPeriod`),
    maxOpenProvisions: u64(c.maxOpenProvisions, `${at}.maxOpenProvisions`),
  };
}

const addrs = (v: unknown, at: string) => {
  if (!Array.isArray(v)) throw new Error(`${at} must be an array`);
  return v.map((g, i) => addr(g, `${at}[${i}]`));
};

/**
 * Parses the file. A `<FILL…>` placeholder anywhere is a run error: the
 * layout-pass schema is filled at the devnet redeploy (plan §7.3). The
 * legacy `config` block of the pre-layout deployment is not read.
 */
export function parseExpectedState(raw: unknown): ExpectedState {
  const r = obj(raw, 'expected state');
  const missing: string[] = [];
  placeholders(r, '', missing);
  if (missing.length) throw new Error(`expected state has unfilled placeholders (fill them at the devnet redeploy):\n  ${missing.join('\n  ')}`);
  if (r.cluster !== 'devnet' && r.cluster !== 'localnet') throw new Error('cluster must be "devnet" or "localnet" (mainnet is refused)');
  const ms = obj(r.multisigs, 'multisigs');
  const p = obj(r.program, 'program');
  const pc = obj(r.protocol, 'protocol');
  const rc = obj(r.reserveConfig, 'reserveConfig');
  const pr = obj(r.product, 'product');
  const res = obj(r.reserve, 'reserve');
  const hash = typeof p.executableHash === 'string' ? p.executableHash.toLowerCase() : '';
  if (!/^[0-9a-f]{64}$/.test(hash)) throw new Error('program.executableHash must be 64 hex characters');
  const rules = typeof pr.rulesSha256 === 'string' ? pr.rulesSha256.toLowerCase() : '';
  if (!/^[0-9a-f]{64}$/.test(rules)) throw new Error('product.rulesSha256 must be 64 hex characters');
  if (typeof rc.jurisdiction !== 'string' || !/^[A-Z]{2}$/.test(rc.jurisdiction)) throw new Error('reserveConfig.jurisdiction must be two upper-case letters');
  const e: ExpectedState = {
    cluster: r.cluster,
    multisigs: { admin: multisig(ms.admin, 'multisigs.admin'), upgrade: multisig(ms.upgrade, 'multisigs.upgrade') },
    program: { id: addr(p.id, 'program.id'), upgradeAuthority: addr(p.upgradeAuthority, 'program.upgradeAuthority'), executableHash: hash },
    protocol: {
      address: addr(pc.address, 'protocol.address'),
      admin: addr(pc.admin, 'protocol.admin'),
      ...(pc.pendingAdminMultisig === undefined ? {} : { pendingAdminMultisig: addr(pc.pendingAdminMultisig, 'protocol.pendingAdminMultisig') }),
      pauser: addr(pc.pauser, 'protocol.pauser'),
      guardians: addrs(pc.guardians, 'protocol.guardians'),
      paused: bool(pc.paused, 'protocol.paused'),
      feeTakeBps: int(pc.feeTakeBps, 'protocol.feeTakeBps', 0xffff),
      minCoverageRatioBps: int(pc.minCoverageRatioBps, 'protocol.minCoverageRatioBps', 0xffff),
      maxCoverAdjustBpsCeiling: int(pc.maxCoverAdjustBpsCeiling, 'protocol.maxCoverAdjustBpsCeiling', 0xffff),
      configDelaySecs: u64(pc.configDelaySecs, 'protocol.configDelaySecs'),
      rentCollector: addr(pc.rentCollector, 'protocol.rentCollector'),
      complianceAccount: addr(pc.complianceAccount, 'protocol.complianceAccount'),
      reserveCount: int(pc.reserveCount, 'protocol.reserveCount', 0xffff_ffff),
      productCount: int(pc.productCount, 'protocol.productCount', 0xffff),
    },
    reserveConfig: {
      address: addr(rc.address, 'reserveConfig.address'),
      reserveIndex: int(rc.reserveIndex, 'reserveConfig.reserveIndex', 0xffff_ffff),
      jurisdiction: rc.jurisdiction,
      reserveMint: addr(rc.reserveMint, 'reserveConfig.reserveMint'),
      operator: addr(rc.operator, 'reserveConfig.operator'),
      paymentsAccount: addr(rc.paymentsAccount, 'reserveConfig.paymentsAccount'),
      treasuryAccount: addr(rc.treasuryAccount, 'reserveConfig.treasuryAccount'),
      sandboxed: bool(rc.sandboxed, 'reserveConfig.sandboxed'),
      coverageRatioBps: int(rc.coverageRatioBps, 'reserveConfig.coverageRatioBps', 0xffff),
      maxCoverAdjustUntil: u64(rc.maxCoverAdjustUntil, 'reserveConfig.maxCoverAdjustUntil'),
      productMask: u64(rc.productMask, 'reserveConfig.productMask'),
      riskBandMin: int(rc.riskBandMin, 'reserveConfig.riskBandMin', 255),
      riskBandMax: int(rc.riskBandMax, 'reserveConfig.riskBandMax', 255),
      closeDelaySecs: u64(rc.closeDelaySecs, 'reserveConfig.closeDelaySecs'),
      settleGraceSecs: u64(rc.settleGraceSecs, 'reserveConfig.settleGraceSecs'),
      disabledOps: int(rc.disabledOps, 'reserveConfig.disabledOps', 255),
      caps: caps(rc.caps, 'reserveConfig.caps'),
      reserveAdmin: addr(rc.reserveAdmin, 'reserveConfig.reserveAdmin'),
      reserveTokenProgram: addr(rc.reserveTokenProgram, 'reserveConfig.reserveTokenProgram'),
      mutavCapitalWallet: addr(rc.mutavCapitalWallet, 'reserveConfig.mutavCapitalWallet'),
      featureFlags: u64(rc.featureFlags, 'reserveConfig.featureFlags'),
      investorAllowlistRoot: hex32(rc.investorAllowlistRoot, 'reserveConfig.investorAllowlistRoot'),
      kycAttester: addr(rc.kycAttester, 'reserveConfig.kycAttester'),
      attestationProgram: addr(rc.attestationProgram, 'reserveConfig.attestationProgram'),
      requiredAttestationType: hex32(rc.requiredAttestationType, 'reserveConfig.requiredAttestationType'),
      attesterEpoch: int(rc.attesterEpoch, 'reserveConfig.attesterEpoch', 0xffff_ffff),
    },
    product: {
      productId: int(pr.productId, 'product.productId', 0xffff),
      version: int(pr.version, 'product.version', 0xffff),
      status: int(pr.status, 'product.status', 255),
      rulesSha256: rules,
    },
    reserve: {
      tokenAccount: addr(res.tokenAccount, 'reserve.tokenAccount'),
      outflowAlertThreshold: u64(res.outflowAlertThreshold, 'reserve.outflowAlertThreshold'),
      outflowWindowSecs: int(res.outflowWindowSecs, 'reserve.outflowWindowSecs'),
    },
    pendingAdjustments: pendingAdjustments(r.pendingAdjustments),
  };
  // Audit #5 S-R4-2: the roles the watch trusts are the multisigs it checks.
  const bind = (what: string, got: Address, want: Address, name: string) => {
    if (got !== want) throw new Error(`${what} ${got} must be ${name} ${want}`);
  };
  bind('protocol.admin', e.protocol.admin, e.multisigs.admin.vault, 'multisigs.admin.vault');
  bind('program.upgradeAuthority', e.program.upgradeAuthority, e.multisigs.upgrade.vault, 'multisigs.upgrade.vault');
  for (const k of ['admin', 'upgrade'] as const) bind(`multisigs.${k}.configAuthority`, e.multisigs[k].configAuthority, DEFAULT_KEY, 'the default key (autonomous multisig)');
  return e;
}

const DEFAULT_KEY = address('11111111111111111111111111111111');

function pendingAdjustments(v: unknown): ExpectedState['pendingAdjustments'] {
  if (v === undefined) return { ...DEFAULT_PENDING_ADJUSTMENTS };
  const p = obj(v, 'pendingAdjustments');
  return {
    alertCount: int(p.alertCount, 'pendingAdjustments.alertCount'),
    windowSecs: int(p.windowSecs, 'pendingAdjustments.windowSecs'),
  };
}

/**
 * The intent path the signing ceremony prescribes (docs/security/signing-ceremony.md):
 * `governance/intents/<cluster>/<first 8 chars of the multisig>/<index>.json`.
 * Same convention as `intentPath` in scripts/release/lib/intent.ts (PR #114);
 * deduplicate once that lands on main.
 */
export const intentPath = (cluster: string, multisig: Address, index: bigint) =>
  `governance/intents/${cluster}/${multisig.slice(0, 8)}/${index}.json`;
