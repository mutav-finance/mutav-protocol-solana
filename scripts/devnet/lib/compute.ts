/**
 * Compute-unit limits for the transactions the deploy scripts compose. The
 * program is built with `opt-level = "z"` (smaller ProgramData, more compute
 * units per instruction), so a Squads execute or a full `init_reserve` can
 * pass the runtime's 200,000-CU default for a one-instruction transaction.
 * Each limit is about 1.5x the worst case measured in LiteSVM, under the
 * 1,400,000 maximum: see docs/technical-resources/compute-units.md
 * (`cargo test -p mutav-tests --test compute`).
 */
import { address, type Instruction } from '@solana/kit';

export const COMPUTE_BUDGET_PROGRAM = address('ComputeBudget111111111111111111111111111111');

/** The most a transaction can request. */
export const MAX_COMPUTE_UNIT_LIMIT = 1_400_000;

/** `init_reserve` signed directly (local dry run, fork test): worst case 189,617 CU (with the locked minimum shares, ADR 0038 d1). */
export const INIT_RESERVE_COMPUTE_UNIT_LIMIT = 285_000;

/**
 * `pay_claim`: worst case 96,657 CU (approved, exhausting, both book totals
 * clamped). About 1.7x, not 1.5x: running out of compute must never act as
 * a refusal of a claim payment.
 */
export const PAY_CLAIM_COMPUTE_UNIT_LIMIT = 165_000;

/** `refresh` + `set_reserve_config` (every field) + `refresh` signed directly: worst case 228,609 CU. */
export const CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT = 345_000;

/** What Squads v4 `vault_transaction_execute` adds on top of the inner instructions (25,000 to 60,000 CU). */
export const SQUADS_OVERHEAD_COMPUTE_UNITS = 60_000;

/**
 * The transaction that runs Squads v4 `vault_transaction_execute` for any
 * proposal these scripts write, except the refresh bundle and the reserve
 * init. Worst case: one `init_reserve` alone through the admin multisig
 * (241,636 CU measured through Squads v4, 2026-12-09); the
 * durable-nonce check adds about 2,000 CU to each admin instruction
 * (layout pass 3.1), inside the margin.
 */
export const SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT = 320_000;

/**
 * The reserve-init proposal (init.ts --step reserve): `init_reserve` +
 * `set_reserve_config(MaxNewCoverPerPeriod)` in one vault transaction.
 * Measured through Squads v4 in LiteSVM: 284,309–302,309 CU (2026-12-09),
 * 0.94 of SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT; about 1.5x here.
 */
export const SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT = 455_000;

/** A proposal holding the `refresh`, `set_reserve_config`, `refresh` bundle (caps.ts). */
export const SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT = CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT + SQUADS_OVERHEAD_COMPUTE_UNITS;

/** Compute Budget `SetComputeUnitLimit` (instruction 2, `u32` units). */
export function setComputeUnitLimitInstruction(units: number): Instruction {
  if (!Number.isInteger(units) || units < 1 || units > MAX_COMPUTE_UNIT_LIMIT) {
    throw new Error(`compute-unit limit must be an integer in [1, ${MAX_COMPUTE_UNIT_LIMIT}], got ${units}`);
  }
  const data = new Uint8Array(5);
  data[0] = 2;
  new DataView(data.buffer).setUint32(1, units, true);
  return { programAddress: COMPUTE_BUDGET_PROGRAM, accounts: [], data };
}
