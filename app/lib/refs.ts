/**
 * 32-byte references the program stores as commitments (guarantee ids, notice
 * / invoice refs, PIX end-to-end ids). The pilot app derives most of them as
 * SHA-256 of a human label, so the demo can show "lease-001" while the chain
 * holds only the hash. Works in the browser and on the server.
 *
 * Data minimization (ADR 0019 decision 8): an agency id is an OPAQUE RANDOM
 * id the operator assigns and keeps (never a hash of the agency's name, which
 * anyone could recompute), and `refs_root` is a v1 Merkle root with an
 * operator-held salt.
 */
import { DOC_LEASE, docHash, refLeaf, refsRoot } from "@mutav-finance/mutav-protocol-solana";
import { bytesToHex, fromHex } from "./serde";

export async function sha256(text: string): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
}

export const refHex = async (label: string) => bytesToHex(await sha256(label));

/** Namespaced so a lease label and an agency label never collide. */
export const REF = {
  guaranteeId: (lease: string) => refHex(`mutav:guarantee:${lease}`),
  notice: (notice: string) => refHex(`mutav:notice:${notice}`),
  /** The debt calculation behind a claim, bound to the liquidated amount (base units). */
  debtCalc: (calc: string, amount: bigint) => refHex(`mutav:debt-calc:${calc}:${amount}`),
  invoice: (invoice: string) => refHex(`mutav:invoice:${invoice}`),
  /** An issuer income statement (ADR 0017). */
  income: (statement: string) => refHex(`mutav:income:${statement}`),
  /** Unsolicited money booked into the reserve: the original transfer's base58 signature (audit #5 R5P-7). */
  unsolicited: (signature: string) => refHex(`mutav:unsolicited:${signature}`),
  /** A MUTAV backstop: the hex sha256 of the founders' signed decision record file (audit #5 R5P-7). */
  backstop: (recordSha256Hex: string) => refHex(`mutav:backstop:${recordSha256Hex.toLowerCase()}`),
  pixE2e: (e2eId: string) => refHex(`pix:e2e:${e2eId}`),
};

/**
 * A demo guarantee's `refs_root` (hex): the ref schema v1 root (spec §3.5.3,
 * ADR 0036 decision 15b) of one lease document, revision 0, salted with
 * `saltHex` (32 bytes, held by the operator). The demo has no lease file, so
 * the lease label's bytes stand in for the document.
 */
export async function demoRefsRoot(lease: string, saltHex: string): Promise<string> {
  const leaf = await refLeaf(DOC_LEASE, 0, fromHex(saltHex), await docHash(new TextEncoder().encode(lease)));
  return bytesToHex(await refsRoot([{ docType: DOC_LEASE, revision: 0, leaf }]));
}

/** 32 random bytes as hex: an opaque agency id, or a salt. */
export const randomRef = () => bytesToHex(crypto.getRandomValues(new Uint8Array(32)));

/**
 * The label after `label`: its trailing number plus one, zero-padded to the
 * same width (`MTV-PF-0009` → `MTV-PF-0010`). Without a trailing number, the
 * demo default `lease-demo-NNN` for entry `n`.
 */
export function nextRef(label: string, n: number): string {
  const m = /^(.*?)(\d+)$/.exec(label.trim());
  if (!m) return `lease-demo-${String(n).padStart(3, "0")}`;
  const next = String(Number(m[2]) + 1);
  return `${m[1]}${next.padStart(m[2]!.length, "0")}`;
}
