import { describe, expect, it } from "vitest";
import { ApiError } from "../client/api";
import { awaitConfirmation, type SigStatus } from "../client/transport";

/** A fake clock: `sleep` advances it, so the 90 s timeout runs instantly. */
function harness(answers: (SigStatus | Error)[]) {
  let t = 0;
  const waits: number[] = [];
  const read = async () => {
    const a = answers.length > 1 ? answers.shift()! : answers[0];
    if (a instanceof Error) throw a;
    return a;
  };
  const run = () => awaitConfirmation(read, "devnet", () => {}, async (ms) => { waits.push(ms); t += ms; }, () => t);
  return { run, waits };
}

const busy = () => new ApiError("RPC busy", 503, null, false, true, null);

describe("the confirm loop retries transient status errors (#154)", () => {
  it("a 503 then confirmed is confirmed, not failed", async () => {
    const h = harness([busy(), new TypeError("fetch failed"), { status: "pending" }, { status: "confirmed" }]);
    await expect(h.run()).resolves.toBeUndefined();
    expect(h.waits).toEqual([1000, 2000, 1000]);
  });

  it("honours retry-after, capped at 5 s, and backs off at most 5 s", async () => {
    const h = harness([new ApiError("busy", 429, null, false, true, 30), busy(), busy(), busy(), busy(), { status: "finalized" }]);
    await h.run();
    expect(h.waits).toEqual([5000, 1000, 2000, 4000, 5000]);
  });

  it("reports Failed on an on-chain error", async () => {
    await expect(harness([{ status: "failed", err: { InstructionError: [0, { Custom: 6001n }] } }]).run()).rejects.toThrow(/transaction failed: .*6001/);
  });

  it("reports a timeout when the status never reads, not a failed transaction", async () => {
    await expect(harness([busy()]).run()).rejects.toThrow("not confirmed on devnet after 90 s");
  });

  it("does not retry a 4xx refusal", async () => {
    await expect(harness([new ApiError("bad signature", 400)]).run()).rejects.toThrow("bad signature");
  });
});
