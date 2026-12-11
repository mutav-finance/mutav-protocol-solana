import { describe, expect, test } from 'bun:test';
import { address, createNoopSigner, getAddressDecoder, type Address } from '@solana/kit';
import {
  findProgramDataAddress,
  getInitializeProtocolInstructionAsync,
  getInitializeProtocolInstructionForProgramAsync,
  MUTAV_PROGRAM_ADDRESS,
} from '../src';

// The devnet test deploy runs under its own program id (README, devnet addresses).
const TEST_DEPLOY = address('GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV');
// ProgramData PDAs (loader BPFLoaderUpgradeab1e…, seed = program id), computed independently.
const PD_DECLARED = address('3GXHXJTy4U6xMUczEjKUvEWvF7bg3uGWqE8bdTpzZBkC');
const PD_TEST_DEPLOY = address('FtTFYRQtkTQXDztjmbHezMt65DnNYe9rUmnDnouxNMfc');

const A = (n: number): Address => getAddressDecoder().decode(new Uint8Array(32).fill(n));
const signer = createNoopSigner(address('11111111111111111111111111111112'));
const input = (program: Address) => ({
  payer: signer,
  upgradeAuthority: signer,
  eventAuthority: A(8),
  program,
  admin: A(9),
  pauser: A(13),
  feeTakeBps: 2000,
  minCoverageRatioBps: 1000,
  maxCoverAdjustBpsCeiling: 1000,
  rentCollector: A(14),
});
const programDataOf = (ix: { accounts: readonly { address: Address }[] }) => ix.accounts[2]!.address;

describe('initialize_protocol programData follows the target program (#151)', () => {
  test('findProgramDataAddress', async () => {
    expect(await findProgramDataAddress({ programAddress: MUTAV_PROGRAM_ADDRESS })).toBe(PD_DECLARED);
    expect(await findProgramDataAddress({ programAddress: TEST_DEPLOY })).toBe(PD_TEST_DEPLOY);
  });

  test('the generated builder ignores programAddress for programData (why the wrapper exists)', async () => {
    const ix = await getInitializeProtocolInstructionAsync(input(TEST_DEPLOY), { programAddress: TEST_DEPLOY });
    expect(ix.programAddress).toBe(TEST_DEPLOY);
    expect(programDataOf(ix)).toBe(PD_DECLARED);
  });

  test('the wrapper derives programData from the program it targets', async () => {
    const other = await getInitializeProtocolInstructionForProgramAsync(input(TEST_DEPLOY), { programAddress: TEST_DEPLOY });
    expect(other.programAddress).toBe(TEST_DEPLOY);
    expect(programDataOf(other)).toBe(PD_TEST_DEPLOY);
    const declared = await getInitializeProtocolInstructionForProgramAsync(input(MUTAV_PROGRAM_ADDRESS), { programAddress: MUTAV_PROGRAM_ADDRESS });
    expect(declared.programAddress).toBe(MUTAV_PROGRAM_ADDRESS);
    expect(programDataOf(declared)).toBe(PD_DECLARED);
  });

  test('the wrapper refuses a programData that is not the target program’s', async () => {
    await expect(
      getInitializeProtocolInstructionForProgramAsync({ ...input(TEST_DEPLOY), programData: PD_DECLARED }, { programAddress: TEST_DEPLOY }),
    ).rejects.toThrow(/is not the ProgramData of GhPkq95/);
    const ok = await getInitializeProtocolInstructionForProgramAsync(
      { ...input(TEST_DEPLOY), programData: PD_TEST_DEPLOY },
      { programAddress: TEST_DEPLOY },
    );
    expect(programDataOf(ok)).toBe(PD_TEST_DEPLOY);
  });
});
