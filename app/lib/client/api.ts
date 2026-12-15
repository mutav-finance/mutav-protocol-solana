"use client";
import { decode, encode } from "../serde";

export class ApiError extends Error {
  override name = "ApiError";
  constructor(
    message: string,
    readonly status: number,
    readonly logs: string[] | null = null,
    readonly notConfigured = false,
    /** The RPC is rate limiting (503 busy): retry after `retryAfter` seconds. */
    readonly busy = false,
    readonly retryAfter: number | null = null,
  ) {
    super(message);
  }
}

async function parse<T>(res: Response): Promise<T> {
  const text = await res.text();
  if (!res.ok) {
    type Err = { error?: string; logs?: string[]; notConfigured?: boolean; busy?: boolean };
    // A gateway or CDN error page (HTML 504, plain-text 429) is not our JSON.
    let body: Err | null = {};
    try {
      if (text) body = decode<Err>(text);
    } catch {
      body = null;
    }
    // Busy: the route says so, a 429, or a non-JSON 5xx from in front of the app. The app's own JSON 5xx (503 notConfigured, 502 with logs) stay errors.
    const busy = !!body?.busy || res.status === 429 || (body === null && res.status >= 500);
    const after = Number(res.headers.get("retry-after"));
    throw new ApiError(body?.error ?? `HTTP ${res.status}`, res.status, body?.logs ?? null, !!body?.notConfigured, busy, Number.isFinite(after) && after > 0 ? after : null);
  }
  return text ? decode<T>(text) : ({} as T);
}

export const getJson = async <T>(url: string): Promise<T> => parse<T>(await fetch(url, { cache: "no-store" }));

/** Longest wait for a read route. Past it the read fails: a read that never settled held the poll (one read at a time) with nothing on screen saying so. */
export const READ_TIMEOUT_MS = 20_000;

/** A read route's answer, and whether it is the last good value served while the RPC is busy. */
export async function getRead<T>(url: string, timeoutMs = READ_TIMEOUT_MS): Promise<{ data: T; stale: boolean; readAt: number | null }> {
  try {
    const res = await fetch(url, { cache: "no-store", signal: AbortSignal.timeout(timeoutMs) });
    const data = await parse<T>(res);
    const at = Number(res.headers.get("x-chain-read-at"));
    return { data, stale: res.headers.get("x-chain-stale") === "true", readAt: Number.isFinite(at) && at > 0 ? at : null };
  } catch (e) {
    // The timeout aborts the request or its body: a failed read, in words a reader understands.
    if (e instanceof DOMException && e.name === "TimeoutError") throw new ApiError(`No answer from the server in ${timeoutMs / 1000} s`, 0);
    throw e;
  }
}

export const postJson = async <T>(url: string, body: unknown): Promise<T> =>
  parse<T>(await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: encode(body) }));
