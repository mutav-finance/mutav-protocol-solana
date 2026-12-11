/**
 * How a signed transaction reaches the cluster (A1/A2 decision, 2026-10-10):
 * - devnet: the wallet signs AND sends (`solana:signAndSendTransaction`)
 *   through its own RPC; the app only confirms through its read endpoint;
 * - localnet: the wallet signs (`solana:signTransaction`), and the app's
 *   localnet-only relay (/api/tx/send) submits to the local validator, which
 *   no wallet knows.
 */
import type { Cluster } from "../cluster";
import { ApiError } from "./api";

export type Transport = "wallet-send" | "relay";

export const transportFor = (cluster: Cluster): Transport => (cluster === "devnet" ? "wallet-send" : "relay");

/** The wallet-standard feature a wallet needs for this cluster's transport. */
export const requiredFeature = (cluster: Cluster) =>
  transportFor(cluster) === "wallet-send" ? "solana:signAndSendTransaction" : "solana:signTransaction";

/**
 * A clearer message for a wallet send failure. The app composes devnet
 * transactions with a devnet blockhash: a wallet set to another cluster fails
 * them at preflight with "blockhash not found".
 */
export function walletSendError(message: string, cluster: Cluster): string {
  if (/blockhash not found|block ?hash.*(expired|not found)/i.test(message)) {
    return `${message} — the wallet is probably set to another cluster: switch it to ${cluster} and retry.`;
  }
  if (/user rejected|rejected the request|declined/i.test(message)) return "The wallet declined the request.";
  return message;
}

/** Seconds of "pending" before the confirm loop suggests the wallet sent elsewhere. */
export const NOT_SEEN_HINT_SECS = 30;

export const notSeenText = (cluster: Cluster, secs: number) =>
  `not seen on ${cluster} after ${secs} s: if the wallet is set to another cluster, the transaction went there (or nowhere). Switch the wallet to ${cluster} and retry.`;

export type SigStatus = { status: string; err?: unknown };

/** How long the confirm loop waits before it reports a timeout. */
export const CONFIRM_TIMEOUT_SECS = 90;

/**
 * Polls `read` (the status route) until the transaction confirms (returns),
 * fails on chain (throws), or CONFIRM_TIMEOUT_SECS pass (throws). A transient
 * read error (5xx, a busy 429, a network error) is retried with a short
 * bounded backoff (#154): one busy answer must not show a landed transaction
 * as failed. A 4xx refusal is not retried.
 */
export async function awaitConfirmation(
  read: () => Promise<SigStatus>,
  cluster: Cluster,
  onNotSeen: (text: string) => void,
  sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms)),
  now = Date.now,
): Promise<void> {
  const start = now();
  let hinted = false;
  for (let errors = 0; now() - start < CONFIRM_TIMEOUT_SECS * 1000; ) {
    let st: SigStatus;
    try {
      st = await read();
      errors = 0;
    } catch (e) {
      if (e instanceof ApiError && e.status < 500 && !e.busy) throw e;
      const after = e instanceof ApiError ? e.retryAfter : null;
      await sleep(Math.min(after ? after * 1000 : 1000 * 2 ** errors++, 5000));
      continue;
    }
    if (st.status === "failed") throw new Error(`transaction failed: ${JSON.stringify(st.err, (_, v) => (typeof v === "bigint" ? v.toString() : v))}`);
    if (st.status === "confirmed" || st.status === "finalized") return;
    // Still unseen: the wallet may have sent it to another cluster.
    if (!hinted && st.status === "pending" && now() - start >= NOT_SEEN_HINT_SECS * 1000) {
      hinted = true;
      onNotSeen(notSeenText(cluster, NOT_SEEN_HINT_SECS));
    }
    await sleep(1000);
  }
  throw new Error(`not confirmed on ${cluster} after ${CONFIRM_TIMEOUT_SECS} s`);
}
