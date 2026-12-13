# Map every official Solana standard to MUTAV

> Moved from the founders' workspace on 2026-12-11; dated research, not a spec — decisions live in [docs/decisions/](../decisions/).

*Research date: 3 December 2026. Scope: every Solana Improvement Document (SIMD), every program and interface in the official Solana Program Library (`solana-program` GitHub org), every Token-2022 extension type, every sRFC, and the wallet, app and developer specs, with status as of mainnet slot ~477.1M (epoch 1104). Activation dates come from mainnet feature accounts read over RPC, not from the SIMD repo's `status` field. Raw notes are kept in the founders' workspace. MUTAV context: Anchor 1.2.2 reserve program in `mutav-protocol-solana` (devnet only), Squads v4 as upgrade authority and protocol admin, Codama TS client, reserve holding BRS (classic SPL Token) and USD stables, pilot web app with wallet connect and a verify page, time rules in unix timestamps.*

> **Since this research (2026-12-13):** the pilot reserve holds BRS only and accepts other assets only through adapters ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md)); it holds no USD stables. MUTAV does issue reserve shares: a classic SPL share mint, with `LOCKED_MIN_SHARES` (10 shares) locked at `init_reserve` ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) d1), so the sRFC 40 recommendations below apply to it now.

Of roughly 150 merged SIMDs, about 85 are live on mainnet, and only two force MUTAV to act before mainnet. **SIMD-0500 will stop the deployment and upgrade of any sBPF v0–v2 program**; it is already active on testnet and devnet, and its mainnet feature account exists and is waiting to take effect, so MUTAV's reserve program must be built for **sBPF v3** before the first mainnet deploy and before any upgrade. **SIMD-0525 cut slot time from 400 ms to 200 ms** in four steps that ended on 8 October 2026, so an epoch now lasts about one day and any duration expressed in slots is off by a factor of two. MUTAV's on-chain rules use unix timestamps, which is correct, but tests, scripts and UI countdowns that convert slots to time need checking. The rest of the official surface splits three ways. Live runtime changes need no action: p-token replaced SPL Token in place and is now frozen, CPI now accepts 255 account infos and charges CUs for them, rent is falling in five steps, and Transaction v1 is live. Expected-practice items cost little and belong in **one Squads proposal at mainnet deploy**: a verified build, the canonical Codama IDL and security.txt in the Program Metadata program. Token-2022 is the third group, with 28 extension types, the newest being `PermissionedBurn`. It matters only if the reserve ever accepts a Token-2022 stable, and then **PermanentDelegate, Pausable, DefaultAccountState, TransferHook, TransferFee and confidential balances** each either hand control of reserve balances to the issuer or break the coverage arithmetic the transparency page shows. Metaplex metadata, Codama, the Anchor IDL, security.txt, Squads, the Jupiter list and the Superteam Vault Standard are de facto standards, not official ones, and appear in a separate table.

## MUTAV checklist

The tags used in every table below mean the same thing throughout. **Act now** means do it before or at the first mainnet deploy. **Watch** means it is not live or not yet in MUTAV's scope, but it will need action when it lands or if MUTAV's design changes. **Background** means it is live or likely and shapes how MUTAV works without needing a change. **N/A** means validator-, consensus- or product-specific with no bearing on MUTAV.

| # | Action | Standards behind it | When | Tag |
|---|---|---|---|---|
| 1 | Build the reserve program for sBPF v3 (Anchor ≥ 1.2.0 per solana.com's sBPF v3 page; MUTAV pins 1.2.2) and check the devnet deploy is v3. After SIMD-0500 activates, a v0–v2 binary can no longer be upgraded, so the first mainnet deploy must already be v3. | SIMD-0500, 0178, 0189, 0377 | Before mainnet deploy; 0500 is already active on devnet | Act now |
| 2 | Audit every slot-to-time conversion: LiteSVM and Surfpool tests that warp slots to simulate the 48 h veto, anniversary windows or the 31-day claim window, devnet scripts, client countdowns and any "~400 ms per slot" or "epoch ≈ 2 days" constant. Keep on-chain rules on `Clock::unix_timestamp`. | SIMD-0525 (200 ms), 0326 (Alpenglow) | Now | Act now |
| 3 | Ship one Squads proposal at mainnet deploy that signs the verified-build PDA and writes the canonical Codama IDL and security JSON into the Program Metadata program; put the `security_txt!` macro in the source before the verified build, because it changes the binary hash. Then submit the OtterSec remote verify job and link its result from the verify page. | solana-verify, Program Metadata, security.txt, Codama | At mainnet deploy, and again at each upgrade | Act now |
| 4 | Confirm the pilot app's wallet connect is Wallet Standard-first and uses the `solana:*` features; add Sign In With Solana only if a wallet is bound to an agency or admin-app session. | Wallet Standard, Anza Solana extensions, SIWS, sRFC 38 | Before pilot launch | Act now |
| 5 | Re-read the upgrade runbook against the Loader v3 changes: ExtendProgram now needs at least 10 KiB, Upgrade will auto-resize ProgramData (already live on devnet), and ExtendProgram is proposed for removal. | SIMD-0431, 0433, 0685, 0430, 0648 | Before the first Squads upgrade on mainnet | Watch |
| 6 | Keep the reserve's accepted-asset list to classic SPL mints, or write a Token-2022 admission policy first: reject or explicitly allowlist PermanentDelegate, Pausable, DefaultAccountState=Frozen, TransferHook (pin the hook id), TransferFee, PermissionedBurn and confidential balances; credit the post-transfer balance delta; use `transfer_checked`; value UI-scaled amounts on raw units. | Token-2022 extensions, sRFC 37 Token ACL | Before any Token-2022 stable is accepted | Watch |
| 7 | Show BRS's issuer controls honestly on the transparency page: the mint is classic SPL Token with a live freeze authority and mint authority. | Token (p-token) | With the verify page | Watch |
| 8 | Track timing and CPI changes that could break assumptions: CPI nesting is still 4 (SIMD-0268's raise to 8 is not scheduled) and a Squads-executed instruction already spends one level; the open "Entry timestamp" draft and Alpenglow could change how block time is derived; durable nonces may be removed. | SIMD-0268, 0326, PR #732, PR #723, SIMD-0242 | Ongoing | Watch |
| 9 | Check that the built `.so` does not import `sol_alloc_free_` and that the Codama/Kit client and Squads both build Transaction v1 before v0 (and with it ALTs) is removed. | SIMD-0706, 0385, 0741 | Before those proposals get gates | Watch |
| 10 | Revisit attestations and vault standards later: SAS for agency KYB without on-chain PII, sRFC 40 and SVS for share-vault math (virtual-share offsets, rounding). | SAS, sRFC 40, SVS | After pilot | Watch |

Sources for the checklist: [SIMD repo](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals), [Anza Feature Gate Tracker Schedule](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule), [SIMD-0525](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0525-reduce-slot-times.md), [solana.com sBPF v3](https://solana.com/pt/upgrades/sbpfv3-programs), [solana-verifiable-build](https://github.com/solana-foundation/solana-verifiable-build), [Program Metadata](https://github.com/solana-program/program-metadata), [Neodyme security.txt](https://github.com/neodyme-labs/solana-security-txt), [Token-2022 extension source](https://github.com/solana-program/token-2022/blob/main/interface/src/extension/mod.rs), [sRFC 40](https://github.com/solana-foundation/SRFCs/discussions/10).

## On-chain activation beats the repo's status field

The SIMD repository's front-matter `status` lags the chain, so this catalogue treats the mainnet feature account as the authority and shows both. The research read each feature's `activated_at` slot from mainnet with `getMultipleAccounts`, converted it to an epoch (slot ÷ 432,000) and dated it with `getBlockTime` ([Solana RPC](https://solana.com/docs/rpc/http/getmultipleaccounts); [Agave feature-set](https://github.com/anza-xyz/agave/blob/master/feature-set/src/lib.rs)). The gap is large. **SIMD-0326 Alpenglow is marked "Review" but its consensus gate went live on 21 October 2026**; 0317, 0337, 0449 and 0460 are also "Review" yet live; 0437 and 0512 are "Idea" yet live; 0083 is "Accepted" yet live since April 2026 ([SIMD repo](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals)). Front-matter feature IDs are sometimes not the ones that activated, too: 0178 and 0189 shipped through the combined sBPF v3 gate `5cC3foj7…`, and a repo PR that would have synced 56 statuses (#638) was closed unmerged ([PR list](https://github.com/solana-foundation/solana-improvement-documents/pulls?q=is%3Apr)). Pending and scheduled items come from Anza's tracker, which on 3 December 2026 gave a mainnet floor of **Agave v4.4.1 / Firedancer v26.10.6** and a next floor of Agave v4.5.0-beta.0 / Firedancer v26.11.0 ([Feature Gate Tracker Schedule](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule)).

"Official" here means governed by the Solana Foundation, Anza, Solana Mobile or the `solana-program` org. That covers SIMDs, SPL programs and interfaces, sRFCs (with a caveat below), Wallet Standard's Solana extensions, Mobile Wallet Adapter, Solana Pay, Actions and Blinks, verified builds, Program Metadata and the Solana Attestation Service. Anything run by a company or community (Neodyme, Codama, Metaplex, Jupiter, Squads, OtterSec's verify API, Superteam Brazil) is de facto even when official tooling depends on it, and gets its own table at the end. Dates in this report are UTC for the first block of the activation epoch. Epochs ran about 2–2.5 days before October 2026 and about one day since.

## Two runtime changes outrank the other 150 SIMDs for MUTAV

The SIMD process numbers each proposal after its GitHub PR, with a few early exceptions, and stores merged proposals in `proposals/`. On 3 December 2026 there were **52 merged SIMDs below 0200 and 98 at 0200 or above**, roughly 105 more numbers that exist only as closed or open PRs, and no formal SIMD at all for the rest, which GitHub issues consumed ([SIMD repo](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals); [PR list](https://github.com/solana-foundation/solana-improvement-documents/pulls?q=is%3Apr)). For MUTAV the hierarchy is steep. The sBPF v3 deploy cut-over (0500 with 0178/0189/0377) and the 200 ms slot (0525) are the only items that can break MUTAV without a code change on its side. Rent, CPI and compute changes adjust costs and limits that MUTAV sits far inside. Most of the rest are validator, consensus or cryptography work.

### sBPF v3 is live and the v0–v2 deploy ban is next

sBPF moved through three versions in a year: dynamic stack frames (v1, 0166) on 27 June 2025, instruction-encoding and arithmetic changes (v2, 0173/0174) on 29 July 2025, and **static syscalls, stricter ELF headers and eBPF ISA compatibility (v3, 0178/0189/0377) on 26 June 2026** ([SIMD-0178](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0178-static-syscalls.md); [Agave schedule JSON](https://raw.githubusercontent.com/wiki/anza-xyz/agave/feature-gate-tracker-schedule.json)). SIMD-0500 then disables *deployment* of v0, v1 and v2. It needs Agave v4.1.0 and was activated on testnet at epoch 1097 and on devnet at epoch 1224. Its mainnet feature account already exists, which means activation has been requested but had not taken effect at slot 477.1M ([Feature Gate Tracker Schedule](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule)). Existing v0–v2 programs keep executing; only deploys and upgrades fail. For MUTAV, which is not yet on mainnet, the consequence is simple: the binary that goes to mainnet must be v3 from the start, because a v2 deploy would land only if it beat the gate and could then never be upgraded. solana.com lists Anchor 1.2.0 as the minimum Anchor for v3 ([solana.com sBPF v3](https://solana.com/pt/upgrades/sbpfv3-programs)). Two follow-ons are worth watching: SIMD-0706 would reject unknown syscalls and `sol_alloc_free_` on new deploys and raise that syscall's CU cost, and 0688 would verify deploys against the current slot's runtime environment.

### 200 ms slots make every slot-based duration wrong by half

SIMD-0525 reduced the target slot time in four gated steps: **350 ms on 19 August, 300 ms on 26 August, 250 ms on 16 September and 200 ms on 8 October 2026**. Each step kept 64 ticks per slot and four-slot leader windows ([SIMD-0525](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0525-reduce-slot-times.md)). An epoch is still 432,000 slots, so it now takes about one day, which the gap between epochs 1052 and 1064 (13 days) confirms. Per-slot limits were scaled proportionally, so the 100M CU block limit set by 0286 in July became **50M CU per 200 ms slot**, and SIMD-0698 (Draft, five gates written but unscheduled) would restore 100M per slot in steps ([SIMD-0698](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0698-raise-block-limits-to-100M.md)). MUTAV's on-chain rules (the 48 h adjustment veto, anniversary windows and the 31-day claim window) are written in unix seconds, which is the correct choice and needs no change. The exposure is around it: test harnesses that warp slots to simulate elapsed time, devnet scripts that wait N slots, client code that estimates a deadline from slot height, and any documentation that says "~400 ms". The notes contain no data on how `Clock::unix_timestamp` behaves under Alpenglow (live since 21 October 2026), and an open draft PR titled "Entry timestamp" (#732) is in the queue, so MUTAV should measure timestamp drift on devnet rather than assume it.

### CPI, compute and rent moved, but MUTAV sits far inside every limit

Three CPI changes matter to an Anchor program that calls Token. **SIMD-0339 raised the CPI account-info limit from 64 to 255 and now charges CUs for each serialized account info and account meta** (live 27 February 2026); 0406 caps every instruction at 255 account references (10 July 2026); and 0268, which would raise CPI nesting from 4 to 8, is Accepted with a gate in Agave but **not scheduled** ([SIMD repo](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals)). Because Squads executes vault transactions by CPI, a protocol-admin instruction already spends one nesting level before MUTAV calls Token, so MUTAV should not design anything that needs depth 5. On compute, builtins now reserve only 3,000 CU each by default (0170), a failing sBPF instruction is charged its whole requested CU budget for block accounting (0182), and transactions that fail account loading still pay fees (0191) ([SIMD-0170](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0170-builtin-instruction-cost-and-budget.md); [SIMD-0182](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0182-conditional-cu-metering.md); [SIMD-0191](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0191-enable-transaction-loading-failure-fees.md)). Setting explicit, tight CU limits per instruction is therefore slightly better practice than before. The writable-account limit is now 40% of the block (0306), and transactions are capped at 64 top-level instructions (0160) ([SIMD-0160](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0160-static-instruction-limit.md)). Rent is falling: the exemption threshold was fixed at 1.0 with no change in lamports (0194), the runtime was adapted for future rent increases (0392), and **0437 is cutting lamports per byte from 6,960 to 696 in five steps**, two of them live (6,333 on 3 September, 5,080 on 11 September 2026), the third pending mainnet and the fourth in Agave v4.5 ([SIMD-0194](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0194-deprecate-rent-exemption-threshold.md); [Feature Gate Tracker Schedule](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule)). Anchor's `init` reads the `Rent` sysvar, so the program is safe; only a client that hard-codes rent costs would show stale numbers.

### SIMDs 0001–0199: merged proposals

All 52 are Standard/Core except 0001 and 0007 (Meta). "Effective status" is from the mainnet feature account; "Repo status" is the front matter. Sources: proposal files in [proposals/](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals), activation from mainnet feature accounts via [getMultipleAccounts](https://solana.com/docs/rpc/http/getmultipleaccounts), testnet/devnet epochs and IDs from the [Agave schedule JSON](https://raw.githubusercontent.com/wiki/anza-xyz/agave/feature-gate-tracker-schedule.json).

| SIMD | Title | Repo status | Effective status (mainnet) | What it does | MUTAV |
|---|---|---|---|---|---|
| 0001 | Solana Proposal Process | Living | Process | Defines the SIMD process, statuses and template | Background |
| 0007 | SIMD Access Policy | Living | Process | Who may submit and review SIMDs | N/A |
| 0015 | Partitioned Epoch Rewards Distribution | Withdrawn | Superseded by 0118 | First design for spreading rewards over blocks | N/A |
| 0022 | Multi Delegation Stake Account | Withdrawn (2026-06-04) | Not activated | One stake account delegating to several validators | N/A |
| 0033 | Timely Vote Credits | Activated | Live, epoch 703, 2024-11-26 | Vote credits scale with vote latency | N/A |
| 0046 | Optimistic cluster restart automation | Implemented | CLI flag, no gate | Automates restart agreement over gossip | N/A |
| 0047 | Syscall and Sysvar for last restart slot | Activated | Live, epoch 653, 2024-08-07 | `LastRestartSlot` sysvar and syscall to detect cluster restarts | Background |
| 0048 | Native program for secp256r1 | Withdrawn | Superseded by 0075 | First secp256r1 design | N/A |
| 0049 | Syscall for remaining compute units | Withdrawn | Gate never created; syscall exists anyway | `sol_remaining_compute_units` | N/A |
| 0064 | Transaction Receipts | Stagnant | No gate | Receipt root in bank hash for light clients | N/A |
| 0075 | Precompile for secp256r1 | Activated | Live, epoch 800, 2025-06-09 | P-256 (passkey/WebAuthn) signature-verify precompile | Background |
| 0079 | Allow Commission Decrease at Any Time | Activated | Live, epoch 704, 2024-11-28 | Validators may lower commission mid-epoch | N/A |
| 0083 | Relax Entry Constraints | Accepted (stale) | Live, epoch 953, 2026-04-07 (gate `4WeHX6Qo…`) | Entries may contain conflicting transactions | N/A |
| 0084 | Disable rent fees collection | Activated | Live, epoch 756, 2025-03-14 | No rent collected; all new accounts must be rent-exempt | Background |
| 0085 | Additional Fee-Collector Constraints | Activated | Live, epoch 598, 2024-04-04 | Fee collector must be system-owned and rent-exempt | N/A |
| 0088 | Enable Core BPF Programs | Activated | Framework, per-program gates | Process to migrate builtins to upgradeable sBPF | Background |
| 0089 | Programify Feature Gate Program | Activated | Live, epoch 752, 2025-03-06 | Feature program becomes BPF; pending features revocable | N/A |
| 0093 | Disable BPF loader v2 deployment | Activated | Live, epoch 601, 2024-04-12 | No new deploys via loader v2 | Background |
| 0096 | Reward full priority fee to validator | Activated | Live, epoch 741, 2025-02-12 | 100% of priority fees to the leader | Background |
| 0105 | Dynamic set of reserved account keys | Activated | Live, epoch 743, 2025-02-16 | Reserved read-only keys become a gated set | Background |
| 0118 | Partitioned Epoch Rewards Distribution | Activated | Live, epoch 707, 2024-12-04 | Rewards paid over several blocks; `EpochRewards` sysvar | N/A |
| 0123 | Block Revenue Sharing | Review | No gate | Block fees shared from validators to stakers | N/A |
| 0127 | Get-Sysvar Syscall | Activated | Live, epoch 745, 2025-02-20 | `sol_get_sysvar` reads sysvar bytes without the account | Background |
| 0128 | Migrate Address Lookup Table to Core BPF | Activated | Live, epoch 762, 2025-03-25 | ALT program becomes Core BPF | Background |
| 0129 | Alt_BN128 simplified error code | Activated | Live, epoch 635, 2024-06-27 | Single error code for alt_bn128 syscalls | N/A |
| 0133 | Syscall Get-Epoch-Stake | Activated | Live, epoch 766, 2025-04-03 | Vote-account or total stake readable in-program | N/A |
| 0137 | EC syscalls abort on unsupported ops | Activated | Live, epoch 722, 2025-01-04 | curve25519 syscalls abort on bad curve/op ids | N/A |
| 0138 | Deprecate legacy vote instructions | Activated | Live, epoch 656, 2024-08-13 | Only TowerSync/compact votes accepted | N/A |
| 0140 | Migrate Config to Core BPF | Activated | Live, epoch 753, 2025-03-08 | Config program becomes Core BPF | N/A |
| 0148 | MoveStake and MoveLamports | Activated | Live, epoch 727, 2025-01-15 | Move stake/lamports between same-authority accounts | N/A |
| 0149 | Migrate snapshot serialized epoch stakes | Activated | Snapshot format, no gate | Versioned epoch stakes in snapshots | N/A |
| 0152 | Precompiles | Activated | Live, epoch 714, 2024-12-19 | Unified behaviour for ed25519/secp256k1/r1 precompiles | Background |
| 0153 | ZK ElGamal Proof Program | Activated | Live, epoch 731, 2025-01-23 (later disabled; see SPL section) | Proof program behind Token-2022 confidential transfers | N/A |
| 0159 | Relax Precompile Failure Constraint | Activated | Live, epoch 760, 2025-03-21 | Failing precompile fails the tx with fees charged | Background |
| 0160 | Static Instruction Limit | Activated | Live, epoch 936, 2026-03-05 | Max 64 top-level instructions per transaction | Background |
| 0162 | Remove `is_executable` flag checks | Activated | Live, epoch 811, 2025-07-01 | Runtime stops checking the executable flag | Background |
| 0163 | Lift the CPI caller restriction | Withdrawn | Gate never created | Would have relaxed CPI caller restrictions | N/A |
| 0166 | SBPF dynamic stack frames (v1) | Activated | Live, epoch 809, 2025-06-27 | Variable-size stack frames | Background |
| 0170 | Reserve minimal CUs for builtins | Activated | Live, epoch 758, 2025-03-17 | Builtin instructions default to 3,000 CU, not 200k | Background |
| 0173 | SBPF instruction encoding (v2) | Activated | Live, epoch 825, 2025-07-29 | Opcode re-encoding | Background |
| 0174 | SBPF arithmetics (v2) | Activated | Live, epoch 825, 2025-07-29 | Wide multiply, signed division, explicit sign extension | Background |
| 0175 | Disable partitioned rent updates | Activated | Live, epoch 808, 2025-06-25 | No per-slot rent scans; `rent_epoch` no longer updated | N/A |
| 0178 | SBPF static syscalls (v3) | Activated | Live, epoch 993, 2026-06-26 (sBPF v3 gate `5cC3foj7…`) | Syscalls as static hashed calls, no relocations | Act now |
| 0180 | Vote-account-keyed leader schedule | Activated | Live, epoch 841, 2025-08-29 | Leader schedule keyed by vote account | N/A |
| 0182 | Consume requested CUs for sBPF failures | Activated | Live, epoch 759, 2025-03-19 | Failed instruction charged its whole requested CU budget | Background |
| 0183 | Skip rent rewrites | Activated | Live, epoch 755, 2025-03-12 | No rewrites just to bump `rent_epoch` | N/A |
| 0185 | Vote Account v4 | Activated | Live, epoch 949, 2026-03-30 | New vote-state layout, BLS-ready | N/A |
| 0186 | Loaded transaction data size spec | Activated | Live, epoch 884, 2025-11-23; amendment epoch 1008, 2026-07-27 | Exact loaded-bytes accounting against the 64 MiB limit | Background |
| 0189 | SBPF stricter ELF headers (v3) | Activated | Live, epoch 993, 2026-06-26 (sBPF v3 gate) | Strict, simplified ELF headers | Act now |
| 0191 | Relax transaction loading constraints | Activated | Live, epoch 757, 2025-03-16 | Txs failing account loading still land and pay fees | Background |
| 0194 | Deprecate rent exemption threshold | Activated | Live, epoch 943, 2026-03-19 | Threshold fixed at 1.0, lamports/byte doubled; minimum unchanged | Background |
| 0196 | Migrate Stake to Core BPF | Activated | Live, epoch 823, 2025-07-25 | Stake program becomes Core BPF | N/A |

### SIMDs 0200 and above: merged proposals

Sources: proposal files at repo commit `84d9b49` ([proposals/](https://github.com/solana-foundation/solana-improvement-documents/tree/main/proposals)), gate mapping from [Agave feature-set](https://github.com/anza-xyz/agave/blob/master/feature-set/src/lib.rs), mainnet activation from feature accounts, pending items from the [Feature Gate Tracker Schedule](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule). "Gate unscheduled" means the feature exists in Agave but is not on any cluster's schedule.

| SIMD | Title | Repo status | Effective status (mainnet) | What it does | MUTAV |
|---|---|---|---|---|---|
| 0204 | Slashable event verification | Review | No gate | On-chain program verifying slashable-offence proofs | N/A |
| 0207 | Raise block limits to 50M CUs | Activated | Live, epoch 770, 2025-04-10 | Block limit 48M → 50M CU | Background |
| 0215 | Homomorphic hashing of account state | Activated | Live, epoch 804, 2025-06-17 | Accounts Lattice Hash | N/A |
| 0219 | Stricter ABI and runtime constraints | Review | Umbrella; split into 0459/0460 | Removes ABI and syscall foot-guns | Watch |
| 0220 | Snapshots use Accounts Lattice Hash | Activated | Live, epoch 818, 2025-07-15 | LtHash becomes the snapshot hash | N/A |
| 0222 | Fix alt-bn128 multiplication length | Activated | Live, epoch 836, 2025-08-19 | Input-length fix | N/A |
| 0223 | Remove Accounts Delta Hash | Activated | Live, epoch 807, 2025-06-23 | Drops the merkle delta hash | N/A |
| 0232 | Custom commission collector account | Activated | Live, epoch 1031, 2026-09-08 | Validators choose commission collector | N/A |
| 0242 | Static nonce account only | Activated | Live, epoch 890, 2025-12-04 | Advance-nonce must target a static account | Background |
| 0249 | Delay commission updates | Activated | Live, epoch 991, 2026-06-22 | Commission changes delayed one epoch | N/A |
| 0256 | Increase block limits to 60M CUs | Activated | Live, epoch 822, 2025-07-23 | Block limit 60M CU | Background |
| 0266 | p-token: efficient Token program | Activated | Live, epoch 971, 2026-05-13 | Pinocchio rewrite replaces SPL Token at the same id | Background |
| 0267 | `rent_epoch` constant in the VM | Activated | Live, epoch 801, 2025-06-11 | `rent_epoch` serialized as a constant | Background |
| 0268 | Raise CPI nesting limit | Accepted | Gate unscheduled | CPI depth 4 → 8 | Watch |
| 0284 | Alt-BN128 little-endian | Activated | Live, epoch 984, 2026-06-08 | LE support in BN128 syscalls | N/A |
| 0286 | Increase block limits to 100M CUs | Activated | Live, epoch 1009, 2026-07-29 | 100M CU per 400 ms (now 50M per 200 ms) | Background |
| 0290 | Relax fee-payer constraint | Accepted | Pending testnet (Agave v4.5.0-beta.0) | Invalid fee payer fails the tx, not the block | N/A |
| 0291 | Commission rate in basis points | Activated | Live, epoch 1003, 2026-07-16 | Commission in bps | N/A |
| 0296 | Larger transaction size | Review | No gate (superseded in practice by tx v1) | Larger-than-MTU transactions | Background |
| 0297 | Relax invalid nonced tx constraint | Review | No gate | Invalid nonce tx fails, not the block | N/A |
| 0298 | `bank_hash` in block footer | Idea | No gate | Bank hash validity in footer | N/A |
| 0302 | BN254 G2 arithmetic syscalls | Activated | Live, epoch 985, 2026-06-10 | G2 point arithmetic | N/A |
| 0306 | Writable-account limit to 20M CUs | Activated | Live, epoch 878, 2025-11-11 | Per-account CU limit = 40% of block | Background |
| 0307 | Add block footer | Review | No gate | Block footer in `getBlock` | N/A |
| 0312 | CreateAccountAllowPrefund | Activated | Live, epoch 979, 2026-05-29 | Create an account that already holds lamports | Background |
| 0313 | Drop unchained merkle shreds | Activated | No SIMD-tagged gate; date not determined | Deprecates old shred format | N/A |
| 0317 | Enforce 32 data + 32 coding shreds | Review (stale) | Live, epoch 935, 2026-03-03; proof-size gate epoch 1104, 2026-12-03 | Fixed FEC set size | N/A |
| 0321 | VM register 2 instruction-data pointer | Activated | Live, epoch 950, 2026-04-01 | Instruction data pointer in r2 at entrypoint | Background |
| 0326 | Alpenglow | Review (stale) | Consensus gate live, epoch 1064, 2026-10-21; fast-handover sub-gate unscheduled | Votor consensus replaces PoH/TowerBFT voting | Watch |
| 0332 | ChaCha rounds 20 → 8 for Turbine | Activated | Live, epoch 946, 2026-03-25 | Faster shuffle | N/A |
| 0333 | Block ID in snapshot bank | Review | No gate | Snapshot includes block ID | N/A |
| 0334 | Fix alt_bn128_pairing length check | Activated | Live, epoch 942, 2026-03-17 | Input-length fix | N/A |
| 0337 | Markers for Alpenglow fast leader handover | Review (stale) | Live, epoch 1005, 2026-07-20 | BlockHeader/UpdateParent markers | N/A |
| 0339 | Increase CPI account infos limit | Activated | Live, epoch 933, 2026-02-27 | 64 → 255 account infos; CUs charged per info/meta | Background |
| 0340 | Validate chained block id | Activated | Live, epoch 992, 2026-06-24 | Chained block-ID validation | N/A |
| 0357 | Alpenglow validator admission ticket | Activated | Live, epoch 1006, 2026-07-22 | VAT collection | N/A |
| 0359 | Poseidon input length | Activated | Live, epoch 940, 2026-03-13 | Fixed-length Poseidon inputs | N/A |
| 0376 | Relaxing transaction signature verification | Review | No gate | Cofactored ed25519 verification | Background |
| 0377 | eBPF ISA compatibility (v3) | Activated | Live, epoch 993, 2026-06-26 (sBPF v3 gate) | sBPF aligned with LLVM eBPF ISA | Act now |
| 0384 | Alpenglow migration | Review | No gate on mainnet | TowerBFT → Alpenglow migration | N/A |
| 0385 | Transaction V1 format | Activated | Live, epoch 1035, 2026-09-15 | New tx format (4 KiB, more accounts) | Watch |
| 0387 | BLS pubkey in vote account | Activated | Live, epoch 999, 2026-07-08 | BLS keys for Alpenglow voting | N/A |
| 0388 | BLS12-381 syscalls | Activated | Live, epoch 986, 2026-06-12 | BLS12-381 curve operations | N/A |
| 0391 | Stake program float → fixed-point | Activated | Live, epoch 1026, 2026-08-31 | Integer warmup/cooldown math | N/A |
| 0392 | Adapt runtime for rent increases | Activated | Live, epoch 1027, 2026-09-02 | Relaxed post-execution min-balance checks | Background |
| 0406 | Maximum instruction accounts | Activated | Live, epoch 1000, 2026-07-10 | ≤ 255 account references per instruction | Background |
| 0418 | Loader v2 → v3 migrations | Review | No gate | Runtime migration of loader-v2 programs | N/A |
| 0430 | Relax program buffer constraints | Review | No gate | Looser buffer rules for deploy/upgrade | Watch |
| 0431 | Loader v3 minimum ExtendProgram size | Activated | Live, epoch 1002, 2026-07-14 | ExtendProgram must add ≥ 10 KiB | Watch |
| 0432 | Loader v3 reclaim closed program | Review | No gate | Closed program addresses become reusable | Background |
| 0433 | Loader v3 ProgramData = ELF length | Review (stale) | Pending mainnet (Agave v4.4.0); live testnet epoch 1094, devnet epoch 1223 | Upgrade auto-resizes ProgramData, refunds excess | Watch |
| 0436 | Reduce lamports_per_byte to 3480 | Idea | Superseded by 0437 | Halve rent | Background |
| 0437 | Incrementally reduce lamports_per_byte to 696 | Idea (stale) | 6,333 live 2026-09-03; 5,080 live 2026-09-11; 2,575 pending mainnet; 1,322 pending testnet; 696 unscheduled | Five-step rent cut | Background |
| 0438 | Safeguard for rent-exempt minimum increase | Idea | Gate unscheduled (emergency only) | Restores 6,960 lamports/byte | Background |
| 0444 | Relax programdata check in migration | Activated | Live, epoch 956, 2026-04-13 | Migration accepts system-owned programdata | N/A |
| 0449 | Direct account pointers in program input | Review (stale) | Live, epoch 1102, 2026-12-01 | Pointers to instruction accounts in input | Background |
| 0458 | Stop special-casing vote CU cost | Activated | Live, epoch 981, 2026-06-02 | Votes costed like normal txs | N/A |
| 0459 | Syscall parameter address restrictions | Activated | Live, epoch 995, 2026-06-30 | Stricter syscall pointer rules | Background |
| 0460 | Virtual address space adjustments | Review (stale) | Live, epoch 1096, 2026-11-24 | VM address-space changes | Background |
| 0464 | Vote Account InitializeV2 | Review | Gate unscheduled | Create vote accounts with v4 fields | N/A |
| 0490 | Upgrade BPF Stake Program to v5.0.0 | Activated | Live, epoch 989, 2026-06-18 | Stake v5.0.0 | N/A |
| 0495 | Core BPF upgrade procedure | Idea (Advisory) | No gate | Procedure for upgrading Core BPF programs | N/A |
| 0500 | Disable deployment of SBPF v0, v1, v2 | Idea (stale) | **Pending mainnet** (Agave v4.1.0); live testnet epoch 1097, devnet epoch 1224 | Only sBPF v3 can be deployed or upgraded | Act now |
| 0504 | Stricter shred validation | Review | Pending testnet (Agave v4.5.0-beta.0) | Tighter shred rules | N/A |
| 0505 | Upgrade secp256k1 to k256 (Agave-only) | Withdrawn | No gate | Library swap inside Agave | N/A |
| 0512 | SHA-512 syscall | Idea (stale) | Live, epoch 1103, 2026-12-02 | `sol_sha512` | N/A |
| 0525 | Reduce slot times | Activated | 350 ms 2026-08-19; 300 ms 2026-08-26; 250 ms 2026-09-16; **200 ms 2026-10-08** | Slot time 400 → 200 ms | Act now |
| 0529 | Big integer ModExp syscall | Idea | Pending testnet (Agave v4.5.0-beta.0) | `sol_big_mod_exp` | N/A |
| 0550 | Double disinflation rate | Review | Pending testnet (Agave v4.5.0-beta.0) | Disinflation −15% → −30% | N/A |
| 0553 | Base inclusion and resource-based fee | Draft | No gate | Splits the 5,000-lamport signature fee | Background |
| 0558 | Leader info syscall | Draft | No gate | Current/next leader in-program | N/A |
| 0565 | secp256r1 curve syscalls | Draft | Pending testnet (Agave v4.5.0-beta.0) | P-256 group operations | Background |
| 0567 | p-ATA: CU-optimized ATA program | Review | Pending testnet (Agave v4.5.0-beta.0) | Pinocchio ATA at the same address | Background |
| 0579 | Keccak-p[1600] syscall | Idea | No gate | Keccak permutation | N/A |
| 0582 | Early detection of instruction trace overflow | Draft | Gate unscheduled | Count all top-level ixs toward the 64-ix trace limit up front | Background |
| 0596 | TxV1 account lock limit to 96 | Draft | Gate unscheduled | 64 → 96 accounts per v1 tx | Background |
| 0599 | Remove inactive stakes from rewards | Idea | Pending mainnet (Agave v4.4.0) | Rewards skip inactive stakes | N/A |
| 0602 | Disallow nonce account as program ID | Review | No gate; withdrawal PR #745 open | Nonce account cannot be a program id | N/A |
| 0607 | Remove floating point from runtime | Draft | Pending testnet (Agave v4.5.0-beta.0) | Integer inflation and rent math | N/A |
| 0608 | DeactivateDelinquent for closed vote accounts | Review | No gate | Stake deactivation for closed vote accounts | N/A |
| 0609 | Prohibit vote account self-withdrawals | Review | No gate | Rejects self-withdraw | N/A |
| 0610 | Prohibit nonce account self-withdrawals | Review | No gate | Rejects nonce self-withdraw | N/A |
| 0645 | SVM JIT intrinsics | Draft | No gate | `sol_multi3` 128-bit multiply | Background |
| 0648 | Unbound LoaderV3 instruction data | Review | Gate unscheduled | Loader v3 ixs can use the 4 KiB tx v1 size | Background |
| 0650 | BN254 pairing with target-group output | Idea | No gate | New pairing opcode | N/A |
| 0670 | ABIv1 invoke signed v2 syscall | Review | Gate unscheduled | Leaner CPI syscall | Background |
| 0683 | ABIv1 input metadata in r3–r5 | Review | Gate unscheduled | Slice lengths in registers | Background |
| 0684 | Loader v3 allow prefunded ProgramData | Review | Gate unscheduled | Deploy uses CreateAccountAllowPrefund | Background |
| 0685 | Loader v3 remove ExtendProgram | Review | Gate unscheduled | ExtendProgram removed once 0433 resizes on Upgrade | Watch |
| 0688 | Single program runtime environment | Idea | Gate unscheduled | Verify deploys against the current slot's environment | Background |
| 0690 | Hash validation in program upgrades | Review | Pending testnet (Agave v4.5.0-beta.0) | Hash check in Core BPF upgrades | N/A |
| 0698 | Raise block limits to 100M CUs in stages | Draft | Five gates unscheduled | 50M → 100M per 200 ms slot | Background |
| 0700 | Block reward live commission collector | Review | No gate | Use live vote account for collector | N/A |
| 0701 | Vote Account v5 | Idea | No gate | Zero-copy vote layout | N/A |
| 0706 | Reject unknown syscalls and `sol_alloc_free_` | Review | No gate | New deploys may not import them | Watch |
| 0741 | Remove Transaction V0 | Review | No gate | Removes v0 (and with it ALT-based txs) | Watch |
| 0742 | TxV1 size limit to 8192 bytes | Draft | No gate | 4 KiB → 8 KiB v1 txs | Background |
| 0743 | TxV1 account lock limit to 128 | Draft | Gate unscheduled | 96 → 128 accounts after 0596 | Background |

### Numbers that exist only as pull requests

The open PRs below had not been merged into `proposals/` on 3 December 2026; summaries are from titles only ([open PRs](https://github.com/solana-foundation/solana-improvement-documents/pulls)).

| SIMD / PR | Title | Opened | Status | MUTAV |
|---|---|---|---|---|
| 0401 (#401) | Stake program Pinocchio migration (p-stake) | 2025-11-06 | Open PR | N/A |
| 0503 (#503) | Static Sysvars | 2026-03-26 | Open PR | Background |
| 0568 (#568) | Deprecate precompiles (ed25519/secp256k1/secp256r1) | 2026-06-17 | Open PR | Background |
| 0630 (#630) | FLH slot time compensation | 2026-09-08 | Open PR | N/A |
| 0674 (#674) | Validator location registration | 2026-09-29 | Open PR | N/A |
| 0675 (#675) | Geo-aware leader schedule | 2026-09-29 | Open PR | N/A |
| 0676 (#676) | On-chain epoch stakes | 2026-09-29 | Open PR | N/A |
| 0709 (#709) | Process for cryptographic-syscall SIMDs | 2026-10-27 | Open PR (Meta) | N/A |
| 0714 (#714) | Untitled placeholder | 2026-10-30 | Open PR | N/A |
| 0723 (#723) | Remove Durable Nonces | 2026-11-05 | Open PR | Watch |
| — (#732) | Entry timestamp | 2026-11-14 | Draft PR | Watch |
| — (#745) | Withdraw SIMD-0602 | 2026-12-01 | Draft PR | N/A |
| — (#727, #746) | BLS signer indices; VoteStateV5 deserialization (amend 0326/0701) | Nov–Dec 2026 | Open PRs | N/A |

All of the following were closed without merge; none affects MUTAV, so every row is tagged N/A. Numbers in parentheses are PRs whose title claimed no SIMD number ([closed PRs](https://github.com/solana-foundation/solana-improvement-documents/pulls?q=is%3Apr+is%3Aclosed)).

| Range | Closed-unmerged SIMDs (number: title) | MUTAV |
|---|---|---|
| 0002–0059 | 0002 Ledger-CAR file format; 0003 Dynamic base fees (PR #4); (5) Bankless leader; (6) Higher base fees for infrequent users; (8) Fee market for storage; (9) Lockout violation detection (merged PR but no file today); 0010 Diet clients; (11) sRFC process for adding programs to SPL; 0016 Rebatable account write fees; 0017 Priced compute units (PR #19); 0018 Clique service (#20); 0019 Sidecar for data availability (#21); 0037 Tiered accounts DB; (45) APExB async execution; (50) Increase prioritization fee; 0052 Receipt root in bank hash; 0053 Block propagation over QUIC; 0054 Sysvar for active stake (#56); 0057 Events; 0058 Transaction receipts; 0059 Receipt root in gossip | N/A |
| 0061–0110 | 0061 Intra-block exponential local base fee; (65) SVM fraud proofs; 0065 `transactionSubscribe` PubSub (#69); (71) Turbine duplicate-block prevention; 0072 Feature gate threshold automation; 0074 Scrambled transaction; 0077 Programify feature gate (superseded by 0089); 0082 Relax transaction constraints; 0087 Explicit sign extension (folded into 0174); 0094 Deprecate executable update; 0095 XOF hashing; 0099 Feature activation status syscall; 0101 Halve rent (revived as 0436/0437); 0106 Epoch rewards partition PDA; 0108 Transaction size fee; 0109 Tip the current leader; 0110 Exponential fee for write locks | N/A |
| 0116–0199 | (116) Amend SIMD-15; 0119 Additional amounts for distribution; 0121 Estimating compute cost; 0124 Stake history syscall; 0125 Incremental accounts hash; 0132 Dynamic block limits; 0141 Prismatic load balancing; 0161 SBPF versioning and gating; 0164 `ExtendProgramChecked`; 0165 Async vote execution; 0167 Loader-v4; 0172 Reduce default CU per instruction; 0176 Static syscalls (re-filed as 0178); 0177 Program runtime ABI v2; 0179 SBPF stricter verification; 0181 Privileged syscalls; 0184 Block writable account data limit; 0192 Relax account resolution; 0195 TPU vote over QUIC; 0197 Chili Peppers local fee markets; 0198 CUs for builtins; 0199 Inflation | N/A |
| 0201–0344 | 0201 Cluster sysvar; 0208 Reopen closed programs; 0212 Slashing; 0218 Intermediate vote credits; 0224 Remove rent epoch from accounts hash; 0228 Market-based emission; 0231 Disable rent epoch updates; 0248 TPU feedback; 0253 Restrict TFM bidspace; 0257 Eliminate vote fees; 0258 Signatures sysvar; 0272 SBPF encoding efficiency; 0287 Compute-budget message headers; 0289 Zero default loaded-data-size limit; 0295 Relax CU overage; 0301 parent_bank_hash in footer; 0315 Loader v3 → v4 migration; 0319 Remove `is_executable`; 0322 Serial execution CU tracking; 0329 Track last-accessed slot; 0341 v0 account compression; 0344 Dynamic state rent | N/A |
| 0358–0499 | 0358 Minimal ELF encoding; 0363 Simple Alpenglow clock; 0366 DATA_COMPLETE_SHRED placement; 0370 Remove CU block limit; 0371 Alpenglow fast handoff marker; 0389 Account creation cost controller; 0390 Arbitrary-byte seeds; 0400 Epoch stake root sysvar; 0402 Finalization cert in footer; 0411 Double disinflation (re-filed as 0550); 0428 Reward certs in footer; 0452 Charge CUs for ABIv0/v1 ixs; 0453 Ed25519 verify syscall (ZIP-215); 0461 Falcon signature syscall; 0480 Deprecate rent burn percent; 0486 secp reject high-S; 0496 Integer inflation rewards; 0497 Two consecutive leader slots; 0499 Deactivate loader-v1 and ABI-v0 | N/A |
| 0506–0677 | 0506 On-chain leader schedule; 0511 On-chain epoch stakes (re-filed as 0676); 0520 On-chain agent identity; 0538 Alpenglow timeout enforcement; 0539 Legacy block CU safeguard; 0560 Delegation of surplus lamports; 0563 Keccak-p1600 (re-filed as 0579); 0571 Soft-deprecate durable nonces; 0612 Two-phase leader schedule; 0613 CU-scaled base fee; 0620 Current leader sysvar; 0643 Fee-burn rounding; 0646 Disable legacy and v0 txs (re-scoped as 0741); 0649 Priority ordering in entry batches; 0677 Vote Account v5 (re-filed as 0701) | N/A |

## Token is now frozen while Token-2022 stays upgradeable with 28 extension types

The old `solana-labs/solana-program-library` monorepo is archived, and the official programs now live in about 45 per-program repos in the `solana-program` org, with audit reports kept in Anza's audit repository ([SPL README](https://github.com/solana-labs/solana-program-library); [solana-program org](https://github.com/solana-program); [anza-xyz/security-audits](https://github.com/anza-xyz/security-audits/tree/master/spl)). The most important change for MUTAV is the trust model of the program BRS lives on. **SPL Token is now p-token, the Pinocchio rewrite, live since 13 May 2026 under the same `Tokenkeg…` id, and its upgrade authority is None**, so the program holding MUTAV's reserve can no longer change except by feature gate. A transfer dropped from about 4,645 CU to about 76 ([Solana p-token upgrade](https://solana.com/upgrades/p-token); [Helius](https://helius.dev/blog/solana-p-token)). Token-2022, by contrast, is upgradeable by a single listed authority (`AeLmX…5twgz`, which also controls the single-validator stake pool), and its latest program release is v12.0.0 of 28 October 2026 ([token-2022 releases](https://github.com/solana-program/token-2022/releases)). The notes estimated the date of Token-2022's last mainnet deploy at 400 ms per slot, which is wrong after October. At 200 ms, slot 460,497,271 falls around late October 2026, consistent with v12.0.0 and therefore with `PermissionedBurn` being live, but no on-chain version was read, so treat that as unconfirmed.

### Official SPL programs

Mainnet loader and authority were read over RPC on 3 December 2026; versions are the latest GitHub release of each program crate. Sources: each program's releases page in the [solana-program org](https://github.com/solana-program), the [SPL audit directory](https://github.com/anza-xyz/security-audits/tree/master/spl), and the [SPL README](https://github.com/solana-labs/solana-program-library) for programs that left.

| Program | Program id | Latest release | Mainnet loader / authority | Audits (latest) | Repo status | MUTAV |
|---|---|---|---|---|---|---|
| Token (p-token) | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | p-token v1.0.0 (2026-06-04); interface v3.0.0; js v0.18.0 | Upgradeable loader, **authority None (frozen)** | Neodyme 2025-06; Zellic 2025-06, 2025-10, 2026-03; Certora FV 2026-05-11 | Active | Background (BRS lives here) |
| Token-2022 | `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb` | program v12.0.0 (2026-10-28); interface v4.0.0; cli v6.0.0; js v0.20.2 | Upgradeable, authority `AeLmX…5twgz` | ≥ 8 audits 2025–26, latest Zellic 2026-09-24 and Asymmetric Research 2026-06-17 | Active | Watch |
| ElGamal pubkey registry | not retrieved | v0.6.0 (2026-10-28) | Not checked | Not listed separately | Active | N/A |
| Associated Token Account | `ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL` | program v8.0.0 (2025-10-29) | Loader v2, immutable | Peer review 2022; Certora p-ATA FV 2026-10-14 | Active; p-ATA (SIMD-0567) pending testnet | Background |
| Memo | `MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr` | rust v0.2.0, js v0.16.0; on-chain memo-v3.0.0 | Loader v2, immutable | None listed | Active (clients) | Background |
| Stake Pool | `SPoo1Ku8WFXoNDMHPsrGSTSG1Y47rzgn41SLUNakuHy` | program v2.2.0 (2026-10-06) | Upgradeable, `dPpFf…GuDH` | Many; latest Neodyme 2026-10-02 | Active | N/A |
| Single-Validator Stake Pool | `SVSPxpvHdN29nkVg9rPapPNDddN5DipNLRUFhyjFThE` | program v6.0.1 (2026-07-16) | Upgradeable, `AeLmX…5twgz`; verified build | Zellic 2023, 2024; Neodyme 2023 | Active | N/A |
| Record | `recr1L3PCGKLbckBqMNcJhuuyU1zgo8nBhfLVsJNwr5` | program v0.4.0 (2025-10-24) | Upgradeable, `7VaWK…UNjB` | None listed | Active; recommended Config replacement | N/A |
| Program Metadata | `ProgM6JCCvbYkfKqJYHePx4xxSUSqJp7rh8Lyv7nk7S` | js v0.11.0 (2026-10-16) | Upgradeable, `7M7wS…XWT` | Zellic 2026-06-17 | Active | Act now |
| Token Wrap | `TwRapQCDhWkZRrDaHfZGuHxkZ91gHDRkyuzNqeU5MgR` | program v2.0.0; cli v2.0.1 (2026-11-30) | **Not deployed on mainnet** | Zellic 2025-05; Runtime Verification 2025-06, 2025-10 | Active | Watch |
| Feature Proposal | `Feat1YXHhH6t1juaWF74WLcfv4XoNocjXA6sPWHNgAse` | v1.0.0 (2025-04-02) | Loader v2, immutable | None | Archived | N/A |
| Config | `Config1111111111111111111111111111111111111` | program v3.0.0 (2025-09-25) | Core BPF, authority None | None | **Archived and deprecated** (authorization issue) | N/A |
| Address Lookup Table | `AddressLookupTab1e1111111111111111111111111` | js v0.16.0 (clients) | Core BPF, authority None | Not in SPL dir | Active | Background |
| Stake | `Stake11111111111111111111111111111111111111` | interface v5.1.1 (2026-10-01) | Core BPF, authority None | Not in SPL dir | Active | N/A |
| Vote | `Vote111111111111111111111111111111111111111` | none (native in Agave) | Builtin | n/a | Clients only | N/A |
| System | `11111111111111111111111111111111` | js v0.16.0 | Builtin | n/a | Clients only | Background |
| Compute Budget | `ComputeBudget111111111111111111111111111111` | js v0.20.0 | Builtin | n/a | Clients only | Background |
| Loader v3 (BPF Upgradeable) | `BPFLoaderUpgradeab1e11111111111111111111111` | js v0.8.0 | Builtin | n/a | Clients only; 0431/0433/0685 change it | Watch |
| Loader v4 | `LoaderV411111111111111111111111111111111111` | none (IDL and clients) | **Not on mainnet** | n/a | Clients only | Watch |
| ZK ElGamal Proof | `ZkE1Gama1Proof11111111111111111111111111111` | zk-sdk v8.1.0 (2026-10-08) | Builtin | OtterSec 2023; ZKSecurity 2025-09 | Active; **mainnet enablement disputed** | N/A |
| Feature Gate | not retrieved | v0.0.1 (2025-09-25) | Not checked | None | Active | N/A |
| Instruction Padding | not retrieved | interface v1.0.0 (2025-08-11) | Not checked | None | Test utility | N/A |
| Slashing | not retrieved | v1.0.0 (2025-04-07) | Not checked | None | Quiet since 2025-10 | N/A |
| Account Compression | `cmtDvXumGCrqC1Age74AVPhSRVXJMd8PJS91L8KbNCK` | old tag 0.1.3; no org releases | Upgradeable, `F3S4P…bQFT` | OtterSec 2022 | **Dormant**; Metaplex fork maintained | N/A |
| Name Service | `namesLPneVptA9Z5rqUDD9tMTWEJwofgaYwp8cawRkX` | name-service-v0.3.0 | Upgradeable, `NAMES…ZTSr` | None | **Left SPL**; Bonfida SDK | N/A |
| Governance | n/a | moved to Mythic-Project fork | Not checked | OtterSec 2022 | **Left SPL** | N/A |
| Newer org repos: `ed25519-programmatic-signer` (v2.0.0, 2026-11-19), `secp256k1`, `secp256r1`, `ed25519`, `groth16-verifier-program`, `private-tx-program`, `pq-key-registry`, `alpenglow-vote` (archived) | — | — | Not checked | BLS12-381 audited by Least Authority and NCC (May 2026) | Active | N/A |

Two programs in the table carry warnings. The Config repo says it "contains an authorization issue" and recommends the Record program instead ([config README](https://github.com/solana-program/config)). The ZK ElGamal Proof program, which Token-2022 confidential transfers depend on, was disabled at mainnet epoch 805 in June 2025 after a Fiat-Shamir transcript bug allowed forged proofs ([Solana post-mortem](https://solana.com/news/post-mortem-june-25-2025)). Reports on whether it came back conflict: one source says a re-enable gate activated in June 2026, another says the gate was still inactive on 20 November 2026 ([xroot.dev](https://xroot.dev/blog/solana-confidential-transfers-kill-switch-proof-cost); [Turbin3 repo](https://github.com/wali-hu/Q4_26_Builder_week4_Token22_CT)). Neither is primary, so `solana feature status` is the only reliable check, and nothing in MUTAV should depend on it.

### Token-2022 extension types

The list below is the full `ExtensionType` enum in `token-2022/interface/src/extension/mod.rs` as read on 3 December 2026, with descriptions taken from its doc comments ([source](https://github.com/solana-program/token-2022/blob/main/interface/src/extension/mod.rs); docs index at [solana.com/docs/tokens/extensions](https://solana.com/docs/tokens/extensions)). The enum has 28 types; the note's summary count of 26 does not match its own table, and the enum is the authority. The interface itself is now `no_std` and Pinocchio-based. The MUTAV tag describes the risk if the reserve ever accepts a Token-2022 mint carrying that extension. **BRS today is a classic SPL Token mint, so none of these apply to it.**

| # | Extension | On | What it does | Risk to a reserve that accepts it | MUTAV |
|---|---|---|---|---|---|
| 1 | TransferFeeConfig | Mint | Fee rate and fee authorities | Vault receives `amount − fee`; crediting `amount` overstates coverage | Watch |
| 2 | TransferFeeAmount | Account | Withheld fees accrue in the recipient account | Withheld balance is not spendable reserve | Watch |
| 3 | MintCloseAuthority | Mint | Mint can be closed when supply is 0 | Low | Background |
| 4 | ConfidentialTransferMint | Mint | Confidential-transfer config and auditor | Encrypted balances cannot be shown on a public coverage page | Watch |
| 5 | ConfidentialTransferAccount | Account | Encrypted balances | Same; plus proof program status is disputed | Watch |
| 6 | DefaultAccountState | Mint | New accounts start in a default state, e.g. Frozen | Vault account starts frozen until the issuer thaws it | Watch |
| 7 | ImmutableOwner | Account | Account owner cannot change; ATAs get it by default | Protective | Background |
| 8 | MemoTransfer | Account | Inbound transfers require a memo | Payouts into such accounts must add a memo | Watch |
| 9 | NonTransferable | Mint | Soulbound tokens | Cannot be paid out; reject | Watch |
| 10 | InterestBearingConfig | Mint | UI-only interest accrual | Raw and UI amounts differ; value on raw units | Watch |
| 11 | CpiGuard | Account | Blocks privileged operations via CPI | Breaks program-signed actions if set on a program-owned account | Background |
| 12 | PermanentDelegate | Mint | Delegate with unlimited authority over every account of the mint | Issuer can move or burn reserve balances with no vault signature | Watch |
| 13 | NonTransferableAccount | Account | Account-side marker for soulbound mints | As 9 | Watch |
| 14 | TransferHook | Mint | Every transfer CPIs into an issuer hook program | Issuer code can reject transfers and adds accounts; pin the hook id | Watch |
| 15 | TransferHookAccount | Account | Hook state on each account | As 14 | Watch |
| 16 | ConfidentialTransferFeeConfig | Mint | Encrypted withheld fees | As 1 and 4 | Watch |
| 17 | ConfidentialTransferFeeAmount | Account | Encrypted withheld fee balance | As 1 and 4 | Watch |
| 18 | MetadataPointer | Mint | Points to metadata location | None | Background |
| 19 | TokenMetadata | Mint | Inline metadata (token-metadata interface) | None | Background |
| 20 | GroupPointer | Mint | Points to collection config | None | N/A |
| 21 | TokenGroup | Mint | Collection config | None | N/A |
| 22 | GroupMemberPointer | Mint | Points to membership | None | N/A |
| 23 | TokenGroupMember | Mint | Collection membership | None | N/A |
| 24 | ConfidentialMintBurn | Mint | Confidential mint and burn | Supply becomes opaque | Watch |
| 25 | ScaledUiAmount | Mint | UI amount scaled by a multiplier | Raw and UI amounts differ; value on raw units | Watch |
| 26 | Pausable | Mint | Mint, burn and transfer can be paused | Issuer can block claim payouts | Watch |
| 27 | PausableAccount | Account | Pause marker on every account | As 26 | Watch |
| 28 | PermissionedBurn (new in 2026) | Mint | Burning requires authority approval | Burn-based flows need issuer approval | Watch |

The risk column combines the source's own descriptions with security write-ups on vault patterns: a protocol that accepts PermanentDelegate deposits without modelling trust in that authority exposes its whole TVL, and crediting the instruction amount on a fee-bearing mint is a known bug ([DEV, Token-2022 attack surface](https://dev.to/ohmygod/solana-token-2022-security-the-hidden-attack-surface-in-token-extensions-every-defi-protocol-must-1jke), a secondary source). For MUTAV the actual issuer controls today are narrower. Mainnet BRS (`BRSxQRUa…`) is owned by `Tokenkeg…`, has 6 decimals, a **freeze authority `AnPh3ST2…`** and a **mint authority `mintBGnu…`**, and a supply of 776,013.809468 BRS on 3 December 2026 (mainnet `getMultipleAccounts`). Nora can therefore freeze the vault's BRS account, and supply changes affect the peg but not the vault balance; no permanent-delegate seizure is possible on a classic mint. The notes did not check which of USDC, USDT, PYUSD or USDG use Token-2022 or which extensions they enable, so that is the first fact to gather before any stable is added. Token Wrap, which could wrap BRS as a Token-2022 mint (always adding ConfidentialTransferMint), is not deployed on mainnet ([token-wrap README](https://github.com/solana-program/token-wrap)).

### Interface specs and libraries

Sources: [transfer-hook releases](https://github.com/solana-program/transfer-hook/releases), [token-metadata releases](https://github.com/solana-program/token-metadata/releases), [token-group releases](https://github.com/solana-program/token-group/releases), [libraries releases](https://github.com/solana-program/libraries/releases).

| Crate / spec | Latest (date) | Role | MUTAV |
|---|---|---|---|
| `spl-transfer-hook-interface` | v2.1.0 (2025-11-05); CLI v0.3.0 | Interface every transfer-hook program implements | Watch |
| `spl-token-metadata-interface` | v1.0.1 (2026-06-29); 1.0 in 2026-03 | Token name/symbol/URI interface (from sRFC 17) | Background |
| `spl-token-group-interface` | v0.7.2 (2026-03-23) | Collections interface | N/A |
| `spl-pod` | v0.7.4 (2026-08-31) | Pod types; being replaced in Token-2022 by `solana-zero-copy` and `solana-nullable` | N/A |
| `spl-discriminator` | v0.5.2 (2026-03-23) | Instruction/account discriminators | N/A |
| `spl-tlv-account-resolution` | v0.11.4 (2026-09-17) | Extra-account-metas resolution for hooks | Watch |
| `spl-type-length-value` | version not retrieved | TLV layout used by Token-2022 | N/A |
| `list-view`, `collections` | v0.1.1, v0.1.2 | Utility libraries | N/A |

## sRFCs carry no acceptance step, so adoption decides what is standard

sRFCs are the Foundation's request-for-comments track for application standards, and they have no formal acceptance: "it is up to the author to help drive consensus" ([sRFC info](https://forum.solana.com/t/solana-request-for-comments-info-read-first/16)). They ran on forum.solana.com until **5 August 2025**, then moved to GitHub Discussions at `solana-foundation/SRFCs` ([move notice](https://forum.solana.com/t/srfcs-have-moved-to-github/4211); [SRFCs repo](https://github.com/solana-foundation/SRFCs)). With no status field, the status column below reports only discussion state and known adoption. Only a few lines clearly became ecosystem standards: 17 (Token Metadata Interface), 25 and 27 (Actions and Blinks), 38 (off-chain message v1) and, likely, 37 (Token ACL, which the Foundation's tokenization docs reference). Two open items touch MUTAV more than the rest. **sRFC 39, Solana Clear Sign**, matters because Squads approvals are signed on a Ledger, and clear signing changes what the device shows. **sRFC 40, the Vault Standard Program**, is an open draft that pivoted to async (ERC-7540-like) vaults, has a reference implementation announced 20 May 2026, and cites no audit ([sRFC 40](https://github.com/solana-foundation/SRFCs/discussions/10)).

### Forum-era sRFCs (00002–37)

Source for every row: [sRFC category page 1](https://forum.solana.com/c/srfc/6) and [page 2](https://forum.solana.com/c/srfc/6?page=1). sRFC 1 did not appear in either listing.

| # | Title | Author | Last activity | Adoption | MUTAV |
|---|---|---|---|---|---|
| 00002 | Off-chain instruction account resolution | ngundotra | 2026-11-05 | — | Background |
| 00003 | On-chain interface account resolution | joncinque | 2023-04-04 | Lineage of `ExtraAccountMeta` used by Transfer Hook | Background |
| 00004 | Native Events Program | ngundotra | 2023-03-25 | — | N/A |
| 00005 | On-chain image storage for Metaplex NFTs | Hamster | 2023-03-21 | — | N/A |
| 00006 | SVG images as PDAs | Hamster | 2023-04-08 | — | N/A |
| 00007 | Encryption standard for Solana keypairs | valentin | 2023-06-28 | — | N/A |
| 00008 | IDL Standard | joec | 2023-06-09 | Superseded in practice by Codama + Program Metadata | Background |
| 00009 | Sign-in with smart wallets via off-chain delegates | vovacodes | 2023-06-30 | — | N/A |
| 00010 | Program Trait – Transfer Spec | ngundotra | 2023-04-27 | — | N/A |
| 00011 | Easy on-chain data storage contract | nvsriram | 2023-10-01 | — | N/A |
| 00012 | Wallet delegation for proof of ownership | anvit | 2023-05-08 | — | N/A |
| 00013 | CPI Events | ngundotra | 2023-06-16 | Pattern behind Anchor `emit_cpi!` | Background |
| 00014 | Rethinking SPL Token | metaproph3t | 2023-06-07 | — | N/A |
| 00015 | Interfaces | toly | 2023-06-09 | — | N/A |
| 00016 | Generalized ownable indexable assets | ngundotra | 2023-05-29 | — | N/A |
| 00017 | Token Metadata Interface | joncinque | 2024-06-26 | **Adopted** as the SPL Token Metadata Interface | Background |
| 18 | Generalized small state compression | ngundotra | 2023-06-27 | — | N/A |
| 00019 | Wallet Standard – get ephemeral signers | vovacodes | 2023-06-26 | — | N/A |
| 00020 | RWA/Security Token Standard | Dom | 2024-04-30 | — | Background |
| 21 | Nested account resolution | ngundotra | 2024-01-15 | — | N/A |
| 22 | Mobile-wallet support in Wallet Adapter | ZeroTimeDrift | 2024-03-21 | — | Background |
| 23 | Field Authority Interface | jacksondoherty | 2024-08-20 | — | N/A |
| 0024 | Extending off-chain message signing | qtmoses | 2024-06-14 | Superseded by sRFC 38 | N/A |
| 25 | Solana Actions v1 | jnwng | 2024-06-25 | **Adopted** as Solana Actions | N/A |
| 26 | Multi-Actions (Actions v2) | jnwng | 2024-06-25 | Partly (action chaining) | N/A |
| 27 | Blockchain Links (Blinks) | jnwng | 2024-06-25 | **Adopted** as Blinks | N/A |
| 28 | Blinks chaining | spacemandev | 2024-08-04 | Action chaining in spec | N/A |
| 29 | Input types of blinks and actions | nickfrosty | 2024-07-24 | Typed parameters in spec | N/A |
| 30 | Account Abstraction Interfaces | Elwin | 2025-04-16 | — | N/A |
| 31 | Compatibility of Blinks and Actions | tsmbl | 2024-07-31 | — | N/A |
| 32 | Optional transactions in action chaining | 0xaryan | 2024-09-25 | — | N/A |
| 33 | Sign message in Actions/blinks | nickfrosty | 2025-02-07 | Number collision | N/A |
| 33 | Media types of Blink | 0xaryan | 2024-10-21 | Number collision | N/A |
| 34 | Standardized Relayer API | ilan_g | 2025-01-07 | — | N/A |
| 35 | Address/Domain Association Specification | nickfrosty | 2026-11-05 | — | Watch |
| 36 | Typed message payload rendering in wallets | LukasDeco | 2025-04-16 | — | Background |
| 37 | Efficient block/allow list token standard (forum) | qtmoses | 2026-11-04 | Continued on GitHub as Token ACL | Background |

sRFC 35 is tagged Watch on its title alone: a standard way to associate an address with a domain could let the verify page prove that the program and the Squads vault belong to `mutav.finance`. Its content was not read.

### GitHub-era sRFCs (37 onward)

Source for every row: [SRFCs Discussions](https://github.com/solana-foundation/SRFCs/discussions); the list may continue beyond the first page that was read.

| # | Title | Author | Started | Status | MUTAV |
|---|---|---|---|---|---|
| 37 | Token ACL Standard (block/allow lists, permissionless thaw) — [#2](https://github.com/solana-foundation/SRFCs/discussions/2) | tiago18c | 2025-08-08 | Open; referenced by SF tokenization docs | Watch |
| 38 | Offchain Message Specification v1 | steveluscher | 2025-09-15 | **Closed (settled)**; `solana:signIn` v1.1.0 can wrap SIWS in it | Background |
| 39 | Solana Clear Sign (draft) — [#4](https://github.com/solana-foundation/SRFCs/discussions/4) | tiago18c | 2025-10-27 | Draft | Watch |
| 40 | Vault Standard Program — [#10](https://github.com/solana-foundation/SRFCs/discussions/10) | LHFVII | 2026-03-12 | Open draft; async pivot; reference impl unaudited | Watch |
| 41 | Clear Sign Meta-Intents Extension — [#12](https://github.com/solana-foundation/SRFCs/discussions/12) | paoun-ledger | 2026-05-29 | Open | Background |
| 0042 | Silent Payments for Solana | susruth | 2026-05-31 | Open | N/A |
| XX | Solana Launch Alerts (draft) | ivanalonso-dev | 2026-11-18 | Unnumbered draft | N/A |
| XX | RWA Asset Classification and Data Discovery (draft) — [#15](https://github.com/solana-foundation/SRFCs/discussions/15) | pzupan | 2026-08-19 | Unnumbered draft | Background |
| XX | Solana Agent Trust Infrastructure (draft) | tenequm | 2025-11-19 | Unnumbered draft | N/A |
| XX | did:aip agent DID method (draft) | dr-wilson-empty | 2026-05-09 | Unnumbered draft | N/A |
| XX | AI model watermark provenance (draft) | JadeeeZh | 2025-11-12 | Unnumbered draft | N/A |
| XX | AI model metrics and valuation (draft) | JadeeeZh | 2025-10-29 | Unnumbered draft | N/A |
| — | Solana Agent Protocol | tradingstarllc | 2026-02-09 | Unnumbered | N/A |
| — | Off-chain message signing for PDAs | alberto-crossmint | 2026-02-04 | Unnumbered | Background |

## Verified builds, Program Metadata and wallet specs make up MUTAV's adoption list

The official wallet and developer specs split cleanly into what MUTAV should ship and what it can ignore. The developer-side trio (verified builds, the Program Metadata program and security.txt) share one property that shapes the plan: **each canonical write must be signed by the program's upgrade authority**, which for MUTAV is the Squads multisig. `solana-verify` builds in a deterministic container, uploads a verification PDA signed by the upgrade authority with `verify-from-repo`, then hands off to OtterSec's remote builder with `remote submit-job`. The legacy `--remote` flag is deprecated, and OtterSec runs separate mainnet and devnet endpoints ([solana-verifiable-build](https://github.com/solana-foundation/solana-verifiable-build)). The Program Metadata program attaches an IDL and security data to any program under `idl` and `security` seeds. Canonical entries come from the upgrade authority and non-canonical ones from anyone, and **Solana Explorer reads only canonical Codama IDLs today**, with Anchor IDL and security support described as planned ([Program Metadata](https://github.com/solana-program/program-metadata)). One ordering detail follows. The `security_txt!` macro writes into the ELF, so it must go into the source before the verified build is cut, while the PMP `security` entry can be updated later without a program upgrade ([Neodyme security.txt](https://github.com/neodyme-labs/solana-security-txt)). Batching the verify PDA, the IDL write and the security write into one Squads proposal per deploy or upgrade keeps the signing burden at one approval round, a recommendation rather than a documented requirement.

On the wallet side, the pilot app's wallet connect should be Wallet Standard-first through Anza's Solana extensions (`solana:signTransaction`, `solana:signAndSendTransaction`, `solana:signMessage`, `solana:signIn`) and the wallet adapter ([anza-xyz/wallet-standard](https://github.com/anza-xyz/wallet-standard); [wallet-adapter](https://github.com/anza-xyz/wallet-adapter)). Sign In With Solana only earns its place if the app binds a wallet to an agency or admin-app session; then it is `solana:signIn` with server-side `verifySignIn`, optionally wrapped in an sRFC 38 off-chain message ([solana.com messages and auth](https://solana.com/docs/frontend/messages-and-auth); [Phantom SIWS](https://github.com/phantom/sign-in-with-solana)). The Solana Attestation Service, live since 23 May 2025, issues credentials such as KYC to wallets without putting personal data on-chain, which fits MUTAV's data-minimization rule for later agency KYB ([SAS announcement](https://solana.com/news/solana-attestation-service); [SAS docs](https://solana.com/docs/tools/attestations)). Solana Pay and Actions/Blinks have no clear role in a B2B guarantee flow.

### Official wallet, app and developer specs

| Standard | Maintainer | Status (Dec 2026) | What it is | MUTAV |
|---|---|---|---|---|
| Wallet Standard core — [repo](https://github.com/wallet-standard/wallet-standard) | wallet-standard org (cross-chain; Solana default) | Stable | Window-event wallet discovery and feature registry | Act now |
| Solana Wallet Standard extensions — [repo](https://github.com/anza-xyz/wallet-standard) | Anza | Stable | `solana:*` sign/send/message/sign-in features | Act now |
| Wallet Adapter — [repo](https://github.com/anza-xyz/wallet-adapter) | Anza | Maintained, Wallet Standard-first | React/JS adapter that auto-detects Standard wallets | Background |
| Sign In With Solana / `solana:signIn` — [spec](https://github.com/phantom/sign-in-with-solana) | Phantom (spec), Anza (feature) | v1.1.0 adds sRFC 38 wrapping | EIP-4361-style sign-in with domain binding | Watch |
| Off-chain message v1 (sRFC 38) — [discussion](https://github.com/solana-foundation/SRFCs/discussions?discussions_q=sRFC+38) | Solana Foundation | Settled | Domain-separated envelope for `signMessage` | Background |
| Mobile Wallet Adapter 2.0 — [spec](https://solana-mobile.github.io/mobile-wallet-adapter/spec/spec.html) | Solana Mobile | 2.0 current; Android libs 2.0.2; `signTransactions` deprecated | Dapp-to-mobile-wallet protocol | Background |
| Solana Pay — [docs](https://docs.solanapay.com) | Solana Foundation | Stable (not re-checked) | `solana:` URLs for transfer and transaction requests | N/A |
| Actions and Blinks — [docs](https://solana.com/docs/advanced/actions) | Solana Foundation + Dialect (sRFC 25/27) | Stable (not re-checked) | HTTP API returning signable txs; link unfurling | N/A |
| Verifiable builds (`solana-verify`) — [repo](https://github.com/solana-foundation/solana-verifiable-build) | Solana Foundation repo; Ellipsis Labs maintainers | Active | Deterministic build plus on-chain verification PDA | Act now |
| Program Metadata Program — [repo](https://github.com/solana-program/program-metadata) | `solana-program` org | Active; Zellic audit 2026-06-17 | On-chain IDL and security data per program | Act now |
| Solana Attestation Service — [docs](https://solana.com/docs/tools/attestations) | Solana Foundation + Solana Identity Group | Live on mainnet since 2025-05-23; program id not confirmed | Issuer-signed credentials without on-chain PII | Watch |
| SPL Token Metadata Interface (sRFC 17) — [repo](https://github.com/solana-program/token-metadata) | `solana-program` org | v1.0.1 | Token name/symbol/URI interface | Background |
| Token ACL (sRFC 37) — [discussion](https://github.com/solana-foundation/SRFCs/discussions/2) | sRFC author; SF docs reference it | Open | Block/allow lists for frozen-by-default Token-2022 mints | Watch |

## De facto standards sit outside official governance

These are run by companies or communities. Official tooling depends on several of them (Explorer reads security.txt and Codama IDLs; `solana-verify` calls OtterSec), but no Foundation, Anza or Solana Mobile process governs any of them, and no sRFC or SIMD covers multisig conventions. The Superteam Brazil Vault Standard (SVS-1 to SVS-12, SDK `@stbr/solana-vault`) is a community implementation shared in the sRFC 40 thread, which recommended virtual-share offsets against inflation attacks, a vault-PDA-owned share mint and explicit rounding ([sRFC 40](https://github.com/solana-foundation/SRFCs/discussions/10); [solanabr/solana-vault-standard](https://github.com/solanabr/solana-vault-standard)). Those recommendations are worth checking against MUTAV's reserve math even though MUTAV issues no shares today.

| Standard | Maintainer | Status (Dec 2026) | What it is | MUTAV |
|---|---|---|---|---|
| security.txt for programs — [repo](https://github.com/neodyme-labs/solana-security-txt) | Neodyme | Widely used; also storable in PMP `security` seed | `security_txt!` macro embeds contacts, policy and auditors in the ELF | Act now |
| Codama IDL — [repo](https://github.com/codama-idl/codama) | Codama (community) | Active; the IDL Explorer and PMP prefer | Tree IDL generating Kit/Rust clients; ingests Anchor IDLs | Act now |
| Anchor IDL — [repo](https://github.com/solana-foundation/anchor) | Anchor maintainers | Most common; legacy on-chain IDL account being displaced by PMP | JSON IDL emitted by Anchor | Background |
| OtterSec verify API — [via solana-verify](https://github.com/solana-foundation/solana-verifiable-build) | OtterSec | verify.osec.io (mainnet), verify-devnet.osec.io | Remote builder confirming on-chain hash = repo build | Act now |
| Squads v4 multisig — [repo](https://github.com/Squads-Protocol/v4) | Squads | De facto upgrade-authority multisig; no standard exists | Multisig vaults executing by CPI | Act now |
| Metaplex Token Metadata — [repo](https://github.com/metaplex-foundation/mpl-token-metadata) | Metaplex Foundation | Dominant for classic SPL mints | Metadata PDA per mint | Background |
| Metaplex account compression fork — [docs.rs](https://docs.rs/crate/mpl-account-compression/2.0.0) | Metaplex | Maintained line after SPL's went dormant | Concurrent Merkle trees | N/A |
| Jupiter token list — [jup.ag](https://jup.ag) | Jupiter | Strict/verified lists | Token allowlist for "verified" labels | Background |
| Superteam BR Vault Standard (SVS) — [repo](https://github.com/solanabr/solana-vault-standard) | Superteam Brazil | Community family SVS-1…12; not SF-governed | Share-vault reference programs | Watch |
| Bonfida SNS SDK — [releases](https://github.com/Bonfida/sns-sdk/releases) | Bonfida | Runs the former SPL Name Service | `.sol` names | N/A |

## Conclusion

The catalogue changes the shape of MUTAV's pre-mainnet risk more than its size. The runtime has moved under MUTAV's feet in 2026, with a new consensus, half-length slots, a new transaction format, a frozen Token program and falling rent, yet almost none of it reaches an Anchor program that keeps time in unix seconds and sits far inside every CPI and compute limit. What does reach it is deployment, not execution. The sBPF v3 cut-over, the Loader v3 resize and ExtendProgram changes, and the requirement that verified builds and canonical metadata be signed by the upgrade authority all act at the moment MUTAV deploys or upgrades through Squads. MUTAV's real exposure is its deploy-and-upgrade runbook, and that runbook is worth rehearsing end to end on devnet, where SIMD-0500 and SIMD-0433 are already live, before the first mainnet proposal.

The second implication concerns assets. Choosing a classic SPL mint is now the conservative choice at the program level as well as the issuer level, because the Token program is immutable while Token-2022 is upgradeable and carries extensions that let an issuer move, freeze, pause or hide reserve balances. Accepting a Token-2022 stable would cost more than an admission check in code. MUTAV would also have to show issuer powers on the transparency page and weight coverage by issuer trust, which the current "reserve ≥ required coverage" proof does not express. Two facts would change this analysis, and neither was established in the notes: which USD stables MUTAV would accept on Solana and which extensions they enable, and how `Clock::unix_timestamp` behaves under Alpenglow at 200 ms slots.
