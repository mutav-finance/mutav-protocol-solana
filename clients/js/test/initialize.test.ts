import { describe, expect, test } from 'bun:test';
import { address, createNoopSigner, getAddressDecoder, type Address } from '@solana/kit';
import {
  findProgramDataAddress,
  getInitializeInstructionAsync,
  getInitializeInstructionForProgramAsync,
  MUTAV_PROGRAM_ADDRESS,
} from '../src';

// The devnet test deploy runs under its own program id (README, devnet addresses).
const TEST_DEPLOY = address('GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV');
// ProgramData PDAs (loader BPFLoaderUpgradeab1e…, seed = program id), computed independently.
const PD_DECLARED = address('3GXHXJTy4U6xMUczEjKUvEWvF7bg3uGWqE8bdTpzZBkC');
const PD_TEST_DEPLOY = address('FtTFYRQtkTQXDztjmbHezMt65DnNYe9rUmnDnouxNMfc');

const A = (n: number): Address => getAddressDecoder().decode(new Uint8Array(32).fill(n));
const signer = createNoopSigner(address('11111111111111111111111111111112'));
const caps = new Proxy({}, { get: () => 0n });
const input = (program: Address) => ({
  payer: signer,
  upgradeAuthority: signer,
  reserveMint: A(3),
  incomeInbox: A(4),
  treasuryAccount: A(5),
  paymentsAccount: A(6),
  reserveTokenProgram: A(7),
  eventAuthority: A(8),
  program,
  admin: A(9),
  operator: A(12),
  pauser: A(13),
  mutavCapitalWallet: A(14),
  coverageRatioBps: 2500,
  feeTakeBps: 2000,
  caps,
});
const programDataOf = (ix: { accounts: readonly { address: Address }[] }) => ix.accounts[2]!.address;

describe('initialize programData follows the target program (#151)', () => {
  test('findProgramDataAddress', async () => {
    expect(await findProgramDataAddress()).toBe(PD_DECLARED);
    expect(await findProgramDataAddress({ programAddress: TEST_DEPLOY })).toBe(PD_TEST_DEPLOY);
  });

  test('the generated builder ignores programAddress for programData (why the wrapper exists)', async () => {
    const ix = await getInitializeInstructionAsync(input(TEST_DEPLOY) as never, { programAddress: TEST_DEPLOY });
    expect(ix.programAddress).toBe(TEST_DEPLOY);
    expect(programDataOf(ix)).toBe(PD_DECLARED);
  });

  test('the wrapper derives programData from the program it targets', async () => {
    const other = await getInitializeInstructionForProgramAsync(input(TEST_DEPLOY) as never, { programAddress: TEST_DEPLOY });
    expect(other.programAddress).toBe(TEST_DEPLOY);
    expect(programDataOf(other)).toBe(PD_TEST_DEPLOY);
    const declared = await getInitializeInstructionForProgramAsync(input(MUTAV_PROGRAM_ADDRESS) as never);
    expect(declared.programAddress).toBe(MUTAV_PROGRAM_ADDRESS);
    expect(programDataOf(declared)).toBe(PD_DECLARED);
  });

  test('the wrapper refuses a programData that is not the target program’s', async () => {
    await expect(
      getInitializeInstructionForProgramAsync({ ...input(TEST_DEPLOY), programData: PD_DECLARED } as never, { programAddress: TEST_DEPLOY }),
    ).rejects.toThrow(/is not the ProgramData of GhPkq95/);
    const ok = await getInitializeInstructionForProgramAsync({ ...input(TEST_DEPLOY), programData: PD_TEST_DEPLOY } as never, {
      programAddress: TEST_DEPLOY,
    });
    expect(programDataOf(ok)).toBe(PD_TEST_DEPLOY);
  });
});
