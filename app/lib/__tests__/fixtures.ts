import type { ProtocolConfig, ReserveConfig, VaultState } from "@mutav-finance/mutav-protocol-solana";

export const BRL = 1_000_000n;

const NONE = "11111111111111111111111111111111";

/** A pilot-shaped protocol config: 20% take, 10% floor, nothing pending. */
export function protocol(over: Partial<ProtocolConfig> = {}): ProtocolConfig {
  return {
    paused: 0,
    feeTakeBps: 2_000,
    minCoverageRatioBps: 1_000,
    maxCoverAdjustBpsCeiling: 0,
    admin: NONE,
    pauser: NONE,
    guardians: [NONE, NONE, NONE],
    pendingAdmin: NONE,
    pendingAdminReadyAt: 0n,
    pendingAdminExpiresAt: 0n,
    pendingPauser: NONE,
    pendingPauserExpiresAt: 0n,
    rentCollector: NONE,
    pendingRentCollector: NONE,
    pendingRentCollectorAt: 0n,
    pendingRentCollectorExpiresAt: 0n,
    complianceAccount: NONE,
    pendingComplianceAccount: NONE,
    pendingComplianceAt: 0n,
    pendingComplianceExpiresAt: 0n,
    reserveCount: 1,
    ...over,
  } as unknown as ProtocolConfig;
}

/** A pilot-shaped reserve config: c = 100%, devnet example caps. */
export function config(over: Partial<ReserveConfig> = {}): ReserveConfig {
  return {
    coverageRatioBps: 10_000,
    productMask: 1n,
    riskBandMin: 0,
    riskBandMax: 255,
    closeDelaySecs: 0n,
    settleGraceSecs: 0n,
    disabledOps: 0,
    pendingOperator: NONE,
    pendingOperatorExpiresAt: 0n,
    pendingPaymentsAccount: NONE,
    pendingPaymentsAt: 0n,
    pendingPaymentsExpiresAt: 0n,
    pendingTreasuryAccount: NONE,
    pendingTreasuryAt: 0n,
    pendingTreasuryExpiresAt: 0n,
    featureFlags: 0n,
    maxCoverAdjustUntil: 0n,
    // No asset slot (ADR 0041): a 100% settlement floor and no cached slot value.
    maxHeldBps: 0,
    maxValueAgeSecs: 0,
    caps: {
      maxTvl: 100_000n * BRL,
      maxCoverPerGuarantee: 30_000n * BRL,
      maxClaimPerCall: 10_000n * BRL,
      maxClaimPerPeriod: 20_000n * BRL,
      minRequest: 1_000n * BRL,
      maxRequest: 30_000n * BRL,
      maxNavMoveBps: 10_000,
      stressBuffer: 0n,
      maxQueueWaitSecs: 0n,
      maxReinstateAge: 0n,
      maxCoverAdjustBps: 0,
      // Off (0); every decoded config carries them, and configParamsDiff checks each field (#151).
      maxNewCoverPerPeriod: 0n,
      maxOpenProvisions: 0n,
      reserved: new Uint8Array(30),
    },
    ...over,
  } as unknown as ReserveConfig;
}

export function state(over: Partial<VaultState> = {}): VaultState {
  return {
    mode: 0,
    brsBalance: 0n,
    remainingCoverTotal: 0n,
    provisions: 0n,
    sharesOutstanding: 0n,
    feesInTotal: 0n,
    feeTakeTotal: 0n,
    claimsPaidTotal: 0n,
    depositHead: 0n,
    redeemHead: 0n,
    claimDayBuckets: Array(31).fill(0n),
    claimDayAnchor: 0n,
    ...over,
  } as unknown as VaultState;
}
