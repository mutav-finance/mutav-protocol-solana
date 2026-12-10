import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO_ROOT } from '../devnet/lib/cli';

// Audit #5 R5T-3: the backstop is booked with `book_unsolicited(kind = BACKSTOP)`.
// `contribute_fees` is refused with `NoSharesOutstanding` in a wound-down reserve,
// so docs must never send a signer there. Reviews and ADRs keep their history.
const STALE = [
  /backstop through `?contribute_fees/i,
  /contribute_fees`? as (a )?backstop/i,
  /until the Wave 2 `?BACKSTOP`? booking/i,
  /until `?book_unsolicited/i,
  /interim recovery/i,
  /MUTAV recapitali[sz]es through `?contribute_fees/i,
];

function docFiles(): string[] {
  const p = Bun.spawnSync(['git', 'ls-files', '--', 'docs', 'README.md'], { cwd: REPO_ROOT, stdout: 'pipe', stderr: 'pipe' });
  return p.stdout
    .toString()
    .split('\n')
    .filter((f) => /\.(md|html)$/.test(f) && !f.startsWith('docs/reviews/') && !f.startsWith('docs/decisions/'));
}

describe('docs: no stale backstop route (audit #5 R5T-3)', () => {
  test('lists the docs', () => {
    expect(docFiles()).toContain('docs/litepaper.md');
  });

  test('no doc describes the backstop through contribute_fees', () => {
    const hits: string[] = [];
    for (const f of docFiles()) {
      readFileSync(join(REPO_ROOT, f), 'utf8')
        .split('\n')
        .forEach((line, i) => {
          for (const re of STALE) if (re.test(line)) hits.push(`${f}:${i + 1}: ${re}`);
        });
    }
    expect(hits).toEqual([]);
  });
});
