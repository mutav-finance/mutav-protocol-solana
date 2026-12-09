/** Read-only RPC helpers shared by the CLIs. */
import { createSolanaRpc, fetchEncodedAccount, type Address, type Commitment } from '@solana/kit';
import { fetchProtocolConfig, fetchReserve, pendingConfigPda, type ProtocolConfig, type ReserveConfig, type VaultState } from '../../../clients/js/src';

export const rpcFor = (url: string) => createSolanaRpc(url);
export type ReadRpc = ReturnType<typeof rpcFor>;
/** Defaults to the RPC's own commitment (usually `finalized`). */
export type ReadOptions = { commitment?: Commitment };

export async function accountData(rpc: ReadRpc, a: Address, o: ReadOptions = {}): Promise<Uint8Array | null> {
  const acc = await fetchEncodedAccount(rpc, a, o);
  return acc.exists ? (acc.data as Uint8Array) : null;
}

/** Owner and data of an account, or `null` when it does not exist. */
export async function accountInfo(
  rpc: ReadRpc,
  a: Address,
  o: ReadOptions = {},
): Promise<{ owner: Address; data: Uint8Array } | null> {
  const acc = await fetchEncodedAccount(rpc, a, o);
  return acc.exists ? { owner: acc.programAddress, data: acc.data as Uint8Array } : null;
}

/** The protocol, the deploy file's reserve and its state, decoded (both must exist). */
export async function fetchChain(
  rpc: ReadRpc,
  cfg: { programId: Address; reserveIndex: number },
): Promise<{ protocol: ProtocolConfig; reserve: ReserveConfig; state: VaultState; pendingConfig: { protocol: boolean; reserve: boolean } }> {
  const o = { programAddress: cfg.programId };
  const r = await fetchReserve(rpc, cfg.reserveIndex, o);
  const p = await fetchProtocolConfig(rpc, r.addresses.protocol);
  // Audit #5 S-R4-4: a pending config change can loosen either config after the checks pass.
  const pending = async (target: Address) => (await fetchEncodedAccount(rpc, await pendingConfigPda(target, o))).exists;
  const pendingConfig = { protocol: await pending(r.addresses.protocol), reserve: await pending(r.addresses.config) };
  return { protocol: p.data, reserve: r.config.data, state: r.state.data, pendingConfig };
}
