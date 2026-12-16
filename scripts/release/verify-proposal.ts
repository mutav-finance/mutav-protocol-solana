/**
 * Independent check of a Squads v4 proposal before a member approves it
 * (audit NEW-R3-1, NEW-R3-2, S9, S14; spec §14.5 step 7;
 * docs/security/verify-proposal.md). Run it on your own machine, against an
 * RPC you chose, never through the reserve app:
 *
 *   bun scripts/release/verify-proposal.ts --cluster <devnet|localnet> --rpc <url> \
 *     --multisig <pubkey> --index <n> --intent governance/intents/<cluster>/<ms>/<n>.json \
 *     [--so target/deploy/mutav.so]   # required for upgrades
 *     [--expected governance/expected-state.<cluster>.json]   # the default
 *     [--transfer-sig <sig>]          # required for a return_unsolicited: the record check (audit #5 R5T-2)
 *     [--new-admin-multisig <pubkey>] # required for a propose_admin: the multisig whose vault is the new key (ADR 0040)
 *
 * It reads the Multisig, the VaultTransaction or ConfigTransaction at the
 * index, and the Proposal from the RPC; decodes every instruction or config
 * action; compares them with the intent file committed before the proposal
 * existed; and for an upgrade checks the buffer against the intent hash and
 * the member's own reproducible build. Exit code 0 only on a full MATCH.
 * `proposal_approve` commits to the proposal index only, and a Ledger blind
 * signs it: this report is what the approval means. Reads only; signs nothing.
 */
import { createHash } from 'node:crypto';
// Reads the intent JSON, expected-state JSON and the locally built .so (--so), never a key.
import { readFileSync } from 'node:fs';
import { address, getBase58Decoder, type Address } from '@solana/kit';
import { opt, parseArgs, req, type Args } from '../devnet/lib/cli';
import { assertConfigCluster, guardCluster, rpcGenesis, type GenesisSource } from '../devnet/lib/cluster';
import { BPF_LOADER_UPGRADEABLE, programDataAddress } from '../devnet/lib/compose';
import { accountInfo, rpcFor } from '../devnet/lib/rpc';
import { checkTimeLockedVault, decodeSquadsMultisig, DEFAULT_PUBKEY, squadsVaultAddress, SQUADS_V4_PROGRAM, type SquadsMultisig } from '../devnet/lib/squads';
import { decodeInstruction, heldAboveCap, independentVetoersAfter, isRoleParam, MIN_INDEPENDENT_VETOERS, NONCE_FATAL, resolveMessage, toJson, type DecodedInstruction, type Json, type RoleParam, type Risk } from './lib/decode';
import { externalSlotPda, getExternalSlotDecoder, getPendingConfigChangeDecoder, getProtocolConfigDecoder, getReserveConfigDecoder, operatorKeyPda, pendingConfigPda, returnRefHash, returnTransferProblems, type TransferTransaction } from '../../clients/js/src';
import { parseExpectedState, type ExpectedState } from '../governance/lib/expected';
import { compareConfig, compareVault, intentPath, parseIntent, type Intent } from './lib/intent';
import {
  decodeConfigTransaction,
  decodeProposal,
  decodeVaultTransaction,
  squadsEphemeralSigner,
  squadsProposalAddress,
  squadsTransactionAddress,
  transactionKind,
  type ConfigAction,
  type Proposal,
} from './lib/squads-tx';
import { checkUpgradeBuffer, checkUpgradeInstructions, type Account } from './lib/upgrade-check';

export const NONCE_REMINDER =
  'Never sign a member transaction (create, approve, execute) that uses a durable nonce: ' +
  'it stays valid forever and can be replayed after the context changes. Refuse any prompt whose first instruction is AdvanceNonceAccount.';

const readLocal = (p: string) => new Uint8Array(readFileSync(p));

export type VerifyDeps = {
  genesis: GenesisSource;
  account: (url: string, a: Address) => Promise<Account>;
  /** `getTransaction` (`encoding: 'json'`) of the transfer a return names. */
  transaction: (url: string, signature: string) => Promise<TransferTransaction | null>;
  readLocal: (path: string) => Uint8Array;
  print: (line: string) => void;
};
const defaultDeps: VerifyDeps = {
  genesis: rpcGenesis,
  account: (url, a) => accountInfo(rpcFor(url), a, { commitment: 'confirmed' }),
  transaction: async (url, sig) =>
    (await rpcFor(url)
      .getTransaction(sig as never, { encoding: 'json', maxSupportedTransactionVersion: 0, commitment: 'confirmed' } as never)
      .send()) as unknown as TransferTransaction | null,
  readLocal,
  print: (l) => console.log(l),
};

export type VerifyResult = { failures: string[]; lines: string[]; digestHex: string | null; digestBase58: string | null };

const sha256 = (b: Uint8Array) => createHash('sha256').update(b).digest();
const fmtRisk = (r: Risk) => `[${r.level.toUpperCase()}] ${r.note}`;
const fmtJson = (v: Json) => (typeof v === 'string' ? v : JSON.stringify(v));

/** Risk of each Squads config action: each one changes who controls the vault. */
export const CONFIG_ACTION_RISK: Record<ConfigAction['name'], Risk> = {
  AddMember: { level: 'critical', note: 'adds a member who can vote (permissions mask: 1 initiate, 2 vote, 4 execute)' },
  RemoveMember: { level: 'critical', note: 'removes a member' },
  ChangeThreshold: { level: 'critical', note: 'changes how many approvals a proposal needs' },
  SetTimeLock: { level: 'critical', note: 'changes the delay between approval and execution' },
  AddSpendingLimit: { level: 'critical', note: 'lets the listed members move vault funds without a vote' },
  RemoveSpendingLimit: { level: 'caution', note: 'removes a spending limit' },
  SetRentCollector: { level: 'caution', note: 'changes who collects the rent of closed transaction accounts' },
};

function printInstruction(i: number, d: DecodedInstruction, vault: Address, out: string[]) {
  out.push(`  #${i} ${d.family === 'raw' ? `RAW ${d.programId}` : `${d.family}.${d.name}`}  (program ${d.programId})`);
  for (const r of d.risks) out.push(`     ${fmtRisk(r)}`);
  if (d.fatal) out.push(`     !!! ${d.fatal}`);
  if (d.error) out.push(`     not decoded: ${d.error}`);
  for (const [k, v] of Object.entries(d.args)) out.push(`     arg ${k} = ${fmtJson(v)}`);
  for (const a of [...d.accounts, ...d.remaining]) {
    const flags = [a.signer ? 'signer' : '', a.writable ? 'writable' : ''].filter(Boolean).join(',');
    out.push(`     acct ${a.name} = ${a.address}${a.address === vault ? ' (the vault)' : ''}${flags ? ` [${flags}]` : ''}`);
  }
  if (d.family === 'raw') out.push(`     data sha256 ${d.dataSha256} (${d.dataHex.length / 2} bytes)`);
}

function multisigFacts(m: SquadsMultisig, floor: number, out: string[], failures: string[]) {
  out.push(`multisig: threshold ${m.threshold} of ${m.members.length}, time lock ${m.timeLock}s, transaction index ${m.transactionIndex}, stale below or at ${m.staleTransactionIndex}`);
  for (const x of m.members) out.push(`  member ${x.key} permissions ${x.permissions}`);
  if (m.configAuthority !== DEFAULT_PUBKEY) failures.push(`multisig config_authority is ${m.configAuthority}: a controlled multisig can change members, threshold or time lock without a vote (spec §14.5 step 8)`);
  if (m.timeLock < floor) failures.push(`multisig time lock ${m.timeLock}s is below the floor ${floor}s`);
}

function proposalFacts(p: Proposal | null, m: SquadsMultisig, index: bigint, out: string[], warnings: string[]) {
  if (!p) {
    warnings.push('no Proposal account exists for this index yet: there is nothing to approve');
    return;
  }
  const memberSet = new Set<string>(m.members.map((x) => x.key));
  out.push(`proposal: ${p.status}${p.statusTimestamp !== null ? ` since ${new Date(Number(p.statusTimestamp) * 1000).toISOString()}` : ''}, approvals ${p.approved.length} of ${m.threshold}`);
  for (const k of p.approved) out.push(`  approved by ${k}${memberSet.has(k) ? '' : ' (NOT a member)'}`);
  for (const k of p.rejected) out.push(`  rejected by ${k}`);
  for (const k of p.cancelled) out.push(`  cancelled by ${k}`);
  if (p.status === 'Approved' && p.statusTimestamp !== null) {
    out.push(`  executable from ${new Date(Number(p.statusTimestamp + BigInt(m.timeLock)) * 1000).toISOString()} (time lock ${m.timeLock}s from approval)`);
  }
  if (['Rejected', 'Executed', 'Cancelled', 'Executing'].includes(p.status)) warnings.push(`the proposal is ${p.status}: it can no longer be approved`);
  else if (index <= m.staleTransactionIndex && p.status !== 'Approved') warnings.push(`index ${index} is stale (at or below ${m.staleTransactionIndex}): it can no longer be approved`);
}

/** The whole check, from chain reads to a verdict. `reads` answers `null` for an absent account. */
export async function verify(p: {
  intent: Intent;
  multisig: Address;
  index: bigint;
  read: (a: Address) => Promise<Account>;
  so?: Uint8Array;
  /** governance/expected-state.<cluster>.json: the program and the multisigs' time locks come from the repo, not the intent (audit #145). */
  expected: Pick<ExpectedState, 'program' | 'multisigs'>;
  /** The original transfer a `return_unsolicited` names, and the clock to date it. */
  transfer?: { signature: string; read: (sig: string) => Promise<TransferTransaction | null>; nowSecs: number };
  /** The multisig whose vault a `propose_admin` names: the vault address does not reveal it. */
  newAdminMultisig?: Address;
}): Promise<VerifyResult> {
  const { intent, multisig, index } = p;
  const out: string[] = [];
  const failures: string[] = [];
  const warnings: string[] = [];
  const done = (digestHex: string | null = null, digestBase58: string | null = null): VerifyResult => {
    for (const w of warnings) out.push(`warning: ${w}`);
    return { failures, lines: out, digestHex, digestBase58 };
  };
  if (intent.multisig !== multisig) failures.push(`the intent is for multisig ${intent.multisig}, not --multisig ${multisig}`);
  if (intent.index !== index) failures.push(`the intent is for index ${intent.index}, not --index ${index}`);
  out.push(`intent: ${intent.title}`);
  const programId = p.expected.program.id;
  if (intent.mutavProgramId !== programId) failures.push(`the intent's mutavProgramId ${intent.mutavProgramId} is not expected-state's program.id ${programId}`);
  if (intent.upgrade && intent.upgrade.programId !== programId) failures.push(`the intent upgrades ${intent.upgrade.programId}, not expected-state's program.id ${programId}`);
  const expectedMs = Object.values(p.expected.multisigs).find((x) => x.address === multisig);
  if (!expectedMs) failures.push(`multisig ${multisig} is neither the admin nor the upgrade multisig in expected-state`);
  // The floor is the larger of the intent's and expected-state's time lock: an intent can raise it, never lower it.
  const floor = Math.max(intent.minTimeLockSecs, expectedMs?.timeLockSecs ?? 0);

  const msAcc = await p.read(multisig);
  if (!msAcc) return (failures.push(`multisig ${multisig} not found`), done());
  if (msAcc.owner !== SQUADS_V4_PROGRAM) return (failures.push(`multisig ${multisig} is owned by ${msAcc.owner}, not Squads v4 ${SQUADS_V4_PROGRAM}`), done());
  let ms: SquadsMultisig;
  try {
    ms = decodeSquadsMultisig(msAcc.data);
  } catch (e) {
    return (failures.push(`multisig: ${(e as Error).message}`), done());
  }
  multisigFacts(ms, floor, out, failures);
  const by = (k: Address) => `${k}${ms.members.some((x) => x.key === k) ? '' : ' (NOT a member)'}`;

  const txAddr = await squadsTransactionAddress(multisig, index);
  const txAcc = await p.read(txAddr);
  out.push(`transaction account ${txAddr}`);
  if (!txAcc) return (failures.push(`no transaction account at index ${index} (${txAddr})`), done());
  if (txAcc.owner !== SQUADS_V4_PROGRAM) return (failures.push(`transaction account is owned by ${txAcc.owner}, not Squads v4`), done());
  const digest = sha256(txAcc.data);
  const digestHex = digest.toString('hex');
  const digestBase58 = getBase58Decoder().decode(digest);
  const kind = transactionKind(txAcc.data);
  if (!kind) return (failures.push('the account at that index is neither a VaultTransaction nor a ConfigTransaction (a batch is not supported: refuse it)'), done(digestHex, digestBase58));
  if (kind !== intent.transaction.kind) failures.push(`the transaction is a ${kind} transaction; the intent expects ${intent.transaction.kind}`);

  if (kind === 'config') {
    let ct;
    try {
      ct = decodeConfigTransaction(txAcc.data);
    } catch (e) {
      return (failures.push(`ConfigTransaction: ${(e as Error).message}`), done(digestHex, digestBase58));
    }
    if (ct.multisig !== multisig || ct.index !== index) failures.push(`the ConfigTransaction records multisig ${ct.multisig} index ${ct.index}`);
    out.push(`config transaction by ${by(ct.creator)}: ${ct.actions.length} action(s)`);
    const got = ct.actions.map((a) => ({ name: a.name, args: toJson(a.args) as Record<string, Json> }));
    got.forEach((a, i) => {
      out.push(`  #${i} squads.${a.name}`);
      out.push(`     ${fmtRisk(CONFIG_ACTION_RISK[a.name as ConfigAction['name']])}`);
      for (const [k, v] of Object.entries(a.args)) out.push(`     arg ${k} = ${fmtJson(v)}`);
    });
    for (const [i, a] of got.entries()) {
      if (a.name === 'SetTimeLock' && !(Number(a.args.newTimeLock) >= floor)) failures.push(`action #${i} SetTimeLock sets the time lock to ${fmtJson(a.args.newTimeLock ?? null)}s, below the floor ${floor}s`);
    }
    if (intent.transaction.kind === 'config') failures.push(...compareConfig(intent.transaction.actions, got));
  } else {
    let vt;
    try {
      vt = decodeVaultTransaction(txAcc.data);
    } catch (e) {
      return (failures.push(`VaultTransaction: ${(e as Error).message}`), done(digestHex, digestBase58));
    }
    const vault = await squadsVaultAddress(multisig, vt.vaultIndex);
    out.push(`vault transaction by ${by(vt.creator)}: vault index ${vt.vaultIndex} (${vault}), ${vt.message.instructions.length} instruction(s)`);
    if (vt.multisig !== multisig || vt.index !== index) failures.push(`the VaultTransaction records multisig ${vt.multisig} index ${vt.index}`);
    const m = vt.message;
    if (m.addressTableLookups.length) failures.push(`the message loads ${m.addressTableLookups.length} address lookup table(s): refused, every account must be in the message`);
    const ephemeral = await Promise.all(vt.ephemeralSignerBumps.map((_, i) => squadsEphemeralSigner(txAddr, i)));
    const want = intent.transaction.kind === 'vault' ? intent.transaction : null;
    if (want && vt.vaultIndex !== want.vaultIndex) failures.push(`vault index ${vt.vaultIndex}; the intent expects ${want.vaultIndex}`);
    if (want && ephemeral.length !== want.ephemeralSigners) failures.push(`${ephemeral.length} ephemeral signer(s); the intent expects ${want.ephemeralSigners}`);
    for (let i = 0; i < m.numSigners; i++) {
      const k = m.accountKeys[i];
      if (k !== vault && !ephemeral.includes(k as Address)) failures.push(`message signer ${k} is neither the vault nor an ephemeral signer`);
    }
    const decoded = resolveMessage(m).map((ix) => decodeInstruction(ix, { mutavProgramIds: [intent.mutavProgramId] }));
    decoded.forEach((d, i) => printInstruction(i, d, vault, out));
    // A daily approve_claim batch (approve-claims.ts): one line per approval, so members compare the list with the operator's.
    const approvals = decoded.filter((d) => d.family === 'mutav' && d.name === 'approve_claim');
    if (approvals.length) {
      const total = approvals.reduce((t, d) => t + BigInt(d.args.amount as string), 0n);
      out.push(`approve_claim batch: ${approvals.length} approval(s), ${total} base units in all`);
      for (const d of approvals) {
        const filing = d.accounts.find((a) => a.name === 'claimFiling')?.address;
        out.push(`  filing ${filing} amount ${d.args.amount} revision ${d.args.expectedRevision} (agency seq ${d.args.agencySeq})`);
      }
    }
    const fatal = decoded.filter((d) => d.fatal);
    if (fatal.some((d) => d.fatal === NONCE_FATAL)) out.push('!!!!!!!! DURABLE NONCE INSTRUCTION IN THE VAULT MESSAGE: DO NOT APPROVE !!!!!!!!');
    if (fatal.some((d) => d.fatal !== NONCE_FATAL)) out.push('!!!!!!!! MALFORMED INSTRUCTION FOR A KNOWN PROGRAM IN THE VAULT MESSAGE: DO NOT APPROVE !!!!!!!!');
    failures.push(...fatal.map((d) => `${d.family === 'raw' ? `raw ${d.programId}` : d.name}: ${d.fatal}`));
    failures.push(...(await checkConfigChanges(decoded, intent.mutavProgramId, p.read, out, warnings)));
    failures.push(...(await checkHeldWithinCap(decoded, intent.mutavProgramId, p.read, out)));
    failures.push(...(await checkReturns(decoded, p.transfer, out)));
    failures.push(...(await checkOperatorMarkers(decoded, p.read)));
    failures.push(...(await checkNewAdmin(decoded, p.newAdminMultisig, floor, p.read, out)));
    if (want) failures.push(...compareVault(want.instructions, decoded, vault, programId));
    // Selected by program id, not decoded family: a loader instruction that did not decode must still fail here.
    if (decoded.some((d) => d.programId === BPF_LOADER_UPGRADEABLE) || intent.upgrade) {
      failures.push(...(await checkUpgradeInstructions(decoded, intent.upgrade, vault)));
      if (intent.upgrade) {
        const buffer = await p.read(intent.upgrade.buffer);
        const programData = await p.read(await programDataAddress(intent.upgrade.programId));
        const r = checkUpgradeBuffer({ upgrade: intent.upgrade, vault, buffer, programData, so: p.so, cluster: intent.cluster });
        out.push('upgrade:');
        for (const f of r.facts) out.push(`  ${f}`);
        out.push(`  intent expectedHash ${intent.upgrade.expectedHash}`);
        failures.push(...r.failures);
      }
    }
  }

  const propAddr = await squadsProposalAddress(multisig, index);
  const propAcc = await p.read(propAddr);
  let proposal: Proposal | null = null;
  if (propAcc) {
    if (propAcc.owner !== SQUADS_V4_PROGRAM) failures.push(`proposal account is owned by ${propAcc.owner}, not Squads v4`);
    else {
      try {
        proposal = decodeProposal(propAcc.data);
        if (proposal.multisig !== multisig || proposal.transactionIndex !== index) failures.push(`the Proposal records multisig ${proposal.multisig} index ${proposal.transactionIndex}`);
      } catch (e) {
        failures.push(`Proposal: ${(e as Error).message}`);
      }
    }
  }
  proposalFacts(proposal, ms, index, out, warnings);
  return done(digestHex, digestBase58);
}

/**
 * `propose_config_change` (audit #5 R5P-1, R5T-5): at most one per message
 * (two would both create the pending account and fail after the vote), and
 * a role param may not take away the last vetoer other than the admin. A
 * change already pending on the target is a warning, not a failure: the
 * slot may clear (activation is permissionless) before this executes.
 */
async function checkConfigChanges(decoded: DecodedInstruction[], programId: Address, read: (a: Address) => Promise<Account>, out: string[], warnings: string[]): Promise<string[]> {
  const proposals = decoded.filter((d) => d.family === 'mutav' && d.name === 'propose_config_change');
  const failures: string[] = [];
  if (proposals.length > 1) failures.push(`${proposals.length} propose_config_change in one transaction: each creates its target's pending account, so the program allows one per proposal`);
  for (const d of proposals) {
    // Audit #5 R5T-5: the target's slot is taken unless this message cancels or activates it first.
    const slot = await pendingConfigPda(d.args.target as Address, { programAddress: programId });
    const held = await read(slot);
    const clearedFirst = decoded
      .slice(0, decoded.indexOf(d))
      .some((x) => x.family === 'mutav' && (x.name === 'cancel_config_change' || x.name === 'activate_config_change') && x.accounts.some((a) => a.address === slot));
    if (held && held.owner === programId && !clearedFirst) {
      warnings.push(`a config change is already pending on ${d.args.target} (${slot}): this propose_config_change fails at execution unless that one is activated or cancelled first`);
    }
    const params = d.args.params as RoleParam[];
    if (!params.some(isRoleParam)) continue;
    const at = d.accounts.find((a) => a.name === 'protocol')?.address;
    const acc = at ? await read(at) : null;
    if (!acc || acc.owner !== programId) {
      failures.push(`propose_config_change: the protocol config ${at ?? '(missing)'} cannot be read to count the vetoers left`);
      continue;
    }
    const left = independentVetoersAfter(getProtocolConfigDecoder().decode(acc.data), params);
    out.push(`  vetoers left besides the admin after it activates: ${left.length ? left.join(', ') : 'none'}`);
    if (left.length === 0) failures.push('propose_config_change removes the last vetoer besides the admin: nobody independent could veto the next change; appoint another guardian first (set_guardians fills an empty slot at once)');
    // NEW-P2-1: appoint the replacement before proposing a removal.
    else if (left.length < MIN_INDEPENDENT_VETOERS) failures.push(`propose_config_change leaves ${left.length} vetoer besides the admin, under the floor of ${MIN_INDEPENDENT_VETOERS}: appoint the replacement first (set_guardians fills an empty slot at once), then propose the removal`);
  }
  return failures;
}

/**
 * ADR 0045: `max_held_bps` stays at or below the external slot's `cap_bps`, both
 * once this message has run and once the config change then pending is activated:
 * the one this message proposes, or one already waiting on chain. What neither
 * touches is read from the chain. A reserve with no slot is skipped.
 */
async function checkHeldWithinCap(decoded: DecodedInstruction[], programId: Address, read: (a: Address) => Promise<Account>, out: string[]): Promise<string[]> {
  type Param = { __kind: string; fields?: unknown[] };
  type Values = { held?: number; cap?: number };
  const valuesOf = (params: readonly Param[]): Values => {
    const v: Values = {};
    for (const p of params) {
      const x = p.__kind === 'Reserve' ? (p.fields![0] as Param) : p;
      if (x.__kind === 'MaxHeldBps') v.held = x.fields![0] as number;
      if (x.__kind === 'ExternalBounds') v.cap = (x.fields![0] as { capBps: number }).capBps;
    }
    return v;
  };
  const owned = async (at: Address) => {
    const acc = await read(at);
    return acc?.owner === programId ? acc.data : null;
  };
  const byReserve = new Map<string, DecodedInstruction[]>();
  for (const d of decoded) {
    if (d.family !== 'mutav') continue;
    const reserve = d.name === 'propose_config_change' ? d.args.target : d.accounts.find((a) => a.name === 'reserveConfig')?.address;
    if (reserve) byReserve.set(String(reserve), [...(byReserve.get(String(reserve)) ?? []), d]);
  }
  const failures: string[] = [];
  for (const [reserve, ixs] of byReserve) {
    const o = { programAddress: programId };
    const pendingAt = await pendingConfigPda(reserve as Address, o);
    const isPending = (d: DecodedInstruction) => d.accounts.find((a) => a.name === 'pendingConfig')?.address === pendingAt;
    const waiting = async (): Promise<Values> => {
      const data = await owned(pendingAt);
      return data ? valuesOf(getPendingConfigChangeDecoder().decode(data).params as readonly Param[]) : {};
    };
    const now: Values = {};
    let later: Values | null = null; // null: what is pending on chain still is
    let touched = false;
    for (const d of ixs) {
      const set: Values =
        d.name === 'add_external_slot' ? { cap: 0 }
        : d.name === 'set_external_bounds' ? { cap: (d.args.bounds as { capBps: number }).capBps }
        : d.name === 'set_reserve_config' ? valuesOf(d.args.params as Param[])
        : d.name === 'activate_config_change' && isPending(d) ? (later ?? (await waiting()))
        : {};
      Object.assign(now, set);
      if (d.name === 'propose_config_change') later = valuesOf(d.args.params as Param[]);
      if ((d.name === 'activate_config_change' || d.name === 'cancel_config_change') && isPending(d)) later = {};
      touched ||= Object.keys(set).length > 0 || (d.name === 'propose_config_change' && Object.keys(later!).length > 0);
    }
    if (!touched) continue;
    later ??= await waiting();
    const slot = now.cap === undefined ? await owned(await externalSlotPda(reserve as Address, o)) : null;
    const cap = now.cap ?? (slot && getExternalSlotDecoder().decode(slot).capBps);
    if (cap === null) continue;
    const config = now.held === undefined ? await owned(reserve as Address) : null;
    const held = now.held ?? (config && getReserveConfigDecoder().decode(config).maxHeldBps);
    if (held === null && later.held === undefined) {
      failures.push(`the reserve config ${reserve} cannot be read to compare max_held_bps with the external slot's cap_bps`);
      continue;
    }
    const states: [when: string, held: number | null, cap: number][] = [['once it has run', held, cap]];
    if (Object.keys(later).length) states.push(['once the pending config change is activated', later.held ?? held, later.cap ?? cap]);
    for (const [when, h, c] of states) {
      if (h === null) {
        failures.push(`the reserve config ${reserve} cannot be read to compare max_held_bps with the external slot's cap_bps`);
        continue;
      }
      out.push(`  reserve ${reserve} ${when}: max_held_bps ${h}, external slot cap_bps ${c}`);
      const problem = heldAboveCap(h, c);
      if (problem) failures.push(`${when}, ${problem}; lower max_held_bps in the same proposal, or cancel the pending change first`);
    }
  }
  return failures;
}

/**
 * `return_unsolicited` (audit #5 R5T-2, design B): the program pays only the
 * compliance account, so this is a record check: `ref_hash` must be sha256
 * of the `--transfer-sig` signature, and that transfer must have brought at
 * least the amount into the reserve, at most 30 days ago (a burn only needs
 * the shares it brought in).
 */
async function checkReturns(decoded: DecodedInstruction[], transfer: { signature: string; read: (sig: string) => Promise<TransferTransaction | null>; nowSecs: number } | undefined, out: string[]): Promise<string[]> {
  const returns = decoded.filter((d) => d.family === 'mutav' && d.name === 'return_unsolicited');
  if (!returns.length) return [];
  if (!transfer) return ['return_unsolicited: pass --transfer-sig <signature of the original transfer> so its reference, amount and age are checked'];
  const failures: string[] = [];
  let want: string;
  try {
    want = Buffer.from(await returnRefHash(transfer.signature)).toString('hex');
  } catch (e) {
    return [`--transfer-sig: ${(e as Error).message}`];
  }
  const tx = await transfer.read(transfer.signature);
  for (const d of returns) {
    const r = d.args.refHash;
    const got = typeof r === 'string' ? r : Buffer.from((r as number[]) ?? []).toString('hex');
    if (got !== want) failures.push(`return_unsolicited: ref_hash ${got} is not sha256 of --transfer-sig (${want})`);
    const acct = (n: string) => d.accounts.find((a) => a.name === n)?.address;
    const lamports = Number(d.args.source) === 3;
    const to = acct('to');
    const burn = to === undefined || to === d.programId;
    const mint = acct('mint');
    const problems = returnTransferProblems(tx, {
      burn,
      amount: BigInt(d.args.amount as string),
      ...(lamports || !mint ? {} : { mint }),
      received: lamports ? [acct('from') ?? ''] : [acct('vaultAuthority') ?? ''],
      nowSecs: transfer.nowSecs,
    });
    out.push(`  return_unsolicited: transfer ${transfer.signature} ${problems.length ? 'does NOT check out' : 'checks out (reference, amount, 30 days)'}`);
    failures.push(...problems.map((x) => `return_unsolicited: ${x}`));
  }
  return failures;
}

/**
 * Audit #5 AV-P2-2: each role instruction names the `["operator_key", key]`
 * marker of the key it installs, computed here, never trusted from the
 * proposal: `init_reserve` and `propose_operator` (the account they create),
 * `propose_role`, `propose_admin` and `set_guardians` (the remaining
 * accounts, one per set key, in order), `accept_admin` (the accepting key:
 * here the vault itself), and `activate_config_change` of a change with
 * `Guardian` params (one per new non-default key, read from the pending
 * account). A wrong marker only fails at execution; this names it before
 * the vote.
 */
async function checkOperatorMarkers(decoded: DecodedInstruction[], read: (a: Address) => Promise<Account>): Promise<string[]> {
  const out: string[] = [];
  const DEFAULT = '11111111111111111111111111111111';
  for (const d of decoded) {
    if (d.family !== 'mutav') continue;
    const o = { programAddress: d.programId };
    const marker = async (k: string) => operatorKeyPda(k as never, o);
    const acct = (n: string) => d.accounts.find((a) => a.name === n)?.address;
    if (d.name === 'init_reserve' || d.name === 'propose_operator') {
      const key = String(d.name === 'init_reserve' ? (d.args.args as Record<string, Json>).operator : d.args.key);
      const want = await marker(key);
      if (acct('operatorKey') !== want) out.push(`${d.name}: operatorKey is ${acct('operatorKey')}, not the marker of ${key} (${want})`);
    }
    let keys: string[] | null =
      d.name === 'propose_role' || d.name === 'propose_admin'
        ? [String(d.args.key)]
        : d.name === 'accept_admin'
          ? [acct('newAdmin') ?? DEFAULT]
          : d.name === 'set_guardians'
            ? (d.args.guardians as Json[]).map(String).filter((k) => k !== DEFAULT)
            : null;
    if (d.name === 'activate_config_change') {
      // The params live in the pending account, not the instruction: read them.
      const at = acct('pendingConfig');
      const acc = at ? await read(at as Address) : null;
      if (!acc || acc.owner !== d.programId) {
        out.push(`activate_config_change: the pending change ${at ?? '(missing)'} cannot be read to check its guardians' operator markers`);
        continue;
      }
      const guardians = getPendingConfigChangeDecoder().decode(acc.data).params.flatMap((x) => (x.__kind === 'Guardian' ? [x.key as string] : []));
      if (guardians.length === 0) continue;
      keys = guardians.filter((k) => k !== DEFAULT);
    }
    if (!keys) continue;
    const want = await Promise.all(keys.map(marker));
    const got = d.remaining.map((a) => a.address);
    if (JSON.stringify(got) !== JSON.stringify(want)) out.push(`${d.name}: remaining accounts ${got.join(', ') || 'none'} are not the operator markers of ${keys.join(', ')} (${want.join(', ')})`);
  }
  return out;
}

/**
 * `propose_admin` (ADR 0040): the program accepts any key, so this check is
 * what keeps the time lock across a handover. The new key must be the vault
 * of the `--new-admin-multisig` Squads v4 multisig, autonomous and at or
 * above the floor the current protocol admin multisig is held to.
 */
async function checkNewAdmin(decoded: DecodedInstruction[], multisig: Address | undefined, floor: number, read: (a: Address) => Promise<Account>, out: string[]): Promise<string[]> {
  const failures: string[] = [];
  for (const d of decoded) {
    if (d.family !== 'mutav' || d.name !== 'propose_admin') continue;
    const key = d.args.key as Address;
    if (!multisig) {
      failures.push(`propose_admin: pass --new-admin-multisig <the Squads v4 multisig whose vault is ${key}> so its time lock is checked (ADR 0040)`);
      continue;
    }
    const { problems, squads } = await checkTimeLockedVault(key, multisig, floor, read);
    if (squads) out.push(`  new protocol admin ${key}: vault 0 of Squads multisig ${multisig}, threshold ${squads.threshold} of ${squads.members.length}, time lock ${squads.timeLock}s, members ${squads.members.map((m) => `${m.key} (permissions ${m.permissions})`).join(', ')}`);
    failures.push(...problems.map((x) => `propose_admin: the new protocol admin is not the vault of a time-locked Squads v4 multisig: ${x}`));
  }
  return failures;
}

export function parseIndex(v: string): bigint {
  if (!/^[1-9]\d{0,19}$/.test(v) || BigInt(v) >= 1n << 64n) throw new Error(`--index must be a positive u64, got "${v}"`);
  return BigInt(v);
}

/** Runs the CLI; returns the exit code: 0 MATCH, 1 MISMATCH, 2 the check could not run. */
export async function main(args: Args, deps: VerifyDeps = defaultDeps): Promise<number> {
  const print = deps.print;
  try {
    const cluster = req(args, 'cluster');
    if (cluster !== 'devnet' && cluster !== 'localnet') throw new Error(`--cluster must be devnet or localnet, got "${cluster}" (mainnet is refused)`);
    const multisig = address(req(args, 'multisig'));
    const index = parseIndex(req(args, 'index'));
    const intentFile = req(args, 'intent');
    if (!intentFile.endsWith('.json')) throw new Error('--intent must be a .json intent file');
    const soPath = opt(args, 'so');
    if (soPath !== undefined && !soPath.endsWith('.so')) throw new Error('--so must be the locally built program (.so)');
    const intentBytes = deps.readLocal(intentFile);
    let intentJson: unknown;
    try {
      intentJson = JSON.parse(new TextDecoder().decode(intentBytes));
    } catch {
      throw new Error(`--intent ${intentFile} is not valid JSON`);
    }
    const expectedFile = opt(args, 'expected') ?? `governance/expected-state.${cluster}.json`;
    if (!expectedFile.endsWith('.json')) throw new Error('--expected must be a .json expected-state file');
    let expected: ExpectedState;
    try {
      expected = parseExpectedState(JSON.parse(new TextDecoder().decode(deps.readLocal(expectedFile))));
    } catch (e) {
      throw new Error(`--expected ${expectedFile}: ${(e as Error).message}`);
    }
    if (expected.cluster !== cluster) throw new Error(`${expectedFile} is for ${expected.cluster}, not --cluster ${cluster}`);
    const intent = parseIntent(intentJson, expected.program.id);
    if (intent.cluster !== cluster) throw new Error(`the intent is for ${intent.cluster}, not --cluster ${cluster}`);
    const guarded = await guardCluster(req(args, 'rpc'), cluster === 'devnet' ? 'devnet' : undefined, deps.genesis);
    assertConfigCluster(guarded, cluster);
    const so = soPath === undefined ? undefined : deps.readLocal(soPath);

    print(`verify-proposal: ${cluster}, multisig ${multisig}, index ${index}`);
    print(`intent file ${intentFile} sha256 ${sha256(intentBytes).toString('hex')}`);
    if (!intentFile.replaceAll('\\', '/').endsWith(intentPath(intent))) print(`warning: intent files belong at ${intentPath(intent)} (committed before the proposal is created)`);
    const sig = opt(args, 'transfer-sig');
    const transfer = sig === undefined ? undefined : { signature: sig, read: (s: string) => deps.transaction(guarded.url, s), nowSecs: Math.floor(Date.now() / 1000) };
    const next = opt(args, 'new-admin-multisig');
    const r = await verify({ intent, multisig, index, expected, read: (a) => deps.account(guarded.url, a), ...(so ? { so } : {}), ...(transfer ? { transfer } : {}), ...(next === undefined ? {} : { newAdminMultisig: address(next) }) });
    for (const l of r.lines) print(l);
    print('');
    if (r.digestHex) print(`transaction account digest (sha256 of its data): hex ${r.digestHex}  base58 ${r.digestBase58}`);
    print('compare this digest with the other members over a second channel before anyone approves.');
    print(NONCE_REMINDER);
    print('');
    if (r.failures.length) {
      print(`MISMATCH: ${r.failures.length} difference(s). Do not approve.`);
      for (const f of r.failures) print(`  - ${f}`);
      return 1;
    }
    print('MATCH: the on-chain transaction is exactly the intent. Approve only (never Approve + Execute), from a second interface.');
    return 0;
  } catch (e) {
    print(`verify-proposal could not run: ${(e as Error).message}`);
    return 2;
  }
}

if (import.meta.main) process.exit(await main(parseArgs()));
