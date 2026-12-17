/**
 * The one place that decides whether the simulation may sign (founder
 * decision, 2026-12-15; CLAUDE.md "Must never"). `guardSigning` is the only
 * way to get a `SigningSession`, and the engine takes nothing else.
 *
 * - localnet: a loopback RPC that serves neither mainnet, devnet nor testnet
 *   (a tunnel to a public cluster is not a local validator);
 * - devnet: `--confirm-cluster devnet` typed on the command (never read from
 *   the run's config), devnet's genesis hash, and a throwaway program ID:
 *   never the declared one, never round 1's;
 * - keys in a directory outside every git checkout;
 * - anything else is refused: mainnet, an unknown genesis hash, another URL.
 */
import { existsSync, realpathSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { guardCluster, rpcGenesis, type GenesisSource } from "../../../scripts/devnet/lib/cluster";
import { DEVNET_GENESIS, TESTNET_GENESIS, type Cluster } from "../../lib/cluster";

/** The checkout this script runs from. */
export const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");

/** Program IDs no simulation may sign for on devnet: the declared one (kept for the verified release, #91) and round 1's. */
export const DECLARED_PROGRAM_ID = "8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9";
export const ROUND_1_PROGRAM_ID = "GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV";
const RESERVED_PROGRAM_IDS: readonly string[] = [DECLARED_PROGRAM_ID, ROUND_1_PROGRAM_ID];

/** Throws when `path`, symlinks resolved, is in this checkout or in any other git checkout. Returns the resolved path. */
export function assertOutsideCheckouts(path: string, what: string): string {
  // The path may not exist yet: resolve its nearest existing parent.
  let parent = resolve(path);
  const rest: string[] = [];
  while (!existsSync(parent)) {
    rest.unshift(parent.slice(dirname(parent).length).replace(/^\//, ""));
    parent = dirname(parent);
  }
  const real = join(realpathSync(parent), ...rest);
  for (let d = real; ; d = dirname(d)) {
    if (d === realpathSync(REPO_ROOT) || existsSync(join(d, ".git"))) throw new Error(`${what} (${real}) is inside the repository or another git checkout (${d}); keep keys outside it`);
    if (d === dirname(d)) return real;
  }
}

declare const guarded: unique symbol;
/** Proof that `guardSigning` passed. Only this module can make one. */
export type SigningSession = { readonly cluster: Cluster; readonly url: string; readonly programId: string; readonly keysDir: string; readonly [guarded]: true };

export async function guardSigning(
  o: { cluster: string; url: string; programId: string; keysDir: string; confirmCluster: string | undefined },
  source: GenesisSource = rpcGenesis,
): Promise<SigningSession> {
  if (o.cluster !== "localnet" && o.cluster !== "devnet") throw new Error(`the simulation signs on localnet or devnet only, not on ${o.cluster}`);
  const keysDir = assertOutsideCheckouts(o.keysDir, "keys dir");
  if (o.cluster === "devnet") {
    if (o.confirmCluster !== "devnet") throw new Error("pass --confirm-cluster devnet: every devnet command that signs needs it, and the run's config never supplies it");
    if (RESERVED_PROGRAM_IDS.includes(o.programId)) throw new Error(`refusing to sign for ${o.programId} on devnet: only a throwaway program ID is allowed`);
  }
  let genesis = "";
  const g = await guardCluster(o.url, o.confirmCluster, { genesisHash: async (href) => (genesis = await source.genesisHash(href)) });
  if ((g.cluster === "local" ? "localnet" : "devnet") !== o.cluster) throw new Error(`the run is for ${o.cluster}, but its RPC is ${g.cluster}`);
  if (g.cluster === "local" && (genesis === DEVNET_GENESIS || genesis === TESTNET_GENESIS)) throw new Error(`the loopback RPC serves a public cluster (genesis ${genesis}), not a local validator`);
  return { cluster: o.cluster, url: g.url, programId: o.programId, keysDir } as SigningSession;
}
