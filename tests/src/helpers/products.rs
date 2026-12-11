//! Products (ADR 0035): the rental guarantee v1 args, PDAs, instruction
//! builders and the account reader.

use anchor_lang::{
    prelude::Pubkey, solana_program::instruction::Instruction, AccountDeserialize,
    AccountSerialize, InstructionData, ToAccountMetas,
};
use litesvm::types::TransactionResult;
use mutav::{constants::*, state::Product, CreateProductArgs, LegRulesInput};
use solana_keypair::Keypair;
use solana_signer::Signer;

use super::Fixture;

const DAY: i64 = 86_400;

/// `Product`: `["product", id LE, version LE]`.
pub fn product_pda(product_id: u16, version: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[
            PRODUCT_SEED,
            &product_id.to_le_bytes(),
            &version.to_le_bytes(),
        ],
        &mutav::ID,
    )
    .0
}

/// The rental guarantee, product 1 version 1 (plan D10).
pub fn product_v1() -> CreateProductArgs {
    let mut category_rules = [0u8; 32];
    for c in [CAT_UNPAID_OBLIGATION, CAT_CHARGES, CAT_OTHER] {
        category_rules[c as usize] = RULE_ACCRUAL_WITHIN_LIABILITY;
    }
    for c in [CAT_DAMAGE, CAT_RECOVERY_COSTS] {
        category_rules[c as usize] = RULE_REQUIRES_RETURN;
    }
    let mut end_reason_rules = [0u8; 8];
    end_reason_rules[1] = END_DEFINED | END_RETURNS_ASSET;
    end_reason_rules[2] = END_DEFINED | END_BY_GUARANTOR_NOTICE;
    CreateProductArgs {
        product_id: 1,
        version: 1,
        kind: PRODUCT_KIND_RESIDENTIAL_LEASE,
        legs: [
            LegRulesInput {
                meaning: LEG_DEFAULT,
                category_mask: 0b1000_0110,
            },
            LegRulesInput {
                meaning: LEG_EXIT,
                category_mask: 0b1101_1110,
            },
            LegRulesInput::default(),
            LegRulesInput::default(),
        ],
        category_rules,
        adjust_enabled: 1,
        adjust_interval_secs: 365 * DAY,
        adjust_window_secs: 30 * DAY,
        adjust_delay_secs: 48 * 3_600,
        adjust_proposal_lifetime_secs: 30 * DAY,
        claims_tail_secs: 365 * DAY,
        payment_term_secs: 0,
        guarantor_notice_secs: 120 * DAY,
        terms_hash: [0; 32],
        end_reason_rules,
        ref_schema: REF_SCHEMA_V1,
    }
}

impl Fixture {
    /// `create_product(args)`, signed by `admin`, paid by the payer. Passes
    /// the previous version's PDA when `args.version > 1`.
    pub fn create_product_ix(&self, admin: &Pubkey, args: CreateProductArgs) -> Instruction {
        let previous = (args.version > 1).then(|| product_pda(args.product_id, args.version - 1));
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CreateProduct { args: args.clone() }.data(),
            mutav::accounts::CreateProduct {
                admin: *admin,
                payer: self.payer.pubkey(),
                protocol: self.pdas.protocol,
                product: product_pda(args.product_id, args.version),
                previous,
                system_program: anchor_lang::system_program::ID,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `create_product(args)` signed by the admin.
    pub fn create_product(&mut self, args: CreateProductArgs) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.create_product_ix(&admin.pubkey(), args);
        self.send(ix, &admin)
    }

    fn product_status_metas(
        &self,
        authority: &Pubkey,
        id: u16,
        version: u16,
    ) -> Vec<anchor_lang::prelude::AccountMeta> {
        mutav::accounts::SetProductStatus {
            authority: *authority,
            protocol: self.pdas.protocol,
            product: product_pda(id, version),
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None)
    }

    pub fn activate_product_ix(&self, authority: &Pubkey, id: u16, version: u16) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ActivateProduct {
                _product_id: id,
                _version: version,
            }
            .data(),
            self.product_status_metas(authority, id, version),
        )
    }

    pub fn retire_product_ix(&self, authority: &Pubkey, id: u16, version: u16) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::RetireProduct {
                _product_id: id,
                _version: version,
            }
            .data(),
            self.product_status_metas(authority, id, version),
        )
    }

    /// Backdates a draft's `created_at` by the config delay, so it may be
    /// activated now (audit #5 NEW-P2-2) without moving the clock.
    pub fn age_product(&mut self, id: u16, version: u16) {
        let addr = product_pda(id, version);
        let Some(acc) = self.svm.get_account(&addr) else {
            return;
        };
        let mut p = Product::try_deserialize(&mut acc.data.as_slice()).expect("decode product");
        let delay = self
            .protocol()
            .config_delay_secs
            .max(mutav::constants::MIN_CONFIG_DELAY_SECS);
        p.created_at = p
            .created_at
            .min(super::clock(&self.svm).unix_timestamp - delay);
        let mut data = Vec::new();
        p.try_serialize(&mut data).unwrap();
        self.write_raw(&addr, &data);
    }

    /// `activate_product(id, version)` signed by the admin, after
    /// `age_product` (the delay is tested with `activate_product_ix`).
    pub fn activate_product(&mut self, id: u16, version: u16) -> TransactionResult {
        self.age_product(id, version);
        let admin: Keypair = self.admin.insecure_clone();
        let ix = self.activate_product_ix(&admin.pubkey(), id, version);
        self.send(ix, &admin)
    }

    pub fn product(&self, id: u16, version: u16) -> Product {
        let acc = self
            .svm
            .get_account(&product_pda(id, version))
            .expect("product");
        Product::try_deserialize(&mut acc.data.as_slice()).expect("decode product")
    }
}
