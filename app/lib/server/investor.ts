/**
 * One investor's position, read from the chain: its BRS and reserve-share
 * token accounts (associated token accounts) and its allowlist status against
 * the on-chain root. Read-only.
 */
import { address, fetchEncodedAccounts } from "@solana/kit";
import { buildAllowlist, findOwnerTokenAddress, TOKEN_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";
import { checkAllowlist, type AllowlistState } from "../allowlist";
import { bytesToHex } from "../serde";
import type { ReserveView } from "../view";
import { READ, rpcFor, tokenAmount } from "./chain";
import type { ServerEnv } from "./env";

export type InvestorView = {
  /** The wallet asked about, or null when none is connected. */
  owner: string | null;
  allowlist: {
    /** null without a wallet. */
    state: AllowlistState | null;
    /** On-chain `investor_allowlist_root`, hex. */
    root: string;
    /** Size of the server's public ALLOWLIST (the leaves behind the root). */
    listSize: number;
    /** The server's public ALLOWLIST, and the root it hashes to (hex; null when empty). The admin proposes this root (A9). */
    owners: string[];
    listRoot: string | null;
  };
  /** Token balances in base units; null when the account does not exist yet. */
  brs: { account: string; amount: bigint | null };
  shares: { account: string; amount: bigint | null };
};

export async function readInvestor(env: ServerEnv, r: ReserveView, ownerParam: string | null): Promise<InvestorView> {
  const root = bytesToHex(Uint8Array.from(r.config.investorAllowlistRoot));
  const listRoot = env.allowlist.length ? bytesToHex((await buildAllowlist(env.allowlist)).root) : null;
  const base = { root, listSize: env.allowlist.length, owners: env.allowlist.map(String), listRoot };
  if (!ownerParam) {
    return { owner: null, allowlist: { state: null, ...base }, brs: { account: "", amount: null }, shares: { account: "", amount: null } };
  }
  const owner = address(ownerParam);
  const [brsAta, shareAta] = await Promise.all([
    findOwnerTokenAddress({ owner, mint: r.config.reserveMint, tokenProgram: r.config.reserveTokenProgram }),
    findOwnerTokenAddress({ owner, mint: address(r.addresses.shareMint), tokenProgram: TOKEN_PROGRAM_ADDRESS }),
  ]);
  const [check, [brsAcc, shareAcc]] = await Promise.all([
    checkAllowlist(r.config.investorAllowlistRoot, env.allowlist, owner),
    // Both token accounts in one getMultipleAccounts.
    fetchEncodedAccounts(rpcFor(env), [brsAta, shareAta], READ),
  ]);
  const brs = tokenAmount(brsAcc!);
  const shares = tokenAmount(shareAcc!);
  return {
    owner,
    allowlist: { state: check.state, ...base },
    brs: { account: brsAta, amount: brs },
    shares: { account: shareAta, amount: shares },
  };
}
