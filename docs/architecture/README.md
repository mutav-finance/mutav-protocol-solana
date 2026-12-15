# Architecture

This section describes how MUTAV is built: the on-chain program, the systems around it, who signs what, where money and records live, and how the program changes over time. It is for auditors, integrators and contributors.

MUTAV is an institutional *fiador* for Brazilian rental leases. One Solana program, `mutav`, holds a BRL reserve in BRS and records every guarantee MUTAV gives, with its remaining cover. It gates new cover and redemptions on a coverage check. It never gates a claim payment. The reserve is operational infrastructure that keeps the guarantees healthy. It is not a yield product.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

## Pages in this section

| Page | What it covers |
|---|---|
| System context (this page) | The systems, the trust boundary, repo boundaries, design principles and an overview of accounts and instructions |
| [Components](components.md) | The repo map: program modules, the client, the pilot app, scripts, tests and workflows |
| [Accounts](accounts.md) | Every account with its seeds, size and reserved bytes |
| [Money flows](money-flows.md) | Every path by which money enters and leaves a reserve |
| [State machines](state-machines.md) | Every lifecycle the program enforces |
| [Roles and trust](roles-and-trust.md) | What a compromised key can cost, and what bounds it |
| [Upgrades and layout](upgrades-and-layout.md) | The two multisigs, the layout reset and freeze, and the test build |

## The system at a glance

Agencies, tenants and landlords never sign on chain. They work in the MUTAV platform. MUTAV acts on chain through four kinds of key:

- the **operator**, one per reserve, runs the guarantee and claim cycle;
- the **protocol admin**, a Squads v4 multisig, sets the ceilings the operator works within, fills the capital queues and approves large claim payments;
- the **pauser** and up to three **guardians** can pause, and can veto a pending change;
- the **upgrade authority**, a second Squads v4 multisig, can replace the program.

Capital providers hold reserve shares from their own wallets. Anyone can send the permissionless instructions that recompute the reserve's health, apply a change whose delay has passed, or close a finished record.

```mermaid
flowchart LR
  subgraph offchain["Off chain"]
    AG["Agencies, tenants, landlords"]
    PLAT["MUTAV platform (mutav-app): contracts, claim review, billing"]
    PILOT["Pilot web app (app/)"]
  end

  CLIENT["TypeScript client: composes, never signs"]

  subgraph keys["Signers"]
    OP["Operator key"]
    ADM["Protocol admin multisig (Squads v4)"]
    UPG["Upgrade multisig (Squads v4)"]
    PAU["Pauser and guardians"]
    CAP["Capital provider wallets (allowlisted entry)"]
    ANY["Anyone"]
  end

  subgraph solana["Solana"]
    PROG["mutav program"]
    TOK["Reserve token accounts, owned by the vault authority PDA"]
    BRS["BRS mint (issuer: Nora)"]
  end

  AG -->|"payment requests, leases"| PLAT
  PLAT --> CLIENT
  PILOT --> CLIENT
  CLIENT -.->|"unsigned transactions"| OP
  CLIENT -.->|"proposals"| ADM
  CLIENT -.->|"unsigned transactions"| CAP
  OP -->|"guarantees, claims, fees, income"| PROG
  ADM -->|"ceilings, fills, approvals, roles"| PROG
  UPG -->|"program upgrades"| PROG
  PAU -->|"pause, vetoes, revoke operator"| PROG
  CAP -->|"deposit and redeem requests"| PROG
  ANY -->|"refresh, activations, record closing"| PROG
  PROG -->|"moves BRS and shares"| TOK
  BRS -.->|"issuer income to the income inbox"| TOK
  PROG -.->|"events, account reads"| PLAT
  PROG -.->|"events, account reads"| PILOT
```

## Systems

| System | Where it lives | What it does | Holds keys? |
|---|---|---|---|
| `mutav` program | [`programs/mutav/`](../../programs/mutav/) (Anchor) | Custody of the reserve, the share mint, on-chain NAV, the guarantee registry, products, the coverage gate, the deposit and redemption queues, roles, claim payments | Signs only through its own PDAs |
| TypeScript client | [`clients/js/`](../../clients/js/), published as `@mutav-finance/mutav-protocol-solana` | Instruction builders and account decoders generated from the IDL, plus address derivation, reads, an exact mirror of the program's math and previews ([client README](../../clients/js/README.md)) | No. It composes; wallets and multisigs sign |
| Pilot web app | [`app/`](../../app/) | Public transparency pages, the operator console, the capital queue, a read-only console that exports protocol-admin proposals, a simulator ([app spec](../../app/docs/spec.md)) | No. Connected wallets sign |
| MUTAV platform | [`mutav-finance/mutav-app`](https://github.com/mutav-finance/mutav-app), a separate repo | Contracts, agencies, claim review and the payment service level, agency billing, the indexer | Outside this repo |
| Protocol admin multisig | Squads v4 | Holds `ProtocolConfig.admin` | Members' own wallets |
| Upgrade multisig | Squads v4 | Holds the program upgrade authority and signs `initialize_protocol` | Members' own wallets |
| BRS issuer | Nora | Issues BRS, the BRL token the pilot reserve holds. Holds the BRS freeze authority. Pays a revenue share into the reserve's income inbox | Outside MUTAV |

Thresholds, time locks, delays and vetoes are in [Governance and keys](../security/governance-and-keys.md). What is deployed where is in [Status](../status.md).

## Trust boundary

Only amounts, timestamps and commitments (hashes) cross from the platform to the chain. No names, documents or addresses of tenants, landlords or agencies go on chain.

| Thing | How the chain refers to it |
|---|---|
| An agency | `agency_key`, 16 bytes of a hash of the platform's agency id |
| A guarantee | `agency_key` and `agency_seq`, the agency's running count of registrations. The platform's own guarantee id appears only in the registration event |
| The lease documents | `refs_root`, the root of a Merkle tree of salted references |
| A claim | `notice_ref_hash` |
| An off-chain settlement (Pix) | `settlement_hash` |

The program prices nothing, assesses no tenant and decides no claim. Those duties stay in the MUTAV platform. The program enforces the ceilings: the cover of each guarantee, the claim caps, the coverage the reserve must hold, and the destinations money may go to.

## Repo boundaries and dependency direction

| Repo | Contents | Depends on |
|---|---|---|
| `mutav-finance/mutav-protocol-solana` (this repo) | The program, the TypeScript client, the pilot app, the deploy, governance and release scripts, the tests | Anchor, `@solana/kit`, the Squads v4 SDK (scripts and app only) |
| `mutav-finance/mutav-app` | Production user surfaces and the operator runtime | The published client `@mutav-finance/mutav-protocol-solana` |

- **One direction.** `mutav-app` consumes the client published from this repo. Nothing in this repo imports from `mutav-app`.
- **Inside this repo**, the pilot app and the scripts depend on `clients/js`. The program, the client and the root `scripts/` never import from `app/`.
- **The client follows the IDL.** It is regenerated with Codama in the same PR as any change to the program's interface. CI fails when the committed client differs from a fresh generation.
- **No keys in this repo.** No keypair files and no signing code in the client. CI scans for signing APIs ([`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh)).

## Design principles

1. **The business model is the fixed requirement.** The program implements it and decides nothing the platform should decide.
2. **The reserve is verifiable on chain.** The program tracks the amounts it moved, not raw token balances. Losses are recognised early: a filed claim is provisioned at once.
3. **MUTAV operates every chain touchpoint.** The operator registers guarantees and files and pays claims. The protocol admin approves or withdraws a filing, and a vetoer can cancel an approval. Agencies, tenants and landlords sign nothing.
4. **The coverage gate protects the reserve and never stops a claim payment.**
5. **No arbitrary outflows.** Money leaves only to a fixed set of destinations ([Money flows](money-flows.md)).
6. **The operator and the protocol admin are separate.** What a compromised operator key can take is bounded by the claim caps ([Roles and trust](roles-and-trust.md)).
7. **Tightening is immediate, loosening waits.** A change that lowers risk applies at once. A change that raises it waits a delay and can be vetoed ([State machines](state-machines.md#configuration-change-pendingconfigchange)).
8. **Room to grow without migrating accounts.** Long-lived accounts carry reserved bytes for later fields. The current layout is itself a reset that shipped under a new program ID ([Upgrades and layout](upgrades-and-layout.md)).

## Overview: accounts and instructions

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: 14 account types ([`constants.rs`](../../programs/mutav/src/constants.rs)) and 70 instructions ([`lib.rs`](../../programs/mutav/src/lib.rs)).

### Account types

Seeds, sizes and reserved bytes are in [Accounts](accounts.md).

| Account | One per | Holds |
|---|---|---|
| `ProtocolConfig` | Protocol | Roles, the pause, the fee take, protocol-wide bounds and delays |
| `ReserveConfig` | Reserve | The operator, mints, coverage ratio, caps, money accounts, accepted products |
| `VaultState` | Reserve | The reserve's accounting, queue heads, the claim window, the event log |
| `Product` | Product id and version | The rules of a guarantee type |
| `AgencyBook` | Agency and reserve | The agency's totals and its exposure limit |
| `Guarantee` | Lease | Cover, paid and provisioned amounts by leg, and the status |
| `ClaimFiling` | Claim notice | The provision, the approval and the settlement commitment |
| `PendingAdjustment` | Guarantee, while pending | A proposed cover adjustment |
| `PendingConfigChange` | Config account, while pending | A proposed loosening |
| `DepositRequest`, `RedeemRequest` | Queue position | A capital provider's request |
| `IncomeReceipt` | Booked inflow | One fee invoice, issuer statement, unsolicited booking or backstop |
| `OperatorKey` | Key | A permanent marker that a key was an operator, so it can never take a protocol role |
| `ExternalSlot` | Reserve, at most | The external holdings slot: its booked value, bounds and custody account. Inert until its parameters are set; the pilot reserve has none |

### Instructions by signer

Arguments, accounts, rules, events and errors of each instruction are in the [program reference](../technical-resources/program-reference.md).

| Signer | Count | Instructions |
|---|---|---|
| Upgrade authority | 1 | `initialize_protocol` |
| Protocol admin | 28 | `init_reserve`, `promote_reserve`, `create_product`, `activate_product`, `set_protocol_config`, `set_reserve_config`, `set_agency_exposure_limit`, `propose_config_change`, `propose_destination`, `propose_operator`, `propose_role`, `propose_admin`, `set_guardians`, `revoke_pauser`, `set_allowlist_root`, `clear_fulfil_halt`, `unpause`, `approve_claim`, `withdraw_filing`, `fulfil_deposits`, `fulfil_redeems`, `classify_unsolicited`, `book_unsolicited`, `return_unsolicited`, `add_external_slot`, `set_external_bounds`, `post_external_value`, `move_to_custody` |
| Protocol admin, pauser or a guardian | 5 | `pause`, `retire_product`, `mark_down_external`, `cancel_pending_destination`, `cancel_config_change` (anyone once it has expired) |
| Protocol admin or pauser | 1 | `revoke_operator` |
| Protocol admin; the pauser or a guardian for a protocol-admin handover | 1 | `cancel_pending` |
| Protocol admin or a guardian | 1 | `cancel_pending_operator` |
| Pauser or a guardian | 1 | `veto_approval` |
| Operator | 12 | `open_agency_book`, `register_guarantee`, `adjust_cover`, `record_liability_end`, `amend_refs`, `close_guarantee`, `contribute_fees`, `sweep_income`, `file_claim`, `pay_claim`, `settle_payout`, `record_late_settlement` |
| Operator, pauser or a guardian | 1 | `cancel_cover_adjustment` |
| The proposed key | 3 | `accept_operator`, `accept_role`, `accept_admin` |
| Capital provider (the request's owner) | 4 | `request_deposit`, `claim_shares`, `request_redeem`, `claim_assets` |
| The request's owner, or the protocol admin to park it | 2 | `cancel_deposit`, `cancel_redeem` |
| The custody account's token authority | 1 | `return_from_custody` |
| Anyone | 9 | `refresh`, `advance_queue_head`, `skim`, `activate_config_change`, `activate_pending_destination`, `finalize_cover_adjustment`, `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent` |

## Related sections

- [Reserve framework](../reserve-framework/README.md)
- [Security](../security/README.md)
- [Technical resources](../technical-resources/README.md)

## Sources

- [Specification](../spec.md): [section 1, principles](../spec.md#1-principles), [section 2, roles and keys](../spec.md#2-roles-and-keys), section 5.
- Program entry point: [`programs/mutav/src/lib.rs`](../../programs/mutav/src/lib.rs). Signer checks: the handlers under [`instructions/`](../../programs/mutav/src/instructions/).
- Account sizes: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs).
