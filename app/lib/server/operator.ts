/**
 * Recent operator activity, read from transaction history: the operator
 * key's last signatures, each decoded to the MUTAV instructions it called,
 * and the last operator handover (`accept_operator`) found among the reserve
 * config's recent transactions (ADR 0040).
 * Read-only. Confirmed transactions never change, so each is decoded once.
 */
import { getBase58Encoder, type Address } from "@solana/kit";
import { identifyMutavInstruction, MutavInstruction } from "@mutav-finance/mutav-protocol-solana";
import type { OperatorActivity } from "../operator";
import type { ReserveView } from "../view";
import { READ, rpcFor } from "./chain";
import type { ServerEnv } from "./env";

/** How far back each history read goes. */
export const ACTIVITY_LIMIT = 20;
export const ROLES_SCAN_LIMIT = 50;

/** The program's name of an instruction (`adjust_cover`), or null for what is none, such as Anchor's self-CPI events. */
function instructionName(data: Uint8Array): string | null {
  try {
    return MutavInstruction[identifyMutavInstruction(data)].replace(/(?!^)[A-Z]/g, "_$&").toLowerCase();
  } catch {
    return null;
  }
}

type JsonTx = {
  blockTime: bigint | null;
  transaction: { message: { header: { numRequiredSignatures: number }; accountKeys: string[]; instructions: { programIdIndex: number; data: string }[] } };
  meta: { err: unknown; loadedAddresses?: { writable: string[]; readonly: string[] }; innerInstructions?: { instructions: { programIdIndex: number; data: string }[] }[] } | null;
};

const b58 = getBase58Encoder();
const decoded = new Map<string, { names: string[]; blockTime: bigint | null; ok: boolean; signers: string[] }>();

/** MUTAV instructions (top-level and inner, so Squads-executed ones count) of one transaction. */
async function namesOf(env: ServerEnv, signature: string) {
  const hit = decoded.get(signature);
  if (hit) return hit;
  const tx = (await rpcFor(env)
    .getTransaction(signature as never, { ...READ, encoding: "json", maxSupportedTransactionVersion: 0 } as never)
    .send()) as unknown as JsonTx | null;
  if (!tx) return { names: [], blockTime: null, ok: false, signers: [] };
  const keys = [...tx.transaction.message.accountKeys, ...(tx.meta?.loadedAddresses?.writable ?? []), ...(tx.meta?.loadedAddresses?.readonly ?? [])];
  const ixs = [...tx.transaction.message.instructions, ...(tx.meta?.innerInstructions ?? []).flatMap((g) => g.instructions)];
  const names = ixs.filter((ix) => keys[ix.programIdIndex] === env.programId).map((ix) => instructionName(b58.encode(ix.data) as Uint8Array));
  const out = { names: names.filter((n) => n !== null), blockTime: tx.blockTime === null ? null : BigInt(tx.blockTime), ok: !tx.meta?.err, signers: tx.transaction.message.accountKeys.slice(0, tx.transaction.message.header.numRequiredSignatures) };
  decoded.set(signature, out);
  return out;
}

export type OperatorHistory = {
  activity: OperatorActivity[];
  /** Last `accept_operator` among the reserve config's last ROLES_SCAN_LIMIT transactions, or null if none there. */
  rolesChanged: { signature: string; blockTime: bigint | null } | null;
  rolesScanned: number;
};

export async function readOperatorHistory(env: ServerEnv, r: ReserveView): Promise<OperatorHistory> {
  const rpc = rpcFor(env);
  const [mine, cfg] = await Promise.all([
    rpc.getSignaturesForAddress(r.config.operator as Address, { ...READ, limit: ACTIVITY_LIMIT }).send(),
    rpc.getSignaturesForAddress(r.addresses.config as Address, { ...READ, limit: ROLES_SCAN_LIMIT }).send(),
  ]);
  const activity = await Promise.all(
    mine.map(async (s) => {
      const d = await namesOf(env, s.signature);
      // Anyone can name the operator key in a transaction; only ones it signed are its activity (#154).
      return d.signers.includes(r.config.operator) ? { signature: s.signature, blockTime: s.blockTime === null ? d.blockTime : BigInt(s.blockTime), ok: s.err === null, instructions: d.names } : null;
    }),
  );
  let rolesChanged: OperatorHistory["rolesChanged"] = null;
  for (const s of cfg.filter((x) => x.err === null)) {
    const d = await namesOf(env, s.signature);
    if (d.names.includes("accept_operator")) {
      rolesChanged = { signature: s.signature, blockTime: s.blockTime === null ? null : BigInt(s.blockTime) };
      break;
    }
  }
  return { activity: activity.filter((a) => a !== null && a.instructions.length > 0) as OperatorActivity[], rolesChanged, rolesScanned: cfg.length };
}
