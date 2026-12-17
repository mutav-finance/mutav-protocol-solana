/**
 * Instruction composers for the deploy steps (layout pass, plan §7.2). Each
 * takes the signer *roles* as `TransactionSigner`s: for a Squads proposal
 * they are no-op signers for the vault address (the vault signs when the
 * proposal executes); in the local dry run they are throwaway in-memory
 * keys. Nothing here signs.
 *
 * Every admin instruction carries the instructions sysvar (the durable-nonce
 * refusal, ADR 0034 §3): the Codama client fills it in by default.
 */
import {
  AccountRole,
  address,
  getAddressEncoder,
  getProgramDerivedAddress,
  type Address,
  type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import {
  adjustmentPda,
  configParamsDiff,
  configParamsNeedRefresh,
  externalSlotPda,
  findIncomeInboxAddress,
  findProgramDataAddress,
  findOwnerTokenAddress,
  bookPda,
  filingPda,
  getActivateConfigChangeInstruction,
  getAddExternalSlotInstruction,
  getAdjustCoverInstruction,
  getCancelConfigChangeInstruction,
  getCloseClaimFilingInstruction,
  getCloseGuaranteeAccountInstruction,
  getFinalizeCoverAdjustmentInstruction,
  getMarkDownExternalInstruction,
  getMoveToCustodyInstruction,
  getPostExternalValueInstruction,
  getProposeConfigChangeInstruction,
  getRecordLateSettlementInstruction,
  getReturnFromCustodyInstruction,
  getRevokePauserInstruction,
  getSetAgencyExposureLimitInstruction,
  getSetExternalBoundsInstruction,
  getVetoApprovalInstruction,
  getWithdrawExcessRentInstruction,
  getWithdrawFilingInstruction,
  guaranteePda,
  MAX_PENDING_PARAMS,
  pendingConfigPda,
  protocolParamLoosens,
  reserveParamLoosens,
  type PendingParam,
  findReserveAddresses,
  getAcceptAdminInstruction,
  getAcceptOperatorInstruction,
  getAcceptRoleInstruction,
  getActivatePendingDestinationInstruction,
  getActivateProductInstruction,
  getCancelPendingDestinationInstruction,
  getCancelPendingInstruction,
  getCancelPendingOperatorInstruction,
  getCreateProductInstruction,
  getInitializeProtocolInstruction,
  getInitReserveInstruction,
  getPromoteReserveInstruction,
  getProposeAdminInstruction,
  getProposeDestinationInstruction,
  getProposeOperatorInstruction,
  getProposeRoleInstruction,
  getRefreshInstruction,
  getSetAllowlistRootInstruction,
  getSetGuardiansInstruction,
  getSetProtocolConfigInstruction,
  getSetReserveConfigInstruction,
  productPda,
  operatorKeyPda,
  withExternalSlot,
  withOperatorKeyMarkers,
  withPendingExternalSlot,
  expectBytes32,
  type CapsInput,
  type CreateProductArgs,
  type ExternalBounds,
  type ExternalSlot,
  type ProtocolConfig,
  type ProtocolParam,
  type ReserveConfig,
  type ReserveParam,
} from '../../../clients/js/src';
import type { DeployConfig } from './config';

/** Role ids of `propose_role` / `accept_role` / `cancel_pending` (ADR 0020). The operator has its own instructions (ADR 0033). */
export const ROLE_OPERATOR = 1;
export const ROLE_PAUSER = 2;
export const ROLE_ADMIN = 3;

/** Destination kinds of `propose_destination` (ADR 0034 §7). */
export const DEST_PAYMENTS = 1;
export const DEST_TREASURY = 2;
export const DEST_RENT_COLLECTOR = 3;
export const DEST_COMPLIANCE = 4;
/** The external slot's custody account (ADR 0043 d5); the slot is the remaining account. */
export const DEST_CUSTODY = 5;

export const BPF_LOADER_UPGRADEABLE = address('BPFLoaderUpgradeab1e11111111111111111111111');
export const SYSTEM_PROGRAM = address('11111111111111111111111111111111');
export const TOKEN_PROGRAM = address('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA');

export const ASSOCIATED_TOKEN_PROGRAM = address('ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL');

const DEFAULT_ADDRESS = address('11111111111111111111111111111111');
const DAY = 86_400n;
const BRS = 1_000_000n;

/** The associated token account of `owner` for `mint` (classic SPL Token). */
export async function associatedTokenAddress(owner: Address, mint: Address, tokenProgram = TOKEN_PROGRAM): Promise<Address> {
  const e = getAddressEncoder();
  const [ata] = await getProgramDerivedAddress({
    programAddress: ASSOCIATED_TOKEN_PROGRAM,
    seeds: [e.encode(owner), e.encode(tokenProgram), e.encode(mint)],
  });
  return ata;
}

/** The program's `ProgramData` account; the SDK owns the derivation (#151). */
export const programDataAddress = (programId: Address): Promise<Address> =>
  findProgramDataAddress({ programAddress: programId });

/** The program and the reserve an instruction is for. */
export type Target = Pick<DeployConfig, 'programId' | 'reserveIndex'>;
const opts = (cfg: Target) => ({ programAddress: cfg.programId });
const reserveOf = (cfg: Target) => findReserveAddresses(cfg.reserveIndex, opts(cfg));

/** The chain as the composers read it: the protocol, the deploy file's reserve and its external slot when it has one (ADR 0043). */
export type Chain = { protocol: ProtocolConfig; reserve: ReserveConfig; external?: ExternalSlot };

// ---------------------------------------------------------------- the init sequence (plan §7.2)

/** `initialize_protocol`: signed by the program's upgrade authority, which also pays. */
export async function composeInitializeProtocol(
  cfg: DeployConfig,
  s: { upgradeAuthority: TransactionSigner; payer: TransactionSigner },
): Promise<Instruction> {
  const a = await reserveOf(cfg);
  return getInitializeProtocolInstruction(
    {
      payer: s.payer,
      upgradeAuthority: s.upgradeAuthority,
      programData: await programDataAddress(cfg.programId),
      protocol: a.protocol,
      eventAuthority: a.eventAuthority,
      program: cfg.programId,
      admin: cfg.admin,
      pauser: cfg.pauser,
      feeTakeBps: cfg.feeTakeBps,
      minCoverageRatioBps: cfg.minCoverageRatioBps,
      maxCoverAdjustBpsCeiling: cfg.maxCoverAdjustBpsCeiling,
      rentCollector: cfg.rentCollector,
    },
    opts(cfg),
  );
}

/** Category codes of the rental guarantee (programs/mutav/src/constants.rs `CAT_*`). */
const CAT = { unpaidObligation: 1, charges: 2, damage: 3, recoveryCosts: 6, other: 7 } as const;
const RULE_ACCRUAL_WITHIN_LIABILITY = 1;
const RULE_REQUIRES_RETURN = 2;
const END_RETURNS_ASSET = 1;
const END_BY_GUARANTOR_NOTICE = 2;
const END_DEFINED = 0x80;

/**
 * The rental guarantee, product 1 version 1 (plan D10; the Rust twin is
 * `product_v1()` in tests/src/helpers/products.rs). `terms_hash` is zero
 * until the rental template is frozen.
 */
export function productV1(): CreateProductArgs {
  const categoryRules = new Uint8Array(32);
  for (const c of [CAT.unpaidObligation, CAT.charges, CAT.other]) categoryRules[c] = RULE_ACCRUAL_WITHIN_LIABILITY;
  for (const c of [CAT.damage, CAT.recoveryCosts]) categoryRules[c] = RULE_REQUIRES_RETURN;
  const endReasonRules = new Uint8Array(8);
  endReasonRules[1] = END_DEFINED | END_RETURNS_ASSET;
  endReasonRules[2] = END_DEFINED | END_BY_GUARANTOR_NOTICE;
  return {
    productId: 1,
    version: 1,
    kind: 1,
    legs: [
      { meaning: 1, categoryMask: 0b1000_0110 },
      { meaning: 2, categoryMask: 0b1101_1110 },
      { meaning: 0, categoryMask: 0 },
      { meaning: 0, categoryMask: 0 },
    ],
    categoryRules,
    adjustEnabled: 1,
    adjustIntervalSecs: 365n * DAY,
    adjustWindowSecs: 30n * DAY,
    adjustDelaySecs: 48n * 3_600n,
    adjustProposalLifetimeSecs: 30n * DAY,
    claimsTailSecs: 365n * DAY,
    paymentTermSecs: 0n,
    guarantorNoticeSecs: 120n * DAY,
    termsHash: new Uint8Array(32),
    endReasonRules,
    // ADR 0036 decision 15b: leaf format v1.
    refSchema: 1,
  };
}

/**
 * `create_product(args)`, one admin proposal. The admin vault pays the rent.
 * Activation is a later proposal: it waits `config_delay_secs` from creation
 * (audit #5 NEW-P2-2; `composeActivateProduct`).
 */
export async function composeCreateProduct(cfg: DeployConfig, admin: TransactionSigner, args = productV1()): Promise<Instruction[]> {
  if (args.version !== 1) throw new Error('only version 1 is composed here (a later version names its previous one)');
  const a = await reserveOf(cfg);
  const product = await productPda(args.productId, args.version, opts(cfg));
  const base = { protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId };
  return [getCreateProductInstruction({ ...base, admin, payer: admin, product, args }, opts(cfg))];
}

/** `activate_product(id, version)`, admin; valid once `created_at + config_delay_secs` has passed. */
export async function composeActivateProduct(cfg: DeployConfig, admin: TransactionSigner, productId = 1, version = 1): Promise<Instruction[]> {
  const a = await reserveOf(cfg);
  const product = await productPda(productId, version, opts(cfg));
  const base = { protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId };
  return [getActivateProductInstruction({ ...base, authority: admin, product, productId, version }, opts(cfg))];
}

/** Pilot eligibility (plan D17): product 1 only, every risk band. */
export const PILOT_PRODUCT_MASK = 0b1n;
export const PILOT_RISK_BANDS = { min: 0, max: 255 } as const;

/** Plan D6: a reserve starts in its sandbox with these caps at most; `caps.ts` raises them to the file after `promote_reserve`. */
export const SANDBOX_MAX_TVL = 10_000n * BRS;
export const SANDBOX_MAX_REQUEST = 1_000n * BRS;

const min = (a: bigint, b: bigint) => (a < b ? a : b);

/** The file's caps as `init_reserve` writes them: the sandbox limits applied (plan D6), carves left out at 0. */
export function sandboxCaps(cfg: DeployConfig): CapsInput {
  // Not an `init_reserve` field: `composeSetNewCoverBudget` sets it, unclamped.
  const { maxNewCoverPerPeriod: _, ...caps } = cfg.caps;
  const maxTvl = min(cfg.caps.maxTvl, SANDBOX_MAX_TVL);
  const maxRequest = min(cfg.caps.maxRequest, SANDBOX_MAX_REQUEST);
  return {
    ...caps,
    maxTvl,
    maxRequest,
    minRequest: min(cfg.caps.minRequest, maxRequest),
    stressBuffer: min(cfg.caps.stressBuffer ?? 0n, maxTvl),
    maxQueueWaitSecs: cfg.caps.maxQueueWaitSecs ?? 0n,
    maxReinstateAge: cfg.caps.maxReinstateAge ?? 0n,
  };
}

/** `init_reserve(reserveIndex)`, in its sandbox. Admin; the admin vault pays the rent. */
export async function composeInitReserve(cfg: DeployConfig, admin: TransactionSigner): Promise<Instruction> {
  const a = await reserveOf(cfg);
  return getInitReserveInstruction(
    {
      admin,
      payer: admin,
      protocol: a.protocol,
      reserveMint: cfg.reserveMint,
      reserveConfig: a.config,
      state: a.state,
      vaultAuthority: a.vaultAuthority,
      shareMint: a.shareMint,
      reserve: a.reserve,
      pendingDeposits: a.pendingDeposits,
      pendingRedemptions: a.pendingRedemptions,
      claims: a.claims,
      unsolicited: a.unsolicited,
      // ADR 0017: the income inbox Nora pays, created idempotently.
      incomeInbox: await findIncomeInboxAddress({
        vaultAuthority: a.vaultAuthority,
        reserveMint: cfg.reserveMint,
        tokenProgram: cfg.reserveTokenProgram,
      }),
      // Audit #5 AV-P2-2: the operator's permanent marker, created if absent.
      operatorKey: await operatorKeyPda(cfg.operator, opts(cfg)),
      // ADR 0038 d1: the locked minimum shares, paid at par from the payer's
      // (the admin vault's) reserve-mint associated token account, which
      // must hold LOCKED_MIN_SHARES (10 BRS) before the proposal executes.
      lockedShares: a.lockedShares,
      lockedSource: await findOwnerTokenAddress({
        owner: admin.address,
        mint: cfg.reserveMint,
        tokenProgram: cfg.reserveTokenProgram,
      }),
      treasuryAccount: cfg.treasuryAccount,
      paymentsAccount: cfg.paymentsAccount,
      reserveTokenProgram: cfg.reserveTokenProgram,
      eventAuthority: a.eventAuthority,
      program: cfg.programId,
      reserveIndex: cfg.reserveIndex,
      jurisdiction: new TextEncoder().encode(cfg.jurisdiction),
      operator: cfg.operator,
      mutavCapitalWallet: cfg.mutavCapitalWallet,
      coverageRatioBps: cfg.coverageRatioBps,
      caps: sandboxCaps(cfg),
      productMask: PILOT_PRODUCT_MASK,
      riskBandMin: PILOT_RISK_BANDS.min,
      riskBandMax: PILOT_RISK_BANDS.max,
      settleGraceSecs: cfg.settleGraceSecs,
    },
    opts(cfg),
  );
}

/**
 * ADR 0038 d2: `set_reserve_config([MaxNewCoverPerPeriod])` right after
 * `init_reserve`, whose caps input has no budget field. From the 0 that
 * `init_reserve` writes it is a tightening (d7), so it applies at once; a later
 * raise goes through `composeConfigLoosenings`. Empty when the file sets 0 (off).
 */
export async function composeSetNewCoverBudget(cfg: DeployConfig, admin: TransactionSigner): Promise<Instruction[]> {
  if (cfg.caps.maxNewCoverPerPeriod === 0n) return [];
  const a = await reserveOf(cfg);
  return [
    getSetReserveConfigInstruction(
      {
        admin,
        protocol: a.protocol,
        reserveConfig: a.config,
        state: a.state,
        treasuryAccount: cfg.treasuryAccount,
        paymentsAccount: cfg.paymentsAccount,
        eventAuthority: a.eventAuthority,
        program: cfg.programId,
        params: [{ __kind: 'MaxNewCoverPerPeriod', fields: [cfg.caps.maxNewCoverPerPeriod] }],
      },
      opts(cfg),
    ),
  ];
}

/** `promote_reserve`: clears the sandbox (ADR 0033 §7). Admin. */
export async function composePromoteReserve(cfg: DeployConfig, admin: TransactionSigner): Promise<Instruction> {
  const a = await reserveOf(cfg);
  return getPromoteReserveInstruction(
    { admin, protocol: a.protocol, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: cfg.programId },
    opts(cfg),
  );
}

// ---------------------------------------------------------------- roles (ADR 0020, ADR 0033)

/**
 * The role proposal that brings the chain to the file, as one proposal:
 *
 * - the operator (one per reserve): `propose_operator` when the reserve's
 *   key differs from the file; another unexpired pending key gets
 *   `cancel_pending_operator` first. The pauser (protocol-wide): the same
 *   with `propose_role(ROLE_PAUSER)` / `cancel_pending(ROLE_PAUSER)`; a set
 *   pauser is first revoked by `propose_config_change([RevokePauser])`,
 *   after the config delay (audit #5 NEW-P2-1): run it again once that
 *   activates to propose the new key. A
 *   handover already pending for the requested key is refused ("awaiting
 *   accept"). When the key already matches, any pending handover of that
 *   role is one the file does not ask for: cancelled.
 * - A pending admin handover the file does not name as `nextAdmin` is never
 *   cancelled silently: it is refused unless `cancelAdmin` (roles.ts
 *   `--cancel-admin`) is set, then `cancel_pending(ROLE_ADMIN)`. A chain
 *   admin other than the file's is refused: the admin moves only by
 *   `propose_admin` / `accept_admin` (24 h delay, ADR 0034 §7).
 *
 * `cancelled` names every role a cancellation is emitted for.
 */
export type RoleCancel = 'operator' | 'pauser' | 'admin';

export async function composeRoleChanges(
  cfg: DeployConfig,
  chain: Chain,
  admin: TransactionSigner,
  nowSecs: bigint = BigInt(Math.floor(Date.now() / 1000)),
  o: { cancelAdmin?: boolean } = {},
): Promise<{ instructions: Instruction[]; cancelled: RoleCancel[] }> {
  const { protocol: p, reserve: r } = chain;
  if (p.admin !== cfg.admin) {
    throw new Error(`the chain admin is ${p.admin}, the config says ${cfg.admin}; the admin moves only through propose_admin / accept_admin`);
  }
  const a = await reserveOf(cfg);
  const base = { protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId };
  const onReserve = { ...base, reserveConfig: a.config, state: a.state };
  const out: Instruction[] = [];
  const cancelled: RoleCancel[] = [];
  const roles = [
    {
      name: 'operator' as const,
      key: cfg.operator,
      now: r.operator,
      pending: r.pendingOperator,
      expiresAt: r.pendingOperatorExpiresAt,
      cancel: () => getCancelPendingOperatorInstruction({ ...onReserve, admin }, opts(cfg)),
      // The admin vault pays the operator key's marker (audit #5 AV-P2-2).
      propose: async () =>
        getProposeOperatorInstruction({ ...onReserve, admin, payer: admin, operatorKey: await operatorKeyPda(cfg.operator, opts(cfg)), key: cfg.operator }, opts(cfg)),
    },
    {
      name: 'pauser' as const,
      key: cfg.pauser,
      now: p.pauser,
      pending: p.pendingPauser,
      expiresAt: p.pendingPauserExpiresAt,
      cancel: () => getCancelPendingInstruction({ ...base, authority: admin, role: ROLE_PAUSER }, opts(cfg)),
      // The key's operator marker rides along: the program refuses a key that was ever an operator (audit #5 AV-P2-2).
      // A set pauser is first revoked after the config delay (audit #5 NEW-P2-1); the new key is proposed once that activates.
      propose: async () =>
        p.pauser !== DEFAULT_ADDRESS
          ? getProposeConfigChangeInstruction(
              { admin, payer: admin, ...onReserve, pendingConfig: await pendingConfigPda(a.protocol, opts(cfg)), target: a.protocol, params: [{ __kind: 'RevokePauser', old: p.pauser }] },
              opts(cfg),
            )
          : withOperatorKeyMarkers(getProposeRoleInstruction({ ...base, admin, role: ROLE_PAUSER, key: cfg.pauser }, opts(cfg)), [cfg.pauser], opts(cfg)),
    },
  ];
  for (const x of roles) {
    if (x.key === x.now) {
      if (x.pending !== DEFAULT_ADDRESS) {
        cancelled.push(x.name);
        out.push(x.cancel());
      }
      continue;
    }
    const live = x.pending !== DEFAULT_ADDRESS && nowSecs <= x.expiresAt;
    if (live && x.pending === x.key) {
      throw new Error(`${x.name} ${x.key} is already proposed, awaiting its accept (expires at ${x.expiresAt})`);
    }
    if (live) {
      cancelled.push(x.name);
      out.push(x.cancel());
    }
    out.push(await x.propose());
  }
  if (p.pendingAdmin !== DEFAULT_ADDRESS && p.pendingAdmin !== cfg.nextAdmin) {
    if (!o.cancelAdmin) {
      const state = nowSecs <= p.pendingAdminExpiresAt ? `in flight until ${p.pendingAdminExpiresAt}` : 'expired';
      throw new Error(
        `an admin handover to ${p.pendingAdmin} is pending (${state}) and the config names no nextAdmin: ` +
          'set nextAdmin to keep it, or pass --cancel-admin to cancel it in this proposal',
      );
    }
    cancelled.push('admin');
    out.push(getCancelPendingInstruction({ ...base, authority: admin, role: ROLE_ADMIN }, opts(cfg)));
  }
  return { instructions: out, cancelled };
}

/** The instructions of `composeRoleChanges`. */
export async function composeProposeRoles(
  cfg: DeployConfig,
  chain: Chain,
  admin: TransactionSigner,
  nowSecs?: bigint,
  o: { cancelAdmin?: boolean } = {},
): Promise<Instruction[]> {
  return (await composeRoleChanges(cfg, chain, admin, nowSecs, o)).instructions;
}

/** The three guardian slots the config asks for, padded with the default key. */
export function guardianSlots(cfg: Pick<DeployConfig, 'guardians'>): Address[] {
  const g = cfg.guardians ?? [];
  return [0, 1, 2].map((i) => g[i] ?? DEFAULT_ADDRESS);
}

/** Guardian sets as sorted lists without default slots, for comparison. */
export const guardianSet = (xs: readonly Address[]) => xs.filter((x) => x !== DEFAULT_ADDRESS).sort();

/**
 * The config's guardians, or nothing when the chain already holds the same
 * set. Admin. Filling an empty slot is `set_guardians`, at once; removing or
 * replacing a set guardian (or moving one to another slot) is a
 * `propose_config_change` of `Guardian` params on the protocol, active after
 * `config_delay_secs` unless vetoed (audit #5 NEW-P2-1), activated by
 * `composeActivateConfigChange`. One slot per proposal (a vetoer change
 * stands alone, R5P-1): a removal or replacement first; run it again once
 * that activates for the next.
 */
export async function composeSetGuardians(cfg: DeployConfig, protocol: ProtocolConfig, admin: TransactionSigner): Promise<Instruction[]> {
  const want = guardianSlots(cfg);
  const have = protocol.guardians;
  if (JSON.stringify(guardianSet(want)) === JSON.stringify(guardianSet(have))) return [];
  const a = await reserveOf(cfg);
  const changed = [0, 1, 2].filter((i) => have[i] !== want[i] && (have[i] !== DEFAULT_ADDRESS || have.includes(want[i]!)));
  // A set slot first: filling an empty one with a key still held elsewhere would duplicate it.
  const delayed = [...changed.filter((i) => have[i] !== DEFAULT_ADDRESS), ...changed.filter((i) => have[i] === DEFAULT_ADDRESS)].slice(0, 1);
  const now = [0, 1, 2].map((i) => (changed.includes(i) ? have[i]! : want[i]!));
  const out: Instruction[] = [];
  if (now.some((k, i) => k !== have[i])) {
    const ix = getSetGuardiansInstruction({ admin, protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId, guardians: now }, opts(cfg));
    out.push(await withOperatorKeyMarkers(ix, now, opts(cfg)));
  }
  if (delayed.length) {
    out.push(
      getProposeConfigChangeInstruction(
        {
          admin,
          payer: admin,
          protocol: a.protocol,
          reserveConfig: a.config,
          state: a.state,
          eventAuthority: a.eventAuthority,
          program: cfg.programId,
          pendingConfig: await pendingConfigPda(a.protocol, opts(cfg)),
          target: a.protocol,
          // `old` binds each slot's current key: stale at activation once it changes, and that key may not veto (audit #5 NEW-P2-1).
          params: delayed.map((i) => ({ __kind: 'Guardian', slot: i, key: want[i]!, old: have[i]! }) as PendingParam),
        },
        opts(cfg),
      ),
    );
  }
  return out;
}

/**
 * The accept of a proposed role, signed by the proposed key: `accept_operator` or `accept_role(ROLE_PAUSER)`
 * (with the key's operator marker, audit #5 AV-P2-2).
 */
export async function composeAcceptRole(
  cfg: DeployConfig,
  reserve: ReserveConfig,
  role: number,
  newKey: TransactionSigner,
): Promise<Instruction> {
  const a = await reserveOf(cfg);
  if (role === ROLE_OPERATOR) {
    return getAcceptOperatorInstruction(
      {
        newOperator: newKey,
        protocol: a.protocol,
        reserveConfig: a.config,
        state: a.state,
        // The money accounts are checked against the new operator (ADR 0020).
        treasuryAccount: reserve.treasuryAccount,
        paymentsAccount: reserve.paymentsAccount,
        eventAuthority: a.eventAuthority,
        program: cfg.programId,
      },
      opts(cfg),
    );
  }
  if (role !== ROLE_PAUSER) throw new Error(`accept_role takes ROLE_PAUSER only; the admin accepts with accept_admin`);
  const ix = getAcceptRoleInstruction({ newKey, protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId, role }, opts(cfg));
  return withOperatorKeyMarkers(ix, [newKey.address], opts(cfg));
}

/** `propose_admin(key)`: `key` may accept 24 h later, within 72 h after that. Signed by the current admin. Carries `key`'s operator marker (audit #5 AV-P2-2). */
export async function composeProposeAdmin(cfg: DeployConfig, key: Address, admin: TransactionSigner): Promise<Instruction> {
  const a = await reserveOf(cfg);
  const ix = getProposeAdminInstruction({ admin, protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId, key }, opts(cfg));
  return withOperatorKeyMarkers(ix, [key], opts(cfg));
}

/** Why `accept_admin` by `key` cannot go through now, or `null` when it can. */
export function acceptAdminRefusal(p: ProtocolConfig, key: Address, nowSecs: bigint): string | null {
  if (p.pendingAdmin !== key) return `the pending admin is ${p.pendingAdmin}, not ${key}`;
  if (nowSecs < p.pendingAdminReadyAt) return `accept_admin opens at ${p.pendingAdminReadyAt} (the admin handover delay after propose_admin); now ${nowSecs}`;
  if (nowSecs > p.pendingAdminExpiresAt) return `the admin handover expired at ${p.pendingAdminExpiresAt}`;
  return null;
}

/** `accept_admin`, signed by the proposed admin. Carries its operator marker (audit #5 AV-P2-2). */
export async function composeAcceptAdmin(cfg: DeployConfig, newAdmin: TransactionSigner): Promise<Instruction> {
  const a = await reserveOf(cfg);
  const ix = getAcceptAdminInstruction({ newAdmin, protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId }, opts(cfg));
  return withOperatorKeyMarkers(ix, [newAdmin.address], opts(cfg));
}

// ---------------------------------------------------------------- destinations (ADR 0034 §7)

export type DestinationState = {
  kind: number;
  name: 'payments' | 'treasury' | 'rent collector' | 'compliance account' | 'custody account';
  current: Address;
  want: Address;
  pending: Address;
  /** `0` = nothing pending. */
  readyAt: bigint;
  expiresAt: bigint;
  /** The other money account `propose_destination` reads (payments ↔ treasury); unused for the rent collector; for the compliance account the composers pass the new key's `OperatorKey` marker instead (`destinationOther`). */
  other: Address;
};

/** The destinations, chain against file (the compliance and custody accounts only when the file names them). */
export function destinations(cfg: DeployConfig, chain: Chain): DestinationState[] {
  const { protocol: p, reserve: r } = chain;
  const compliance: DestinationState[] = cfg.complianceAccount
    ? [{ kind: DEST_COMPLIANCE, name: 'compliance account', current: p.complianceAccount, want: cfg.complianceAccount, pending: p.pendingComplianceAccount, readyAt: p.pendingComplianceAt, expiresAt: p.pendingComplianceExpiresAt, other: cfg.programId }]
    : [];
  const x = chain.external;
  if (cfg.custodyAccount && !x) throw new Error('the config names a custody account, but the reserve has no external slot (add_external_slot)');
  const custody: DestinationState[] =
    cfg.custodyAccount && x
      ? [{ kind: DEST_CUSTODY, name: 'custody account', current: x.custodyAccount, want: cfg.custodyAccount, pending: x.pendingCustodyAccount, readyAt: x.pendingCustodyAt, expiresAt: x.pendingCustodyExpiresAt, other: cfg.programId }]
      : [];
  return [
    { kind: DEST_PAYMENTS, name: 'payments', current: r.paymentsAccount, want: cfg.paymentsAccount, pending: r.pendingPaymentsAccount, readyAt: r.pendingPaymentsAt, expiresAt: r.pendingPaymentsExpiresAt, other: r.treasuryAccount },
    { kind: DEST_TREASURY, name: 'treasury', current: r.treasuryAccount, want: cfg.treasuryAccount, pending: r.pendingTreasuryAccount, readyAt: r.pendingTreasuryAt, expiresAt: r.pendingTreasuryExpiresAt, other: r.paymentsAccount },
    { kind: DEST_RENT_COLLECTOR, name: 'rent collector', current: p.rentCollector, want: cfg.rentCollector, pending: p.pendingRentCollector, readyAt: p.pendingRentCollectorAt, expiresAt: p.pendingRentCollectorExpiresAt, other: cfg.programId },
    ...compliance,
    ...custody,
  ];
}

/** Appends the external slot, writable, to a destination instruction of kind 5: its remaining account (ADR 0043). */
export async function withCustodySlot<T extends Instruction>(cfg: Target, kind: number, ix: T): Promise<T> {
  if (kind !== DEST_CUSTODY) return ix;
  const a = await reserveOf(cfg);
  return { ...ix, accounts: [...(ix.accounts ?? []), { address: await externalSlotPda(a.config, opts(cfg)), role: AccountRole.WRITABLE }] };
}

/**
 * The admin proposal that starts every destination change the file asks for
 * (48 h delay, then anyone activates within 72 h; the pauser or a guardian
 * may veto). A destination already pending for the wanted account is left
 * to wait (`waiting`); a live pending one for another account is cancelled
 * first; an expired one is replaced.
 */
export async function composeDestinationChanges(
  cfg: DeployConfig,
  chain: Chain,
  admin: TransactionSigner,
  nowSecs: bigint = BigInt(Math.floor(Date.now() / 1000)),
): Promise<{ instructions: Instruction[]; waiting: DestinationState[] }> {
  const a = await reserveOf(cfg);
  const base = { protocol: a.protocol, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: cfg.programId };
  const out: Instruction[] = [];
  const waiting: DestinationState[] = [];
  const cancel = (kind: number) => withCustodySlot(cfg, kind, getCancelPendingDestinationInstruction({ ...base, authority: admin, kind }, opts(cfg)));
  for (const d of destinations(cfg, chain)) {
    const live = d.readyAt !== 0n && nowSecs <= d.expiresAt;
    if (d.current === d.want) {
      if (live) out.push(await cancel(d.kind));
      continue;
    }
    if (live && d.pending === d.want) {
      waiting.push(d);
      continue;
    }
    if (live) out.push(await cancel(d.kind));
    const propose = getProposeDestinationInstruction({ ...base, admin, newAccount: d.want, otherAccount: await destinationOther(cfg, d, d.want), kind: d.kind }, opts(cfg));
    out.push(await withCustodySlot(cfg, d.kind, propose));
  }
  return { instructions: out, waiting };
}

/** `activate_pending_destination` for every destination pending for the file's account and ready now. Permissionless. */
export async function composeActivateDestinations(cfg: DeployConfig, chain: Chain, nowSecs: bigint): Promise<Instruction[]> {
  const a = await reserveOf(cfg);
  const base = { protocol: a.protocol, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: cfg.programId };
  const ready = destinations(cfg, chain).filter((d) => d.readyAt !== 0n && d.pending === d.want && nowSecs >= d.readyAt && nowSecs <= d.expiresAt);
  return Promise.all(
    ready.map(async (d) =>
      withCustodySlot(cfg, d.kind, getActivatePendingDestinationInstruction({ ...base, newAccount: d.pending, otherAccount: await destinationOther(cfg, d, d.pending), kind: d.kind }, opts(cfg))),
    ),
  );
}

/** `other_account` for `key`: `d.other`, or for the compliance account the key's `OperatorKey` marker (the program refuses a key whose marker exists). */
async function destinationOther(cfg: DeployConfig, d: DestinationState, key: Address): Promise<Address> {
  return d.kind === DEST_COMPLIANCE ? operatorKeyPda(key, opts(cfg)) : d.other;
}

// ---------------------------------------------------------------- parameters

/** The protocol params that bring `p` to the file (fee take, floor, ceiling). */
export function protocolParamsDiff(cfg: DeployConfig, p: ProtocolConfig): ProtocolParam[] {
  const out: ProtocolParam[] = [];
  if (p.feeTakeBps !== cfg.feeTakeBps) out.push({ __kind: 'FeeTakeBps', fields: [cfg.feeTakeBps] });
  if (p.minCoverageRatioBps !== cfg.minCoverageRatioBps) out.push({ __kind: 'MinCoverageRatioBps', fields: [cfg.minCoverageRatioBps] });
  if (p.maxCoverAdjustBpsCeiling !== cfg.maxCoverAdjustBpsCeiling) {
    out.push({ __kind: 'MaxCoverAdjustBpsCeiling', fields: [cfg.maxCoverAdjustBpsCeiling] });
  }
  return out;
}

/**
 * `set_protocol_config` for the fee take, floor and ceiling, then
 * `set_reserve_config` with only the reserve fields where the file's caps,
 * coverage ratio and settle grace differ from the chain, sparse (ADR 0026).
 * When a change needs it (`configParamsNeedRefresh`) the reserve part is
 * `refresh, set_reserve_config, refresh`, as the app composes it: the first
 * makes the same-slot check pass, the trailing one applies the new values
 * to the reserve mode at once. Feature flags, the capital wallet, the
 * product mask, risk bands, reclaim delay and disabled ops are never set
 * here; a stress buffer, queue wait or reinstate age missing from the file
 * keeps the chain's value. Empty when nothing differs.
 */
export async function composeSetCaps(cfg: DeployConfig, chain: Chain, admin: TransactionSigner): Promise<Instruction[]> {
  const { protocol: p, reserve: current } = chain;
  const a = await reserveOf(cfg);
  const out: Instruction[] = [];
  // ADR 0038 d7: only the tightening params go here; `composeConfigLoosenings` proposes the rest.
  const pparams = protocolParamsDiff(cfg, p).filter((x) => !protocolParamLoosens(x, p));
  if (pparams.length) {
    out.push(getSetProtocolConfigInstruction({ admin, protocol: a.protocol, eventAuthority: a.eventAuthority, program: cfg.programId, params: pparams }, opts(cfg)));
  }
  const params = configParamsDiff(current, {
    ...current,
    coverageRatioBps: cfg.coverageRatioBps,
    settleGraceSecs: cfg.settleGraceSecs,
    caps: {
      ...current.caps,
      ...cfg.caps,
      // A carve left out of the file keeps the chain's value (no reset).
      stressBuffer: cfg.caps.stressBuffer ?? current.caps.stressBuffer,
      maxQueueWaitSecs: cfg.caps.maxQueueWaitSecs ?? current.caps.maxQueueWaitSecs,
      maxReinstateAge: cfg.caps.maxReinstateAge ?? current.caps.maxReinstateAge,
      // Not in the deploy file: the posted index is its own proposal (ADR 0032).
      maxCoverAdjustBps: current.caps.maxCoverAdjustBps,
    },
  }).filter((x) => !reserveParamLoosens(x, current));
  if (params.length === 0) return out;
  const setConfig = getSetReserveConfigInstruction(
    {
      admin,
      protocol: a.protocol,
      reserveConfig: a.config,
      state: a.state,
      treasuryAccount: current.treasuryAccount,
      paymentsAccount: current.paymentsAccount,
      eventAuthority: a.eventAuthority,
      program: cfg.programId,
      params,
    },
    opts(cfg),
  );
  if (!configParamsNeedRefresh(params)) return [...out, setConfig];
  const refresh = await composeRefresh(cfg, current);
  return [...out, refresh, setConfig, refresh];
}

/** `refresh`, with the reserve's external slot as its remaining account when it has one (ADR 0043). */
async function composeRefresh(cfg: Target, reserve: Pick<ReserveConfig, 'adapterCount'>): Promise<Instruction> {
  const a = await reserveOf(cfg);
  const ix = getRefreshInstruction(
    { protocol: a.protocol, reserveConfig: a.config, state: a.state, reserve: a.reserve, pendingDeposits: a.pendingDeposits, pendingRedemptions: a.pendingRedemptions, claims: a.claims, eventAuthority: a.eventAuthority, program: cfg.programId },
    opts(cfg),
  );
  return withExternalSlot(ix, { address: a.config, adapterCount: reserve.adapterCount }, opts(cfg));
}

/** The file's reserve params that `composeSetCaps` would write, all of them (tightening and loosening). */
function fileReserveParams(cfg: DeployConfig, current: ReserveConfig): ReserveParam[] {
  return configParamsDiff(current, {
    ...current,
    coverageRatioBps: cfg.coverageRatioBps,
    settleGraceSecs: cfg.settleGraceSecs,
    caps: {
      ...current.caps,
      ...cfg.caps,
      stressBuffer: cfg.caps.stressBuffer ?? current.caps.stressBuffer,
      maxQueueWaitSecs: cfg.caps.maxQueueWaitSecs ?? current.caps.maxQueueWaitSecs,
      maxReinstateAge: cfg.caps.maxReinstateAge ?? current.caps.maxReinstateAge,
      maxCoverAdjustBps: current.caps.maxCoverAdjustBps,
    },
  });
}

/**
 * The loosening half of the file's config (ADR 0038 d7): one
 * `propose_config_change` for the protocol and one for the reserve, each
 * activated by `composeActivateConfigChange` after `config_delay_secs`
 * (vetoable by the pauser, a guardian or the admin). Empty when nothing
 * loosens. At most `MAX_PENDING_PARAMS` per target.
 */
export async function composeConfigLoosenings(cfg: DeployConfig, chain: Chain, admin: TransactionSigner): Promise<Instruction[]> {
  const { protocol: p, reserve: current } = chain;
  const a = await reserveOf(cfg);
  const out: Instruction[] = [];
  const base = { admin, payer: admin, protocol: a.protocol, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: cfg.programId };
  const pp = protocolParamsDiff(cfg, p).filter((x) => protocolParamLoosens(x, p));
  if (pp.length) {
    out.push(
      getProposeConfigChangeInstruction(
        { ...base, pendingConfig: await pendingConfigPda(a.protocol, opts(cfg)), target: a.protocol, params: pp.map((x) => ({ __kind: 'Protocol', fields: [x] }) as PendingParam) },
        opts(cfg),
      ),
    );
  }
  const rp = fileReserveParams(cfg, current).filter((x) => reserveParamLoosens(x, current));
  if (rp.length > MAX_PENDING_PARAMS) throw new Error(`${rp.length} loosening reserve params; at most ${MAX_PENDING_PARAMS} per proposal`);
  if (rp.length) {
    out.push(
      getProposeConfigChangeInstruction(
        { ...base, pendingConfig: await pendingConfigPda(a.config, opts(cfg)), target: a.config, params: rp.map((x) => ({ __kind: 'Reserve', fields: [x] }) as PendingParam) },
        opts(cfg),
      ),
    );
  }
  return out;
}

/**
 * `refresh` + `activate_config_change` of `target`'s pending change. Permissionless; the rent goes back to `payer`.
 * `params` are the pending change's: a `Guardian` one adds the new key's operator marker (audit #5 AV-P2-2), an
 * external-slot one the slot (ADR 0043). `book` goes with an `AgencyExposureLimit`.
 */
export async function composeActivateConfigChange(
  cfg: Target,
  chain: Pick<Chain, 'reserve'>,
  target: Address,
  payer: Address,
  params: readonly PendingParam[],
  book?: Address,
): Promise<Instruction[]> {
  const a = await reserveOf(cfg);
  const refresh = await composeRefresh(cfg, chain.reserve);
  const activate = getActivateConfigChangeInstruction(
    {
      protocol: a.protocol,
      reserveConfig: a.config,
      state: a.state,
      treasuryAccount: chain.reserve.treasuryAccount,
      paymentsAccount: chain.reserve.paymentsAccount,
      book,
      pendingConfig: await pendingConfigPda(target, opts(cfg)),
      payer,
      eventAuthority: a.eventAuthority,
      program: cfg.programId,
    },
    opts(cfg),
  );
  const guardians = params.flatMap((p) => (p.__kind === 'Guardian' ? [p.key] : []));
  return [refresh, await withPendingExternalSlot(await withOperatorKeyMarkers(activate, guardians, opts(cfg)), a.config, params, opts(cfg))];
}

/**
 * `cancel_config_change` of `target`: the veto (admin, pauser or a guardian). `params` are the pending change's: an
 * external-slot one adds the slot (ADR 0043).
 */
export async function composeCancelConfigChange(
  cfg: Target,
  target: Address,
  authority: TransactionSigner,
  payer: Address,
  params: readonly PendingParam[],
): Promise<Instruction> {
  const a = await reserveOf(cfg);
  const ix = getCancelConfigChangeInstruction(
    { authority, protocol: a.protocol, reserveConfig: a.config, state: a.state, pendingConfig: await pendingConfigPda(target, opts(cfg)), payer, eventAuthority: a.eventAuthority, program: cfg.programId },
    opts(cfg),
  );
  return withPendingExternalSlot(ix, a.config, params, opts(cfg));
}

/** `withdraw_filing` (ADR 0038 d5): the protocol admin releases a filed claim's provision exactly. */
export async function composeWithdrawFiling(
  cfg: DeployConfig,
  admin: TransactionSigner,
  f: { agencyKey: Uint8Array; agencySeq: number; noticeRefHash: Uint8Array; amount: bigint; expectedRevision: number },
): Promise<Instruction> {
  const a = await reserveOf(cfg);
  const book = await bookPda(a.config, f.agencyKey, opts(cfg));
  const guarantee = await guaranteePda(a.config, f.agencyKey, f.agencySeq, opts(cfg));
  const claimFiling = await filingPda({ reserveConfig: a.config, agencyKey: f.agencyKey, agencySeq: f.agencySeq, noticeRefHash: f.noticeRefHash }, opts(cfg));
  return getWithdrawFilingInstruction(
    { admin, protocol: a.protocol, reserveConfig: a.config, state: a.state, book, guarantee, claimFiling, eventAuthority: a.eventAuthority, program: cfg.programId, ...f },
    opts(cfg),
  );
}

/** `set_agency_exposure_limit` (ADR 0038 d3): a first limit or a lower one. Protocol admin. */
export async function composeSetAgencyExposureLimit(cfg: DeployConfig, admin: TransactionSigner, agencyKey: Uint8Array, limit: bigint): Promise<Instruction> {
  const a = await reserveOf(cfg);
  return getSetAgencyExposureLimitInstruction(
    { admin, protocol: a.protocol, reserveConfig: a.config, state: a.state, book: await bookPda(a.config, agencyKey, opts(cfg)), eventAuthority: a.eventAuthority, program: cfg.programId, agencyKey, limit },
    opts(cfg),
  );
}

/** `set_allowlist_root(root)`. Admin. */
export async function composeSetAllowlistRoot(cfg: DeployConfig, root: Uint8Array, admin: TransactionSigner): Promise<Instruction> {
  const a = await reserveOf(cfg);
  return getSetAllowlistRootInstruction(
    { admin, protocol: a.protocol, reserveConfig: a.config, state: a.state, eventAuthority: a.eventAuthority, program: cfg.programId, root: expectBytes32(root, 'root') },
    opts(cfg),
  );
}

// ---------------------------------------------------------------- composed only by the simulation so far (app/scripts/simulate.ts)

/** The accounts every reserve instruction shares, under the generated builders' names. */
async function baseAccounts(cfg: Target) {
  const { config, ...a } = await reserveOf(cfg);
  return { ...a, reserveConfig: config, program: cfg.programId };
}

/** A guarantee of an agency's book, by its seeds. */
export type GuaranteeRef = { agencyKey: Uint8Array; agencySeq: number };
/** A guarantee with the product it was registered on. */
export type ProductGuaranteeRef = GuaranteeRef & { productId: number; productVersion: number };
/** A claim filing, by its seeds. */
export type FilingRef = GuaranteeRef & { noticeRefHash: Uint8Array };

async function guaranteeAccounts(cfg: Target, { agencyKey, agencySeq }: GuaranteeRef) {
  const b = await baseAccounts(cfg);
  return {
    ...b,
    agencyKey,
    agencySeq,
    book: await bookPda(b.reserveConfig, agencyKey, opts(cfg)),
    guarantee: await guaranteePda(b.reserveConfig, agencyKey, agencySeq, opts(cfg)),
  };
}
async function adjustmentAccounts(cfg: Target, g: ProductGuaranteeRef) {
  const a = await guaranteeAccounts(cfg, g);
  return { ...a, product: await productPda(g.productId, g.productVersion, opts(cfg)), pending: await adjustmentPda(a.guarantee, opts(cfg)) };
}
async function filingAccounts(cfg: Target, f: FilingRef) {
  const g = await guaranteeAccounts(cfg, f);
  return { ...g, noticeRefHash: f.noticeRefHash, claimFiling: await filingPda({ ...g, noticeRefHash: f.noticeRefHash }, opts(cfg)) };
}
async function slotAccounts(cfg: Target) {
  const b = await baseAccounts(cfg);
  return { ...b, external: await externalSlotPda(b.reserveConfig, opts(cfg)) };
}

/** `revoke_pauser`: clears a pending pauser; refused while a pauser is set. Admin. */
export async function composeRevokePauser(cfg: Target, admin: TransactionSigner): Promise<Instruction> {
  return getRevokePauserInstruction({ ...(await baseAccounts(cfg)), admin }, opts(cfg));
}

/** `adjust_cover`: proposes new covers per leg. Operator, with a separate rent payer. */
export async function composeAdjustCover(
  cfg: Target,
  s: { operator: TransactionSigner; payer: TransactionSigner },
  g: ProductGuaranteeRef,
  covers: bigint[],
  refsRoot: Uint8Array,
): Promise<Instruction> {
  return getAdjustCoverInstruction({ ...(await adjustmentAccounts(cfg, g)), ...s, covers, refsRoot: expectBytes32(refsRoot, 'refsRoot') }, opts(cfg));
}

/** `finalize_cover_adjustment`, after the product's delay. Permissionless; the rent goes back to `payer`. */
export async function composeFinalizeCoverAdjustment(cfg: Target, g: ProductGuaranteeRef, payer: Address): Promise<Instruction> {
  return getFinalizeCoverAdjustmentInstruction({ ...(await adjustmentAccounts(cfg, g)), payer }, opts(cfg));
}

/** `record_late_settlement`, for a notice with no filing account. Operator. */
export async function composeRecordLateSettlement(cfg: Target, operator: TransactionSigner, f: FilingRef, settlementHash: Uint8Array): Promise<Instruction> {
  return getRecordLateSettlementInstruction({ ...(await filingAccounts(cfg, f)), operator, settlementHash: expectBytes32(settlementHash, 'settlementHash') }, opts(cfg));
}

/** `veto_approval`: the pauser or a guardian clears a claim's approval. */
export async function composeVetoApproval(cfg: Target, vetoer: TransactionSigner, f: FilingRef): Promise<Instruction> {
  return getVetoApprovalInstruction({ ...(await filingAccounts(cfg, f)), vetoer }, opts(cfg));
}

/** `close_claim_filing`: reclaims a closed guarantee's filing. Permissionless; the rent goes to the collector. */
export async function composeCloseClaimFiling(cfg: Target, rentCollector: Address, f: FilingRef): Promise<Instruction> {
  return getCloseClaimFilingInstruction({ ...(await filingAccounts(cfg, f)), rentCollector }, opts(cfg));
}

/** `close_guarantee_account`: reclaims a closed guarantee's record. Permissionless; the rent goes to the collector. */
export async function composeCloseGuaranteeAccount(cfg: Target, rentCollector: Address, g: GuaranteeRef): Promise<Instruction> {
  return getCloseGuaranteeAccountInstruction({ ...(await guaranteeAccounts(cfg, g)), rentCollector }, opts(cfg));
}

/** `withdraw_excess_rent`: the lamports above rent of a program account, to the collector. Permissionless. */
export async function composeWithdrawExcessRent(cfg: Target, rentCollector: Address, target: Address): Promise<Instruction> {
  return getWithdrawExcessRentInstruction({ ...(await baseAccounts(cfg)), rentCollector, target }, opts(cfg));
}

/** `add_external_slot` (ADR 0043): inert until its bounds and custody account are set; never removed. Admin, who pays the rent. */
export async function composeAddExternalSlot(cfg: Target, admin: TransactionSigner): Promise<Instruction> {
  return getAddExternalSlotInstruction({ ...(await slotAccounts(cfg)), admin, payer: admin }, opts(cfg));
}

/** `set_external_bounds`: tightenings only; a loosening is an `ExternalBounds` param of `propose_config_change`. Admin. */
export async function composeSetExternalBounds(cfg: Target, admin: TransactionSigner, bounds: ExternalBounds): Promise<Instruction> {
  return getSetExternalBoundsInstruction({ ...(await slotAccounts(cfg)), admin, bounds }, opts(cfg));
}

/** `post_external_value`: a loss, or `0n` to confirm the value, on a new attestation. Admin. */
export async function composePostExternalValue(cfg: Target, admin: TransactionSigner, loss: bigint, attestationHash: Uint8Array): Promise<Instruction> {
  return getPostExternalValueInstruction({ ...(await slotAccounts(cfg)), admin, loss, attestationHash: expectBytes32(attestationHash, 'attestationHash') }, opts(cfg));
}

/** `mark_down_external`: raises the emergency markdown. Admin, pauser or a guardian. */
export async function composeMarkDownExternal(cfg: Target, signer: TransactionSigner, markdownBps: number): Promise<Instruction> {
  return getMarkDownExternalInstruction({ ...(await slotAccounts(cfg)), signer, markdownBps }, opts(cfg));
}

type CustodyMove = Pick<ReserveConfig, 'reserveMint' | 'reserveTokenProgram'> & { custodyAccount: Address; amount: bigint };
const moveAccounts = async (cfg: Target, m: CustodyMove) => ({ ...(await slotAccounts(cfg)), custodyAccount: m.custodyAccount, reserveMint: m.reserveMint, tokenProgram: m.reserveTokenProgram, amount: m.amount });

/** `move_to_custody`: the settlement asset to the slot's pinned custody account. Admin. */
export async function composeMoveToCustody(cfg: Target, admin: TransactionSigner, m: CustodyMove): Promise<Instruction> {
  return getMoveToCustodyInstruction({ ...(await moveAccounts(cfg, m)), admin }, opts(cfg));
}

/** `return_from_custody`, signed by the custody account's token authority. */
export async function composeReturnFromCustody(cfg: Target, authority: TransactionSigner, m: CustodyMove): Promise<Instruction> {
  return getReturnFromCustodyInstruction({ ...(await moveAccounts(cfg, m)), authority }, opts(cfg));
}
