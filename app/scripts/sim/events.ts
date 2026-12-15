/**
 * Event replay (plan §7.0): every event a reserve emitted, from its first, in
 * order. `event_seq` must have no gap and the folded hash must equal
 * `VaultState.event_hash`. The client decodes and folds one event; this walks
 * the transactions. The position is kept in the run's state, so a phase
 * replays only what is new.
 */
import { signature, type Address } from "@solana/kit";
import { decodeMutavEvents, foldEvent, MUTAV_PROGRAM_ADDRESS, type DecodedMutavEvent, type JsonTransactionResult } from "@mutav-finance/mutav-protocol-solana";
import type { Sim } from "./engine";
import type { Reserve } from "./reserve";

const hex = (b: ArrayLike<number>) => Buffer.from(Uint8Array.from(b)).toString("hex");
export const START = { seq: "0", hash: "00".repeat(32) };

/** Folds `events` (of one reserve, in order) onto `from`. Returns the new position, or what is wrong. */
export async function foldAll(from: { seq: string; hash: string }, events: readonly Pick<DecodedMutavEvent, "event" | "data" | "name" | "signature">[]): Promise<{ seq: string; hash: string } | string> {
  let seq = BigInt(from.seq);
  let hash = Uint8Array.from(Buffer.from(from.hash, "hex"));
  for (const e of events) {
    const got = e.event.eventSeq as bigint;
    if (got !== seq + 1n) return `event_seq jumps from ${seq} to ${got} at ${e.name} (${e.signature})`;
    seq = got;
    hash = Uint8Array.from(await foldEvent(hash, seq, e.data));
  }
  return { seq: String(seq), hash: hex(hash) };
}

/** Transactions that touched `account` after `until`, oldest first. */
async function signaturesSince(sim: Sim, account: Address, until?: string): Promise<string[]> {
  const out: string[] = [];
  for (let before: string | undefined; ; ) {
    const page = await sim.rpc
      .getSignaturesForAddress(account, { commitment: "confirmed", limit: 1_000, ...(before && { before: signature(before) }), ...(until && { until: signature(until) }) })
      .send();
    out.push(...page.filter((x) => x.err === null).map((x) => x.signature));
    if (page.length < 1_000) return out.reverse();
    before = page.at(-1)!.signature;
  }
}

/** Replays the reserve's new events. `true`, or what is wrong. */
export async function replay(sim: Sim, r: Reserve): Promise<true | string> {
  const name = `reserve-${r.index}`;
  let problem = "";
  // An RPC node's signature index can lag its accounts by a few seconds.
  for (let attempt = 0; attempt < 8; attempt++) {
    const { state } = await r.view();
    const from = sim.run.state.events[name] ?? START;
    const last = sim.run.state.events[name]?.sig;
    const signatures = await signaturesSince(sim, r.addresses.state, last);
    const events: DecodedMutavEvent[] = [];
    for (const s of signatures) {
      const tx = await sim.rpc.getTransaction(signature(s), { commitment: "confirmed", encoding: "json", maxSupportedTransactionVersion: 0 }).send();
      if (!tx) break;
      const all = await decodeMutavEvents(tx as unknown as JsonTransactionResult, { programAddress: MUTAV_PROGRAM_ADDRESS });
      events.push(...all.filter((e) => e.event.reserve === r.addresses.config && e.event.eventSeq !== undefined));
    }
    const at = await foldAll(from, events);
    if (typeof at === "string") return at;
    if (at.seq === String(state.eventSeq)) {
      if (at.hash !== hex(state.eventHash)) return `the hash replayed up to event_seq ${at.seq} is not the reserve's`;
      const sig = signatures.at(-1) ?? last;
      sim.run.state.events[name] = { ...at, ...(sig && { sig }) };
      sim.run.save();
      return true;
    }
    problem = `replayed up to event_seq ${at.seq}, the reserve is at ${state.eventSeq}`;
    await sim.clock.sleep(2_000);
  }
  return problem;
}
