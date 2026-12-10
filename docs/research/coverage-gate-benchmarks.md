# Coverage-gated reserves: Ensuro already gates issuance; MUTAV adds proof

*Research date: 2026-12-05. Compared against `main` at d196e12 (with `adjust_cover`, ADR 0032). The deployed devnet program, `v1.0.0-devnet` (833c114), predates `adjust_cover`. Compute and cost figures below are estimates, not measurements.*

A reserve that refuses new guarantees unless its assets cover a required amount, checkable from chain data, **is not new on blockchains, but we found no production example on Solana**. Ensuro, a Bermuda-licensed reinsurer on Ethereum and Polygon, has done it since v1: a policy is never created if locking its capital requirement would exceed its capital providers' capacity. Etherisc GIF locks collateral per policy against an underwriter bundle, and Chainlink Secure Mint reverts any mint that would push supply above an attested reserve. Nexus Mutual, often cited as the model, does **not** gate new cover on its Minimum Capital Requirement (MCR): cover is gated by staking-pool capacity, and MCR only gates capital leaving through redemptions. On Solana, the real-world-risk peers (OnRe, SurancePlus) keep risk capital off-chain and attest to it; OnRe's only on-chain gate is a token supply cap.

MUTAV's program-level gate is therefore the first of its kind we found on Solana and the first for rental guarantees on any chain, and several of its choices are ahead of Ensuro. Two limits frame that claim. The program gate runs only on devnet: mainnet phase 1 is a Squads vault whose capacity check lives in mutav-app. And the cheapest improvements still missing are ones the benchmarks already ship.

## Where each benchmark's gate sits

In Nexus V3, desired MCR is total active cover ÷ 4.8, smoothed toward that target by at most 5% a day ([Pool.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/capital/Pool.sol); [Nexus docs: MCR](https://docs.nexusmutual.io/protocol/capital-pool/mcr)). MCR blocks only redemptions: `if (context.capital - ethOut < context.mcr) revert NoSwapsInBufferZone()` in the RAMM ([Ramm.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/capital/Ramm.sol)). Cover purchases are gated by each staking pool's capacity, `trancheStake × 2.0 × (1 − capacityReductionRatio) × targetWeight`, and revert with `InsufficientCoverAmountAllocated` ([StakingPool.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/staking/StakingPool.sol); [Cover.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/cover/Cover.sol)). Nexus's issuance gate is about staked NXM, a first-loss layer, not the capital pool that pays claims.

**Ensuro is the closest structural match.** Each policy's requirement is `payout × collRatio`, split into pure premium, a junior lock and a senior lock. Creating a policy calls `lockScr` on each eToken, which reverts `NotEnoughScrFunds` unless `scr + new ≤ min(totalSupply − pendingWithdrawals, totalSupply × maxUtilizationRate)` ([EToken.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/EToken.sol); [Policy lifecycle](https://docs.ensuro.co/protocol/policy-lifecycle/)). A second limit caps each risk module's payout exposure, and `setExposureLimit` cannot go below current exposure ([PolicyPool.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/PolicyPool.sol)). Like MUTAV it is fractional: `collRatio` is "usually … VAR99.5% / VAR100" ([Risk management](https://docs.ensuro.co/general/risk-management/)). It backs travel, cargo and crop risk, not credit or rental guarantees.

| Benchmark | Chain | What is gated, and by what | Issuance gate on-chain? |
|---|---|---|---|
| **Ensuro** | Ethereum, Polygon | New policy: locked SCR + new ≤ eToken capacity; per-module exposure ≤ limit | **Yes** |
| **Etherisc GIF** | Ethereum | New policy: collateral locked in a bundle; capacity = capital − locked capital | **Yes** (riskpool-level caps unverified) |
| **Nexus Mutual** | Ethereum | New cover: staking-pool capacity. MCR gates only redemptions and liquidity injection | **Yes, by stake; not by MCR** |
| **Chainlink Secure Mint** | EVM issuers | New mint: supply + mint ≤ Proof of Reserve feed | **Yes**, reserve leg self-reported |
| **Liquity v2** | Ethereum | New debt blocked while the branch is below its critical ratio (Safety Mode) | **Yes** (debt, not guarantees) |
| **Maker/Sky DC-IAM** | Ethereum | Debt ceiling raises rate-limited by `line`/`gap`/`ttl` | Throttle, not a capital test |
| **Aave Umbrella** | Ethereum | Stake slashed for realised bad debt | No (loss backstop) |
| **Sherlock** | Ethereum | 50%-of-pool target per protocol; cover reduced if TVL < 150% of cover | No on-chain gate found |
| **OnRe ONyc** | Solana | Token mint: max supply; reserve attested monthly | **No** (supply cap only) |
| **Re reUSD** | Ethereum and others | Share price set by an admin call; no reserve feed consumed | No |
| **SurancePlus** | Solana | Fully collateralised layers, off-chain | No |

The "none on Solana" finding rests on a limited search; Sui, Aptos and Cardano returned nothing, which is not proof of absence. Sherlock's 150% rule comes from an unofficial document, so whether a contract enforces it is unclear.

## The novelty claim, as MUTAV states it

> No production Solana program we found gates new guarantees on a reserve it holds itself: OnRe caps token supply and attests its reserve monthly off-chain. The pattern does exist on Ethereum (Ensuro reverts a policy when locked capital would exceed its capital providers' capacity; Etherisc GIF locks collateral per policy), so there is audited prior art to read, but none on Solana, none for rental guarantees, and none that holds filed claims in full on top of the ratio while never gating a claim payment. MUTAV's gate runs in the program on devnet only; on mainnet phase 1 it is enforced by mutav-app over a Squads vault. The coverage arithmetic deserves the same audit weight as the claim-payment path, because Nexus's and Ensuro's own audit findings landed on exactly these lock-and-release paths.

## Where MUTAV matches or leads

MUTAV's rule is `coverage_required = max(⌈c × remaining_cover_total⌉, provisions + min(stress_buffer, remaining_cover_total − provisions))`, with `0.10 ≤ c ≤ 1.0`, compared against `stable_assets` (`programs/mutav/src/coverage.rs`; [Coverage model](../reserve-framework/coverage-model.md)). `register_guarantee` and `adjust_cover` refuse with `InsufficientFreeCapital` unless the post-state requirement fits.

| Mechanism | Benchmark that has it | MUTAV |
|---|---|---|
| O(1) aggregate, post-condition issuance gate | Ensuro, GIF, Secure Mint | **Has it** (`register_guarantee`, `adjust_cover`) |
| Claims never gated by capital | none fully; Ensuro reverts a claim payment when its pools are short (`CannotBeBorrowed`) and refuses payouts after expiry | **Ahead** (`pay_claim`: no coverage, mode or pause check) |
| Worsen-blocked, improve-allowed breach mode | Liquity v2 Safety Mode | **Has it** (`MODE_UNDER_COVERED`) |
| Exit gate leaves required capital in place | Nexus buffer zone, Ensuro `liquidityRequirement` | **Has it** (`fulfil_redeems`) |
| Live requirement, recomputed on payout | Nexus `_updateMCR(true)` after every payout | **Has it** (one helper after `file_claim`, `pay_claim`, `close_guarantee`, `set_config`; ADR 0029) |
| Filed claims held in full on top of the ratio | none found | **Ahead** (claims term) |
| Floor tied to liabilities | Nexus's fixed floor of 162,424.73 ETH kept redemptions locked from Dec 2020 to Nov 2023 | **Ahead** (`min(stress_buffer, unprovisioned)`) |
| One published required-coverage figure, reserve held by the program | Ensuro sums components; OnRe and Re attest | **Ahead on devnet**; not on mainnet phase 1 |

## Ten mechanisms worth adopting, ranked

"Pre-audit" means it should land with the account-layout work (ADRs 0033, 0035, 0036), because adding fields after mainnet `initialize` breaks frozen layouts. Gaps that are audit findings are tracked in [reviews and audits](../security/reviews-and-audits.md).

| # | Mechanism | Who does it | What it adds | Rough cost | When |
|---|---|---|---|---|---|
| 1 | **Issuance rate limit**: new cover per rolling window ≤ cap | Maker DC-IAM; Quantstamp asked Ensuro for epoch-based growth limits (ENSR-3) | Bounds registrations from the operator key the way the 31-day cap bounds claim payments | Specified as PC-43 (TBD) with room in `Caps._reserved`; reuses the `roll_claim_window` logic, but a second 31-day `u64` ring (248 bytes) does not fit `VaultState._reserved` (224), so the window needs a coarser shape; < 1k CU | Pre-audit |
| 2 | **Protocol-admin-approved `withdraw_filing`** that releases a provision | Ensuro v3 `cancelPolicy` / `replacePolicy`; Nexus denied claims return cover | A reverse gear for a filing that should not exist; today a provision can only rise | 1 protocol-admin instruction reusing `approve_claim`'s exact-amount and `expected_revision` checks | Pre-audit |
| 3 | **Per-agency exposure cap** on `AgencyBook` | Ensuro per-module exposure limit; Sherlock 50%-of-pool target | Stops one agency's book consuming the whole reserve; may be set below current exposure to stop new guarantees for that agency | 1 `u64` in the proposed `AgencyBook` (ADR 0036, proposed); 1 compare in two instructions; 1 setter | Pre-audit (field; 0 = off) |
| 4 | **Asymmetric protocol-admin changes**: tighten now, loosen after a delay with veto | Ensuro v2 role levels; Aave and Symbiotic veto windows | An in-program delay, on top of the Squads time lock, on lowering `c`, raising caps or `max_tvl`, zeroing the stress buffer | Reuses the `adjust_cover` pending / finalize / cancel pattern | Pre-audit (layout) |
| 5 | **Cumulative outflow and NAV circuit breaker** | Nexus RAMM cumulative release counters | A NAV-move guard that cannot be walked past its bound in steps | 2 counters + window start in `VaultState`; already a planned first-upgrade item | Pre-audit |
| 6 | **Minimum share floor** at `initialize` | Aave Umbrella minimum assets; Ensuro scale floor | Protects inflows and `refresh` from a tiny share supply | Mint a locked minimum to a program PDA; no new account | Pre-audit |
| 7 | **Edit-path invariant tests**: Σ guarantees = `VaultState` = Σ books after every edit | Nexus: one of iosiro's six V2 High findings (5.5.3) was capacity not released on cover edit | Existing property tests already hold the total over register, file, pay, adjust and close; they close only as released, so `CLOSE_VOID` (and `AgencyBook` sums once ADR 0036 lands) still need random sequences | Property tests only, no on-chain cost | Pre-audit |
| 8 | **Published verification recipe**: the accounts the gate reads, plus a script | Lesson from Re: claimed attestations not consumed by its contracts | The SDK already recomputes coverage (`fetchReserve`); what is missing is a packaged script that also sums the guarantees against `VaultState` and checks the reserve token account | A read-only script | Before mainnet copy |
| 9 | **Booked backstop** with no fee take | Aave Umbrella deficit offset; Nexus stake burn | A backstop booked as such, not taxed as a guarantee fee | `BACKSTOP` inflow kind + counter (Wave 2, ADR 0024) | Before outside capital |
| 10 | **Queued exits count against issuance; mark before move** | Ensuro pending withdrawals reduce lockable funds; ENSR-1/ENSR-4 fixes | No issuance against capital about to leave (today redemptions fill only from free capital, by design); no stale marks once a priced asset arrives | 1 counter; in-instruction revaluation with adapters (ADR 0027) | Later |

Items 1 and 2 rank first because they close attacks rather than add features. The operator key is capped on the claim side but not on the issuance side, and the spec already reserves it as PC-43; the tested claim window gives the logic, and only the state layout is new design. Item 3 depends on timing: reserving the field in `AgencyBook` now costs 8 bytes; adding it after mainnet means a new account per agency.

> **Since this research:** six of the ten items are decided and built in the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), draft, not merged) as ADR 0038. Item 1: a new-cover budget of R$1.35M per 31 days, kept in a 31-day ring of whole reserve-mint units ([#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159)). Item 2: `withdraw_filing`, signed by the protocol admin ([#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106)). Item 3: `exposure_limit` on `AgencyBook`, starting at 0 (off) ([#160](https://github.com/mutav-finance/mutav-protocol-solana/issues/160)). Item 4: a tightening takes effect at once and a loosening waits a config delay of 48 h (floor 24 h) with a veto ([#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108)); `promote_reserve`, `activate_product`, `set_allowlist_root` and `unpause` still take effect at once by design, and the governance watch alerts on each. Item 6: `init_reserve` mints 10 shares (10 BRS at par) into an account no instruction can move, and inflows other than a `BACKSTOP` booking are refused until shares beyond those 10 are held or claimable. Item 9: `book_unsolicited` with the `BACKSTOP` kind, part of the full [ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md) set ([#163](https://github.com/mutav-finance/mutav-protocol-solana/issues/163)).

## Six mechanisms MUTAV does not adopt

- **Smoothing the issuance requirement** (Nexus MCR). Safe for Nexus only because MCR does not gate issuance; on `register_guarantee` it would let a burst of new cover outrun the reserve.
- **Reducing cover in force** (Sherlock). A fiança carries fixed contractual cover; MUTAV halts new business and never cuts an issued guarantee. `adjust_cover` is increase-only (ADR 0032).
- **Tranches, internal loans and rebasing share accounting** (Ensuro). They price seniority for outside capital, which the pilot reserve does not have; Ensuro's ENSR-2 shows their cost.
- **Refusing a claim payment when capital is short** (Ensuro). Within its caps `pay_claim` is never refused, with MUTAV Brasil as fiador behind the reserve.
- **Expiry buckets and stake tranches** (Nexus). A rental guarantee has no on-chain expiry; `close_guarantee` and closable records fit.
- **A separate haircut on a single reserve asset.** With BRS alone, `stable_assets × (1 − h) ≥ c × L` is `stable_assets ≥ c/(1 − h) × L`: a higher `c`. Per-asset haircuts come with a second asset (ADR 0027).

## The gap outside the program

On mainnet, phase 1 is a Squads vault holding BRS, with guarantees activated on compliance approval plus a capacity check in mutav-app. Nothing on-chain stops an issuance beyond capacity or a withdrawal from the vault. In benchmark terms phase 1 sits with OnRe and Re (attested or app-enforced), not with Ensuro or GIF (contract-enforced). ADR 0036's proposed daily merkle-sum posting is MUTAV's analogue of a Proof of Reserve feed and adds per-agency inclusion proofs, but it does not prove completeness. Every public sentence about the gate should name the phase.

## Conclusion

"Is a coverage-gated reserve new?" has a clear answer: new on Solana and for rental guarantees, not new on blockchains. Ensuro's existence is useful: its audit findings (ENSR-1 stale marks, ENSR-3 unbounded growth) and Nexus's release-on-edit highs are a ready checklist for MUTAV's external audit. The more useful question is where the gate can be bypassed, and the high-ranked items answer it: rate-limit issuance, cap one agency, delay loosening, reverse fake filings, and harden the share-supply and NAV-guard edges.

## Sources

Ensuro: [EToken.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/EToken.sol) · [PolicyPool.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/PolicyPool.sol) · [Policy.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/Policy.sol) · [PremiumsAccount.sol](https://github.com/ensuro/ensuro/blob/88a64d3f4bed8db3afe345362ae311c318a4ffb8/contracts/PremiumsAccount.sol) · [Policy lifecycle](https://docs.ensuro.co/protocol/policy-lifecycle/) · [Risk management](https://docs.ensuro.co/general/risk-management/) · [Pools overview](https://docs.ensuro.co/liquidity-providers/ensuros-pools-overview/) · [Quantstamp v3 report](https://github.com/ensuro/ensuro/blob/main/audits/Quantstamp-Ensuro-v3-Final-Report-2025-12-17.pdf) · [Bermuda licence](https://www.bermudareinsurancemagazine.com/ils/ensuro-wins-bermuda-licenses-7515)

Nexus Mutual: [Pool.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/capital/Pool.sol) · [Ramm.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/capital/Ramm.sol) · [StakingPool.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/staking/StakingPool.sol) · [Cover.sol](https://github.com/NexusMutual/smart-contracts/blob/master/contracts/modules/cover/Cover.sol) · [Docs: MCR](https://docs.nexusmutual.io/protocol/capital-pool/mcr) · [Docs: capitalisation history](https://docs.nexusmutual.io/protocol/nxm-token/history-capitalisation-controls) · [Docs: audits](https://docs.nexusmutual.io/resources/audits-and-security) · [iosiro V2 audit](https://gist.github.com/iosiro-security/9ab387c0f43fddfc50e3a66802d2f4f7) · [Maple loss (The Block)](https://www.theblock.co/post/192230/nexus-mutual-moves-to-divest-expects-3-million-loss-with-maple-finance)

Others: [Etherisc GIF API](https://docs.etherisc.com/contracts/api/modules) · [Chainlink Secure Mint](https://chain.link/blog/secure-mint) · [Liquity v2 Safety Mode](https://www.liquity.org/blog/liquity-v2-safety-mode) · [MIP27](https://mips-ipfs.makerdao.com/MIP27/mip27.md) · [Aave Umbrella](https://aave.com/docs/developers/umbrella) · [Sherlock docs](https://docs.sherlock.xyz/coverage/staking-apy/overview) · [OnRe system integrity](https://docs.onre.finance/technical-resources/security-and-verification/system-integrity-overview) · [Yearn on reUSD](https://curation.yearn.fi/report/re-reusd/) · [SurancePlus (Insurance Business)](https://www.insurancebusinessmag.com/reinsurance/news/breaking-news/suranceplus-beats-targets-on-tokenized-reinsurance-579415.aspx) · [Attestation limits (Spark)](https://www.spark.money/research/stablecoin-real-time-attestation-chainlink)
