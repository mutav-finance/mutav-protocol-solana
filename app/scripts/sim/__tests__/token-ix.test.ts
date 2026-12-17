import { createNoopSigner, isSignerRole, isWritableRole, type Address, type Instruction } from "@solana/kit";
import { PublicKey, SystemProgram, type TransactionInstruction } from "@solana/web3.js";
import { describe, expect, it } from "vitest";
import * as t from "../token-ix";

const A = "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM" as Address;
const B = "2JgjeWXmFMtYhbqFrBy4xR4yLTeRKt9Qs5MvVr9ZJmKz" as Address;
const C = "7Np41oeYqPefeNQEHSv1UDhYrehxin3NStELsSKCT4K2" as Address;
const [a, b, c] = [A, B, C].map((x) => new PublicKey(x)) as [PublicKey, PublicKey, PublicKey];
const [sa, sb] = [createNoopSigner(A), createNoopSigner(B)];

const mine = (ix: Instruction) => ({ data: [...ix.data!], keys: ix.accounts!.map((m) => [m.address, isSignerRole(m.role), isWritableRole(m.role)]) });
const theirs = (ix: TransactionInstruction) => ({ data: [...ix.data], keys: ix.keys.map((k) => [k.pubkey.toBase58(), k.isSigner, k.isWritable]) });
const bytes = (x: PublicKey) => [...x.toBytes()];

describe("System instructions match @solana/web3.js", () => {
  it("transfer and createAccount", () => {
    expect(mine(t.transferSol(sa, B, 5n))).toEqual(theirs(SystemProgram.transfer({ fromPubkey: a, toPubkey: b, lamports: 5 })));
    expect(mine(t.createAccount(sa, sb, 7n, 80, C))).toEqual(theirs(SystemProgram.createAccount({ fromPubkey: a, newAccountPubkey: b, lamports: 7, space: 80, programId: c })));
  });

  it("a durable nonce: initialize and advance", () => {
    const init = SystemProgram.createNonceAccount({ fromPubkey: a, noncePubkey: b, authorizedPubkey: c, lamports: 1 }).instructions[1]!;
    expect(mine(t.initializeNonce(B, C))).toEqual(theirs(init));
    expect(mine(t.advanceNonce(B, C))).toEqual(theirs(SystemProgram.nonceAdvance({ noncePubkey: b, authorizedPubkey: c })));
  });
});

describe("SPL Token instructions, by the program's own layout", () => {
  const five = [5, 0, 0, 0, 0, 0, 0, 0];
  it.each([
    ["initializeMint", t.initializeMint(A, 6, C), [20, 6, ...bytes(c), 1, ...bytes(c)]],
    ["mintTo", t.mintTo(A, B, sa, 5n), [7, ...five]],
    ["transferToken", t.transferToken(A, C, B, sa, 5n), [12, ...five, 6]],
    ["approveDelegate", t.approveDelegate(A, C, sa), [4, 1, 0, 0, 0, 0, 0, 0, 0]],
    ["revokeDelegate", t.revokeDelegate(A, sa), [5]],
    ["setCloseAuthority", t.setCloseAuthority(A, C, sa), [6, 3, 1, ...bytes(c)]],
    ["clear the close authority", t.setCloseAuthority(A, null, sa), [6, 3, 0]],
    ["closeTokenAccount", t.closeTokenAccount(A, B, sa), [9]],
    ["freeze", t.freeze(A, C, sa), [10]],
    ["thaw", t.thaw(A, C, sa), [11]],
    ["initializePermanentDelegate", t.initializePermanentDelegate(A, C), [35, ...bytes(c)]],
  ])("%s", (_, ix, data) => expect([...ix.data!]).toEqual(data));

  it("sizes the Token-2022 mint for exactly one permanent delegate", () => expect(t.PERMANENT_DELEGATE_MINT_SPACE).toBe(202));
});
