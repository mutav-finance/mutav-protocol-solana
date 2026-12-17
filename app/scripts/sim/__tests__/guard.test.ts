import { mkdirSync, mkdtempSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { DEVNET_GENESIS, MAINNET_GENESIS, TESTNET_GENESIS } from "../../../lib/cluster";
import { assertOutsideCheckouts, DECLARED_PROGRAM_ID, guardSigning, REPO_ROOT, ROUND_1_PROGRAM_ID } from "../guard";

const THROWAWAY = "2JgjeWXmFMtYhbqFrBy4xR4yLTeRKt9Qs5MvVr9ZJmKz";
const LOCAL_GENESIS = "LocalGenesis1111111111111111111111111111111";
const tmp = () => realpathSync(mkdtempSync(join(tmpdir(), "sim-guard-")));
/** A stubbed RPC: no test here touches a network. */
const serves = (hash: string) => ({ genesisHash: async () => hash });

const local = { cluster: "localnet", url: "http://127.0.0.1:8899", programId: DECLARED_PROGRAM_ID, confirmCluster: undefined };
const devnet = { cluster: "devnet", url: "https://api.devnet.solana.com", programId: THROWAWAY, confirmCluster: "devnet" };

describe("guardSigning", () => {
  it("passes a local validator, the declared program ID included", async () => {
    await expect(guardSigning({ ...local, keysDir: tmp() }, serves(LOCAL_GENESIS))).resolves.toMatchObject({ cluster: "localnet" });
  });

  it("passes devnet with the typed confirmation, devnet's genesis hash and a throwaway program ID", async () => {
    await expect(guardSigning({ ...devnet, keysDir: tmp() }, serves(DEVNET_GENESIS))).resolves.toMatchObject({ cluster: "devnet", programId: THROWAWAY });
  });

  it.each([undefined, "", "yes", "mainnet"])("refuses devnet when --confirm-cluster is %j", async (confirmCluster) => {
    await expect(guardSigning({ ...devnet, confirmCluster, keysDir: tmp() }, serves(DEVNET_GENESIS))).rejects.toThrow("--confirm-cluster devnet");
  });

  it.each([DECLARED_PROGRAM_ID, ROUND_1_PROGRAM_ID])("refuses program %s on devnet", async (programId) => {
    await expect(guardSigning({ ...devnet, programId, keysDir: tmp() }, serves(DEVNET_GENESIS))).rejects.toThrow("only a throwaway program ID");
  });

  it("refuses mainnet's genesis hash behind a devnet or a loopback URL", async () => {
    await expect(guardSigning({ ...devnet, keysDir: tmp() }, serves(MAINNET_GENESIS))).rejects.toThrow("mainnet");
    await expect(guardSigning({ ...local, keysDir: tmp() }, serves(MAINNET_GENESIS))).rejects.toThrow("mainnet");
  });

  it("refuses a mainnet URL and a mainnet run", async () => {
    await expect(guardSigning({ ...devnet, url: "https://api.mainnet-beta.solana.com", keysDir: tmp() }, serves(DEVNET_GENESIS))).rejects.toThrow("mainnet");
    await expect(guardSigning({ ...devnet, cluster: "mainnet-beta", keysDir: tmp() }, serves(MAINNET_GENESIS))).rejects.toThrow("localnet or devnet only");
  });

  it.each([LOCAL_GENESIS, TESTNET_GENESIS])("refuses genesis hash %s on devnet", async (hash) => {
    await expect(guardSigning({ ...devnet, keysDir: tmp() }, serves(hash))).rejects.toThrow("not devnet's");
  });

  it.each([DEVNET_GENESIS, TESTNET_GENESIS])("refuses a loopback URL that serves a public cluster (%s)", async (hash) => {
    await expect(guardSigning({ ...local, keysDir: tmp() }, serves(hash))).rejects.toThrow("public cluster");
  });

  it("refuses a run whose cluster is not the one its RPC serves", async () => {
    await expect(guardSigning({ ...local, url: devnet.url, confirmCluster: "devnet", keysDir: tmp() }, serves(DEVNET_GENESIS))).rejects.toThrow("the run is for localnet");
    await expect(guardSigning({ ...devnet, url: local.url, keysDir: tmp() }, serves(LOCAL_GENESIS))).rejects.toThrow("the run is for devnet");
  });

  it("refuses a keys dir inside the repository before it asks the RPC anything", async () => {
    let asked = 0;
    const source = { genesisHash: async () => (asked++, DEVNET_GENESIS) };
    await expect(guardSigning({ ...devnet, keysDir: join(REPO_ROOT, "keys") }, source)).rejects.toThrow("inside the repository");
    expect(asked).toBe(0);
  });
});

describe("assertOutsideCheckouts", () => {
  it("takes a path that does not exist yet", () => {
    const dir = tmp();
    expect(assertOutsideCheckouts(join(dir, "a", "b"), "keys dir")).toBe(join(dir, "a", "b"));
  });

  it("refuses another checkout, its worktrees (a .git file) and a symlink into one", () => {
    const [clone, worktree, outside] = [tmp(), tmp(), tmp()];
    mkdirSync(join(clone, ".git"));
    writeFileSync(join(worktree, ".git"), "gitdir: elsewhere\n");
    symlinkSync(clone, join(outside, "link"));
    for (const p of [join(clone, "keys"), join(worktree, "deep", "keys"), join(outside, "link", "keys")]) expect(() => assertOutsideCheckouts(p, "keys dir")).toThrow("git checkout");
  });
});
