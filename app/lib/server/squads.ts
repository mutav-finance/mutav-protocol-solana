/**
 * Squads v4 admin proposals, server-side (the SDK depends on web3.js v1, which
 * stays out of the browser bundle). Reads the multisig and its recent
 * proposals, and exports a proposal's vault transaction for members to import
 * into the Squads app, with a draft verify-proposal intent. No wallet signs
 * anything here: members create, approve and execute in the Squads app
 * (#152, NEW-R3-1 / NEW-R3-2). The vault signs the inner MUTAV instruction
 * only when the proposal executes, after the Squads time lock.
 */
import * as multisig from "@sqds/multisig";
import {
  Connection,
  PublicKey,
  TransactionInstruction,
  TransactionMessage,
} from "@solana/web3.js";
import { AccountRole, getBase58Decoder, type Address, type Instruction } from "@solana/kit";
import {
  bookPda,
  getAgencyBookDecoder,
  getPendingConfigChangeDecoder,
  pendingConfigPda,
  buildAllowlist,
  conversionNav,
  identifyMutavInstruction,
  MutavInstruction,
  MUTAV_PROGRAM_ADDRESS,
  parseMutavInstruction,
  publishedNav,
  coverageFromAccounts,
  ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
} from "@mutav-finance/mutav-protocol-solana";
import type { ServerEnv } from "./env";
import { isLiveProposal } from "../config-diff";
import { contextForProposal, decodeInstruction, emptyVaultTransaction, exposureLimitKeys, foreignPrograms, newMoneyAccount, squadsConfigChange, tokenAccountFacts, unknownTransactionAccount, type DecodeContext, type DecodedInstruction, type MultisigNow, type RawInstruction, type SquadsConfigAction } from "../proposal-decode";
import { bytesToHex, fromHex } from "../serde";
import type { ReserveView } from "../view";

export type ProposalStatus = "None" | "Draft" | "Active" | "Rejected" | "Approved" | "Executing" | "Executed" | "Cancelled";

export type ProposalView = {
  index: bigint;
  transaction: string;
  proposal: string;
  status: ProposalStatus;
  /** Unix seconds of the last status change, when Squads records one. */
  statusAt: bigint | null;
  approvals: string[];
  rejections: string[];
  /** Members who voted to cancel an Approved proposal. */
  cancellations: string[];
  /** At or below the multisig's stale index: Draft/Active can no longer be voted on. */
  stale: boolean;
  /** Approved and time lock elapsed at `now`. */
  executable: boolean;
  /** When the time lock ends (Approved only). */
  executableAt: bigint | null;
  /** Instructions inside the vault transaction, by name (MUTAV ones by their program name). */
  instructions: string[];
  /** Every instruction decoded for the approvers: arguments, checks against the chain now, red flags. */
  decoded: DecodedInstruction[];
  /** Program ids of instructions that are neither MUTAV nor Compute Budget: shown as "foreign instruction". */
  foreign: string[];
};

export type MultisigView = {
  address: string;
  vault: string;
  threshold: number;
  timeLock: number;
  members: { key: string; permissions: number }[];
  transactionIndex: bigint;
  staleTransactionIndex: bigint;
  proposals: ProposalView[];
};

const conn = (env: ServerEnv) => new Connection(env.rpcUrl, "confirmed");
const pk = (a: string) => new PublicKey(a);

export function vaultAddress(multisigAddress: string, vaultIndex = 0): string {
  const [vault] = multisig.getVaultPda({ multisigPda: pk(multisigAddress), index: vaultIndex });
  return vault.toBase58();
}

/** A vault transaction's instructions with their accounts resolved (null: beyond the static keys, i.e. through a lookup table). */
export function rawInstructions(tx: multisig.generated.VaultTransaction): RawInstruction[] {
  const keys = tx.message.accountKeys.map((k) => k.toBase58());
  return tx.message.instructions.map((ix) => ({
    programId: keys[ix.programIdIndex] ?? null,
    accounts: Array.from(ix.accountIndexes).map((i) => keys[i] ?? null),
    data: new Uint8Array(ix.data),
  }));
}

const VAULT_TX_DISC = Buffer.from(multisig.generated.vaultTransactionDiscriminator);
const CONFIG_TX_DISC = Buffer.from(multisig.generated.configTransactionDiscriminator);

/**
 * A proposal's transaction account, decoded by what it is. The SDK decoders
 * do not check the account discriminator, and a ConfigTransaction's first 81
 * bytes share the VaultTransaction layout, so trying one decoder and falling
 * back on a throw can read a config change as an empty vault transaction. The
 * owner must be the Squads v4 program and the 8-byte discriminator picks the
 * decoder; anything else is `unknown` (never a clean decode).
 */
export type TransactionAccount =
  | { kind: "vault"; raw: RawInstruction[] }
  | { kind: "config"; actions: SquadsConfigAction[] }
  | { kind: "unknown"; owner: string; reason: string };

export function decodeTransactionAccount(info: { owner: PublicKey; data: Buffer }): TransactionAccount {
  const owner = info.owner.toBase58();
  if (owner !== SQUADS_PROGRAM) return { kind: "unknown", owner, reason: `owned by ${owner}, not the Squads v4 program ${SQUADS_PROGRAM}` };
  const disc = Buffer.from(info.data.subarray(0, 8));
  try {
    if (disc.length === 8 && disc.equals(VAULT_TX_DISC)) return { kind: "vault", raw: rawInstructions(multisig.generated.VaultTransaction.deserialize(info.data)[0]) };
    if (disc.length === 8 && disc.equals(CONFIG_TX_DISC)) return { kind: "config", actions: multisig.generated.ConfigTransaction.deserialize(info.data)[0].actions.map(plainConfigAction) };
  } catch {
    return { kind: "unknown", owner, reason: "the account data could not be decoded" };
  }
  return { kind: "unknown", owner, reason: `discriminator ${bytesToHex(new Uint8Array(disc))} is neither a vault nor a config transaction` };
}

/** The token accounts each proposal points the payments or treasury at, read once. */
async function readMoneyAccounts(c: Connection, addrs: string[]): Promise<DecodeContext["tokenAccounts"]> {
  const unique = [...new Set(addrs)];
  const out: NonNullable<DecodeContext["tokenAccounts"]> = {};
  for (let k = 0; k < unique.length; k += BATCH) {
    const chunk = unique.slice(k, k + BATCH);
    const infos = await c.getMultipleAccountsInfo(chunk.map(pk), "confirmed");
    chunk.forEach((a, i) => {
      const info = infos[i];
      out[a] = tokenAccountFacts(info ? { owner: info.owner.toBase58(), data: new Uint8Array(info.data) } : null);
    });
  }
  return out;
}

/**
 * Decode the shown proposals' instructions for the approvers, after reading
 * once the facts they need: the token accounts set_payments_account /
 * set_treasury_account point at, the NAV now, and the ALLOWLIST root.
 */
async function decodeProposals<P extends Omit<ProposalView, "decoded" | "foreign"> & { account: TransactionAccount | null }>(
  env: ServerEnv,
  c: Connection,
  shown: P[],
  reserve?: Pick<ReserveView, "config" | "protocol" | "state" | "addresses" | "external" | "now">,
  msNow?: MultisigNow,
): Promise<ProposalView[]> {
  const flat = shown.flatMap((p) => (p.account?.kind === "vault" ? p.account.raw : []));
  const ctx: DecodeContext = { programId: env.programId, configAddress: env.configAddress };
  if (reserve) {
    const sol = coverageFromAccounts(reserve.config, reserve.state, { now: reserve.now, external: reserve.external });
    ctx.config = { protocol: reserve.protocol, config: reserve.config };
    ctx.configAddress = reserve.addresses.config;
    ctx.protocolAddress = reserve.addresses.protocol;
    ctx.nav = { conversion: conversionNav(reserve.state.sharesOutstanding, sol.netAssets), published: publishedNav(sol.netAssets, reserve.state.sharesOutstanding) };
    ctx.paymentsOwner = env.paymentsOwner;
    const money = flat.map((ix) => newMoneyAccount(ix, env.programId)).filter((a): a is string => a !== null);
    if (money.length > 0) ctx.tokenAccounts = await readMoneyAccounts(c, money);
    // Audit #5 R5T-4: the exposure limit a proposal changes, read from its book ("from").
    const keys = [...new Set(flat.flatMap((ix) => exposureLimitKeys(ix, env.programId)))];
    if (keys.length > 0) {
      const books = await Promise.all(keys.map((k) => bookPda(reserve.addresses.config as Address, fromHex(k), { programAddress: env.programId as Address })));
      const infos = await c.getMultipleAccountsInfo(books.map((b) => pk(b)), "confirmed");
      ctx.exposureLimits = {};
      keys.forEach((k, i) => {
        const info = infos[i];
        // null: no book yet (R5T-4), so activation would fail.
        ctx.exposureLimits![k] = info ? getAgencyBookDecoder().decode(new Uint8Array(info.data)).exposureLimit : null;
      });
    }
    // Audit #5 A-R3-1: a cancel names its target; what each slot holds now (kept for live proposals only).
    const o = { programAddress: env.programId as Address };
    const slots = [
      { target: "protocol" as const, at: await pendingConfigPda(reserve.addresses.protocol as Address, o) },
      { target: "reserve" as const, at: await pendingConfigPda(reserve.addresses.config as Address, o) },
    ];
    const cancels = flat.some((ix) => {
      try {
        return ix.programId === env.programId && identifyMutavInstruction(ix.data) === MutavInstruction.CancelConfigChange;
      } catch {
        return false;
      }
    });
    const infos = cancels ? await c.getMultipleAccountsInfo(slots.map((s) => pk(s.at)), "confirmed") : [];
    ctx.pendingSlots = Object.fromEntries(
      slots.map((s, i) => {
        const info = infos[i];
        // Owned by the program: a foreign-owned account at the PDA is not a pending change (S-R4-4).
        const pending = !cancels ? undefined : info && info.owner.toBase58() === env.programId ? getPendingConfigChangeDecoder().decode(new Uint8Array(info.data)) : null;
        return [s.at, { target: s.target, pending }];
      }),
    );
  }
  const isRoot = (ix: RawInstruction) => {
    try {
      return ix.programId === env.programId && identifyMutavInstruction(ix.data) === MutavInstruction.SetAllowlistRoot;
    } catch {
      return false;
    }
  };
  if (flat.some(isRoot)) ctx.allowlistRoot = env.allowlist.length > 0 ? bytesToHex((await buildAllowlist(env.allowlist)).root) : null;
  return shown.map(({ account, ...p }) => {
    // Checks against the NAV now only for proposals that can still execute.
    const pctx = contextForProposal(ctx, isLiveProposal(p));
    const decoded = decodeAccount(account, pctx, msNow);
    const instructions = decoded.map((d) => (d.program === "foreign" ? `${d.name} (${d.programId})` : d.name));
    return { ...p, instructions, decoded, foreign: foreignPrograms(decoded) };
  });
}

/**
 * One transaction account as the approvers read it. A config change has every
 * action decoded and flagged (NEW-R3-2); an unknown account or a vault
 * transaction with no instruction is a red flag of its own. No account (closed
 * or never created): nothing to show.
 */
export function decodeAccount(account: TransactionAccount | null, ctx: DecodeContext, msNow?: MultisigNow): DecodedInstruction[] {
  if (!account) return [];
  switch (account.kind) {
    case "vault":
      return account.raw.length === 0 ? [emptyVaultTransaction(SQUADS_PROGRAM)] : account.raw.map((ix) => decodeInstruction(ix, ctx));
    case "config":
      return [squadsConfigChange(SQUADS_PROGRAM, account.actions, msNow)];
    case "unknown":
      return [unknownTransactionAccount(account.owner, account.reason)];
  }
}

/** A Squads `ConfigAction` as plain values for the decoder (every variant of `ConfigActionRecord`). */
export function plainConfigAction(a: multisig.generated.ConfigAction): SquadsConfigAction {
  switch (a.__kind) {
    case "AddMember":
      return { kind: "AddMember", key: a.newMember.key.toBase58(), permissions: a.newMember.permissions.mask };
    case "RemoveMember":
      return { kind: "RemoveMember", key: a.oldMember.toBase58() };
    case "ChangeThreshold":
      return { kind: "ChangeThreshold", threshold: a.newThreshold };
    case "SetTimeLock":
      return { kind: "SetTimeLock", seconds: a.newTimeLock };
    case "AddSpendingLimit":
      return {
        kind: "AddSpendingLimit",
        createKey: a.createKey.toBase58(),
        vaultIndex: a.vaultIndex,
        mint: a.mint.toBase58(),
        amount: BigInt(a.amount.toString()),
        period: a.period,
        members: a.members.map((k) => k.toBase58()),
        destinations: a.destinations.map((k) => k.toBase58()),
      };
    case "RemoveSpendingLimit":
      return { kind: "RemoveSpendingLimit", spendingLimit: a.spendingLimit.toBase58() };
    case "SetRentCollector":
      return { kind: "SetRentCollector", rentCollector: a.newRentCollector ? a.newRentCollector.toBase58() : null };
    default:
      return { kind: "Unknown", name: String((a as { __kind?: unknown }).__kind) };
  }
}

const statusAt = (s: multisig.generated.ProposalStatus): bigint | null =>
  "timestamp" in s && s.timestamp !== undefined ? BigInt(s.timestamp.toString()) : null;

/** Most proposal indices read back from the newest; the pilot multisig makes a handful a week. */
export const MAX_PROPOSAL_SCAN = 256;
/** Finished proposals shown besides every live one. */
const RECENT_FINISHED = 10;
/** Accounts per getMultipleAccountsInfo call (the RPC limit is 100). */
const BATCH = 100;

/** Indices to scan, newest first: every index back to the first, at most MAX_PROPOSAL_SCAN. */
export function scanIndices(txIndex: bigint, max = MAX_PROPOSAL_SCAN): bigint[] {
  const from = txIndex > BigInt(max) ? txIndex - BigInt(max) + 1n : 1n;
  const out: bigint[] = [];
  for (let i = txIndex; i >= from; i--) out.push(i);
  return out;
}

/**
 * The multisig and its proposals (A3): EVERY proposal that can still execute
 * or be voted on (scanned back MAX_PROPOSAL_SCAN indices, so an old Approved
 * set_config waiting on the time lock is never missed), plus the last few
 * finished ones for context.
 */
export async function readMultisig(env: ServerEnv, now: bigint, reserve?: Pick<ReserveView, "config" | "protocol" | "state" | "addresses" | "external" | "now">): Promise<MultisigView> {
  if (!env.squadsMultisig) throw new Error("SQUADS_MULTISIG is not set");
  const c = conn(env);
  const msPda = pk(env.squadsMultisig);
  const ms = await multisig.accounts.Multisig.fromAccountAddress(c, msPda);
  const txIndex = BigInt(ms.transactionIndex.toString());
  const staleIndex = BigInt(ms.staleTransactionIndex.toString());
  const indices = scanIndices(txIndex);
  const pdas = indices.flatMap((i) => [
    multisig.getTransactionPda({ multisigPda: msPda, index: i })[0],
    multisig.getProposalPda({ multisigPda: msPda, transactionIndex: i })[0],
  ]);
  const infos: Awaited<ReturnType<Connection["getMultipleAccountsInfo"]>> = [];
  for (let k = 0; k < pdas.length; k += BATCH) infos.push(...(await c.getMultipleAccountsInfo(pdas.slice(k, k + BATCH))));
  type Scanned = Omit<ProposalView, "decoded" | "foreign"> & { account: TransactionAccount | null };
  const all: Scanned[] = indices.map((i, n) => {
    const txPda = pdas[2 * n]!;
    const propPda = pdas[2 * n + 1]!;
    const txInfo = infos[2 * n] ?? null;
    const propInfo = infos[2 * n + 1] ?? null;
    const account = txInfo ? decodeTransactionAccount(txInfo) : null;
    let view: Omit<ProposalView, "instructions" | "decoded" | "foreign" | "index" | "transaction" | "proposal" | "stale"> = {
      status: "None",
      statusAt: null,
      approvals: [],
      rejections: [],
      cancellations: [],
      executable: false,
      executableAt: null,
    };
    if (propInfo) {
      const [p] = multisig.accounts.Proposal.fromAccountInfo(propInfo);
      const at = statusAt(p.status);
      const executableAt = p.status.__kind === "Approved" && at !== null ? at + BigInt(ms.timeLock) : null;
      view = {
        status: p.status.__kind as ProposalStatus,
        statusAt: at,
        approvals: p.approved.map((k) => k.toBase58()),
        rejections: p.rejected.map((k) => k.toBase58()),
        cancellations: p.cancelled.map((k) => k.toBase58()),
        executable: executableAt !== null && now >= executableAt,
        executableAt,
      };
    }
    return { index: i, transaction: txPda.toBase58(), proposal: propPda.toBase58(), instructions: [], account, stale: i <= staleIndex, ...view };
  });
  const live = all.filter((p) => isLiveProposal(p));
  const finished = all.filter((p) => !isLiveProposal(p) && p.status !== "None").slice(0, RECENT_FINISHED);
  const shown = [...live, ...finished].sort((a, b) => (a.index < b.index ? 1 : a.index > b.index ? -1 : 0));
  const members = ms.members.map((m) => ({ key: m.key.toBase58(), permissions: m.permissions.mask }));
  const proposals = await decodeProposals(env, c, shown, reserve, { threshold: ms.threshold, timeLock: ms.timeLock, members });
  return {
    address: env.squadsMultisig,
    vault: vaultAddress(env.squadsMultisig),
    threshold: ms.threshold,
    timeLock: ms.timeLock,
    members,
    transactionIndex: txIndex,
    staleTransactionIndex: staleIndex,
    proposals,
  };
}

/** A kit instruction as a web3.js v1 instruction (for the Squads message). */
export function toLegacyInstruction(ix: Instruction): TransactionInstruction {
  return new TransactionInstruction({
    programId: pk(ix.programAddress),
    keys: (ix.accounts ?? []).map((m) => ({
      pubkey: pk(m.address),
      isSigner: m.role === AccountRole.READONLY_SIGNER || m.role === AccountRole.WRITABLE_SIGNER,
      isWritable: m.role === AccountRole.WRITABLE || m.role === AccountRole.WRITABLE_SIGNER,
    })),
    data: Buffer.from(ix.data ?? new Uint8Array()),
  });
}

/** Every signer inside a vault transaction must be the vault itself. */
export function assertOnlyVaultSigns(ixs: Instruction[], vault: string) {
  for (const ix of ixs) {
    for (const m of ix.accounts ?? []) {
      const signer = m.role === AccountRole.READONLY_SIGNER || m.role === AccountRole.WRITABLE_SIGNER;
      if (signer && m.address !== vault) throw new Error(`instruction needs signer ${m.address}, not the vault ${vault}`);
    }
  }
}

/**
 * The proposal as members import it into the Squads app: the legacy
 * MESSAGE alone (no signature count, no signature slots), base58-encoded,
 * whose fee payer and only signer is the vault, with no lookup tables. That
 * is what the Squads v4 TX Builder's "Import base58 encoded tx" reads
 * (docs.squads.so transaction builder; smartcontractkit/ccip-solana-bs58-generator
 * src/core/transaction-builder.ts). A serialized transaction would prepend a
 * signature count and 64 zero bytes.
 * Nothing here signs; this app never asks a wallet to sign a proposal. The
 * index is the one the proposal takes if nobody creates another first.
 */
export async function composeVaultExport(env: ServerEnv, inner: Instruction[]): Promise<{ tx: string; index: bigint; vault: string }> {
  if (!env.squadsMultisig) throw new Error("SQUADS_MULTISIG is not set");
  const c = conn(env);
  const vault = vaultAddress(env.squadsMultisig);
  assertOnlyVaultSigns(inner, vault);
  const ms = await multisig.accounts.Multisig.fromAccountAddress(c, pk(env.squadsMultisig));
  const index = BigInt(ms.transactionIndex.toString()) + 1n;
  const { blockhash } = await c.getLatestBlockhash("confirmed");
  const msg = new TransactionMessage({ payerKey: pk(vault), recentBlockhash: blockhash, instructions: inner.map(toLegacyInstruction) }).compileToLegacyMessage();
  return { tx: getBase58Decoder().decode(msg.serialize()), index, vault };
}

/** A decoded value as verify-proposal reports it (scripts/release/lib/decode.ts `toJson`): bigints as strings, bytes as hex, options unwrapped. */
function intentJson(v: unknown): unknown {
  if (v === null || v === undefined) return null;
  if (typeof v === "bigint") return v.toString();
  if (typeof v === "number" || typeof v === "string" || typeof v === "boolean") return v;
  if (v instanceof Uint8Array) return bytesToHex(v);
  if (Array.isArray(v)) return v.map(intentJson);
  if (typeof v === "object") {
    const o = v as Record<string, unknown>;
    if (o.__option === "Some") return intentJson(o.value);
    if (o.__option === "None") return null;
    return Object.fromEntries(Object.entries(o).map(([k, x]) => [k, intentJson(x)]));
  }
  throw new Error(`cannot represent ${typeof v} in an intent`);
}

const snake = (k: string) => k.replace(/(?<!^)[A-Z]/g, (ch) => `_${ch}`).toLowerCase();
const MUTAV_KEYS = Object.fromEntries(Object.entries(MutavInstruction).filter(([, v]) => typeof v === "number").map(([k, v]) => [v as number, k])) as Record<number, string>;

/** Account names verify-proposal gives an ATA create (scripts/release/lib/decode.ts). */
const ATA_CREATE_ACCOUNTS = ["payer", "associatedAccount", "wallet", "mint", "systemProgram", "tokenProgram"] as const;

/** Admin multisig time-lock floor on localnet and devnet (ADR 0020; docs/security/verify-proposal.md). */
export const ADMIN_MIN_TIME_LOCK_SECS = 300;

/**
 * A draft intent for `bun run verify-proposal` (format: scripts/release/lib/intent.ts):
 * the inner MUTAV instructions with Codama account names (and an ATA create), the vault as
 * `$vault`. A draft only: members review it in a PR before the proposal exists.
 */
export function proposalIntent(env: ServerEnv, index: bigint, title: string, inner: Instruction[]) {
  if (!env.squadsMultisig) throw new Error("SQUADS_MULTISIG is not set");
  const vault = vaultAddress(env.squadsMultisig);
  const acct = (a: string) => (a === vault ? "$vault" : a);
  const instructions = inner.map((ix) => {
    const metas = ix.accounts ?? [];
    // A token return creates the compliance account's ATA first (verify-proposal decodes it as ata.CreateIdempotent).
    if (ix.programAddress === ASSOCIATED_TOKEN_PROGRAM_ADDRESS && ix.data?.length === 1 && ix.data[0] === 1 && metas.length === ATA_CREATE_ACCOUNTS.length) {
      return { program: "ata", name: "CreateIdempotent", args: {}, accounts: Object.fromEntries(ATA_CREATE_ACCOUNTS.map((n, i) => [n, acct(metas[i]!.address)])), remainingAccounts: [] };
    }
    if (ix.programAddress !== env.programId) throw new Error(`instruction for ${ix.programAddress}: only MUTAV instructions and an ATA create are exported`);
    const parsed = parseMutavInstruction({ programAddress: ix.programAddress, accounts: ix.accounts ?? [], data: ix.data ?? new Uint8Array() } as Parameters<typeof parseMutavInstruction>[0]);
    const named = Object.keys(parsed.accounts as Record<string, unknown>);
    const args = Object.fromEntries(Object.entries((parsed as unknown as { data: Record<string, unknown> }).data).filter(([k]) => k !== "discriminator"));
    return {
      program: "mutav",
      name: snake(MUTAV_KEYS[parsed.instructionType]!),
      args: intentJson(args),
      accounts: Object.fromEntries(named.map((n, i) => [n, acct(metas[i]!.address)])),
      remainingAccounts: metas.slice(named.length).map((m) => acct(m.address)),
    };
  });
  return {
    version: "mutav-proposal-intent/v1",
    cluster: env.cluster,
    multisig: env.squadsMultisig,
    index: Number(index),
    title,
    notes: "Draft exported from /admin. Review and merge it in a PR before anyone creates the proposal (docs/security/verify-proposal.md).",
    mutavProgramId: env.programId,
    minTimeLockSecs: ADMIN_MIN_TIME_LOCK_SECS,
    transaction: { kind: "vault", vaultIndex: 0, ephemeralSigners: 0, instructions },
  };
}

/** Program ids a relayed transaction may touch (the relay refuses anything else). */
export const SQUADS_PROGRAM = multisig.PROGRAM_ID.toBase58();
export const MUTAV_DEFAULT = MUTAV_PROGRAM_ADDRESS as Address;
