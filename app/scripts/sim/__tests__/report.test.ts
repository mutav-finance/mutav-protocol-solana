import { describe, expect, it } from "vitest";
import { latest, renderReport } from "../report";
import type { LogLine, Run } from "../run";

const line = (o: Partial<LogLine>): LogLine => ({
  run: "r", ts: "2026-12-15T20:00:00.000Z", phase: "P1", step: "25.pause", row: 25, cluster: "localnet", commit: "abcdef0123", exeHash: "ee", reserve: 0,
  signerRole: "pauser", ix: "Pause", expect: "ok", got: "ok", sig: "s", cu: 1_000, pass: true, ...o,
});
const render = (log: LogLine[], phases: Run["state"]["phases"]) =>
  renderReport(
    {
      config: { name: "r", cluster: "localnet", url: "http://127.0.0.1:8899/?key=secret", programId: "p", scale: 100, createdAt: "" },
      state: { steps: {}, values: {}, phases, timers: {}, events: {}, probed: [], landed: [] },
      readLog: () => log,
    } as unknown as Run,
    [["P1", "one"]],
  );

describe("the report", () => {
  it("counts each check with its last result", () => {
    const { lines, fixed } = latest([line({ got: "Paused", pass: false }), line({})]);
    expect([lines.length, lines[0]!.pass, fixed]).toEqual([1, true, 1]);
  });

  it("says PASS only when nothing failed, every phase is done and every instruction ran", () => {
    expect(render([line({ got: "Paused", pass: false })], { P1: "done" })).toContain("<title>Simulation r: FINDINGS</title>");
    expect(render([line({})], { P1: "done" })).toContain("<title>Simulation r: NOT FINISHED</title>");
    expect(render([], {})).toContain("NOT FINISHED");
  });

  it("escapes what comes from the log, loads nothing from elsewhere and never shows the RPC URL", () => {
    const html = render([line({ got: "<b>x</b>", pass: false })], {});
    expect(html).not.toContain("<b>");
    expect(html).not.toMatch(/\b(src|href)=|@import|url\(|secret/);
  });
});
