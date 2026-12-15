import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, getRead } from "../client/api";
import { encode } from "../serde";

const answer = (res: Response) => vi.stubGlobal("fetch", vi.fn(async () => res));
const failure = async () => {
  const e = await getRead("/api/x").catch((x: unknown) => x);
  expect(e).toBeInstanceOf(ApiError);
  return e as ApiError;
};

describe("read errors", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("a gateway's HTML 504 is a busy ApiError, not a SyntaxError", async () => {
    answer(new Response("<html>504 Gateway Timeout</html>", { status: 504 }));
    const e = await failure();
    expect([e.status, e.message, e.busy]).toEqual([504, "HTTP 504", true]);
  });

  it("a plain-text 429 is busy and keeps its Retry-After", async () => {
    answer(new Response("Too Many Requests", { status: 429, headers: { "retry-after": "7" } }));
    const e = await failure();
    expect([e.busy, e.retryAfter]).toEqual([true, 7]);
  });

  it("the app's own JSON 503 notConfigured stays a real error", async () => {
    answer(new Response(encode({ error: "not configured", notConfigured: true }), { status: 503 }));
    const e = await failure();
    expect([e.message, e.notConfigured, e.busy]).toEqual(["not configured", true, false]);
  });

  it("a JSON 502 with program logs stays a real error", async () => {
    answer(new Response(encode({ error: "x", logs: ["l"] }), { status: 502 }));
    const e = await failure();
    expect([e.busy, e.logs]).toEqual([false, ["l"]]);
  });

  it("a 200 decodes as before", async () => {
    answer(new Response(encode({ n: 5n }), { status: 200 }));
    expect((await getRead<{ n: bigint }>("/api/x")).data).toEqual({ n: 5n });
  });
});
