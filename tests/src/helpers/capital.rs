//! Investor capital (spec §3.8, §3.10, §5.5, §5.8): the allowlist Merkle tree,
//! investors, PDAs, instruction builders, account readers and the queue
//! invariants (spec §4, 4–5 and 8–11).

use anchor_lang::{
    prelude::{AccountMeta, Pubkey},
    solana_program::instruction::Instruction,
    AccountDeserialize, InstructionData, ToAccountMetas,
};
use litesvm::types::TransactionResult;
use mutav::{
    allowlist,
    constants::*,
    state::{DepositRequest, RedeemRequest},
};
use solana_keypair::Keypair;
use solana_signer::Signer;

use super::{Fixture, ANY_NAV, TOKEN_PROGRAM};

const ATA_PROGRAM: Pubkey = anchor_spl::associated_token::ID;
const SYSTEM_PROGRAM: Pubkey = anchor_lang::solana_program::system_program::ID;

/// The associated token account of `owner` for `mint` under `token_program`.
pub fn ata(owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    anchor_spl::associated_token::get_associated_token_address_with_program_id(
        owner,
        mint,
        token_program,
    )
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &mutav::ID).0
}

/// `DepositRequest`: `["deposit", config, seq]`.
pub fn deposit_pda(config: &Pubkey, seq: u64) -> Pubkey {
    pda(&[DEPOSIT_SEED, config.as_ref(), &seq.to_le_bytes()])
}

/// `RedeemRequest`: `["redeem", config, seq]`.
pub fn redeem_pda(config: &Pubkey, seq: u64) -> Pubkey {
    pda(&[REDEEM_SEED, config.as_ref(), &seq.to_le_bytes()])
}

/// A Merkle tree over wallets, with the program's encoding
/// (`mutav::allowlist`): levels are built pairwise, an odd node is carried up.
pub struct Allowlist {
    pub wallets: Vec<Pubkey>,
    levels: Vec<Vec<[u8; 32]>>,
}

impl Allowlist {
    pub fn new(wallets: &[Pubkey]) -> Self {
        assert!(!wallets.is_empty());
        let mut levels = vec![wallets.iter().map(allowlist::leaf).collect::<Vec<_>>()];
        while levels.last().unwrap().len() > 1 {
            let prev = levels.last().unwrap();
            let next = prev
                .chunks(2)
                .map(|p| {
                    if p.len() == 2 {
                        allowlist::node(&p[0], &p[1])
                    } else {
                        p[0]
                    }
                })
                .collect();
            levels.push(next);
        }
        Self {
            wallets: wallets.to_vec(),
            levels,
        }
    }

    pub fn root(&self) -> [u8; 32] {
        self.levels.last().unwrap()[0]
    }

    /// The proof of `wallet`; empty for a wallet not in the tree.
    pub fn proof(&self, wallet: &Pubkey) -> Vec<[u8; 32]> {
        let Some(mut i) = self.wallets.iter().position(|w| w == wallet) else {
            return vec![];
        };
        let mut out = vec![];
        for level in &self.levels[..self.levels.len() - 1] {
            let sib = i ^ 1;
            if sib < level.len() {
                out.push(level[sib]);
            }
            i /= 2;
        }
        out
    }
}

/// An investor wallet with its BRS and share associated token accounts.
pub struct Investor {
    pub key: Keypair,
    pub brs: Pubkey,
    pub shares: Pubkey,
}

impl Investor {
    pub fn pubkey(&self) -> Pubkey {
        self.key.pubkey()
    }
}

impl Fixture {
    /// Sets the allowlist root (admin) to a tree over `wallets`.
    pub fn allowlist(&mut self, wallets: &[Pubkey]) -> Allowlist {
        let tree = Allowlist::new(wallets);
        let admin = self.admin.insecure_clone();
        let ix = self.set_allowlist_root_ix(&admin.pubkey(), tree.root());
        self.send(ix, &admin).expect("set_allowlist_root");
        tree
    }

    /// A funded wallet (SOL for rent) holding `brs` BRS, with an empty share
    /// account.
    pub fn investor_with(&mut self, key: Keypair, brs: u64) -> Investor {
        self.svm
            .airdrop(&key.pubkey(), 10_000_000_000)
            .expect("airdrop");
        let (mint, tp, share_mint) = (self.reserve_mint, self.token_program, self.pdas.share_mint);
        let brs_acc = self.create_ata(&key.pubkey(), &mint, &tp);
        if brs > 0 {
            self.mint_brs(&brs_acc, brs);
        }
        let shares = self.create_ata(&key.pubkey(), &share_mint, &TOKEN_PROGRAM);
        Investor {
            key,
            brs: brs_acc,
            shares,
        }
    }

    pub fn investor(&mut self, brs: u64) -> Investor {
        self.investor_with(Keypair::new(), brs)
    }

    /// Creates the associated token account of `owner` for `mint`.
    pub fn create_ata(&mut self, owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
        use anchor_spl::associated_token::spl_associated_token_account::instruction::create_associated_token_account_idempotent;
        let payer = self.payer.insecure_clone();
        let ix =
            create_associated_token_account_idempotent(&payer.pubkey(), owner, mint, token_program);
        self.send(ix, &payer).expect("create ATA");
        ata(owner, mint, token_program)
    }

    /// Sends `ix` signed (and paid) by the investor alone.
    pub fn send_as(&mut self, ix: Instruction, signer: &Keypair) -> TransactionResult {
        super::send_ix(&mut self.svm, ix, &[signer])
    }

    fn capital_ix(&self, data: Vec<u8>, metas: Vec<AccountMeta>) -> Instruction {
        Instruction::new_with_bytes(mutav::ID, &data, metas)
    }

    /// `request_deposit` with no price limit and a Merkle proof.
    pub fn request_deposit_ix(
        &self,
        owner: &Pubkey,
        source: &Pubkey,
        assets: u64,
        proof: Vec<[u8; 32]>,
    ) -> Instruction {
        self.request_deposit_limit_ix(owner, source, assets, 0, proof)
    }

    pub fn request_deposit_limit_ix(
        &self,
        owner: &Pubkey,
        source: &Pubkey,
        assets: u64,
        min_shares_out: u64,
        proof: Vec<[u8; 32]>,
    ) -> Instruction {
        let config = self.pdas.config;
        let seq = self.state().next_deposit_seq;
        self.capital_ix(
            mutav::instruction::RequestDeposit {
                assets,
                min_shares_out,
                eligibility: mutav::Eligibility::Merkle { proof },
            }
            .data(),
            mutav::accounts::RequestDeposit {
                owner: *owner,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                deposit_request: deposit_pda(&config, seq),
                source: *source,
                pending_deposits: self.pdas.pending_deposits,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `cancel_deposit` signed by `signer` (the owner or the admin), refunding
    /// `owner` into `destination` (normally the owner's BRS ATA).
    pub fn cancel_deposit_ix(
        &self,
        signer: &Pubkey,
        owner: &Pubkey,
        seq: u64,
        destination: &Pubkey,
    ) -> Instruction {
        let config = self.pdas.config;
        self.capital_ix(
            mutav::instruction::CancelDeposit {}.data(),
            mutav::accounts::CancelDeposit {
                signer: *signer,
                owner: *owner,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                deposit_request: deposit_pda(&config, seq),
                destination: *destination,
                pending_deposits: self.pdas.pending_deposits,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                associated_token_program: ATA_PROGRAM,
                system_program: SYSTEM_PROGRAM,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `owner`'s BRS associated token account.
    pub fn brs_ata(&self, owner: &Pubkey) -> Pubkey {
        ata(owner, &self.reserve_mint, &self.token_program)
    }

    /// `owner`'s share associated token account.
    pub fn share_ata(&self, owner: &Pubkey) -> Pubkey {
        ata(owner, &self.pdas.share_mint, &TOKEN_PROGRAM)
    }

    /// `fulfil_deposits` with any NAV accepted, and the request PDAs of
    /// `seqs` as remaining accounts.
    pub fn fulfil_deposits_ix(&self, signer: &Pubkey, count: u8, seqs: &[u64]) -> Instruction {
        self.fulfil_deposits_bounded_ix(signer, count, ANY_NAV, seqs)
    }

    pub fn fulfil_deposits_bounded_ix(
        &self,
        signer: &Pubkey,
        count: u8,
        nav_bounds: mutav::NavBounds,
        seqs: &[u64],
    ) -> Instruction {
        let config = self.pdas.config;
        let mut metas = mutav::accounts::FulfilDeposits {
            admin: *signer,
            protocol: self.pdas.protocol,
            reserve_config: config,
            state: self.pdas.state,
            pending_deposits: self.pdas.pending_deposits,
            reserve: self.pdas.reserve,
            vault_authority: self.pdas.authority,
            reserve_mint: self.reserve_mint,
            token_program: self.token_program,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        metas.extend(
            seqs.iter()
                .map(|s| AccountMeta::new(deposit_pda(&config, *s), false)),
        );
        self.capital_ix(
            mutav::instruction::FulfilDeposits { count, nav_bounds }.data(),
            metas,
        )
    }

    pub fn claim_shares_ix(&self, owner: &Pubkey, seq: u64, owner_shares: &Pubkey) -> Instruction {
        let config = self.pdas.config;
        self.capital_ix(
            mutav::instruction::ClaimShares {}.data(),
            mutav::accounts::ClaimShares {
                owner: *owner,
                reserve_config: config,
                state: self.pdas.state,
                deposit_request: deposit_pda(&config, seq),
                share_mint: self.pdas.share_mint,
                owner_shares: *owner_shares,
                vault_authority: self.pdas.authority,
                share_token_program: TOKEN_PROGRAM,
                associated_token_program: ATA_PROGRAM,
                system_program: SYSTEM_PROGRAM,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `request_redeem` with no price limit and a Merkle proof.
    pub fn request_redeem_ix(
        &self,
        owner: &Pubkey,
        owner_shares: &Pubkey,
        shares: u64,
        proof: Vec<[u8; 32]>,
    ) -> Instruction {
        self.request_redeem_limit_ix(owner, owner_shares, shares, 0, proof)
    }

    pub fn request_redeem_limit_ix(
        &self,
        owner: &Pubkey,
        owner_shares: &Pubkey,
        shares: u64,
        min_assets_out: u64,
        proof: Vec<[u8; 32]>,
    ) -> Instruction {
        let config = self.pdas.config;
        let seq = self.state().next_redeem_seq;
        self.capital_ix(
            mutav::instruction::RequestRedeem {
                shares,
                min_assets_out,
                eligibility: mutav::Eligibility::Merkle { proof },
            }
            .data(),
            mutav::accounts::RequestRedeem {
                owner: *owner,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                redeem_request: redeem_pda(&config, seq),
                owner_shares: *owner_shares,
                pending_redemptions: self.pdas.pending_redemptions,
                share_mint: self.pdas.share_mint,
                share_token_program: TOKEN_PROGRAM,
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `cancel_redeem` signed by `signer` (the owner or the admin), returning
    /// the shares into `owner_shares` (normally the owner's share ATA).
    pub fn cancel_redeem_ix(
        &self,
        signer: &Pubkey,
        owner: &Pubkey,
        seq: u64,
        owner_shares: &Pubkey,
    ) -> Instruction {
        let config = self.pdas.config;
        self.capital_ix(
            mutav::instruction::CancelRedeem {}.data(),
            mutav::accounts::CancelRedeem {
                signer: *signer,
                owner: *owner,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                redeem_request: redeem_pda(&config, seq),
                owner_shares: *owner_shares,
                pending_redemptions: self.pdas.pending_redemptions,
                vault_authority: self.pdas.authority,
                share_mint: self.pdas.share_mint,
                share_token_program: TOKEN_PROGRAM,
                associated_token_program: ATA_PROGRAM,
                system_program: SYSTEM_PROGRAM,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `fulfil_redeems` with any NAV accepted, and the request PDAs of `seqs`
    /// as remaining accounts.
    pub fn fulfil_redeems_ix(
        &self,
        signer: &Pubkey,
        count: u8,
        max_assets: u64,
        seqs: &[u64],
    ) -> Instruction {
        self.fulfil_redeems_bounded_ix(signer, count, max_assets, ANY_NAV, seqs)
    }

    pub fn fulfil_redeems_bounded_ix(
        &self,
        signer: &Pubkey,
        count: u8,
        max_assets: u64,
        nav_bounds: mutav::NavBounds,
        seqs: &[u64],
    ) -> Instruction {
        let config = self.pdas.config;
        let mut metas = mutav::accounts::FulfilRedeems {
            admin: *signer,
            protocol: self.pdas.protocol,
            reserve_config: config,
            state: self.pdas.state,
            reserve: self.pdas.reserve,
            claims: self.pdas.claims,
            pending_redemptions: self.pdas.pending_redemptions,
            share_mint: self.pdas.share_mint,
            vault_authority: self.pdas.authority,
            reserve_mint: self.reserve_mint,
            token_program: self.token_program,
            share_token_program: TOKEN_PROGRAM,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        metas.extend(
            seqs.iter()
                .map(|s| AccountMeta::new(redeem_pda(&config, *s), false)),
        );
        self.capital_ix(
            mutav::instruction::FulfilRedeems {
                count,
                max_assets,
                nav_bounds,
            }
            .data(),
            metas,
        )
    }

    pub fn claim_assets_ix(&self, owner: &Pubkey, seq: u64, destination: &Pubkey) -> Instruction {
        let config = self.pdas.config;
        self.capital_ix(
            mutav::instruction::ClaimAssets {}.data(),
            mutav::accounts::ClaimAssets {
                owner: *owner,
                reserve_config: config,
                state: self.pdas.state,
                redeem_request: redeem_pda(&config, seq),
                destination: *destination,
                claims: self.pdas.claims,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                associated_token_program: ATA_PROGRAM,
                system_program: SYSTEM_PROGRAM,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `advance_queue_head(queue, max)` with the PDAs of `seqs` of that
    /// queue as remaining accounts.
    pub fn advance_queue_head_ix(&self, queue: u8, max: u8, seqs: &[u64]) -> Instruction {
        let config = self.pdas.config;
        let mut metas = mutav::accounts::AdvanceQueueHead {
            reserve_config: config,
            state: self.pdas.state,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        metas.extend(seqs.iter().map(|s| {
            let pda = if queue == QUEUE_DEPOSIT {
                deposit_pda(&config, *s)
            } else {
                redeem_pda(&config, *s)
            };
            AccountMeta::new_readonly(pda, false)
        }));
        self.capital_ix(
            mutav::instruction::AdvanceQueueHead { queue, max }.data(),
            metas,
        )
    }

    /// One transaction that advances the redeem queue over `redeem_seqs` and
    /// the deposit queue over `deposit_seqs`, each with `max`; a queue with
    /// no seqs is left out.
    pub fn advance_queue_heads_ixs(
        &self,
        max: u8,
        redeem_seqs: &[u64],
        deposit_seqs: &[u64],
    ) -> Vec<Instruction> {
        let mut out = vec![];
        if !redeem_seqs.is_empty() {
            out.push(self.advance_queue_head_ix(QUEUE_REDEEM, max, redeem_seqs));
        }
        if !deposit_seqs.is_empty() {
            out.push(self.advance_queue_head_ix(QUEUE_DEPOSIT, max, deposit_seqs));
        }
        out
    }

    // -- one-call flows ------------------------------------------------------

    /// `request_deposit` by `inv` with its proof from `list`. Returns the seq.
    pub fn request_deposit(
        &mut self,
        inv: &Investor,
        list: &Allowlist,
        assets: u64,
    ) -> (TransactionResult, u64) {
        let seq = self.state().next_deposit_seq;
        let ix =
            self.request_deposit_ix(&inv.pubkey(), &inv.brs, assets, list.proof(&inv.pubkey()));
        (self.send_as(ix, &inv.key), seq)
    }

    /// `fulfil_deposits` by the admin over `seqs`.
    pub fn fulfil_deposits(&mut self, count: u8, seqs: &[u64]) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.fulfil_deposits_ix(&admin.pubkey(), count, seqs);
        self.send(ix, &admin)
    }

    pub fn claim_shares(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let ix = self.claim_shares_ix(&inv.pubkey(), seq, &inv.shares);
        self.send_as(ix, &inv.key)
    }

    pub fn cancel_deposit(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let ix = self.cancel_deposit_ix(&inv.pubkey(), &inv.pubkey(), seq, &inv.brs);
        self.send_as(ix, &inv.key)
    }

    /// `cancel_deposit` of `inv`'s request, signed by the admin.
    pub fn admin_cancel_deposit(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.cancel_deposit_ix(&admin.pubkey(), &inv.pubkey(), seq, &inv.brs);
        self.send(ix, &admin)
    }

    /// Request, fulfil and claim a deposit of `assets`. Returns the shares.
    pub fn deposit(&mut self, inv: &Investor, list: &Allowlist, assets: u64) -> u64 {
        let (res, seq) = self.request_deposit(inv, list, assets);
        res.expect("request_deposit");
        let head = self.state().deposit_head;
        let seqs: Vec<u64> = (head..=seq).collect();
        self.fulfil_deposits(seqs.len() as u8, &seqs)
            .expect("fulfil_deposits");
        let shares = self.deposit_request(seq).expect("request").shares_out;
        self.claim_shares(inv, seq).expect("claim_shares");
        shares
    }

    /// `request_redeem` by `inv` with its proof from `list`. Returns the seq.
    pub fn request_redeem(
        &mut self,
        inv: &Investor,
        list: &Allowlist,
        shares: u64,
    ) -> (TransactionResult, u64) {
        let seq = self.state().next_redeem_seq;
        let ix = self.request_redeem_ix(
            &inv.pubkey(),
            &inv.shares,
            shares,
            list.proof(&inv.pubkey()),
        );
        (self.send_as(ix, &inv.key), seq)
    }

    /// `fulfil_redeems` by the admin over `seqs`.
    pub fn fulfil_redeems(
        &mut self,
        count: u8,
        max_assets: u64,
        seqs: &[u64],
    ) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.fulfil_redeems_ix(&admin.pubkey(), count, max_assets, seqs);
        self.send(ix, &admin)
    }

    pub fn cancel_redeem(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let ix = self.cancel_redeem_ix(&inv.pubkey(), &inv.pubkey(), seq, &inv.shares);
        self.send_as(ix, &inv.key)
    }

    /// `cancel_redeem` of `inv`'s request, signed by the admin.
    pub fn admin_cancel_redeem(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.cancel_redeem_ix(&admin.pubkey(), &inv.pubkey(), seq, &inv.shares);
        self.send(ix, &admin)
    }

    pub fn claim_assets(&mut self, inv: &Investor, seq: u64) -> TransactionResult {
        let ix = self.claim_assets_ix(&inv.pubkey(), seq, &inv.brs);
        self.send_as(ix, &inv.key)
    }

    /// Advances both queues in one transaction (see
    /// `advance_queue_heads_ixs`).
    pub fn advance_queue_heads(
        &mut self,
        max: u8,
        redeem_seqs: &[u64],
        deposit_seqs: &[u64],
    ) -> TransactionResult {
        let ixs = self.advance_queue_heads_ixs(max, redeem_seqs, deposit_seqs);
        let payer = self.payer.insecure_clone();
        super::send_ixs(&mut self.svm, &ixs, &[&payer])
    }

    /// `advance_queue_head(queue, max)` sent by the payer.
    pub fn advance_queue_head(&mut self, queue: u8, max: u8, seqs: &[u64]) -> TransactionResult {
        let ix = self.advance_queue_head_ix(queue, max, seqs);
        let payer = self.payer.insecure_clone();
        self.send(ix, &payer)
    }

    // -- readers -------------------------------------------------------------

    pub fn deposit_request(&self, seq: u64) -> Option<DepositRequest> {
        let acc = self.svm.get_account(&deposit_pda(&self.pdas.config, seq))?;
        if acc.data.is_empty() {
            return None;
        }
        Some(DepositRequest::try_deserialize(&mut acc.data.as_slice()).expect("decode deposit"))
    }

    pub fn redeem_request(&self, seq: u64) -> Option<RedeemRequest> {
        let acc = self.svm.get_account(&redeem_pda(&self.pdas.config, seq))?;
        if acc.data.is_empty() {
            return None;
        }
        Some(RedeemRequest::try_deserialize(&mut acc.data.as_slice()).expect("decode redeem"))
    }

    /// Serializes `r` over the redeem request of its seq.
    pub fn write_redeem_request(&mut self, r: &RedeemRequest) {
        use anchor_lang::Discriminator;
        let mut data = RedeemRequest::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(r, &mut data).unwrap();
        let addr = redeem_pda(&self.pdas.config, r.seq);
        self.write_raw(&addr, &data);
    }

    /// Serializes `r` over the deposit request of its seq.
    pub fn write_deposit_request(&mut self, r: &DepositRequest) {
        use anchor_lang::Discriminator;
        let mut data = DepositRequest::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(r, &mut data).unwrap();
        let addr = deposit_pda(&self.pdas.config, r.seq);
        self.write_raw(&addr, &data);
    }

    /// Asserts the capital invariants of spec §4 over every request ever
    /// created: 4 (token balances cover the tracked amounts), 5 (shares
    /// outstanding), 8 and 9 (redemption queue).
    pub fn assert_capital_invariants(&self, at: &str) {
        let s = self.state();
        let mut unclaimed_shares = 0u64;
        let mut pending_assets = 0u64;
        for seq in 0..s.next_deposit_seq {
            if let Some(r) = self.deposit_request(seq) {
                if r.status == DEPOSIT_FULFILLED {
                    unclaimed_shares += r.shares_out;
                } else {
                    pending_assets += r.assets;
                }
            }
        }
        let (mut remaining, mut claimable) = (0u64, 0u64);
        for seq in 0..s.next_redeem_seq {
            if let Some(r) = self.redeem_request(seq) {
                remaining += r.shares_remaining();
                // A parked request (ADR 0030) still escrows all its shares.
                if r.status == REDEEM_PENDING || r.status == REDEEM_CANCELLED {
                    assert_eq!(
                        (r.assets_out, r.shares_filled),
                        (0, 0),
                        "{at}: pending or parked seq {seq}"
                    );
                } else {
                    assert_eq!(r.shares_filled, r.shares, "{at}: filled seq {seq}");
                    claimable += r.assets_out;
                }
            }
        }
        assert_eq!(
            pending_assets, s.pending_deposits_total,
            "{at}: pending deposits"
        );
        assert_eq!(remaining, s.pending_redeem_shares, "{at}: invariant 8");
        assert_eq!(claimable, s.claimable_assets_total, "{at}: invariant 9");
        assert_eq!(
            self.share_supply() + unclaimed_shares,
            s.shares_outstanding,
            "{at}: invariant 5"
        );
        assert!(
            self.balance(&self.pdas.reserve) >= s.brs_balance,
            "{at}: inv 4 reserve"
        );
        assert!(
            self.balance(&self.pdas.pending_deposits) >= s.pending_deposits_total,
            "{at}: inv 4 pending_deposits"
        );
        assert!(
            self.balance(&self.pdas.claims) >= s.claimable_assets_total,
            "{at}: inv 4 claims"
        );
        assert!(
            self.balance(&self.pdas.pending_redemptions) >= s.pending_redeem_shares,
            "{at}: inv 4 pending_redemptions"
        );
    }
}

impl Fixture {
    /// Capital instructions for the pilot list, each valid in this order
    /// after `book_instructions`: request two deposits, cancel one, fulfil,
    /// claim the shares, request two redemptions, cancel one, fulfil, claim
    /// the assets, crank the heads, refresh. Building the list allowlists a fresh
    /// investor (by injecting the root) and, if the reserve holds BRS but no
    /// shares (funding injected by `book_instructions`), injects shares at
    /// NAV 1.0 so the deposit buys a normal amount.
    pub fn capital_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let s = self.state();
        if s.shares_outstanding == 0 && s.brs_balance > 0 {
            self.inject_shares(s.brs_balance);
        }
        let inv = self.investor(10_000 * super::BRL);
        let tree = Allowlist::new(&[inv.pubkey()]);
        let mut c = self.config();
        c.investor_allowlist_root = tree.root();
        self.write_config(&c);

        let s = self.state();
        let (d0, r0) = (s.next_deposit_seq, s.next_redeem_seq);
        let (d1, r1) = (d0 + 1, r0 + 1);
        let owner = inv.pubkey();
        let proof = tree.proof(&owner);
        let admin = self.admin.pubkey();
        let k = || inv.key.insecure_clone();

        let deposit = self.request_deposit_ix(&owner, &inv.brs, 3_000 * super::BRL, proof.clone());
        let mut deposit2 = deposit.clone();
        // The builders read `next_*_seq` now; the second request takes the
        // next seq.
        let config = self.pdas.config;
        // The request account, wherever the context puts it.
        let at = |ix: &Instruction, addr: Pubkey| {
            ix.accounts
                .iter()
                .position(|m| m.pubkey == addr)
                .expect("request account")
        };
        let i = at(&deposit, deposit_pda(&config, d0));
        deposit2.accounts[i].pubkey = deposit_pda(&config, d1);
        deposit2.data = mutav::instruction::RequestDeposit {
            assets: 1_000 * super::BRL,
            min_shares_out: 0,
            eligibility: mutav::Eligibility::Merkle {
                proof: proof.clone(),
            },
        }
        .data();
        let redeem = self.request_redeem_ix(&owner, &inv.shares, 1_100 * super::BRL, proof);
        let mut redeem2 = redeem.clone();
        let i = at(&redeem, redeem_pda(&config, r0));
        redeem2.accounts[i].pubkey = redeem_pda(&config, r1);

        vec![
            ("request_deposit", deposit, k()),
            ("request_deposit", deposit2, k()),
            (
                "cancel_deposit",
                self.cancel_deposit_ix(&owner, &owner, d1, &inv.brs),
                k(),
            ),
            (
                "fulfil_deposits",
                self.fulfil_deposits_ix(&admin, 2, &[d0, d1]),
                self.admin.insecure_clone(),
            ),
            (
                "claim_shares",
                self.claim_shares_ix(&owner, d0, &inv.shares),
                k(),
            ),
            ("request_redeem", redeem, k()),
            ("request_redeem", redeem2, k()),
            (
                "cancel_redeem",
                self.cancel_redeem_ix(&owner, &owner, r1, &inv.shares),
                k(),
            ),
            (
                "fulfil_redeems",
                self.fulfil_redeems_ix(&admin, 2, u64::MAX, &[r0, r1]),
                self.admin.insecure_clone(),
            ),
            (
                "claim_assets",
                self.claim_assets_ix(&owner, r0, &inv.brs),
                k(),
            ),
            (
                "advance_queue_head",
                self.advance_queue_head_ix(QUEUE_REDEEM, 4, &[r0, r1]),
                self.payer.insecure_clone(),
            ),
            (
                "advance_queue_head",
                self.advance_queue_head_ix(QUEUE_DEPOSIT, 4, &[d0, d1]),
                self.payer.insecure_clone(),
            ),
            ("refresh", self.refresh_ix(), self.payer.insecure_clone()),
        ]
    }
}

impl Fixture {
    /// `refresh` (spec §5.8). It takes no remaining accounts.
    pub fn refresh_ix(&self) -> Instruction {
        let metas = mutav::accounts::Refresh {
            protocol: self.pdas.protocol,
            reserve_config: self.pdas.config,
            state: self.pdas.state,
            reserve: self.pdas.reserve,
            pending_deposits: self.pdas.pending_deposits,
            pending_redemptions: self.pdas.pending_redemptions,
            claims: self.pdas.claims,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        Instruction::new_with_bytes(mutav::ID, &mutav::instruction::Refresh {}.data(), metas)
    }

    /// `clear_fulfil_halt` (spec §5.1; ADR 0015) signed by `signer`, any NAV
    /// accepted.
    pub fn clear_fulfil_halt_ix(&self, signer: &Pubkey) -> Instruction {
        self.clear_fulfil_halt_bounded_ix(signer, ANY_NAV)
    }

    pub fn clear_fulfil_halt_bounded_ix(
        &self,
        signer: &Pubkey,
        nav_bounds: mutav::NavBounds,
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ClearFulfilHalt { nav_bounds }.data(),
            mutav::accounts::ClearFulfilHalt {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                reserve: self.pdas.reserve,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `clear_fulfil_halt` signed by the admin.
    pub fn clear_fulfil_halt(&mut self) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.clear_fulfil_halt_ix(&admin.pubkey());
        self.send(ix, &admin)
    }

    /// `refresh` sent by a fresh, unrelated signer (it is permissionless).
    pub fn refresh(&mut self) -> TransactionResult {
        let anyone = Keypair::new();
        self.svm
            .airdrop(&anyone.pubkey(), 1_000_000_000)
            .expect("airdrop");
        let ix = self.refresh_ix();
        super::send_ix(&mut self.svm, ix, &[&anyone])
    }
}
