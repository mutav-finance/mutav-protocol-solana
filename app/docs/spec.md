# MUTAV pilot app — spec

*2026-10-06. Built during Colosseum Crypto World's Fair (Sep 14 – Oct 12, 2026). Pattern: the mutav-pulse frontend (Next.js app reading the protocol through a typed client).*

## Purpose

A small web app that shows the MUTAV reserve program working on Solana devnet. It is built for two audiences:

- **Judges and investors**, who see the live reserve and the full guarantee flow run from the operator console.
- **MUTAV's team**, who runs the operator and admin actions from a connected wallet during the pilot demo.

It is a demo and reference app. Production surfaces (agency platform, KMS-backed operator, Auth0) stay in `mutav-app`, which will port these screens after the hackathon (mutav-app #369).

## Stack

- Next.js 16 (App Router), React 19, TypeScript, Bun, Tailwind 4, Radix / shadcn components, Vitest, Playwright.
- Solana: `@mutav-finance/mutav-protocol-solana` (Codama client, read helpers, math mirror, allowlist builder), `@solana/kit`, wallet-standard connection (Phantom, Solflare, Backpack). Squads v4 SDK for admin proposals.
- Brand: vendored from the `brand` repo into `branding/` via `bun brand:import` (never edited here).
- Deploy: Vercel, team `mutav`, at `reserve.mutav.finance` (the wildcard DNS already resolves).

## Rules

- **No keys.** The app composes transactions; the connected wallet signs. No secret material in the repo, env or code. Admin actions are Squads proposals, exported from `/admin` and signed by members' wallets in the Squads app; `/admin` never asks a wallet to sign an admin action. Role keys (pauser, guardians, a proposed key) and permissionless calls sign from the connected wallet.
- **Cluster by env:** `NEXT_PUBLIC_CLUSTER` = `localnet` (Surfpool / local validator seeded by the protocol's dry-run scripts) or `devnet`. Mainnet is refused.
- **Read the chain, don't mirror it.** Every number on screen comes from on-chain accounts via the client's read helpers. Previews (for example the coverage gate) use the client's math mirror and are labelled as previews.
- **Language:** English for the hackathon. MUTAV's guarantee is a *fiança*: say "guarantee fee", "claim payment", "reserve". Never "premium", "insurance", "policy", "yield vault".
- **Not open to public investment.** The pilot runs on MUTAV's own capital. Capital requests are gated by the on-chain allowlist (KYC off-chain); in the pilot the allowlisted capital provider is MUTAV's capital wallet. Copy mentions it where it covers access. Separately, every page (and `public/simulator.html`) carries the demo banner (`components/DemoBanner.tsx`): pilot demo, **not open to public investment**, capital participation only through a regulated vehicle to eligible investors. That is the legal floor (founder decision, 2026-10-11); never remove or soften it until the regulated vehicle is live.
- **Wallets send; the app relays only on localnet.** On devnet the wallet signs and sends (`solana:signAndSendTransaction`) and the app confirms through its read endpoint; `/api/tx/send` relays signed bytes on localnet only (MUTAV, the configured Squads multisig and Compute Budget instructions; 4 KB body cap).
- **Roles are explicit.** Every page tags each action and each number with the role that signs or owns it: Reserve Admin, Operator, Investor (or Anyone for cranks), one colour and one shape per role (`lib/roles.ts`, `components/RoleTag.tsx`).

## Routes

### `/` Redirect

- No app landing: MUTAV's landing is https://www.mutav.finance. `/` permanently redirects to `/reserve`, so reserve.mutav.finance opens on Transparency.
- The nav logo links to `/reserve`; the footer links out to mutav.finance.

### `/reserve` Public transparency

Read-only, no wallet needed. Tabs: Overview (`/reserve`), Coverage, Claims, Capital (`/reserve/capital`: money flows, the dated ledger and the capital queue; `/reserve/flows` and `/reserve/queue` permanently redirect there), Risks, Verify.

Money: BRS primary; US$ hint from PTAX/BCB, display only. Every amount shows in BRS; the main figures here and on `/capital` carry a small muted `≈ US$ X` at the latest Banco Central PTAX selling rate (BRS = BRL 1:1), with one source line ("US$ at PTAX (Banco Central do Brasil), dd/mm/yyyy. Display only; the reserve holds BRS."). Without a rate the hints and the line are hidden. Nothing about the rate feeds a transaction.

- **Health:** `stable_assets`, `coverage_required`, surplus, `free_capital`, NAV per share, shares outstanding, `mode` (Normal / UnderCovered), `fulfil_halted`, paused, last refresh.
- **Incident display:** while the program is paused, the reserve token account is frozen, the reserve is under-covered or queue fills are halted, every tab shows one strip saying what is stopped and the chain time of the snapshot on screen (a freeze of the reserve token account or of the payments account stops claim payments too, and the strip says so). After a failed read, or on a last-good answer while the RPC is busy, the header line never says "Live", drops the pulse and names the snapshot time; a panel showing its last good accounts or history read says so. `/operator`, `/admin` and `/capital` build transactions and show the same strip: what is stopped, and, while one of their reads is behind, that the figures may be out of date.
- **Coverage:** remaining cover by guarantee (default and exit legs), active guarantee count, per-agency exposure.
- **Claims timeline:** each claim with on-chain timestamps for filed → paid → settled, and the PIX settlement hash. This is the "proven speed" view (the payout SLA is the operator platform's, ADR 0019).
- **Money flows:** guarantee fees in (net to reserve, take to treasury), issuer income in (Nora's revenue share, swept per statement by `sweep_income`, ADR 0017) and the untracked income-inbox balance, claim payments out, deposits and redemptions. The Overview shows guarantee fees and issuer income as two lifetime totals (`fees_in_total`, `income_total`) with their shares, never as one summed figure.
- **Capital queue:** pending deposits and redemptions in FIFO order.
- **Disclosures:** BRS is issued by Nora; its freeze authority is a single Nora wallet; a freeze stops outflows until thawed. Pilot capital is MUTAV's own. Built-later features (partial fills, claim notices, adapters).
- A "Refresh" button that sends the permissionless `refresh` instruction from any connected wallet.
- **Verify:** the program and its upgrade authority (read from the program's `ProgramData` account and compared with the Reserve Admin key, never assumed: a separate key is the design of ADR 0020, the same key is shown as a deviation, and a failed read shows "unknown", never an older value), the Reserve Admin, pauser, operator, capital wallet and each set guardian as public keys, both mints and every token account, each linked to a Solana explorer (devnet). Public keys only: no holder names, devices or signing logistics. Then the published reviews as dated rows (`lib/reviews.ts`, a copy of `docs/reviews/README.md` checked by a unit test), under the plain status: the program is unaudited, the reviews are internal, and no independent audit has been completed yet.

### `/operator` Operator console

During the launch and the hackathon MUTAV's team operates the reserve by hand from this page with the operator wallet; later mutav-app's backend sends the same instructions with a KMS-held key. Anyone can read it; actions are enabled only when the connected wallet is `VaultConfig.operator` (localnet and devnet: the wallet signs).

- **Limits now:** the claim-payment cap window (the last 31 days of `claim_day_buckets` vs `max_claim_per_period`, `max_claim_per_call`; ADR 0019), free capital for new guarantees.
- **Live figures:** reserve balance, coverage required, free capital, set aside for claims and the published share price (labelled as on `/reserve`, BRS with the US$ hint), the mode, and a permissionless **Refresh on-chain**. `/demo` redirects here.
- **Console:** a form per operator instruction, each with its on-chain bound shown before signing and the gate preview where it applies. `sweep_income` (ADR 0017) shows the income-inbox balance and previews the split; it sweeps exactly the amount on a Nora statement.
- **Responsibilities:** each instruction, what is done by hand today and what will trigger it in the backend; undocumented triggers say "triggered by the MUTAV platform".
- **Close reasons:** `close_guarantee` takes RELEASED (the lease ended) or VOID (registered in error; refused once anything was paid). Demo agency ids are opaque random ids the operator keeps, and `refs_hash` is salted with a salt it keeps (ADR 0019 decision 8).
- **Recent activity:** the operator key's last MUTAV transactions, and the last operator `accept_role` (role = 1) in VaultConfig's recent history, when the RPC keeps history.
- **Safety:** what bounds a compromised operator key (caps, fixed payments account, `revoke_operator`, admin-only config).

### `/capital` Capital queue (was `/investor`)

Read by anyone; actions gated on the allowlist.

- **Allowlist status** of the connected wallet: its Merkle proof (client `buildAllowlist` over `ALLOWLIST`) checked with `verifyAllowlistProof` against `VaultConfig.investor_allowlist_root`. States: allowlisted, not listed (KYC is done off-chain), root unset, list mismatch.
- **Position:** reserve shares, value at NAV now (math mirror, labelled preview), BRS in the wallet, waiting deposits and redemptions.
- **Queue entries** of the wallet, with `cancel_deposit`, `claim_shares`, `cancel_redeem`, `claim_assets` where the request's state allows them (owner only, no proof).
- **New requests:** `request_deposit`, `request_redeem`, the proof built by the server, each with an optional price limit (`min_shares_out`, `min_assets_out`; 0 = none; a "preview − 1%" shortcut) and "Redeem all". A request that heads its queue and would not fill now says why (preview). Demo: the request form is visible to every visitor; on-chain actions stay allowlist-gated (holders can always redeem, ADR 0023). Before launch, set `CAPITAL_FORMS_PUBLIC` (`lib/flags.ts`, env `NEXT_PUBLIC_CAPITAL_FORMS_PUBLIC=false`) false to show the form only to allowlisted wallets (holders get redeem only).

### `/admin` Admin console

For Squads members. A sticky in-page nav (General controls · Money in & out · Allocation) over three sections; every parameter lives with the thing it governs, and each control lives in exactly one place. `/admin` holds **no admin authority**: it never asks a wallet to sign an admin-multisig action (#152; founder decision 2026-12-06). Every admin change is a **Squads vault-transaction proposal**: `/admin` composes it server-side and exports the vault transaction message (the legacy message bytes alone, base58, the vault as fee payer and only signer, no lookup tables: what the Squads TX Builder's "Import base58 encoded tx" reads), a draft `verify-proposal` intent and the command; one member creates the proposal by importing the export into the Squads app, without approving; members approve, reject, cancel and execute in the Squads app, after checking each proposal locally with `bun run verify-proposal` at the repo root ([`docs/security/verify-proposal.md`](../../docs/security/verify-proposal.md)) (audit #2, NEW-R3-1 / NEW-R3-2; founder decision 2026-10-29), and `/admin` shows each proposal decoded, read-only, as a cross-check. Actions the admin multisig does not sign are signed by the connected wallet on every cluster (Julia 2026-12-10; `components/admin/WalletSign.tsx`): role keys (`pause`, `revoke_operator`, `cancel_cover_adjustment`, `cancel_destination`, `veto_config_change`, `veto_admin`, `accept_role`, `accept_admin`; enabled only for a wallet holding the key) and permissionless calls (`refresh`, `advance_queue_head`, `skim`, `activate_config_change`, `activate_destination`). `/api/tx/build` refuses admin-multisig kinds off localnet; the program checks every signer; `set_config` controls write only their own fields and carry the rest over from on-chain. With no Squads vault as the admin, nothing can be exported.

- **General controls** (`#general`), the cross-cutting settings:
  - **Emergency** strip: paused, fulfil halted, operator active or revoked; `pause` and `revoke_operator` (pauser key, a guardian for `pause`, or admin; the connected wallet signs, no time lock), `unpause` and `clear_fulfil_halt` (Reserve Admin, through Squads). `clear_fulfil_halt`'s default NAV bounds centre on the published NAV (`navPerShare` floored at 1, 0 with no shares), which it checks; fills centre on the conversion NAV.
  - **Watch · last 24 hours:** the operator key's registrations, closes, filings, payments and fees from the accounts' timestamps, and red flags on the payments account (owner change against `PAYMENTS_OWNER`, operator-owned, delegate, close authority, frozen).
  - **Roles & multisig:** the Squads status, time lock and every live proposal (scanned back 256 indices; Approved ones count even below the stale index) plus the last finished ones. Every argument is shown open, red flags first: role keys (`propose_role`, `propose_admin`), payments and treasury account changes, guardian changes, `set_config` values that loosen a risk setting (a raised `fee_take_bps`, which moves more of each guarantee fee out of the reserve to the treasury through `contribute_fees`, or a raised `max_tvl`, `max_cover_per_guarantee`, `max_claim_per_call`, `max_claim_per_period`, `max_request` or `max_nav_move_bps`; a lowered coverage ratio, `stress_buffer` or `min_request`) or change the capital wallet, the feature flags, `max_queue_wait_secs` or `max_reinstate_age` (0 → non-zero turns a fallback on) (A-R3-3); every field a `set_config` writes is listed, those equal to the on-chain value marked "same as on-chain now"; `unpause` and `revoke_pauser` signed by the vault are flagged, and every Squads config action with its arguments (`AddMember` key and permissions, `RemoveMember`, `ChangeThreshold`, `SetTimeLock`, `AddSpendingLimit` fields, `RemoveSpendingLimit`, `SetRentCollector`; NEW-R3-2). On devnet each open proposal links to the Squads app (no deep link: the text names the multisig and the index) with the note to run `bun run verify-proposal` first; the panel has no vote or execute button on any cluster. Before executing a `set_config`, members confirm its diff still holds; the export → create → approve → execute flow explained once; the roles; a role change is a `propose_role` proposal (an unexpired handover to another key is cancelled first with `cancel_pending`, in the same proposal), then the new key signs `accept_role` itself, outside `/admin` (a proposed operator from `/operator`, only after the config delay, ADR 0040; **Pending handovers** lists each one with its ready time, ADR 0020); the admin can cancel a pending handover (`cancel_pending`).
  - **Coverage & reserve limits:** coverage ratio c, `max_tvl`, `max_cover_per_guarantee`; one `set_config` (no per-agency cap, ADR 0019). A change to c, `max_nav_move_bps` or `stress_buffer` is proposed as `refresh` → `set_config` → `refresh`, so the mode reflects the new values when it executes.
  - **Allowlist & accounts:** allowlist root, treasury, payments, mints; `set_allowlist_root` (the root of the server's `ALLOWLIST`, the list the proofs come from; a browser-sent list must match it), `set_payments_account`.
- **Money in & out** (`#money`): each flow with its settings. Operator and Investor steps are one-line context rows (role tag, live total, link to `/operator`, `/investor` or `/reserve`); charts stay on `/reserve`.
  - Fill proposals carry `nav_bounds` from a tolerance field (default ±1% around the conversion NAV) and show why each queue head would not fill now (needed vs available, price limit, under-coverage, TVL, halt, pause; preview). Deposit fills stop before the first request whose owner is off the current allowlist.
  - In: **deposits** (`fulfil_deposits`; `min_request`, `max_request`), **guarantee fees** (`fee_take_bps`), **BRS issuer income** (Nora → inbox → `sweep_income`; inbox balance, swept total, last statements; `income_take_bps`, fail-closed cap 0 until spec §12 Q47).
  - Out: **redemptions** (`fulfil_redeems`, gated by free capital; whole fills), **claim payments** (`max_claim_per_call`, `max_claim_per_period` over 31 days; above the per-call cap only the amount the admin approved with `approve_claim`, ADR 0021; an approved payment skips the period cap and still counts in the 31 days, so no cap raise is needed, ADR 0039). The admin parks a stuck queue head (`cancel_deposit` / `cancel_redeem` as admin, ADR 0030); anyone sends `advance_queue_head`, outside `/admin`.
- **Allocation** (`#allocation`, alias `#reserve-assets`): "BRS today, more assets through adapters" (ADR 0018). Composition shows BRS plus the income inbox kept apart, "100% BRS (pilot)", with the settlement floor as a marker ("Min in BRS (settlement token): 100%"). **Expand with adapters** explains how a new asset is added (upgrade with the adapter instructions; whitelist an adapter with its cap, share limit and own price feed; lower the settlement floor; allocate and deallocate within the gates), lists TESOURO as the first candidate with its blocker (no Etherfuse BRS path), and shows the per-adapter table (`VaultConfig.adapters`: cap, share limit, price feed, allocated) and the planned instructions. Controls: "Min held in the settlement token" (composed as `caps.min_settlement_bps`; the program stores its complement `caps.max_allocated_bps`, read through the client's `minSettlementBps`), and the per-adapter price feed and share limit (`AdapterEntry.max_share_bps`, reserved before the freeze) shown as planned.

## Hardening

- Every route checks the RPC's genesis hash against the cluster (mainnet refused); errors cut URLs to their host.
- Read routes: CDN `s-maxage=3, stale-while-revalidate=10`, and an in-process cache (3 s; 1 s for a `?fresh=` read after a transaction).
- Every response: `X-Frame-Options: DENY`, `frame-ancestors 'none'`, `nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`. Pages: an enforced nonce CSP (`proxy.ts`, `lib/csp.ts`): a per-request nonce on every script, hashes for the static simulator, `connect-src 'self'`, `frame-ancestors 'none'`; the paths the proxy skips get `frame-ancestors 'none'` alone. Enforced since audit #2 (A-R3-1); no violation-report endpoint.
- A Vercel WAF rate limit is staged in `docs/waf-rule.md`, applied only once confirmed.

## Seed scenario

A script (`scripts/seed.ts`, localnet and devnet) that drives the program into the demo's starting state: a funded reserve from the capital wallet, a few guarantees (at c = 0.25, as on devnet; ADR 0028), one paid fee, one swept month of issuer income with a remainder left in the income inbox, and an under-coverage scenario for step 5. It reuses the protocol's devnet scripts and outputs unsigned transactions where admin authority is needed.

## Tests

- Vitest for formatting, view models and the gate preview against the client's math mirror.
- Playwright for the four routes against a seeded localnet (Surfpool), no watch mode.

## Not in scope

Agencies, tenants, PIX integration, Auth0, i18n, mainnet.
