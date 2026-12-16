/**
 * Decodes every instruction of a Squads vault-transaction message into
 * named args and named accounts, for `verify-proposal.ts`:
 *
 * - MUTAV, through the Codama client in clients/js (`parseMutavInstruction`);
 * - BPF Loader Upgradeable (all ten instructions);
 * - System (transfers, account creation, every durable-nonce instruction);
 * - SPL Token and Token-2022 (the base instruction set);
 * - Associated Token Account and Compute Budget.
 *
 * An unknown program, an instruction with an address-lookup-table account,
 * and an instruction tag this tool does not decode for System, SPL Token,
 * Token-2022, ATA or Compute Budget (`unknownTag`) come back as
 * `family: 'raw'` with the reason in `error`: an intent may pin those by
 * program id and data hash. A known tag whose data or accounts do not decode
 * exactly (short data, trailing bytes the runtime would ignore, missing
 * accounts), and any MUTAV or BPF Loader Upgradeable instruction that does
 * not decode, is raw AND `fatal`: it can never be pinned. Risk flags follow
 * the app's proposal decoder conceptually (lib/proposal-decode.ts) but are
 * kept here: root scripts never import from app/. Signs nothing.
 */
import { createHash } from 'node:crypto';
import { AccountRole, address, type AccountMeta, type Address } from '@solana/kit';
import * as client from '../../../clients/js/src';
import { MUTAV_PROGRAM_ADDRESS, MutavInstruction, parseMutavInstruction } from '../../../clients/js/src';
import { ASSOCIATED_TOKEN_PROGRAM, BPF_LOADER_UPGRADEABLE, SYSTEM_PROGRAM, TOKEN_PROGRAM } from '../../devnet/lib/compose';
import { SQUADS_V4_PROGRAM } from '../../devnet/lib/squads';
import { Reader, type VaultTransactionMessage } from './squads-tx';

export const COMPUTE_BUDGET_PROGRAM = address('ComputeBudget111111111111111111111111111111');
export const TOKEN_2022_PROGRAM = address('TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb');
/** Display labels only: these programs are never decoded, so they need a raw intent entry. */
export const KNOWN_PROGRAM_LABELS: Record<string, string> = {
  ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S: 'Program Metadata',
  verifycLy8mB96wd9wqq3WDXQwM4oU6r42Th37Db9fC: 'OtterSec verify program',
  [SQUADS_V4_PROGRAM]: 'Squads v4',
};

export type Json = string | number | boolean | null | Json[] | { [k: string]: Json };
export type Family = 'mutav' | 'loader' | 'system' | 'spl-token' | 'token-2022' | 'ata' | 'compute-budget' | 'raw';
export const DECODED_FAMILIES = ['mutav', 'loader', 'system', 'spl-token', 'token-2022', 'ata', 'compute-budget'] as const;

/** `critical`: authority or code change; `high`: moves money or changes reserve rules; `caution`: worth a second look. */
export type RiskLevel = 'critical' | 'high' | 'caution';
export type Risk = { level: RiskLevel; note: string };

export type DecodedAccount = { name: string; address: Address; signer: boolean; writable: boolean };
export type DecodedInstruction = {
  family: Family;
  programId: Address;
  /** Instruction name: MUTAV in program (snake_case) names, native programs in their Rust variant names; `raw` when not decoded. */
  name: string;
  args: Record<string, Json>;
  accounts: DecodedAccount[];
  /** Accounts after the named ones (MUTAV queue accounts, token multisig signers…). */
  remaining: DecodedAccount[];
  dataHex: string;
  dataSha256: string;
  risks: Risk[];
  /** Why the instruction is raw. */
  error?: string;
  /** Set when the instruction must never be approved, whatever the intent says (a durable nonce, a malformed instruction for a known program). */
  fatal?: string;
  /** Raw only: a known program (System, token, ATA, Compute Budget) whose instruction tag this tool does not decode; may be pinned raw. */
  unknownTag?: true;
};

/** A tag the decoder does not cover, read cleanly from a program whose other instructions it decodes. */
class UnknownTag extends Error {}

/** One message instruction with its accounts resolved; `null` where an address lookup table supplies it. */
export type ResolvedInstruction = { programId: Address | null; accounts: (Omit<DecodedAccount, 'name'> | null)[]; data: Uint8Array };

/** Resolves a vault-transaction message's compiled instructions against its static account keys. */
export function resolveMessage(m: VaultTransactionMessage): ResolvedInstruction[] {
  const meta = (i: number): Omit<DecodedAccount, 'name'> | null => {
    const key = m.accountKeys[i];
    if (key === undefined) return null; // an index into the lookup-table accounts
    const signer = i < m.numSigners;
    const writable = signer ? i < m.numWritableSigners : i - m.numSigners < m.numWritableNonSigners;
    return { address: key, signer, writable };
  };
  return m.instructions.map((ix) => ({
    programId: m.accountKeys[ix.programIdIndex] ?? null,
    accounts: ix.accountIndexes.map(meta),
    data: ix.data,
  }));
}

export const hex = (b: Uint8Array) => Buffer.from(b).toString('hex');
export const sha256Hex = (b: Uint8Array) => createHash('sha256').update(b).digest('hex');

/** A decoded value as JSON: bigints as decimal strings, bytes as hex, Codama options unwrapped (`None` is `null`). */
export function toJson(v: unknown): Json {
  if (v === null || v === undefined) return null;
  if (typeof v === 'bigint') return v.toString();
  if (typeof v === 'number' || typeof v === 'string' || typeof v === 'boolean') return v;
  if (v instanceof Uint8Array) return hex(v);
  if (Array.isArray(v)) return v.map(toJson);
  if (typeof v === 'object') {
    const o = v as Record<string, unknown>;
    if (o.__option === 'Some') return toJson(o.value);
    if (o.__option === 'None') return null;
    return Object.fromEntries(Object.entries(o).map(([k, x]) => [k, toJson(x)]));
  }
  throw new Error(`cannot represent ${typeof v} in a report`);
}

const snake = (k: string) => k.replace(/(?<!^)[A-Z]/g, (c) => `_${c}`).toLowerCase();

/** Names `accounts`: `required` must all be present, `optional` may follow; the rest are `remaining`. */
function named(accounts: Omit<DecodedAccount, 'name'>[], required: string[], optional: string[] = []) {
  if (accounts.length < required.length) throw new Error(`needs at least ${required.length} accounts, has ${accounts.length}`);
  const names = [...required, ...optional];
  return {
    accounts: accounts.slice(0, names.length).map((a, i) => ({ name: names[i]!, ...a })),
    remaining: accounts.slice(names.length).map((a, i) => ({ name: `remaining[${i}]`, ...a })),
  };
}

type Body = { name: string; args?: Record<string, Json>; accounts: DecodedAccount[]; remaining?: DecodedAccount[]; risks?: Risk[]; fatal?: string };

// ---------------------------------------------------------------- MUTAV

const MUTAV_KEYS = Object.fromEntries(
  Object.entries(MutavInstruction).filter(([, v]) => typeof v === 'number').map(([k, v]) => [v as number, k]),
) as Record<number, string>;

/** Bytes the instruction's Codama data decoder consumes: Codama ignores trailing data, this tool refuses it. */
function mutavDataLength(key: string, data: Uint8Array): number {
  const get = (client as unknown as Record<string, unknown>)[`get${key}InstructionDataDecoder`];
  if (typeof get !== 'function') throw new Error(`no Codama data decoder for ${key}`);
  const [, end] = (get() as { read: (b: Uint8Array, o: number) => [unknown, number] }).read(data, 0);
  return end;
}

/** Risk of each MUTAV instruction the admin vault signs; any other MUTAV instruction is flagged as unexpected. */
const MUTAV_RISK: Record<string, Risk> = {
  initialize_protocol: { level: 'critical', note: 'creates the protocol config: names the admin, the pauser, the fee take and the rent collector' },
  propose_admin: { level: 'critical', note: 'hands the protocol admin to a new key once it accepts (24 h later)' },
  accept_admin: { level: 'critical', note: 'accepts the protocol admin: the vault becomes the admin' },
  propose_role: { level: 'high', note: 'appoints a new pauser once it accepts; only when none is set (replacing one is a delayed RevokePauser first)' },
  cancel_pending: { level: 'caution', note: 'clears a pending pauser or admin handover' },
  propose_operator: { level: 'high', note: "appoints a new operator of the reserve once it accepts, after the config delay (ADR 0040)" },
  cancel_pending_operator: { level: 'caution', note: 'clears a pending operator handover' },
  propose_destination: { level: 'high', note: 'starts a change of where claim payments, the treasury share, reclaimed rent, returned unsolicited money or custody moves go (active after 48 h unless vetoed)' },
  activate_pending_destination: { level: 'high', note: 'installs a pending destination (anyone may send it once ready)' },
  cancel_pending_destination: { level: 'caution', note: 'vetoes a pending destination' },
  set_protocol_config: { level: 'high', note: 'changes protocol-wide parameters (fee take, coverage floor, cover-adjust ceiling)' },
  set_reserve_config: { level: 'high', note: 'changes reserve parameters, caps or eligibility' },
  init_reserve: { level: 'high', note: 'creates a reserve (in its sandbox): its operator, money accounts, caps and eligibility' },
  promote_reserve: { level: 'high', note: 'takes a reserve out of its sandbox: guarantees can be registered' },
  create_product: { level: 'high', note: 'creates a product version (draft): its legs, categories and timing rules are immutable' },
  activate_product: { level: 'high', note: 'activates a product version for new guarantees' },
  retire_product: { level: 'caution', note: 'retires a product version: no new guarantees' },
  set_allowlist_root: { level: 'high', note: 'changes who may request deposits' },
  set_guardians: { level: 'high', note: 'fills empty guardian slots (removing or replacing a guardian is refused: it is proposed with the config delay)' },
  revoke_operator: { level: 'caution', note: 'removes the operator' },
  revoke_pauser: { level: 'high', note: 'clears a pending pauser; refused while a pauser is set (its removal is proposed with the config delay)' },
  pause: { level: 'caution', note: 'pauses the protocol' },
  unpause: { level: 'high', note: 'resumes the protocol' },
  fulfil_deposits: { level: 'high', note: 'fills deposit requests at NAV within the given bounds' },
  fulfil_redeems: { level: 'high', note: 'fills redemption requests at NAV within the given bounds' },
  clear_fulfil_halt: { level: 'high', note: 'clears a fill halt' },
  approve_claim: { level: 'high', note: 'approves a claim for payment' },
  withdraw_filing: { level: 'high', note: 'withdraws a filed claim: releases exactly its provision, nothing is paid (ADR 0038 d5)' },
  set_agency_exposure_limit: { level: 'high', note: "lowers or sets one agency's exposure limit (a raise or a clear is refused here and must be proposed)" },
  propose_config_change: { level: 'critical', note: 'proposes a risk-increasing config change: active after config_delay_secs unless the pauser, a guardian or the admin vetoes it (ADR 0038 d7)' },
  activate_config_change: { level: 'high', note: 'applies a pending config change (anyone may send it once ready)' },
  cancel_config_change: { level: 'caution', note: 'vetoes a pending config change' },
  cancel_deposit: { level: 'caution', note: 'parks a deposit request (ADR 0030)' },
  cancel_redeem: { level: 'caution', note: 'parks a redemption request (ADR 0030)' },
  advance_queue_head: { level: 'caution', note: 'anyone may send it; the admin vault does not normally sign it' },
  refresh: { level: 'caution', note: 'permissionless; wraps set_reserve_config when a change needs a same-slot refresh' },
  skim: { level: 'caution', note: 'permissionless; moves untracked BRS above a tracked total into unsolicited (ADR 0024)' },
  classify_unsolicited: { level: 'high', note: 'moves BRS from the income inbox to unsolicited: only after every issuer statement of the period was swept (ADR 0024)' },
  book_unsolicited: { level: 'high', note: 'books BRS from unsolicited into the reserve: raises NAV for every holder, no shares, no fee take (ADR 0024)' },
  return_unsolicited: { level: 'high', note: "sends unsolicited money out of the program, only to MUTAV's compliance account (the program checks it; audit #5 R5T-2): ref_hash must name the original transfer (ADR 0024)" },
  add_external_slot: { level: 'high', note: "creates the reserve's external holdings slot, inert (every bound 0, no custody account): from then on refresh and both fills take the slot account (ADR 0043)" },
  set_external_bounds: { level: 'caution', note: "tightens the external slot's bounds at once; a loosening is refused here and must be proposed (ADR 0043)" },
  post_external_value: { level: 'high', note: "lowers the external slot's posted value by `loss` at once (0 only confirms it and restarts its age, so a stale value counts again at once, in NAV and in coverage): check attestation_hash against the published attestation (ADR 0043)" },
  mark_down_external: { level: 'caution', note: 'marks the external slot down at once, in NAV and in the coverage gate; lowering it again must be proposed (ADR 0041)' },
  move_to_custody: { level: 'critical', note: "sends the settlement asset out of the reserve to the external slot's pinned custody account, booked as external value at once; the program refuses it over the cap, under the settlement floor, on a stale or marked-down value, or if coverage would fail (ADR 0043)" },
  return_from_custody: { level: 'caution', note: "returns the settlement asset from the pinned custody account to the reserve; signed by that account's token authority, which the admin vault is not" },
};

/** Arg-dependent notes for the external holdings slot (ADR 0043). */
function externalRisk(name: string, args: Record<string, unknown>): Risk[] {
  if (name.endsWith('_destination') && Number(args.kind) === 5) {
    return [{ level: 'critical', note: "kind 5: the custody account of the reserve's external slot, where move_to_custody sends the settlement asset; the slot is the remaining account" }];
  }
  if (name !== 'propose_config_change') return [];
  return (args.params as { __kind: string; amount?: bigint; from?: number; to?: number }[]).flatMap((p): Risk[] => {
    if (p.__kind === 'ExternalGain') return [{ level: 'critical', note: `raises the external slot's posted value by ${String(p.amount)} base units: check attestation_hash against the published attestation; deposit fills wait while it is pending` }];
    if (p.__kind === 'ExternalBounds') return [{ level: 'critical', note: "writes the external slot's bounds whole (cap, haircut, maximum age, raise limit and its period): compare every field with the current ones" }];
    if (p.__kind === 'ExternalMarkdown') return [{ level: 'high', note: `lowers the external slot's markdown from ${p.from} to ${p.to} bps: undoes an emergency markdown` }];
    return [];
  });
}

/** A return's `to`; `undefined` for a burn (the optional account absent, encoded as the program id). */
function returnTo(accounts: DecodedAccount[], programId: string): string | undefined {
  const to = accounts.find((a) => a.name === 'to')?.address;
  return to === undefined || to === programId ? undefined : to;
}

/** Arg-dependent notes for the ADR 0024 instructions. */
function unsolicitedRisk(name: string, args: Record<string, unknown>, to: string | undefined): Risk[] {
  if (name === 'book_unsolicited' && Number(args.kind) === 3) {
    return [{ level: 'high', note: `BACKSTOP: MUTAV money, no shares; ref_hash must be sha256("mutav:backstop:" ‖ hex sha256 of the founders' signed decision record)` }];
  }
  if (name === 'return_unsolicited') {
    const src = (args.source as number | { __kind?: string }) ?? '';
    const kind = typeof src === 'object' ? src.__kind : ['Unsolicited', 'PendingRedemptionsSurplus', 'Foreign', 'Lamports'][src];
    if (to === undefined) {
      return [{ level: 'high', note: `burns ${String(args.amount)} surplus shares in pending_redemptions: raises NAV for every holder` }];
    }
    return [{ level: 'high', note: `${kind} return of ${String(args.amount)} to ${to}, which the program requires to be the compliance account or its token account; MUTAV screens and refunds the sender off-chain` }];
  }
  return [];
}

/** The instructions sysvar every admin instruction reads for the durable-nonce refusal (ADR 0034 §3). */
export const INSTRUCTIONS_SYSVAR = address('Sysvar1nstructions1111111111111111111111111');

const DEFAULT_KEY_STR = '11111111111111111111111111111111';
export type RoleParam = { __kind: string; slot?: number; key?: string; old?: string };
export const isRoleParam = (p: RoleParam) => p.__kind === 'Guardian' || p.__kind === 'RevokePauser';

/** The program refuses a role param mixed with any other (VetoerChangeMustStandAlone, audit #5 R5P-1). */
export const MIXED_VETOER_FATAL = 'mixed vetoer change: a Guardian or RevokePauser param must be the only param of its proposal; the program refuses it (VetoerChangeMustStandAlone)';

/**
 * The vetoers other than the admin left once `params` apply to `p` (audit #5
 * R5P-1): the pauser unless revoked, and each guardian slot as set. Empty
 * means only the admin, the key the vetoes guard against, could veto.
 */
/**
 * Two independent vetoers besides the admin (audit #5 NEW-P2-1, ops floor): role fills are instant, so
 * with one left a compromised admin fills a vacated seat with its own key and removes the last honest
 * vetoer after one delay. No on-chain count can stop that; verify, verify-proposal and the watch hold it.
 */
export const MIN_INDEPENDENT_VETOERS = 2;

export function independentVetoersAfter(p: { admin: string; pauser: string; guardians: readonly string[] }, params: readonly RoleParam[]): string[] {
  let pauser = p.pauser;
  const g = [...p.guardians];
  for (const x of params) {
    if (x.__kind === 'RevokePauser') pauser = DEFAULT_KEY_STR;
    if (x.__kind === 'Guardian' && x.slot !== undefined && x.slot < 3) g[x.slot] = x.key!;
  }
  return [...new Set([pauser, ...g])].filter((k) => k !== DEFAULT_KEY_STR && k !== p.admin);
}
/**
 * ADR 0045: `max_held_bps` stays at or below the external slot's `cap_bps`, or a redemption fill could
 * push the slot over its cap and lower NAV for those who stay. The program does not check it;
 * verify-proposal and the watch hold it. Returns the problem, or `null`.
 */
export const heldAboveCap = (maxHeldBps: number, capBps: number): string | null =>
  maxHeldBps > capBps ? `max_held_bps ${maxHeldBps} is above the external slot's cap_bps ${capBps}: a redemption fill could push the slot over its cap and lower NAV for those who stay (ADR 0045)` : null;

/** A proposal that removes or replaces a guardian or revokes the pauser takes a vetoer away (audit #5 NEW-P2-1). */
function vetoerRisk(name: string, args: Record<string, unknown>): Risk[] {
  if (name !== 'propose_config_change') return [];
  const roles = (args.params as RoleParam[]).flatMap((p) =>
    p.__kind === 'Guardian' ? [`guardian slot ${p.slot} ${p.old} → ${p.key}`] : p.__kind === 'RevokePauser' ? [`pauser ${p.old} revoked`] : [],
  );
  // The removed key may not veto it; the other vetoers and the admin may.
  return roles.length ? [{ level: 'critical', note: `changes the vetoers of every pending change: ${roles.join(', ')}; the removed key cannot veto it` }] : [];
}

function decodeMutav(ix: ResolvedInstruction & { programId: Address }, accounts: Omit<DecodedAccount, 'name'>[]): Body {
  const metas: AccountMeta[] = accounts.map((a) => ({
    address: a.address,
    role: a.signer ? (a.writable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER) : a.writable ? AccountRole.WRITABLE : AccountRole.READONLY,
  }));
  const parsed = parseMutavInstruction({ programAddress: ix.programId, accounts: metas, data: ix.data });
  const key = MUTAV_KEYS[parsed.instructionType];
  if (!key) throw new Error(`unknown MUTAV instruction ${parsed.instructionType}`);
  const end = mutavDataLength(key, ix.data);
  if (end !== ix.data.length) throw new Error(`instruction data has ${ix.data.length - end} unexpected trailing byte(s)`);
  const name = snake(key);
  const names = Object.keys(parsed.accounts as Record<string, unknown>);
  const { discriminator: _d, ...args } = (parsed as unknown as { data: Record<string, unknown> }).data;
  const n = named(accounts, names);
  const sysvar = n.accounts.find((a) => a.name === 'instructionsSysvar');
  const params = name === 'propose_config_change' ? (args.params as RoleParam[]) : [];
  const mixed = params.length > 1 && params.some(isRoleParam);
  return {
    name,
    args: toJson(args) as Record<string, Json>,
    ...n,
    risks: [MUTAV_RISK[name] ?? { level: 'high', note: 'not an admin instruction: the admin vault does not normally sign it' }, ...vetoerRisk(name, args), ...unsolicitedRisk(name, args, returnTo(n.accounts, ix.programId)), ...externalRisk(name, args)],
    // The program checks it by address too; a wrong one here is a malformed proposal, never pinnable.
    ...(mixed ? { fatal: MIXED_VETOER_FATAL } : {}),
    ...(sysvar && sysvar.address !== INSTRUCTIONS_SYSVAR ? { fatal: `${MALFORMED_FATAL}: instructionsSysvar is ${sysvar.address}, not ${INSTRUCTIONS_SYSVAR}` } : {}),
  };
}

// ---------------------------------------------------------------- native programs

const LOADER: Record<number, string> = {
  0: 'InitializeBuffer',
  1: 'Write',
  2: 'DeployWithMaxDataLen',
  3: 'Upgrade',
  4: 'SetAuthority',
  5: 'Close',
  6: 'ExtendProgram',
  7: 'SetAuthorityChecked',
  8: 'Migrate',
  9: 'ExtendProgramChecked',
};

function decodeLoader(r: Reader, a: Omit<DecodedAccount, 'name'>[]): Body {
  const tag = r.u32('loader tag');
  switch (tag) {
    case 0:
      return { name: 'InitializeBuffer', ...named(a, ['buffer'], ['authority']), risks: [{ level: 'high', note: 'creates a program buffer' }] };
    case 1: {
      const offset = r.u32('offset');
      const len = r.u64('bytes length');
      const bytes = r.bytes(Number(len), 'bytes');
      return { name: 'Write', args: { offset, length: bytes.length, bytesSha256: sha256Hex(bytes) }, ...named(a, ['buffer', 'authority']), risks: [{ level: 'high', note: 'writes program bytes into a buffer' }] };
    }
    case 2:
      return {
        name: 'DeployWithMaxDataLen',
        args: { maxDataLen: r.u64('max_data_len').toString() },
        ...named(a, ['payer', 'programData', 'program', 'buffer', 'rent', 'clock', 'systemProgram', 'authority']),
        risks: [{ level: 'critical', note: 'deploys a new program' }],
      };
    case 3:
      return {
        name: 'Upgrade',
        ...named(a, ['programData', 'program', 'buffer', 'spill', 'rent', 'clock', 'authority']),
        risks: [{ level: 'critical', note: 'replaces the program code with the buffer: the buffer is checked against --so and the intent hash' }],
      };
    case 4:
      return { name: 'SetAuthority', ...named(a, ['account', 'currentAuthority'], ['newAuthority']), risks: [{ level: 'critical', note: 'changes (or removes) an upgrade or buffer authority' }] };
    case 5:
      return { name: 'Close', ...named(a, ['account', 'recipient'], ['authority', 'program']), risks: [{ level: 'critical', note: 'closes a buffer or program account (a closed program cannot be redeployed at that address)' }] };
    case 6:
      return { name: 'ExtendProgram', args: { additionalBytes: r.u32('additional_bytes') }, ...named(a, ['programData', 'program'], ['systemProgram', 'payer']), risks: [{ level: 'caution', note: 'grows ProgramData' }] };
    case 7:
      return { name: 'SetAuthorityChecked', ...named(a, ['account', 'currentAuthority', 'newAuthority']), risks: [{ level: 'critical', note: 'changes an upgrade or buffer authority' }] };
    case 8:
      return { name: 'Migrate', ...named(a, ['programData', 'program', 'authority']), risks: [{ level: 'critical', note: 'migrates the program to loader v4' }] };
    case 9:
      return {
        name: 'ExtendProgramChecked',
        args: { additionalBytes: r.u32('additional_bytes') },
        ...named(a, ['programData', 'program', 'authority'], ['systemProgram', 'payer']),
        risks: [{ level: 'caution', note: 'grows ProgramData (signed by the upgrade authority)' }],
      };
    default:
      throw new Error(`unknown BPF Loader Upgradeable instruction ${tag}`);
  }
}

export const NONCE_FATAL = 'durable-nonce instruction: a member never signs a transaction with a durable nonce, and a vault never touches one';

function decodeSystem(r: Reader, a: Omit<DecodedAccount, 'name'>[]): Body {
  const tag = r.u32('system tag');
  switch (tag) {
    case 0:
      return {
        name: 'CreateAccount',
        args: { lamports: r.u64().toString(), space: r.u64().toString(), owner: r.key('owner') },
        ...named(a, ['from', 'newAccount']),
        risks: [{ level: 'caution', note: 'funds a new account' }],
      };
    case 1:
      return { name: 'Assign', args: { owner: r.key('owner') }, ...named(a, ['account']), risks: [{ level: 'critical', note: 'gives the account to another program' }] };
    case 2:
      return { name: 'Transfer', args: { lamports: r.u64().toString() }, ...named(a, ['from', 'to']), risks: [{ level: 'high', note: 'moves SOL' }] };
    case 4:
      return { name: 'AdvanceNonceAccount', ...named(a, ['nonceAccount', 'recentBlockhashes', 'nonceAuthority']), risks: [{ level: 'critical', note: NONCE_FATAL }], fatal: NONCE_FATAL };
    case 5:
      return {
        name: 'WithdrawNonceAccount',
        args: { lamports: r.u64().toString() },
        ...named(a, ['nonceAccount', 'recipient', 'recentBlockhashes', 'rent', 'nonceAuthority']),
        risks: [{ level: 'critical', note: NONCE_FATAL }],
        fatal: NONCE_FATAL,
      };
    case 6:
      return { name: 'InitializeNonceAccount', args: { authority: r.key('authority') }, ...named(a, ['nonceAccount', 'recentBlockhashes', 'rent']), risks: [{ level: 'critical', note: NONCE_FATAL }], fatal: NONCE_FATAL };
    case 7:
      return { name: 'AuthorizeNonceAccount', args: { authority: r.key('authority') }, ...named(a, ['nonceAccount', 'nonceAuthority']), risks: [{ level: 'critical', note: NONCE_FATAL }], fatal: NONCE_FATAL };
    case 8:
      return { name: 'Allocate', args: { space: r.u64().toString() }, ...named(a, ['account']), risks: [{ level: 'caution', note: 'allocates account space' }] };
    case 12:
      return { name: 'UpgradeNonceAccount', ...named(a, ['nonceAccount']), risks: [{ level: 'critical', note: NONCE_FATAL }], fatal: NONCE_FATAL };
    default:
      throw new UnknownTag(`System instruction ${tag} is not decoded`);
  }
}

const AUTHORITY_TYPES = ['MintTokens', 'FreezeAccount', 'AccountOwner', 'CloseAccount'];

function decodeToken(r: Reader, a: Omit<DecodedAccount, 'name'>[]): Body {
  const tag = r.u8('token tag');
  const amount = () => r.u64('amount').toString();
  switch (tag) {
    case 3:
      return { name: 'Transfer', args: { amount: amount() }, ...named(a, ['source', 'destination', 'authority']), risks: [{ level: 'high', note: 'moves tokens' }] };
    case 4:
      return { name: 'Approve', args: { amount: amount() }, ...named(a, ['source', 'delegate', 'owner']), risks: [{ level: 'critical', note: 'lets a delegate move tokens' }] };
    case 5:
      return { name: 'Revoke', ...named(a, ['source', 'owner']), risks: [{ level: 'caution', note: 'removes a delegate' }] };
    case 6: {
      const t = r.u8('authority_type');
      // COption<Pubkey> in token instruction data: a one-byte tag, then the key.
      const newAuthority = r.option(() => r.key('new_authority'), 'new_authority');
      return {
        name: 'SetAuthority',
        args: { authorityType: AUTHORITY_TYPES[t] ?? t, newAuthority },
        ...named(a, ['account', 'currentAuthority']),
        risks: [{ level: 'critical', note: 'changes a mint or token account authority' }],
      };
    }
    case 7:
      return { name: 'MintTo', args: { amount: amount() }, ...named(a, ['mint', 'account', 'mintAuthority']), risks: [{ level: 'high', note: 'mints tokens' }] };
    case 8:
      return { name: 'Burn', args: { amount: amount() }, ...named(a, ['account', 'mint', 'authority']), risks: [{ level: 'high', note: 'burns tokens' }] };
    case 9:
      return { name: 'CloseAccount', ...named(a, ['account', 'destination', 'owner']), risks: [{ level: 'high', note: 'closes a token account' }] };
    case 10:
      return { name: 'FreezeAccount', ...named(a, ['account', 'mint', 'freezeAuthority']), risks: [{ level: 'high', note: 'freezes a token account' }] };
    case 11:
      return { name: 'ThawAccount', ...named(a, ['account', 'mint', 'freezeAuthority']), risks: [{ level: 'caution', note: 'thaws a token account' }] };
    case 12:
      return {
        name: 'TransferChecked',
        args: { amount: amount(), decimals: r.u8('decimals') },
        ...named(a, ['source', 'mint', 'destination', 'authority']),
        risks: [{ level: 'high', note: 'moves tokens' }],
      };
    case 13:
      return {
        name: 'ApproveChecked',
        args: { amount: amount(), decimals: r.u8('decimals') },
        ...named(a, ['source', 'mint', 'delegate', 'owner']),
        risks: [{ level: 'critical', note: 'lets a delegate move tokens' }],
      };
    case 14:
      return { name: 'MintToChecked', args: { amount: amount(), decimals: r.u8('decimals') }, ...named(a, ['mint', 'account', 'mintAuthority']), risks: [{ level: 'high', note: 'mints tokens' }] };
    case 15:
      return { name: 'BurnChecked', args: { amount: amount(), decimals: r.u8('decimals') }, ...named(a, ['account', 'mint', 'authority']), risks: [{ level: 'high', note: 'burns tokens' }] };
    case 17:
      return { name: 'SyncNative', ...named(a, ['account']) };
    default:
      throw new UnknownTag(`token instruction ${tag} is not decoded`);
  }
}

function decodeAta(r: Reader, a: Omit<DecodedAccount, 'name'>[]): Body {
  const tag = r.data.length === 0 ? 0 : r.u8('ata tag');
  const create = ['payer', 'associatedAccount', 'wallet', 'mint', 'systemProgram', 'tokenProgram'];
  if (tag === 0) return { name: 'Create', ...named(a, create), risks: [{ level: 'caution', note: 'creates an associated token account' }] };
  if (tag === 1) return { name: 'CreateIdempotent', ...named(a, create), risks: [{ level: 'caution', note: 'creates an associated token account' }] };
  if (tag === 2) {
    return {
      name: 'RecoverNested',
      ...named(a, ['nestedAccount', 'nestedMint', 'destinationAccount', 'ownerAccount', 'ownerMint', 'wallet', 'tokenProgram']),
      risks: [{ level: 'high', note: 'moves tokens out of a nested associated token account' }],
    };
  }
  throw new UnknownTag(`associated token account instruction ${tag} is not decoded`);
}

function decodeComputeBudget(r: Reader, a: Omit<DecodedAccount, 'name'>[]): Body {
  const tag = r.u8('compute budget tag');
  const none = named(a, []);
  if (none.remaining.length) throw new Error('Compute Budget instructions take no accounts');
  switch (tag) {
    case 0:
      return { name: 'RequestUnits', args: { units: r.u32(), additionalFee: r.u32() }, ...none };
    case 1:
      return { name: 'RequestHeapFrame', args: { bytes: r.u32() }, ...none };
    case 2:
      return { name: 'SetComputeUnitLimit', args: { units: r.u32() }, ...none };
    case 3:
      return { name: 'SetComputeUnitPrice', args: { microLamports: r.u64().toString() }, ...none };
    case 4:
      return { name: 'SetLoadedAccountsDataSizeLimit', args: { bytes: r.u32() }, ...none };
    default:
      throw new UnknownTag(`Compute Budget instruction ${tag} is not decoded`);
  }
}

// ---------------------------------------------------------------- entry point

export type DecodeOptions = { /** Program ids decoded as MUTAV (the declared ID by default). */ mutavProgramIds?: Address[] };

export function familyOf(programId: Address, o: DecodeOptions = {}): Family {
  const mutav = o.mutavProgramIds ?? [MUTAV_PROGRAM_ADDRESS];
  if (mutav.includes(programId)) return 'mutav';
  if (programId === BPF_LOADER_UPGRADEABLE) return 'loader';
  if (programId === SYSTEM_PROGRAM) return 'system';
  if (programId === TOKEN_PROGRAM) return 'spl-token';
  if (programId === TOKEN_2022_PROGRAM) return 'token-2022';
  if (programId === ASSOCIATED_TOKEN_PROGRAM) return 'ata';
  if (programId === COMPUTE_BUDGET_PROGRAM) return 'compute-budget';
  return 'raw';
}

/** The runtime ignores trailing bytes (bincode, Anchor, SPL Token): padding must not turn a known instruction into a pinnable raw one. */
export const MALFORMED_FATAL = 'malformed instruction for a known program';

export function decodeInstruction(ix: ResolvedInstruction, o: DecodeOptions = {}): DecodedInstruction {
  const base = { dataHex: hex(ix.data), dataSha256: sha256Hex(ix.data), args: {}, remaining: [] as DecodedAccount[] };
  const rawAccounts = (): DecodedAccount[] =>
    ix.accounts.map((a, i) => (a ? { name: `accounts[${i}]`, ...a } : { name: `accounts[${i}]`, address: '(lookup table)' as Address, signer: false, writable: false }));
  const raw = (programId: Address, error: string, risks: Risk[] = []): DecodedInstruction => ({
    ...base,
    family: 'raw',
    programId,
    name: 'raw',
    accounts: rawAccounts(),
    error,
    risks: [{ level: 'high', note: `not decoded: ${error}` }, ...risks],
  });
  if (ix.programId === null) return raw('(lookup table)' as Address, 'the program id comes from an address lookup table');
  const programId = ix.programId;
  if (ix.accounts.some((a) => a === null)) return raw(programId, 'an account comes from an address lookup table (refused: every account must be in the message)');
  const accounts = ix.accounts as Omit<DecodedAccount, 'name'>[];
  const family = familyOf(programId, o);
  if (family === 'raw') return raw(programId, `unknown program${KNOWN_PROGRAM_LABELS[programId] ? ` (${KNOWN_PROGRAM_LABELS[programId]})` : ''}`);
  let body: Body;
  try {
    if (family === 'mutav') body = decodeMutav({ ...ix, programId }, accounts);
    else {
      const r = new Reader(ix.data);
      if (family === 'loader') body = decodeLoader(r, accounts);
      else if (family === 'system') body = decodeSystem(r, accounts);
      else if (family === 'spl-token' || family === 'token-2022') body = decodeToken(r, accounts);
      else if (family === 'ata') body = decodeAta(r, accounts);
      else body = decodeComputeBudget(r, accounts);
      r.end('instruction data');
    }
  } catch (e) {
    const reason = (e as Error).message;
    // An undecoded tag of a native program may be pinned raw; never for the loader or MUTAV (they only throw plain errors).
    if (e instanceof UnknownTag && family !== 'loader' && family !== 'mutav') return { ...raw(programId, reason), unknownTag: true };
    // A System nonce instruction stays fatal (with its own message) even when its accounts are short.
    const nonce = family === 'system' && ix.data.length >= 4 && [4, 5, 6, 7, 12].includes(new DataView(ix.data.buffer, ix.data.byteOffset).getUint32(0, true));
    const out = raw(programId, `${family} data or accounts do not decode: ${reason}`);
    return { ...out, fatal: nonce ? NONCE_FATAL : `${MALFORMED_FATAL}: ${reason}` };
  }
  return { ...base, family, programId, args: body.args ?? {}, name: body.name, accounts: body.accounts, remaining: body.remaining ?? [], risks: body.risks ?? [], ...(body.fatal ? { fatal: body.fatal } : {}) };
}
