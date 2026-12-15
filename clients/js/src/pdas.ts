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
  getAddressDecoder,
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
import { findExternalPda } from './generated/pdas/external';
import { findGuaranteePda } from './generated/pdas/guarantee';
import { findPendingPda } from './generated/pdas/pending';
import { findProductPda } from './generated/pdas/product';
import { findProtocolPda } from './generated/pdas/protocol';
import { findReceiptPda } from './generated/pdas/receipt';
import type { PendingParam } from './generated/types/pendingParam';
import { U64_MAX } from './math';

/** The MUTAV program to derive under. Required (#151): there is no default deployment. */
export type ProgramOpt = { programAddress: Address };

/**
 * `o.programAddress`, or a clear error when it is missing (#151). Every
 * hand-written helper goes through this, so a call without it never falls
 * back to the generated `MUTAV_PROGRAM_ADDRESS` (the declared id, which no
 * cluster has to run).
 */
export function programOf(o: Partial<ProgramOpt> | undefined): Address {
  if (!o?.programAddress) throw new TypeError('programAddress is required: pass the program id of the deployment you target (#151)');
  return o.programAddress;
}

/**
 * `b` when it is exactly 32 bytes, else a `RangeError` naming `what`. The
 * generated encoders zero-pad or truncate a 32-byte argument silently (#151),
 * so a 31-byte hash would derive the same PDA as `hash ‖ 00`.
 */
export function expectBytes32<T extends ReadonlyUint8Array>(b: T, what: string): T {
  if (b?.length !== 32) throw new RangeError(`${what} must be 32 bytes`);
  return b;
}

const utf8 = getUtf8Encoder();
const addr = getAddressEncoder();

async function pda(seeds: (string | ReadonlyUint8Array)[], o: ProgramOpt): Promise<ProgramDerivedAddress> {
  return getProgramDerivedAddress({
    programAddress: programOf(o),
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
export const protocolPda = async (o: ProgramOpt) => first(findProtocolPda({ programAddress: programOf(o) }));

/** `ReserveConfig` of reserve `index`: `["segment", index u32 LE]` (ADR 0033). */
export const reservePda = (index: number, o: ProgramOpt) =>
  Promise.resolve().then(() => first(pda(['segment', getU32Encoder().encode(u32(index, 'reserve index'))], o)));

const DEFAULT_KEY = '11111111111111111111111111111111' as Address;

/** `OperatorKey` marker of `key`: `["operator_key", key]` (audit #5 AV-P2-2). */
export const operatorKeyPda = async (key: Address, o: ProgramOpt) => first(pda(['operator_key', addr.encode(key)], o));

/**
 * Appends the `OperatorKey` marker address of each non-default key in
 * `keys` (in order, read-only) to `ix`: the remaining accounts of
 * `propose_role`, `accept_role`, `propose_admin`, `accept_admin`,
 * `set_guardians` (one per set slot) and a guardian `activate_config_change`
 * (one per new guardian key). The program refuses a key whose marker exists:
 * a key that was ever an operator never takes a protocol role (audit #5
 * AV-P2-2). Independent of the number of reserves.
 */
export async function withOperatorKeyMarkers<T extends Instruction>(ix: T, keys: readonly Address[], o: ProgramOpt): Promise<T> {
  programOf(o);
  const markers = await Promise.all(keys.filter((k) => k !== DEFAULT_KEY).map((k) => operatorKeyPda(k, o)));
  return { ...ix, accounts: [...(ix.accounts ?? []), ...markers.map((address) => ({ address, role: AccountRole.READONLY }))] };
}

/** `ExternalSlot` of a reserve: `["asset_state", reserve_config, "external"]` (ADR 0043). */
export const externalSlotPda = (reserveConfig: Address, o: ProgramOpt) =>
  Promise.resolve().then(() => first(findExternalPda({ reserveConfig }, { programAddress: programOf(o) })));

const append = <T extends Instruction>(ix: T, address: Address, role: AccountRole): T => ({ ...ix, accounts: [...(ix.accounts ?? []), { address, role }] });

/**
 * Appends the reserve's external slot to a gate (`refresh`, `fulfil_deposits`,
 * `fulfil_redeems`) when the reserve has one: its first remaining account, so
 * call it before the queue requests are appended (spec §5.8).
 */
export async function withExternalSlot<T extends Instruction>(ix: T, reserve: { address: Address; adapterCount: number }, o: ProgramOpt): Promise<T> {
  programOf(o);
  return reserve.adapterCount > 0 ? append(ix, await externalSlotPda(reserve.address, o), AccountRole.READONLY) : ix;
}

/**
 * Appends the external slot, writable, to `propose_config_change`,
 * `activate_config_change` or `cancel_config_change` when `params` holds one
 * for it (ADR 0043).
 */
export async function withPendingExternalSlot<T extends Instruction>(ix: T, reserveConfig: Address, params: readonly PendingParam[], o: ProgramOpt): Promise<T> {
  programOf(o);
  const external = params.some((p) => p.__kind === 'ExternalGain' || p.__kind === 'ExternalBounds' || p.__kind === 'ExternalMarkdown');
  return external ? append(ix, await externalSlotPda(reserveConfig, o), AccountRole.WRITABLE) : ix;
}

/** `Product`: `["product", id u16 LE, version u16 LE]`. */
export const productPda = async (productId: number, version: number, o: ProgramOpt) =>
  first(findProductPda({ productId, version }, { programAddress: programOf(o) }));

/** `AgencyBook`: `["book", reserve_config, agency_key]`. */
export const bookPda = (reserveConfig: Address, agencyKey: ReadonlyUint8Array, o: ProgramOpt) =>
  Promise.resolve().then(() => first(findBookPda({ reserveConfig, agencyKey: key16(agencyKey) }, { programAddress: programOf(o) })));

/** `Guarantee`: `["guarantee", reserve_config, agency_key, agency_seq u32 LE]`. */
export const guaranteePda = (
  reserveConfig: Address,
  agencyKey: ReadonlyUint8Array,
  agencySeq: number,
  o: ProgramOpt,
) =>
  Promise.resolve().then(() =>
    first(findGuaranteePda({ reserveConfig, agencyKey: key16(agencyKey), agencySeq: u32(agencySeq, 'agencySeq') }, { programAddress: programOf(o) })),
  );

/** `ClaimFiling`: `["filing", reserve_config, agency_key, agency_seq u32 LE, notice_ref_hash]`. */
export const filingPda = (
  s: { reserveConfig: Address; agencyKey: ReadonlyUint8Array; agencySeq: number; noticeRefHash: ReadonlyUint8Array },
  o: ProgramOpt,
) =>
  Promise.resolve().then(() =>
    first(
      findClaimFilingPda(
        { ...s, agencyKey: key16(s.agencyKey), agencySeq: u32(s.agencySeq, 'agencySeq'), noticeRefHash: expectBytes32(s.noticeRefHash, 'noticeRefHash') },
        { programAddress: programOf(o) },
      ),
    ),
  );

/** `PendingAdjustment` of a guarantee: `["adjustment", guarantee]`. */
export const adjustmentPda = async (guarantee: Address, o: ProgramOpt) => first(findPendingPda({ guarantee }, { programAddress: programOf(o) }));

/**
 * `IncomeReceipt` of a `book_unsolicited` booking: `["unasked", config,
 * ref_hash]` (audit #5 R5P-7), apart from the issuer statements'
 * `["income", ..]` receipts.
 */
export const unsolicitedReceiptPda = async (reserveConfig: Address, refHash: ReadonlyUint8Array, o: ProgramOpt) =>
  first(findReceiptPda({ reserveConfig, refHash: expectBytes32(refHash, 'refHash') }, { programAddress: programOf(o) }));

/** A pending config change of `target` (a `ReserveConfig` or the `ProtocolConfig`): `["pending_config", target]` (ADR 0038 d7). */
export const pendingConfigPda = async (target: Address, o: ProgramOpt) => first(pda(['pending_config', addr.encode(target)], o));

/** Anchor's `emit_cpi!` authority: `["__event_authority"]`. */
export const eventAuthorityPda = async (o: ProgramOpt) => first(pda(['__event_authority'], o));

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

export async function findReserveAddresses(reserveIndex: number, o: ProgramOpt): Promise<ReserveAddresses> {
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
export const findDepositRequestPda = (s: { config: Address; seq: bigint }, o: ProgramOpt) =>
  Promise.resolve().then(() => pda(['deposit', addr.encode(s.config), seqBytes(s.seq)], o));

/** `RedeemRequest`: `["redeem", config, seq (u64 LE)]`. */
export const findRedeemRequestPda = (s: { config: Address; seq: bigint }, o: ProgramOpt) =>
  Promise.resolve().then(() => pda(['redeem', addr.encode(s.config), seqBytes(s.seq)], o));

/** The classic SPL Token program (BRS is a classic SPL mint). */
export const TOKEN_PROGRAM_ADDRESS = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA' as Address;
/** The associated token account program. */
export const ASSOCIATED_TOKEN_PROGRAM_ADDRESS = 'ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL' as Address;
/** The upgradeable BPF loader, which owns every upgradeable program's `ProgramData`. */
export const BPF_LOADER_UPGRADEABLE_ADDRESS = 'BPFLoaderUpgradeab1e11111111111111111111111' as Address;

/**
 * The `ProgramData` account of the MUTAV program at `programAddress`. `initialize_protocol` checks it against the program's own
 * id; the generated async builder's default bakes in the declared id instead
 * (Codama cannot seed a loader PDA with the instruction's program id), so use
 * this, or `getInitializeProtocolInstructionForProgramAsync`, for any other
 * deployment (#151).
 */
export async function findProgramDataAddress(o: ProgramOpt): Promise<Address> {
  const [pda] = await getProgramDerivedAddress({
    programAddress: BPF_LOADER_UPGRADEABLE_ADDRESS,
    seeds: [addr.encode(programOf(o))],
  });
  return pda;
}

/**
 * Upgrade authority from a BPF Loader Upgradeable `ProgramData` account:
 * `u32 tag (3) | u64 slot | Option<Pubkey>`. `null` means immutable.
 */
export function programDataUpgradeAuthority(data: Uint8Array): Address | null {
  const dv = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data.length < 45 || dv.getUint32(0, true) !== 3) throw new Error('not a ProgramData account');
  const tag = data[12];
  if (tag === 0) return null;
  if (tag !== 1) throw new Error('bad Option tag in ProgramData');
  return getAddressDecoder().decode(data.subarray(13, 45));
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
