// SHA-256 over concatenated parts (WebCrypto: Node >= 20 and browsers).
// Internal: not re-exported from index.ts.
export async function sha256(...parts: ArrayLike<number>[]): Promise<Uint8Array> {
  const buf = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    buf.set(p, o);
    o += p.length;
  }
  return new Uint8Array(await crypto.subtle.digest('SHA-256', buf));
}
