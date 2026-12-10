//! Unsolicited money (ADR 0024): builders for `skim`, `classify_unsolicited`,
//! `book_unsolicited` and `return_unsolicited`.

use anchor_lang::{
    prelude::Pubkey, solana_program::instruction::Instruction, InstructionData, ToAccountMetas,
};
use litesvm::types::TransactionResult;
use mutav::{constants::*, UnsolicitedSource};
use solana_keypair::Keypair;
use solana_signer::Signer;

use super::{unique_hash, unsolicited_receipt_pda, Fixture, IX_SYSVAR, TOKEN_PROGRAM};

/// The accounts of `return_unsolicited` that vary by source.
#[derive(Clone, Copy, Debug)]
pub struct ReturnAccounts {
    pub from: Pubkey,
    pub to: Option<Pubkey>,
    pub mint: Option<Pubkey>,
    pub token_program: Option<Pubkey>,
}

impl Fixture {
    /// The token account `skim(account)` reads.
    pub fn skim_source(&self, account: u8) -> Pubkey {
        match account {
            SKIM_PENDING_DEPOSITS => self.pdas.pending_deposits,
            SKIM_CLAIMS => self.pdas.claims,
            _ => self.pdas.reserve,
        }
    }

    pub fn skim_ix(&self, account: u8, source: Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::Skim { account }.data(),
            mutav::accounts::Skim {
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                source,
                unsolicited: self.pdas.unsolicited,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `skim(account)`, sent by the payer (anyone).
    pub fn skim(&mut self, account: u8) -> TransactionResult {
        let ix = self.skim_ix(account, self.skim_source(account));
        let payer = self.payer.insecure_clone();
        self.send(ix, &payer)
    }

    pub fn classify_unsolicited_ix(&self, signer: &Pubkey, amount: u64) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ClassifyUnsolicited { amount }.data(),
            mutav::accounts::ClassifyUnsolicited {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                income_inbox: self.income_inbox(),
                unsolicited: self.pdas.unsolicited,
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

    pub fn classify_unsolicited(&mut self, amount: u64) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.classify_unsolicited_ix(&admin.pubkey(), amount);
        self.send(ix, &admin)
    }

    pub fn book_unsolicited_ix(
        &self,
        signer: &Pubkey,
        amount: u64,
        ref_hash: [u8; 32],
        kind: u8,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::BookUnsolicited {
                amount,
                ref_hash,
                kind,
            }
            .data(),
            mutav::accounts::BookUnsolicited {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                share_mint: self.pdas.share_mint,
                receipt: unsolicited_receipt_pda(&config, &ref_hash),
                unsolicited: self.pdas.unsolicited,
                reserve: self.pdas.reserve,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                payer: self.payer.pubkey(),
                system_program: anchor_lang::solana_program::system_program::ID,
                instructions_sysvar: IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `book_unsolicited` by the admin with a fresh reference. Returns it.
    pub fn book_unsolicited(&mut self, amount: u64, kind: u8) -> (TransactionResult, [u8; 32]) {
        let r = unique_hash();
        let admin = self.admin.insecure_clone();
        let ix = self.book_unsolicited_ix(&admin.pubkey(), amount, r, kind);
        (self.send(ix, &admin), r)
    }

    /// Mints `amount` BRS straight into `unsolicited` (a skimmed transfer).
    pub fn fund_unsolicited(&mut self, amount: u64) {
        let u = self.pdas.unsolicited;
        self.mint_brs(&u, amount);
    }

    /// The default accounts of a return of BRS from `unsolicited` to `to`.
    pub fn return_brs_accounts(&self, to: Pubkey) -> ReturnAccounts {
        ReturnAccounts {
            from: self.pdas.unsolicited,
            to: Some(to),
            mint: Some(self.reserve_mint),
            token_program: Some(self.token_program),
        }
    }

    /// The accounts of a share return (or burn, `to: None`) from
    /// `pending_redemptions`.
    pub fn return_shares_accounts(&self, to: Option<Pubkey>) -> ReturnAccounts {
        ReturnAccounts {
            from: self.pdas.pending_redemptions,
            to,
            mint: Some(self.pdas.share_mint),
            token_program: Some(TOKEN_PROGRAM),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn return_unsolicited_ix(
        &self,
        signer: &Pubkey,
        a: ReturnAccounts,
        source: UnsolicitedSource,
        amount: u64,
        ref_hash: [u8; 32],
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ReturnUnsolicited {
                source,
                amount,
                ref_hash,
            }
            .data(),
            mutav::accounts::ReturnUnsolicited {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                vault_authority: self.pdas.authority,
                from: a.from,
                to: a.to,
                mint: a.mint,
                token_program: a.token_program,
                system_program: anchor_lang::solana_program::system_program::ID,
                instructions_sysvar: IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `return_unsolicited` by the admin with a fresh reference.
    pub fn return_unsolicited(
        &mut self,
        a: ReturnAccounts,
        source: UnsolicitedSource,
        amount: u64,
    ) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.return_unsolicited_ix(&admin.pubkey(), a, source, amount, unique_hash());
        self.send(ix, &admin)
    }

    /// Writes a fresh wallet as `ProtocolConfig.compliance_account` (the
    /// destination delay itself is tested in `destinations.rs`). Returns it.
    pub fn set_compliance(&mut self) -> Pubkey {
        let c = Pubkey::new_unique();
        let mut p = self.protocol();
        p.compliance_account = c;
        self.write_protocol(&p);
        c
    }

    /// The pilot-list entries: a stranger's transfer into `claims` is
    /// skimmed (not into `reserve`, whose balance tests compare with
    /// `brs_balance` while the list is replayed); one into the inbox is classified; part is booked and part
    /// returned.
    pub fn unsolicited_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let claims = self.pdas.claims;
        self.mint_brs(&claims, 30 * super::BRL);
        self.pay_income(20 * super::BRL);
        let admin = self.admin.insecure_clone();
        let a = admin.pubkey();
        let compliance = self.set_compliance();
        let sender = self.token_account(&compliance);
        vec![
            (
                "skim",
                self.skim_ix(SKIM_CLAIMS, claims),
                self.payer.insecure_clone(),
            ),
            (
                "classify_unsolicited",
                self.classify_unsolicited_ix(&a, 20 * super::BRL),
                admin.insecure_clone(),
            ),
            (
                "book_unsolicited",
                self.book_unsolicited_ix(&a, 40 * super::BRL, unique_hash(), INCOME_KIND_BACKSTOP),
                admin.insecure_clone(),
            ),
            (
                "return_unsolicited",
                self.return_unsolicited_ix(
                    &a,
                    self.return_brs_accounts(sender),
                    UnsolicitedSource::Unsolicited,
                    10 * super::BRL,
                    unique_hash(),
                ),
                admin,
            ),
        ]
    }
}
