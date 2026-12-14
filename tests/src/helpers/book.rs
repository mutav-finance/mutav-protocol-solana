//! The guarantee book (spec §3.4–§3.7, §5.2–§5.4): PDAs, instruction
//! builders, account readers and state injection for the operator
//! instructions.

use anchor_lang::{
    prelude::Pubkey, solana_program::instruction::Instruction, AccountDeserialize, InstructionData,
    ToAccountMetas,
};
use litesvm::types::TransactionResult;
use litesvm_token::MintTo;
use mutav::{
    constants::*,
    hashing::agency_key,
    state::{AgencyBook, ClaimFiling, Guarantee, IncomeReceipt, PendingAdjustment},
    AdjustCoverArgs, RegisterGuaranteeArgs,
};
use solana_keypair::Keypair;
use solana_signer::Signer;

use super::{Fixture, BRL};

/// A fresh 32-byte reference (guarantee id, agency id, hash).
pub fn unique_hash() -> [u8; 32] {
    Pubkey::new_unique().to_bytes()
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &mutav::ID).0
}

/// `AgencyBook`: `["book", reserve_config, agency_key]`.
pub fn book_pda(config: &Pubkey, k: &[u8; 16]) -> Pubkey {
    pda(&[BOOK_SEED, config.as_ref(), k])
}

/// `PendingAdjustment`: `["adjustment", guarantee]` of the record `(k, s)`.
pub fn adjustment_pda(config: &Pubkey, k: &[u8; 16], s: u32) -> Pubkey {
    pda(&[ADJUSTMENT_SEED, record_pda(config, k, s).as_ref()])
}

/// `Guarantee`: `["guarantee", reserve_config, agency_key, agency_seq LE]`.
pub fn record_pda(config: &Pubkey, k: &[u8; 16], s: u32) -> Pubkey {
    pda(&[GUARANTEE_SEED, config.as_ref(), k, &s.to_le_bytes()])
}

/// A fresh, non-zero 16-byte agency key.
pub fn unique_agency_key() -> [u8; 16] {
    agency_key(&unique_hash())
}

/// The fee's `IncomeReceipt`: `["fee", config, invoice_ref_hash]`.
pub fn fee_receipt_pda(config: &Pubkey, invoice_ref_hash: &[u8; 32]) -> Pubkey {
    pda(&[FEE_SEED, config.as_ref(), invoice_ref_hash])
}

/// `ClaimFiling`: `["filing", reserve_config, agency_key, agency_seq LE,
/// notice_ref_hash]`.
pub fn filing_pda(config: &Pubkey, k: &[u8; 16], s: u32, notice_ref_hash: &[u8; 32]) -> Pubkey {
    pda(&[
        FILING_SEED,
        config.as_ref(),
        k,
        &s.to_le_bytes(),
        notice_ref_hash,
    ])
}

/// One claim: the guarantee record `(k, s)`, leg, category, amount, notice
/// and the event-only fields.
#[derive(Clone, Copy, Debug)]
pub struct Claim {
    pub k: [u8; 16],
    pub s: u32,
    pub leg: u8,
    pub category: u8,
    pub amount: u64,
    pub notice: [u8; 32],
    pub accrued_until_ts: u32,
    pub debt_calc_hash: [u8; 32],
}

impl Claim {
    /// A default-leg, unpaid-obligation claim on the record `(k, s)` with a
    /// fresh notice.
    pub fn at(k: [u8; 16], s: u32, amount: u64) -> Self {
        Self {
            k,
            s,
            leg: LEG_DEFAULT,
            category: CAT_UNPAID_OBLIGATION,
            amount,
            notice: unique_hash(),
            accrued_until_ts: 1,
            debt_calc_hash: [0x5d; 32],
        }
    }

    /// A default-leg claim on the registered guarantee `g`.
    pub fn on(g: &GuaranteeArgs, amount: u64) -> Self {
        Self::at(g.k, g.seq(), amount)
    }

    pub fn leg(mut self, leg: u8) -> Self {
        self.leg = leg;
        self
    }

    pub fn category(mut self, category: u8) -> Self {
        self.category = category;
        self
    }

    pub fn amount(mut self, amount: u64) -> Self {
        self.amount = amount;
        self
    }

    pub fn accrued_until(mut self, ts: u32) -> Self {
        self.accrued_until_ts = ts;
        self
    }

    pub fn args(&self) -> mutav::FileClaimArgs {
        mutav::FileClaimArgs {
            agency_key: self.k,
            agency_seq: self.s,
            leg: self.leg,
            category: self.category,
            amount: self.amount,
            notice_ref_hash: self.notice,
            accrued_until_ts: self.accrued_until_ts,
            request_complete_ts: self.accrued_until_ts,
            debt_calc_hash: self.debt_calc_hash,
        }
    }
}

/// Accounts of `contribute_fees` that tests vary.
#[derive(Clone, Copy, Debug)]
pub struct FeeAccounts {
    pub operator: Pubkey,
    pub source: Pubkey,
    pub reserve: Pubkey,
    pub treasury: Pubkey,
    pub reserve_mint: Pubkey,
    pub token_program: Pubkey,
}

/// A guarantee in the pilot's shape (a default and an exit leg, a 32-byte id
/// per lease and agency), registered as product 1 v1 under
/// `agency_key(agency_id)`. `s` is its `agency_seq`, set by
/// `Fixture::registered` (`u32::MAX` until then).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuaranteeArgs {
    pub id: [u8; 32],
    pub agency_id: [u8; 32],
    pub refs_hash: [u8; 32],
    pub default_cover: u64,
    pub exit_cover: u64,
    pub k: [u8; 16],
    pub s: u32,
}

impl GuaranteeArgs {
    /// The layout `register_guarantee` args for this guarantee at `seq`.
    pub fn layout(&self, seq: u32) -> RegisterGuaranteeArgs {
        RegisterGuaranteeArgs {
            agency_key: self.k,
            agency_seq: seq,
            guarantee_id: self.id,
            product_id: 1,
            product_version: 1,
            risk_band: 0,
            refs_root: self.refs_hash,
            covers: [self.default_cover, self.exit_cover, 0, 0],
        }
    }

    /// Its `agency_seq`; panics if it was not registered through
    /// `Fixture::registered`.
    pub fn seq(&self) -> u32 {
        assert_ne!(self.s, u32::MAX, "register through Fixture::registered");
        self.s
    }

    /// Its record address `(agency_key, agency_seq)`.
    pub fn key(&self) -> ([u8; 16], u32) {
        (self.k, self.seq())
    }
}

/// Layout registration args: product 1 v1, band 0, fresh id and refs root.
pub fn layout_args(k: [u8; 16], seq: u32, covers: [u64; MAX_LEGS]) -> RegisterGuaranteeArgs {
    RegisterGuaranteeArgs {
        agency_key: k,
        agency_seq: seq,
        guarantee_id: unique_hash(),
        product_id: 1,
        product_version: 1,
        risk_band: 0,
        refs_root: unique_hash(),
        covers,
    }
}

/// Pilot-shaped args with fresh `id` and `refs_hash`.
pub fn guarantee_args(agency_id: [u8; 32], default_cover: u64, exit_cover: u64) -> GuaranteeArgs {
    GuaranteeArgs {
        id: unique_hash(),
        agency_id,
        refs_hash: unique_hash(),
        default_cover,
        exit_cover,
        k: agency_key(&agency_id),
        s: u32::MAX,
    }
}

impl Fixture {
    /// Credits `amount` BRS to the reserve as a filled deposit at par would:
    /// mints it into the `reserve` token account, adds it to `brs_balance`
    /// and `deposited_assets_total`, and injects as many shares (invariants
    /// 4 and 5 hold). At par, a reserve at NAV 1.0 stays there, so the
    /// NAV-move guard (ADR 0038 d4) sees no move from the funding.
    pub fn fund_reserve(&mut self, amount: u64) {
        self.fund_reserve_brs(amount);
        let mut s = self.state();
        s.deposited_assets_total += amount;
        s.minted_shares_total += amount;
        self.write_state(&s);
        self.inject_shares(amount);
    }

    /// `fund_reserve` up to a `brs_balance` of `total`: on a fresh reserve,
    /// `total` with the locked minimum included (ADR 0038 d1), so capacity
    /// edges stay where a test puts them.
    pub fn fund_reserve_to(&mut self, total: u64) {
        let have = self.state().brs_balance;
        self.fund_reserve(total - have);
    }

    /// Credits `amount` BRS to the reserve with no shares: the token
    /// account and `brs_balance` only. NAV per share rises.
    pub fn fund_reserve_brs(&mut self, amount: u64) {
        let payer = self.payer.insecure_clone();
        let (mint, reserve) = (self.reserve_mint, self.pdas.reserve);
        MintTo::new(&mut self.svm, &payer, &mint, &reserve, amount)
            .token_program_id(&self.token_program.clone())
            .send()
            .expect("mint BRS into reserve");
        let mut s = self.state();
        s.brs_balance += amount;
        self.write_state(&s);
    }

    /// Mints `amount` BRS into any token account (the test holds the mint
    /// authority).
    pub fn mint_brs(&mut self, to: &Pubkey, amount: u64) {
        let payer = self.payer.insecure_clone();
        let mint = self.reserve_mint;
        MintTo::new(&mut self.svm, &payer, &mint, to, amount)
            .token_program_id(&self.token_program.clone())
            .send()
            .expect("mint BRS");
    }

    /// A BRS token account owned by the operator holding `amount`: guarantee
    /// fees reach it via PIX → BRS off-chain (spec §5.3).
    pub fn operator_brs(&mut self, amount: u64) -> Pubkey {
        let op = self.operator.pubkey();
        let acc = self.token_account(&op);
        self.mint_brs(&acc, amount);
        acc
    }

    /// The default `contribute_fees` accounts for `source`.
    pub fn fee_accounts(&self, source: Pubkey) -> FeeAccounts {
        FeeAccounts {
            operator: self.operator.pubkey(),
            source,
            reserve: self.pdas.reserve,
            treasury: self.config().treasury_account,
            reserve_mint: self.reserve_mint,
            token_program: self.token_program,
        }
    }

    pub fn contribute_fees_ix(
        &self,
        a: FeeAccounts,
        invoice_ref_hash: [u8; 32],
        amount: u64,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ContributeFees {
                invoice_ref_hash,
                amount,
            }
            .data(),
            mutav::accounts::ContributeFees {
                operator: a.operator,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                share_mint: self.pdas.share_mint,
                fee_receipt: fee_receipt_pda(&config, &invoice_ref_hash),
                source: a.source,
                reserve: a.reserve,
                treasury_account: a.treasury,
                reserve_mint: a.reserve_mint,
                token_program: a.token_program,
                payer: self.payer.pubkey(),
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `contribute_fees` by the operator from a freshly funded source, with a
    /// fresh invoice. Returns the invoice hash.
    pub fn contribute(&mut self, amount: u64) -> (TransactionResult, [u8; 32]) {
        let source = self.operator_brs(amount);
        let invoice = unique_hash();
        let ix = self.contribute_fees_ix(self.fee_accounts(source), invoice, amount);
        let op = self.operator.insecure_clone();
        (self.send(ix, &op), invoice)
    }

    pub fn fee_receipt(&self, invoice_ref_hash: &[u8; 32]) -> IncomeReceipt {
        let acc = self
            .svm
            .get_account(&fee_receipt_pda(&self.pdas.config, invoice_ref_hash))
            .expect("fee receipt");
        IncomeReceipt::try_deserialize(&mut acc.data.as_slice()).expect("decode fee receipt")
    }

    /// Injects `shares` outstanding, as fulfilled deposits (Task 6) would
    /// leave them: `VaultState.shares_outstanding` and the share mint's
    /// supply both rise (invariant 5).
    pub fn inject_shares(&mut self, shares: u64) {
        let mut s = self.state();
        s.shares_outstanding += shares;
        self.write_state(&s);
        let mint = self.pdas.share_mint;
        let mut acc = self.svm.get_account(&mint).expect("share mint");
        let supply = u64::from_le_bytes(acc.data[36..44].try_into().unwrap()) + shares;
        acc.data[36..44].copy_from_slice(&supply.to_le_bytes());
        self.svm.set_account(mint, acc).expect("set share mint");
    }

    /// Share mint supply.
    pub fn share_supply(&self) -> u64 {
        let acc = self
            .svm
            .get_account(&self.pdas.share_mint)
            .expect("share mint");
        u64::from_le_bytes(acc.data[36..44].try_into().unwrap())
    }

    /// NAV per share (`NAV_SCALE`) computed from the current state with the
    /// spec §4 formulas, as `refresh` (Task 10) publishes it.
    pub fn nav(&self) -> u64 {
        use mutav::coverage::{nav_per_share, net_assets};
        let s = self.state();
        nav_per_share(
            net_assets(s.brs_balance, s.provisions),
            s.shares_outstanding,
        )
        .unwrap()
    }

    /// Token balance of a token account.
    pub fn balance(&self, token_account: &Pubkey) -> u64 {
        let acc = self.svm.get_account(token_account).expect("token account");
        u64::from_le_bytes(acc.data[64..72].try_into().unwrap())
    }

    /// The layout `register_guarantee`, paid by the fixture's payer.
    pub fn register_layout_ix(&self, signer: &Pubkey, args: RegisterGuaranteeArgs) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::RegisterGuarantee { args: args.clone() }.data(),
            mutav::accounts::RegisterGuarantee {
                operator: *signer,
                payer: self.payer.pubkey(),
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &args.agency_key),
                product: super::product_pda(args.product_id, args.product_version),
                guarantee: record_pda(&config, &args.agency_key, args.agency_seq),
                reserve: self.pdas.reserve,
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// The layout `register_guarantee` signed by the operator.
    pub fn register_layout(&mut self, args: RegisterGuaranteeArgs) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.register_layout_ix(&op.pubkey(), args);
        self.send(ix, &op)
    }

    pub fn open_agency_book_ix(&self, signer: &Pubkey, payer: &Pubkey, k: [u8; 16]) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::OpenAgencyBook { agency_key: k }.data(),
            mutav::accounts::OpenAgencyBook {
                operator: *signer,
                payer: *payer,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `open_agency_book(k)` signed by the operator, paid by the payer.
    pub fn open_book(&mut self, k: [u8; 16]) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.open_agency_book_ix(&op.pubkey(), &self.payer.pubkey(), k);
        self.send(ix, &op)
    }

    pub fn book(&self, k: &[u8; 16]) -> AgencyBook {
        let acc = self
            .svm
            .get_account(&book_pda(&self.pdas.config, k))
            .expect("book");
        AgencyBook::try_deserialize(&mut acc.data.as_slice()).expect("decode book")
    }

    /// The layout record `(k, s)`.
    pub fn record(&self, k: &[u8; 16], s: u32) -> Guarantee {
        let acc = self
            .svm
            .get_account(&record_pda(&self.pdas.config, k, s))
            .expect("guarantee record");
        Guarantee::try_deserialize(&mut acc.data.as_slice()).expect("decode guarantee")
    }

    /// Serializes `g` over the layout record `(k, s)` (discriminator
    /// included).
    pub fn write_record(&mut self, k: &[u8; 16], s: u32, g: &Guarantee) {
        use anchor_lang::Discriminator;
        let mut data = Guarantee::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(g, &mut data).unwrap();
        self.write_raw(&record_pda(&self.pdas.config, k, s), &data);
    }

    /// Asserts the plan §4 invariant over `keys`, every book of the reserve:
    /// the books sum to `state`.
    pub fn assert_book_invariant(&self, keys: &[[u8; 16]], step: usize) {
        let books: Vec<_> = keys.iter().map(|k| self.book(k)).collect();
        let s = self.state();
        let sum = |g: fn(&AgencyBook) -> u64| books.iter().map(g).sum::<u64>();
        assert_eq!(
            sum(|b| b.remaining_cover_sum),
            s.remaining_cover_total,
            "step {step}"
        );
        assert_eq!(sum(|b| b.provisions_sum), s.provisions, "step {step}");
        assert_eq!(
            sum(|b| b.next_agency_seq.into()),
            s.guarantees_created,
            "step {step}"
        );
        assert_eq!(
            sum(|b| b.guarantee_count.into()),
            u64::from(s.active_guarantees),
            "step {step}"
        );
        assert_eq!(books.len() as u32, s.books_opened, "step {step}");
    }

    /// Serializes `b` over its book (discriminator included).
    pub fn write_book(&mut self, b: &AgencyBook) {
        use anchor_lang::Discriminator;
        let mut data = AgencyBook::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(b, &mut data).unwrap();
        self.write_raw(&book_pda(&self.pdas.config, &b.agency_key), &data);
    }

    /// Product 1 v1 created, active and in the reserve's mask; the book of
    /// `k` open. What a registration needs, done once.
    pub fn ready_to_register(&mut self, k: [u8; 16]) {
        if self.svm.get_account(&super::product_pda(1, 1)).is_none() {
            self.create_product(super::product_v1())
                .expect("create_product");
            self.activate_product(1, 1).expect("activate_product");
            let mut c = self.config();
            c.product_mask |= 1;
            self.write_config(&c);
        }
        if self
            .svm
            .get_account(&book_pda(&self.pdas.config, &k))
            .is_none()
        {
            self.open_book(k).expect("open_agency_book");
        }
    }

    /// The layout `register_guarantee` for pilot-shaped `args`, at the
    /// book's next seq (product and book made ready first).
    pub fn register_guarantee_ix(&mut self, signer: &Pubkey, args: GuaranteeArgs) -> Instruction {
        let k = args.k;
        self.ready_to_register(k);
        let seq = self.book(&k).next_agency_seq;
        self.register_layout_ix(signer, args.layout(seq))
    }

    /// `close_guarantee(k, s, reason)`. Passes the `PendingAdjustment` and
    /// its payer when the record has one.
    pub fn close_guarantee_ix(
        &self,
        signer: &Pubkey,
        k: [u8; 16],
        s: u32,
        reason: u8,
    ) -> Instruction {
        let config = self.pdas.config;
        let guarantee = record_pda(&config, &k, s);
        let g = self
            .svm
            .get_account(&guarantee)
            .and_then(|a| Guarantee::try_deserialize(&mut a.data.as_slice()).ok());
        let product = g
            .as_ref()
            .map_or((1, 1), |g| (g.product_id, g.product_version));
        let pending = g
            .as_ref()
            .is_some_and(|g| g.flags & G_FLAG_PENDING_ADJ != 0)
            .then(|| pda(&[ADJUSTMENT_SEED, guarantee.as_ref()]));
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CloseGuarantee {
                agency_key: k,
                agency_seq: s,
                reason,
            }
            .data(),
            mutav::accounts::CloseGuarantee {
                operator: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee,
                product: super::product_pda(product.0, product.1),
                pending,
                payer: pending.map(|_| self.pending_payer(&k, s)),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `close_guarantee(k, s, reason)` signed by the operator.
    pub fn close_guarantee(&mut self, k: [u8; 16], s: u32, reason: u8) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.close_guarantee_ix(&op.pubkey(), k, s, reason);
        self.send(ix, &op)
    }

    /// `record_liability_end(k, s, reason, ts)`.
    pub fn record_liability_end_ix(
        &self,
        signer: &Pubkey,
        k: [u8; 16],
        s: u32,
        reason: u8,
        ts: u32,
    ) -> Instruction {
        let config = self.pdas.config;
        let guarantee = record_pda(&config, &k, s);
        let product = self
            .svm
            .get_account(&guarantee)
            .and_then(|a| Guarantee::try_deserialize(&mut a.data.as_slice()).ok())
            .map_or((1, 1), |g| (g.product_id, g.product_version));
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::RecordLiabilityEnd {
                agency_key: k,
                agency_seq: s,
                reason,
                ts,
            }
            .data(),
            mutav::accounts::RecordLiabilityEnd {
                operator: *signer,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee,
                product: super::product_pda(product.0, product.1),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `record_liability_end` signed by the operator.
    pub fn record_liability_end(
        &mut self,
        k: [u8; 16],
        s: u32,
        reason: u8,
        ts: u32,
    ) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.record_liability_end_ix(&op.pubkey(), k, s, reason, ts);
        self.send(ix, &op)
    }

    /// `amend_refs(k, s, expected, new, reason)` (ADR 0036 decision 15c).
    pub fn amend_refs_ix(
        &self,
        signer: &Pubkey,
        k: [u8; 16],
        s: u32,
        expected_refs_root: [u8; 32],
        new_refs_root: [u8; 32],
        reason: u8,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::AmendRefs {
                agency_key: k,
                agency_seq: s,
                expected_refs_root,
                new_refs_root,
                reason,
            }
            .data(),
            mutav::accounts::AmendRefs {
                operator: *signer,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee: record_pda(&config, &k, s),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `amend_refs` signed by the operator, from the record's current root.
    pub fn amend_refs(
        &mut self,
        k: [u8; 16],
        s: u32,
        new_refs_root: [u8; 32],
        reason: u8,
    ) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let expected = self.record(&k, s).refs_root;
        let ix = self.amend_refs_ix(&op.pubkey(), k, s, expected, new_refs_root, reason);
        self.send(ix, &op)
    }

    /// Ends `(k, s)` now (product 1 end reason 1, keys returned), runs the
    /// clock past the claims tail and closes it `RELEASED`: the lifecycle
    /// that replaces the pilot's `ACTIVE → RELEASED` (plan D26).
    pub fn end_and_release(&mut self, k: [u8; 16], s: u32) -> TransactionResult {
        // A recorded end is a past, non-zero time.
        let now = super::clock(&self.svm).unix_timestamp.max(1);
        super::set_time(&mut self.svm, now);
        self.record_liability_end(k, s, 1, now as u32)
            .expect("record_liability_end");
        let until = self
            .record(&k, s)
            .tail_until(&self.product(1, 1))
            .expect("tail");
        super::set_time(&mut self.svm, until + 1);
        self.close_guarantee(k, s, CLOSE_RELEASED)
    }

    /// `adjust_cover(args)`; `payer` pays the `PendingAdjustment` rent.
    pub fn adjust_cover_ix(
        &self,
        signer: &Pubkey,
        payer: &Pubkey,
        args: AdjustCoverArgs,
    ) -> Instruction {
        let config = self.pdas.config;
        let guarantee = record_pda(&config, &args.agency_key, args.agency_seq);
        let book = book_pda(&config, &args.agency_key);
        let product = self
            .svm
            .get_account(&guarantee)
            .and_then(|a| Guarantee::try_deserialize(&mut a.data.as_slice()).ok())
            .map_or((1, 1), |g| (g.product_id, g.product_version));
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::AdjustCover { args }.data(),
            mutav::accounts::AdjustCover {
                operator: *signer,
                payer: *payer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book,
                guarantee,
                product: super::product_pda(product.0, product.1),
                pending: pda(&[ADJUSTMENT_SEED, guarantee.as_ref()]),
                reserve: self.pdas.reserve,
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `adjust_cover` (the proposal) signed by the operator; the fixture's
    /// payer pays the rent.
    pub fn adjust_cover(&mut self, args: AdjustCoverArgs) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.adjust_cover_ix(&op.pubkey(), &self.payer.pubkey(), args);
        self.send(ix, &op)
    }

    /// The `PendingAdjustment` of the record `(k, s)`, if any.
    pub fn pending_adjustment(&self, k: &[u8; 16], s: u32) -> Option<PendingAdjustment> {
        let acc = self
            .svm
            .get_account(&adjustment_pda(&self.pdas.config, k, s))?;
        PendingAdjustment::try_deserialize(&mut acc.data.as_slice()).ok()
    }

    /// The rent payer the pending adjustment of `(k, s)` stored (the
    /// fixture's payer when there is none).
    fn pending_payer(&self, k: &[u8; 16], s: u32) -> Pubkey {
        self.pending_adjustment(k, s)
            .map_or(self.payer.pubkey(), |p| p.payer)
    }

    /// `finalize_cover_adjustment(k, s)`: permissionless, no signer account.
    pub fn finalize_cover_adjustment_ix(&self, k: [u8; 16], s: u32) -> Instruction {
        let config = self.pdas.config;
        let guarantee = record_pda(&config, &k, s);
        let product = self
            .svm
            .get_account(&guarantee)
            .and_then(|a| Guarantee::try_deserialize(&mut a.data.as_slice()).ok())
            .map_or((1, 1), |g| (g.product_id, g.product_version));
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::FinalizeCoverAdjustment {
                agency_key: k,
                agency_seq: s,
            }
            .data(),
            mutav::accounts::FinalizeCoverAdjustment {
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee,
                product: super::product_pda(product.0, product.1),
                pending: pda(&[ADJUSTMENT_SEED, guarantee.as_ref()]),
                payer: self.pending_payer(&k, s),
                reserve: self.pdas.reserve,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `finalize_cover_adjustment`, signed only by the fixture's fee payer
    /// (no role key).
    pub fn finalize_cover_adjustment(&mut self, k: [u8; 16], s: u32) -> TransactionResult {
        let payer = self.payer.insecure_clone();
        let ix = self.finalize_cover_adjustment_ix(k, s);
        self.send(ix, &payer)
    }

    pub fn cancel_cover_adjustment_ix(&self, signer: &Pubkey, k: [u8; 16], s: u32) -> Instruction {
        let config = self.pdas.config;
        let guarantee = record_pda(&config, &k, s);
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CancelCoverAdjustment {
                agency_key: k,
                agency_seq: s,
            }
            .data(),
            mutav::accounts::CancelCoverAdjustment {
                authority: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee,
                pending: pda(&[ADJUSTMENT_SEED, guarantee.as_ref()]),
                payer: self.pending_payer(&k, s),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `cancel_cover_adjustment(k, s)` signed by `key`.
    pub fn cancel_cover_adjustment(
        &mut self,
        key: &Keypair,
        k: [u8; 16],
        s: u32,
    ) -> TransactionResult {
        let ix = self.cancel_cover_adjustment_ix(&key.pubkey(), k, s);
        self.send(ix, key)
    }

    /// `register_guarantee` signed by the operator, at the book's next seq.
    pub fn register(&mut self, args: GuaranteeArgs) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.register_guarantee_ix(&op.pubkey(), args);
        self.send(ix, &op)
    }

    /// `register` that must succeed; returns `args` with its `agency_seq`.
    pub fn registered(&mut self, mut args: GuaranteeArgs) -> GuaranteeArgs {
        self.register(args.clone()).expect("register_guarantee");
        args.s = self.book(&args.k).next_agency_seq - 1;
        args
    }

    /// Funds the reserve with exactly the cover and registers a guarantee
    /// (default leg only). Returns its args.
    pub fn funded_guarantee(&mut self, agency_id: [u8; 32], default_cover: u64) -> GuaranteeArgs {
        self.fund_reserve(default_cover);
        self.registered(guarantee_args(agency_id, default_cover, 0))
    }

    /// Puts the record `(k, s)` mid-adjustment (ADR 0032), for the "a claim
    /// payment is never gated" properties: `adjusted_bps` raises every cover
    /// (and the book's and the state's remaining cover) as a finalized
    /// adjustment would, `pending` leaves a real proposal waiting, and
    /// `stale_cap` posts a cap whose date has passed.
    pub fn stage_adjustment(
        &mut self,
        k: [u8; 16],
        s: u32,
        adjusted_bps: u64,
        pending: bool,
        stale_cap: bool,
    ) {
        let now = super::clock(&self.svm).unix_timestamp;
        let mut g = self.record(&k, s);
        let old = g.total_cover().unwrap();
        for l in g.legs.iter_mut() {
            l.cover += l.cover * adjusted_bps / 10_000;
        }
        let delta = g.total_cover().unwrap() - old;
        if delta > 0 {
            g.cover_adjusted_at = now as u32;
            g.cover_anniversary_at = now as u32;
        }
        self.write_record(&k, s, &g);
        let mut b = self.book(&k);
        b.remaining_cover_sum += delta;
        self.write_book(&b);
        let mut st = self.state();
        st.remaining_cover_total += delta;
        self.write_state(&st);
        if pending {
            let guarantee = record_pda(&self.pdas.config, &k, s);
            let mut covers = g.legs.map(|l| l.cover);
            covers[0] += 1;
            let p = PendingAdjustment {
                version: PROGRAM_LAYOUT_VERSION,
                bump: Pubkey::find_program_address(
                    &[ADJUSTMENT_SEED, guarantee.as_ref()],
                    &mutav::ID,
                )
                .1,
                guarantee,
                covers,
                refs_root: unique_hash(),
                pending_at: now as u32,
                payer: self.payer.pubkey(),
            };
            use anchor_lang::Discriminator;
            let mut data = PendingAdjustment::DISCRIMINATOR.to_vec();
            anchor_lang::AnchorSerialize::serialize(&p, &mut data).unwrap();
            let mut acc = self.svm.get_account(&self.pdas.state).expect("state");
            acc.lamports = self
                .svm
                .minimum_balance_for_rent_exemption(PENDING_ADJUSTMENT_SIZE);
            acc.data = data;
            self.svm
                .set_account(adjustment_pda(&self.pdas.config, &k, s), acc)
                .expect("set pending adjustment");
            let mut g = self.record(&k, s);
            g.flags |= G_FLAG_PENDING_ADJ;
            self.write_record(&k, s, &g);
        }
        if stale_cap {
            let mut c = self.config();
            c.caps.max_cover_adjust_bps = 450;
            c.max_cover_adjust_until = now - 1;
            self.write_config(&c);
        }
    }

    pub fn file_claim_ix(&self, signer: &Pubkey, c: Claim) -> Instruction {
        let config = self.pdas.config;
        let g = self.record_or_none(&c);
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::FileClaim { args: c.args() }.data(),
            mutav::accounts::FileClaim {
                operator: *signer,
                payer: self.payer.pubkey(),
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &c.k),
                guarantee: record_pda(&config, &c.k, c.s),
                product: super::product_pda(
                    g.as_ref().map_or(1, |g| g.product_id),
                    g.as_ref().map_or(1, |g| g.product_version),
                ),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                system_program: anchor_lang::solana_program::system_program::ID,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    fn record_or_none(&self, c: &Claim) -> Option<Guarantee> {
        let acc = self
            .svm
            .get_account(&record_pda(&self.pdas.config, &c.k, c.s))?;
        Guarantee::try_deserialize(&mut acc.data.as_slice()).ok()
    }

    /// `pay_claim` of `c.notice` with `expected_amount = c.amount`, to
    /// `payments` (normally `config.payments_account`).
    pub fn pay_claim_ix(&self, signer: &Pubkey, c: Claim, payments: &Pubkey) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::PayClaim {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
                expected_amount: c.amount,
            }
            .data(),
            mutav::accounts::PayClaim {
                operator: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &c.k),
                guarantee: record_pda(&config, &c.k, c.s),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                reserve: self.pdas.reserve,
                payments_account: *payments,
                vault_authority: self.pdas.authority,
                reserve_mint: self.reserve_mint,
                token_program: self.token_program,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn settle_payout_ix(
        &self,
        signer: &Pubkey,
        c: Claim,
        settlement_hash: [u8; 32],
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::SettlePayout {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
                settlement_hash,
            }
            .data(),
            mutav::accounts::SettlePayout {
                operator: *signer,
                reserve_config: config,
                state: self.pdas.state,
                guarantee: record_pda(&config, &c.k, c.s),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn record_late_settlement_ix(
        &self,
        signer: &Pubkey,
        c: Claim,
        settlement_hash: [u8; 32],
    ) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::RecordLateSettlement {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
                settlement_hash,
            }
            .data(),
            mutav::accounts::RecordLateSettlement {
                operator: *signer,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                claim_filing: filing_pda(&self.pdas.config, &c.k, c.s, &c.notice),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `approve_claim` of `c.notice` for `amount` at revision 0 (ADR 0021).
    pub fn approve_claim_ix(&self, signer: &Pubkey, c: Claim, amount: u64) -> Instruction {
        self.approve_claim_rev_ix(signer, c, amount, 0)
    }

    /// `approve_claim` of `c.notice` for `amount` at `expected_revision`.
    pub fn approve_claim_rev_ix(
        &self,
        signer: &Pubkey,
        c: Claim,
        amount: u64,
        expected_revision: u16,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::ApproveClaim {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
                amount,
                expected_revision,
            }
            .data(),
            mutav::accounts::ApproveClaim {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                guarantee: record_pda(&config, &c.k, c.s),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `withdraw_filing` of `c` for `amount` at `expected_revision` (ADR 0038 d5).
    pub fn withdraw_filing_ix(
        &self,
        signer: &Pubkey,
        c: Claim,
        amount: u64,
        expected_revision: u16,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::WithdrawFiling {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
                amount,
                expected_revision,
            }
            .data(),
            mutav::accounts::WithdrawFiling {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &c.k),
                guarantee: record_pda(&config, &c.k, c.s),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `withdraw_filing` of `c` (its amount, revision 0), signed by the admin.
    pub fn withdraw_filing(&mut self, c: Claim) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.withdraw_filing_ix(&admin.pubkey(), c, c.amount, 0);
        self.send(ix, &admin)
    }

    /// `approve_claim` of `c` for `c.amount`, signed by the admin.
    ///
    /// The fixture clock starts at 0, and the program reads a zero
    /// `approved_at` as a pre-ADR-0039 approval: an approval at 0 moves the
    /// clock to 1 first, as a real cluster's clock is never 0.
    pub fn approve_claim(&mut self, c: Claim) -> TransactionResult {
        if super::clock(&self.svm).unix_timestamp == 0 {
            super::set_time(&mut self.svm, 1);
        }
        let admin = self.admin.insecure_clone();
        let ix = self.approve_claim_ix(&admin.pubkey(), c, c.amount);
        self.send(ix, &admin)
    }

    /// `veto_approval` of `c`, signed by `signer` (ADR 0039).
    pub fn veto_approval_ix(&self, signer: &Pubkey, c: Claim) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::VetoApproval {
                agency_key: c.k,
                agency_seq: c.s,
                notice_ref_hash: c.notice,
            }
            .data(),
            mutav::accounts::VetoApproval {
                vetoer: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// When an approved payment of `c` over the period cap may pay:
    /// `approved_at` plus the config delay (ADR 0039).
    pub fn approval_ready_at(&self, c: &Claim) -> i64 {
        let delay = self.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
        i64::from(self.claim_filing(c).approved_at) + delay
    }

    /// Moves the clock to `approval_ready_at` when it is still ahead.
    pub fn wait_approval(&mut self, c: &Claim) {
        let at = self.approval_ready_at(c);
        if super::clock(&self.svm).unix_timestamp < at {
            super::set_time(&mut self.svm, at);
        }
    }

    /// `file_claim` signed by the operator.
    pub fn file_claim(&mut self, c: Claim) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.file_claim_ix(&op.pubkey(), c);
        self.send(ix, &op)
    }

    /// `pay_claim` to the configured payments account, signed by the operator.
    pub fn pay_claim(&mut self, c: Claim) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let payments = self.config().payments_account;
        let ix = self.pay_claim_ix(&op.pubkey(), c, &payments);
        self.send(ix, &op)
    }

    /// `settle_payout` signed by the operator.
    pub fn settle_payout(&mut self, c: Claim, settlement_hash: [u8; 32]) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.settle_payout_ix(&op.pubkey(), c, settlement_hash);
        self.send(ix, &op)
    }

    pub fn claim_filing(&self, c: &Claim) -> ClaimFiling {
        let acc = self
            .svm
            .get_account(&filing_pda(&self.pdas.config, &c.k, c.s, &c.notice))
            .expect("claim filing");
        ClaimFiling::try_deserialize(&mut acc.data.as_slice()).expect("decode claim filing")
    }

    /// Serializes `x` over the claim filing of `c`.
    pub fn write_claim_filing(&mut self, c: &Claim, x: &ClaimFiling) {
        use anchor_lang::Discriminator;
        let mut data = ClaimFiling::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(x, &mut data).unwrap();
        self.write_raw(&filing_pda(&self.pdas.config, &c.k, c.s, &c.notice), &data);
    }

    /// Operator instructions for the pilot list, each valid in this order on
    /// a fresh fixture: contribute a fee, register a guarantee (on a reserve
    /// funded while building the list), file a claim on it, pay it, settle
    /// the payout, record a late settlement (of an empty filing address), void another guarantee
    /// (registered while building the list), record the first one's
    /// liability end, amend its documents.
    /// Fresh ids on every call, so the list can be built many times.
    pub fn book_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let op = self.operator.insecure_clone();
        let cover = 10_000 * BRL;
        // Funded at par: the list runs on a reserve with holders, so inflows
        // are taken (ADR 0038 d1).
        self.fund_reserve(cover);
        let args = guarantee_args(unique_hash(), cover, 0);
        let k = args.k;
        // Best effort: the list is also built mid-sequence (paused, under
        // covered), where this registration fails and so does its close.
        self.fund_reserve(BRL);
        let other = guarantee_args(args.agency_id, BRL, 0);
        let _ = self.register(other);
        let seq = self.book(&k).next_agency_seq;
        let other_seq = seq.saturating_sub(1);
        let source = self.operator_brs(1_000 * BRL);
        let fee = self.contribute_fees_ix(self.fee_accounts(source), unique_hash(), 1_000 * BRL);
        // Small against the reserve, so the fills later in the list stay
        // inside the NAV-move guard (ADR 0038 d4: refresh never re-anchors).
        let claim = Claim::at(k, seq, 50 * BRL);
        // A second filing, withdrawn by the protocol admin (ADR 0038 d5).
        let fake = Claim::at(k, seq, 10 * BRL);
        let payments = self.config().payments_account;
        let refs_root = args.refs_hash;
        let register = self.register_guarantee_ix(&op.pubkey(), args.clone());
        vec![
            ("contribute_fees", fee, op.insecure_clone()),
            ("register_guarantee", register, op.insecure_clone()),
            (
                "file_claim",
                self.file_claim_ix(&op.pubkey(), claim),
                op.insecure_clone(),
            ),
            (
                "approve_claim",
                self.approve_claim_ix(&self.admin.pubkey(), claim, claim.amount),
                self.admin.insecure_clone(),
            ),
            (
                "pay_claim",
                self.pay_claim_ix(&op.pubkey(), claim, &payments),
                op.insecure_clone(),
            ),
            (
                "file_claim",
                self.file_claim_ix(&op.pubkey(), fake),
                op.insecure_clone(),
            ),
            (
                "withdraw_filing",
                self.withdraw_filing_ix(&self.admin.pubkey(), fake, fake.amount, 0),
                self.admin.insecure_clone(),
            ),
            (
                "settle_payout",
                self.settle_payout_ix(&op.pubkey(), claim, unique_hash()),
                op.insecure_clone(),
            ),
            (
                "record_late_settlement",
                // A filing never made here: a live one is refused (E-P1-1).
                self.record_late_settlement_ix(&op.pubkey(), Claim::at(k, seq, BRL), unique_hash()),
                op.insecure_clone(),
            ),
            (
                "close_guarantee",
                self.close_guarantee_ix(&op.pubkey(), k, other_seq, CLOSE_VOID),
                op.insecure_clone(),
            ),
            (
                "record_liability_end",
                self.record_liability_end_ix(&op.pubkey(), k, seq, 2, 0),
                op.insecure_clone(),
            ),
            (
                "amend_refs",
                self.amend_refs_ix(&op.pubkey(), k, seq, refs_root, unique_hash(), 1),
                op.insecure_clone(),
            ),
        ]
    }
}

// ---------------------------------------------------------------------------
// Record reclaim (ADR 0036 §6; plan §3.5): permissionless, no signer account
// ---------------------------------------------------------------------------

impl Fixture {
    /// Turns reclaim on: `rent_collector` (a funded system account) set
    /// through the destination delay (the clock moves 48 h) and
    /// `close_delay_secs` at its floor. Returns the collector.
    pub fn enable_reclaim(&mut self) -> Pubkey {
        let collector = Pubkey::new_unique();
        self.svm
            .airdrop(&collector, 1_000_000_000)
            .expect("airdrop");
        self.install_destination(DEST_RENT_COLLECTOR, &collector)
            .expect("rent_collector destination");
        let delay = MIN_CLOSE_DELAY_SECS.max(self.config().caps.max_reinstate_age);
        self.set_config(vec![mutav::ReserveParam::CloseDelaySecs(delay)])
            .expect("set close_delay_secs");
        collector
    }

    /// `close_claim_filing(k, s)` of the filing `notice`, to the protocol's
    /// `rent_collector`.
    pub fn close_claim_filing_ix(&self, k: [u8; 16], s: u32, notice: &[u8; 32]) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CloseClaimFiling {
                agency_key: k,
                agency_seq: s,
            }
            .data(),
            mutav::accounts::CloseClaimFiling {
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                book: book_pda(&config, &k),
                guarantee: record_pda(&config, &k, s),
                claim_filing: filing_pda(&config, &k, s, notice),
                rent_collector: self.protocol().rent_collector,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `close_guarantee_account(k, s)` to the protocol's `rent_collector`.
    pub fn close_guarantee_account_ix(&self, k: [u8; 16], s: u32) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CloseGuaranteeAccount {
                agency_key: k,
                agency_seq: s,
            }
            .data(),
            mutav::accounts::CloseGuaranteeAccount {
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                guarantee: record_pda(&config, &k, s),
                rent_collector: self.protocol().rent_collector,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `withdraw_excess_rent` of `target` to the protocol's `rent_collector`.
    pub fn withdraw_excess_rent_ix(&self, target: &Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::WithdrawExcessRent {}.data(),
            mutav::accounts::WithdrawExcessRent {
                protocol: self.pdas.protocol,
                rent_collector: self.protocol().rent_collector,
                target: *target,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }
}

// ---------------------------------------------------------------------------
// The layout-pass lifecycle: every instruction the pilot list does not run
// ---------------------------------------------------------------------------

/// The record the lifecycle steps work on, and its claim.
#[derive(Clone, Copy, Debug)]
pub struct Lifecycle {
    pub k: [u8; 16],
    pub s: u32,
    pub claim: Claim,
}

/// One lifecycle step: its instruction name and a builder that prepares the
/// fixture (clock, config) and returns the instruction and its signer.
pub type LayoutStep = (
    &'static str,
    fn(&mut Fixture, &mut Lifecycle) -> (Instruction, Keypair),
);

fn op(f: &Fixture) -> Keypair {
    f.operator.insecure_clone()
}

fn payer(f: &Fixture) -> Keypair {
    f.payer.insecure_clone()
}

fn admin(f: &Fixture) -> Keypair {
    f.admin.insecure_clone()
}

fn adjust(f: &mut Fixture, lc: &mut Lifecycle) -> (Instruction, Keypair) {
    let covers = f.record(&lc.k, lc.s).legs.map(|l| l.cover * 101 / 100);
    let args = AdjustCoverArgs {
        agency_key: lc.k,
        agency_seq: lc.s,
        covers,
        refs_root: unique_hash(),
    };
    let o = op(f);
    (f.adjust_cover_ix(&o.pubkey(), &f.payer.pubkey(), args), o)
}

fn warp_to(f: &mut Fixture, t: i64) {
    if super::clock(&f.svm).unix_timestamp < t {
        super::set_time(&mut f.svm, t);
    }
}

impl Fixture {
    /// A funded reserve with product 1 active and a book open: what the
    /// lifecycle steps start from. Runs them in order with
    /// `Fixture::layout_steps`.
    pub fn lifecycle(&mut self) -> Lifecycle {
        // Adjustments and liability ends need a non-zero clock.
        warp_to(self, 1_700_000_000);
        self.fund_reserve(100_000 * BRL);
        let k = unique_agency_key();
        self.ready_to_register(k);
        Lifecycle {
            k,
            s: 0,
            claim: Claim::at(k, 0, 1_000 * BRL),
        }
    }

    /// Every instruction of the layout pass the pilot list does not run
    /// (products, a second book, the cover adjustment, the liability end,
    /// the rent-collector destination, reclaim), plus the claim path on an
    /// adjusted guarantee, in an order where each is valid on one fixture.
    pub fn layout_steps() -> Vec<LayoutStep> {
        vec![
            ("create_product", |f, _| {
                let mut p = super::product_v1();
                p.product_id = 2;
                let a = admin(f);
                (f.create_product_ix(&a.pubkey(), p), a)
            }),
            ("activate_product", |f, _| {
                f.age_product(2, 1);
                let a = admin(f);
                (f.activate_product_ix(&a.pubkey(), 2, 1), a)
            }),
            ("retire_product", |f, _| {
                let a = admin(f);
                (f.retire_product_ix(&a.pubkey(), 2, 1), a)
            }),
            ("open_agency_book", |f, _| {
                let o = op(f);
                let ix = f.open_agency_book_ix(&o.pubkey(), &f.payer.pubkey(), unique_agency_key());
                (ix, o)
            }),
            ("register_guarantee", |f, lc| {
                lc.s = f.book(&lc.k).next_agency_seq;
                lc.claim = Claim::at(lc.k, lc.s, 1_000 * BRL);
                let o = op(f);
                let ix = f.register_layout_ix(
                    &o.pubkey(),
                    layout_args(lc.k, lc.s, [10_000 * BRL, 2_000 * BRL, 0, 0]),
                );
                (ix, o)
            }),
            ("adjust_cover", |f, lc| {
                let now = super::clock(&f.svm).unix_timestamp;
                f.set_config(vec![
                    mutav::ReserveParam::MaxCoverAdjustBps(450),
                    mutav::ReserveParam::MaxCoverAdjustUntil(now + MAX_COVER_ADJUST_VALIDITY_SECS),
                ])
                .expect("post the cap");
                adjust(f, lc)
            }),
            ("cancel_cover_adjustment", |f, lc| {
                let o = op(f);
                (f.cancel_cover_adjustment_ix(&o.pubkey(), lc.k, lc.s), o)
            }),
            ("adjust_cover", adjust),
            ("finalize_cover_adjustment", |f, lc| {
                let p = f.pending_adjustment(&lc.k, lc.s).expect("pending");
                let delay = f.product(1, 1).adjust_delay_secs;
                warp_to(f, p.pending_at as i64 + delay);
                (f.finalize_cover_adjustment_ix(lc.k, lc.s), payer(f))
            }),
            ("file_claim", |f, lc| {
                let o = op(f);
                (f.file_claim_ix(&o.pubkey(), lc.claim), o)
            }),
            // Filed inside the adjustment's cooldown: approval first.
            ("approve_claim", |f, lc| {
                let a = admin(f);
                (
                    f.approve_claim_ix(&a.pubkey(), lc.claim, lc.claim.amount),
                    a,
                )
            }),
            ("pay_claim", |f, lc| {
                let o = op(f);
                let payments = f.config().payments_account;
                (f.pay_claim_ix(&o.pubkey(), lc.claim, &payments), o)
            }),
            ("settle_payout", |f, lc| {
                let o = op(f);
                (f.settle_payout_ix(&o.pubkey(), lc.claim, unique_hash()), o)
            }),
            ("record_liability_end", |f, lc| {
                let now = super::clock(&f.svm).unix_timestamp;
                let o = op(f);
                (
                    f.record_liability_end_ix(&o.pubkey(), lc.k, lc.s, 1, now as u32),
                    o,
                )
            }),
            ("amend_refs", |f, lc| {
                let expected = f.record(&lc.k, lc.s).refs_root;
                let o = op(f);
                (
                    f.amend_refs_ix(&o.pubkey(), lc.k, lc.s, expected, unique_hash(), 3),
                    o,
                )
            }),
            ("close_guarantee", |f, lc| {
                let until = f
                    .record(&lc.k, lc.s)
                    .tail_until(&f.product(1, 1))
                    .expect("tail");
                warp_to(f, until + 1);
                let o = op(f);
                (
                    f.close_guarantee_ix(&o.pubkey(), lc.k, lc.s, CLOSE_RELEASED),
                    o,
                )
            }),
            ("propose_destination", |f, _| {
                let a = admin(f);
                let to = Pubkey::new_unique();
                (
                    f.propose_destination_ix(&a.pubkey(), DEST_RENT_COLLECTOR, &to),
                    a,
                )
            }),
            ("cancel_pending_destination", |f, _| {
                let a = admin(f);
                (f.cancel_destination_ix(&a.pubkey(), DEST_RENT_COLLECTOR), a)
            }),
            ("propose_destination", |f, _| {
                let to = Pubkey::new_unique();
                f.svm.airdrop(&to, 1_000_000_000).expect("airdrop");
                let a = admin(f);
                (
                    f.propose_destination_ix(&a.pubkey(), DEST_RENT_COLLECTOR, &to),
                    a,
                )
            }),
            ("activate_pending_destination", |f, _| {
                let at = f.destination_at(DEST_RENT_COLLECTOR);
                warp_to(f, at);
                let to = f.protocol().pending_rent_collector;
                (
                    f.activate_destination_ix(DEST_RENT_COLLECTOR, &to),
                    payer(f),
                )
            }),
            ("close_claim_filing", |f, lc| {
                let delay = MIN_CLOSE_DELAY_SECS.max(f.config().caps.max_reinstate_age);
                f.set_config(vec![mutav::ReserveParam::CloseDelaySecs(delay)])
                    .expect("set close_delay_secs");
                let closed_at = f.record(&lc.k, lc.s).closed_at as i64;
                warp_to(f, closed_at + delay + 1);
                (
                    f.close_claim_filing_ix(lc.k, lc.s, &lc.claim.notice),
                    payer(f),
                )
            }),
            ("close_guarantee_account", |f, lc| {
                (f.close_guarantee_account_ix(lc.k, lc.s), payer(f))
            }),
            ("withdraw_excess_rent", |f, lc| {
                let book = book_pda(&f.pdas.config, &lc.k);
                f.svm.airdrop(&book, 1_000).expect("airdrop");
                (f.withdraw_excess_rent_ix(&book), payer(f))
            }),
        ]
    }
}
