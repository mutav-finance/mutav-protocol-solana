# Parameters

This page lists the value each reserve parameter takes in the pilot plan, what the parameter limits, where the value comes from and who sets it. It is for agencies, capital providers and auditors who want to know how the pilot reserve is set up. It is the one place pilot values are kept; other pages link here.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: field names and what enforces them from the program code, values from the decisions named in each row.

How to read it:

- **Planned values, not a deployment.** The values below are the ones decided for the pilot and for the next devnet deploy. What a deployment actually holds is recorded in [`deployments/devnet.json`](../../deployments/devnet.json), and [Status](../status.md#what-runs-where) says which program that file describes.
- **Bounds are elsewhere.** The range each parameter may take, and which direction counts as a loosening, are in [Configuration and reference](../technical-resources/configuration-and-reference.md#settable-parameters).
- **Units.** Amounts are in R$ and in base units of the settlement asset. The pilot's settlement asset is BRS, with 6 decimals, valued 1 BRS = R$1. *bps* means basis points: 10,000 bps is 100%.

## Who sets a parameter

The *protocol admin* is the Squads multisig stored as `ProtocolConfig.admin`. It sets every parameter on this page except the product fields, which are fixed when a product is created.

- A **tightening** (a change that lowers risk) applies at once, with `set_reserve_config` or `set_protocol_config`.
- A **loosening** (a change that raises risk) is proposed with `propose_config_change`, waits the config delay and can be vetoed by the pauser or a guardian. Anyone can then apply it with `activate_config_change`.
- Money destinations, roles and the allowlist have their own instructions. See [Governance and keys](../security/governance-and-keys.md) for the roles, the delays and the vetoes.

## Coverage

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Coverage ratio `c` | `ReserveConfig.coverage_ratio_bps` | The share of all remaining cover the reserve must hold before it takes new cover or fills a redemption. | 0.25 (2,500 bps) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Protocol coverage floor | `ProtocolConfig.min_coverage_ratio_bps` | The lowest ratio any reserve may use. The gate uses the higher of the two. | 0.10 (1,000 bps) | [Spec section 8](../spec.md#8-caps) |
| Stress buffer | `caps.stress_buffer` | An amount of claims that could be filed next, held on top of open provisions. 0 turns it off. | R$19,000 (19,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |

The formula is explained in [Coverage model](coverage-model.md).

## Reserve size and new cover

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Maximum total assets | `caps.max_tvl` | Total assets, at par, after a deposit fill. It is a ceiling, not a target and not the reserve's size. | R$1,000,000 (1,000,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Cover per guarantee | `caps.max_cover_per_guarantee` | The total cover of one guarantee, at registration and after a cover adjustment. | R$120,000 (120,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| New cover per 31 days | `caps.max_new_cover_per_period` | The cover added in any 31 UTC days by registrations and cover adjustments. 0 is off. | R$1,350,000 (1,350,000,000,000) | [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 2 (founder decision, 2026-12-08) |
| Agency exposure limit | `AgencyBook.exposure_limit` | The remaining cover one agency's book may reach with new cover. 0 is off. Set per agency with `set_agency_exposure_limit`. | 0 (off) for every agency | [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 3 (founder decision, 2026-12-08) |
| Eligible products | `product_mask` | Which products the reserve accepts. | Product 1 only | [Spec section 8](../spec.md#8-caps) |
| Risk bands | `risk_band_min`, `risk_band_max` | The range of `risk_band` a registration may carry. | 0 to 255 (every band) | [Spec section 8](../spec.md#8-caps) |

`max_new_cover_per_period` has no field in `init_reserve`. The reserve-creation proposal sets it right after, which is a tightening and applies at once.

## Cover adjustment

A cover adjustment raises a guarantee's cover after the lease's yearly rent adjustment ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)).

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Adjustment cap | `caps.max_cover_adjust_bps` | The most one adjustment may raise each leg. 0 turns adjustments off. | 0 (off) | [Spec section 8](../spec.md#8-caps) |
| Cap validity | `max_cover_adjust_until` | The date until which the cap may be used. | 0 (not set) | Program default at `init_reserve` |
| Protocol ceiling | `ProtocolConfig.max_cover_adjust_bps_ceiling` | The highest cap any reserve may set. | 5,000 bps | [Spec section 8](../spec.md#8-caps) |

## Claims

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Claim payment per call | `caps.max_claim_per_call` | The most the operator may pay on one claim without the protocol admin's approval. | R$15,000 (15,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Automatic claim budget | `caps.max_claim_per_period` | The claim payments of the last 31 UTC days that the operator may make without an approval. | R$20,000 (20,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Open provisions | `caps.max_open_provisions` | The total of filed, unpaid claims. It gates `file_claim` only, never a payment. 0 is off. | 0 (off). ADR 0038 names R$100,000 as the reference value for when it is turned on. | [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 5 (founder decision, 2026-12-08) |

How the two claim caps work ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)): a payment with no approval must fit both caps. A payment above the per-call cap needs the protocol admin's `approve_claim` for the exact amount. An approved payment is not refused by the 31-day budget: if it would not fit, it waits the config delay from its approval, and the pauser or a guardian can cancel the approval with `veto_approval`. A claim filed within 60 days of registration or of a cover adjustment needs an approval at any amount. Nobody raises a cap for a large claim. The flow is in [Claims](../for-agencies/claims.md).

`amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

## Capital queues

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Smallest request | `caps.min_request` | The smallest deposit or redemption request. Below it, only a redemption that leaves less than the minimum behind and is worth at least a tenth of the minimum. | R$1,000 (1,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Largest request | `caps.max_request` | The largest deposit or redemption request. | R$100,000 (100,000,000,000) | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| NAV-move bound | `caps.max_nav_move_bps` | How far NAV per share may move, net of booked inflows, before fills halt. | 10,000 bps on devnet. At 10,000 bps (100%) no fall in NAV can trip the guard; only a rise to more than double the baseline, net of booked inflows, does. The value for the real pilot is not decided ([open questions](../meta/open-questions.md#open-questions)). | [ADR 0028](../decisions/0028-pilot-parameters.md) |
| Deposit stop | `disabled_ops` bit 0 | Stops new deposit requests and deposit fills on one reserve. | 0 (deposits open) | [Spec section 8](../spec.md#8-caps) |
| Exit fallback wait | `caps.max_queue_wait_secs` | Reserved for a rule that is not built. Read by no instruction. | 0 | [Spec section 8](../spec.md#8-caps) |

## Assets, fees and income

| Parameter | Field | Value | Set by | Notes |
|---|---|---|---|---|
| Settlement asset | `reserve_mint` | BRS, 6 decimals | Protocol admin at `init_reserve` | Fixed for the life of the reserve. |
| Settlement floor | `max_held_bps` | Not decided. Starts at 0, a floor of 100% | Protocol admin | The share of total assets that may sit outside the settlement asset. Read only once the reserve has an external slot, and then kept at or below the slot's `cap_bps` by the deploy checks ([ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md), [spec section 8](../spec.md#8-caps), [Assets and income](assets-and-income.md#settlement-floor)). |
| Maximum age of the slot totals | `max_value_age_secs` | Not decided. Starts at 0: slot totals never count | Protocol admin | How long the cached value of an asset slot counts after it was last valued ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)). |
| External slot bounds | `ExternalSlot`: `cap_bps`, `haircut_bps`, `max_age_secs`, `raise_period_secs`, `max_raise_per_period` | Not decided. All start at 0: the slot is inert | Protocol admin | The pilot reserve has no slot ([ADR 0043](../decisions/0043-external-holdings-slot.md), [Configuration and reference](../technical-resources/configuration-and-reference.md#external-slot-bounds)). |
| Fee take | `ProtocolConfig.fee_take_bps` | 20% (2,000 bps) | Protocol admin | MUTAV's share of each guarantee fee the operator contributes. The rest goes to the reserve. [ADR 0028](../decisions/0028-pilot-parameters.md). |
| Take on issuer income | None | None | n/a | No field. All issuer income goes to the reserve. |
| Treasury account | `treasury_account` | An address set per deployment | Protocol admin, through `propose_destination` | Receives the fee take. |
| Payments account | `payments_account` | An address set per deployment | Protocol admin, through `propose_destination` | The only destination of claim payments. |
| MUTAV capital wallet | `mutav_capital_wallet` | An address set per deployment | Protocol admin | Disclosed on chain. It uses the same queues as every capital provider. |

The fee take is not the guarantee fee. The guarantee fee is what the tenant pays: a band rate set by the tenant's score, times the monthly rent, fixed at signing. It is not a program parameter. The rule is in [Guarantee fees](../for-agencies/fees.md).

## Record reclaim

Record reclaim closes the accounts of closed guarantees and their claim filings and returns the rent to the rent collector.

| Parameter | Field | What it limits | Pilot value | Source |
|---|---|---|---|---|
| Close delay | `close_delay_secs` | How long a guarantee must be closed before its accounts can be reclaimed. 0 turns reclaim off. | 0 (off) | [Spec section 8](../spec.md#8-caps) |
| Settle grace | `settle_grace_secs` | The extra wait before a paid, unsettled filing can be reclaimed. | 30 days | [Spec section 8](../spec.md#8-caps) |
| Reclaim stop | `disabled_ops` bit 2 | Stops reclaim on one reserve. | 0 | [Spec section 8](../spec.md#8-caps) |
| Reinstatement window | `caps.max_reinstate_age` | A floor of the close delay. `reinstate_guarantee` does not exist. | 0 | [Spec section 8](../spec.md#8-caps) |

## Delays

| Parameter | Field | What it delays | Value | Source |
|---|---|---|---|---|
| Config delay | `ProtocolConfig.config_delay_secs` | A loosening config change, the activation of a product, a new operator's acceptance, and an approved claim payment that does not fit the 31-day budget. | 48 hours on the default build | [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 7 |
| Destination delay | Program constant | A change of the payments, treasury, rent-collector or compliance account, or of the external slot's custody account. | 48 hours | [Configuration and reference](../technical-resources/configuration-and-reference.md#delays-and-windows) |
| Handover delay | Program constant | The acceptance of a new protocol admin. | 24 hours | [Configuration and reference](../technical-resources/configuration-and-reference.md#delays-and-windows) |

The `short-delays` test build, for localnet and devnet only, sets these three to 60 seconds ([Status](../status.md#what-runs-where)).

The two Squads multisigs have their own time locks, outside the program. Their floors, set by [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md), are in [Governance and keys](../security/governance-and-keys.md#the-two-multisigs).

## Product 1, the rental guarantee

A product's fields are fixed when the protocol admin creates it. A change is a new product version. The values below are **script values**: what the devnet deploy script passes to `create_product` ([`scripts/devnet/lib/compose.ts`](../../scripts/devnet/lib/compose.ts), `productV1`). They are not decided pilot values. In particular the real claims tail is open ([spec section 3.15](../spec.md#315-product)).

| Field | Script value |
|---|---|
| `legs` | Leg 1 (default) takes claim categories 1, 2 and 7. Leg 2 (exit) takes 1, 2, 3, 4, 6 and 7. Legs 3 and 4 are unused. |
| `adjust_enabled` | 1 (on) |
| `adjust_interval_secs` | 365 days |
| `adjust_window_secs` | 30 days |
| `adjust_delay_secs` | 48 hours |
| `adjust_proposal_lifetime_secs` | 30 days |
| `claims_tail_secs` | 365 days |
| `payment_term_secs` | 0 |
| `guarantor_notice_secs` | 120 days |
| `end_reason_rules` | Reason 1 ends the liability when the asset is returned. Reason 2 ends it by the guarantor's notice. |
| `terms_hash` | Zero until the rental template is frozen |
| `ref_schema` | 1 |

The category numbers are listed in [Configuration and reference](../technical-resources/configuration-and-reference.md#status-and-selector-values).

## Unsolicited money (operating rules)

These two values are operating rules. The program has no field for them ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)).

| Rule | Value |
|---|---|
| Return window | 30 days. If the sender is identified and asks within it, the money is returned after screening. Otherwise it is booked. |
| Dust threshold | R$10. A smaller balance is booked directly. |

See [Unsolicited money](unsolicited-money.md).

## Sources

- [Specification section 8, Caps](../spec.md#8-caps) and [section 3.15, Product](../spec.md#315-product)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md), [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md), [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)
- Program: [`state/config.rs`](../../programs/mutav/src/state/config.rs) (`Caps`), [`state/reserve.rs`](../../programs/mutav/src/state/reserve.rs), [`state/protocol.rs`](../../programs/mutav/src/state/protocol.rs)
- Devnet script values: [`scripts/devnet/lib/compose.ts`](../../scripts/devnet/lib/compose.ts), [`scripts/devnet/devnet.example.json`](../../scripts/devnet/devnet.example.json)
