# MUTAV pilot app: spec

This is the spec of the pilot web app in `app/`: what each route shows and does, and the rules the app follows. It is for developers and reviewers of the app.

*First written 2026-10-06 for the Colosseum Crypto World's Fair. Rewritten 2026-12-15 for the program on `main`, checked against the app code at `c02bc72`.*

> The app on `main` reads the program on `main`. It cannot read the older program that devnet still runs. See [Status](../../docs/status.md).

## Purpose

A small web app that shows the MUTAV reserve program working on Solana. It has two audiences:

- **Visitors, partners and reviewers**, who see a reserve's state and the guarantee flow, with every figure read from the chain.
- **The people operating a test reserve**, who use the operator console and the protocol admin's console on localnet or devnet.

It is a demo and reference app. Production surfaces stay in `mutav-app`.

## Stack

- Next.js 16 (App Router), React 19, TypeScript, Bun, Tailwind 4, Radix / shadcn components, Vitest, Playwright.
- Solana: `@mutav-finance/mutav-protocol-solana` (the generated client, read helpers, math mirror, allowlist builder), `@solana/kit`, wallet-standard connection. The Squads v4 SDK for proposals.
- Brand assets are under `app/public/brand`.
- Deploy target: `reserve.mutav.finance`. Settings are in the [app README](../README.md#deploy-settings).

## Rules

- **No keys.** The app composes transactions; the connected wallet signs. No secret material in the repo, env or code. Protocol-admin actions are Squads proposals, exported from `/admin`; `/admin` never asks a wallet to sign one, except on localnet builds. Role keys (the pauser, a guardian, a proposed key) and permissionless calls sign from the connected wallet.
- **Cluster by env:** `NEXT_PUBLIC_CLUSTER` is `localnet` (a local validator seeded by `app/scripts`) or `devnet`. Mainnet is refused.
- **Read the chain, don't mirror it.** Every number on screen comes from on-chain accounts through the client's read helpers. Previews (for example the coverage gate) use the client's math mirror and are labelled as previews.
- **Language:** English. MUTAV's guarantee is a *fiança*: say "guarantee fee", "claim payment", "reserve". A unit test greps the UI for the forbidden words listed in [`app/CLAUDE.md`](../CLAUDE.md).
- **Not open to public investment.** The pilot runs on MUTAV's own capital. Capital requests are gated by the on-chain allowlist (KYC off-chain); in the pilot the allowlisted capital provider is MUTAV's capital wallet. Copy mentions it where it covers access. Separately, every page (and `public/simulator.html`) carries the demo banner (`components/DemoBanner.tsx`): pilot demo, **not open to public investment**, capital participation only through a regulated vehicle to eligible investors. That is the legal floor (founder decision, 2026-10-11); never remove or soften it until the regulated vehicle is live.
- **Wallets send; the app relays only on localnet.** On devnet the wallet signs and sends (`solana:signAndSendTransaction`) and the app confirms through its read endpoint; `/api/tx/send` relays signed bytes on localnet only (MUTAV, the configured Squads multisig and Compute Budget instructions; 4 KB body cap).
- **Roles are explicit.** Every page tags each action and each number with the role that signs or owns it (`lib/roles.ts`, `components/RoleTag.tsx`): the protocol admin (labelled Reserve Admin in the app), the operator, the capital provider (labelled Investor in the app), or anyone for the permissionless instructions. A unit test checks the map against each instruction's signer constraint in the program.
- **One reserve on screen.** The app shows the reserve at `RESERVE_INDEX` (default 0).

## Routes

### `/` Redirect

- No app landing: MUTAV's landing is https://www.mutav.finance. `/` permanently redirects to `/reserve`.
- `/investment`, `/investor` and `/dashboard` redirect to `/capital`. `/demo` redirects to `/operator`.
- The nav logo links to `/reserve`; the footer links out to mutav.finance.

### `/reserve` Public transparency

Read-only, no wallet needed. Tabs: Overview (`/reserve`), Coverage, Claims, Capital (`/reserve/capital`), Risks, Verify. Older paths redirect: `/reserve/flows` and `/reserve/queue` to Capital, `/reserve/disclosures` to Risks, `/reserve/accounts` to Verify.

Money: BRS primary; a US$ hint from PTAX/BCB, display only. Every amount shows in BRS; the main figures here and on `/capital` carry a small muted `≈ US$ X` at the latest Banco Central PTAX selling rate (BRS = BRL 1:1), with one source line. Without a rate the hints and the line are hidden. Nothing about the rate feeds a transaction.

- **Health:** `stable_assets`, `coverage_required`, surplus, `free_capital`, NAV per share, shares outstanding, `mode` (Normal / UnderCovered), `fulfil_halted`, paused, last refresh.
- **Incident display:** while the program is paused, the reserve token account is frozen, the reserve is under-covered or queue fills are halted, every tab shows one strip saying what is stopped and the chain time of the snapshot on screen (a freeze of the reserve token account or of the payments account stops claim payments too, and the strip says so). After a failed read, or on a last-good answer while the RPC is busy, the header line never says "Live", drops the pulse and names the snapshot time; a panel showing its last good accounts or history read says so. `/operator`, `/admin` and `/capital` build transactions and show the same strip: what is stopped, and, while one of their reads is behind, that the figures may be out of date.
- **Coverage:** remaining cover by guarantee and by leg, the active guarantee count, and per-agency exposure from the agency books.
- **Claims timeline:** each claim filing with its stage. The filed time comes from the filing. The paid time comes from the `ClaimPaid` event when it is in the recent history; the filing stores none. A settled claim shows its settlement hash. The program sets no payment deadline.
- **Money flows:** guarantee fees in (net to reserve, take to treasury), issuer income in (swept per statement by `sweep_income`, [ADR 0017](../../docs/decisions/0017-brs-income-intake.md)) and the untracked income-inbox balance, claim payments out, deposits and redemptions. The Overview shows guarantee fees and issuer income as two lifetime totals (`fees_in_total`, `income_total`), never as one summed figure.
- **Capital queue:** pending deposits and redemptions in queue order.
- **Risks:** the freeze state of the reserve's BRS token account, the claim caps, the other limits the protocol admin sets, where claim payments go and who can pause, and who provides capital.
- A "Refresh" button that sends the permissionless `refresh` instruction from any connected wallet.
- **Verify:** the program and its upgrade authority (read from the program's `ProgramData` account and compared with the protocol admin key, never assumed: a separate key is the design of ADR 0020, the same key is shown as a deviation, and a failed read shows "unknown", never an older value), the protocol admin, pauser, operator, capital wallet and each set guardian as public keys, both mints and every token account, each linked to a Solana explorer. Public keys only: no holder names, devices or signing logistics. Then the published reviews as dated rows (`lib/reviews.ts`, a copy of `docs/reviews/README.md` checked by a unit test), under the plain status: the program is unaudited, the reviews are internal, and no independent audit has been completed.

### `/operator` Operator console

Anyone can read it. Actions are enabled only when the connected wallet is `ReserveConfig.operator`.

- **Limits:** the claim-payment cap window (the last 31 days of `claim_day_buckets` against `max_claim_per_period`, and `max_claim_per_call`), and free capital for new guarantees.
- **Live figures:** reserve balance, coverage required, free capital, set aside for claims and the published share price (labelled as on `/reserve`, BRS with the US$ hint), the mode, and a permissionless **Refresh on-chain**.
- **Console:** one form per operator instruction the app composes, each with its on-chain bound shown before signing and the gate preview where it applies:
  - `register_guarantee`, by agency id, product and cover per leg. The agency's book is opened in the same transaction when it is missing (`open_agency_book`), and the sequence number is the book's next.
  - `record_liability_end`, with the product's end reason and date. It starts the claims tail.
  - `amend_refs`, which replaces the guarantee's `refs_root` when its documents change without a cover change.
  - `close_guarantee`, with reason RELEASED (after the claims tail, or once paid in full) or VOID (registered in error; refused once anything was paid). An active guarantee is never released directly: the end is recorded first.
  - `contribute_fees` and `sweep_income`. The income form shows the income-inbox balance and sweeps exactly the amount on a statement.
  - `file_claim`, with the leg, the category, the amount, the date the debt accrued to and the hash of the debt calculation.
  - `pay_claim`, which sends the amount as `expected_amount`, and `settle_payout`, with the settlement hash.
  - The handover accept for a proposed operator (the program's `accept_operator`), once its wait has passed ([ADR 0040](../../docs/decisions/0040-accept-operator-waits-the-config-delay.md)).
- **Duties:** every operator instruction with the on-chain rules that bound it (`lib/operator.ts`). Three have no form: `adjust_cover` (the cover adjustment cap is 0 in the pilot), `cancel_cover_adjustment` (its veto form is on `/admin`) and `record_late_settlement`.
- **References:** demo agency ids are opaque random ids. The lease references are committed as `refs_root`, salted with a salt the operator keeps.
- **Recent activity:** the operator key's last MUTAV transactions, when the RPC keeps history.
- **Safety:** what bounds a compromised operator key (the caps, the fixed payments account, `revoke_operator`).

### `/capital` Capital queue

Read by anyone; actions gated on the allowlist.

- **Allowlist status** of the connected wallet: its Merkle proof (client `buildAllowlist` over `ALLOWLIST`) checked with `verifyAllowlistProof` against `ReserveConfig.investor_allowlist_root`. States: allowlisted, not listed (KYC is done off-chain), root unset, list mismatch.
- **Position:** reserve shares, value at NAV (math mirror, labelled preview), BRS in the wallet, waiting deposits and redemptions.
- **Queue entries** of the wallet, with `cancel_deposit`, `claim_shares`, `cancel_redeem`, `claim_assets` where the request's state allows them (owner only, no proof).
- **New requests:** `request_deposit`, `request_redeem`, the proof built by the server, each with an optional price limit (`min_shares_out`, `min_assets_out`; 0 = none; a "preview − 1%" shortcut) and "Redeem all". A request that heads its queue and would not fill says why (preview). Demo: the request form is visible to every visitor; on-chain actions stay allowlist-gated (holders can always redeem, ADR 0023). Before launch, set `CAPITAL_FORMS_PUBLIC` (`lib/flags.ts`, env `NEXT_PUBLIC_CAPITAL_FORMS_PUBLIC=false`) false to show the form only to allowlisted wallets (holders get redeem only).

### `/admin` Protocol admin's console

For multisig members. A sticky in-page nav (General controls · Money in & out · Allocation) over three sections; each control lives in exactly one place.

`/admin` holds **no on-chain authority**: it never asks a wallet to sign a protocol-admin action (#152; founder decision 2026-12-06). Every protocol-admin change is a **Squads vault-transaction proposal**. `/admin` composes it server-side and exports the vault transaction message, a draft `verify-proposal` intent and the command. The proposal is created by importing that export into the Squads app, and approved and executed there, after members check it with `bun run verify-proposal` ([`docs/security/verify-proposal.md`](../../docs/security/verify-proposal.md)). `/admin` shows each proposal decoded, read-only, as a cross-check. `/api/tx/build` refuses protocol-admin kinds off localnet, and the program checks every signer. With no Squads vault as `ProtocolConfig.admin`, nothing can be exported.

Actions the protocol admin does not sign are signed by the connected wallet on every cluster (founder decision, 2026-12-10; `components/admin/WalletSign.tsx`):

- role keys: `pause`, `revoke_operator`, and the vetoes `cancel_cover_adjustment`, `cancel_destination`, `veto_config_change` and `veto_admin`, enabled only for a wallet holding the key (`pause` and `revoke_operator`: the pauser, a guardian or the protocol admin, ADR 0044); `accept_admin` by the proposed key;
- permissionless calls: `refresh`, `advance_queue_head`, `skim`, `activate_config_change`, `activate_destination`.

The app has no control for `veto_approval`.

- **General controls** (`#general`):
  - **Emergency** strip: paused, fulfil halted, operator active or revoked. `pause` and `revoke_operator` from the connected wallet; `unpause` and `clear_fulfil_halt` as proposals. A form to veto a pending cover adjustment by agency key and sequence number.
  - **Watch · last 24 hours:** the operator key's registrations, closes, filings, payments and fees, and red flags on the payments account (an owner other than `PAYMENTS_OWNER`, operator-owned, a delegate, a close authority, frozen).
  - **Roles & multisig:** the Squads status and time lock, and every live proposal decoded with its arguments open and red flags first. New operator and pauser keys (`propose_operator`, `propose_role`; replacing a set pauser first proposes its removal as a delayed config change), the protocol-admin handover (`propose_admin`), and **Pending handovers**, each with its ready and expiry times, a cancel, and for a protocol-admin handover the veto by the pauser or a guardian. **Destinations:** `propose_destination` for the payments, treasury, rent-collector and compliance accounts; a pending one shows when it can be activated, with `activate_destination` for anyone and `cancel_destination` as the veto.
  - **Coverage & reserve limits:** the coverage ratio, `max_tvl`, `max_cover_per_guarantee`, the claim caps, the request sizes and `max_nav_move_bps`. The composer splits a change: a tightening goes out as `set_reserve_config`, applied at once; a loosening goes out as `propose_config_change` and waits the config delay. A change of the coverage ratio or `max_nav_move_bps` is wrapped as `refresh`, the change, `refresh`. `stress_buffer`, `max_queue_wait_secs`, `max_reinstate_age` and the cover adjustment cap are carried from the chain and never proposed here. **The config-change queue:** each pending change with its parameters shown from → to and its ready time, with `activate_config_change` for anyone, `veto_config_change` for the pauser or a guardian, and `cancel_config_change` as a proposal. **Agency exposure limit:** `set_agency_exposure_limit`, or `propose_config_change` when the new limit loosens. **Protocol floors:** the fee take, the coverage floor and the cover-adjustment ceiling (`set_protocol_config`).
  - **Products:** each product version with its status; `activate_product` for a draft, `retire_product` for an active one, and `create_product` for a new version with the rules copied from the one before.
  - **Allowlist & accounts:** the allowlist root, the treasury and payments accounts, the mints; `set_allowlist_root` (the root of the server's `ALLOWLIST`, the list the proofs come from).
- **Money in & out** (`#money`): each flow with its settings. Operator and capital-provider steps are one-line context rows (role tag, live total, link to `/operator`, `/capital` or `/reserve`).
  - **Capital deposits:** `fulfil_deposits` with `nav_bounds` from a tolerance field (default ±1% around the conversion NAV), and why the queue head would not fill (preview). Request sizes (`min_request`, `max_request`). The protocol admin parks a stuck head (`cancel_deposit` as the protocol admin, ADR 0030); anyone sends `advance_queue_head`.
  - **Guarantee fees:** the fee take.
  - **BRS issuer income:** the inbox balance, the swept total and the last statements.
  - **Unsolicited money and backstops:** the `unsolicited` and inbox balances and each account's untracked surplus; `skim` for anyone; `classify_unsolicited`, `book_unsolicited` (as unsolicited money or as a backstop) and `return_unsolicited` as proposals.
  - **Redemptions:** `fulfil_redeems`, gated by free capital; whole fills; parking as for deposits.
  - **Claim payments:** the two caps and the 31-day window. `approve_claim` for one filing, `approve_claims` for a batch of up to 4 in one proposal, and `withdraw_filing`. The server binds each amount and revision to the filing on chain.
- **Allocation** (`#allocation`, alias `#reserve-assets`): the reserve's composition, BRS with the income inbox kept apart, "100% BRS (pilot)". The settlement floor is shown as 100%; its control proposes nothing. The program stores the floor as `max_held_bps` (0 means 100%), and no value is decided. **Expand with adapters** is marked as not part of the pilot: it lists the steps, the first candidate and the planned instructions, and no button sends any of them. The section's copy speaks of adapters only; asset slots are described in [Assets and income](../../docs/reserve-framework/assets-and-income.md).

## Hardening

- Every route checks the RPC's genesis hash against the cluster (mainnet refused); errors cut URLs to their host.
- Read routes: CDN `s-maxage=3, stale-while-revalidate=10`, and an in-process cache: 5 s, 10 s for the ledger and the operator history, 1 s for a `?fresh=` read after a transaction (`lib/server/read-cache.ts`). While the RPC is busy the last good value is served, marked `x-chain-stale`.
- Every response: `X-Frame-Options: DENY`, `frame-ancestors 'none'`, `nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`. Pages: an enforced nonce CSP (`proxy.ts`, `lib/csp.ts`): a per-request nonce on every script, hashes for the static simulator, `connect-src 'self'`, `frame-ancestors 'none'`; the paths the proxy skips get `frame-ancestors 'none'` alone. No violation-report endpoint.

## Seed scenario

`scripts/seed.ts` drives a local validator into the demo's starting state. It is localnet only and refuses any non-local URL. Its header gives the amounts: a reserve funded with R$30,000 from the capital wallet through the queue, two guarantees with R$22,000 of cover, one paid guarantee fee, one swept month of issuer income with a remainder left in the income inbox, and one settled claim. The under-coverage scenario is a toggle (`bun scripts/localnet.ts scenario under-covered|normal`). `bun run localnet:up` starts the validator and runs the seed.

## Tests

- Vitest for formatting, view models, the gate preview against the client's math mirror, the composer and the guards.
- Playwright: one smoke suite against a seeded `solana-test-validator` that the suite starts itself, on the `short-delays` test build. No watch mode.

## Not in scope

Agencies, tenants, Pix integration, sign-in, i18n, mainnet.
