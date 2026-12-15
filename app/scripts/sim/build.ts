/**
 * A devnet run's throwaway program: a disposable clone of this checkout's
 * commit inside the run's folder, with the run's program ID swapped in, the
 * short-delays binary and the client generated from it. The working tree is
 * only read. Nothing here signs or talks to a cluster.
 */
import { execFileSync } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { executableHash, isShortDelaysBuild } from "../../../scripts/devnet/lib/hash";
import { DECLARED_PROGRAM_ID, REPO_ROOT, ROUND_1_PROGRAM_ID } from "./guard";
import type { Run } from "./run";

export const SHORT_DELAYS_BUILD = ["anchor", "build", "--ignore-keys", "-p", "mutav", "--", "--features", "short-delays"];

/** Puts `programId` in the program's `declare_id!` and in Anchor.toml. The generated client follows from the build. */
export function swapProgramId(checkout: string, programId: string) {
  const lib = join(checkout, "programs", "mutav", "src", "lib.rs");
  const source = readFileSync(lib, "utf8");
  const declared = `declare_id!("${DECLARED_PROGRAM_ID}");`;
  if (source.split(declared).length !== 2) throw new Error(`${lib} does not declare ${DECLARED_PROGRAM_ID} exactly once: the swap would be a guess`);
  writeFileSync(lib, source.replace(declared, `declare_id!("${programId}");`));
  const anchor = join(checkout, "Anchor.toml");
  writeFileSync(anchor, readFileSync(anchor, "utf8").replaceAll(DECLARED_PROGRAM_ID, programId).replaceAll(ROUND_1_PROGRAM_ID, programId));
}

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
/** The commit this checkout is on. */
export const headCommit = (checkout = REPO_ROOT) => git(checkout, "rev-parse", "HEAD");

/** The binary's hash, or why it cannot be used. */
export function checkBinary(checkout: string): string {
  const so = join(checkout, "target", "deploy", "mutav.so");
  let bytes: Uint8Array;
  try {
    bytes = readFileSync(so);
  } catch {
    throw new Error(`${so} is missing; build it in ${checkout}:\n  ${SHORT_DELAYS_BUILD.join(" ")}`);
  }
  if (!isShortDelaysBuild(bytes)) throw new Error(`${so} is not a short-delays build; its 24 h and 48 h delays cannot pass here. In ${checkout}:\n  ${SHORT_DELAYS_BUILD.join(" ")}`);
  return executableHash(bytes);
}

/** Clones, swaps, builds and generates. Run again after a fix: same program ID, the new commit. */
export function buildThrowaway(run: Run) {
  const changed = git(REPO_ROOT, "status", "--porcelain", "--untracked-files=no");
  if (changed) throw new Error(`commit or set aside the changes in ${REPO_ROOT} first: the build takes the commit, not the working tree\n${changed}`);
  const commit = headCommit();
  const src = run.srcDir;
  const app = join(src, "app");
  const step = (what: string, cwd: string, cmd: string[]) => {
    console.log(`\n== ${what}\n   ${cmd.join(" ")}  (in ${cwd})`);
    execFileSync(cmd[0]!, cmd.slice(1), { cwd, stdio: "inherit" });
  };
  rmSync(src, { recursive: true, force: true });
  step("disposable checkout", run.dir, ["git", "clone", "--quiet", "--no-checkout", REPO_ROOT, src]);
  step(`commit ${commit}`, src, ["git", "checkout", "--quiet", "--detach", commit]);
  swapProgramId(src, run.config.programId);
  step("client toolchain", src, ["bun", "--no-env-file", "install", "--frozen-lockfile"]);
  step("the short-delays program", src, SHORT_DELAYS_BUILD);
  step("the client of this program ID", src, ["bun", "--no-env-file", "run", "generate:client"]);
  step("the runner's dependencies", app, ["bun", "--no-env-file", "install", "--frozen-lockfile"]);
  const generated = readFileSync(join(src, "clients", "js", "src", "generated", "programs", "mutav.ts"), "utf8");
  if (!generated.includes(run.config.programId) || generated.includes(DECLARED_PROGRAM_ID)) throw new Error("the generated client is not for the run's program ID");
  run.state.values["build/hash"] = checkBinary(src);
  run.state.values["build/commit"] = commit;
  run.save();
  console.log(`\nbuilt ${run.config.programId} from ${commit}; executable hash ${run.state.values["build/hash"]}`);
}
