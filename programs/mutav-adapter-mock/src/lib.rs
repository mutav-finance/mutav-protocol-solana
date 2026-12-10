//! Mock reserve adapter. Devnet and tests only; never deploy to mainnet.
//! Will implement `mutav-adapter-interface` once the interface is final.

use anchor_lang::{
    prelude::*,
    solana_program::{instruction::Instruction, program::invoke},
};

declare_id!("HnDdop5PFqvVKZNujsuakwm2K5GskAUk1GxzbDSdGuMo");

#[program]
pub mod mutav_adapter_mock {
    use super::*;

    /// No-op placeholder.
    pub fn noop(_ctx: Context<Noop>) -> Result<()> {
        Ok(())
    }

    /// Test only: a Squads-style caller. Invokes the first remaining account
    /// as a program with `data` and the other remaining accounts, keeping
    /// their signer and writable flags. Signs for nothing itself.
    pub fn forward<'info>(ctx: Context<'info, Noop>, data: Vec<u8>) -> Result<()> {
        let (program, rest) = ctx
            .remaining_accounts
            .split_first()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        let ix = Instruction {
            program_id: program.key(),
            accounts: rest
                .iter()
                .map(|a| AccountMeta {
                    pubkey: a.key(),
                    is_signer: a.is_signer,
                    is_writable: a.is_writable,
                })
                .collect(),
            data,
        };
        invoke(&ix, ctx.remaining_accounts)?;
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Noop {}
