# Security reviews

Reports of the reviews and audits of this repository, newest first. Every review is dated and names the commit it covered. Internal reviews are not independent audits. The review cycle and status of each step are in [`docs/security/reviews-and-audits.md`](../security/reviews-and-audits.md).

A report is published here only after its fixes land, so each one ships with the status of every finding.

| Date | Review | Commit covered | Status |
|---|---|---|---|
| 2026-12-01 | [Internal security audit #3](2026-12-internal-audit-3.md) (light, before merge: PR #129 `feat/adjust-cover`; three finders: program logic, equivalence, app, scripts and CI) | `23d9ce4` against `296e01c` (a PR branch, not the deployed bytes) | Draft; fixes pending. 0 Critical, 0 High, 2 Medium, 3 Low, 12 Informational. |
| 2026-10-11 | Internal security audit #1 (Wave 1: five finders plus verifiers) | `46ca747` | Done; fixes in #51, #52, #54, #58. No standalone report. |
| 2026-10-09 to 2026-10-10 | Pre-devnet adversarial review (55 findings) | `f30664a` | Report in review: #94 |
