//! The external holdings slot (ADR 0043): builders and one-call flows for
//! `add_external_slot`, `set_external_bounds`, `post_external_value`,
//! `mark_down_external`, `move_to_custody` and `return_from_custody`.
//!
//! The gate builders (`refresh_ix`, the two fills) and the config-change
//! and destination builders add the slot as a remaining account by
//! themselves ([`Fixture::slot_metas`], [`Fixture::external_meta`]).

use anchor_lang::{
    prelude::{AccountMeta, Pubkey},
    solana_program::instruction::Instruction,
    AccountDeserialize, Discriminator, InstructionData, ToAccountMetas,
};
use litesvm::types::TransactionResult;
use mutav::{
    constants::*,
    state::{ExternalBounds, ExternalSlot},
    PendingParam, ReserveParam,
};
use solana_keypair::Keypair;
use solana_signer::Signer;

use super::{create_token_account, Fixture, IX_SYSVAR};

/// `["asset_state", reserve_config, "external"]`.
pub fn external_pda(config: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[ASSET_STATE_SEED, config.as_ref(), EXTERNAL_SEED],
        &mutav::ID,
    )
    .0
}

impl Fixture {
    pub fn external_pda(&self) -> Pubkey {
        external_pda(&self.pdas.config)
    }

    /// The decoded slot.
    pub fn external(&self) -> ExternalSlot {
        let acc = self.svm.get_account(&self.external_pda()).expect("slot");
        ExternalSlot::try_deserialize(&mut acc.data.as_slice()).expect("ExternalSlot")
    }

    /// Serializes `x` over the slot account (discriminator included).
    pub fn write_external(&mut self, x: &ExternalSlot) {
        let mut data = ExternalSlot::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(x, &mut data).unwrap();
        let addr = self.external_pda();
        self.write_raw(&addr, &data);
    }

    /// The slot's address as a remaining account, whether it exists or not.
    pub fn external_meta(&self, writable: bool) -> AccountMeta {
        if writable {
            AccountMeta::new(self.external_pda(), false)
        } else {
            AccountMeta::new_readonly(self.external_pda(), false)
        }
    }

    /// The first remaining account of a gate (`refresh`, the two fills): the
    /// slot when the reserve has one, else nothing.
    pub fn slot_metas(&self) -> Vec<AccountMeta> {
        match self.svm.get_account(&self.external_pda()) {
            Some(a) if a.owner == mutav::ID => vec![self.external_meta(false)],
            _ => vec![],
        }
    }

    pub fn add_external_slot_ix(&self, signer: &Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::AddExternalSlot {}.data(),
            mutav::accounts::AddExternalSlot {
                admin: *signer,
                payer: self.payer.pubkey(),
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                external: self.external_pda(),
                system_program: anchor_lang::solana_program::system_program::ID,
                instructions_sysvar: IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `add_external_slot` by the admin.
    pub fn add_external_slot(&mut self) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.add_external_slot_ix(&admin.pubkey());
        self.send(ix, &admin)
    }

    fn manage_external_metas(&self, signer: &Pubkey) -> Vec<AccountMeta> {
        mutav::accounts::ManageExternal {
            admin: *signer,
            protocol: self.pdas.protocol,
            reserve_config: self.pdas.config,
            state: self.pdas.state,
            external: self.external_pda(),
            instructions_sysvar: IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None)
    }

    pub fn set_external_bounds_ix(&self, signer: &Pubkey, bounds: ExternalBounds) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::SetExternalBounds { bounds }.data(),
            self.manage_external_metas(signer),
        )
    }

    /// `set_external_bounds` by the admin (a tightening).
    pub fn set_external_bounds(&mut self, bounds: ExternalBounds) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.set_external_bounds_ix(&admin.pubkey(), bounds);
        self.send(ix, &admin)
    }

    pub fn post_external_value_ix(
        &self,
        signer: &Pubkey,
        loss: u64,
        attestation_hash: [u8; 32],
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::PostExternalValue {
                loss,
                attestation_hash,
            }
            .data(),
            self.manage_external_metas(signer),
        )
    }

    /// `post_external_value` by the admin.
    pub fn post_external_value(
        &mut self,
        loss: u64,
        attestation_hash: [u8; 32],
    ) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.post_external_value_ix(&admin.pubkey(), loss, attestation_hash);
        self.send(ix, &admin)
    }

    pub fn mark_down_external_ix(&self, signer: &Pubkey, markdown_bps: u16) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::MarkDownExternal { markdown_bps }.data(),
            mutav::accounts::MarkDownExternal {
                signer: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                external: self.external_pda(),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `mark_down_external` signed by `signer`.
    pub fn mark_down_external(&mut self, signer: &Keypair, markdown_bps: u16) -> TransactionResult {
        let ix = self.mark_down_external_ix(&signer.pubkey(), markdown_bps);
        self.send(ix, signer)
    }

    pub fn move_to_custody_ix(
        &self,
        signer: &Pubkey,
        custody: &Pubkey,
        amount: u64,
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::MoveToCustody { amount }.data(),
            mutav::accounts::MoveToCustody {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                external: self.external_pda(),
                reserve: self.pdas.reserve,
                custody_account: *custody,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                instructions_sysvar: IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `move_to_custody(amount)` by the admin, to the pinned account.
    pub fn move_to_custody(&mut self, amount: u64) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let custody = self.external().custody_account;
        let ix = self.move_to_custody_ix(&admin.pubkey(), &custody, amount);
        self.send(ix, &admin)
    }

    pub fn return_from_custody_ix(
        &self,
        authority: &Pubkey,
        custody: &Pubkey,
        amount: u64,
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ReturnFromCustody { amount }.data(),
            mutav::accounts::ReturnFromCustody {
                authority: *authority,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                external: self.external_pda(),
                custody_account: *custody,
                reserve: self.pdas.reserve,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `return_from_custody(amount)` from the pinned account, signed by its
    /// owner.
    pub fn return_from_custody(&mut self, owner: &Keypair, amount: u64) -> TransactionResult {
        let custody = self.external().custody_account;
        let ix = self.return_from_custody_ix(&owner.pubkey(), &custody, amount);
        self.send(ix, owner)
    }

    /// A funded wallet and its token account of the settlement asset: a
    /// custody account that passes `check_custody`.
    pub fn custody(&mut self) -> (Keypair, Pubkey) {
        let owner = Keypair::new();
        self.svm
            .airdrop(&owner.pubkey(), 1_000_000_000)
            .expect("airdrop");
        let payer = self.payer.insecure_clone();
        let (mint, tp) = (self.reserve_mint, self.token_program);
        let account = create_token_account(&mut self.svm, &payer, &mint, &owner.pubkey(), &tp);
        (owner, account)
    }

    /// Loosens the slot through the delayed path, as the founders would: the
    /// external params in one proposal, activated after its delay.
    pub fn loosen_external(&mut self, params: Vec<PendingParam>) -> TransactionResult {
        let target = self.pdas.config;
        self.loosen(target, params, None)
    }

    /// A slot ready to use: added, a custody account pinned (its owner is
    /// returned), `bounds` and the reserve's `max_held_bps` and
    /// `max_value_age_secs` set, each through its delay.
    pub fn live_external(
        &mut self,
        bounds: ExternalBounds,
        max_held_bps: u16,
        max_value_age_secs: u32,
    ) -> Keypair {
        self.add_external_slot().expect("add_external_slot");
        let (owner, account) = self.custody();
        self.install_destination(DEST_CUSTODY, &account)
            .expect("pin the custody account");
        self.loosen(
            self.pdas.config,
            vec![
                PendingParam::Reserve(ReserveParam::MaxHeldBps(max_held_bps)),
                PendingParam::Reserve(ReserveParam::MaxValueAgeSecs(max_value_age_secs)),
                PendingParam::ExternalBounds(bounds),
            ],
            None,
        )
        .expect("loosen the slot");
        owner
    }
}
