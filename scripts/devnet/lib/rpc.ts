/** Read-only RPC helpers shared by the CLIs. */
import { createSolanaRpc, fetchEncodedAccount, type Address, type Commitment } from '@solana/kit';
import { externalSlotPda, fetchExternalSlot, fetchProtocolConfig, fetchReserve, pendingConfigPda, type ExternalSlot, type ProtocolConfig, type ReserveConfig, type VaultState } from '../../../clients/js/src';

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

/** The protocol, the deploy file's reserve, its state and, when it has one, its external slot, decoded. */
export async function fetchChain(
  rpc: ReadRpc,
  cfg: { programId: Address; reserveIndex: number },
): Promise<{ protocol: ProtocolConfig; reserve: ReserveConfig; state: VaultState; external?: ExternalSlot; pendingConfig: { protocol: boolean; reserve: boolean }; notes: string[] }> {
  const o = { programAddress: cfg.programId };
  const r = await fetchReserve(rpc, cfg.reserveIndex, o);
  const p = await fetchProtocolConfig(rpc, r.addresses.protocol);
  // Audit #5 S-R4-4: a pending config change can loosen either config after the checks pass.
  // Audit #5 S-R4-4: only a program-owned account is a pending change; 1 lamport sent to the PDA is not.
  const notes: string[] = [];
  const pending = async (target: Address, label: string) => {
    const at = await pendingConfigPda(target, o);
    const a = await fetchEncodedAccount(rpc, at);
    if (a.exists && a.programAddress !== o.programAddress) notes.push(`the ${label} pending-config PDA ${at} holds an account owned by ${a.programAddress}: not a pending change (lamports sent to it?)`);
    return a.exists && a.programAddress === o.programAddress;
  };
  const pendingConfig = { protocol: await pending(r.addresses.protocol, 'protocol'), reserve: await pending(r.addresses.config, 'reserve') };
  const external = r.config.data.adapterCount > 0 ? (await fetchExternalSlot(rpc, await externalSlotPda(r.addresses.config, o))).data : undefined;
  return { protocol: p.data, reserve: r.config.data, state: r.state.data, ...(external && { external }), pendingConfig, notes };
}
