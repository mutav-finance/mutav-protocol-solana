import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { amounts, AVAILABLE_BRS, BRS, fmt, needs, scaleProblems } from "../amounts";
import { REPO_ROOT } from "../guard";
import { KEY_NAMES, Run } from "../run";

const PROGRAM = "2JgjeWXmFMtYhbqFrBy4xR4yLTeRKt9Qs5MvVr9ZJmKz";
const WALLET = "7Np41oeYqPefeNQEHSv1UDhYrehxin3NStELsSKCT4K2";
const root = () => realpathSync(mkdtempSync(join(tmpdir(), "sim-runs-")));
/** Stands in for `solana-keygen`: writes a marker, never a key. */
const keygen = (path: string) => (writeFileSync(path, "not a key"), PROGRAM);
const create = (dir: string, o: Partial<Parameters<typeof Run.create>[0]> = {}) => Run.create({ name: "r1", cluster: "devnet", programId: PROGRAM, returnBrs: WALLET, returnSol: WALLET, ...o }, keygen, dir);

describe("creating a run", () => {
  it("makes its own folder with one key per name, the config and an empty state, readable by the owner only", () => {
    const dir = root();
    const run = create(dir, { returnBrs: WALLET, returnSol: WALLET });
    expect(readdirSync(run.keysDir).sort()).toEqual(KEY_NAMES.map((k) => `${k}.json`).sort());
    expect(run.config).toMatchObject({ name: "r1", cluster: "devnet", scale: 100, programId: PROGRAM, returnBrs: WALLET });
    expect(run.state.steps).toEqual({});
    expect(statSync(run.dir).mode & 0o077).toBe(0);
    expect(statSync(run.keysDir).mode & 0o077).toBe(0);
    expect(statSync(join(run.dir, "config.json")).mode & 0o077).toBe(0);
  });

  it("never overwrites an existing run", () => {
    const dir = root();
    const before = readFileSync(join(create(dir).dir, "config.json"), "utf8");
    expect(() => create(dir, { scale: 50 })).toThrow("already exists");
    expect(readFileSync(join(dir, "r1", "config.json"), "utf8")).toBe(before);
  });

  it("gives two runs separate folders", () => {
    const dir = root();
    const [a, b] = [create(dir), create(dir, { name: "r2" })];
    a.state.values["P1/x"] = "1";
    a.save();
    expect(Run.load("r2", dir).state.values).toEqual({});
    expect(a.keysDir).not.toBe(b.keysDir);
  });

  it("refuses a bad name, cluster, scale or return address before it writes anything", () => {
    const dir = root();
    for (const name of ["../x", "A", "a/b", ""]) expect(() => create(dir, { name })).toThrow("a run name");
    expect(() => create(dir, { cluster: "mainnet-beta" })).toThrow("localnet or devnet");
    expect(() => create(dir, { url: "https://api.mainnet-beta.solana.com" })).toThrow("mainnet");
    expect(() => create(dir, { scale: 1_000 })).toThrow("scale 1000 does not work");
    expect(() => create(dir, { returnBrs: "nobody" })).toThrow("--return-brs");
    expect(() => create(dir, { returnSol: undefined })).toThrow("required on devnet");
    expect(readdirSync(dir)).toEqual([]);
  });

  it("refuses a runs folder inside the repository", () => {
    expect(() => create(join(REPO_ROOT, "runs"))).toThrow("git checkout");
    expect(existsSync(join(REPO_ROOT, "runs"))).toBe(false);
  });
});

describe("loading a run", () => {
  const edit = (dir: string, change: Record<string, unknown>) => {
    const file = join(dir, "r1", "config.json");
    writeFileSync(file, JSON.stringify({ ...JSON.parse(readFileSync(file, "utf8")), ...change }));
  };

  it("takes every setting from the config and every step from the state", () => {
    const dir = root();
    const run = create(dir, { scale: 200 });
    run.state.steps["P3/48.first"] = { done: true, pass: true };
    run.save();
    const again = Run.load("r1", dir);
    expect(again.config).toEqual(run.config);
    expect(again.state.steps["P3/48.first"]).toEqual({ done: true, pass: true });
  });

  it("names the command when there is no such run", () => {
    expect(() => Run.load("r9", root())).toThrow("sim new r9");
  });

  it("refuses a confirmation stored in the config: it is typed on every devnet command", () => {
    const dir = root();
    create(dir);
    edit(dir, { confirmCluster: "devnet" });
    expect(() => Run.load("r1", dir)).toThrow("never stored");
  });

  it("refuses a config edited to another cluster, program or scale that cannot work", () => {
    for (const [change, why] of [[{ cluster: "mainnet-beta" }, "localnet or devnet"], [{ cluster: "localnet" }, "not local"], [{ programId: "x" }, "programId"], [{ scale: 0 }, "scale"]] as const) {
      const dir = root();
      create(dir);
      edit(dir, change);
      expect(() => Run.load("r1", dir)).toThrow(why);
    }
  });

  it("starts one phase again and leaves the others", () => {
    const dir = root();
    const run = create(dir);
    Object.assign(run.state.steps, { "P3/48.a": { done: true }, "P4/32.a": { done: true } });
    Object.assign(run.state.values, { "P3/reserve": "4", "P4/reserve": "5" });
    run.state.phases = { P3: "findings", P4: "done" };
    run.restartPhase("P3");
    const { state } = Run.load("r1", dir);
    expect(state).toMatchObject({ steps: { "P4/32.a": { done: true } }, values: { "P4/reserve": "5" }, phases: { P4: "done" } });
    expect(Object.keys(state.steps)).toEqual(["P4/32.a"]);
  });
});

describe("amounts", () => {
  it("divides the pilot caps by the scale", () => {
    expect(amounts(100).caps).toMatchObject({ maxTvl: 10_000n * BRS, maxClaimPerCall: 150n * BRS, maxClaimPerPeriod: 200n * BRS, minRequest: 10n * BRS });
    expect(amounts(1).caps.maxTvl).toBe(1_000_000n * BRS);
  });

  it("fits the default scale in the BRS at hand, and counts the locked shares of every reserve", () => {
    const n = needs(100);
    expect(scaleProblems(100)).toEqual([]);
    expect(n.peakBrs).toBeLessThan(AVAILABLE_BRS);
    expect(n.peakBrs).toBeGreaterThanOrEqual(n.phases.reduce((m, p) => (p.brs > m ? p.brs : m), 0n));
    expect(n.lockedBrs % (10n * BRS)).toBe(0n);
  });

  it("says why a scale does not work", () => {
    expect(scaleProblems(1_000).join()).toContain("locked BRS do not scale");
    expect(scaleProblems(3).join()).toContain("must divide");
    expect(scaleProblems(2_000).join()).toContain("min_request");
    expect(() => scaleProblems(1.5)).toThrow("whole number");
  });

  it("prints base units as BRS", () => {
    expect([fmt(10n * BRS), fmt(1_500_000n), fmt(1n)]).toEqual(["10", "1.5", "0.000001"]);
  });
});
