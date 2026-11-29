# Rent adjustment and guarantee cover

> **Research date:** 2026-11-28 to 2026-11-29. Input to [ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md) (proposed). Not legal advice: every legal point below goes to counsel before mainnet.

Residential rents are adjusted periodically by an index. A MUTAV guarantee's cover is two absolute amounts fixed at registration (ADR 0006): `default_cover` (≈3× rent) and `exit_cover` (≈6× rent). If the cover never moves, a guarantee covers fewer months of rent every year, and `coverage_required` understates the liability MUTAV means to carry. This page asks:

1. How does the yearly rent adjustment work in Brazil, by law, by contract and in practice?
2. How do other guarantees (fiador, seguro-fiança, garantidoras, títulos, caução) follow it?
3. How do other countries index rent, and how do their guarantee products follow it?
4. What should the program do, and who (operator, protocol admin) is responsible for each part?

Evidence tags: **[V]** primary or secondary text read during this research; **[M]** from the researchers' knowledge, not checked against a source here; **[inference]** reasoning, stated.

## Summary

- **Market standard: cover follows the lease's own index and timing.** Rent-guarantee products in Brazil follow the lease's index and periodicity (SUSEP Circ. 587/2019 art. 16, replaced by 671/2022) [V]. A fiador answers for indexation the lease already provides for, but not for a negotiated raise above it (Súmula 214) [M]. Fixed-amount guarantees (título de capitalização, caução) do not follow the rent [V].
- **The year runs from the contract's start, not from the last adjustment.** An index clause applies at most once every 12 months, counted from the contract's base date (Lei 10.192/2001 art. 2 §1) [M]. A late adjustment does not move the next anniversary.
- **A change reported after a claim has started is not taken.** Porto Seguro and Chubb refuse it [V]; TheGuarantors refuses renewal to a tenant with a claim or arrears [V].
- **Abroad, the same shape with different numbers.** Most markets adjust yearly on the anniversary. Argentina now adjusts every 3–4 months [M]. Germany counts 12 months from the last change [V]. France gives the landlord one year to claim a revision, with no back-dating [M]. US residential leases change rent only at renewal, where guarantee products re-underwrite [V].
- **Design.** The operator raises the cover inside a window after each anniversary, capped by an inflation figure the protocol admin posts; increase only; refused once a claim is open or paid; coverage-gated. Open decisions are listed in [§7](#7-open-decisions).

## 1. Brazil: law and contract

- **Freedom and indexation.** Lei 8.245/91 **art. 17**: the rent is agreed freely; foreign currency, exchange rate and minimum wage are barred as indexes [M]. **Art. 18**: the parties may agree a new rent and add or change the adjustment clause [M].
- **Periodicity.** Lei 10.192/2001 **art. 2 §1**: an index clause with a period under one year is void [M]. The standard clause reads "reajustado a cada período de 12 meses, contados da data de início, pelo índice acumulado dos 12 meses anteriores" [M].
- **Market review.** **Art. 19**: after 3 years without agreement, either party may sue to bring the rent to market value (ação revisional) [M]. **Art. 69**: a rent set in a revisional action is owed from the citação [M].
- **Who acts.** The landlord or agency applies the clause and notifies the tenant; no court is needed [M]. Rent is usually paid in arrears, so the anniversary month's rent is billed the following month at the new value [inference].
- **Indexes.** IGP-M and IPCA dominate, with IVAR as an option. QuintoAndar made IPCA its default in November 2020; IGP-M is still allowed [V]. By 2021 more than a third of its contracts used IPCA [V]. IGP-M peaked at about 37% over 12 months in May 2021 [M] and ended 2025 at −1.05% [V].
- **Negative index.** Many contracts say "positive variation only". Where the clause is silent, rents may fall [V]. STJ case law on deflation in monetary correction is about debts in general; whether it binds leases is uncertain [M].
- **Late or missed adjustments.** A landlord who forgets may usually still charge it later. A long silence can count as giving the right up (*supressio*), but that is not automatic [M].

## 2. Brazil: how guarantees follow the rent

| Guarantee | Follows the rent? | Detail |
|---|---|---|
| **Fiador** (CC 818 ff.) | Yes, for indexation in the lease | Súmula 214: not bound by amendments made without consent [M]. Contractual indexation is not an amendment. A negotiated raise above the index (art. 18) needs consent [M]. Art. 39 and Súmula 656: the guarantee lasts until the keys are returned; the fiador may leave on notice (CC 835) [V] |
| **Seguro-fiança** | Yes, by the lease's index and periodicity | Circ. 587 art. 16: the index and timing must be the lease's; art. 17 §1: changes the lease provides for are followed by endorsement; §2: later changes need acceptance; §3: how the price is recalculated is set in the conditions [V]. 671/2022 replaced 587; whether its articles are unchanged was not checked |
| Porto Seguro (Aug 2023 conditions) | Yes | Increases the lease provides for are priced in at signing and covered without endorsement (4.1.2–4.1.3). Limits are updated by the lease index when a claim is anticipated (4.1.6). Other changes are covered only if reported before the claim, with the price difference paid and written acceptance (4.1.4). Repricing when the index exceeds 10% (7.4 e). An unreported lease change loses the right to payment (7.1) [V] |
| Chubb (from 12/12/2025) | Yes | Limits follow changes the lease provides for, by endorsement (11.1.2); later changes need a request and acceptance (11.1.3); the beneficiary must report new rents or clauses (17.1 l) [V] |
| **Loft / CredPago** | Yes, by report | The maximum is a multiple of the rental package (8.1). At each renewal the package and the fee are updated (11.2); the agency reports the new values, or Loft applies the higher of IGP-M and IPCA. Values may not change without Loft's authorisation (4.6) [V] |
| **Título de capitalização** | No | A fixed amount, usually 6–12 rents; only the redemption is corrected, usually by TR [V, weak source] |
| **Caução** | No | At most 3 rents; cash goes into poupança, and the yield is the tenant's (art. 38) [M] |

No product read lowers its limit automatically when the rent falls. Payment is still capped by the debt actually owed [inference].

## 3. Other countries

### Rent indexation

| Country | How often, counted from | Index and caps | Late or missed adjustment |
|---|---|---|---|
| **Argentina** | Ley 27.551 (2020) forced yearly ICL indexation from the start. DNU 70/2023 repealed it, freeing index and frequency; old contracts keep the ICL [V]. Leases now commonly adjust every 3–4 months [M] | ICL, IPC | Per contract |
| **US, residential** | Rent is usually fixed for a 12-month lease and changes at **renewal**, through a new lease [M] | NYC rent-stabilized: a yearly % for 1- or 2-year renewals (Rent Guidelines Board) [M]. Statewide caps in California (5% + CPI, max 10%), Oregon and Washington [M] | Not applicable |
| **US, commercial** | CPI escalator on each anniversary [M] | CPI | Per contract |
| **Germany** | Indexmiete (§557b BGB): **at least 12 months since the last change** [V]; it takes effect from the second month after the written notice [M]. Staffelmiete (§557a): steps fixed at signing [V] | The consumer price index; the §558 cap (20%, 15% in tight markets) does not apply to index rents [V]; a 3.5% yearly cap is in draft, not confirmed as passed [V] | Going forward only, from the notice [M] |
| **France** | IRL revision on the anniversary or the date in the lease [V] | IRL; 3.5% "bouclier" cap from 2022 to Q1 2024; Q2 2024 +3.26% uncapped [V] | Since loi ALUR 2014: one year to claim, applies from the request, no back-dating [M] |
| **Spain** | Yearly on the anniversary [V] | Capped at 2% (2022–23) and 3% (2024); since 2025 IRAV is the ceiling when the agreed CPI is higher [V] | Per contract |
| **Portugal** | Yearly, at least one year after the start; 30 days' notice [V/M] | Government coefficient: capped at 2% in 2023 (vs 5.43%), 6.94% uncapped in 2024 [V] | Optional; the landlord may skip it [V] |
| **Netherlands** | Yearly | Free sector: inflation +1% (or wages +1% if lower): 5.5% in 2024, 4.1% in 2025, 4.4% in 2026 [V] | Per contract |
| **UK** | No statutory index; England has no cap [V] | n/a | A rent increase can void a guarantor agreement unless the agreement covers it [V] |
| **Chile** | Rent in UF, indexed daily [M] | UF | Does not arise |
| **Mexico** | Yearly on the anniversary [M] | INPC | Per contract |

### Guarantee products abroad

| Product | How cover follows the rent |
|---|---|
| **Visale** (France, state guarantee) | Covers the rent as written in the lease, including its revision [V, secondary]. Monthly ceilings from January 2026: €1,940 Île-de-France, €1,575 / €1,365 elsewhere; new leases covered for the first 3 years [V] |
| **GLI** (France, unpaid-rent cover) | Absolute per-claim ceilings, typically €70–96k or 30 months, at 2–3.3% of rent [V]; indexation runs inside the ceiling [M] |
| **Seguro de impago** (Spain) | Typically 12 rents with a monthly cap (e.g. €3,000) or a total cap (e.g. €7,200) [V]. ARAG's commercial conditions say yearly revaluation does not raise the limits [V] |
| **Mietkautionsbürgschaft** (Germany) | Sized at 3 months' cold rent (§551), up to about €50k, at about 4.4% a year [V]; no automatic top-up found [M]. A third-party Bürgschaft may exceed 3 months (BGH VIII ZR 379/12) [V] |
| **TheGuarantors** (US) | One guarantee per lease term; each renewal is re-underwritten; tenants with a claim, a balance or more than 2 months of arrears are refused renewal [V] |
| **Rhino** (US) | The landlord picks the amount (up to 6× rent); it renews automatically [V] |
| **Housing Hand** (UK) | Each new tenancy needs a new agreement, and the fee is recalculated on the new rent [V] |

### Guarantor consent elsewhere

- **France, art. 22-1 loi 89-462.** The deed must state the rent and its revision terms from the lease, plus the art. 2297 Code civil mention of the maximum amount, or it is void [V]. Indexed revision written into the lease is inside the guarantor's consent.
- **Germany, §767 BGB.** Agreements made after the guarantee that widen the debt do not bind the guarantor. A Höchstbetrag (maximum amount) does not cover later increases, even below the cap [V].
- **US, Restatement §§41, 48.** A material change such as a rent increase can discharge the guarantor (*Arlona*); advance consent in the guaranty waives that defence [V].

### What carries over

The pattern is the same wherever rent is indexed: an anchor date, a period, a window to apply the step, a cap per step, and a rule for a missed step. Four things vary:

- **The period:** yearly in most markets; 3–4 months in Argentina.
- **What the period counts from:** the contract start (Brazil, Spain, Portugal) or the last change (Germany).
- **The window:** where it starts (the anniversary, or a notice) and how long it lasts.
- **Catch-up:** whether a missed step can be applied later (Brazil roughly yes; France no back-dating).

US residential leases need no adjustment at all. A renewal is a new guarantee: `close_guarantee` and `register_guarantee` already cover it.

## 4. The design

### Decided by the founders (2026-11-28)

- The **cap** on each step is the higher of the IGP-M and IPCA 12-month variation. The **protocol admin** posts it (`caps.max_cover_adjust_bps`, `set_config`), and `0` means off.
- The **operator** signs each adjustment within the cap.
- **Increase only.** Rents rarely fall, and a payment is already capped by the debt owed.
- On the app side (2026-11-22): the agency reports the adjustment, and the rent and the guarantee fee change at the signed rate, nothing else.

### Built on `feat/adjust-cover` (ADR 0032)

`adjust_cover(id, { default_cover, exit_cover, refs_hash })`, signed by the operator. Each rule maps to a source:

| Rule | Source |
|---|---|
| Not paused, normal mode, reserve not frozen, not under-covered, and the coverage post-condition holds with the increase | Same gate as `register_guarantee` (an increase adds liability) |
| `ACTIVE`, no open claim, nothing paid on either leg | Porto 4.1.4, Chubb 11.1.3, TheGuarantors renewal rule: a change after a claim is not taken |
| Each leg: `old ≤ new ≤ ⌊old × (1 + cap)⌋`; the total rises | Circ. 587 art. 16 (the lease's index); Loft 11.2 |
| Total ≤ `caps.max_cover_per_guarantee` | Existing cap |
| Once a year | Lei 10.192 art. 2 §1 (to be re-anchored; see below) |
| `refs_hash` replaced with a commitment covering the adjustment notice | Data minimization (ADR 0019); auditable against the documents |

### Proposed changes from this research

1. **Anchor to the contract's anniversary, with a 30-day window** (founder input, 2026-11-29). The first adjustment may happen any time after registration, which covers leases taken over mid-term, and its date becomes the guarantee's anniversary. The lease start date stays off-chain. Each later adjustment is accepted only between anniversary + N years and 30 days after that, so a late adjustment never moves the next one. This replaces "once every 365 days since the last adjustment", which drifts (see the [design review](../reviews/2026-11-28-adjust-cover-design-review.md)).
2. **The operator may correct inside the same window,** bounded below by the cover before the adjustment and without moving the anniversary. This keeps the baseline's rule that every operator registry action is reversible by another operator action ([security baseline](../security/baseline.md)).
3. **Claims filed within 30 days of an adjustment need the admin's approval of the exact amount.** This guards against raising the cover just ahead of a claim the operator already knows is coming.
4. **The cap carries a valid-until date,** so a stale figure (a 2021-style 37%) cannot linger.
5. **Generalising beyond Brazil:** the period, window and catch-up rule become per-market settings when a second market launches. Argentina needs a period of about 90–120 days. US residential leases use close and register. See [§6](#6-one-reserve-per-country).

## 5. Responsibilities

The protocol admin looks after the reserve's health through ceilings and **never judges a single contract**. The operator holds the contract facts ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md), [security baseline](../security/baseline.md)).

| | **Operator** (hot key → KMS) | **Protocol admin** (Squads, time-locked) | **Pauser / guardians** (fast) |
|---|---|---|---|
| **Sets** | Each guarantee's new cover and `refs_hash`; the anniversary (at the first adjustment) | The index cap and its valid-until date; the per-guarantee cap; the coverage ratio; later the per-market period, window and catch-up rules | Nothing economic |
| **Fast** | Adjust inside the window; correct inside the same window, never below the pre-adjustment cover | none | Pause (stops all adjustments); revoke the operator |
| **Slow (time lock)** | none | Every cap and rule change; turning adjustments off | none |
| **Cannot** | Exceed the cap or the window; adjust with an open or paid claim, while paused, under-covered or without free capital; move an anniversary | Change a single guarantee's cover; act without its time lock | Raise anything |
| **Worst case if compromised** | One capped step per guarantee per window (Σ cover × cap at most). This uses up free capital; payments stay bounded by the claim caps and need approval within 30 days | A wrong cap: bounded by the 5,000 bps typo guard and expiry; visible during the time lock; the governance watch alerts on field 113 | A pause (denial of service only) |
| **Recovery** | Correct within the window; otherwise the next anniversary, or `close_guarantee(CLOSE_VOID)` if nothing was paid, then register again | A new `set_config`; an unrenewed cap expires | The admin unpauses; a new operator is handed over |

**Off-chain (mutav-app):** check the agency's reported rent against the lease's own index and anniversary before submitting. Route anything outside tolerance to staff review. Alert agencies before each anniversary so windows are rarely missed. A raise above the index (renegotiation, revisional action) is not an adjustment: it needs a signed addendum and underwriting.

## 6. One reserve per country

*Research on how production Solana programs configure one protocol for several contexts (markets, assets, regions) is in progress. It will be added here: the account hierarchy, which parameters sit at global, per-reserve and per-guarantee level, and the role split.*

Constraint known today: `VaultConfig` is seeded by `["config", reserve_mint]`, so the program holds one reserve per mint. A second country on the same mint would collide. Changing that seed is a migration once live, so the choice belongs before the external audit and mainnet.

## 7. Open decisions

| # | Question | Recommendation |
|---|---|---|
| A | A claim filed soon after an adjustment | Admin approval of the exact amount for 30 days |
| B | Missed window in Brazil | The step is lost (as in France); mutav-app alerts before each anniversary. Alternative: the next window may compound up to 2 years |
| C | Stale cap | Valid-until date on the cap |
| D | Correction | Operator, inside the window (proposed change 2) |
| E | Per-country reserves | Pending §6 |

## 8. For counsel

1. Does the guarantee contract need an explicit clause that the valor afiançado follows the lease's adjustment clause, so a raised cover is the contract's own term and not an addendum (CC 823, Súmula 214)?
2. May MUTAV, as a fiança onerosa, refuse to follow a negotiated raise above the index (art. 18) while still following the indexed adjustment?
3. Confirm the articles of SUSEP Circ. 671/2022 that replaced 587/2019 arts. 16–18, and whether they bear on a garantidora (not an insurer) at all.
4. Treatment of a missed adjustment (supressio) and of a revisional action outcome (art. 69, from the citação) for the guarantee.

## Sources

**Brazil**
- Lei 8.245/91: https://www.planalto.gov.br/ccivil_03/leis/l8245.htm
- Lei 10.192/2001: https://www.planalto.gov.br/ccivil_03/leis/leis_2001/l10192.htm
- Circular SUSEP 587/2019 (marked revoked by 671/2022): https://www.legisweb.com.br/legislacao/?id=378427
- Porto Seguro, Fiança Locatícia general conditions, Aug 2023: https://portoseguro.com.br/content/dam/documentos/condicoes_gerais/solucoes_para_alugar/fianca_locaticia/2023/CG-Fianca-Versao-julho.23.pdf
- Chubb, Fiança Locatícia general conditions, from 12/12/2025: https://www.chubb.com/content/dam/chubb-sites/chubb-com/br-pt/condicoes-gerais/riscos-financeiros/fianca-locaticia-processo-susep-15414-632334-2019-71-versao-a-partir-de-12-12-2025.pdf
- Loft, fiança terms for tenants: https://loft.com.br/institucional/fianca-aluguel/termos-e-condicoes-inquilino
- QuintoAndar on negative IGP-M: https://www.quintoandar.com.br/guias/?p=2453922
- QuintoAndar on its IPCA share: https://www.quintoandar.com.br/guias/?p=2409873
- QuintoAndar adopts IPCA (2020): https://istoedinheiro.com.br/quintoandar-adota-ipca-em-contratos-de-aluguel
- IGP-M in 2025: https://www.band.com.br/economia/noticias/igp-m-fecha-2025-em-queda-e-segura-preco-do-aluguel-202601221131
- IGP-M deflation and leases: https://www.migalhas.com.br/coluna/migalhas-edilicias/387554/o-igpm-a-deflacao-e-a-locacao
- Súmula 656 (STJ): https://stj.jus.br/docs_internet/revista/eletronica/stj-revista-sumulas-2023_49_capSumulas656.pdf
- Fiador liability after extension: https://www.migalhas.com.br/quentes/220488/fiador-responde-por-divida-de-locacao-prorrogada-se-houver-previsao-contratual
- Título de capitalização for rent: https://blog.icatuseguros.com.br/capitalizacao/titulo-de-capitalizacao-aluguel/

**Other countries**
- Visale 2026: https://www.anil.org/adil-44/les-info-semaines-de-ladil/130226-garantie-visale-ce-qui-change-en-2026/
- Visale overview: https://www.lafinancepourtous.com/pratique/vie-perso/aides-financieres-et-sociales/logement/la-garantie-visale/
- Loi 89-462 art. 22-1: https://www.legifrance.gouv.fr/loda/article_lc/LEGIARTI000044073458/2026-11-28
- France, rent cap extension (2023): https://www.vie-publique.fr/loi/289644-prolongation-plafonnement-hausse-des-loyers-loi-7-juillet-2023
- France, end of the rent cap: https://www.pap.fr/actualites/fin-du-bouclier-loyer-les-loyers-vont-ils-flamber/a25192
- GLI ceilings: https://www.coover.fr/garantie-loyers-impayes
- MAIF unpaid-rent limits: https://www.maif.fr/content/documents/public/maif-fr/pdf/particuliers/habitation/assurance-loyers-impayes/maif-ali-limites-garantie.pdf
- BGB §557b: https://www.gesetze-im-internet.de/bgb/__557b.html
- Index-rent cap draft (2026): https://www.immowelt.de/ratgeber/mieten/mietrechtsreform-2026/indexmiete-deckel
- BGB §767: https://www.gesetze-im-internet.de/bgb/__767.html
- BGH IX ZR 298 (2000): https://haufe.de/id/entscheidung/bgh-urteil-vom-06042000-ix-zr-298-veroeffentlicht-am-06042000-HI539280.html
- BGH VIII ZR 379/12: https://www.lto.de/recht/nachrichten/n/bgh-urteil-viii-zr-379-12-mietsicherheit-kaution-buergschaft-drei-monatsmieten
- Mietkaution guarantee (Allianz): https://www.allianz.de/recht-und-eigentum/mietkautionsversicherung/mietkaution/
- Spain, rent reference index: https://www.bankinter.com/blog/finanzas-personales/subida-alquileres-indice-referencia-arrendamiento
- Spain, maximum increase: https://www.cronista.com/espana/economia-finanzas/confirmado-por-la-ley-de-alquileres-esto-es-lo-maximo-que-te-pueden-aumentar-el-alquiler-de-una-vivienda
- OCU landlord cover comparison (2024): https://www.ocu.org/fincas-y-casas/gestion/seguros-y-prestamos/analisis/2024/12/comparativa-seguros-arrendador
- ARAG commercial rent conditions: https://arag.es/medien/pdf/ccgg_arag_alquiler_locales.pdf
- Portugal, 2024 coefficient: https://www.cuatrecasas.com/pt/portugal/imobiliario/art/coeficiente-de-atualizacao-anual-de-rendas-para-2024-1
- Portugal, 2024 update: https://www.noticiasaominuto.com/economia/2428050/atualizacao-das-rendas-sem-travao-em-2024-mas-apoios-sao-reforcados
- Netherlands, rented housing: https://www.government.nl/topics/housing/rented-housing
- Netherlands, 2026 rent increase: https://www.cbs.nl/en-gb/news/2026/36/housing-rents-up-by-an-average-of-4-4-percent/permitted-maximum-standard-rent-increase
- UK, rent increases: https://housingrights.org.uk/landlords/rent-and-rates/increasing-rent
- Housing Hand renewals: https://housinghand.com/help-and-advice/how-to-renew-your-guarantor-agreement
- TheGuarantors renewals: https://help.theguarantors.com/does-my-rent-coverage-need-to-be-renewed
- TheGuarantors, October 2025 updates: https://www.theguarantors.com/blog/updates/theguarantors-october-2025-company-updates
- Insurent: https://www.insurent.com/landlords/
- Rhino: https://www.sayrhino.com/blog/posts/benefits-of-security-deposit-insurance-for-owners-and-operators
- *Arlona* (NY, 2008): https://nycourts.gov/REPORTER/3dseries/2008/2008_03571.htm
- Argentina, repeal of the rent law: https://chequeado.com/el-explicador/el-dnu-de-javier-milei-como-impacta-la-derogacion-de-la-ley-de-alquileres-y-que-pasara-con-los-nuevos-contratos/

**Decisions**
- [ADR 0006: Per-lease coverage stored as absolute amounts](../decisions/0006-per-lease-absolute-coverage.md)
- [ADR 0012: Fiança-aligned guarantee lifecycle](../decisions/0012-fianca-aligned-guarantee-lifecycle.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator–admin separation and recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0032: The yearly rent adjustment raises a guarantee's cover](../decisions/0032-yearly-rent-adjustment-raises-cover.md) (proposed)
