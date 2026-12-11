# 0037 — The program stays on Anchor through the layout reset and the external audit

- **Status:** Accepted (Julia, 2026-12-10). Proposed (2026-12-04). Decider: Julia (CTO). Records a choice the program has made since the stack research of 2026-09-30 ([Solana landscape and stack](../research/solana-landscape-and-stack.md)) but never wrote down as a decision with exit conditions. Changes no instruction, account, event or economic rule, so it needs no spec update.

## Context

The program is written with Anchor (1.2.2 since #138). Pinocchio, Anza's zero-dependency program library, and newer frameworks (Quasar, Typhoon, Star Frame, Steel) promise lower compute and smaller binaries. Anchor 2.0, a rewrite on Pinocchio, is at release candidate 4 (2026-11-14). Before the layout reset (ADRs 0033 to 0036) and the external audit, the question is whether to change framework while a change is still cheap. The research behind this ADR was done on 2026-12-02 to 2026-12-04; the figures below are from it. Three of its reports are in the repo: [MUTAV on Pinocchio](../research/mutav-on-pinocchio-architecture.md) (the port blueprint, if a reopen trigger fires), [Solana TVL and volume by pattern](../research/solana-tvl-and-volume-by-pattern.md) and [Official Solana standards catalogue](../research/official-solana-standards-catalogue.md).

The target this program is audited for is **100,000 active guarantees**, not the pilot's ~100. The choice is judged at that scale.

What the program has today:

- 37 instructions, 7 account types, about 9.4k lines of Rust. 41 account contexts carry 163 Anchor constraint attributes and 106 seed derivations; 52 accounts are `InterfaceAccount`.
- Compute: 21k to 66k CU per instruction at the size-optimised build; the worst case is about 210k CU (`initialize` through Squads). Nothing comes within 30% of the 1.4M limit, and no priority fee is set.
- Binary: 724 KB, about 3.7 SOL of refundable program rent.
- Tooling built on the Anchor IDL: the Codama client, the client-diff and `idl-compat` CI gates, `verify-proposal`, and the governance watch. About 20k lines of LiteSVM and property tests.
- Internal audits #1 to #3 all reviewed the Anchor account validation.

What the ecosystem shows:

- Anchor 1.2.x is stable, maintained by OtterSec, and patched on its older lines too. Version 1.2.0 cut the fixed per-instruction overhead by 30 to 40%; the gap to Pinocchio is now about 450 CU per instruction.
- Anchor programs hold about 65 to 69% of Solana DeFi TVL outside liquid staking, including every top lending market but one. Large protocols that adopted Pinocchio (Orca, Meteora) did it inside their Anchor programs. The only full rewrite found is Anza's own SPL Token (p-token).
- Pinocchio is pre-1.0 and has broken its API in every minor release. It performs no account checks by default. An audit firm that sells Pinocchio reviews reports finding more bugs in Pinocchio programs than in equivalent Anchor ones, mostly a check present in one handler and missing in a near-identical one.
- Quasar, Typhoon and Star Frame are beta or pre-1.0 and unaudited; Steel is quiet. None runs a top-50 protocol.
- Anchor 2.0 has had two reviews by OtterSec, which also maintains it; no independent audit is published and there is no stable release date. It replaces Borsh, and whether it keeps v1's discriminators and byte layouts is unverified.

What changes at 100,000 guarantees, and what does not:

- **Security weighs more, not less.** The cover the reserve backs grows with the book, so Anchor's declarative checks and an audit on code auditors know are worth more at scale.
- **Compute is still not a cost.** Even a million transactions a year cost about 5 SOL in base fees. The ~450 CU per instruction a port would save matters only with priority fees.
- **Rent is a layout question, not a framework one.** A 192-byte guarantee record (ADR 0036) locks about 0.0016 to 0.0022 SOL, so 100,000 lock about 160 to 220 SOL, refundable on close; the rent cut of SIMD-0437 step 3 would roughly halve it. Pinocchio writes the same bytes, so it saves nothing here.
- **The limits that do appear at scale are framework-neutral:** write contention on shared accounts (every `register_guarantee`, fee contribution and `pay_claim` writing the same reserve state, under a per-account CU budget per 200 ms slot); any instruction whose cost grows with the book (loops over guarantees, queue entries or `remaining_accounts`); off-chain reads of the book (the coverage proof, the transparency page and the governance watch cannot scan 100,000 accounts per request); `pay_claim` landing under congestion (about 2,500 claims a month at 2.5% delinquency); and the operator's monthly transaction volume. A port to another framework fixes none of them.

## Decision

1. **The program stays on Anchor 1.2.x through the layout reset and the external audit.** Patch releases are taken as they come, after CI.
2. **No partial port.** No separate Pinocchio program for a hot path (there is none), and no hand-rolled raw account paths beyond the existing event self-CPI, unless a trigger below fires.
3. **The question reopens only if one of these happens:**
   1. A Squads proposal needs more than about 300k CU and cannot be split.
   2. An on-chain structure grows past about 10 KB, where zero-copy starts to pay.
   3. `pay_claim` needs priority fees to stay live.
   4. Anchor 2.0 ships a stable release, with an independent audit and a documented compatibility mode for v1 discriminators and layouts.
4. **A triggered change starts as a targeted Pinocchio path inside the Anchor program**, as Orca and Meteora did, with the golden layout tests proving no byte moved. A full port is considered only if that is not enough.
5. **If a trigger fires before mainnet, the change lands at the layout reset or not at all.** After mainnet `initialize`, any framework change must keep every live account byte-identical, proven by the golden layout tests.
6. **The hand-rolled event self-CPI stays as it is.** Moving it to Pinocchio would add a pre-1.0 dependency and `unsafe` account conversions to the audited program for a few hundred CU per event. If its heap use ever returns, a fixed 256-byte buffer fixes it with no new dependency.
7. **Anchor 2.0 is evaluated, not adopted:** when trigger 4 nears, port `register_guarantee` as a spike and check it against the golden layout fixtures and the client vectors.

## Consequences

- Audits #1 to #3, the test suite, the Codama client and the CI gates stay valid. The external audit is scoped against Anchor code.
- The program keeps paying Anchor's overhead: about 450 CU per instruction and a larger binary. At pilot volume (about 100 leases a month, no priority fee) that costs nothing; a full rewrite was estimated at 12 to 20 person-weeks plus a new internal review, to save about R$1k of refundable rent.
- `opt-level = 3` remains a zero-code lever (25 to 49% fewer CU for about 1.16 SOL more rent) if compute ever matters before a trigger fires.
- Toolchain work continues regardless of framework: the first mainnet binary must be sBPF v3 (SIMD-0500, #137).
- Scale work moves to where the limits are: a 100,000-guarantee scale model (hot-account CU per instruction, no instruction whose cost grows with the book, rent now and after SIMD-0437, monthly transaction and fee budget, indexer and coverage-proof reads) joins the external audit's preparation, so the auditor reviews against a stated load. A priority-fee policy for operator transactions, `pay_claim` first, is part of it.
