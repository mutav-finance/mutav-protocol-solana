# Client SDK

`@mutav-finance/mutav-protocol-solana` is the TypeScript client for the `mutav` program. It lives in [`clients/js`](../../clients/js/), is licensed MIT (Copyright (c) 2026 MUTAV), ships as ESM and is built on `@solana/kit`.

It **composes** instructions and **reads** accounts. It holds no keys and never signs. The caller signs: a capital provider's wallet, an operator key in the MUTAV platform, or the admins' wallets through a Squads proposal.

## Guarantees the package makes

| Property | How it is enforced |
|---|---|
| No signing code | A CI script ([`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh)) fails on secret-key or signing APIs in the source. It also runs on the app and scripts, with an allowlist. |
| Generated code matches the program | The Codama client is regenerated from the Anchor IDL in the same PR as any IDL change. CI fails on a diff. |
| Math matches the program | Shared test vectors computed by the program crate (`tests/fixtures/client/vectors.json`) are checked by both the Rust tests and the client's Bun tests. They cover the math, the coverage figures, PDAs, allowlist proofs and the encoding of every instruction. |
| Compatible upgrades | Appended instructions, accounts, events or errors, and fields carved from padding, ship as a minor version. Existing instructions and events never change shape. |

## Install

The package is not on npm yet. Each release is a GitHub Release asset, cut from an `sdk-vX.Y.Z` tag after an approval step; depend on its tarball URL ([client README](../../clients/js/README.md#installing), [releasing](../../clients/js/README.md#releasing)):

```json
"@mutav-finance/mutav-protocol-solana": "https://github.com/mutav-finance/mutav-protocol-solana/releases/download/sdk-vX.Y.Z/mutav-finance-mutav-protocol-solana-X.Y.Z.tgz"
```

`@solana/kit` is a peer dependency. Node 20 or later.

## Modules

| Module | Contents |
|---|---|
| `generated/` | Codama output from the Anchor IDL: one builder per instruction (`get<Name>Instruction` and `get<Name>InstructionAsync`), account decoders and fetchers, events, errors, `MUTAV_PROGRAM_ADDRESS` and the PDAs the IDL can describe. Do not edit. |
| `pdas` | `protocolPda`, `reservePda`, `productPda`, `bookPda`, `guaranteePda`, `filingPda`, `adjustmentPda`, `pendingConfigPda`, `operatorKeyPda`, `findReserveAddresses(reserveIndex, { programAddress })`, `findDepositRequestPda`, `findRedeemRequestPda` (seeded by queue `seq`), `findOwnerTokenAddress` (the owner's associated token account, the only destination of cancels and claims), `findIncomeInboxAddress` (the token program is required). |
| `reads` | `fetchReserve(rpc, reserveIndex, { programAddress })`, `listGuaranteesByBook` and `verifyAgencyBook`, claim-filing scans, queue positions, the income inbox balance. |
| `math` | Exact `bigint` mirror of the program's math and coverage code (`math.rs`, `coverage.rs`, the redeem size rule). |
| `preview` | Previews of `fulfil_deposits` and `fulfil_redeems`, applying the program's checks in program order. |
| `allowlist` | Domain-separated Merkle leaves and nodes, `buildAllowlist`, `verifyAllowlistProof`. |
| `initialize` | `getInitializeProtocolInstructionForProgramAsync`: `initialize_protocol` with `programData` derived from the given `programAddress` (#151). |
| `records` | Record hashes mirroring the program's `hashing.rs` (ADR 0036): `stateHash`, `filingHash`, `agencyKey`, `foldHistory`. |
| `events` | `decodeMutavEvents`: reads the self-CPI events for indexers (ADR 0036 decision 14). |
| `refs` | The document layer behind `refs_root` (ADR 0036 decision 15): leaves, roots and proofs (`refsRoot`, `refProof`, `verifyRefProof`). |
| `returns` | The off-chain record check of a `return_unsolicited` (ADR 0024): `returnRefHash`, `returnTransferProblems`. |
| `config` | Helpers for sparse `set_reserve_config` / `propose_config_change` lists (`configParamsDiff`, `configParamsNeedRefresh`, `MAX_CONFIG_PARAMS`; `reserveParamLoosens` and `protocolParamLoosens` tell which changes must wait the config delay), `nav_bounds` (`navBoundsAround`, `ANY_NAV`) and `capsInputFromConfig` for `init_reserve`. |

## PDAs

```ts
import { address } from '@solana/kit';
import {
  findReserveAddresses,
  findDepositRequestPda,
  findRedeemRequestPda,
  findIncomeInboxAddress,
} from '@mutav-finance/mutav-protocol-solana';

const program = { programAddress: address('<the deployment's program id>') };
const reserveMint = address('BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4');
const a = await findReserveAddresses(0, program); // reserve_index 0
// a.config, a.state, a.vaultAuthority, a.shareMint, a.reserve,
// a.pendingDeposits, a.pendingRedemptions, a.claims, a.unsolicited, a.eventAuthority

const [deposit] = await findDepositRequestPda({ config: a.config, seq: 0n }, program);
const [redeem] = await findRedeemRequestPda({ config: a.config, seq: 0n }, program);

const inbox = await findIncomeInboxAddress({
  vaultAuthority: a.vaultAuthority,
  reserveMint,
  tokenProgram: address('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA'), // config.reserveTokenProgram
});
```

The record PDAs (`Guarantee`, `ClaimFiling`, `IncomeReceipt` under its `"income"` and `"fee"` seed prefixes) come from the generated `pdas` module.

**`{ programAddress }` is required** by every hand-written PDA, read, event-decode and `initialize_protocol` helper (since 0.4.0, #151): a call without it throws `programAddress is required` instead of deriving under the declared id, which no cluster has to run. The generated builders, `find*Pda` functions and `isMutavError` still default to `MUTAV_PROGRAM_ADDRESS`: pass `{ programAddress }` to the builders and PDA functions, and use `isProgramError(error, message, programAddress, code)` from `@solana/kit` for errors of another deployment.

32-byte hashes, roots and seeds (`noticeRefHash`, `refHash`, allowlist roots and nodes, record and document hashes) are checked by the hand-written helpers and throw `<name> must be 32 bytes`; the generated encoders would zero-pad or truncate them. `expectBytes32(bytes, name)` applies the same check to an argument you pass straight to a generated builder.

## Reads

| Function | Returns |
|---|---|
| `fetchReserve(rpc, reserveMint)` | `{ addresses, config, state, coverage }`. Config and state are read in one `getMultipleAccounts` call, so they come from the same slot. `coverage` is the program's spec §4 snapshot (stable assets, required coverage, surplus, free capital, liquid budget, net assets, mode) computed client-side. |
| `fetchGuaranteesForReserve(rpc, config)` | Every `Guarantee` of the reserve. Each account is kept only if it is the PDA of `(config, id)`. |
| `fetchClaimFilingsForGuarantee(rpc, guarantee)` | Every `ClaimFiling` of a guarantee, with its status (`FILED`, `PAID`, `SETTLED`; `WITHDRAWN` is reserved for a later upgrade), payment and settlement fields. `approved_amount` (0 until the admin's `approve_claim`) and `revision`. |
| `getDepositQueuePosition(rpc, config, seq)`, `getRedeemQueuePosition(rpc, config, seq)` | A request's place in its FIFO queue. |
| `fetchIncomeInbox(rpc, { vaultAuthority, config })` | The income inbox address, whether it exists, and its balance. Untracked: it never counts toward NAV. |
| `fetchIncomeReceiptsForReserve(rpc, config)` | One receipt per booked inflow, with its `kind`: issuer statement (0), guarantee fee (1), unsolicited (2) or backstop (3) (`INCOME_KIND_*`). |

Scans use `getProgramAccounts` with a discriminator filter, so they need an RPC that serves it. Per-agency figures are derived from the `agency_id` of guarantee accounts; the program keeps no per-agency account.

```ts
import { createSolanaRpc, address } from '@solana/kit';
import { fetchReserve, previewDepositFulfil } from '@mutav-finance/mutav-protocol-solana';

const rpc = createSolanaRpc('https://api.devnet.solana.com');
const r = await fetchReserve(rpc, 0, { programAddress: address('<the deployment's program id>') }); // reserve_index 0
console.log(r.coverage.freeCapital, r.state.data.navPerShare);
const { fills, stoppedBy } = previewDepositFulfil(r.config.data, r.state.data, [1_000_000_000n]);
```

## Math mirror

Same formulas, same rounding, same failure points as the program. Functions throw `MathOverflowError` where the program fails with `MathOverflow`. See [Math reference](math-reference.md) for every formula.

| Function | Mirrors |
|---|---|
| `mulDiv(a, b, d, 'down' \| 'up')` | The program's `mul_div` in `u128`. |
| `sharesFor`, `assetsFor`, `conversionNav` | Share pricing of deposit and redemption fills. |
| `coverageRequired`, `stressTerm`, `surplus`, `liquidBudget`, `netAssets` | Required coverage, including the stress-buffer term, and the quantities derived from it. |
| `claimWindowPaid(state, now)`, `CLAIM_WINDOW_DAYS` | The sum of the 31 daily buckets after the roll `pay_claim` applies, to check a payment against `max_claim_per_period`. |
| `navPerShare`, `publishedNav` | Published NAV, floored at 1 when shares exist. |
| `isUnderwater(netAssets, sharesOutstanding)` | NAV per share below the smallest published unit with shares outstanding: both fills refuse with `ReserveUnderwater`. |
| `redeemSizeError(value, remainder, canonical, minRequest, maxRequest)` | The `request_redeem` size rule, with `SUB_MINIMUM_EXIT_FLOOR_DIVISOR`: `null`, `'RequestTooSmall'` or `'RequestTooLarge'`. |
| `computeCoverage` | Every spec §4 quantity from one snapshot, including stable assets, free capital, mode and deficit. |
| `takeSplit(amount, takeBps)` | Guarantee-fee take split. |
| `isValidIncomePeriod` | Income intake checks. |

Constants such as `NAV_SCALE`, `VIRTUAL_OFFSET`, `BPS_DENOMINATOR`, `MIN_COVERAGE_RATIO_BPS`, `U64_MAX` and the mode values are exported too. The NAV-move guard is not mirrored: the previews do not replay it.

## Previews

Previews answer "would this go through, and at what price?" before anyone signs. They apply the program's checks in the program's order. Every UI labels them as previews.

| Function | What it checks |
|---|---|
| `previewDepositFulfil(config, state, requests)` | Returns `{ fills, stoppedBy }`. `requests` are BRS amounts or `{ assets, minSharesOut }`, head first. Checks the underwater refusal, zero-share fills and the owner's price limit, then prices each fill after the earlier ones. `stoppedBy` is `'ReserveUnderwater'`, `'RequestTooSmall'`, `'PriceLimitNotMet'` or `null`. Pause, halt, the NAV guard and the reserve-size cap are not replayed. |
| `previewRedeemFulfil(config, state, requests, { count, maxAssets })` | Returns `{ fills, stoppedBy }`. Pause (when `config.paused` is passed), mode, halt, required coverage, the underwater refusal, then per head: a head worth 0 BRS stops the batch (`'RequestTooSmall'`), the budget (`min(max_assets − paid, free_capital, liquid_budget)`, whole fills only, naming the binding term) and the price limit. The NAV guard is not replayed. |
| `coverageFromAccounts(config, state)` | The spec §4 snapshot from decoded accounts. |

## Composing instructions

The generated builders return an unsigned instruction. The `Async` variants resolve default PDAs (state, escrow accounts, event authority) from the seeds in the IDL. Pass a `TransactionSigner` from the wallet for the signer account; the client never creates one from secret material.

```ts
import {
  findDepositRequestPda,
  getRequestDepositInstructionAsync,
} from '@mutav-finance/mutav-protocol-solana';

// programAddress = the deployment's program id, r = await fetchReserve(...), wallet = the connected wallet's TransactionSigner,
// ownerBrsAccount = the owner's BRS token account, proof = the owner's allowlist proof.
const seq = r.state.data.nextDepositSeq;
const [depositRequest] = await findDepositRequestPda({ config: r.addresses.config, seq }, { programAddress });

const ix = await getRequestDepositInstructionAsync({
  owner: wallet,
  config: r.addresses.config,
  depositRequest,
  source: ownerBrsAccount,
  reserveMint: r.config.data.reserveMint,
  eventAuthority: r.addresses.eventAuthority,
  program: programAddress,
  assets: 1_000_000_000n, // R$1,000
  minSharesOut: 0n, // the owner's price limit; 0 = none
  eligibility: { __kind: 'Merkle', proof },
}, { programAddress });
// Build a transaction message with ix and hand it to the wallet to sign and send.
```

Account and argument names follow the generated builder. Read them from its input type.

### Request sequence races

Deposit and redeem request PDAs are seeded by the global queue `seq`. If two requests are sent at the same time, one fails because the account is already in use. The client re-reads `next_deposit_seq` or `next_redeem_seq` and retries with the next seq.

### Admin instructions

Admin instructions are signed by the admin multisig's vault, so they are wrapped in a Squads v4 vault-transaction proposal. Members create it in the admin console and approve and execute it in the Squads app, after checking it locally with `bun run verify-proposal` ([Verify a proposal](../security/verify-proposal.md)) and after the time lock.

- `set_config`: pass only the `ConfigParam` values being changed, at least 1, at most 16 and no duplicates (`configParamsDiff` builds the list). The program validates the whole resulting config. A change of `coverage_ratio_bps`, `max_nav_move_bps` or `stress_buffer` needs a `refresh` in the same slot (`RefreshRequired`); `configParamsNeedRefresh` tells the console to put `refresh` first in the same transaction. The admin console lists the edited fields in the proposal memo.
- `set_payments_account`, `set_treasury_account`, `set_allowlist_root`, the role handover (`propose_role`, `propose_admin`, `cancel_pending`, `revoke_pauser`) and `set_guardians` are separate instructions, never part of `set_config`.
- `fulfil_deposits`, `fulfil_redeems` and `clear_fulfil_halt`: compose `nav_bounds` from the NAV the signers see when the proposal is created (`navBoundsAround(nav, toleranceBps)`).
- `approve_claim(notice_ref_hash, amount, expected_revision)`: `amount` is the filing's provision and `expected_revision` its current `revision`, read when the proposal is created. No cap raise is bundled (ADR 0039): a payment that would not fit the 31-day window pays from `ClaimFiling.approved_at` plus the config delay, unless the pauser or a guardian sends `veto_approval`.
- Unsolicited money (ADR 0024): `getSkimInstruction` (`SKIM_*`), `getClassifyUnsolicitedInstruction`, `getBookUnsolicitedInstruction` (receipt at `findIncomeReceiptPda`), `getReturnUnsolicitedInstruction` (`UnsolicitedSource`; the original transfer's signature in `ref_hash`); `untrackedSurplus(state, balances)` previews what `skim` would move.

### Allowlist proofs

```ts
import { buildAllowlist, verifyAllowlistProof } from '@mutav-finance/mutav-protocol-solana';

const { root, proofs } = await buildAllowlist(owners); // root for set_allowlist_root, proofs per owner
const proof = proofs.get(owner)!;                      // eligibility: { __kind: 'Merkle', proof }
const ok = await verifyAllowlistProof(root, owner, proof);
```

Leaves and nodes are domain-separated and match the program's `allowlist::verify`. Proofs are at most 32 levels deep. The admin publishes the root with `set_allowlist_root`; the app serves each owner's proof. `request_deposit` always checks it. `request_redeem` checks it only when the debited share account is empty: a holder exits without one.

## Versioning

| Change in the program | Client release |
|---|---|
| New instruction, account, event or error (appended) | Minor version |
| Field carved from `_reserved` | Minor version; existing offsets unchanged |
| Changed arguments or accounts of an existing instruction | Not allowed. A `_v2` instruction is added instead. |
| Changed event fields | Not allowed. A new event is added instead. |

An `idl-compat` CI job diffs the IDL against the last release and fails on any change that is not allowed. Indexers should decode accounts by discriminator and skip unknown event discriminators.

## Running the client tests

```sh
cd clients/js && bun test
```

After a deliberate program change, the vectors are regenerated from the program crate; see the [client README](../../clients/js/README.md#parity-with-the-program).

## Sources

- [Client README](../../clients/js/README.md)
- Client source: [`clients/js/src/`](../../clients/js/src/) (`pdas.ts`, `reads.ts`, `math.ts`, `preview.ts`, `allowlist.ts`, `config.ts`)
- Client tests: [`clients/js/test/`](../../clients/js/test/)
- Codama generation: [`scripts/generate-client.ts`](../../scripts/generate-client.ts); IDL compatibility: [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts)
- [Specification §14.4 Client and IDL compatibility](../spec.md#144-client-and-idl-compatibility)
- [`@solana/kit`](https://github.com/anza-xyz/kit)
- [Codama](https://github.com/codama-idl/codama)
- [Squads v4 documentation](https://docs.squads.so/)

## Decisions

- [ADR 0002: Core program and capped adapters](../decisions/0002-core-program-and-capped-adapters.md)
- [ADR 0004: On-chain NAV with internal accounting](../decisions/0004-onchain-nav-internal-accounting.md)
- [ADR 0011: Phase-2 instant exit and upgrade readiness](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md) (client and IDL compatibility)
- [ADR 0017: BRS income intake](../decisions/0017-brs-income-intake.md) (income inbox derivation)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md) (per-agency, payout and holder accounts removed)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md) (claim statuses, 31-day window)
- [ADR 0022: Coverage: stress buffer and underwater reserve](../decisions/0022-coverage-stress-buffer-underwater-reserve.md) (amends 0016)
- [ADR 0023: Capital flows and exit rights](../decisions/0023-capital-flows-and-exit-rights.md) (`nav_bounds` composed by the admin console, sequence retry)
- [ADR 0024: Unsolicited money and backstop contributions](../decisions/0024-unsolicited-money-and-backstop.md) (receipt kinds, `UnsolicitedSource`)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md) (sparse `set_config`)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md) (`isUnderwater`, `redeemSizeError`, preview stop reasons)
