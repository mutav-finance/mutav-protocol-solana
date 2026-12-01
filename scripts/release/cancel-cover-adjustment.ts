/**
 * The veto of a pending cover adjustment (ADR 0032 decision 9; audit #3
 * NEW-R3-6; docs/security/incident-response.md#veto-a-cover-adjustment).
 * Composes an UNSIGNED `cancel_cover_adjustment` for the pauser or a guardian
 * (the operator may also sign it) to sign with their own wallet, a Ledger:
 *
 *   bun scripts/release/cancel-cover-adjustment.ts --id <64 hex> --signer <pauser or guardian> \
 *     --url <rpc> --confirm-cluster devnet [--expected governance/expected-state.devnet.json] [--out tx.b64]
 *
 * prints the transaction as base64 wire bytes, fee payer = the signer, with a
 * recent blockhash: sign and send it within about a minute. When the guardian
 * is a Squads vault, pass `--multisig <address> [--vault-index 0] --out
 * <proposal.json>` instead of `--signer`: it writes an unsigned Squads
 * proposal payload, signed by the vault.
 *
 * Program, config and reserve mint come from the expected-state file. It reads
 * the config and the guarantee, and refuses when nothing is pending or the
 * signer may not cancel. Reads the chain; signs nothing.
 */
// Reads the expected-state JSON (addresses only) and writes the unsigned output, never a key.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import {
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createNoopSigner,
  createTransactionMessage,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
  type Address,
  type Instruction,
} from '@solana/kit';
import {
  fetchMaybeGuarantee,
  findGuaranteePda,
  findReserveAddresses,
  getCancelCoverAdjustmentInstructionAsync,
  getVaultConfigDecoder,
  type Guarantee,
  type VaultConfig,
} from '../../clients/js/src';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from '../devnet/lib/cli';
import { toPayload, writePayload } from '../devnet/lib/proposal';
import { accountInfo, rpcFor } from '../devnet/lib/rpc';
import { DEFAULT_PUBKEY, parseVaultIndex, squadsVaultAddress } from '../devnet/lib/squads';
import { COVER_ADJUST_DELAY_SECS } from '../governance/lib/checks';
import { parseExpectedState } from '../governance/lib/expected';

/** Who `can_cancel_cover_adjustment` accepts: the operator, the pauser or a guardian. */
export function cancelSigners(c: Pick<VaultConfig, 'operator' | 'pauser' | 'guardians'>): Address[] {
  return [c.operator, c.pauser, ...c.guardians].filter((k) => k !== DEFAULT_PUBKEY);
}

export function parseId(hex: string): Uint8Array {
  if (!/^[0-9a-fA-F]{64}$/.test(hex)) throw new Error('--id must be the guarantee id, 64 hex characters');
  return Uint8Array.from(Buffer.from(hex, 'hex'));
}

/** Why the cancel cannot go through, or [] when it can. */
export function cancelRefusals(p: { config: VaultConfig; guarantee: Guarantee | null; signer: Address }): string[] {
  const out: string[] = [];
  if (!p.guarantee) out.push('no guarantee account with this id');
  else if (p.guarantee.pendingAt === 0n) out.push('no cover adjustment is pending on this guarantee');
  if (!cancelSigners(p.config).includes(p.signer)) out.push(`${p.signer} is not the operator, the pauser or a guardian: the program refuses it (Unauthorized)`);
  return out;
}

/** The one instruction: `cancel_cover_adjustment(id)` signed by `signer`. */
export async function composeCancel(p: { programId: Address; reserveMint: Address; id: Uint8Array; signer: Address }): Promise<Instruction> {
  const o = { programAddress: p.programId };
  const a = await findReserveAddresses(p.reserveMint, o);
  return getCancelCoverAdjustmentInstructionAsync(
    { authority: createNoopSigner(p.signer), config: a.config, eventAuthority: a.eventAuthority, program: p.programId, id: p.id },
    o,
  );
}

export async function main(args: Args) {
  const e = parseExpectedState(JSON.parse(readFileSync(resolve(opt(args, 'expected') ?? 'governance/expected-state.devnet.json'), 'utf8')));
  const guarded = await guardCluster(opt(args, 'url') ?? process.env.RPC_URL, opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, e.cluster);
  const rpc = rpcFor(guarded.url);
  const id = parseId(req(args, 'id'));
  const multisig = opt(args, 'multisig');
  const vaultIndex = parseVaultIndex(opt(args, 'vault-index'));
  const signer = multisig ? await squadsVaultAddress(address(multisig), vaultIndex) : address(req(args, 'signer'));

  const o = { programAddress: e.program.id };
  const cfgAcc = await accountInfo(rpc, e.config.address, { commitment: 'confirmed' });
  if (!cfgAcc || cfgAcc.owner !== e.program.id) throw new Error(`config ${e.config.address} not found or not owned by ${e.program.id}`);
  const config = getVaultConfigDecoder().decode(cfgAcc.data);
  const [at] = await findGuaranteePda({ config: e.config.address, id }, o);
  const g = await fetchMaybeGuarantee(rpc, at, { commitment: 'confirmed' });
  const guarantee = g.exists ? g.data : null;
  const refused = cancelRefusals({ config, guarantee, signer });
  if (refused.length) throw new Error(`refused: ${refused.join('; ')}`);
  const p = guarantee!;
  console.log(`guarantee ${at}: default ${p.defaultCover} → ${p.pendingDefaultCover}, exit ${p.exitCover} → ${p.pendingExitCover}`);
  console.log(`proposed ${new Date(Number(p.pendingAt) * 1000).toISOString()}, ready_at ${new Date(Number(p.pendingAt + BigInt(COVER_ADJUST_DELAY_SECS)) * 1000).toISOString()}`);
  const ix = await composeCancel({ programId: e.program.id, reserveMint: e.config.reserveMint, id, signer });

  if (multisig) {
    writePayload(
      req(args, 'out'),
      toPayload({ title: `MUTAV: cancel_cover_adjustment ${req(args, 'id')}`, cluster: e.cluster, multisig: address(multisig), vaultIndex, vault: signer }, [ix]),
    );
    return;
  }
  const { value: lifetime } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const tx = getBase64EncodedWireTransaction(
    compileTransaction(
      pipe(
        createTransactionMessage({ version: 0 }),
        (m) => setTransactionMessageFeePayer(signer, m),
        (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
        (m) => appendTransactionMessageInstructions([ix], m),
      ),
    ),
  );
  const out = opt(args, 'out');
  if (out) writeFileSync(out, tx + '\n');
  console.log(`unsigned cancel_cover_adjustment, fee payer and signer ${signer}; valid until block height ${lifetime.lastValidBlockHeight}:`);
  console.log(tx);
}

if (import.meta.main) await main(parseArgs());
