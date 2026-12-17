/**
 * The coverage matrix: every instruction of the program, its row number, and
 * who may sign it. A step's id starts with its row number (`44.over-cap`).
 * `gate` lists the actors the program accepts; the engine tries every other
 * one and expects `Unauthorized`. `null`: nobody is refused by role.
 */
import { MutavInstruction } from "@mutav-finance/mutav-protocol-solana";
import type { Actor } from "./run";

export type InstructionName = keyof typeof MutavInstruction;

const ADMIN: Actor[] = ["admin"];
const VETOERS: Actor[] = ["pauser", "guardian1", "guardian2", "guardian3"];
const ADMIN_AND_VETOERS: Actor[] = ["admin", ...VETOERS];
/** The operator of the reserve is whoever its config names; the engine never counts the actual signer as a wrong one. */
const OPERATOR: Actor[] = ["operator"];
/** The signer must own the request, or be the proposed key: every other key is refused. */
const OWNER: Actor[] = [];

export const MATRIX: Record<InstructionName, { row: number; gate: Actor[] | null }> = {
  InitializeProtocol: { row: 1, gate: ["deployer"] },
  InitReserve: { row: 2, gate: ADMIN },
  PromoteReserve: { row: 3, gate: ADMIN },
  CreateProduct: { row: 4, gate: ADMIN },
  ActivateProduct: { row: 5, gate: ADMIN },
  RetireProduct: { row: 6, gate: ADMIN_AND_VETOERS },
  SetProtocolConfig: { row: 7, gate: ADMIN },
  SetReserveConfig: { row: 8, gate: ADMIN },
  ProposeConfigChange: { row: 9, gate: ADMIN },
  ActivateConfigChange: { row: 10, gate: null },
  CancelConfigChange: { row: 11, gate: ADMIN_AND_VETOERS },
  SetAgencyExposureLimit: { row: 12, gate: ADMIN },
  SetAllowlistRoot: { row: 13, gate: ADMIN },
  ClearFulfilHalt: { row: 14, gate: ADMIN },
  ProposeOperator: { row: 15, gate: ADMIN },
  AcceptOperator: { row: 16, gate: OWNER },
  CancelPendingOperator: { row: 17, gate: ["admin", "guardian1", "guardian2", "guardian3"] },
  ProposeRole: { row: 18, gate: ADMIN },
  AcceptRole: { row: 19, gate: OWNER },
  ProposeAdmin: { row: 20, gate: ADMIN },
  AcceptAdmin: { row: 21, gate: OWNER },
  // The pauser and the guardians may cancel a pending admin, so P8 tries them on the pauser role by hand.
  CancelPending: { row: 22, gate: ADMIN_AND_VETOERS },
  SetGuardians: { row: 23, gate: ADMIN },
  RevokePauser: { row: 24, gate: ADMIN },
  Pause: { row: 25, gate: ADMIN_AND_VETOERS },
  Unpause: { row: 26, gate: ADMIN },
  // ADR 0044 (its own PR): guardians may revoke the operator. Steps `27.guardian-*` in P8.
  RevokeOperator: { row: 27, gate: ADMIN_AND_VETOERS },
  ProposeDestination: { row: 28, gate: ADMIN },
  ActivatePendingDestination: { row: 29, gate: null },
  CancelPendingDestination: { row: 30, gate: ADMIN_AND_VETOERS },
  OpenAgencyBook: { row: 31, gate: OPERATOR },
  RegisterGuarantee: { row: 32, gate: OPERATOR },
  AdjustCover: { row: 33, gate: OPERATOR },
  FinalizeCoverAdjustment: { row: 34, gate: null },
  CancelCoverAdjustment: { row: 35, gate: ["operator", ...VETOERS] },
  RecordLiabilityEnd: { row: 36, gate: OPERATOR },
  AmendRefs: { row: 37, gate: OPERATOR },
  CloseGuarantee: { row: 38, gate: OPERATOR },
  ContributeFees: { row: 39, gate: OPERATOR },
  SweepIncome: { row: 40, gate: OPERATOR },
  FileClaim: { row: 41, gate: OPERATOR },
  ApproveClaim: { row: 42, gate: ADMIN },
  VetoApproval: { row: 43, gate: VETOERS },
  PayClaim: { row: 44, gate: OPERATOR },
  SettlePayout: { row: 45, gate: OPERATOR },
  RecordLateSettlement: { row: 46, gate: OPERATOR },
  WithdrawFiling: { row: 47, gate: ADMIN },
  RequestDeposit: { row: 48, gate: OWNER },
  CancelDeposit: { row: 49, gate: ADMIN },
  FulfilDeposits: { row: 50, gate: ADMIN },
  ClaimShares: { row: 51, gate: OWNER },
  RequestRedeem: { row: 52, gate: OWNER },
  CancelRedeem: { row: 53, gate: ADMIN },
  FulfilRedeems: { row: 54, gate: ADMIN },
  ClaimAssets: { row: 55, gate: OWNER },
  AdvanceQueueHead: { row: 56, gate: null },
  Refresh: { row: 57, gate: null },
  CloseClaimFiling: { row: 58, gate: null },
  CloseGuaranteeAccount: { row: 59, gate: null },
  WithdrawExcessRent: { row: 60, gate: null },
  Skim: { row: 61, gate: null },
  ClassifyUnsolicited: { row: 62, gate: ADMIN },
  BookUnsolicited: { row: 63, gate: ADMIN },
  ReturnUnsolicited: { row: 64, gate: ADMIN },
  AddExternalSlot: { row: 65, gate: ADMIN },
  SetExternalBounds: { row: 66, gate: ADMIN },
  MoveToCustody: { row: 67, gate: ADMIN },
  // The token program refuses a wrong custody authority, not MUTAV: P9 tries it by hand.
  ReturnFromCustody: { row: 68, gate: null },
  PostExternalValue: { row: 69, gate: ADMIN },
  MarkDownExternal: { row: 70, gate: ADMIN_AND_VETOERS },
};

/** Instructions with a step that only lands after a day or more: missing from a localnet rehearsal, covered by the soak on devnet. */
export const NEEDS_THE_SOAK: InstructionName[] = ["FinalizeCoverAdjustment"];

/** Instructions the runner only ever sees refused, with the reason. The coverage test allows no other gap. */
export const NO_SUCCESSFUL_STEP: Partial<Record<InstructionName, string>> = {
  CloseClaimFiling: "reclaim waits at least 30 days after the guarantee closes: the happy path is LiteSVM only (tests/tests/reclaim.rs)",
  CloseGuaranteeAccount: "reclaim waits at least 30 days after the guarantee closes: the happy path is LiteSVM only (tests/tests/reclaim.rs)",
};
