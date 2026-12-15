import { afterAll, describe, expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { REPO_ROOT } from '../devnet/lib/cli';
import { SHORT_DELAYS_MARKER } from '../devnet/lib/hash';

/**
 * The release workflow's "Build flavour marker" step (#188), run as GitHub
 * runs it (`bash -eo pipefail`) against a fake `target/deploy/mutav.so`.
 */
const yml = readFileSync(join(REPO_ROOT, '.github', 'workflows', 'release.yml'), 'utf8');
const step = yml.split('      - name: Build flavour marker\n')[1]!.split('\n\n')[0]!;
const script = step.split('        run: |\n')[1]!.replace(/^ {10}/gm, '');

const root = mkdtempSync(join(tmpdir(), 'mutav-flavour-'));
afterAll(() => rmSync(root, { recursive: true, force: true }));
let n = 0;
const ELF = '\x7fELF\x01\x02';
/** Runs the step in a fresh dir holding `so` (none when undefined). */
function run(so: string | undefined, env: { FEATURES: string; CLUSTER?: string; REF?: string }) {
  const dir = join(root, String(n++));
  mkdirSync(join(dir, 'target', 'deploy'), { recursive: true });
  if (so !== undefined) writeFileSync(join(dir, 'target', 'deploy', 'mutav.so'), so, 'latin1');
  const p = Bun.spawnSync(['bash', '--noprofile', '--norc', '-eo', 'pipefail', '-c', script], {
    cwd: dir,
    stdout: 'pipe',
    stderr: 'pipe',
    env: { PATH: process.env.PATH ?? '', CLUSTER: 'devnet', REF: 'v1.0.0-devnet', ...env },
  });
  return { code: p.exitCode, out: p.stdout.toString() + p.stderr.toString() };
}
/** A binary as the linker lays it out: the marker ends at its NUL, other strings touch it on both sides. */
const marked = (value = SHORT_DELAYS_MARKER.split('=')[1]!) => `${ELF}panicked at${SHORT_DELAYS_MARKER.split('=')[0]}=${value}\0src/lib.rs\0\0`;
const plain = `${ELF}panicked at src/lib.rs\0\0`;
const TIMEOUT = 60_000;

describe('release.yml: Build flavour marker (#188)', () => {
  test('the step keeps inputs out of the script', () => {
    expect(script).not.toContain('${{');
    for (const v of ['CLUSTER: ${{ inputs.cluster }}', 'FEATURES: ${{ inputs.features }}', 'REF: ${{ inputs.ref }}']) expect(step).toContain(v);
  });

  test('a default build with no marker passes for any ref', () => {
    expect(run(plain, { FEATURES: 'default', REF: 'v2.0.0' })).toEqual({ code: 0, out: '' });
  }, TIMEOUT);

  test('a short-delays build passes on devnet from a -devnet ref', () => {
    expect(run(marked(), { FEATURES: 'short-delays' })).toEqual({ code: 0, out: '' });
  }, TIMEOUT);

  test('the artifact must be the flavour the input asked for', () => {
    expect(run(marked(), { FEATURES: 'default' }).out).toContain("is a 'short-delays' build by its build-flavour marker, but features is 'default'");
    const lost = run(plain, { FEATURES: 'short-delays' });
    expect(lost.code).toBe(1);
    expect(lost.out).toContain("is a 'default' build by its build-flavour marker, but features is 'short-delays'");
  }, TIMEOUT);

  test('a marker with any other value is never read as default, nor as short-delays', () => {
    for (const value of ['fast-clock', 'short-delays-2', 'short', '']) {
      for (const FEATURES of ['default', 'short-delays']) expect(run(marked(value), { FEATURES }).code).toBe(1);
    }
  }, TIMEOUT);

  test('a marked build is refused off devnet', () => {
    const r = run(marked(), { FEATURES: 'short-delays', CLUSTER: 'mainnet' });
    expect(r.code).toBe(1);
    expect(r.out).toContain("refused on 'mainnet'");
  }, TIMEOUT);

  test('a marked build is refused for a ref that does not end in -devnet: attach would replace that release', () => {
    for (const REF of ['v2.0.0', 'main', 'v1.0.0-devnet-rc', '-devnet/v2']) {
      const r = run(marked(), { FEATURES: 'short-delays', REF });
      expect(r.code).toBe(1);
      expect(r.out).toContain('does not end in -devnet');
    }
  }, TIMEOUT);

  test('a missing or empty binary fails: the step never passes on nothing', () => {
    expect(run(undefined, { FEATURES: 'default' }).code).not.toBe(0);
    expect(run('', { FEATURES: 'default' }).code).not.toBe(0);
  }, TIMEOUT);
});
