/**
 * The few System and SPL Token instructions the simulation needs, encoded by
 * hand: the repo has no token client, and the CLI (seed.ts) can neither be
 * resumed nor logged per transaction. Layouts are checked against
 * @solana/web3.js and known bytes in `__tests__/token-ix.test.ts`.
 */
import { AccountRole, address, getAddressEncoder, getU64Encoder, type AccountMeta, type Address, type Instruction, type TransactionSigner } from "@solana/kit";
import { ASSOCIATED_TOKEN_PROGRAM_ADDRESS, findOwnerTokenAddress, TOKEN_PROGRAM_ADDRESS } from "@mutav-finance/mutav-protocol-solana";

export const SYSTEM_PROGRAM = address("11111111111111111111111111111111");
export const TOKEN_2022 = address("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const RECENT_BLOCKHASHES = address("SysvarRecentB1ockHashes11111111111111111111");
const RENT = address("SysvarRent111111111111111111111111111111111");

const key = getAddressEncoder();
const u64 = (v: bigint) => getU64Encoder().encode(v);
const u32 = (v: number) => new Uint8Array(new Uint32Array([v]).buffer);
const cat = (...xs: ArrayLike<number>[]) => Uint8Array.from(xs.flatMap((x) => Array.from(x)));
const w = (a: Address): AccountMeta => ({ address: a, role: AccountRole.WRITABLE });
const ro = (a: Address): AccountMeta => ({ address: a, role: AccountRole.READONLY });
const signs = (s: TransactionSigner, writable = false) => ({ address: s.address, role: writable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER, signer: s });

export const transferSol = (from: TransactionSigner, to: Address, lamports: bigint): Instruction => ({ programAddress: SYSTEM_PROGRAM, accounts: [signs(from, true), w(to)], data: cat(u32(2), u64(lamports)) });

export const createAccount = (payer: TransactionSigner, account: TransactionSigner, lamports: bigint, space: number, owner: Address): Instruction => ({
  programAddress: SYSTEM_PROGRAM,
  accounts: [signs(payer, true), signs(account, true)],
  data: cat(u32(0), u64(lamports), u64(BigInt(space)), key.encode(owner)),
});

export const NONCE_SPACE = 80;
export const initializeNonce = (nonce: Address, authority: Address): Instruction => ({ programAddress: SYSTEM_PROGRAM, accounts: [w(nonce), ro(RECENT_BLOCKHASHES), ro(RENT)], data: cat(u32(6), key.encode(authority)) });
/** `AdvanceNonceAccount`: what the program looks for. Only ever simulated here, so the authority is not a signer object. */
export const advanceNonce = (nonce: Address, authority: Address): Instruction => ({
  programAddress: SYSTEM_PROGRAM,
  accounts: [w(nonce), ro(RECENT_BLOCKHASHES), { address: authority, role: AccountRole.READONLY_SIGNER }],
  data: u32(4),
});

export const MINT_SPACE = 82;
/** A Token-2022 mint with one `PermanentDelegate` extension: base padded to an account, its type byte, then type, length and key. */
export const PERMANENT_DELEGATE_MINT_SPACE = 165 + 1 + 4 + 32;
export const initializePermanentDelegate = (mint: Address, delegate: Address): Instruction => ({ programAddress: TOKEN_2022, accounts: [w(mint)], data: cat([35], key.encode(delegate)) });
/** `InitializeMint2`, `authority` as mint and freeze authority. */
export const initializeMint = (mint: Address, decimals: number, authority: Address, program: Address = TOKEN_PROGRAM_ADDRESS): Instruction => ({
  programAddress: program,
  accounts: [w(mint)],
  data: cat([20, decimals], key.encode(authority), [1], key.encode(authority)),
});

const token = (accounts: AccountMeta[], data: Uint8Array): Instruction => ({ programAddress: TOKEN_PROGRAM_ADDRESS, accounts, data });
export const mintTo = (mint: Address, to: Address, authority: TransactionSigner, amount: bigint) => token([w(mint), w(to), signs(authority)], cat([7], u64(amount)));
/** `TransferChecked`, 6 decimals: BRS, its stand-ins and every share mint. */
export const transferToken = (from: Address, mint: Address, to: Address, owner: TransactionSigner, amount: bigint) => token([w(from), ro(mint), w(to), signs(owner)], cat([12], u64(amount), [6]));
export const approveDelegate = (account: Address, delegate: Address, owner: TransactionSigner) => token([w(account), ro(delegate), signs(owner)], cat([4], u64(1n)));
export const revokeDelegate = (account: Address, owner: TransactionSigner) => token([w(account), signs(owner)], Uint8Array.of(5));
/** `SetAuthority(CloseAccount)`; `null` clears it, signed by the current close authority. */
export const setCloseAuthority = (account: Address, authority: Address | null, by: TransactionSigner) => token([w(account), signs(by)], authority ? cat([6, 3, 1], key.encode(authority)) : Uint8Array.of(6, 3, 0));
export const closeTokenAccount = (account: Address, to: Address, owner: TransactionSigner) => token([w(account), w(to), signs(owner)], Uint8Array.of(9));
export const freeze = (account: Address, mint: Address, authority: TransactionSigner) => token([w(account), ro(mint), signs(authority)], Uint8Array.of(10));
export const thaw = (account: Address, mint: Address, authority: TransactionSigner) => token([w(account), ro(mint), signs(authority)], Uint8Array.of(11));

/** `CreateIdempotent` of `owner`'s associated token account. */
export async function createAta(payer: TransactionSigner, owner: Address, mint: Address, tokenProgram: Address = TOKEN_PROGRAM_ADDRESS): Promise<Instruction> {
  const ata = await findOwnerTokenAddress({ owner, mint, tokenProgram });
  return { programAddress: ASSOCIATED_TOKEN_PROGRAM_ADDRESS, accounts: [signs(payer, true), w(ata), ro(owner), ro(mint), ro(SYSTEM_PROGRAM), ro(tokenProgram)], data: Uint8Array.of(1) };
}
