import { address } from "@solana/kit";
import { guardedEnv, readDepositQueue, readReserve, readReserveShared } from "@/lib/server/chain";
import { ComposeError, composeInstructions, describeInstructions, isAdminKind, refuseOverlappingSetConfig } from "@/lib/server/compose";
import { errorResponse, readResponse } from "@/lib/server/respond";
import { cachedRead, isFresh } from "@/lib/server/read-cache";
import { boundedBody } from "@/lib/server/relay";
import { composeVaultExport, proposalIntent, readMultisig, vaultAddress } from "@/lib/server/squads";
import { decode, jsonResponse } from "@/lib/serde";
import { MockChainError, mockEnabled, mockSquads } from "@/lib/server/mock";
import type { TxRequest } from "@/lib/tx-kinds";

/** The admin multisig and its recent proposals, or why there is none. */
export async function GET(req: Request) {
  try {
    if (mockEnabled()) return jsonResponse(await mockSquads());
    const env = await guardedEnv();
    return readResponse(
      await cachedRead("squads", async () => {
        const reserve = await readReserveShared(env, { fresh: isFresh(req) });
        if (!env.squadsMultisig) return { configured: false, admin: reserve.protocol.admin, cluster: env.cluster };
        const vault = vaultAddress(env.squadsMultisig);
        const ms = await readMultisig(env, reserve.now, reserve);
        return { configured: true, adminIsVault: reserve.protocol.admin === vault, multisig: ms, now: reserve.now };
      }, { fresh: isFresh(req) }),
    );
  } catch (e) {
    return errorResponse(e);
  }
}

/**
 * Export an admin action for the Squads app: the vault transaction message
 * members paste into the Squads TX Builder ("Import base58 encoded tx": the
 * legacy message bytes alone, base58, the vault as fee payer and only signer,
 * no lookup tables) and
 * a draft intent for `bun run verify-proposal`. Nothing is signed and no
 * wallet is asked to sign: /admin is read-only (#152; founder decision
 * 2026-12-06). Members create, approve and execute in the Squads app.
 */
export async function POST(req: Request) {
  try {
    if (mockEnabled()) throw new MockChainError();
    const body = decode<{ request: TxRequest }>(await boundedBody(req));
    if (!isAdminKind(body.request)) throw new ComposeError("only admin actions are exported as Squads proposals");
    const env = await guardedEnv();
    if (!env.squadsMultisig) throw new ComposeError("SQUADS_MULTISIG is not set: no Squads proposal can be exported");
    const reserve = await readReserve(env);
    const vault = address(vaultAddress(env.squadsMultisig));
    if (reserve.protocol.admin !== vault) throw new ComposeError(`ProtocolConfig.admin ${reserve.protocol.admin} is not the Squads vault ${vault}`);
    // A config write names every field it writes: a second live one could undo the first.
    if (body.request.kind === "set_reserve_config" || body.request.kind === "set_protocol_config") refuseOverlappingSetConfig((await readMultisig(env, reserve.now)).proposals);
    const ledger = body.request.kind === "fulfil_deposits" ? { deposits: await readDepositQueue(env, reserve, body.request.count) } : undefined;
    const inner = await composeInstructions(body.request, vault, { reserve, ledger, allowlist: env.allowlist, env });
    const { tx, index } = await composeVaultExport(env, inner);
    const intent = proposalIntent(env, index, `mutav ${body.request.kind}`, inner);
    return jsonResponse({ vaultTransaction: tx, index, intent, instructions: describeInstructions(inner, reserve) });
  } catch (e) {
    return errorResponse(e);
  }
}
