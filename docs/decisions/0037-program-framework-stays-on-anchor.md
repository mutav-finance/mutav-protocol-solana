# 0037 — The program stays on Anchor through the layout reset and the external audit

- **Status:** Proposed (2026-12-04). Decider: Julia (CTO). Records a choice the program has made since the stack research of 2026-09-30 ([Solana landscape and stack](../research/solana-landscape-and-stack.md)) but never wrote down as a decision with exit conditions. Changes no instruction, account, event or economic rule, so it needs no spec update.

## Context

The program is written with Anchor (1.2.2 since #138). Pinocchio, Anza's zero-dependency program library, and newer frameworks (Quasar, Typhoon, Star Frame, Steel) promise lower compute and smaller binaries. Anchor 2.0, a rewrite on Pinocchio, is at release candidate 4 (2026-11-14). Before the layout reset (ADRs 0033 to 0036) and the external audit, the question is whether to change framework while a change is still cheap. The research behind this ADR was done on 2026-12-02 to 2026-12-04; the figures below are from it.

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

## Decision

1. **The program stays on Anchor 1.2.x through the layout reset and the external audit.** Patch releases are taken as they come, after CI.
2. **No partial port.** No separate Pinocchio program for a hot path (there is none), and no hand-rolled raw account paths beyond the existing event self-CPI, unless a trigger below fires.
3. **The question reopens only if one of these happens:**
   1. A Squads proposal needs more than about 300k CU and cannot be split.
   2. An on-chain structure grows past about 10 KB, where zero-copy starts to pay.
   3. `pay_claim` needs priority fees to stay live.
   4. Anchor 2.0 ships a stable release, with an independent audit and a documented compatibility mode for v1 discriminators and layouts.
4. **If a trigger fires before mainnet, the change lands at the layout reset or not at all.** After mainnet `initialize`, any framework change must keep every live account byte-identical, proven by the golden layout tests.
5. **Anchor 2.0 is evaluated, not adopted:** when trigger 4 nears, port `register_guarantee` as a spike and check it against the golden layout fixtures and the client vectors.

## Consequences

- Audits #1 to #3, the test suite, the Codama client and the CI gates stay valid. The external audit is scoped against Anchor code.
- The program keeps paying Anchor's overhead: about 450 CU per instruction and a larger binary. At pilot volume (about 100 leases a month, no priority fee) that costs nothing; a full rewrite was estimated at 12 to 20 person-weeks plus a new internal review, to save about R$1k of refundable rent.
- `opt-level = 3` remains a zero-code lever (25 to 49% fewer CU for about 1.16 SOL more rent) if compute ever matters before a trigger fires.
- Toolchain work continues regardless of framework: the first mainnet binary must be sBPF v3 (SIMD-0500, #137).
