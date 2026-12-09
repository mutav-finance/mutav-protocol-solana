import { signature as toSignature } from "@solana/kit";
import { guardedEnv, landedOnReserve, rpcFor } from "@/lib/server/chain";
import { errorResponse } from "@/lib/server/respond";
import { jsonResponse } from "@/lib/serde";
import { MockChainError, mockEnabled } from "@/lib/server/mock";
import { noteTransaction } from "@/lib/server/read-cache";

export async function GET(req: Request) {
  try {
    if (mockEnabled()) throw new MockChainError();
    const sig = new URL(req.url).searchParams.get("sig") ?? "";
    const env = await guardedEnv();
    const { value } = await rpcFor(env).getSignatureStatuses([toSignature(sig)], { searchTransactionHistory: true }).send();
    const s = value[0];
    if (!s) return jsonResponse({ status: "pending" });
    if (s.err) return jsonResponse({ status: "failed", err: s.err, slot: s.slot });
    // A recent successful transaction on this reserve opens the `?fresh` window (audit #4 A-3, audit #5 A-R3-2).
    if (await landedOnReserve(env, sig)) noteTransaction();
    return jsonResponse({ status: s.confirmationStatus ?? "processed", slot: s.slot });
  } catch (e) {
    return errorResponse(e);
  }
}
