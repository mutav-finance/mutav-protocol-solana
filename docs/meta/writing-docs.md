# Writing these docs

This page holds the rules for anyone who edits the MUTAV documentation. Read it before you change a page. The readers are an external auditor, partners and investors.

- **Which document wins.** The order is stated once, in [Which document wins](../README.md#which-document-wins). A page that disagrees with the code or the specification is wrong; fix the page.
- **Two program names.** "The current program" is the program on `main`. "The v1 devnet program" is the one deployed on devnet. Use no other name for a program. Only [Status](../status.md) says what devnet runs.
- **Status line.** A page that states program behaviour carries this line after its opening paragraph, and no other banner: `> This page describes the program on main. What is deployed may differ. See [Status](../status.md).` The line names no network and no program version, so it stays true when a deploy changes. What each network runs is stated only in [Status](../status.md#what-runs-where); prose elsewhere links there and does not restate it.
- **One home per fact.** The table below names it. Any other page links to the home, and may restate one number with the link.
- **Language.** Solana terms. "Guarantee fee", never "premium". "Claim payment" or "claim", never "sinistro". "Reserve", never "fund" or "yield vault". "Protocol admin", never a bare "admin" or "reserve admin". "Operator" means only the protocol key. "Capital provider" for a share holder. "Multisig members" for the people who approve proposals. MUTAV's guarantee is a *fiança*: no insurance vocabulary (policy, insured, policyholder, reinsurance, underwriting) in MUTAV's own prose. Other protocols' product names are fine.
- **Deferred features.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. Never call them planned or tie them to an upgrade. Link to [Known limitations](../security/known-limitations.md#deferred-features).
- **Disclosure.** Public pages keep what anyone can verify on chain: thresholds, time locks, roles, addresses and the controls that exist. They never say who holds which key, on what device, how or where signing happens, where backups are, or who receives alerts. Write requirements by security level instead. In body text write "founder decision (date)", not a person's name.
- **Fees and sizes.** The fee reads as variable: the band rate (9, 12 or 15% by tenant score; a score below 400 is refused) times the monthly rent, fixed at signing. The business plan models 10% and the pilot plan uses 12% ([ADR 0028](../decisions/0028-pilot-parameters.md)). State no reserve size.
- **Numbers.** Every number comes from the code, the specification or an ADR, with the source linked. No invented figures.
- **Writing.** Plain, direct English. Short sentences. Define a term the first time it appears, or link the [glossary](../introduction/glossary.md). No em dashes. The first lines say what the page is for and who it is for. No time-bound words such as "now" or "soon": give a date.
- **Footers.** No per-page "Decisions" list: link an ADR where the page states its rule. A "Sources" list names only the spec sections and code paths the page was checked against, six lines at most.
- **Links.** Relative links only. Do not rename or move a page: code, ADRs and issues link to these paths. Add a new page to [SUMMARY.md](../SUMMARY.md).

## Where each fact lives

| Fact | Home |
|---|---|
| Which program runs where, the two names, path to mainnet, what changed since v1, client versions | [Status](../status.md) |
| Rules, invariants, caps, events and errors as rules | [Specification](../spec.md) |
| Decisions | [`decisions/`](../decisions/), indexed in [Decisions](decisions.md) |
| Which document wins | [docs/README.md](../README.md#which-document-wins) |
| Instructions, signer per instruction, events, errors | [Program reference](../technical-resources/program-reference.md) |
| Accounts, seeds, sizes, reserved bytes, who creates and closes | [Accounts](../architecture/accounts.md) |
| Constants, bounds, enum values, settable parameters | [Configuration and reference](../technical-resources/configuration-and-reference.md) |
| Pilot parameter values, what each means, who sets it | [Parameters](../reserve-framework/parameters.md) |
| Deployed addresses and deployed values | [`deployments/devnet.json`](../../deployments/devnet.json), [`governance/expected-state.devnet.json`](../../governance/expected-state.devnet.json) |
| Roles, what each may sign, program delays, who can veto what | [Governance and keys](../security/governance-and-keys.md) |
| Chain-neutral roles and security levels L0 to L2 | [Baseline](../security/baseline.md) |
| What a compromised key can cost | [Roles and trust](../architecture/roles-and-trust.md) |
| Deferred and not-built features | [Known limitations](../security/known-limitations.md) |
| Finding status | [Known issues](../security/audit-package/known-issues.md) |
| List of reviews | [`reviews/README.md`](../reviews/README.md); rows it lacks are in [Reviews and audits](../security/reviews-and-audits.md) |
| Rules for signing a proposal | [Verify a proposal](../security/verify-proposal.md) |
| Runbooks | [Incident response](../security/incident-response.md) |
| Deploy and upgrade steps | [Deployment and operations](../technical-resources/deployment-and-operations.md) |
| Formulas | [Math reference](../technical-resources/math-reference.md); the rule is [spec section 4](../spec.md#4-invariants-and-formulas) |
| Compute units | [Compute units](../technical-resources/compute-units.md) |
| Claim flow in plain words | [Claims](../for-agencies/claims.md) |
| Lifecycles as state machines | [State machines](../architecture/state-machines.md) |
| Guarantee lifecycle in plain words, cover adjustment | [Guarantee lifecycle](../for-agencies/guarantee-lifecycle.md) |
| Fee rule | [Guarantee fees](../for-agencies/fees.md) |
| Coverage formula explained | [Coverage model](../reserve-framework/coverage-model.md) |
| Settlement asset, asset slots, income paths | [Assets and income](../reserve-framework/assets-and-income.md) |
| Reserves, sandbox, promotion, products | [Reserve framework](../reserve-framework/README.md) |
| Terms | [Glossary](../introduction/glossary.md) |
| Undecided items | [Open questions](open-questions.md) |
| Client modules and install | [`clients/js/README.md`](../../clients/js/README.md) |
| App routes and behaviour | [`app/docs/spec.md`](../../app/docs/spec.md) |

## Pages checked against the code

These pages list things the code defines. Each says at its top which commit it was checked against. Re-check them when the program changes: [Status](../status.md), [Program reference](../technical-resources/program-reference.md), [Accounts](../architecture/accounts.md), [Configuration and reference](../technical-resources/configuration-and-reference.md) and the [audit scope](../security/audit-package/scope.md). Run these from the repo root to re-count:

```sh
awk '/#\[program\]/{p=1} p' programs/mutav/src/lib.rs | grep -c 'pub fn '   # instructions
grep -c '#\[event\]' programs/mutav/src/events.rs                             # events
grep -cE '^\s+#\[msg' programs/mutav/src/errors.rs                            # errors
grep -E '^pub const [A-Z_]+_SIZE: usize' programs/mutav/src/constants.rs      # account sizes
ls clients/js/src/generated/instructions | grep -vc '^index'                  # client builders
```

A test, `scripts/test/stale-backstop-docs.test.ts`, reads every page under `docs/` and fails on stale wording about how a backstop is booked. Run `bun test scripts/test/stale-backstop-docs.test.ts` after an edit.

## Dated folders, never edited

`docs/decisions/` (an ADR changes only in its status line; a reversal is a new ADR), `docs/research/`, `docs/reviews/`, `docs/demo/` and `docs/plan.md` are dated history. `docs/litepaper.md`, `docs/pilot/brazil-pilot.md` and `docs/provenance.md` are dated documents: correct errors, add a row to their revision history, and change the HTML copy by hand in the same edit. Brand assets are vendored from the brand repo: do not edit them here.
