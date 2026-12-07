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
    state::{
        AgencyBook, ClaimFiling, Guarantee, IncomeReceipt, LegacyGuarantee, PendingAdjustment,
    },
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

/// `LegacyGuarantee`: `["guarantee", config, id]`. The bridge record the
/// adjustment and close instructions still read until steps 2.6 and 2.7
/// port them.
pub fn guarantee_pda(config: &Pubkey, id: &[u8; 32]) -> Pubkey {
    pda(&[GUARANTEE_SEED, config.as_ref(), id])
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

/// The bridge: a pilot-shaped guarantee's id → its layout record `(k, s)`,
/// written by `Fixture::register`. Ids are unique per process
/// (`unique_hash`), so one map serves every test thread. Deleted with
/// `LegacyGuarantee` (steps 2.6, 2.7).
static BRIDGE: std::sync::Mutex<std::collections::BTreeMap<[u8; 32], ([u8; 16], u32)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The layout record `(k, s)` a pilot-shaped guarantee was registered as.
pub fn bridged(id: &[u8; 32]) -> ([u8; 16], u32) {
    *BRIDGE
        .lock()
        .unwrap()
        .get(id)
        .expect("guarantee registered through Fixture::register")
}

/// One claim: the guarantee record `(k, s)`, leg, category, amount, notice
/// and the event-only fields. `id` is the bridge guarantee's id (zero for a
/// claim made on a layout record directly).
#[derive(Clone, Copy, Debug)]
pub struct Claim {
    pub id: [u8; 32],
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
            id: [0; 32],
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

    /// A default-leg claim on the bridge guarantee `g`.
    pub fn on(g: &LegacyGuaranteeArgs, amount: u64) -> Self {
        let (k, s) = bridged(&g.id);
        Self {
            id: g.id,
            ..Self::at(k, s, amount)
        }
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

/// A guarantee in the pilot's shape (two legs, a 32-byte id per lease and
/// agency), for the test files not yet ported to the layout record.
/// `Fixture::register` registers it for real (layout `register_guarantee`,
/// product 1 v1, `agency_key(agency_id)`) and mirrors it into a
/// `LegacyGuarantee` for `close_guarantee`, which step 2.7 ports; claims and
/// adjustments on it run on the layout record, and `sync_legacy`,
/// `sync_legacy_from_record` and `sync_record` keep the two in step. Deleted
/// with `LegacyGuarantee`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyGuaranteeArgs {
    pub id: [u8; 32],
    pub agency_id: [u8; 32],
    pub refs_hash: [u8; 32],
    pub default_cover: u64,
    pub exit_cover: u64,
}

impl LegacyGuaranteeArgs {
    /// The layout `register_guarantee` args for this guarantee at `seq`.
    pub fn layout(&self, seq: u32) -> RegisterGuaranteeArgs {
        RegisterGuaranteeArgs {
            agency_key: agency_key(&self.agency_id),
            agency_seq: seq,
            guarantee_id: self.id,
            product_id: 1,
            product_version: 1,
            risk_band: 0,
            refs_root: self.refs_hash,
            covers: [self.default_cover, self.exit_cover, 0, 0],
        }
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
pub fn guarantee_args(
    agency_id: [u8; 32],
    default_cover: u64,
    exit_cover: u64,
) -> LegacyGuaranteeArgs {
    LegacyGuaranteeArgs {
        id: unique_hash(),
        agency_id,
        refs_hash: unique_hash(),
        default_cover,
        exit_cover,
    }
}

/// `remaining_cover(g)` (spec §4).
pub fn remaining_cover(g: &LegacyGuarantee) -> u64 {
    (g.default_cover - g.default_paid) + (g.exit_cover - g.exit_paid)
}

impl Fixture {
    /// Credits `amount` BRS to the reserve: mints it into the `reserve` token
    /// account and adds it to the tracked `brs_balance`, as an inflow from an
    /// instruction built in a later task would (invariant 4 holds).
    pub fn fund_reserve(&mut self, amount: u64) {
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
    pub fn register_guarantee_ix(
        &mut self,
        signer: &Pubkey,
        args: LegacyGuaranteeArgs,
    ) -> Instruction {
        let k = agency_key(&args.agency_id);
        self.ready_to_register(k);
        let seq = self.book(&k).next_agency_seq;
        self.register_layout_ix(signer, args.layout(seq))
    }

    /// Writes the `LegacyGuarantee` mirror of `args` (status `ACTIVE`); the
    /// layout registration has already moved `state`.
    pub fn mirror_legacy(&mut self, args: &LegacyGuaranteeArgs) {
        use anchor_lang::AnchorDeserialize;
        let zero = vec![0u8; LEGACY_GUARANTEE_SIZE - 8];
        let mut g = LegacyGuarantee::deserialize(&mut zero.as_slice()).unwrap();
        g.version = PROGRAM_LAYOUT_VERSION;
        g.bump = Pubkey::find_program_address(
            &[GUARANTEE_SEED, self.pdas.config.as_ref(), &args.id],
            &mutav::ID,
        )
        .1;
        g.id = args.id;
        g.agency_id = args.agency_id;
        g.refs_hash = args.refs_hash;
        g.default_cover = args.default_cover;
        g.exit_cover = args.exit_cover;
        g.status = GUARANTEE_ACTIVE;
        g.registered_at = super::clock(&self.svm).unix_timestamp;
        let addr = guarantee_pda(&self.pdas.config, &args.id);
        // A program-owned account shaped like the state account, resized.
        let mut acc = self.svm.get_account(&self.pdas.state).expect("state");
        acc.lamports = self
            .svm
            .minimum_balance_for_rent_exemption(LEGACY_GUARANTEE_SIZE);
        acc.data = vec![0; LEGACY_GUARANTEE_SIZE];
        self.svm
            .set_account(addr, acc)
            .expect("set legacy guarantee");
        self.write_guarantee(&g);
    }

    /// `close_guarantee(id, CLOSE_RELEASED)`.
    pub fn close_guarantee_ix(&self, signer: &Pubkey, id: [u8; 32]) -> Instruction {
        self.close_guarantee_reason_ix(signer, id, CLOSE_RELEASED)
    }

    pub fn close_guarantee_reason_ix(
        &self,
        signer: &Pubkey,
        id: [u8; 32],
        reason: u8,
    ) -> Instruction {
        let config = self.pdas.config;
        Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::CloseGuarantee { id, reason }.data(),
            mutav::accounts::CloseGuarantee {
                operator: *signer,
                protocol: self.pdas.protocol,
                reserve_config: config,
                state: self.pdas.state,
                guarantee: guarantee_pda(&config, &id),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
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

    /// `register_guarantee` signed by the operator, plus the legacy mirror
    /// and the bridge entry on success.
    pub fn register(&mut self, args: LegacyGuaranteeArgs) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.register_guarantee_ix(&op.pubkey(), args.clone());
        let res = self.send(ix, &op);
        if res.is_ok() {
            self.bridge(&args);
        }
        res
    }

    /// Records the bridge entry of `args`, registered at its book's last
    /// seq, and writes its legacy mirror.
    pub fn bridge(&mut self, args: &LegacyGuaranteeArgs) {
        let k = agency_key(&args.agency_id);
        let s = self.book(&k).next_agency_seq - 1;
        BRIDGE.lock().unwrap().insert(args.id, (k, s));
        self.mirror_legacy(args);
    }

    /// `close_guarantee(id, CLOSE_RELEASED)` signed by the operator.
    pub fn close_guarantee(&mut self, id: [u8; 32]) -> TransactionResult {
        self.close_guarantee_reason(id, CLOSE_RELEASED)
    }

    /// `close_guarantee(id, reason)` signed by the operator. Bridge: the
    /// legacy mirror takes the record's covers and claims first, and a
    /// pending adjustment is cancelled by the operator in the same
    /// transaction (the ported close, step 2.7, drops it itself).
    pub fn close_guarantee_reason(&mut self, id: [u8; 32], reason: u8) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let mut ixs = vec![];
        // An id never registered: the legacy close alone (it fails).
        let known = BRIDGE.lock().unwrap().get(&id).copied();
        if let Some((k, s)) = known {
            self.sync_legacy_from_record(id);
            if self.record(&k, s).flags & G_FLAG_PENDING_ADJ != 0 {
                ixs.push(self.cancel_cover_adjustment_ix(&op.pubkey(), k, s));
            }
        }
        ixs.push(self.close_guarantee_reason_ix(&op.pubkey(), id, reason));
        let payer = self.payer.insecure_clone();
        let res = super::send_ixs(&mut self.svm, &ixs, &[&payer, &op]);
        if res.is_ok() && known.is_some() {
            self.sync_record(id);
        }
        res
    }

    /// Funds the reserve with exactly the cover and registers a guarantee
    /// (default leg only). Returns its args.
    pub fn funded_guarantee(
        &mut self,
        agency_id: [u8; 32],
        default_cover: u64,
    ) -> LegacyGuaranteeArgs {
        self.fund_reserve(default_cover);
        let args = guarantee_args(agency_id, default_cover, 0);
        self.register(args.clone()).expect("register_guarantee");
        args
    }

    pub fn guarantee(&self, id: &[u8; 32]) -> LegacyGuarantee {
        let acc = self
            .svm
            .get_account(&guarantee_pda(&self.pdas.config, id))
            .expect("guarantee");
        LegacyGuarantee::try_deserialize(&mut acc.data.as_slice()).expect("decode guarantee")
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

    /// Serializes `g` over its account (discriminator included).
    pub fn write_guarantee(&mut self, g: &LegacyGuarantee) {
        use anchor_lang::Discriminator;
        let mut data = LegacyGuarantee::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(g, &mut data).unwrap();
        let addr = guarantee_pda(&self.pdas.config, &g.id);
        self.write_raw(&addr, &data);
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
                guarantee: record_pda(&config, &c.k, c.s),
                claim_filing: filing_pda(&config, &c.k, c.s, &c.notice),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `approve_claim` of `c` for `c.amount`, signed by the admin.
    pub fn approve_claim(&mut self, c: Claim) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.approve_claim_ix(&admin.pubkey(), c, c.amount);
        self.send(ix, &admin)
    }

    /// `file_claim` signed by the operator (bridge mirror kept in step).
    pub fn file_claim(&mut self, c: Claim) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let ix = self.file_claim_ix(&op.pubkey(), c);
        let res = self.send(ix, &op);
        if res.is_ok() {
            self.sync_legacy(&c);
        }
        res
    }

    /// `pay_claim` to the configured payments account, signed by the operator
    /// (bridge mirror kept in step).
    pub fn pay_claim(&mut self, c: Claim) -> TransactionResult {
        let op = self.operator.insecure_clone();
        let payments = self.config().payments_account;
        let ix = self.pay_claim_ix(&op.pubkey(), c, &payments);
        let res = self.send(ix, &op);
        if res.is_ok() {
            self.sync_legacy(&c);
        }
        res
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

    /// Bridge: copies a claim's effects on the layout record (paid,
    /// provisions, open claims) into the `LegacyGuarantee` mirror, which
    /// `close_guarantee` still reads. No-op for a claim on
    /// a layout record directly.
    pub fn sync_legacy(&mut self, c: &Claim) {
        if c.id == [0; 32] {
            return;
        }
        let r = self.record(&c.k, c.s);
        let mut g = self.guarantee(&c.id);
        (g.default_paid, g.exit_paid) = (r.legs[0].paid, r.legs[1].paid);
        (g.provision_default, g.provision_exit) = (r.legs[0].provision, r.legs[1].provision);
        g.open_claims = r.open_claims;
        self.write_guarantee(&g);
    }

    /// Bridge: copies what the adjustment instructions changed on the record
    /// (covers, `refs_root`, adjustment times) into the `LegacyGuarantee`
    /// mirror, which `close_guarantee` still reads. Claims are copied by
    /// `sync_legacy` as they land, so a test's injected claim state stays.
    pub fn sync_legacy_from_record(&mut self, id: [u8; 32]) {
        let (k, s) = bridged(&id);
        let r = self.record(&k, s);
        let mut g = self.guarantee(&id);
        (g.default_cover, g.exit_cover) = (r.legs[0].cover, r.legs[1].cover);
        g.refs_hash = r.refs_root;
        g.cover_adjusted_at = r.cover_adjusted_at.into();
        g.cover_anniversary_at = r.cover_anniversary_at.into();
        self.write_guarantee(&g);
    }

    /// Bridge: copies what the legacy `close_guarantee` changed onto the
    /// layout record and moves its book as the ported close (step 2.7) will.
    pub fn sync_record(&mut self, id: [u8; 32]) {
        let (k, s) = bridged(&id);
        let g = self.guarantee(&id);
        let mut r = self.record(&k, s);
        if g.status == GUARANTEE_CLOSED && r.status != GUARANTEE_CLOSED {
            let mut b = self.book(&k);
            b.guarantee_count -= 1;
            b.remaining_cover_sum -= r.remaining_cover().unwrap();
            r.prev_status = r.status;
            r.status = GUARANTEE_CLOSED;
            r.close_reason = g.close_reason;
            r.closed_at = g.closed_at as u32;
            self.write_record(&k, s, &r);
            self.write_book(&b);
        }
    }

    /// Operator instructions for the pilot list, each valid in this order on
    /// a fresh fixture: contribute a fee, register a guarantee (on a reserve
    /// funded while building the list), file a claim on it, pay it, settle
    /// the payout, record a late settlement, close a guarantee (another one,
    /// registered while building the list: the close is still the bridge's,
    /// steps 2.6 and 2.7). Fresh ids on every call, so the list can be built
    /// many times.
    pub fn book_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let op = self.operator.insecure_clone();
        let cover = 10_000 * BRL;
        self.fund_reserve(cover);
        // Inflows wait for the first shares (ADR 0023): the list runs on a
        // reserve with holders.
        self.inject_shares(cover);
        let args = guarantee_args(unique_hash(), cover, 0);
        let k = agency_key(&args.agency_id);
        // Best effort: the list is also built mid-sequence (paused, under
        // covered), where this registration fails and so does its close.
        self.fund_reserve(BRL);
        let other = guarantee_args(args.agency_id, BRL, 0);
        let _ = self.register(other.clone());
        let seq = self.book(&k).next_agency_seq;
        let source = self.operator_brs(1_000 * BRL);
        let fee = self.contribute_fees_ix(self.fee_accounts(source), unique_hash(), 1_000 * BRL);
        let claim = Claim::at(k, seq, 1_000 * BRL);
        let payments = self.config().payments_account;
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
                "settle_payout",
                self.settle_payout_ix(&op.pubkey(), claim, unique_hash()),
                op.insecure_clone(),
            ),
            (
                "record_late_settlement",
                self.record_late_settlement_ix(&op.pubkey(), claim, unique_hash()),
                op.insecure_clone(),
            ),
            (
                "close_guarantee",
                self.close_guarantee_ix(&op.pubkey(), other.id),
                op.insecure_clone(),
            ),
        ]
    }
}
