/**
 * Squads v4 admin proposals, server-side (the SDK depends on web3.js v1, which
 * stays out of the browser bundle). Reads the multisig and its recent
 * proposals, and composes UNSIGNED transactions for a member's wallet to sign:
 * create on every cluster (vault transaction + proposal; on localnet also the
 * creator's approval); approve, reject, cancel and execute on localnet only (members vote
 * and execute in the Squads app, NEW-R3-1 / NEW-R3-2). The vault signs the
 * inner MUTAV instruction only when the proposal executes, after the Squads
 * time lock.
 */
import * as multisig from "@sqds/multisig";
import {
  ComputeBudgetProgram,
  Connection,
  PublicKey,
  TransactionInstruction,
  TransactionMessage,
  VersionedTransaction,
} from "@solana/web3.js";
import { AccountRole, type Address, type Instruction } from "@solana/kit";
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
  publishedNav,
  coverageFromAccounts,
} from "@mutav-finance/mutav-protocol-solana";
import type { ServerEnv } from "./env";
import { IN_APP_APPROVAL } from "../flags";
import { SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT, SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT } from "./compose";
import { baselineCovers, isConfigWrite, isLiveProposal, parseBaselineMemo, setConfigFields, staleCarry, staleCarryText, type ConfigSnapshot } from "../config-diff";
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
  reserve?: Pick<ReserveView, "config" | "protocol" | "state" | "addresses">,
  msNow?: MultisigNow,
): Promise<ProposalView[]> {
  const flat = shown.flatMap((p) => (p.account?.kind === "vault" ? p.account.raw : []));
  const ctx: DecodeContext = { programId: env.programId, configAddress: env.configAddress };
  if (reserve) {
    const sol = coverageFromAccounts(reserve.config, reserve.state);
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
export async function readMultisig(env: ServerEnv, now: bigint, reserve?: Pick<ReserveView, "config" | "protocol" | "state" | "addresses">): Promise<MultisigView> {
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

async function unsigned(env: ServerEnv, payer: string, ixs: TransactionInstruction[]): Promise<string> {
  const { blockhash } = await conn(env).getLatestBlockhash("confirmed");
  const msg = new TransactionMessage({ payerKey: pk(payer), recentBlockhash: blockhash, instructions: ixs }).compileToV0Message();
  return Buffer.from(new VersionedTransaction(msg).serialize()).toString("base64");
}

/**
 * Compose an unsigned proposal create for a member's wallet. Off localnet it
 * is create-only (vault_transaction_create + proposal_create): the creator
 * approves in the Squads client after `bun run verify-proposal`, like every
 * other member, so this app never composes an approval off localnet
 * (NEW-R3-1). The member's wallet must show only those two instructions; it
 * cannot tell whether this server swapped the inner bytes, which is what the
 * local verification checks. The creator's approval is included only when
 * both the build (`IN_APP_APPROVAL`) and `env.cluster` are localnet, for the
 * demo and the e2e.
 */
export async function composeProposalCreate(env: ServerEnv, member: string, inner: Instruction[], memo: string): Promise<{ tx: string; index: bigint }> {
  if (!env.squadsMultisig) throw new Error("SQUADS_MULTISIG is not set");
  const c = conn(env);
  const msPda = pk(env.squadsMultisig);
  const vault = vaultAddress(env.squadsMultisig);
  assertOnlyVaultSigns(inner, vault);
  const ms = await multisig.accounts.Multisig.fromAccountAddress(c, msPda);
  const index = BigInt(ms.transactionIndex.toString()) + 1n;
  const { blockhash } = await c.getLatestBlockhash("confirmed");
  const creator = pk(member);
  const ixs = [
    multisig.instructions.vaultTransactionCreate({
      multisigPda: msPda,
      transactionIndex: index,
      creator,
      rentPayer: creator,
      vaultIndex: 0,
      ephemeralSigners: 0,
      transactionMessage: new TransactionMessage({ payerKey: pk(vault), recentBlockhash: blockhash, instructions: inner.map(toLegacyInstruction) }),
      memo,
    }),
    multisig.instructions.proposalCreate({ multisigPda: msPda, transactionIndex: index, creator, rentPayer: creator }),
    ...(IN_APP_APPROVAL && env.cluster === "localnet" ? [multisig.instructions.proposalApprove({ multisigPda: msPda, transactionIndex: index, member: creator })] : []),
  ];
  return { tx: await unsigned(env, member, ixs), index };
}

export type ProposalAction = "approve" | "reject" | "cancel" | "execute";

/**
 * Compose an unsigned vote (approve, reject, cancel) or execute for a
 * member's wallet. Localnet only, by build (`IN_APP_APPROVAL`) and by
 * `env.cluster` both: on devnet members vote and execute in the Squads app,
 * after `bun run verify-proposal` (NEW-R3-1). The route also refuses.
 */
export async function composeProposalAction(env: ServerEnv, member: string, index: bigint, action: ProposalAction, config?: ConfigSnapshot): Promise<string> {
  if (!IN_APP_APPROVAL || env.cluster !== "localnet") throw new ProposalRefusedError(`${action} is not offered on ${env.cluster}: approve, reject, cancel and execute in the Squads app`);
  if (!env.squadsMultisig) throw new Error("SQUADS_MULTISIG is not set");
  const args = { multisigPda: pk(env.squadsMultisig), transactionIndex: index, member: pk(member) };
  switch (action) {
    case "approve":
      return unsigned(env, member, [multisig.instructions.proposalApprove(args)]);
    case "reject":
      // Active proposals: enough rejections (members − threshold + 1) make it Rejected.
      return unsigned(env, member, [multisig.instructions.proposalReject(args)]);
    case "cancel":
      // Approved proposals: `threshold` cancel votes make it Cancelled (V2 reallocates the vote list).
      return unsigned(env, member, [multisig.instructions.proposalCancelV2(args)]);
    case "execute": {
      // Cheap reads first: only a member may ask, only for an Approved
      // proposal, before any history read (the stale-carry memo lookup).
      await assertExecutable(env, member, index);
      const writesConfig = config ? await assertNoStaleCarry(env, index, config) : false;
      const { instruction } = await multisig.instructions.vaultTransactionExecute({ connection: conn(env), ...args });
      // The inner instructions run inside this transaction: at opt-level "z"
      // the larger ones pass the 200,000-CU default (compose.ts); the
      // refresh + set_reserve_config + refresh bundle needs the most.
      const units = writesConfig ? SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT : SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT;
      return unsigned(env, member, [ComputeBudgetProgram.setComputeUnitLimit({ units }), instruction]);
    }
  }
}

export class ProposalRefusedError extends Error {
  override name = "ProposalRefusedError";
}

/** `member` holds a seat in the configured multisig (one account read). Returns the multisig. */
export async function assertMember(env: ServerEnv, member: string): Promise<multisig.accounts.Multisig> {
  if (!env.squadsMultisig) throw new ProposalRefusedError("SQUADS_MULTISIG is not set");
  const ms = await multisig.accounts.Multisig.fromAccountAddress(conn(env), pk(env.squadsMultisig));
  if (!ms.members.some((m) => m.key.toBase58() === member)) throw new ProposalRefusedError(`${member} is not a member of the multisig ${env.squadsMultisig}`);
  return ms;
}

/** Execute is composed only for a member, and only for an Approved proposal. */
async function assertExecutable(env: ServerEnv, member: string, index: bigint) {
  await assertMember(env, member);
  const [propPda] = multisig.getProposalPda({ multisigPda: pk(env.squadsMultisig!), transactionIndex: index });
  const info = await conn(env).getAccountInfo(propPda, "confirmed");
  let status: string | null = null;
  if (info) {
    try {
      status = multisig.accounts.Proposal.fromAccountInfo(info)[0].status.__kind;
    } catch {
      status = null;
    }
  }
  if (status !== "Approved") throw new ProposalRefusedError(`proposal #${index} is ${status ?? "missing"}, not Approved: nothing to execute`);
}

// ── The memo a proposal was created with (A3 stale-carry baseline) ─────────
//
// Squads keeps the memo in the create instruction, not in the account, so it
// is read back from history. Anyone can touch the transaction PDA (before or
// after it exists) with a transaction of their own, so the lookup accepts
// only a successful, top-level Squads `vaultTransactionCreate` for exactly
// this multisig and transaction PDA, whose creator is the one recorded
// on-chain, and takes the memo from that same instruction. Anything else is
// ignored; no match fails closed.

/** Signatures per getSignaturesForAddress page (the RPC maximum). */
const SIGNATURE_PAGE = 1000;
/** Pages read back before giving up (fail closed): 20,000 signatures. */
export const MAX_SIGNATURE_PAGES = 20;
/** Transactions fetched looking for the create before giving up (fail closed). */
export const MAX_CREATE_TX_READS = 100;

type SignatureRow = { signature: string; err: unknown };

/**
 * Every successful signature on an address, oldest first: pages back with
 * `before` until the history is exhausted. Throws past MAX_SIGNATURE_PAGES.
 */
export async function signaturesOldestFirst(page: (before: string | undefined) => Promise<SignatureRow[]>, maxPages = MAX_SIGNATURE_PAGES): Promise<string[]> {
  const out: string[] = [];
  let before: string | undefined;
  for (let n = 0; ; n++) {
    if (n >= maxPages) throw new StaleCarryError(`the proposal's transaction account has more than ${maxPages * SIGNATURE_PAGE} signatures: its creation cannot be located, so execute is refused (reject or cancel it and propose again)`);
    const rows = await page(before);
    for (const r of rows) if (!r.err) out.push(r.signature);
    if (rows.length < SIGNATURE_PAGE) break;
    before = rows.at(-1)!.signature;
  }
  return out.reverse();
}

/** A transaction's top-level instructions over its full account list (static keys, then loaded ones). */
export type CompiledTxLike = { keys: string[]; instructions: { programIdIndex: number; accountKeyIndexes: number[]; data: Uint8Array }[] };
/** The create instruction the memo may come from. */
export type CreateMatch = { multisig: string; transaction: string; creator: string };

const CREATE_DISC = Buffer.from(multisig.generated.vaultTransactionCreateInstructionDiscriminator);

/**
 * The memo of the top-level `vaultTransactionCreate` in `tx` whose accounts
 * are [multisig, transaction, creator, …] as wanted; null when none is.
 */
export function createMemoIn(tx: CompiledTxLike, want: CreateMatch): { memo: string | null } | null {
  for (const ix of tx.instructions) {
    if (tx.keys[ix.programIdIndex] !== SQUADS_PROGRAM) continue;
    const data = Buffer.from(ix.data);
    if (data.length < 8 || !data.subarray(0, 8).equals(CREATE_DISC)) continue;
    const acc = ix.accountKeyIndexes.map((i) => tx.keys[i]);
    if (acc[0] !== want.multisig || acc[1] !== want.transaction || acc[2] !== want.creator) continue;
    try {
      const [decoded] = multisig.generated.vaultTransactionCreateStruct.deserialize(data);
      return { memo: decoded.args.memo ?? null };
    } catch {
      continue;
    }
  }
  return null;
}

/**
 * The memo from the oldest successful transaction holding a matching create,
 * reading at most MAX_CREATE_TX_READS transactions (fail closed past it).
 * Null when none matches.
 */
export async function findCreateMemo(
  signatures: string[],
  fetchTx: (signature: string) => Promise<CompiledTxLike | null>,
  want: CreateMatch,
  maxReads = MAX_CREATE_TX_READS,
): Promise<string | null> {
  for (const [n, sig] of signatures.entries()) {
    if (n >= maxReads) throw new StaleCarryError(`more than ${maxReads} transactions touched the proposal's transaction account before a matching create: execute is refused (reject or cancel it and propose again)`);
    const tx = await fetchTx(sig);
    if (!tx) continue;
    const hit = createMemoIn(tx, want);
    if (hit) return hit.memo;
  }
  return null;
}

/**
 * The memo proposal `index` was created with, by the on-chain `creator` of its
 * vault transaction. Null when no matching create is in the RPC's history.
 */
export async function readCreateMemo(env: ServerEnv, index: bigint, creator: string): Promise<string | null> {
  if (!env.squadsMultisig) return null;
  const c = conn(env);
  const [txPda] = multisig.getTransactionPda({ multisigPda: pk(env.squadsMultisig), index });
  // A found memo never changes (the create is final): one lookup per transaction PDA and creator.
  const cacheKey = `${txPda.toBase58()}:${creator}`;
  const hit = memoCache.get(cacheKey);
  if (hit !== undefined) return hit;
  const memo = await lookupCreateMemo(c, env.squadsMultisig, txPda, creator);
  if (memo !== null) {
    if (memoCache.size >= MAX_MEMO_CACHE) memoCache.delete(memoCache.keys().next().value!);
    memoCache.set(cacheKey, memo);
  }
  return memo;
}

/** Found create memos, by transaction PDA and creator (never a miss: a create may land later). */
const memoCache = new Map<string, string>();
const MAX_MEMO_CACHE = 512;
export const clearMemoCache = () => memoCache.clear();

async function lookupCreateMemo(c: Connection, multisigAddress: string, txPda: PublicKey, creator: string): Promise<string | null> {
  const sigs = await signaturesOldestFirst((before) => c.getSignaturesForAddress(txPda, { limit: SIGNATURE_PAGE, before }, "confirmed"));
  return findCreateMemo(
    sigs,
    async (sig) => {
      const tx = await c.getTransaction(sig, { commitment: "confirmed", maxSupportedTransactionVersion: 0 });
      if (!tx || tx.meta?.err) return null;
      const msg = tx.transaction.message;
      const keys = msg.getAccountKeys({ accountKeysFromLookups: tx.meta?.loadedAddresses ?? undefined }).keySegments().flat().map((k) => k.toBase58());
      return { keys, instructions: msg.compiledInstructions.map((ix) => ({ programIdIndex: ix.programIdIndex, accountKeyIndexes: ix.accountKeyIndexes, data: ix.data })) };
    },
    { multisig: multisigAddress, transaction: txPda.toBase58(), creator },
  );
}

/**
 * Stale-carry check before executing a set_config proposal (A3): every field
 * it writes must still hold the value it had when the proposal was made.
 */
async function assertNoStaleCarry(env: ServerEnv, index: bigint, config: ConfigSnapshot): Promise<boolean> {
  const [txPda] = multisig.getTransactionPda({ multisigPda: pk(env.squadsMultisig!), index });
  const info = await conn(env).getAccountInfo(txPda, "confirmed");
  if (!info) return false;
  const account = decodeTransactionAccount(info);
  if (account.kind !== "vault") throw new ProposalRefusedError(`proposal #${index} is not a vault transaction${account.kind === "unknown" ? ` (${account.reason})` : ""}: nothing to execute here`);
  const [vt] = multisig.generated.VaultTransaction.deserialize(info.data);
  const fields = setConfigFieldsOf(vt, env.programId);
  if (fields === null) return false;
  const baseline = parseBaselineMemo(await readCreateMemo(env, index, vt.creator.toBase58()));
  if (!baseline || !baselineCovers(baseline, fields)) {
    throw new StaleCarryError(`proposal #${index} writes a config but its memo does not record the values of exactly the fields it writes (made outside this app, or its creation is not in this RPC's history): reject or cancel it and propose again`);
  }
  const moved = staleCarry(baseline, config);
  if (moved.length > 0) throw new StaleCarryError(staleCarryText(index, moved));
  return true;
}

/** The fields the vault transaction's set_config writes, or null when it has none. */
function setConfigFieldsOf(tx: multisig.generated.VaultTransaction, programId: string): string[] | null {
  const keys = tx.message.accountKeys.map((k) => k.toBase58());
  let out: string[] | null = null;
  for (const ix of tx.message.instructions) {
    if (keys[ix.programIdIndex] !== programId) continue;
    const data = new Uint8Array(ix.data);
    if (isConfigWrite(data)) out = [...(out ?? []), ...setConfigFields(data)];
  }
  return out;
}

export class StaleCarryError extends Error {
  override name = "StaleCarryError";
}

/** Program ids a relayed transaction may touch (the relay refuses anything else). */
export const SQUADS_PROGRAM = multisig.PROGRAM_ID.toBase58();
export const MUTAV_DEFAULT = MUTAV_PROGRAM_ADDRESS as Address;
