/**
 * The veto of a pending cover adjustment (ADR 0032 decision 9; audit #3
 * NEW-R3-6; docs/security/incident-response.md#veto-a-cover-adjustment).
 * Composes an UNSIGNED `cancel_cover_adjustment` for the pauser or a guardian
 * (the operator may also sign it) to sign with their own wallet, a Ledger:
 *
 *   bun scripts/release/cancel-cover-adjustment.ts --guarantee <address> [--agency-key <32 hex>] \
 *     --signer <pauser or guardian> --url <rpc> --confirm-cluster devnet \
 *     [--expected governance/expected-state.devnet.json] [--out tx.b64]
 *
 * The governance watch names the guarantee address and its agency key. Without
 * `--agency-key` the key is recovered from the program's agency books (the
 * book whose key derives the guarantee PDA, audit #5 S-R4-1); given, it is a
 * cross-check against the guarantee PDA. It
 * prints the transaction as base64 wire bytes, fee payer = the signer, with
 * a recent blockhash: sign and send it within about a minute. When the
 * guardian is a Squads vault, pass `--multisig <address> [--vault-index 0]
 * --out <proposal.json>` instead of `--signer`: it writes an unsigned Squads
 * proposal payload, signed by the vault.
 *
 * Program, protocol and reserve come from the expected-state file. It reads
 * the protocol, the reserve, the guarantee, its `PendingAdjustment` and the
 * product, and refuses when nothing is pending or the signer may not cancel.
 * Reads the chain; signs nothing.
 */
// Reads the expected-state JSON (addresses only) and writes the unsigned output, never a key.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { address, createNoopSigner, type Address, type Instruction } from '@solana/kit';
import {
  adjustmentPda,
  bookPda,
  fetchMaybeGuarantee,
  fetchMaybePendingAdjustment,
  fetchProduct,
  fetchProtocolConfig,
  fetchReserveConfig,
  findReserveAddresses,
  getCancelCoverAdjustmentInstruction,
  guaranteePda,
  productPda,
  type Guarantee,
  type PendingAdjustment,
  type ProtocolConfig,
  type ReserveConfig,
} from '../../clients/js/src';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from '../devnet/lib/cli';
import { toPayload, unsignedTransaction, writePayload } from '../devnet/lib/proposal';
import { rpcFor } from '../devnet/lib/rpc';
import { DEFAULT_PUBKEY, parseVaultIndex, squadsVaultAddress } from '../devnet/lib/squads';
import { recoverAgencyKey } from '../governance/lib/checks';
import { parseExpectedState } from '../governance/lib/expected';
import { kitSource } from '../governance/lib/source';

/** Who `cancel_cover_adjustment` accepts: the reserve's operator, the pauser or a guardian (`can_veto`). */
export function cancelSigners(p: Pick<ProtocolConfig, 'pauser' | 'guardians'>, r: Pick<ReserveConfig, 'operator'>): Address[] {
  return [r.operator, p.pauser, ...p.guardians].filter((k) => k !== DEFAULT_PUBKEY);
}

export function parseAgencyKey(hex: string): Uint8Array {
  if (!/^[0-9a-fA-F]{32}$/.test(hex)) throw new Error('--agency-key must be the 16-byte agency key, 32 hex characters');
  return Uint8Array.from(Buffer.from(hex, 'hex'));
}

/** Why the cancel cannot go through, or [] when it can. */
export function cancelRefusals(p: {
  protocol: ProtocolConfig;
  reserve: ReserveConfig;
  guarantee: Guarantee | null;
  pending: PendingAdjustment | null;
  signer: Address;
}): string[] {
  const out: string[] = [];
  if (!p.guarantee) out.push('no guarantee account at this address');
  else if (!p.pending) out.push('no cover adjustment is pending on this guarantee');
  if (!cancelSigners(p.protocol, p.reserve).includes(p.signer)) out.push(`${p.signer} is not the operator, the pauser or a guardian: the program refuses it (Unauthorized)`);
  return out;
}

/** The one instruction: `cancel_cover_adjustment(agency_key, agency_seq)` signed by `signer`; the rent goes back to the stored payer. */
export async function composeCancel(p: {
  programId: Address;
  reserveIndex: number;
  agencyKey: Uint8Array;
  agencySeq: number;
  payer: Address;
  signer: Address;
}): Promise<Instruction> {
  const o = { programAddress: p.programId };
  const a = await findReserveAddresses(p.reserveIndex, o);
  const guarantee = await guaranteePda(a.config, p.agencyKey, p.agencySeq, o);
  return getCancelCoverAdjustmentInstruction(
    {
      authority: createNoopSigner(p.signer),
      protocol: a.protocol,
      reserveConfig: a.config,
      state: a.state,
      book: await bookPda(a.config, p.agencyKey, o),
      guarantee,
      pending: await adjustmentPda(guarantee, o),
      payer: p.payer,
      eventAuthority: a.eventAuthority,
      program: p.programId,
      agencyKey: p.agencyKey,
      agencySeq: p.agencySeq,
    },
    o,
  );
}

export async function main(args: Args) {
  const e = parseExpectedState(JSON.parse(readFileSync(resolve(opt(args, 'expected') ?? 'governance/expected-state.devnet.json'), 'utf8')));
  const guarded = await guardCluster(opt(args, 'url') ?? process.env.RPC_URL, opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, e.cluster);
  const rpc = rpcFor(guarded.url);
  const at = address(req(args, 'guarantee'));
  const given = opt(args, 'agency-key');
  const multisig = opt(args, 'multisig');
  const vaultIndex = parseVaultIndex(opt(args, 'vault-index'));
  const signer = multisig ? await squadsVaultAddress(address(multisig), vaultIndex) : address(req(args, 'signer'));

  const o = { programAddress: e.program.id };
  const c = { commitment: 'confirmed' as const };
  const protocol = (await fetchProtocolConfig(rpc, e.protocol.address, c)).data;
  const reserve = (await fetchReserveConfig(rpc, e.reserveConfig.address, c)).data;
  const g = await fetchMaybeGuarantee(rpc, at, c);
  const guarantee = g.exists ? g.data : null;
  const pa = await fetchMaybePendingAdjustment(rpc, await adjustmentPda(at, o), c);
  const pending = pa.exists ? pa.data : null;
  const refused = cancelRefusals({ protocol, reserve, guarantee, pending, signer });
  if (refused.length) throw new Error(`refused: ${refused.join('; ')}`);
  const gd = guarantee!;
  const p = pending!;
  let agencyKey: Uint8Array;
  if (given) {
    agencyKey = parseAgencyKey(given);
    const derived = await guaranteePda(e.reserveConfig.address, agencyKey, gd.agencySeq, o);
    if (derived !== at) throw new Error(`--agency-key does not derive ${at} at agency_seq ${gd.agencySeq} (got ${derived}): wrong agency key or reserve`);
  } else {
    const books = await kitSource(guarded.url).agencyBooks(e.program.id);
    const found = await recoverAgencyKey(e.reserveConfig.address, at, gd.agencySeq, books, o);
    if (!found) throw new Error(`no agency book derives ${at} at agency_seq ${gd.agencySeq} on reserve ${e.reserveConfig.address}: wrong reserve, or pass --agency-key`);
    agencyKey = found;
  }
  console.log(`agency key ${Buffer.from(agencyKey).toString('hex')}`);
  const product = (await fetchProduct(rpc, await productPda(gd.productId, gd.productVersion, o), c)).data;
  const legs = gd.legs.map((l, i) => `leg ${i + 1} ${l.cover} → ${p.covers[i]}`).filter((_, i) => gd.legs[i]!.cover !== 0n || p.covers[i] !== 0n);
  const iso = (s: bigint) => new Date(Number(s) * 1000).toISOString();
  console.log(`guarantee ${at} (agency_seq ${gd.agencySeq}): ${legs.join(', ')}`);
  console.log(`proposed ${iso(BigInt(p.pendingAt))}, ready_at ${iso(BigInt(p.pendingAt) + product.adjustDelaySecs)}`);
  const ix = await composeCancel({ programId: e.program.id, reserveIndex: e.reserveConfig.reserveIndex, agencyKey, agencySeq: gd.agencySeq, payer: p.payer, signer });

  if (multisig) {
    writePayload(
      req(args, 'out'),
      toPayload({ title: `MUTAV: cancel_cover_adjustment ${at}`, cluster: e.cluster, multisig: address(multisig), vaultIndex, vault: signer }, [ix]),
    );
    return;
  }
  const { value: lifetime } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const tx = unsignedTransaction(signer, lifetime, [ix]);
  const out = opt(args, 'out');
  if (out) writeFileSync(out, tx + '\n');
  console.log(`unsigned cancel_cover_adjustment, fee payer and signer ${signer}; valid until block height ${lifetime.lastValidBlockHeight}:`);
  console.log(tx);
}

if (import.meta.main) await main(parseArgs());
