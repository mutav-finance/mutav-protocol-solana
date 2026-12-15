# Security reviews

Reports of the reviews and audits of this repository, newest first. Every review is dated and names the commit it covered. Internal reviews are not independent audits. The review cycle and status of each step are in [`docs/security/reviews-and-audits.md`](../security/reviews-and-audits.md).

The pilot app lists the rows that link a report on its Verify tab: a row added or changed here is changed in [`app/lib/reviews.ts`](../../app/lib/reviews.ts) in the same PR (a unit test compares the two).

Reports written before the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), 2026-12-10) are published as dated history: each describes the code at the commit it reviewed, which the layout pass later reset. The current status of every finding is in the audit package's [known issues](../security/audit-package/known-issues.md).

| Date | Review | Commit covered | Status |
|---|---|---|---|
| 2026-12-09 | [Internal audit #5, the layout pass](2026-12-internal-audit-5.md) (four finders: registry and claim money path; config, roles and capital; client and pilot app; scripts, governance, release and CI), with its follow-up review and delta re-review | `41c854d` against `5ed7769` (PR #187 branch) | Final; merged with its fixes in #187 (`d30b1e8`). 30 findings: 0 Critical, 0 High, 4 Medium, 15 Low, 11 Informational; 26 fixed, 2 partly fixed, 2 open. |
| 2026-12-06 | [Internal audit #4, scale to 200,000 contracts](2026-12-internal-audit-4-scale.md) | `main` `5ed7769` and `feat/layout-pass` `55ffbe9` | Historical, published 2026-12-11 (#175); the layout pass (#187) fixed its three Mediums. Current status of its findings: [known issues](../security/audit-package/known-issues.md). 0 Critical, 0 High, 3 Medium, 24 Low, 11 Informational. |
| 2026-12-01 | [Internal security audit #3](2026-12-internal-audit-3.md) (light, before merge: PR #129 `feat/adjust-cover`; three finders: program logic, equivalence, app, scripts and CI) | `23d9ce4` against `296e01c` (a PR branch, not the deployed bytes) | Final; all 17 findings fixed in #129. 0 Critical, 0 High, 2 Medium, 3 Low, 12 Informational. |
| 2026-11-28 | [Design review: `adjust_cover`](2026-11-28-adjust-cover-design-review.md) (two adversarial reviewers: code, and international practice) | `8b418e4` | Final; 9 of 11 findings fixed (#129, DR-L1 in #187), DR-P1 accepted (founder chose the max rule), DR-P2 open (off-chain, mutav-app) |
| 2026-10-29 | [Internal security audit #2](2026-10-internal-audit-2.md) (four finders: program logic, refactor equivalence, app signing, scripts and CI) | Program and client `46ca747..833c114` (deployed `v1.0.0-devnet`); app, scripts and CI `46ca747..893f3a9` | Historical, published 2026-12-11 (#105); the layout pass (#187) later reset the code. Current status of its findings: [known issues](../security/audit-package/known-issues.md). 0 Critical, 0 High, 6 Medium, 15 Low, 9 Informational. |
| 2026-10-11 | Internal security audit #1 (Wave 1: five finders plus verifiers) | `46ca747` | Done; fixes in #51, #52, #54, #58. No standalone report. |
| 2026-10-09 to 2026-10-10 | [Pre-devnet adversarial review](2026-10-pre-devnet-review.md) (55 findings) | `f30664a` | Historical, published 2026-12-11 (#94); the layout pass (#187) later reset the code. Current status of its findings: [known issues](../security/audit-package/known-issues.md). |
