/**
 * Governance watch checks (docs/security/governance-watch.md). Each check
 * reads through a `WatchSource` and returns findings; a check that cannot
 * read what it needs throws, and the runner reports that as a run error.
 *
 * The Squads reads reuse scripts/devnet/lib/squads.ts (Multisig) and
 * scripts/release/lib/squads-tx.ts (Proposal decoder and PDAs).
 */
import { createHash } from 'node:crypto';
import { type ReadonlyUint8Array, type Address } from '@solana/kit';
import {
  claimWindowPaid,
  externalSlotPda,
  findReserveAddresses,
  operatorKeyPda,
  getExternalSlotDecoder,
  getGuaranteeDecoder,
  getVaultStateDecoder,
  getPendingConfigChangeDecoder,
  guaranteePda,
  getProductDecoder,
  getProtocolConfigDecoder,
  getReserveConfigDecoder,
  pendingConfigPda,
  productPda,
  protocolPda,
  type AgencyBook,
  type Guarantee,
  type Product,
  programDataUpgradeAuthority,
} from '../../../clients/js/src';
import { programDataAddress } from '../../devnet/lib/compose';
import { BPF_LOADER_UPGRADEABLE_ID, checkBuildFlavour, programDataHash } from '../../devnet/lib/hash';
import { checkTimeLockedVault, decodeSquadsMultisig, DEFAULT_PUBKEY, squadsVaultAddress, SQUADS_V4_PROGRAM, type SquadsMultisig } from '../../devnet/lib/squads';
import { heldAboveCap, independentVetoersAfter, MIN_INDEPENDENT_VETOERS } from '../../release/lib/decode';
import { decodeProposal, squadsProposalAddress, squadsTransactionAddress } from '../../release/lib/squads-tx';
import { intentPath, type ExpectedMultisig, type ExpectedState } from './expected';
import type { SignatureInfo, TxBalances, WatchSource } from './source';

export type Severity = 'CRITICAL' | 'HIGH';
export type Finding = { severity: Severity; check: string; message: string };

const VERIFY_HINT = 'Run bun run verify-proposal before anyone approves';
/** At most this many new indexes are listed per multisig (one alert is enough to start the ceremony). */
export const MAX_NEW_INDEXES = 20;

export { squadsProposalAddress, squadsTransactionAddress };

/** Members, permissions, threshold, time lock, config authority and vault: any drift is CRITICAL. */
export async function checkMultisig(
  src: WatchSource,
  label: string,
  e: ExpectedMultisig,
): Promise<{ findings: Finding[]; decoded: SquadsMultisig | null }> {
  const check = `multisig ${label}`;
  const crit = (message: string): Finding => ({ severity: 'CRITICAL', check, message: `${label} multisig ${e.address}: ${message}` });
  const out: Finding[] = [];
  const derived = await squadsVaultAddress(e.address, e.vaultIndex);
  if (derived !== e.vault) out.push(crit(`vault ${e.vaultIndex} derives to ${derived}, expected-state says ${e.vault}`));
  const acc = await src.account(e.address);
  if (!acc) return { findings: [...out, crit('account not found')], decoded: null };
  if (acc.owner !== SQUADS_V4_PROGRAM) return { findings: [...out, crit(`owned by ${acc.owner}, not the Squads v4 program`)], decoded: null };
  const m = decodeSquadsMultisig(acc.data);
  if (m.threshold !== e.threshold) out.push(crit(`threshold is ${m.threshold}, expected ${e.threshold}`));
  if (m.timeLock !== e.timeLockSecs) out.push(crit(`time_lock is ${m.timeLock}s, expected ${e.timeLockSecs}s`));
  if (m.configAuthority !== e.configAuthority) out.push(crit(`config_authority is ${m.configAuthority}, expected ${e.configAuthority}`));
  const want = new Map<string, number>(e.members.map((x) => [x.key, x.permissions]));
  const got = new Map<string, number>(m.members.map((x) => [x.key, x.permissions]));
  for (const [k, p] of want) {
    const g = got.get(k);
    if (g === undefined) out.push(crit(`member ${k} is missing`));
    else if (g !== p) out.push(crit(`member ${k} has permissions ${g}, expected ${p}`));
  }
  for (const [k, p] of got) if (!want.has(k)) out.push(crit(`unexpected member ${k} (permissions ${p})`));
  return { findings: out, decoded: m };
}

/**
 * Every transaction index past `lastKnownTransactionIndex` is a proposal the
 * repo has not acknowledged: HIGH, whether or not its intent file is
 * committed (the message says which). Indexes up to `lastKnownTransactionIndex`
 * were acknowledged by the PR that raised it. Squads v4 can still execute an
 * Approved proposal after it goes stale (only a threshold cancel stops it),
 * so every index from 1 has its Proposal decoded: an Active or Approved one
 * at or below the mark is HIGH too (#147).
 */
export async function checkProposals(
  src: WatchSource,
  cluster: string,
  label: string,
  e: ExpectedMultisig,
  onChainIndex: bigint,
  intentExists: (path: string) => boolean,
): Promise<Finding[]> {
  const check = `proposals ${label}`;
  if (onChainIndex < e.lastKnownTransactionIndex) {
    return [
      {
        severity: 'HIGH',
        check,
        message: `${label} multisig transaction_index is ${onChainIndex}, below lastKnownTransactionIndex ${e.lastKnownTransactionIndex}: expected-state is wrong or names another multisig`,
      },
    ];
  }
  const out: Finding[] = [];
  const all: bigint[] = [];
  for (let i = 1n; i <= onChainIndex; i++) all.push(i);
  const proposals = await src.accounts(await Promise.all(all.map((i) => squadsProposalAddress(e.address, i))));
  const status = new Map<bigint, string>();
  all.forEach((i, n) => {
    const data = proposals[n];
    // Only Squads can write data at the PDA; a lamports-only account there is no proposal.
    if (data?.length) status.set(i, decodeProposal(data).status);
  });
  for (const i of all) {
    const s = status.get(i);
    if (i <= e.lastKnownTransactionIndex && (s === 'Active' || s === 'Approved')) {
      out.push({
        severity: 'HIGH',
        check,
        message: `open proposal: ${label} multisig transaction ${i} is ${s}, at or below lastKnownTransactionIndex ${e.lastKnownTransactionIndex}; it can still be approved or executed. Cancel it with a threshold vote (signing ceremony step 14) unless it is meant to run. ${VERIFY_HINT}`,
      });
    }
  }
  const last = onChainIndex - e.lastKnownTransactionIndex > BigInt(MAX_NEW_INDEXES) ? e.lastKnownTransactionIndex + BigInt(MAX_NEW_INDEXES) : onChainIndex;
  const indexes: bigint[] = [];
  for (let i = e.lastKnownTransactionIndex + 1n; i <= last; i++) indexes.push(i);
  if (indexes.length === 0) return out;
  const addrs = (await Promise.all(indexes.map(async (i) => [await squadsTransactionAddress(e.address, i), await squadsProposalAddress(e.address, i)]))).flat();
  const exists = await src.exist(addrs);
  indexes.forEach((i, n) => {
    const path = intentPath(cluster, e.address, i);
    const tx = exists[2 * n] ? 'transaction account present' : 'transaction account closed or absent';
    const prop = exists[2 * n + 1] ? `proposal account present${status.has(i) ? `, ${status.get(i)}` : ''}` : 'no proposal account';
    const where = `${label} multisig transaction ${i} (${tx}, ${prop})`;
    out.push(
      intentExists(path)
        ? { severity: 'HIGH', check, message: `new proposal: ${where}; intent ${path} is committed. Each member runs bun run verify-proposal before approving; after execution, raise lastKnownTransactionIndex in expected-state` }
        : { severity: 'HIGH', check, message: `unexpected proposal: ${where} has no committed intent file at ${path}. ${VERIFY_HINT}` },
    );
  });
  if (last < onChainIndex) {
    out.push({ severity: 'HIGH', check, message: `${label} multisig has ${onChainIndex - last} more new indexes up to ${onChainIndex} (listing stops at ${MAX_NEW_INDEXES})` });
  }
  return out;
}

/**
 * Upgrade authority and executable hash of the deployed program: any drift is CRITICAL.
 * So is a `short-delays` build off localnet and devnet (#188), whatever hash the file expects.
 */
export async function checkProgram(src: WatchSource, e: ExpectedState['program'], cluster: string): Promise<Finding[]> {
  const crit = (message: string): Finding => ({ severity: 'CRITICAL', check: 'program', message: `program ${e.id}: ${message}` });
  const prog = await src.account(e.id);
  if (!prog) return [crit('program account not found')];
  if (prog.owner !== BPF_LOADER_UPGRADEABLE_ID) return [crit(`owned by ${prog.owner}, not BPF Loader Upgradeable`)];
  const pdAddr = await programDataAddress(e.id);
  const pd = await src.account(pdAddr);
  if (!pd) return [crit(`ProgramData ${pdAddr} not found`)];
  const out: Finding[] = [];
  const ua = programDataUpgradeAuthority(pd.data);
  if (ua !== e.upgradeAuthority) out.push(crit(`upgrade authority is ${ua ?? 'none (immutable)'}, expected ${e.upgradeAuthority}`));
  const h = programDataHash(pd.data);
  if (h !== e.executableHash) out.push(crit(`executable hash is ${h}, expected ${e.executableHash} (an upgrade happened)`));
  out.push(...checkBuildFlavour(pd.data, cluster, 'ProgramData').map(crit));
  return out;
}

const nonDefault = (xs: readonly Address[]) => xs.filter((x) => x !== DEFAULT_PUBKEY).sort();
const iso = (secs: bigint | number) => new Date(Number(secs) * 1000).toISOString();
const VETO_DESTINATION = 'the pauser or a guardian vetoes it with cancel_pending_destination before ready_at';
const VETO_CONFIG = 'the pauser, a guardian or the admin vetoes it with cancel_config_change before ready_at';

/** Reads and decodes one MUTAV account, or throws (a run error). */
async function read<T>(src: WatchSource, a: Address, programId: Address, decode: (b: Uint8Array) => T, what: string): Promise<T> {
  const acc = await src.account(a);
  if (!acc) throw new Error(`${what} ${a} not found`);
  if (acc.owner !== programId) throw new Error(`${what} ${a} is owned by ${acc.owner}, not the program ${programId}`);
  return decode(acc.data);
}

/** A pending role handover or destination: CRITICAL while it can still complete, HIGH once expired (stale, harmless). */
function pending(
  check: string,
  what: string,
  key: Address,
  window: { readyAt?: bigint; expiresAt: bigint },
  nowSecs: number,
  veto: string,
): Finding {
  const now = BigInt(nowSecs);
  if (now > window.expiresAt) return { severity: 'HIGH', check, message: `${what} to ${key} expired at ${iso(window.expiresAt)}; cancel it to clear the slot` };
  const ready = window.readyAt === undefined ? '' : now >= window.readyAt ? ' (READY NOW)' : `, ready_at ${iso(window.readyAt)}`;
  return { severity: 'CRITICAL', check, message: `${what} to ${key} pending${ready}, expires ${iso(window.expiresAt)}; ${veto}` };
}

/**
 * `ProtocolConfig`: admin, pauser, guardians, rent collector, config delay
 * and every pending handover or destination are CRITICAL; the pause flag,
 * fee take, coverage floor, cover-adjust ceiling and the reserve and product
 * counts are HIGH.
 */
export async function checkProtocol(src: WatchSource, e: ExpectedState, nowSecs: number): Promise<Finding[]> {
  const pe = e.protocol;
  const check = 'protocol';
  const crit = (message: string): Finding => ({ severity: 'CRITICAL', check, message: `protocol ${pe.address}: ${message}` });
  const high = (message: string): Finding => ({ severity: 'HIGH', check, message: `protocol ${pe.address}: ${message}` });
  const out: Finding[] = [];
  const derived = await protocolPda({ programAddress: e.program.id });
  if (derived !== pe.address) out.push(crit(`expected-state address is not the ProtocolConfig PDA ${derived}`));
  const acc = await src.account(pe.address);
  if (!acc) return [...out, crit('account not found')];
  if (acc.owner !== e.program.id) return [...out, crit(`owned by ${acc.owner}, not the program ${e.program.id}`)];
  const p = getProtocolConfigDecoder().decode(acc.data);
  const eq = (field: string, got: unknown, want: unknown, f: (m: string) => Finding) => {
    COMPARED_FIELDS.add(`protocol.${field}`);
    if (String(got) !== String(want)) out.push(f(`${field} is ${got}, expected ${want}`));
  };
  // Compared below outside eq (audit #5 S-R4-2 exhaustiveness test).
  for (const f of ['guardians', 'paused', 'pending_admin', 'pending_admin_ready_at', 'pending_admin_expires_at', 'pending_pauser', 'pending_pauser_expires_at', 'pending_rent_collector', 'pending_rent_collector_at', 'pending_rent_collector_expires_at', 'pending_compliance_account', 'pending_compliance_at', 'pending_compliance_expires_at']) COMPARED_FIELDS.add(`protocol.${f}`);
  eq('admin', p.admin, pe.admin, crit);
  eq('pauser', p.pauser, pe.pauser, crit);
  eq('rent_collector', p.rentCollector, pe.rentCollector, crit);
  // Audit #5 R5T-2: every unsolicited return goes there.
  eq('compliance_account', p.complianceAccount, pe.complianceAccount, crit);
  const g = nonDefault(p.guardians);
  const gw = nonDefault(pe.guardians);
  if (JSON.stringify(g) !== JSON.stringify(gw)) out.push(crit(`guardians are [${g.join(', ')}], expected [${gw.join(', ')}]`));
  // Audit #5 NEW-P2-1: a vetoer may not veto its own removal and role fills are instant, so off localnet two
  // independent vetoers besides the admin must be set.
  const vetoers = independentVetoersAfter(p, []);
  if (e.cluster !== 'localnet' && vetoers.length < MIN_INDEPENDENT_VETOERS) {
    out.push(crit(`${vetoers.length} vetoer${vetoers.length === 1 ? '' : 's'} besides the admin (pauser and guardians): ${e.cluster} needs at least ${MIN_INDEPENDENT_VETOERS}, so a removal always leaves an independent vetoer; appoint a guardian (set_guardians)`));
  }
  // Audit #5 AV-P2-2: a key ever used as an operator (its permanent ["operator_key", key] marker exists,
  // owned by the program) never holds a protocol role. Bounded: at most 7 role keys, one read each.
  const roleKeys = [...new Set([p.admin, p.pauser, ...p.guardians, p.pendingAdmin, p.pendingPauser])].filter((k) => k !== DEFAULT_PUBKEY);
  for (const k of roleKeys) {
    const marker = await src.account(await operatorKeyPda(k, { programAddress: e.program.id }));
    if (marker?.owner === e.program.id) out.push(crit(`${k} holds a protocol role (or a pending one) but was used as an operator key (OperatorKey marker): the program refuses this; check the chain and the program`));
  }
  if (p.pendingAdmin !== DEFAULT_PUBKEY) {
    // ADR 0040: the program accepts any key, so the watch says whether this one is a time-locked Squads vault.
    const next = pe.pendingAdminMultisig;
    const problems = next
      ? (await checkTimeLockedVault(p.pendingAdmin, next, e.multisigs.admin.timeLockSecs, (a) => src.account(a))).problems
      : ['set protocol.pendingAdminMultisig in expected-state to the multisig it belongs to'];
    const squads = problems.length
      ? `the key is NOT shown to be the vault of a time-locked Squads multisig: ${problems.join('; ')}`
      : `the key is vault 0 of the Squads multisig ${next}, time lock at or above ${e.multisigs.admin.timeLockSecs}s`;
    out.push(pending(check, 'admin handover', p.pendingAdmin, { readyAt: p.pendingAdminReadyAt, expiresAt: p.pendingAdminExpiresAt }, nowSecs, `the pauser or a guardian cancels it with cancel_pending(ROLE_ADMIN) before ready_at; ${squads}`));
  }
  if (p.pendingPauser !== DEFAULT_PUBKEY) {
    out.push(pending(check, 'pauser handover', p.pendingPauser, { expiresAt: p.pendingPauserExpiresAt }, nowSecs, 'the admin cancels it with cancel_pending(ROLE_PAUSER)'));
  }
  if (p.pendingRentCollectorAt !== 0n) {
    out.push(pending(check, 'rent collector destination', p.pendingRentCollector, { readyAt: p.pendingRentCollectorAt, expiresAt: p.pendingRentCollectorExpiresAt }, nowSecs, VETO_DESTINATION));
  }
  // Audit #5 R5T-2: where every unsolicited return goes.
  if (p.pendingComplianceAt !== 0n) {
    out.push(pending(check, 'compliance account destination', p.pendingComplianceAccount, { readyAt: p.pendingComplianceAt, expiresAt: p.pendingComplianceExpiresAt }, nowSecs, VETO_DESTINATION));
  }
  if (Boolean(p.paused) !== pe.paused) out.push(high(`paused is ${Boolean(p.paused)}, expected ${pe.paused}`));
  eq('fee_take_bps', p.feeTakeBps, pe.feeTakeBps, high);
  eq('min_coverage_ratio_bps', p.minCoverageRatioBps, pe.minCoverageRatioBps, high);
  eq('max_cover_adjust_bps_ceiling', p.maxCoverAdjustBpsCeiling, pe.maxCoverAdjustBpsCeiling, high);
  eq('config_delay_secs', p.configDelaySecs, pe.configDelaySecs, crit);
  eq('reserve_count', p.reserveCount, pe.reserveCount, high);
  eq('product_count', p.productCount, pe.productCount, high);
  out.push(...(await pendingConfigChange(src, e, pe.address, 'protocol', nowSecs, p)));
  return out;
}

/**
 * Every config field the watch has compared in this process, as `protocol.<snake>` or `reserve.<snake>`
 * (`caps.<camel>` for caps). The exhaustiveness test (audit #5 S-R4-2) checks every decoded field is here
 * or in WATCH_IGNORED, so a field carved from `_reserved` cannot go unwatched.
 */
export const COMPARED_FIELDS = new Set<string>();

/** Decoded fields the watch does not compare, each with its reason. */
export const WATCH_IGNORED: Record<string, string> = {
  'protocol.discriminator': 'checked by the decoder',
  'protocol.version': 'layout version, checked by the program',
  'protocol.bump': 'PDA bump, derived',
  'protocol.config_seq': 'a counter that moves with every config event',
  'protocol.reserved': 'zeroed padding',
  'reserve.discriminator': 'checked by the decoder',
  'reserve.version': 'layout version, checked by the program',
  'reserve.bump': 'PDA bump, derived',
  'reserve.authority_bump': 'PDA bump, derived',
  'reserve.protocol': 'the ProtocolConfig PDA, fixed at init and derived',
  'reserve.reserve_decimals': 'fixed at init from the mint (verify.ts checks 6)',
  'reserve.agency_root': 'unused until the agency registry (ADR 0036, later)',
  'reserve.reserved': 'zeroed padding',
  'reserve.caps.reserved': 'zeroed padding',
};

/** `ReserveConfig.status_flags` bit of the sandbox (ADR 0033 §7). */
const RESERVE_SANDBOX = 1;

/**
 * The reserve's `ReserveConfig`: operator, reserve admin, mint, token
 * program, share mint (its PDA), money accounts, MUTAV capital wallet, KYC
 * attester and program, index, jurisdiction and every pending operator
 * handover or destination are CRITICAL; caps, coverage ratio, eligibility,
 * allowlist root, attestation type and epoch, feature flags, reclaim delay,
 * settle grace, disabled ops and the sandbox flag are HIGH.
 */
export async function checkReserveConfig(src: WatchSource, e: ExpectedState, nowSecs: number): Promise<Finding[]> {
  const re = e.reserveConfig;
  const check = 'reserve config';
  const crit = (message: string): Finding => ({ severity: 'CRITICAL', check, message: `reserve ${re.reserveIndex} ${re.address}: ${message}` });
  const high = (message: string): Finding => ({ severity: 'HIGH', check, message: `reserve ${re.reserveIndex} ${re.address}: ${message}` });
  const out: Finding[] = [];
  const derived = await findReserveAddresses(re.reserveIndex, { programAddress: e.program.id });
  if (derived.config !== re.address) out.push(crit(`expected-state address is not the ReserveConfig PDA ${derived.config} of reserve ${re.reserveIndex}`));
  if (derived.reserve !== e.reserve.tokenAccount) out.push(crit(`expected-state reserve token account ${e.reserve.tokenAccount} is not the reserve PDA ${derived.reserve}`));
  const acc = await src.account(re.address);
  if (!acc) return [...out, crit('account not found')];
  if (acc.owner !== e.program.id) return [...out, crit(`owned by ${acc.owner}, not the program ${e.program.id}`)];
  const r = getReserveConfigDecoder().decode(acc.data);
  const eq = (field: string, got: unknown, want: unknown, f: (m: string) => Finding) => {
    COMPARED_FIELDS.add(`reserve.${field}`);
    if (String(got) !== String(want)) out.push(f(`${field} is ${got}, expected ${want}`));
  };
  for (const f of ['status_flags', 'pending_operator', 'pending_operator_expires_at', 'pending_payments_account', 'pending_payments_at', 'pending_payments_expires_at', 'pending_treasury_account', 'pending_treasury_at', 'pending_treasury_expires_at']) COMPARED_FIELDS.add(`reserve.${f}`);
  eq('reserve_index', r.reserveIndex, re.reserveIndex, crit);
  eq('jurisdiction', new TextDecoder().decode(r.jurisdiction as Uint8Array), re.jurisdiction, crit);
  eq('reserve_mint', r.reserveMint, re.reserveMint, crit);
  eq('operator', r.operator, re.operator, crit);
  eq('payments_account', r.paymentsAccount, re.paymentsAccount, crit);
  eq('treasury_account', r.treasuryAccount, re.treasuryAccount, crit);
  // Audit #5 S-R4-2.
  eq('reserve_admin', r.reserveAdmin, re.reserveAdmin, crit);
  eq('share_mint', r.shareMint, derived.shareMint, crit);
  eq('reserve_token_program', r.reserveTokenProgram, re.reserveTokenProgram, crit);
  eq('mutav_capital_wallet', r.mutavCapitalWallet, re.mutavCapitalWallet, crit);
  eq('kyc_attester', r.kycAttester, re.kycAttester, crit);
  eq('attestation_program', r.attestationProgram, re.attestationProgram, crit);
  const hex = (b: ReadonlyUint8Array) => Buffer.from(b).toString('hex');
  eq('investor_allowlist_root', hex(r.investorAllowlistRoot), re.investorAllowlistRoot, high);
  eq('required_attestation_type', hex(r.requiredAttestationType), re.requiredAttestationType, high);
  eq('attester_epoch', r.attesterEpoch, re.attesterEpoch, high);
  eq('feature_flags', r.featureFlags, re.featureFlags, high);
  if (r.pendingOperator !== DEFAULT_PUBKEY) {
    out.push(pending(check, 'operator handover', r.pendingOperator, { expiresAt: r.pendingOperatorExpiresAt }, nowSecs, 'the admin cancels it with cancel_pending_operator'));
  }
  for (const [name, key, at, exp] of [
    ['payments destination', r.pendingPaymentsAccount, r.pendingPaymentsAt, r.pendingPaymentsExpiresAt],
    ['treasury destination', r.pendingTreasuryAccount, r.pendingTreasuryAt, r.pendingTreasuryExpiresAt],
  ] as const) {
    if (at !== 0n) out.push(pending(check, name, key, { readyAt: at, expiresAt: exp }, nowSecs, VETO_DESTINATION));
  }
  eq('sandboxed', (r.statusFlags & RESERVE_SANDBOX) !== 0, re.sandboxed, high);
  eq('coverage_ratio_bps', r.coverageRatioBps, re.coverageRatioBps, high);
  eq('max_cover_adjust_until', r.maxCoverAdjustUntil, re.maxCoverAdjustUntil, high);
  eq('product_mask', r.productMask, re.productMask, high);
  eq('risk_band_min', r.riskBandMin, re.riskBandMin, high);
  eq('risk_band_max', r.riskBandMax, re.riskBandMax, high);
  eq('close_delay_secs', r.closeDelaySecs, re.closeDelaySecs, high);
  eq('settle_grace_secs', r.settleGraceSecs, re.settleGraceSecs, high);
  eq('disabled_ops', r.disabledOps, re.disabledOps, high);
  // The external holdings slot (ADR 0041, ADR 0043) is built inert and the expected state names no slot
  // yet: a slot, a settlement floor below 100% or a maximum age of cached slot totals is a finding.
  eq('adapter_count', r.adapterCount, 0, high);
  eq('adapter_bitmap', r.adapterBitmap, 0, high);
  eq('max_held_bps', r.maxHeldBps, 0, high);
  eq('max_value_age_secs', r.maxValueAgeSecs, 0, high);
  if (r.adapterCount > 0) {
    const at = await externalSlotPda(re.address, { programAddress: e.program.id });
    const slot = await src.account(at);
    const problem = slot?.owner === e.program.id ? heldAboveCap(r.maxHeldBps, getExternalSlotDecoder().decode(slot.data).capBps) : `external slot ${at} cannot be read to compare its cap_bps with max_held_bps`;
    if (problem) out.push(high(problem));
  }
  // Every decoded cap, so one missing from the expected state is a finding, not a skipped field.
  for (const k of Object.keys(r.caps) as (keyof typeof r.caps)[]) if (k !== 'reserved') eq(`caps.${k}`, r.caps[k], re.caps[k as keyof typeof re.caps], high);
  out.push(...(await pendingConfigChange(src, e, re.address, `reserve ${re.reserveIndex}`, nowSecs)));
  return out;
}

/**
 * A pending config change (ADR 0038 d7) on `target`: CRITICAL while it can
 * still activate (it raises a risk limit after the delay unless vetoed),
 * HIGH once expired. Read from the transient `["pending_config", target]`.
 */
async function pendingConfigChange(
  src: WatchSource,
  e: ExpectedState,
  target: Address,
  label: string,
  nowSecs: number,
  protocol?: { admin: string; pauser: string; guardians: readonly string[] },
): Promise<Finding[]> {
  const check = 'pending config';
  const at = await pendingConfigPda(target, { programAddress: e.program.id });
  const acc = await src.account(at);
  if (!acc) return [];
  // Not a pending change (it cannot activate), but lamports parked there may block the next propose_config_change.
  if (acc.owner !== e.program.id) return [{ severity: 'HIGH', check, message: `${label}: ${at} owned by ${acc.owner}, not the program: not a pending change; check that the next propose_config_change can still create it` }];
  const p = getPendingConfigChangeDecoder().decode(acc.data);
  const params = p.params.map((x) => JSON.stringify(x, (_, v) => (typeof v === 'bigint' ? v.toString() : v))).join(', ');
  // A guardian removal or replacement, or the pauser's revocation, takes a vetoer away (audit #5 NEW-P2-1).
  // The removed key may not veto it: another guardian, the pauser or the admin must.
  const vetoers = p.params.flatMap((x) => (x.__kind === 'Guardian' ? [`guardian slot ${x.slot} ${x.old} → ${x.key}`] : x.__kind === 'RevokePauser' ? [`pauser ${x.old} revoked`] : []));
  const roles = vetoers.length ? `; changes the vetoers (${vetoers.join(', ')}; only the others can veto)` : '';
  // R5T-8: name who may veto, never the key being removed.
  const removed = p.params.flatMap((x) => (x.__kind === 'Guardian' && x.old !== DEFAULT_PUBKEY && x.old !== x.key ? [`guardian ${x.old}`] : x.__kind === 'RevokePauser' ? [`the pauser ${x.old}`] : []));
  const veto = removed.length ? `the admin or a vetoer other than ${removed.join(', ')} vetoes it with cancel_config_change before ready_at` : VETO_CONFIG;
  const f = pending(check, `${label} config change [${params}]${roles}`, target, { readyAt: p.readyAt, expiresAt: p.expiresAt }, nowSecs, veto);
  const out = [f];
  // Audit #5 R5P-1, NEW-P2-1: going under the floor of independent vetoers is CRITICAL on its own line.
  const left = protocol && vetoers.length ? independentVetoersAfter(protocol, p.params as never) : null;
  if (left && f.severity === 'CRITICAL' && left.length === 0) {
    out.push({ severity: 'CRITICAL', check, message: `${label} config change removes the last vetoer besides the admin: after it, nobody independent can veto a change; veto it (${veto}) unless another guardian is appointed first` });
  } else if (left && f.severity === 'CRITICAL' && left.length < MIN_INDEPENDENT_VETOERS) {
    out.push({ severity: 'CRITICAL', check, message: `${label} config change leaves ${left.length} vetoer besides the admin (${left.join(', ')}), under the floor of ${MIN_INDEPENDENT_VETOERS}: veto it (${veto}) unless the replacement is appointed first` });
  }
  // Audit #5 AV-P2-2 (delta re-review): a pending guardian that was used as an operator key. Activation
  // refuses it (RolesNotDistinct), so the proposal is a mistake or a probe. At most 3 reads.
  for (const x of p.params) {
    if (x.__kind !== 'Guardian' || x.key === DEFAULT_PUBKEY) continue;
    const marker = await src.account(await operatorKeyPda(x.key, { programAddress: e.program.id }));
    if (marker?.owner === e.program.id) out.push({ severity: 'HIGH', check, message: `${label} config change makes ${x.key} a guardian (slot ${x.slot}), but that key was used as an operator key (OperatorKey marker): activation will fail with RolesNotDistinct; veto it (${veto}) and find out who proposed it` });
  }
  return out;
}

/** sha256 of a `Product` account with `status` (byte 15) and `activated_at` (24..32) zeroed: the immutable bytes. */
export function productRulesHash(data: Uint8Array): string {
  const b = Uint8Array.from(data);
  b[15] = 0;
  b.fill(0, 24, 32);
  return createHash('sha256').update(b).digest('hex');
}

/** The product the reserve sells: a different status is HIGH; different rules (immutable bytes) are CRITICAL. */
export async function checkProduct(src: WatchSource, e: ExpectedState): Promise<Finding[]> {
  const pr = e.product;
  const at = await productPda(pr.productId, pr.version, { programAddress: e.program.id });
  const check = 'product';
  const label = `product ${pr.productId} v${pr.version} ${at}`;
  const acc = await src.account(at);
  if (!acc) return [{ severity: 'CRITICAL', check, message: `${label}: account not found` }];
  if (acc.owner !== e.program.id) return [{ severity: 'CRITICAL', check, message: `${label}: owned by ${acc.owner}, not the program ${e.program.id}` }];
  const out: Finding[] = [];
  const p = getProductDecoder().decode(acc.data);
  if (p.status !== pr.status) out.push({ severity: 'HIGH', check, message: `${label}: status is ${p.status}, expected ${pr.status}` });
  const h = productRulesHash(acc.data);
  if (h !== pr.rulesSha256) out.push({ severity: 'CRITICAL', check, message: `${label}: rules hash is ${h}, expected ${pr.rulesSha256}` });
  return out;
}

const VETO = 'veto before ready_at: docs/security/incident-response.md#veto-a-cover-adjustment';
/** At most this many pending adjustments are listed one by one. */
export const MAX_LISTED_ADJUSTMENTS = 20;

/** The program's bound for one leg: `⌊cover × (10,000 + cap) / 10,000⌋` (`max_adjusted_cover`). */
const capped = (cover: bigint, capBps: number) => (cover * (10_000n + BigInt(capBps))) / 10_000n;
/** The largest leg raise in bps, rounded up. */
function stepBps(legs: [bigint, bigint][]): bigint {
  let max = 0n;
  for (const [old, next] of legs) if (old > 0n && next > old) {
    const bps = ((next - old) * 10_000n + old - 1n) / old;
    if (bps > max) max = bps;
  }
  return max;
}

/**
 * The agency key of the guarantee at `guarantee` (audit #5 S-R4-1): the book
 * whose key derives `guaranteePda(reserveConfig, key, agencySeq)`, or null.
 * Only the program's own books are read, so the pauser needs no key from the
 * operator side.
 */
export async function recoverAgencyKey(
  reserveConfig: Address,
  guarantee: Address,
  agencySeq: number,
  books: readonly { data: Pick<AgencyBook, 'agencyKey' | 'nextAgencySeq'> }[],
  o: { programAddress: Address },
): Promise<Uint8Array | null> {
  for (const b of books) {
    if (b.data.nextAgencySeq <= agencySeq) continue;
    if ((await guaranteePda(reserveConfig, b.data.agencyKey, agencySeq, o)) === guarantee) return Uint8Array.from(b.data.agencyKey);
  }
  return null;
}

/**
 * Pending cover adjustments (ADR 0032; audit #3 NEW-R3-6; audit #4 S-1).
 * Read from the transient `PendingAdjustment` accounts, never by scanning
 * every guarantee. The pauser or a guardian may veto each one during the
 * product's delay, so each is HIGH with its guarantee, step and `ready_at`.
 * CRITICAL is a rate: more than `pendingAdjustments.alertCount` proposed in
 * the window, or more than that many at the full effective cap
 * (`min(reserve cap, protocol ceiling)`) in the window: the pattern of a
 * compromised operator key.
 */
export async function checkPendingAdjustments(src: WatchSource, e: ExpectedState, nowSecs: number): Promise<Finding[]> {
  const check = 'pending adjustments';
  const programId = e.program.id;
  const protocol = await read(src, e.protocol.address, programId, (b) => getProtocolConfigDecoder().decode(b), 'protocol');
  const reserve = await read(src, e.reserveConfig.address, programId, (b) => getReserveConfigDecoder().decode(b), 'reserve config');
  const cap = Math.min(reserve.caps.maxCoverAdjustBps, protocol.maxCoverAdjustBpsCeiling);
  const products = new Map<string, Product>();
  const out: Finding[] = [];
  const rows: { address: Address; guarantee: Address; agencySeq: number; legs: [bigint, bigint][]; step: bigint; atCap: boolean; pendingAt: bigint; readyAt: bigint }[] = [];
  for (const pa of await src.pendingAdjustments(programId)) {
    const gAcc = await src.account(pa.data.guarantee);
    if (!gAcc || gAcc.owner !== programId) {
      out.push({ severity: 'HIGH', check, message: `pending adjustment ${pa.address} names guarantee ${pa.data.guarantee}, which is not a live MUTAV account` });
      continue;
    }
    const g: Guarantee = getGuaranteeDecoder().decode(gAcc.data);
    const key = `${g.productId}/${g.productVersion}`;
    if (!products.has(key)) {
      const at = await productPda(g.productId, g.productVersion, { programAddress: programId });
      products.set(key, await read(src, at, programId, (b) => getProductDecoder().decode(b), 'product'));
    }
    // shortcut: one reserve on devnet; the guarantee's seeds (not its data) bind it to a reserve, so a second reserve's adjustments count here too. Split per reserve with the indexer.
    const legs = g.legs.map((l, i) => [l.cover, pa.data.covers[i] ?? 0n] as [bigint, bigint]).filter(([o, n]) => o !== 0n || n !== 0n);
    const pendingAt = BigInt(pa.data.pendingAt);
    rows.push({
      address: pa.address,
      guarantee: pa.data.guarantee,
      agencySeq: g.agencySeq,
      legs,
      step: stepBps(legs),
      atCap: cap > 0 && legs.some(([old, next]) => next > old && next === capped(old, cap)),
      pendingAt,
      readyAt: pendingAt + products.get(key)!.adjustDelaySecs,
    });
  }
  rows.sort((a, b) => (a.readyAt < b.readyAt ? -1 : a.readyAt > b.readyAt ? 1 : 0));
  const books = rows.length ? await src.agencyBooks(programId) : [];
  for (const p of rows.slice(0, MAX_LISTED_ADJUSTMENTS)) {
    const key = await recoverAgencyKey(e.reserveConfig.address, p.guarantee, p.agencySeq, books, { programAddress: programId });
    const agency = key ? `--agency-key ${Buffer.from(key).toString('hex')}` : '(no agency book derives this guarantee: check the reserve)';
    const ready = p.readyAt <= BigInt(nowSecs) ? ' (READY NOW: anyone can finalize it)' : '';
    const legs = p.legs.map(([o, n], i) => `leg ${i + 1} ${o} → ${n}`).join(', ');
    out.push({
      severity: 'HIGH',
      check,
      message:
        `guarantee ${p.guarantee} (agency_seq ${p.agencySeq}): pending cover adjustment ${p.address}, ${legs}, ` +
        `step ${p.step} bps${p.atCap ? ` (the full cap, ${cap} bps)` : ''}; proposed ${iso(p.pendingAt)}, ready_at ${iso(p.readyAt)}${ready}. ` +
        `Check it against the lease index; ${VETO} (bun run cancel-cover-adjustment --guarantee ${p.guarantee} ${agency})`,
    });
  }
  if (rows.length > MAX_LISTED_ADJUSTMENTS) {
    out.push({ severity: 'HIGH', check, message: `${rows.length - MAX_LISTED_ADJUSTMENTS} more pending adjustments (listing stops at ${MAX_LISTED_ADJUSTMENTS})` });
  }
  const { alertCount, windowSecs } = e.pendingAdjustments;
  const recent = rows.filter((p) => p.pendingAt >= BigInt(nowSecs - windowSecs));
  const recentAtCap = recent.filter((p) => p.atCap).length;
  const hours = (windowSecs / 3600).toFixed(1);
  if (recent.length > alertCount) {
    out.push({ severity: 'CRITICAL', check, message: `${recent.length} cover adjustments proposed in the last ${hours} h, above ${alertCount}: treat as an operator compromise (revoke_operator, then ${VETO})` });
  }
  if (recentAtCap > alertCount) {
    out.push({ severity: 'CRITICAL', check, message: `${recentAtCap} cover adjustments at the full cap (${cap} bps) proposed in the last ${hours} h, above ${alertCount}: treat as an operator compromise (revoke_operator, then ${VETO})` });
  }
  return out;
}

/** ADR 0038 limits: alert when one is this used (percent). */
export const LIMIT_ALERT_PCT = 70n;
/** At most this many agencies near their exposure limit are listed one by one. */
export const MAX_LISTED_AGENCIES = 20;
/** The program's `RESERVE_DECIMALS`: the new-cover ring counts whole units. */
const UNIT = 1_000_000n;
/** Base units of a 6-decimal amount (BRS, shares) as units: 1234500000 → "1,234.5". */
export const units = (v: bigint) => {
  const frac = (v % UNIT).toString().padStart(6, '0').replace(/0+$/, '');
  return `${(v / UNIT).toLocaleString('en-US')}${frac ? `.${frac}` : ''}`;
};

const pct = (used: bigint, cap: bigint) => (used * 100n) / cap;

/**
 * Use of the ADR 0038 limits, each HIGH from `LIMIT_ALERT_PCT` of its cap:
 * the new-cover window against `max_new_cover_per_period` (d2; at the cap
 * `register_guarantee` and `finalize_cover_adjustment` are refused), open
 * provisions against `max_open_provisions` (d5; `file_claim` refused), and
 * each agency's remaining cover against its `exposure_limit` (d3). Caps at 0
 * are off. Pending config changes are CRITICAL in `checkReserveConfig`.
 */
export async function checkLimits(src: WatchSource, e: ExpectedState, nowSecs: number): Promise<Finding[]> {
  const check = 'limits';
  const programId = e.program.id;
  const re = e.reserveConfig;
  const reserve = await read(src, re.address, programId, (b) => getReserveConfigDecoder().decode(b), 'reserve config');
  const { state: stateAt } = await findReserveAddresses(re.reserveIndex, { programAddress: programId });
  const state = await read(src, stateAt, programId, (b) => getVaultStateDecoder().decode(b), 'vault state');
  const label = `reserve ${re.reserveIndex}`;
  const out: Finding[] = [];
  const cover = reserve.caps.maxNewCoverPerPeriod;
  if (cover > 0n) {
    // The ring as `register_guarantee` would roll it now (same roll as the claim window).
    const used = UNIT * claimWindowPaid({ claimDayBuckets: state.newCoverDayBuckets.map(BigInt), claimDayAnchor: BigInt(state.newCoverDayAnchor) }, BigInt(nowSecs));
    if (pct(used, cover) >= LIMIT_ALERT_PCT) {
      out.push({ severity: 'HIGH', check, message: `${label}: new cover in the last 31 days is ${used}, ${pct(used, cover)}% of max_new_cover_per_period ${cover}; at the cap new guarantees and cover raises are refused. Confirm the growth is real, or raise the budget (propose_config_change, under delay)` });
    }
  }
  const prov = reserve.caps.maxOpenProvisions;
  if (prov > 0n && pct(state.provisions, prov) >= LIMIT_ALERT_PCT) {
    out.push({ severity: 'HIGH', check, message: `${label}: open provisions ${state.provisions}, ${pct(state.provisions, prov)}% of max_open_provisions ${prov}; at the cap file_claim is refused (pay_claim never is). Pay, approve or withdraw the filed claims, or raise the cap (propose_config_change)` });
  }
  // shortcut: one reserve on devnet; a book's seeds (not its data) bind it to a reserve, so a second reserve's books count here too. Split per reserve, and read from the platform event indexer instead of getProgramAccounts at scale (one book per agency).
  const near = (await src.agencyBooks(programId))
    .filter((b) => b.data.exposureLimit > 0n && pct(b.data.remainingCoverSum, b.data.exposureLimit) >= LIMIT_ALERT_PCT)
    .sort((a, b) => Number(pct(b.data.remainingCoverSum, b.data.exposureLimit) - pct(a.data.remainingCoverSum, a.data.exposureLimit)));
  for (const b of near.slice(0, MAX_LISTED_AGENCIES)) {
    const k = Buffer.from(b.data.agencyKey).toString('hex');
    out.push({ severity: 'HIGH', check, message: `agency ${k} (book ${b.address}): remaining cover ${b.data.remainingCoverSum}, ${pct(b.data.remainingCoverSum, b.data.exposureLimit)}% of its exposure_limit ${b.data.exposureLimit}; at the limit its new cover is refused` });
  }
  if (near.length > MAX_LISTED_AGENCIES) out.push({ severity: 'HIGH', check, message: `${near.length - MAX_LISTED_AGENCIES} more agencies near their exposure limit (listing stops at ${MAX_LISTED_AGENCIES})` });
  return out;
}

/** An untracked surplus above this, in a reserve token account, is HIGH (the R$10 dust line, ADR 0024 runbook). */
export const UNSOLICITED_ALERT_UNITS = 10n * UNIT;
/** Unsolicited money waits at most this long for a return request before it is booked (ADR 0024 §4). */
export const UNSOLICITED_MAX_AGE_SECS = 30 * 86_400;
/** Signatures of `unsolicited` read per page, and pages at most, to date its balance (audit #5 R5T-6). */
export const UNSOLICITED_SCAN_LIMIT = 100;
export const UNSOLICITED_SCAN_PAGES = 5;

const tokenAmount = (data: Uint8Array) => new DataView(data.buffer, data.byteOffset).getBigUint64(64, true);

/**
 * Unsolicited money (ADR 0024 runbook), both HIGH: an untracked surplus
 * above `UNSOLICITED_ALERT_UNITS` in `reserve`, `pending_deposits` or
 * `claims` (run `skim`), and a balance in `unsolicited` older than 30 days
 * (return or book it). The R$10 dust line is a balance rule (ADR 0024), so
 * the question is whether the balance was at or below R$10 at any time in
 * the last 30 days (audit #5 R5T-6): the transactions of `unsolicited` in
 * those 30 days are walked newest first (`dustAge`). A post-balance at most
 * R$10 among them is a low point, and the money is younger than 30 days;
 * with none, the balance the 30 days opened with decides. A balance at or
 * below R$10 now is not reported; many small transfers that add up above it
 * are. A transaction with no post-balance for the account is skipped, never
 * taken as a low point; one inside the 30 days that the RPC lists but does
 * not serve fails the check (`WatchSource.transaction` throws): skipped, it
 * could hide a low point or the balance the window opened with. History
 * older than 30 days is not read.
 * Limit: `UNSOLICITED_SCAN_LIMIT` × `UNSOLICITED_SCAN_PAGES` signatures; with
 * no low point in them the balance is reported as older than the scan.
 */
export async function checkUnsolicited(src: WatchSource, e: ExpectedState, nowSecs: number): Promise<Finding[]> {
  const check = 'unsolicited';
  const programId = e.program.id;
  const re = e.reserveConfig;
  const at = await findReserveAddresses(re.reserveIndex, { programAddress: programId });
  const state = await read(src, at.state, programId, (b) => getVaultStateDecoder().decode(b), 'vault state');
  const balance = async (a: Address) => {
    const acc = await src.account(a);
    if (!acc) throw new Error(`token account ${a} not found`);
    return tokenAmount(acc.data);
  };
  const label = `reserve ${re.reserveIndex}`;
  const out: Finding[] = [];
  for (const [name, a, tracked] of [
    ['reserve', at.reserve, state.brsBalance],
    ['pending_deposits', at.pendingDeposits, state.pendingDepositsTotal],
    ['claims', at.claims, state.claimableAssetsTotal],
  ] as const) {
    const surplus = (await balance(a)) - tracked;
    if (surplus > UNSOLICITED_ALERT_UNITS) {
      out.push({ severity: 'HIGH', check, message: `${label}: ${name} ${a} holds ${units(surplus)} BRS untracked above its tracked ${units(tracked)} BRS; run skim, then return or book it (docs/security/incident-response.md#unsolicited-money-and-backstops)` });
    }
  }
  const held = await balance(at.unsolicited);
  if (held <= UNSOLICITED_ALERT_UNITS) return out;
  const windowStart = nowSecs - UNSOLICITED_MAX_AGE_SECS;
  const age = await dustAge(src, at.unsolicited, held, windowStart);
  if (age !== null) {
    const when =
      age === 'beyond'
        ? `older than the last ${UNSOLICITED_SCAN_LIMIT * UNSOLICITED_SCAN_PAGES} transactions`
        : `since before ${iso(windowStart)} (above R$10 for the whole 30 days read; older history is not read)`;
    out.push({ severity: 'HIGH', check, message: `${label}: unsolicited ${at.unsolicited} holds money ${when}, past the 30-day return window; book it (book_unsolicited) or return it (return_unsolicited)` });
  }
  return out;
}

/** The account's balance on one side of `tx`, or null when the transaction carries none for it. */
function tokenBalance(tx: TxBalances, side: 'pre' | 'post', tokenAccount: string): bigint | null {
  const i = tx.accountKeys.indexOf(tokenAccount);
  const b = i < 0 ? undefined : tx[side].find((x) => x.accountIndex === i);
  return b ? BigInt(b.amount) : null;
}

/**
 * Whether `account`, holding `held` (above the dust line), has been above
 * the line since before `windowStart` (audit #5 R5T-6). The walk reads the
 * transactions of the window only, newest first:
 *
 * - a post-balance at or below R$10 inside the window: null (the money is
 *   younger than the window);
 * - none, and an older transaction exists: the balance the window opened
 *   with decides. It is the pre-balance of the oldest transaction read (the
 *   balance does not move between two transactions of the account), or
 *   `held` when the window holds none. Above the line: `window`;
 * - `beyond`: no low point in the scanned pages, or no dated history.
 *
 * Nothing older than `windowStart` is fetched: the rule does not need it,
 * and a node that pruned old transactions would fail the run on each of them
 * for as long as the money stays.
 */
async function dustAge(src: WatchSource, account: Address, held: bigint, windowStart: number): Promise<'window' | 'beyond' | null> {
  let after: number | null = null;
  let opened = held;
  let before: string | undefined;
  for (let page = 0; page < UNSOLICITED_SCAN_PAGES; page++) {
    const sigs = await src.signatures(account, { before, limit: UNSOLICITED_SCAN_LIMIT });
    const old = sigs.findIndex((x) => x.blockTime !== null && x.blockTime < windowStart);
    const ok = (old < 0 ? sigs : sigs.slice(0, old)).filter((x) => !x.err);
    // A batch at a time: the walk stops at the first low point, so it never fetches a whole page past it.
    for (let i = 0; i < ok.length; i += FETCH_CONCURRENCY) {
      const batch = ok.slice(i, i + FETCH_CONCURRENCY);
      const txs = await pooled(batch, (x) => src.transaction(x.signature));
      for (const [j, sig] of batch.entries()) {
        const post = tokenBalance(txs[j]!, 'post', account);
        if (post === null) continue;
        if (post <= UNSOLICITED_ALERT_UNITS) return null;
        after = sig.blockTime;
        // No pre-balance: the account held no tokens before this transaction.
        opened = tokenBalance(txs[j]!, 'pre', account) ?? 0n;
      }
    }
    if (old >= 0) return opened > UNSOLICITED_ALERT_UNITS ? 'window' : null;
    // History ends inside the window: the account opened above the line, or was created by the oldest one read.
    if (sigs.length < UNSOLICITED_SCAN_LIMIT) return after === null ? 'beyond' : null;
    before = sigs.at(-1)?.signature;
  }
  return 'beyond';
}

/**
 * `getTransaction` calls in flight at once. The scans fetch one transaction
 * per signature, and one at a time a busy week does not fit the watch job's
 * 15 minutes; more than a few at once bursts past an RPC's rate limit (the
 * source retries each HTTP 429 with backoff).
 */
export const FETCH_CONCURRENCY = 6;

/** `f` over `items`, in order, `FETCH_CONCURRENCY` at a time. The first rejection fails the call and starts no further batch. */
async function pooled<T, R>(items: readonly T[], f: (x: T) => Promise<R>): Promise<R[]> {
  const out: R[] = [];
  for (let i = 0; i < items.length; i += FETCH_CONCURRENCY) out.push(...(await Promise.all(items.slice(i, i + FETCH_CONCURRENCY).map(f))));
  return out;
}

type ScanBound = { pageSize?: number; maxPages?: number };

/** How far one walk of an account's signatures got. */
type WalkEnd = {
  /** Signatures read inside the window, failed ones included. */
  read: number;
  /** False when the walk stopped at `pageSize × maxPages` before it left the window. */
  complete: boolean;
  /** Block time of the oldest signature read. */
  oldest: number | null;
};
/** What `load` returned for each successful transaction, newest first. */
type Walk<T> = WalkEnd & { rows: { sig: SignatureInfo; value: T }[] };

/**
 * Walks `address`'s signatures newest first back to `since`, at most
 * `pageSize × maxPages`, and loads every successful transaction once
 * (`FETCH_CONCURRENCY` at a time). A missing block time counts as inside the
 * window. A transaction the source cannot serve throws: the walk never skips.
 */
async function walk<T>(src: WatchSource, address: Address, since: number, o: ScanBound, load: (signature: string) => Promise<T>): Promise<Walk<T>> {
  const pageSize = o.pageSize ?? 100;
  const maxPages = o.maxPages ?? 5;
  const w: Walk<T> = { rows: [], read: 0, complete: false, oldest: null };
  let before: string | undefined;
  for (let page = 0; page < maxPages; page++) {
    const sigs = await src.signatures(address, { before, limit: pageSize });
    const old = sigs.findIndex((x) => x.blockTime !== null && x.blockTime < since);
    const inWindow = old < 0 ? sigs : sigs.slice(0, old);
    const ok = inWindow.filter((x) => !x.err);
    const values = await pooled(ok, (x) => load(x.signature));
    ok.forEach((sig, i) => w.rows.push({ sig, value: values[i]! }));
    w.read += inWindow.length;
    w.oldest = inWindow.filter((x) => x.blockTime !== null).at(-1)?.blockTime ?? w.oldest;
    if (old >= 0 || sigs.length < pageSize) return { ...w, complete: true };
    before = sigs.at(-1)?.signature;
  }
  return w;
}

/** One MUTAV event with its transaction's signature and block time. */
export type SeenEvent = { name: string; event: Record<string, unknown>; signature: string; blockTime: number | null };
/** The MUTAV events of an account's transactions back to a window start, newest first. */
export type EventScan = WalkEnd & { events: SeenEvent[] };

async function scanEvents(src: WatchSource, programId: Address, address: Address, since: number, o: ScanBound): Promise<EventScan> {
  const { rows, ...w } = await walk(src, address, since, o, (signature) => src.mutavEvents(signature, programId));
  return { ...w, events: rows.flatMap(({ sig, value }) => value.map((ev) => ({ name: ev.name, event: ev.event, signature: sig.signature, blockTime: sig.blockTime }))) };
}

/** Inside the last `windowSecs`; a missing block time counts as inside. */
const within = (ev: SeenEvent, nowSecs: number, windowSecs: number) => ev.blockTime === null || ev.blockTime >= nowSecs - windowSecs;

const scanIncomplete = (check: string, label: string, scan: WalkEnd, what: string): Finding => ({
  severity: 'HIGH',
  check,
  message: `${label}: scan incomplete: ${scan.read} signatures read, window not covered; ${what}`,
});

/**
 * The reserve state scan's safety cap: 1 000 signatures a page (the RPC's
 * maximum) and 10 pages. It pages to the window start, so a burst of cheap
 * `refresh` writes cannot push an event out of view; only more than 10 000
 * state transactions in 7 d stop it, and that is HIGH (re-audit).
 */
export const STATE_SCAN = { pageSize: 1000, maxPages: 10 };

/**
 * A walk of the reserve state's transactions back `windowSecs`, for the
 * event checks. The watch runs two: the last `reserve.outflowWindowSecs`
 * (7 h) for `checkUnsolicitedMoves` and `checkImmediateLoosenings`, then the
 * 7 d of `checkBeneficiaryChangesOnChain`. The source keeps each transaction
 * for the run, so the second walk fetches none of the first's again; and a
 * transaction older than 7 h that the RPC does not serve fails the 7 d
 * check only, never the two that report what happened since the last run.
 * The reserve state is the one fixed account that `amend_refs`,
 * `classify_unsolicited`, `return_unsolicited`, `promote_reserve` and
 * `set_allowlist_root` all take.
 * Expected `getTransaction` calls per run: docs/security/governance-watch.md.
 * shortcut: every run re-reads the whole window (no cursor is kept between runs), and over 10 000 state transactions a week hits the cap every run; keep a cursor, or feed the events from the platform event indexer, before the reserve nears that.
 */
export async function scanReserveState(src: WatchSource, e: ExpectedState, nowSecs: number, windowSecs: number, o: ScanBound = STATE_SCAN): Promise<EventScan> {
  const at = await findReserveAddresses(e.reserveConfig.reserveIndex, { programAddress: e.program.id });
  return scanEvents(src, e.program.id, at.state, nowSecs - windowSecs, o);
}

/**
 * A reserve state scan stopped at its cap is one HIGH, for the three checks
 * that read it: what is older than the point it reached was not read. The
 * message says, for each window, whether the scan got past its start. A
 * window is covered only when the oldest signature read is older than its
 * start (one at the very start could have unread neighbours of the same second).
 */
export function stateScanFindings(scan: EventScan, e: ExpectedState, nowSecs: number): Finding[] {
  if (scan.complete) return [];
  const covered = (windowSecs: number) => (scan.oldest !== null && scan.oldest < nowSecs - windowSecs ? 'covered' : 'NOT covered');
  const short = e.reserve.outflowWindowSecs;
  const long = DEFAULT_BENEFICIARY_CHANGES.windowSecs;
  const reached = scan.oldest === null ? '' : `, at ${iso(scan.oldest)}`;
  return [
    scanIncomplete(
      'reserve state scan',
      `reserve ${e.reserveConfig.reserveIndex}`,
      scan,
      `the reserve state scan stopped at the bound${reached}, and nothing older was read: ${(short / 3600).toFixed(1)} h window ${covered(short)} (unsolicited moves, immediate loosenings); ${(long / 86_400).toFixed(1)} d window ${covered(long)} (beneficiary changes)`,
    ),
  ];
}

/**
 * Unsolicited money moved by the admin (audit #5 R5P-2): `classify_unsolicited`
 * and `return_unsolicited` act at once, outside the config delay, so every
 * `UnsolicitedClassified` and `UnsolicitedReturned` in the last
 * `reserve.outflowWindowSecs` (longer than the 6 h schedule, so each run
 * covers the time since the last) is HIGH: check it against the runbook.
 * Reads the 7 h reserve state scan (`scanReserveState`).
 */
export function checkUnsolicitedMoves(scan: EventScan, e: ExpectedState, nowSecs: number): Finding[] {
  const check = 'unsolicited moves';
  const label = `reserve ${e.reserveConfig.reserveIndex}`;
  const out: Finding[] = [];
  for (const ev of scan.events) {
    if (!within(ev, nowSecs, e.reserve.outflowWindowSecs)) continue;
    const x = ev.event;
    const sig = ev.signature;
    if (ev.name === 'UnsolicitedClassified') {
      out.push({ severity: 'HIGH', check, message: `${label}: classify_unsolicited moved ${units(x.amount as bigint)} BRS from the income inbox to unsolicited (${sig}); confirm every issuer statement of the period was swept first` });
    } else if (ev.name === 'UnsolicitedReturned') {
      const burn = x.destination === DEFAULT_PUBKEY;
      // Audit #5 R5T-8: BRS and shares (both 6 decimals) in units; lamports and foreign tokens raw, with the mint.
      const amount = x.amount as bigint;
      const shown =
        x.source === 3 ? `${amount} lamports` : x.source === 2 ? `${amount} base units of mint ${x.mint}` : x.source === 1 ? `${units(amount)} shares` : `${units(amount)} BRS`;
      const what = burn ? `burned ${units(amount)} surplus shares` : `returned ${shown} (source ${x.source}) to ${x.destination}`;
      out.push({ severity: 'HIGH', check, message: `${label}: return_unsolicited ${what} (${sig}); confirm it with the return runbook (sender screened, ref_hash = sha256 of the original transfer's signature)` });
    }
  }
  return out;
}

/** `Product.status` ACTIVE. */
const PRODUCT_ACTIVE = 1;

/**
 * Loosenings that take effect at once by design (audit #5 NEW-P2-2; spec
 * §5.10, known limitations): `promote_reserve` (`ReservePromoted`) and
 * `set_allowlist_root` (`AllowlistRootUpdated`) on the reserve state,
 * `unpause` (`Unpaused`) on the `ProtocolConfig`. A product version waits
 * the config delay from its creation, so `create_product` (`ProductCreated`)
 * is the alert that leaves time to veto (retire the draft), and its
 * activation (`ProductStatusChanged` to ACTIVE) is still reported. Each one
 * in the last `reserve.outflowWindowSecs` is HIGH: confirm it was a planned
 * admin act. The reserve's events come from the 7 h reserve state scan
 * (`scanReserveState`); the `ProtocolConfig`'s from its own walk of that
 * window, at most `pageSize × maxPages` signatures (500), and a walk stopped
 * at that bound is HIGH too.
 */
export async function checkImmediateLoosenings(
  src: WatchSource,
  scan: EventScan,
  e: ExpectedState,
  nowSecs: number,
  o: ScanBound = {},
): Promise<Finding[]> {
  const check = 'immediate loosenings';
  const windowSecs = e.reserve.outflowWindowSecs;
  const label = `reserve ${e.reserveConfig.reserveIndex}`;
  const confirm = 'takes effect at once, without the config delay: confirm it was a planned admin act (an intent file), else pause and treat as an admin compromise';
  const out: Finding[] = [];
  const high = (message: string) => out.push({ severity: 'HIGH', check, message });
  for (const ev of scan.events) {
    if (!within(ev, nowSecs, windowSecs)) continue;
    const sig = ev.signature;
    if (ev.name === 'ReservePromoted') high(`${label}: promote_reserve (${sig}) ${confirm}`);
    else if (ev.name === 'AllowlistRootUpdated') high(`${label}: set_allowlist_root to ${Buffer.from(ev.event.root as Uint8Array).toString('hex')} (${sig}) ${confirm}`);
  }
  const protocol = await scanEvents(src, e.program.id, e.protocol.address, nowSecs - windowSecs, o);
  for (const ev of protocol.events) {
    const x = ev.event;
    const sig = ev.signature;
    if (ev.name === 'Unpaused') high(`protocol: unpause by ${x.by} (${sig}) ${confirm}`);
    else if (ev.name === 'ProductCreated') {
      high(`protocol: create_product ${x.product} (${sig}): a draft activates after the config delay; if it was not planned, retire it (retire_product, pauser or guardian) before then`);
    }
    else if (ev.name === 'ProductStatusChanged' && Number(x.status) === PRODUCT_ACTIVE) {
      high(`protocol: activate_product ${x.productId} v${x.productVersion} (${x.product}) by ${x.by} (${sig}) ${confirm}`);
    }
  }
  if (!protocol.complete) out.push(scanIncomplete(check, 'protocol', protocol, 'the scan for unpause/activate_product stopped at the bound'));
  return out;
}

/**
 * A durable nonce account whose authority is a multisig member lets a
 * pre-signed approval be replayed at any later time (the Drift 2026
 * precursor). Any such account is HIGH.
 */
export async function checkNonces(src: WatchSource, members: Address[]): Promise<Finding[]> {
  const out: Finding[] = [];
  for (const m of [...new Set(members)]) {
    for (const n of await src.nonceAccountsWithAuthority(m)) {
      out.push({ severity: 'HIGH', check: 'nonces', message: `durable nonce account ${n} has multisig member ${m} as its authority; never sign with a durable nonce` });
    }
  }
  return out;
}

/** Net change of `tokenAccount` in one transaction (post minus pre, base units). */
export function balanceDelta(tx: TxBalances, tokenAccount: string): bigint {
  const i = tx.accountKeys.indexOf(tokenAccount);
  if (i < 0) return 0n;
  const at = (xs: TxBalances['pre']) => BigInt(xs.find((b) => b.accountIndex === i)?.amount ?? '0');
  return at(tx.post) - at(tx.pre);
}

export type OutflowScan = { findings: Finding[]; scanned: number; total: bigint };

/**
 * Sums the reserve token account's outflows over the last `windowSecs`:
 * `getSignaturesForAddress` (newest first, bounded pages), then each
 * successful transaction's pre/post token balances, which count every
 * transfer out, CPIs included. Over the threshold is HIGH; so is a scan that
 * hits the page bound before leaving the window. A transaction the RPC lists
 * but does not serve fails the check (`WatchSource.transaction` throws).
 */
export async function checkOutflows(
  src: WatchSource,
  e: ExpectedState['reserve'],
  nowSecs: number,
  o: ScanBound = {},
): Promise<OutflowScan> {
  const w = await walk(src, e.tokenAccount, nowSecs - e.outflowWindowSecs, o, (signature) => src.transaction(signature));
  const outflows = w.rows
    .map(({ sig, value }) => ({ signature: sig.signature, amount: -balanceDelta(value, e.tokenAccount) }))
    .filter((x) => x.amount > 0n);
  const scanned = w.read;
  const findings: Finding[] = [];
  const total = outflows.reduce((a, x) => a + x.amount, 0n);
  const hours = (e.outflowWindowSecs / 3600).toFixed(1);
  if (!w.complete) {
    findings.push({
      severity: 'HIGH',
      check: 'outflows',
      message: `reserve token account ${e.tokenAccount}: more than ${scanned} transactions in the last ${hours} h; the scan stopped at the page bound (outflows counted so far: ${total})`,
    });
  }
  if (total > e.outflowAlertThreshold) {
    const top = [...outflows].sort((a, b) => (b.amount > a.amount ? 1 : b.amount < a.amount ? -1 : 0)).slice(0, 5);
    findings.push({
      severity: 'HIGH',
      check: 'outflows',
      message: `reserve token account ${e.tokenAccount}: ${total} base units left in the last ${hours} h, above the alert threshold ${e.outflowAlertThreshold} (largest: ${top.map((x) => `${x.signature} ${x.amount}`).join('; ')})`,
    });
  }
  return { findings, scanned, total };
}

/** ADR 0036 decision 15c: beneficiary changes per agency, before an alert. */
export const DEFAULT_BENEFICIARY_CHANGES = { alertCount: 3, windowSecs: 7 * 86_400 };

/** `amend_refs` reason 3 (ADR 0036 decision 15c). */
export const AMEND_BENEFICIARY_CHANGE = 3;

/** One `RefsAmended` event with the block time of its transaction. */
export type RefsAmendedSeen = { agencyKey: Uint8Array; agencySeq: number; reason: number; blockTime: number | null; signature: string };

/**
 * Beneficiary changes (`RefsAmended` with reason 3) per agency in the last
 * `windowSecs`: more than `alertCount` for one agency is CRITICAL. A new
 * mandate moves no money on chain (the program pays only the payments
 * account), so there is no delay or veto (D14); the rate is the signal of a
 * compromised operator or platform redirecting off-chain payouts. A missing
 * block time counts as inside the window.
 */
export function checkBeneficiaryChanges(
  events: readonly RefsAmendedSeen[],
  nowSecs: number,
  cfg: { alertCount: number; windowSecs: number } = DEFAULT_BENEFICIARY_CHANGES,
): Finding[] {
  const since = nowSecs - cfg.windowSecs;
  const byAgency = new Map<string, Set<string>>();
  for (const ev of events) {
    if (ev.reason !== AMEND_BENEFICIARY_CHANGE || (ev.blockTime !== null && ev.blockTime < since)) continue;
    const k = Buffer.from(ev.agencyKey).toString('hex');
    if (!byAgency.has(k)) byAgency.set(k, new Set());
    byAgency.get(k)!.add(`${ev.signature}:${ev.agencySeq}`);
  }
  const days = (cfg.windowSecs / 86_400).toFixed(1);
  return [...byAgency]
    .filter(([, seen]) => seen.size > cfg.alertCount)
    .map(([k, seen]) => ({
      severity: 'CRITICAL' as const,
      check: 'beneficiary changes',
      message: `agency ${k}: ${seen.size} beneficiary changes (amend_refs reason 3) in the last ${days} d, above ${cfg.alertCount}: check each new mandate with the agency before any payout; if unexplained, treat as an operator compromise (revoke_operator)`,
    }));
}

/**
 * `checkBeneficiaryChanges` over the chain: the `RefsAmended` events of the
 * reserve state scan (`scanReserveState`) over the rule's own 7 d
 * (`DEFAULT_BENEFICIARY_CHANGES.windowSecs`; a 7 h scan would miss one change
 * a day). A scan stopped at its cap is reported once, as HIGH.
 * The reserve state is the one fixed account every `amend_refs` writes: the
 * guarantee and agency book are per guarantee and per agency (not known to
 * the watch), and the operator key misses changes signed before a rotation.
 */
export function checkBeneficiaryChangesOnChain(scan: EventScan, nowSecs: number): Finding[] {
  const seen: RefsAmendedSeen[] = scan.events
    .filter((ev) => ev.name === 'RefsAmended')
    .map((ev) => ({ agencyKey: ev.event.agencyKey as Uint8Array, agencySeq: Number(ev.event.agencySeq), reason: Number(ev.event.reason), blockTime: ev.blockTime, signature: ev.signature }));
  return checkBeneficiaryChanges(seen, nowSecs);
}
