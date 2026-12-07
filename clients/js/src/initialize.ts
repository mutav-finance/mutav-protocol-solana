/**
 * `initialize` for a given deployment. The generated builder defaults
 * `programData` to the declared program id's, even when `programAddress`
 * points elsewhere (#151); the program then refuses the transaction on its
 * seeds check. This wrapper derives `programData` from the program it targets
 * and refuses a caller-supplied one that does not match.
 */
import type { Address } from '@solana/kit';
import { getInitializeInstructionAsync } from './generated/instructions/initialize';
import { MUTAV_PROGRAM_ADDRESS } from './generated/programs/mutav';
import { findProgramDataAddress } from './pdas';

type Input = Parameters<typeof getInitializeInstructionAsync>[0];

export async function getInitializeInstructionForProgramAsync(
  input: Omit<Input, 'programData'> & { programData?: Address },
  config: { programAddress?: Address } = {},
) {
  const programAddress = config.programAddress ?? MUTAV_PROGRAM_ADDRESS;
  const programData = await findProgramDataAddress({ programAddress });
  if (input.programData !== undefined && input.programData !== programData) {
    throw new Error(`programData ${input.programData} is not the ProgramData of ${programAddress} (expected ${programData})`);
  }
  return getInitializeInstructionAsync({ ...input, programData } as Input, { programAddress });
}
