import { address } from "@solana/kit";
import { guardedEnv, readDepositQueue, readReserve, rpcFor } from "@/lib/server/chain";
import { ComposeError, composeInstructions, describeInstructions, isAdminKind, unsignedTransaction, withComputeUnitLimit } from "@/lib/server/compose";
import { errorResponse } from "@/lib/server/respond";
import { boundedBody } from "@/lib/server/relay";
import { decode, jsonResponse } from "@/lib/serde";
import type { TxRequest } from "@/lib/tx-kinds";
import { MockChainError, mockEnabled } from "@/lib/server/mock";

export type BuildBody = {
  request: TxRequest;
  /** The connected wallet: fee payer, and the signer the program checks. */
  signer: string;
};

/**
 * Compose an UNSIGNED transaction for the connected wallet to sign. Nothing
 * here signs: the response is wire bytes with empty signature slots.
 */
export async function POST(req: Request) {
  try {
    if (mockEnabled()) throw new MockChainError();
    const body = decode<BuildBody>(await boundedBody(req));
    const env = await guardedEnv();
    const signer = address(body.signer);
    // /admin holds no admin authority (#152): off localnet admin-multisig actions (SIGNER_GROUP "admin") are exported for the Squads app (POST /api/squads), never signed here.
    // Localnet only: the plain local admin key signs them directly (the Squads app cannot reach a local validator).
    // Role-key and permissionless kinds are composed for the wallet on every cluster (Julia 2026-12-10); the program checks the signer.
    if (isAdminKind(body.request) && env.cluster !== "localnet") throw new ComposeError("admin actions are not signed in this app: export them for the Squads app from /admin");
    const reserve = await readReserve(env);
    // Only a deposit fill needs chain data beyond the reserve: the pending queue from the head.
    const ledger = body.request.kind === "fulfil_deposits" ? { deposits: await readDepositQueue(env, reserve, body.request.count) } : undefined;
    // A redemption's holder check (ADR 0023) reads the signer's share balance inside compose.
    const ctx = { reserve, ledger, allowlist: env.allowlist, env };
    const ixs = await composeInstructions(body.request, signer, ctx);
    const { value } = await rpcFor(env).getLatestBlockhash({ commitment: "confirmed" }).send();
    // The wallet signs the limit with the instructions; `instructions` lists the MUTAV ones.
    const tx = unsignedTransaction(signer, withComputeUnitLimit(body.request, ixs), value);
    return jsonResponse({ tx, instructions: describeInstructions(ixs, reserve) });
  } catch (e) {
    return errorResponse(e);
  }
}
