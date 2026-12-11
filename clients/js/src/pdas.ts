/**
 * PDA helpers (spec §3, layout pass). The generated `find*Pda` functions
 * cover the PDAs whose seeds the IDL describes; this file adds the ones it
 * cannot (the reserve config by index, queue requests by `seq`), short
 * `Address`-returning forms for the layout records, the income inbox (an
 * associated token account, ADR 0017) and one call for every reserve-level
 * address.
 */
import {
  AccountRole,
  getAddressEncoder,
  getProgramDerivedAddress,
  getU32Encoder,
  getU64Encoder,
  getUtf8Encoder,
  type Address,
  type Instruction,
  type ProgramDerivedAddress,
  type ReadonlyUint8Array,
} from '@solana/kit';
import { findBookPda } from './generated/pdas/book';
import { findClaimFilingPda } from './generated/pdas/claimFiling';
import { findGuaranteePda } from './generated/pdas/guarantee';
import { findPendingPda } from './generated/pdas/pending';
import { findProductPda } from './generated/pdas/product';
import { findProtocolPda } from './generated/pdas/protocol';
import { findReceiptPda } from './generated/pdas/receipt';
import { MUTAV_PROGRAM_ADDRESS } from './generated/programs/mutav';
import { U64_MAX } from './math';

type ProgramOpt = { programAddress?: Address };

const utf8 = getUtf8Encoder();
const addr = getAddressEncoder();

function pda(seeds: (string | ReadonlyUint8Array)[], o: ProgramOpt = {}): Promise<ProgramDerivedAddress> {
  return getProgramDerivedAddress({
    programAddress: o.programAddress ?? MUTAV_PROGRAM_ADDRESS,
    seeds: seeds.map((s) => (typeof s === 'string' ? utf8.encode(s) : s)),
  });
}

function seqBytes(seq: bigint): ReadonlyUint8Array {
  if (typeof seq !== 'bigint' || seq < 0n || seq > U64_MAX) throw new RangeError('seq must be a u64 bigint');
  return getU64Encoder().encode(seq);
}

function u32(n: number, what: string): number {
  if (!Number.isInteger(n) || n < 0 || n > 0xffff_ffff) throw new RangeError(`${what} must be a u32`);
  return n;
}

function key16(k: ReadonlyUint8Array): ReadonlyUint8Array {
  if (k.length !== 16) throw new RangeError('agencyKey must be 16 bytes');
  return k;
}

const first = async (p: Promise<ProgramDerivedAddress>) => (await p)[0];

/** `ProtocolConfig`: `["protocol"]`. */
export const protocolPda = (o: ProgramOpt = {}) => first(findProtocolPda(o));

/** `ReserveConfig` of reserve `index`: `["segment", index u32 LE]` (ADR 0033). */
export const reservePda = (index: number, o: ProgramOpt = {}) =>
  Promise.resolve().then(() => first(pda(['segment', getU32Encoder().encode(u32(index, 'reserve index'))], o)));

const DEFAULT_KEY = '11111111111111111111111111111111' as Address;

/** `OperatorKey` marker of `key`: `["operator_key", key]` (audit #5 AV-P2-2). */
export const operatorKeyPda = (key: Address, o: ProgramOpt = {}) => first(pda(['operator_key', addr.encode(key)], o));

/**
 * Appends the `OperatorKey` marker address of each non-default key in
 * `keys` (in order, read-only) to `ix`: the remaining accounts of
 * `propose_role`, `accept_role`, `propose_admin`, `accept_admin`,
 * `set_guardians` (one per set slot) and a guardian `activate_config_change`
 * (one per new guardian key). The program refuses a key whose marker exists:
 * a key that was ever an operator never takes a protocol role (audit #5
 * AV-P2-2). Independent of the number of reserves.
 */
export async function withOperatorKeyMarkers<T extends Instruction>(ix: T, keys: readonly Address[], o: ProgramOpt = {}): Promise<T> {
  const markers = await Promise.all(keys.filter((k) => k !== DEFAULT_KEY).map((k) => operatorKeyPda(k, o)));
  return { ...ix, accounts: [...(ix.accounts ?? []), ...markers.map((address) => ({ address, role: AccountRole.READONLY }))] };
}

/** `Product`: `["product", id u16 LE, version u16 LE]`. */
export const productPda = (productId: number, version: number, o: ProgramOpt = {}) =>
  first(findProductPda({ productId, version }, o));

/** `AgencyBook`: `["book", reserve_config, agency_key]`. */
export const bookPda = (reserveConfig: Address, agencyKey: ReadonlyUint8Array, o: ProgramOpt = {}) =>
  Promise.resolve().then(() => first(findBookPda({ reserveConfig, agencyKey: key16(agencyKey) }, o)));

/** `Guarantee`: `["guarantee", reserve_config, agency_key, agency_seq u32 LE]`. */
export const guaranteePda = (
  reserveConfig: Address,
  agencyKey: ReadonlyUint8Array,
  agencySeq: number,
  o: ProgramOpt = {},
) =>
  Promise.resolve().then(() =>
    first(findGuaranteePda({ reserveConfig, agencyKey: key16(agencyKey), agencySeq: u32(agencySeq, 'agencySeq') }, o)),
  );

/** `ClaimFiling`: `["filing", reserve_config, agency_key, agency_seq u32 LE, notice_ref_hash]`. */
export const filingPda = (
  s: { reserveConfig: Address; agencyKey: ReadonlyUint8Array; agencySeq: number; noticeRefHash: ReadonlyUint8Array },
  o: ProgramOpt = {},
) =>
  Promise.resolve().then(() =>
    first(
      findClaimFilingPda(
        { ...s, agencyKey: key16(s.agencyKey), agencySeq: u32(s.agencySeq, 'agencySeq') },
        o,
      ),
    ),
  );

/** `PendingAdjustment` of a guarantee: `["adjustment", guarantee]`. */
export const adjustmentPda = (guarantee: Address, o: ProgramOpt = {}) => first(findPendingPda({ guarantee }, o));

/**
 * `IncomeReceipt` of a `book_unsolicited` booking: `["unasked", config,
 * ref_hash]` (audit #5 R5P-7), apart from the issuer statements'
 * `["income", ..]` receipts.
 */
export const unsolicitedReceiptPda = (reserveConfig: Address, refHash: ReadonlyUint8Array, o: ProgramOpt = {}) =>
  first(findReceiptPda({ reserveConfig, refHash }, o));

/** A pending config change of `target` (a `ReserveConfig` or the `ProtocolConfig`): `["pending_config", target]` (ADR 0038 d7). */
export const pendingConfigPda = (target: Address, o: ProgramOpt = {}) => first(pda(['pending_config', addr.encode(target)], o));

/** Anchor's `emit_cpi!` authority: `["__event_authority"]`. */
export const eventAuthorityPda = (o: ProgramOpt = {}) => first(pda(['__event_authority'], o));

/** Every address of one reserve, keyed by its `reserve_index`. */
export type ReserveAddresses = {
  /** The `ReserveConfig`. */
  config: Address;
  state: Address;
  vaultAuthority: Address;
  shareMint: Address;
  reserve: Address;
  pendingDeposits: Address;
  pendingRedemptions: Address;
  claims: Address;
  /** Money sent to the reserve unasked (ADR 0024). */
  unsolicited: Address;
  /** The locked minimum shares (ADR 0038 d1): a share token account owned by its own PDA. */
  lockedShares: Address;
  /** Anchor's `emit_cpi!` authority. */
  eventAuthority: Address;
  /** The `ProtocolConfig` every reserve belongs to. */
  protocol: Address;
};

export async function findReserveAddresses(reserveIndex: number, o: ProgramOpt = {}): Promise<ReserveAddresses> {
  const config = await reservePda(reserveIndex, o);
  const c = addr.encode(config);
  const one = async (seed: string) => (await pda([seed, c], o))[0];
  const [state, vaultAuthority, shareMint, reserve, pendingDeposits, pendingRedemptions, claims, unsolicited, lockedShares] =
    await Promise.all(
      ['state', 'authority', 'share_mint', 'reserve', 'pending_deposits', 'pending_redemptions', 'claims', 'unsolicited', 'locked_shares'].map(
        one,
      ),
    );
  return {
    config,
    state: state!,
    vaultAuthority: vaultAuthority!,
    shareMint: shareMint!,
    reserve: reserve!,
    pendingDeposits: pendingDeposits!,
    pendingRedemptions: pendingRedemptions!,
    claims: claims!,
    unsolicited: unsolicited!,
    lockedShares: lockedShares!,
    eventAuthority: await eventAuthorityPda(o),
    protocol: await protocolPda(o),
  };
}

/** `DepositRequest`: `["deposit", config, seq (u64 LE)]`. */
export const findDepositRequestPda = (s: { config: Address; seq: bigint }, o: ProgramOpt = {}) =>
  Promise.resolve().then(() => pda(['deposit', addr.encode(s.config), seqBytes(s.seq)], o));

/** `RedeemRequest`: `["redeem", config, seq (u64 LE)]`. */
export const findRedeemRequestPda = (s: { config: Address; seq: bigint }, o: ProgramOpt = {}) =>
  Promise.resolve().then(() => pda(['redeem', addr.encode(s.config), seqBytes(s.seq)], o));

/** The classic SPL Token program (BRS is a classic SPL mint). */
export const TOKEN_PROGRAM_ADDRESS = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA' as Address;
/** The associated token account program. */
export const ASSOCIATED_TOKEN_PROGRAM_ADDRESS = 'ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL' as Address;
/** The upgradeable BPF loader, which owns every upgradeable program's `ProgramData`. */
export const BPF_LOADER_UPGRADEABLE_ADDRESS = 'BPFLoaderUpgradeab1e11111111111111111111111' as Address;

/**
 * The `ProgramData` account of the MUTAV program at `programAddress` (default:
 * the declared id). `initialize_protocol` checks it against the program's own
 * id; the generated async builder's default bakes in the declared id instead
 * (Codama cannot seed a loader PDA with the instruction's program id), so use
 * this, or `getInitializeProtocolInstructionForProgramAsync`, for any other
 * deployment (#151).
 */
export async function findProgramDataAddress(o: ProgramOpt = {}): Promise<Address> {
  const [pda] = await getProgramDerivedAddress({
    programAddress: BPF_LOADER_UPGRADEABLE_ADDRESS,
    seeds: [addr.encode(o.programAddress ?? MUTAV_PROGRAM_ADDRESS)],
  });
  return pda;
}

/**
 * `owner`'s associated token account for `mint` under `tokenProgram`: the
 * only destination of `cancel_deposit`, `cancel_redeem`, `claim_shares` and
 * `claim_assets` (ADR 0023), which create it if needed.
 */
export async function findOwnerTokenAddress(s: {
  owner: Address;
  mint: Address;
  tokenProgram: Address;
}): Promise<Address> {
  const [ata] = await getProgramDerivedAddress({
    programAddress: ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
    seeds: [addr.encode(s.owner), addr.encode(s.tokenProgram), addr.encode(s.mint)],
  });
  return ata;
}

/**
 * The income inbox (spec §3.3, ADR 0017): the vault authority's associated
 * token account for the reserve mint, under the reserve's token program.
 * `tokenProgram` is required (pass `config.reserveTokenProgram`): a
 * Token-2022 reserve's inbox is a different address, and a default would
 * silently derive the wrong one (#29). Nora pays
 * the monthly revenue share here; `sweep_income` moves a statement's amount
 * into the reserve. Its balance never counts toward NAV.
 */
export async function findIncomeInboxAddress(s: {
  vaultAuthority: Address;
  reserveMint: Address;
  tokenProgram: Address;
}): Promise<Address> {
  const [inbox] = await getProgramDerivedAddress({
    programAddress: ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
    seeds: [
      addr.encode(s.vaultAuthority),
      addr.encode(s.tokenProgram),
      addr.encode(s.reserveMint),
    ],
  });
  return inbox;
}
