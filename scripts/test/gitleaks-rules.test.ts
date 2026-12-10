// The Solana key rules of .gitleaks.toml (audit #5 S-R4-8). Runs where gitleaks is installed
// (the pre-push hook's machines); skipped elsewhere. Generated random bytes, never a real key.
import { describe, expect, test } from 'bun:test';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const gitleaks = Bun.which('gitleaks');
const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
const bytes = () => Array.from(crypto.getRandomValues(new Uint8Array(64)));
const b58 = () => Array.from(crypto.getRandomValues(new Uint8Array(88)), (b) => B58[b % 58]).join('');

function scan(files: Record<string, string>): string[] {
  const dir = mkdtempSync(join(tmpdir(), 'gitleaks-'));
  for (const [name, body] of Object.entries(files)) writeFileSync(join(dir, name), body);
  const cfg = join(import.meta.dir, '..', '..', '.gitleaks.toml');
  const run = Bun.spawnSync([gitleaks!, 'dir', dir, '--config', cfg, '--no-banner', '--report-format', 'json', '--report-path', '-', '--exit-code', '0']);
  return (JSON.parse(run.stdout.toString()) as { RuleID: string; File: string }[]).map((f) => `${f.File.split('/').pop()}:${f.RuleID}`).sort();
}

describe.skipIf(!gitleaks)('gitleaks Solana key rules', () => {
  test('a keypair array and a named base58 secret are caught; a signature is not', () => {
    const sig = b58();
    expect(
      scan({
        'k.json': JSON.stringify(bytes()),
        'k.txt': `[\n  ${bytes().join(',\n  ')}\n]\n`,
        's.ts': `const seedValue = "${b58()}";\n`,
        'sig.md': `Signature: ${sig}\n[1, 2, 3]\n`,
      }),
    ).toEqual(['k.json:solana-keypair-json', 'k.txt:solana-keypair-json', 's.ts:solana-secret-base58']);
  });
});
