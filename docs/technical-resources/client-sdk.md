# Client SDK

This page is the integrator's guide to `@mutav-finance/mutav-protocol-solana`, the TypeScript client for the MUTAV reserve program. It shows how to derive addresses, read accounts, preview a fill, compose an instruction and read events. The client lives in [`clients/js`](../../clients/js/), is licensed MIT (Copyright (c) 2026 MUTAV), ships as ESM and is built on `@solana/kit`.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: function names and signatures from [`clients/js/src/`](../../clients/js/src/).

Client 0.4.0 matches the program on `main`. It cannot read a program other than the one on `main`; see [client versions](../status.md#client-versions).

The client **composes** instructions and **reads** accounts. It holds no keys and never signs. The caller signs: a capital provider with its wallet, the operator with the operator key, and the multisig members who approve a protocol-admin proposal.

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

The module list, with every exported helper, is kept in the [client README](../../clients/js/README.md#contents). This page shows how to use them.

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
// a.config (the ReserveConfig), a.state, a.vaultAuthority, a.shareMint,
// a.reserve, a.pendingDeposits, a.pendingRedemptions, a.claims, a.unsolicited, a.lockedShares,
// a.eventAuthority, a.protocol

const [deposit] = await findDepositRequestPda({ config: a.config, seq: 0n }, program);
const [redeem] = await findRedeemRequestPda({ config: a.config, seq: 0n }, program);

const inbox = await findIncomeInboxAddress({
  vaultAuthority: a.vaultAuthority,
  reserveMint,
  tokenProgram: address('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA'), // config.reserveTokenProgram
});
```

The record PDAs have short helpers in `pdas.ts`: `bookPda`, `guaranteePda`, `filingPda`, `adjustmentPda`, `pendingConfigPda`, `operatorKeyPda`, `unsolicitedReceiptPda` and `externalSlotPda`. An `IncomeReceipt` has three seed prefixes: `"fee"` for a guarantee fee (generated `findFeeReceiptPda`), `"income"` for an issuer statement (generated `findIncomeReceiptPda`) and `"unasked"` for a booking of unsolicited money or a backstop (`unsolicitedReceiptPda`). Seeds and sizes are in [Accounts](../architecture/accounts.md).

**`{ programAddress }` is required** by every hand-written PDA, read, event-decode and `initialize_protocol` helper (since 0.4.0, #151): a call without it throws `programAddress is required` instead of deriving under the declared id, which no cluster has to run. The generated builders, `find*Pda` functions and `isMutavError` still default to `MUTAV_PROGRAM_ADDRESS`: pass `{ programAddress }` to the builders and PDA functions, and use `isProgramError(error, message, programAddress, code)` from `@solana/kit` for errors of another deployment.

32-byte hashes, roots and seeds (`noticeRefHash`, `refHash`, allowlist roots and nodes, record and document hashes) are checked by the hand-written helpers and throw `<name> must be 32 bytes`; the generated encoders would zero-pad or truncate them. `expectBytes32(bytes, name)` applies the same check to an argument you pass straight to a generated builder.

## Reads

Every read helper takes `{ programAddress }` and, where it matters, `{ commitment, minContextSlot }`.

| Function | Returns |
|---|---|
| `fetchReserve(rpc, reserveIndex, { programAddress })` | `{ addresses, config, state, coverage }`. `config` is the `ReserveConfig` and `state` the `VaultState`. `coverage` is the specification's section 4 snapshot (stable assets, required coverage, surplus, free capital, liquid budget, net assets, mode and deficit) computed client-side. |
| `listGuaranteesByBook(rpc, { reserveConfig, agencyKey, from, to }, opts)` | The guarantees of one agency book with `agency_seq` in `[from, to)`, read by address. A missing account is a record that was closed and reclaimed. |
| `verifyAgencyBook(rpc, { reserveConfig, agencyKey, expectedCount }, opts)` | A report that checks an agency's `AgencyBook` against its guarantee records: the count of open guarantees, the sum of remaining cover and the sum of provisions. `expectedCount` is the agency's own count and is optional. |
| `fetchClaimFilingsForGuarantee(rpc, guarantee, opts)` | Every `ClaimFiling` of a guarantee that is still on chain, with its status (`FILED`, `PAID`, `WITHDRAWN` or `SETTLED`), `approvedAmount` (0 until `approve_claim`) and `approvedAt`. |
| `getDepositQueuePosition(rpc, config, seq, opts)`, `getRedeemQueuePosition(rpc, config, seq, opts)` | A request's place in its FIFO queue. |
| `fetchLiveDepositRequests(rpc, addresses, opts)`, `fetchLiveRedeemRequests(rpc, addresses, opts)` | Requests by address. A closed one reads `exists: false`, even if someone sent it lamports. |
| `fetchIncomeInbox(rpc, { vaultAuthority, config })` | The income inbox address, whether it exists, and its balance. The balance never counts toward NAV. |

Notes:

- **No helper scans every account of a type.** `fetchGuaranteesForReserve` and `fetchIncomeReceiptsForReserve` were removed. Guarantees are listed per agency through the book, by address, with `getMultipleAccounts`. Lists across a whole reserve come from an indexer that reads events (see [Reading events](#reading-events)).
- **One scan is left.** `fetchClaimFilingsForGuarantee` uses `getProgramAccounts` with a filter on the type and the guarantee, so it needs an RPC that serves it.
- **Per-agency figures** come from the agency's `AgencyBook` account, which holds its totals and its optional exposure limit.
- **Asset slots.** `coverage` reads the cached slot totals on `VaultState`, under the reserve's `maxValueAgeSecs`. `fetchReserve` does not read the external slot. On a reserve that has one (`config.adapterCount` above 0), fetch it at `externalSlotPda` and pass it to the previews.
- **Coverage ratio.** `coverage` is computed from the reserve's own `coverageRatioBps`. The program uses the higher of that and the protocol's `minCoverageRatioBps`. The two differ only if the protocol floor was raised above a reserve's ratio.

```ts
import { createSolanaRpc, address } from '@solana/kit';
import { fetchReserve, previewDepositFulfil } from '@mutav-finance/mutav-protocol-solana';

// A localnet validator with a seeded reserve. On devnet no reserve of the current program exists yet.
const rpc = createSolanaRpc('http://127.0.0.1:8899');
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
| `claimWindowPaid(state, now)`, `CLAIM_WINDOW_DAYS` | The sum of the 31 daily buckets after the roll `pay_claim` applies. A payment with no approval must fit `max_claim_per_period` with it. |
| `navPerShare`, `publishedNav` | `publishedNav` is the NAV `refresh` publishes, floored at 1. In the source on `main` it throws with no shares outstanding, as the program fails; in release 0.4.0 it returned `0n` (an unreleased breaking change, see the [changelog](../../clients/js/CHANGELOG.md)). |
| `isUnderwater(netAssets, sharesOutstanding)` | NAV per share below the smallest published unit with shares outstanding: both fills refuse with `ReserveUnderwater`. |
| `redeemSizeError(value, remainder, canonical, minRequest, maxRequest)` | The `request_redeem` size rule, with `SUB_MINIMUM_EXIT_FLOOR_DIVISOR`: `null`, `'RequestTooSmall'` or `'RequestTooLarge'`. |
| `computeCoverage` | Every spec §4 quantity from one snapshot, including total assets, stable assets, free capital, mode and deficit. |
| `afterCut`, `countedPar`, `settlementFloor`, `settlementFloorHolds` | What an asset slot counts after its markdown, cap and haircut, the settlement floor, and whether a balance left by a redemption fill or a move to custody holds it. |
| `takeSplit(amount, takeBps)` | Guarantee-fee take split. |
| `isValidIncomePeriod` | Income intake checks. |

Constants such as `NAV_SCALE`, `VIRTUAL_OFFSET`, `BPS_DENOMINATOR`, `MIN_COVERAGE_RATIO_BPS`, `U64_MAX` and the mode values are exported too. The NAV-move guard is not mirrored: the previews do not replay it.

## Previews

Previews answer "would this go through, and at what price?" before anyone signs. They apply the program's checks in the program's order. Every UI labels them as previews.

| Function | What it checks |
|---|---|
| `previewDepositFulfil(config, state, requests, { now, external })` | Returns `{ fills, stoppedBy }`. `requests` are BRS amounts or `{ assets, minSharesOut }`, head first. Checks the underwater refusal, zero-share fills and the owner's price limit, then prices each fill after the earlier ones. `stoppedBy` is `'ReserveUnderwater'`, `'RequestTooSmall'`, `'PriceLimitNotMet'`, one of the four external-slot stops (`externalDepositStop`) or `null`. Pause, halt, the NAV guard and the `max_tvl` cap are not replayed. |
| `previewRedeemFulfil(config, state, requests, { count, maxAssets, now, external })` | Returns `{ fills, stoppedBy }`. Pause (when `config.paused` is passed), mode, halt, required coverage, the underwater refusal, then per head: a head worth 0 BRS stops the batch (`'RequestTooSmall'`), the budget (`min(max_assets − paid, free_capital, liquid_budget)`, whole fills only, naming the binding term), with an `external` slot that holds value the settlement floor after the fill (`'InsufficientLiquidBalance'`) and the price limit. The NAV guard is not replayed. |
| `coverageFromAccounts(config, state, { now, external })` | The spec §4 snapshot from decoded accounts. Without `external` it counts the cached slot totals; with it the slot is valued at `now`, as `refresh` and the fills do. |
| `externalCounted(slot, brsBalance, now)` | What the external slot counts at `now`: at par, and after the haircut. |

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
  reserveConfig: r.addresses.config,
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

### Protocol-admin instructions

The protocol admin is a Squads v4 multisig, so its instructions are wrapped in a vault-transaction proposal. The multisig members check a proposal before they approve it ([Verify a proposal](../security/verify-proposal.md)). The program refuses a protocol-admin instruction in a transaction that advances a durable nonce.

- **Config changes.** `set_reserve_config` and `set_protocol_config` take only the params being changed: 1 to 26 `ReserveParam` values (`MAX_CONFIG_PARAMS`) or 1 to 4 `ProtocolParam` values, with no duplicates. `configParamsDiff` builds the reserve list. They apply a tightening at once and refuse a loosening. `reserveParamLoosens` and `protocolParamLoosens` tell which params must instead go through `propose_config_change` (at most 8 params, `MAX_PENDING_PARAMS`) and `activate_config_change`. A change of `coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer` or `max_value_age_secs` needs a `refresh` in the same slot (`RefreshRequired`); `configParamsNeedRefresh` says when to put `refresh` first in the same transaction.
- **The external slot.** On a reserve that has one, `withExternalSlot(ix, reserve, { programAddress })` adds the slot to `refresh`, `fulfil_deposits` and `fulfil_redeems`. Call it before you append the queue requests. `withPendingExternalSlot(ix, reserveConfig, params, { programAddress })` adds it to the three config-change instructions when `params` holds an external-slot param.
- **Destinations.** The payments, treasury, rent-collector, compliance and custody accounts change through `propose_destination` and `activate_pending_destination`, never through a config param.
- **Roles.** A new operator: `propose_operator`, then `accept_operator`. A new protocol admin: `propose_admin`, then `accept_admin`. A pauser when none is set: `propose_role`, then `accept_role`. Guardians: `set_guardians` for empty slots. Removing a pauser or a guardian is a `propose_config_change`. `withOperatorKeyMarkers(ix, keys, { programAddress })` appends the marker accounts that `propose_role`, `accept_role`, `propose_admin`, `accept_admin`, `set_guardians` and a guardian change need.
- **Fills.** `fulfil_deposits`, `fulfil_redeems` and `clear_fulfil_halt` take `nav_bounds`. Compose it from the NAV shown when the proposal is created: `navBoundsAround(nav, toleranceBps)`.
- **Claim approval.** `approve_claim(agency_key, agency_seq, notice_ref_hash, amount, expected_revision)`: `amount` is the filing's provision and `expected_revision` its `revision`, both read when the proposal is created. No cap change is bundled: a payment that would not fit the 31-day window pays from `ClaimFiling.approved_at` plus the config delay, unless the pauser or a guardian sends `veto_approval`.
- **Unsolicited money.** `getSkimInstruction` (`SKIM_*`), `getClassifyUnsolicitedInstruction`, `getBookUnsolicitedInstruction` (its receipt is at `unsolicitedReceiptPda`), `getReturnUnsolicitedInstruction` (`UnsolicitedSource`, with a hash of the original transfer in `ref_hash`, built by `returnRefHash`). `untrackedSurplus(state, balances)` previews what `skim` would move.

The arguments, checks and errors of each instruction are in the [Program reference](program-reference.md).

### Allowlist proofs

```ts
import { buildAllowlist, verifyAllowlistProof } from '@mutav-finance/mutav-protocol-solana';

const { root, proofs } = await buildAllowlist(owners); // root for set_allowlist_root, proofs per owner
const proof = proofs.get(owner)!;                      // eligibility: { __kind: 'Merkle', proof }
const ok = await verifyAllowlistProof(root, owner, proof);
```

Leaves and nodes are domain-separated and match the program's `allowlist::verify`. Proofs are at most 32 levels deep. The protocol admin publishes the root with `set_allowlist_root`; the app serves each owner's proof. `request_deposit` always checks it. `request_redeem` checks it only when the debited share account is empty: a holder exits without one.

## Reading events

The program emits each event as a self-CPI: an inner instruction to the program itself, signed by the event authority PDA, which only the program can sign for. Events are not in the transaction logs.

- **Decode.** `decodeMutavEvents(tx, { programAddress })` returns the events of one `getTransaction` result (`encoding: 'json'`, `maxSupportedTransactionVersion: 1`) in emission order. Each item has `name`, the decoded `event` and `data`, the raw bytes. A failed transaction yields none. An event the client cannot decode throws, unless you pass `onUndecoded`.
- **Order.** Sort a reserve's events by `eventSeq`. It starts at 1 and has no gap; `VaultState.eventSeq` is the last one. Sort protocol events by `configSeq`, counted on `ProtocolConfig.configSeq`. `RentWithdrawn` has no sequence number.
- **Prove you saw them all.** Start from 32 zero bytes and call `foldEvent(previous, eventSeq, data)` for each reserve event in order. The result must equal `VaultState.eventHash` at the same `eventSeq`. Protocol events are numbered and not hashed.
- **Closed records.** A guarantee or claim filing that was reclaimed is gone from the chain. Its last state is in `GuaranteeFinalized` or `ClaimFilingFinalized`, and `stateHash`, `filingHash` and `foldHistory` reproduce `VaultState.closedHistoryRoot`.

```ts
import { decodeMutavEvents, foldEvent } from '@mutav-finance/mutav-protocol-solana';

// txs = the reserve's transactions, oldest first, as getTransaction returns them.
let hash = new Uint8Array(32);
for (const tx of txs) {
  for (const e of await decodeMutavEvents(tx, { programAddress })) {
    if ('eventSeq' in e.event) hash = await foldEvent(hash, e.event.eventSeq as bigint, e.data);
  }
}
// hash must equal r.state.data.eventHash once every event up to r.state.data.eventSeq is folded.
```

This is why the client has no helper that scans every account of a type: such a scan cannot show records that were closed, and it does not scale. An indexer that folds the events can prove its list is complete. The event list is in the [Program reference](program-reference.md#events).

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

- [Client README](../../clients/js/README.md) and [changelog](../../clients/js/CHANGELOG.md)
- Client source: [`clients/js/src/`](../../clients/js/src/) (`pdas.ts`, `reads.ts`, `math.ts`, `preview.ts`, `config.ts`, `events.ts`, `records.ts`)
- Codama generation: [`scripts/generate-client.ts`](../../scripts/generate-client.ts); IDL compatibility: [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts)
- [Specification section 14.4, Client and IDL compatibility](../spec.md#144-client-and-idl-compatibility)
- [`@solana/kit`](https://github.com/anza-xyz/kit), [Codama](https://github.com/codama-idl/codama)
