# Solana audit stack for MUTAV (late 2026)

> Moved from the founders' workspace on 2026-12-11; dated research, not a spec — decisions live in [docs/decisions/](../decisions/).

*Research date: 1 December 2026. Scope: the MUTAV Anchor program in `mutav-protocol-solana` (Anchor 1.2.0, Solana CLI 4.1.2 with Solana 3.x crates, LiteSVM 0.16 + proptest tests, Squads v4 with time locks, `solana-verify` 0.5.2 release pipeline).*

**Tags:** **[V]** = read this session at an official or primary URL. **[V-sec]** = read this session, but only in secondary press or at a firm outside the requested list. **[M]** = from memory, not re-checked. **[R]** = my own reasoning from verified facts. Raw notes and every URL are kept in the founders' workspace.

> **Since this research (2026-12-13):** Anchor is now 1.2.2 ([#138](https://github.com/mutav-finance/mutav-protocol-solana/pull/138)), so summary item 3 and the Anchor bump in the stack and checklist are done. The Rust toolchain is 1.95.0, not 1.94.1. Solana CLI and the `solana-verify` base image are still 4.1.2, and CI still runs no Clippy, `cargo audit`, `cargo deny` or `bun audit`.

> solana.com blocked automated fetches all session (HTTP 429 and a bot checkpoint). Solana Foundation pages were read from their source repository, `github.com/solana-foundation/solana-com`, which holds the same text. Citations give the public URL and the source file.

---

## Summary

1. **Trident still can't fuzz MUTAV.** The latest stable release is 0.12.0 (27 Nov 2025). The newest pre-release, 0.13.0-rc.4 (18 May 2026), still pins `solana-sdk = "2.3"`, and no work on Solana 3 or Anchor 1.x is visible [V]. **Crucible**, Asymmetric Research's fuzzer built on LibAFL and LiteSVM, runs the compiled `.so` and builds typed calls from the IDL, so the Solana crate version mostly doesn't matter to it. That makes it the practical stateful fuzzer for MUTAV today [V]/[R].
2. **Solana-specific static analysis is thin.** Trail of Bits' `solana-lints` was archived in February 2026. Sec3 X-Ray's last release was in September 2024. L3X is an unmaintained MVP. Radar is the only actively maintained option and has a CI action [V]. Anchor 1.x's own compile-time and runtime checks now do much of what these tools used to [V].
3. **MUTAV is two Anchor patch releases behind, and those releases contain security fixes.** Anchor 1.2.2 validates Token-2022 extensions when `init_if_needed` reuses a mint, rejects `close()` into the same account, raises an error when data changes on an account whose owner changed, and hardens key-validation macros [V]. MUTAV pins 1.2.0.
4. **sBPFv3 will block upgrades.** When SIMD-0500 activates, deploying or upgrading a program built for sBPF v0–v2 will fail. The Foundation says to verify with the **Solana 4.3.0** toolchain and `--arch v3`. MUTAV verifies with 4.1.2 [V].
5. **The biggest 2026 Solana loss was a governance failure, not a code bug.** In Drift (1 April 2026, about US$280M), signers pre-signed transactions through durable nonces on a 2-of-5 Squads multisig with no time lock [V-sec]. The Foundation's response was STRIDE and SIRN, and it is now deprecating durable nonces [V].
6. **The Foundation does not run an audit-fee subsidy.** It offers STRIDE (assessment, plus funded monitoring above US$10M TVL and funded formal verification above US$100M), SIRN incident response, and free tools [V]. Areta runs a separate US$1M audit-subsidy pool [V].

---

## 1. Static analysis

| Tool | Status (checked 1 Dec 2026) | What it catches | Use for MUTAV |
|---|---|---|---|
| **Anchor 1.x built-in checks** | Active; 1.2.2 is current [V] | Duplicate mutable accounts (blocked by default since 1.0, including `init_if_needed`); owner check on reload; `#[instruction]` argument mismatch; `InterfaceAccount` substitution; warning for `AccountInfo` in `Accounts`; program-id mismatch at build time; `program_id` check on CPI return data (1.1.1); all-zero discriminators and `LazyAccount` re-checks after CPI (1.2.0); Token-2022 `init_if_needed` extension validation and close-into-self (1.2.2) [V](https://github.com/solana-foundation/anchor/blob/master/CHANGELOG.md) | **Upgrade to 1.2.2** and keep `skip-lint = false` (already set) |
| **Clippy** (`cargo clippy -D warnings`) | Part of the Rust toolchain; MUTAV installs it but CI doesn't run it [V local] | General Rust lints such as arithmetic side effects (`clippy::arithmetic_side_effects`), `unwrap`, casts [M] | Add to CI |
| **Radar** (Auditware) | GPL-3.0; last push 7 Sep 2026; no tagged releases; official `radar-action` [V](https://github.com/Auditware/radar) | Rule templates for Rust and Anchor patterns, e.g. `Missing_Signer_Check`; you can write your own YAML/Python rules [V] | CI, advisory (fail only on High) |
| **Sec3 X-Ray** | AGPL-3.0; last release v0.0.6 (18 Sep 2024); last push 27 Mar 2026; Docker image [V](https://github.com/sec3-product/x-ray). Listed by the Foundation as free, with a free 45-minute Sec3 consultation [V](https://solana.com/news/solana-ecosystem-security) | Integer overflow and underflow, unverified parsed accounts, type cosplay, unvalidated bump seed, shared PDAs, arbitrary CPI, "malicious simulation", logic patterns [V] | One run before the audit; no documented support for Anchor 1.x, so treat failures as tool limits [R] |
| **solana-lints** (Trail of Bits, dylint) | **Archived** 19 Feb 2026 [V] | — | Don't adopt |
| **L3X** | "Currently it's MVP"; last push Oct 2024 [V](https://github.com/VulnPlanet/l3x) | Pattern matching plus a GPT validator | Don't adopt |
| **cargo-geiger** | 0.14.0, 12 Oct 2026 [V] | Counts `unsafe` across the dependency tree | One run before the audit (zero-copy / `bytemuck` paths) |

The Trail of Bits Solana catalogue still holds as a checklist: arbitrary CPI, improper PDA (bump) validation, missing owner check, missing signer check, sysvar spoofing, and instruction introspection by absolute index [V](https://secure-contracts.com/not-so-smart-contracts/solana/index.html).

## 2. Dynamic testing and fuzzing

| Tool | Status | Notes for MUTAV |
|---|---|---|
| **LiteSVM** | v0.18.2 (4 Nov 2026, constrained to Agave 4.3.x); 0.16.0 = Agave 4.2 [V](https://github.com/LiteSVM/litesvm/releases) | Already MUTAV's base. Bug bounties such as OnRe's accept PoCs in LiteSVM [V](https://immunefi.com/bug-bounty/onre/information/) |
| **proptest** | (in use) | Keep for property tests of the math; feed the same invariants to Crucible |
| **Crucible** (Asymmetric Research) | MIT; last push 26 Oct 2026; no releases, install from source; LiteSVM **0.15.2** backend [V](https://github.com/asymmetric-research/crucible) | Coverage-guided, *stateful* invariant fuzzing over sequences of typed instructions generated from the Anchor IDL. Coverage comes from sBPF edges, so no rebuild is needed. Includes `tmin`/`show` triage and LCOV output. Best fit for MUTAV's claim and queue state machine. Because it runs the `.so`, the Solana 3 vs 4 crate split mostly doesn't matter [R] |
| **Trident** (Ackee) | Stable 0.12.0 (27 Nov 2025), "solana-sdk version 2.3 and higher"; rc.4 (18 May 2026) still pins `solana-sdk = "2.3"`; no commits on `develop` since 14 May 2026 [V](https://github.com/Ackee-Blockchain/trident/releases) | **Doesn't support Anchor 1.x or Solana 3.x yet.** Recheck before the audit; don't plan around it |
| **Mollusk** (Anza) | 0.18.0 (30 Nov 2026) [V](https://github.com/anza-xyz/mollusk) | Single-instruction harness, compute-unit benchmarking with deltas, fixtures (including Firedancer format). Use it to bench CU per instruction so you know the CU headroom on your worst paths [R] |
| **Surfpool** | Moved to `solana-foundation/surfpool`; active [V](https://github.com/solana-foundation/surfpool) | Mainnet-fork tests against the real BRS mint, Squads v4 and the token programs; time travel for deadlines; `--strict-snapshot` |
| **bankrun** | "DEPRECATED: use LiteSVM instead" [V](https://github.com/kevinheavey/solana-bankrun) | Don't use |
| **cargo-mutants** | v27.1.0 (2 Jun 2026) [V]; rarely used in public Solana repos (one example found) [V] | Mutates Rust source and reruns `cargo test`. LiteSVM tests load a prebuilt `.so`, so only host-side unit tests kill mutants unless the test command rebuilds [R]. Use it on the pure math modules (coverage, NAV, caps) |
| **Riverguard** (Neodyme) | Free for any program on Solana; simulates attacks on deployed programs [V](https://solana.com/news/solana-ecosystem-security) | Turn on after the devnet deploy |
| honggfuzz / AFL | Trident 0.9 bundled AFL; no maintained standalone Solana integration found [V]/[M] | Skip |

## 3. Formal verification

- **Certora Prover** is open source (GPL-3.0) and covers EVM, Solana and Stellar [V](https://github.com/Certora/CertoraProver). Solana rules are written in **CVLR**. `cvlr-solana` **0.6.x targets the split `solana-*` 3.x crates**, which matches MUTAV, and it ships models for SPL Token (with CPI) and Stake [V](https://github.com/Certora/cvlr-solana). There is a spec template and an Anchor page [V](https://docs.certora.com/en/latest/docs/solana/index.html).
- **Kani** (0.68.0, Sep 2026) proves the absence of panics, overflow and UB, plus your own assertions, on Rust functions. It has bounds (no concurrency, for example) [V](https://model-checking.github.io/kani/). It suits pure functions such as coverage-ratio math, fee and cap arithmetic, and rounding [R].
- **The Foundation's position:** formal verification is the top tier. It funds FV for STRIDE-passing protocols above **US$100M TVL** and cites Squads and Jupiter Lend as formally verified [V](https://solana.com/news/solana-ecosystem-security). There is no FV requirement below that threshold.
- **For MUTAV:** Kani harnesses on the math modules are cheap and high-value. Certora/CVLR is a pre-audit stretch goal for 2–3 headline invariants, such as "paid claims ≤ provisioned amount" and "coverage gate holds after every instruction" [R].

## 4. Verifiable builds and deployment

- **`solana-verify`** now lives at `solana-foundation/solana-verifiable-build`. The latest release is v0.5.2 (21 Sep 2026), which MUTAV already pins [V]. Use the PDA + `remote submit-job` flow; the old `--remote` flag is deprecated. Remote verification only works on mainnet [V](https://solana.com/docs/programs/verified-builds).
- **Squads flow (official):** `solana-verify export-pda-tx <repo> --program-id … --uploader <multisig authority> --encoding base58`, then import it into the Squads transaction builder. The docs say: "Make sure that in the simulation the transaction only has a call to the osec program." Then run `remote submit-job` [V](https://solana.com/docs/programs/verified-builds) (source: `programs/verified-builds.mdx`).
- **OtterSec API:** `GET verify.osec.io/status/<PROGRAM_ID>`, `/job/<JOB_ID>`, `/verified-programs` [V](https://verify.osec.io/). Add `/status` to the governance watch after mainnet [R].
- **sBPFv3 (SIMD-0500): action needed.** After activation (Solana protocol 1.0; Agave v4.4.1 / Firedancer v26.10.8; mainnet date not yet announced), upgrades of sBPF v0–v2 programs are rejected. Anchor is supported from v1.2.0. For `solana-verify`, set `[workspace.metadata.cli] solana = "4.3.0"` and build with `--cargo-build-sbf-args="--arch v3"`. Check with `readelf -h target/deploy/mutav.so | grep Flags:` → `0x3` [V](https://solana.com/upgrades/sbpfv3-programs) (source: `upgrades/sbpfv3-programs.mdx`). MUTAV's release pipeline pins 4.1.2.
- **Squads v4 upgrade hygiene:** write the buffer, have every member confirm the verifiable-build hash, then upgrade and confirm the deployed hash. Keep a dedicated upgrade multisig with a higher threshold and time lock. Watch for `New authority` / `Upgraded program` logs. Approve and execute in separate steps. Threshold "4/6 or higher". **Two-minute rule**, plus: "If the initiator has a durable nonce account, the two-minute rule is ineffective" [V](https://docs.squads.so/main/additional-resources/advanced-security-best-practices). MUTAV already separates the protocol admin and upgrade multisigs and watches member keys for durable nonces [V local].
- **Contact metadata, two options:**
  - `security_txt!` (`solana-security-txt`): fields `name`, `project_url`, `contacts`, `policy`, plus optional `source_code`, `source_revision`, `auditors`, `expiry`, and others [V](https://github.com/neodyme-labs/solana-security-txt).
  - The **Program Metadata** program's `security` seed: a JSON file in a canonical PDA that only the upgrade authority can write, which you can update without redeploying [V](https://github.com/solana-program/program-metadata).
  - Anchor's unreleased changes warn on a mainnet deploy without `--security-metadata` [V](https://github.com/solana-foundation/anchor/blob/master/CHANGELOG.md). Use the metadata PDA for the IDL and security JSON; embed `security_txt!` too, because explorers and `query-security-txt` read it [R].
- **Immutability** is "the gold standard" only after extensive audits [V] (Foundation post). MUTAV's design keeps upgrades behind a long time lock. That is reasonable for a pilot, but put it in the threat model as an accepted risk [R].

## 5. Supply chain

| Control | Tool and status | MUTAV state |
|---|---|---|
| Rust advisories | `cargo audit` 0.23.0 (10 Nov 2026) [V] | Not in CI |
| Licenses, bans, duplicate versions, allowed registries and sources | `cargo deny` 0.22.2 (27 Nov 2026) [V] | Not in CI |
| JS client advisories | `bun audit` (Bun ≥ 1.2.15) [M]; `npm audit` equivalent | Not in CI |
| Pinned toolchain | `rust-toolchain` 1.94.1; Anchor and Solana CLI pinned in `Anchor.toml`; Actions pinned by SHA [V local] | Done |
| Reproducible build | `solana-verify` with a digest-pinned image [V local] | Done; move to 4.3.0 for sBPFv3 |
| Toolchain CVEs | Anchor itself fixed `toml` advisories and a `platform-tools` path traversal, and now redacts RPC URLs in CLI output [V] | Track Anchor patch releases |

STRIDE's first findings (40 protocols, June 2026): only about 13% use verifiable builds, and supply chain shows "limited provenance" [V](https://stride.asymmetric.re/first-findings). MUTAV's release pipeline is already ahead of this.

## 6. The audit process

### What firms ask for at kickoff
- **A frozen commit and scope.** Sherlock asks for the commit hash, the branch and the final in-scope list about 72 hours before start [V-partial](https://docs.sherlock.xyz/audits/protocols/audit-preparation). Ackee says the code should be "frozen and be almost production ready at a specific commit", with access from day 1, previous reports, and explicit black-box boundaries [V](https://ack3.ai/research/how-to-prepare-for-a-smart-contract-audit-2/).
- **Documentation.** Trail of Bits' checklist: review goals, static analysis clean or triaged, coverage above 80%, dead code removed, build verified, version frozen, flowcharts, user stories, assumptions, actors and privileges, function docs, glossary. It suggests starting 2 weeks before and sending the package a few days before [V](https://github.com/trailofbits/skills/blob/main/plugins/building-secure-contracts/skills/audit-prep-assistant/SKILL.md).
- **Solana-specific (Certora, Oct 2026):** the authorization model per instruction, invariants, supported token programs and mints, the oracle update path and what happens on failure, and who holds the upgrade authority and what it can do [V](https://www.certora.com/blog/auditing-smart-contracts-solana).
- Neodyme says it works from understanding expected behaviour and invariants rather than a fixed checklist [V-sec].

### Scope, timelines, cost
- From 2025 to early 2026 quotes: most DeFi audits cost US$25k–100k, and **Rust/Solana audits cost 25–40% more**. A rushed timeline adds 20–40%. Each re-audit pass costs US$5k–20k, and "almost every protocol needs at least one remediation review." Contest guideline: about 500 nSLOC → 3 days, about 6,000 nSLOC → 38 days [V](https://sherlock.xyz/post/smart-contract-audit-pricing-a-market-reference-for-2026) (Sherlock's own blog; historical figures).
- "An audit covers a commit, so after an upgrade it describes different code" [V](https://solana.com/docs) (source: `tokenization/design/program-and-authority-design.mdx`). Budget a **fix review** against the exact commit you deploy, and publish an `AUDIT_STATUS.md` (baseline commit, fix-verified commit, unaudited delta). Foundation programs do this, e.g. Subscriptions/Cantina and Rewards/OtterSec [V] (solana-com docs).

### Competitive audits
- **Code4rena:** sponsor-funded prize pools, wardens, judges, and mitigation reviews [V](https://docs.code4rena.com/).
- **Cantina:** runs Solana Anchor competitions (some require a PoC per finding) and collaborative reviews. The Solana Foundation used it in 2026 for token-acl-gate, Subscriptions and DvP [V-sec]. The domain now redirects to cantina.security [V].
- **Sherlock:** the docs path now reads "audit contests deprecated, replaced by Audit Engine" [V-partial].
- Sherlock's guidance: a collaborative audit first, then a contest on the hardened release candidate [V-sec]. For MUTAV's size, a contest is optional and should come after the private audit [R].

### Bug bounties (Immunefi, Solana programs)
| Program | Critical | Floor | Rule | Updated |
|---|---|---|---|---|
| OnRe | up to US$100k | US$10k | 10% of funds directly affected; High $5k, Med $2k, Low $1k flat; PoC always required, in LiteSVM / program-test / bankrun; KYC | 24 Nov 2026 [V](https://immunefi.com/bug-bounty/onre/information/) |
| Marinade | up to US$250k | US$50k | 10% of funds directly affected; High up to $15k | 20 Nov 2026 [V](https://immunefi.com/bug-bounty/marinade/information/) |
| Raydium | US$50k–505k | — | capped at 10% of funds at risk | [V-sec] |
| GMTrade / DAWN | $100k / $50k max | $15k / $25k | 10% formula | [V-sec] |

The usual pattern: **Critical = 10% of funds directly at risk, with a floor and a cap.** Scale the cap with TVL; at pilot size (a reserve of R$250–500k in the kickstart plan; the actual size is reported through MUTAV's transparency channels and readable on-chain) the floor matters more than the cap [R].

### Foundation resources
- **STRIDE** (Asymmetric Research, launched 6 Apr 2026). It assesses eight pillars: program security, governance, oracle/external dependencies, infrastructure, supply chain/release, operational, monitoring & IR, and logging & alerting. That is 40 controls, each scored 0–3. Protocols self-assess first, then assessors verify, and passing results are published. Above US$10M TVL: Foundation-funded opsec and 24/7 monitoring. Above US$100M: Foundation-funded FV. Request form: https://stride.asymmetric.re/request-assessment [V](https://stride.asymmetric.re/first-findings) [V](https://solana.com/news/solana-ecosystem-security).
- **SIRN:** an incident-response network (Asymmetric, OtterSec, Neodyme, Squads, ZeroShadow), open to all protocols and prioritised by TVL [V].
- **Free tools:** Hypernative, Range (100 API credits per month), Riverguard, Sec3 X-Ray plus a 45-minute consult, and Radar [V].
- **Audit subsidy:** the Foundation doesn't run one. **Areta's US$1M Solana Security Subsidy Program** works through provider discounts (Certora, Halborn, Zellic, Sherlock and others). A board reviews applications, and Colosseum teams get a fast track [V](https://areta.io/transactions/areta-led-the-design-and-launch-of-the-1m-solana-security-subsidy-program). The page doesn't name its funder; press reports discounts of up to 30% [V-sec].
- **The Foundation's own checklist:** "Production Readiness → Launch Checklist" covers ELF and sBPF version, production and fallback RPC, keys backed up, monitoring and alerting, "every authority held in auditable signing infrastructure, with a rehearsed recovery path", and reconciliation [V](https://solana.com/docs/tools/production-readiness). It is app- and payments-oriented. **There is no official program-audit checklist**, and the Foundation says its resources do "not transfer the underlying responsibility away from the protocols" [V].

## 7. Recurring vulnerability classes (2025–2026)

Base rates from Sec3's review of 163 audits and 1,669 vulnerabilities in 2025 [V](https://solanasec25.sec3.dev/):

| Category | Share of all findings | Share of High + Critical |
|---|---|---|
| Business logic | 38.5% | 36.9% |
| Input validation | 25% | 27.9% |
| Access control | 19% | 20.7% |
| Arithmetic and data integrity | 8.9% | 8.9% |
| DoS / liveness | 8.5% | 5.6% |

51% of reviews had at least one High or Critical; 23% had at least one Critical. On-chain code exploits fell to about US$8M in 2025.

Checklist by class (what to check in MUTAV):

1. **Account validation and access control.** Owner, signer, *and* that the signer matches the authority stored in the account; Certora's example is a signer never compared with the stored owner. Use the canonical bump, make the seeds unique per user, market and mint, and check that the stored data matches the PDA [V](https://www.certora.com/blog/auditing-smart-contracts-solana). Anchor 1.x now blocks duplicate mutable accounts by default, but `UncheckedAccount` and `remaining_accounts` stay manual [V].
2. **CPI.** Pin the program ID (arbitrary CPI). Check the economic result (balance deltas), not just CPI success. Re-read accounts after a CPI; Anchor 1.2.0 re-checks `LazyAccount` [V]. SIMD-0268 raises CPI depth from 4 to 8 (Accepted), so revisit any depth or reentrancy assumptions [V]/[R].
3. **Arithmetic and rounding.** Checked math; rounding direction favours the reserve; first-depositor and share-inflation cases; limits on rolling windows. Prove with Kani and fuzz with proptest [R].
4. **Token-2022 extensions** (if any mint other than classic SPL is accepted): permanent delegate (vault drain), transfer fee (credit what was received, or use `TransferCheckedWithFee`), transfer hook, default-frozen accounts, mint close and reinit at the same address, CPI Guard, memo-required destinations, metadata pointers that must point back. **Allowlist extensions** with `get_extension_types()` and reject the rest [V](https://neodyme.io/en/blog/token-2022/) [V](https://blog.offside.io/p/token-2022-security-best-practices-part-2). Anchor 1.2.2 adds extension validation on `init_if_needed` [V]. MUTAV's BRS-only reserve should hard-pin the mint and token program [R].
5. **Sysvars and instruction introspection.** Use `Sysvar<>`/`Clock::get()`, never an unchecked sysvar account. Use relative introspection indices [V](https://secure-contracts.com/not-so-smart-contracts/solana/index.html).
6. **Account lifecycle.** Closing or reinitializing must not bypass restrictions [V]. Anchor rejects all-zero discriminators (1.2.0) and close-into-self (1.2.2) [V]. SIMD-0432 (Review) would make closed program addresses reusable unless tombstoned [V].
7. **Oracles and NAV.** Enforce your own freshness check (Pyth's `verifyUpdate` "does not check the update's age"). Pause on a high confidence-to-price ratio. Apply the same checks on every path, including withdrawals and claims [V](https://docs.pyth.network/price-feeds/core/best-practices) [V]. MUTAV's `nav_bounds` are the right shape; the protocol admin's ability to change oracle or bounds is the Drift vector [R].
8. **Durable nonces, pre-signing and governance (Drift, Apr 2026).** Drift's council was Squads 2-of-5 with **zero time lock**. Pre-signed nonce transactions ran `UpdateAdmin`, listed a fake collateral, switched the oracle, relaxed withdrawal limits, and drained the protocol in 31 withdrawals over about 12 minutes [V-sec](https://blocksec.com/blog/drift-protocol-incident-multisig-governance-compromise-via-durable-nonce-exploitation). The Foundation is **deprecating durable nonces** in favour of on-chain offline-signer programs (Anza Programmatic Signer, Blueshift Vector), with removal about 6 months after a replacement is ready. It notes nonce handling "has caused outages, emergency patches, and bug bounty payouts" [V](https://solana.com/upgrades/durable-nonce-deprecation). Related SIMDs: 0602 and 0610 (nonce hardening, Review). Controls: a time lock on *every* protocol-admin path, including oracle, collateral, caps and protocol-admin handover; a threshold above 2; signers who decode before they sign; watching for durable nonces on member keys. MUTAV has most of these; its devnet multisigs are 2-of-2, with hardware-wallet keys replacing the devnet wallets before real money ([roles and trust](../architecture/roles-and-trust.md)).
9. **Upgrade authority.** Who holds it, its time lock, whether the audited commit equals the deployed hash, and whether `--final` is ever used. Anchor's unreleased fix stops `--final` from moving the authority [V].
10. **Runtime ABI changes.** SIMD-0219 (stricter ABI; Review) turns silent out-of-bounds account-data access and CPI `AccountInfo` aliasing into errors. Run tests on a LiteSVM / Agave version with the feature active before mainnet [V]/[R].

---

## Recommended stack for MUTAV

| Tool | What for | When | Setup effort |
|---|---|---|---|
| **Anchor 1.2.2** (from 1.2.0) | Picks up the 1.2.1/1.2.2 security fixes (Token-2022 `init_if_needed`, close-into-self, owner-change data guard, macro hygiene) | Now, before the internal audit | Low (bump plus a test run) |
| `cargo clippy --all-targets -- -D warnings` + `clippy::arithmetic_side_effects` on the program crate | Basic Rust hygiene, unchecked math | CI on every PR | Low |
| `cargo audit` + `cargo deny` (advisories, bans, sources, licenses) | Rust supply chain | CI on every PR plus a nightly advisory run | Low |
| `bun audit` on `clients/js` and `app` | JS supply chain | CI | Low |
| **Radar** (`radar-action`) | Solana/Anchor pattern rules; add custom rules for MUTAV's own invariants | CI, advisory | Low |
| Sec3 X-Ray (Docker) + cargo-geiger | Second static pass; `unsafe` inventory | Once per internal audit and before the external one | Low–Medium (may not parse Anchor 1.x) |
| LiteSVM + proptest (existing) | Unit, integration and property tests; PoC format for bounty triage | CI | Done |
| **Crucible** | Stateful invariant fuzzing over instruction sequences (claims, queues, caps, pause/role flows) | Internal audit, then nightly or weekly; long run before the audit | Medium (source install, harness per invariant) |
| **Mollusk** CU bencher | CU headroom per instruction; regression guard | CI (report only) | Low |
| **Surfpool** | Mainnet-fork tests with real BRS, Squads v4 and token programs; time travel for deadlines | Pre-audit and before each upgrade | Medium |
| cargo-mutants (on pure math modules) | Measure test strength on host-side unit tests | Internal audit | Low–Medium |
| **Kani** | Prove no panic or overflow, plus math properties (coverage ratio, caps, rounding) | Pre-audit | Medium |
| Certora Prover + `cvlr-solana` 0.6 | 2–3 headline invariants on the real program | Optional pre-audit, or post-audit for the next version | High |
| `solana-verify` 0.5.2 → **toolchain 4.3.0 + `--arch v3`** | Reproducible build, sBPFv3 readiness, OtterSec registry | Release pipeline, before mainnet | Low–Medium |
| OtterSec `/status` check in the governance watch | Detect an unverified or changed deployed hash | Post-deploy, continuous | Low |
| `security_txt!` + Program Metadata `security` and `idl` PDAs | Researcher contact, published IDL, audit links | Before mainnet | Low |
| Riverguard (Neodyme), Range / Hypernative (free) | Attack simulation on the deployed program; multisig and program alerting | After devnet / mainnet deploy | Low |
| STRIDE self-assessment (8 pillars, 40 controls) | Opsec, governance and monitoring gaps that a code audit misses | Before mainnet; formal request once TVL justifies it | Medium |
| Immunefi (or equivalent) bounty | Continuous review after launch | Post-audit, at mainnet | Medium (policy, KYC, funding) |
| SIRN membership | Incident response | At mainnet | Low |

## Pre-external-audit checklist

**Code and build**
- [ ] Anchor bumped to 1.2.2; all tests green; `readelf` shows `Flags: 0x3` (sBPFv3) using the 4.3.0 toolchain.
- [ ] Commit frozen and tagged; `solana-verify build` hash recorded; scope list (programs, files, out-of-scope black boxes such as Squads, SPL and the BRS mint) written down.
- [ ] Dead code, unused instructions and feature flags removed; `UncheckedAccount` and `remaining_accounts` uses each justified in a `/// CHECK`.
- [ ] Clippy (`-D warnings`), `cargo audit`, `cargo deny` and `bun audit` clean, or triaged with written reasons.
- [ ] Radar, X-Ray and cargo-geiger output triaged and attached.

**Tests**
- [ ] Line and branch coverage measured (e.g. `cargo llvm-cov` on host tests) and reported; Trail of Bits suggests >80%.
- [ ] A negative test for every account constraint (wrong owner, wrong signer, wrong PDA, wrong mint or token program, duplicate account).
- [ ] Crucible harness covering the core invariants, with a long run's coverage report attached.
- [ ] Kani proofs for the math modules; mutation score on those modules.
- [ ] Surfpool mainnet-fork scenario: deposit → guarantee → claim → pay → redemption, with real BRS and Squads.

**Documentation package** (the existing `docs/security/` covers most of this; check it's current)
- [ ] Architecture, flowcharts, glossary, user stories.
- [ ] Authorization matrix per instruction: who can call it, which time lock applies, what it can change.
- [ ] Invariants list (`invariants.md`), each mapped to a test, fuzz property or proof.
- [ ] Threat model, including governance, durable nonce and pre-signing risk, oracle and NAV manipulation by the protocol admin, upgrade authority, and operator compromise.
- [ ] Token assumptions: BRS-only, classic SPL or Token-2022, and which extensions are rejected.
- [ ] Known limitations and accepted risks; previous internal review reports (`docs/reviews/`).
- [ ] Deployment and upgrade runbook: buffer, hash confirmation, Squads, `export-pda-tx`, remote verify.
- [ ] A 20–30 minute walkthrough video (Ackee suggests one).

**Process**
- [ ] Quotes from 2–3 firms against the same frozen commit and scope; a fix-review pass budgeted; dates leave about 2 weeks before the audit for prep.
- [ ] Areta subsidy application filed (the window closes on the 7th of each month, per press) [V-sec].
- [ ] Plan for after the audit: fix-review commit = deployed commit; `AUDIT_STATUS.md` with baseline, fix-verified and unaudited delta; `security_txt` `auditors` field updated; bounty live at launch.

## Candidate external audit firms (no recommendation)

| Firm | Official link | Note |
|---|---|---|
| OtterSec | https://osec.io · https://github.com/otter-sec | Runs the verified-builds API; SIRN founding member [V] |
| Neodyme | https://neodyme.io · reports https://neodyme.io/en/reports/ | Riverguard; SIRN; Token-2022 audit [V] |
| Zellic | https://www.zellic.io | Token-2022 review; Areta subsidy auditor [V] |
| Sec3 | https://sec3.dev | X-Ray; annual Solana security review [V] |
| Offside Labs | https://offside.io | Token-2022 best-practice series [V] |
| Ackee Blockchain (ack3) | https://ackee.xyz | Trident authors; site now redirects to ack3.ai [V] |
| Halborn | https://www.halborn.com · https://www.halborn.com/audits | Areta subsidy auditor [V] |
| Trail of Bits | https://trailofbits.com | Audited Anza Token-2022 confidential transfers (Jan 2026) [V-sec] |
| Certora | https://www.certora.com | Formal verification (Certora Prover, CVLR); Areta subsidy auditor [V] |
| Accretion | https://accretion.xyz · https://github.com/accretion-xyz/audit-reports | 35 public Solana reports 2025–26, Anchor and Pinocchio [V] |
| Asymmetric Research | https://asymmetric.com · https://stride.asymmetric.re | Runs STRIDE; Crucible authors; SIRN [V] |
| Competitive platforms | https://code4rena.com · https://cantina.xyz · https://sherlock.xyz | Contest after a private audit [V] |

---

*Gaps:* Drift's own final post-mortem was not found; Drift facts rest on secondary sources. The full text of Sherlock's preparation checklist and per-firm intake forms was not available. Sec3 X-Ray and Radar compatibility with Anchor 1.2 was not tested hands-on. Immunefi tiers for Raydium, GMTrade and DAWN come from search snippets.
