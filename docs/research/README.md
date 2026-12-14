# Research

The research behind MUTAV's design: the BRL assets and rails available on Solana, comparable protocols, the economics of exits and upgrades, and the cost of a lease default in Brazil. Each page is dated. The pages are curated from the team's working notes and kept as written, with four kinds of edits:

- **Later decisions.** Where a decision changed what a page assumed or proposed, a note headed *Since this research* follows the original text and links the ADR. The history is not rewritten.
- **Citations.** Every source the notes cited is kept, and each page ends with its sources. A number with no source is marked "(unverified)".
- **Language.** Text describing MUTAV follows the project's terms: "reserve", "guarantee fee", "claim". Third-party names and quotes keep their own terms.
- **Removals.** Personal data, private partner terms, keys or addresses of personal wallets, legal advice and counsel material, and notes on defects in MUTAV's code (those are tracked in [reviews and audits](../security/reviews-and-audits.md) and [known limitations](../security/known-limitations.md)) are left out.

Pages with the status *Moved 2026-12-11* were copied from the founders' workspace on that date with a lighter pass than the curation above: language, disclosure and link fixes, a header note and dated *Since this research* notes; the rest is as written. They are dated research, not a spec; decisions live in the [ADRs](../decisions/).

Nothing here is legal or investment advice. Business and legal research (pricing, partner terms, the counsel brief and MUTAV's regulatory analysis) stays private.

## Pages

| Page | Research date | Summary | Status |
|---|---|---|---|
| [BRL currencies on Solana](brl-currencies-on-solana.md) | 2026-10-01 | The live BRL economy on Solana is under R$2M with no two-sided DEX liquidity, so rails come from issuer APIs; BRS, TESOURO, BRZ and BRD compared, plus PIX ramps and the Brazilian rules on conversion legs | Curated; partly superseded (BRS-only pilot, income inbox, payout SLA) |
| [Multi-asset vaults on Solana](multi-asset-vaults-on-solana.md) | 2026-10-10 | How production Solana vaults hold several assets, why every major loss corrupted a NAV input, and why TESOURO should be priced from Etherfuse's BRL `BondPrice` behind a hard BRS liquidity floor | Current; input to ADR 0027 (proposed) |
| [OnRe (ONyc) as a comparable](onre-comparable.md) | 2026-09-30 (redemption deep dive 2026-10-01) | How OnRe's open-source program prices NAV, queues redemptions and runs its liquidity vault, mapped part by part to MUTAV's design, with what MUTAV adopted and what it did not | Curated; partly superseded (role handover, exit rights, cooldown exit, pause scope) |
| [Solana landscape and stack](solana-landscape-and-stack.md) | 2026-09-30 | Solana protocols close to MUTAV (RWA yield, BRL tokens, vaults, queues, attestations) and the stack choices for the program, client, tests and multisig | Curated; partly superseded (BRS-only pilot, allowlist root, two multisigs, simplification) |
| [Redemption economics: partial head fills and phase-2 instant exit](redemption-economics.md) | 2026-10-02 | How partial fills at the queue head and a buffer-backed instant exit would work, priced against comparable protocols, with the earmark that keeps claims first | Curated; largely superseded (whole fills in the pilot, phase-2 state removed for the freeze, cooldown exit) |
| [Upgrade readiness: adding partial fills and instant exit to a live reserve](upgrade-readiness.md) | 2026-10-01 to 2026-10-02 | What the v1 layout, events and governance must reserve so later features land by upgrade without migrating live accounts | Curated; largely superseded (v1 layout, two multisigs with time locks, simplification) |
| [Eviction and exit costs in South Brazil](brazil-eviction-and-exit-costs.md) | 2026-10-02 | How often leases in South Brazil end in eviction, how long and how much an eviction costs, and the exit costs of an ordinary move-out, from DataJud and public sources | Curated; claim sizing since refined (per-event claims, stress buffer) |
| [Function-by-function vault comparison](vault-function-comparison.md) | 2026-10-10 | OnRe, Kamino kVault, the Solana Foundation vault standard, SVS and Voltr compared with MUTAV instruction by instruction, with the patterns MUTAV adopted before the layout freeze | Current; inputs to ADRs 0019–0027 |
| [Solana vault swap paths](solana-vault-swap-paths.md) | 2026-11-29 | How Solana vaults swap without trusting the route (begin/end pairs, measured balance changes, pinned pools, isolated signer PDAs), the incident classes behind each check, and the BRS/TESOURO/BRZ market and mint facts that leave one thin routable pair | Current; input to the ADR 0027 amendment (proposed) |
| [On-chain exposure and claims registries](onchain-exposure-and-claims-registries.md) | 2026-10-10 | Cover, credit, guarantee and lease registries on-chain and in Brazil: record models, capital requirements, losses, privacy, failures, and what MUTAV's guarantee registry should adopt or avoid | Current |
| [Rent adjustment and guarantee cover](rent-adjustment-and-cover.md) | 2026-11-28 to 2026-11-29 | How the yearly rent adjustment works in Brazil and abroad, how fiadores, seguro-fiança, garantidoras and foreign guarantee products follow it, and the operator and admin split for `adjust_cover` | Current; input to ADR 0032 (proposed) |
| [On-chain data cost: pre-layout-pass vs the shipped layout](onchain-data-cost-model.md) | 2026-11-30, refreshed 2026-12-11 | The rent deposit the guarantee book ties up under the pre-layout-pass layout and the layout shipped in #187 (ADR 0036, B + AgencyBook), every account's pinned size and deposit, with a runnable model to iterate on | Current; living, inputs to ADRs 0035 and 0036 (accepted 2026-12-10) |
| [Coverage-gated reserve benchmarks](coverage-gate-benchmarks.md) | 2026-12-05 | Which on-chain reserves gate new liabilities by capital (Ensuro, Etherisc GIF, Nexus Mutual, OnRe and others), where MUTAV's gate matches or leads them, ten mechanisms to adopt and six to avoid | Current; six adoption items built in the layout pass (#187, merged) |
| [Guarantee account space](guarantee-account-space.md) | 2026-11-30 | How the per-guarantee account should be sized and extended: mechanisms compared, audited production precedents and rent math; recommends growing it in the layout reset | Moved 2026-12-11; input to ADR 0035; sizes superseded by ADR 0036 (192 B, closable) |
| [Solana audit stack](solana-audit-stack.md) | 2026-12-01 | Tools and practices for auditing the program in late 2026: fuzzing, formal verification, verified builds, sBPF v3 | Moved 2026-12-11 |
| [Official Solana standards catalogue](official-solana-standards-catalogue.md) | 2026-12-03 | Every SIMD, SPL program, Token-2022 extension and sRFC mapped to MUTAV, with the two that force action before mainnet (SIMD-0500, SIMD-0525) | Moved 2026-12-11; input to ADR 0037 |
| [MUTAV on Pinocchio](mutav-on-pinocchio-architecture.md) | 2026-12-03 | Design study of the program on Pinocchio: the port blueprint if one of ADR 0037's reopen triggers fires | Moved 2026-12-11; contingency for ADR 0037 |
| [Solana TVL and volume by pattern](solana-tvl-and-volume-by-pattern.md) | 2026-12-04 | Solana mainnet TVL and volume by program framework, token standard and vault pattern | Moved 2026-12-11; input to ADR 0037 |
| [Self-burned shares and the locked minimum](self-burned-shares-and-the-locked-minimum.md) | 2026-12-09 | Benchmarks for audit #5 finding F-P2-1: how vaults treat shares burned to themselves and a locked minimum supply | Moved 2026-12-11; input to ADR 0038 d1 |

## Sources

- [Decisions index](../meta/decisions.md)
- [Open questions and possible improvements](../meta/open-questions.md)
- [Sources](../meta/sources.md)

## Decisions

- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (proposed)
- [ADR 0032: The yearly rent adjustment raises a guarantee's cover](../decisions/0032-yearly-rent-adjustment-raises-cover.md) (proposed)
