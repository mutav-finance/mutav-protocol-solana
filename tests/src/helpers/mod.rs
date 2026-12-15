//! LiteSVM harness: program deployment with an upgrade authority, mock BRS
//! mints (classic SPL and Token-2022 with extensions), an initialized reserve
//! fixture, error and event assertions.

pub mod book;
pub mod capital;
pub mod external;
pub mod income;
pub mod mints;
pub mod products;
pub mod refs;
pub mod unsolicited;

pub use book::*;
pub use capital::*;
pub use external::*;
pub use income::*;
pub use products::*;
pub use unsolicited::*;

use std::path::PathBuf;

use anchor_lang::{
    event::EVENT_IX_TAG_LE,
    prelude::Pubkey,
    solana_program::{bpf_loader_upgradeable, instruction::Instruction},
    AccountDeserialize, AnchorDeserialize, Discriminator, InstructionData, ToAccountMetas,
};
use litesvm::{
    types::{FailedTransactionMetadata, TransactionMetadata, TransactionResult},
    LiteSVM,
};
use litesvm_token::{CreateAccount, CreateMint};
use mutav::{
    constants::*,
    errors::MutavError,
    state::{CapsInput, ProtocolConfig, ReserveConfig, VaultState},
    InitReserveArgs, InitializeProtocolArgs, ProtocolParam, ReserveParam,
};
use solana_instruction::error::InstructionError;
use solana_keypair::Keypair;
use solana_message::{Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_error::TransactionError;

/// Decimals of BRS (and of the mock BRS mint used in tests).
pub const BRS_DECIMALS: u8 = 6;
/// R$1.00 in BRS base units.
pub const BRL: u64 = 1_000_000;

/// The instructions sysvar, passed to every admin instruction (ADR 0034 §3).
pub const IX_SYSVAR: Pubkey =
    anchor_lang::prelude::pubkey!("Sysvar1nstructions1111111111111111111111111");

/// Classic SPL Token program id.
pub const TOKEN_PROGRAM: Pubkey = anchor_spl::token::ID;
/// Token-2022 program id.
pub const TOKEN_2022_PROGRAM: Pubkey = anchor_spl::token_2022::ID;

/// Path to a program built by `anchor build` (`target/deploy/<name>.so`).
/// Share identity (invariants.md §A, audit #5 R5P-4): every share minted is either outstanding, redeemed
/// by a fill or burned as surplus by `return_unsolicited`.
pub fn assert_share_identity(s: &VaultState) {
    assert_eq!(
        s.minted_shares_total - s.redeemed_shares_total - s.burned_surplus_shares_total,
        s.shares_outstanding,
        "minted {} - redeemed {} - burned surplus {} != shares_outstanding {}",
        s.minted_shares_total,
        s.redeemed_shares_total,
        s.burned_surplus_shares_total,
        s.shares_outstanding,
    );
}

pub fn program_so(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target/deploy")
        .join(format!("{name}.so"))
}

/// A fresh LiteSVM with `mutav.so` deployed under the upgradeable loader and a
/// funded payer that is also the program's upgrade authority.
///
/// Panics with a clear message if `anchor build` has not been run.
pub fn setup() -> (LiteSVM, Keypair) {
    let mut svm = LiteSVM::new();
    let so = program_so("mutav");
    let bytes = std::fs::read(&so)
        .unwrap_or_else(|e| panic!("read {}: {e}. Run `anchor build` first.", so.display()));
    svm.add_program(mutav::ID, &bytes).expect("deploy mutav.so");

    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 100_000_000_000)
        .expect("airdrop");
    set_upgrade_authority(&mut svm, Some(payer.pubkey()));
    (svm, payer)
}

/// `ProgramData` PDA of the mutav program.
pub fn program_data_address() -> Pubkey {
    Pubkey::find_program_address(&[mutav::ID.as_ref()], &bpf_loader_upgradeable::ID).0
}

/// Rewrites the upgrade authority in the `ProgramData` account. Metadata
/// layout: `u32` tag (3), `u64` slot, `Option<Pubkey>` (1 + 32 bytes).
pub fn set_upgrade_authority(svm: &mut LiteSVM, authority: Option<Pubkey>) {
    let addr = program_data_address();
    let mut acc = svm.get_account(&addr).expect("program data");
    match authority {
        Some(a) => {
            acc.data[12] = 1;
            acc.data[13..45].copy_from_slice(a.as_ref());
        }
        None => {
            acc.data[12] = 0;
            acc.data[13..45].fill(0);
        }
    }
    svm.set_account(addr, acc).expect("set program data");
}

/// Create a BRS-like mint: 6 decimals, with a freeze authority held by the
/// test (BRS issuers can freeze accounts). Classic SPL Token.
pub fn create_brs_mint(svm: &mut LiteSVM, payer: &Keypair, freeze_authority: &Pubkey) -> Pubkey {
    let mint_authority = payer.pubkey();
    CreateMint::new(svm, payer)
        .authority(&mint_authority)
        .freeze_authority(freeze_authority)
        .decimals(BRS_DECIMALS)
        .send()
        .expect("create BRS mint")
}

/// A token account for `mint` owned by `owner` holding `LOCKED_MIN_SHARES`:
/// what `init_reserve` takes from its payer (ADR 0038 d1). The fixture's
/// payer is the mint authority of every test mint.
pub fn locked_source(
    svm: &mut LiteSVM,
    payer: &Keypair,
    mint: &Pubkey,
    owner: &Pubkey,
    token_program: &Pubkey,
) -> Pubkey {
    let acc = create_token_account(svm, payer, mint, owner, token_program);
    let ix = anchor_spl::token_2022::spl_token_2022::instruction::mint_to(
        token_program,
        mint,
        &acc,
        &payer.pubkey(),
        &[],
        mutav::constants::LOCKED_MIN_SHARES,
    )
    .unwrap();
    // A mint whose new accounts start frozen cannot fund it; `init_reserve`
    // refuses such a mint before it would move anything.
    let _ = send_ix(svm, ix, &[payer]);
    acc
}

/// A token account for `mint` owned by `owner`, under `token_program`.
pub fn create_token_account(
    svm: &mut LiteSVM,
    payer: &Keypair,
    mint: &Pubkey,
    owner: &Pubkey,
    token_program: &Pubkey,
) -> Pubkey {
    if *token_program == TOKEN_2022_PROGRAM {
        return mints::create_token2022_account(svm, payer, mint, owner);
    }
    CreateAccount::new(svm, payer, mint)
        .owner(owner)
        .token_program_id(token_program)
        .send()
        .expect("create token account")
}

/// Sign with `signers` (first one pays) and send a single-instruction tx.
/// Expires the blockhash afterwards so an identical transaction can follow.
pub fn send_ix(svm: &mut LiteSVM, ix: Instruction, signers: &[&Keypair]) -> TransactionResult {
    send_ixs(svm, &[ix], signers)
}

/// Mirrors `INITIALIZE_COMPUTE_UNIT_LIMIT` in scripts/devnet/lib/compute.ts.
pub const INITIALIZE_COMPUTE_UNIT_LIMIT: u32 = 285_000;

/// `ComputeBudget::SetComputeUnitLimit(units)`.
pub fn set_compute_unit_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend_from_slice(&units.to_le_bytes());
    Instruction::new_with_bytes(
        anchor_lang::prelude::pubkey!("ComputeBudget111111111111111111111111111111"),
        &data,
        vec![],
    )
}

/// Sign and send several instructions in one transaction.
pub fn send_ixs(svm: &mut LiteSVM, ixs: &[Instruction], signers: &[&Keypair]) -> TransactionResult {
    let payer = signers[0].pubkey();
    let msg = Message::new_with_blockhash(ixs, Some(&payer), &svm.latest_blockhash());
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), signers).expect("sign");
    let res = svm.send_transaction(tx);
    svm.expire_blockhash();
    log_events(&res);
    res
}

thread_local! {
    static EVENT_LOG: std::cell::RefCell<Option<Vec<Vec<u8>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Starts recording, on this thread, the data of every event self-CPI
/// (tag ‖ discriminator ‖ body) of every successful transaction sent with
/// `send_ixs` or `Fixture::send_traced`, in order (ADR 0036 decision 14
/// replay tests).
pub fn record_events() {
    EVENT_LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
}

/// The events recorded since `record_events`.
pub fn recorded_events() -> Vec<Vec<u8>> {
    EVENT_LOG.with(|l| l.borrow().clone().unwrap_or_default())
}

fn log_events(res: &TransactionResult) {
    let Ok(meta) = res else { return };
    EVENT_LOG.with(|l| {
        if let Some(log) = l.borrow_mut().as_mut() {
            for ix in meta.inner_instructions.iter().flatten() {
                if ix.instruction.data.starts_with(EVENT_IX_TAG_LE) {
                    log.push(ix.instruction.data.clone());
                }
            }
        }
    });
}

/// Serialized size of a legacy transaction with `n_signers` signatures.
pub fn tx_size(ixs: &[Instruction], payer: &Pubkey, n_signers: usize) -> usize {
    let msg = Message::new(ixs, Some(payer));
    // shortvec length (1 byte for < 128) + signatures + message.
    1 + 64 * n_signers + msg.serialize().len()
}

/// Asserts the transaction failed with `err` from this program.
pub fn assert_mutav_err(res: TransactionResult, err: MutavError) {
    let code = anchor_lang::error::ERROR_CODE_OFFSET + err as u32;
    assert_custom_err(res, code, &format!("{err:?}"));
}

/// Asserts the transaction failed with Anchor framework error `code`.
pub fn assert_anchor_err(res: TransactionResult, err: anchor_lang::error::ErrorCode) {
    assert_custom_err(res, err as u32, &format!("{err:?}"));
}

fn assert_custom_err(res: TransactionResult, code: u32, name: &str) {
    match res {
        Ok(_) => panic!("expected {name} ({code}), transaction succeeded"),
        Err(FailedTransactionMetadata { err, meta }) => match err {
            TransactionError::InstructionError(_, InstructionError::Custom(c)) if c == code => {}
            other => panic!(
                "expected {name} ({code}), got {other:?}\nlogs:\n{}",
                meta.logs.join("\n")
            ),
        },
    }
}

/// Asserts an `init` failed because the account already exists (the system
/// program's `AccountAlreadyInUse`, custom error 0): the duplicate-key path of
/// every one-per-reference PDA (spec §3.5–§3.7, §3.11).
pub fn assert_already_in_use(res: TransactionResult) {
    match res {
        Ok(_) => panic!("expected account-already-in-use, transaction succeeded"),
        Err(FailedTransactionMetadata { err, meta }) => match err {
            TransactionError::InstructionError(_, InstructionError::Custom(0)) => {
                assert!(
                    meta.logs.iter().any(|l| l.contains("already in use")),
                    "custom 0 without an already-in-use log:\n{}",
                    meta.logs.join("\n")
                );
            }
            other => panic!(
                "expected account-already-in-use, got {other:?}\nlogs:\n{}",
                meta.logs.join("\n")
            ),
        },
    }
}

/// The current `Clock` sysvar.
pub fn clock(svm: &LiteSVM) -> anchor_lang::prelude::Clock {
    svm.get_sysvar::<anchor_lang::prelude::Clock>()
}

/// Moves the clock to `unix_timestamp` (slot unchanged).
pub fn set_time(svm: &mut LiteSVM, unix_timestamp: i64) {
    let mut c = clock(svm);
    c.unix_timestamp = unix_timestamp;
    svm.set_sysvar(&c);
}

/// Events of type `E` emitted with `emit_cpi!` in a transaction, in order.
pub fn events<E: AnchorDeserialize + Discriminator>(meta: &TransactionMetadata) -> Vec<E> {
    let mut out = Vec::new();
    for ix in meta.inner_instructions.iter().flatten() {
        let data = &ix.instruction.data;
        if let Some(rest) = data.strip_prefix(EVENT_IX_TAG_LE) {
            if let Some(body) = rest.strip_prefix(E::DISCRIMINATOR) {
                out.push(E::try_from_slice(body).expect("decode event"));
            }
        }
    }
    out
}

/// Every PDA of one reserve, and the protocol singleton.
#[derive(Clone, Copy, Debug)]
pub struct Pdas {
    /// `ProtocolConfig`: `["protocol"]`.
    pub protocol: Pubkey,
    /// The reserve's `ReserveConfig`: `["segment", index]`.
    pub config: Pubkey,
    pub state: Pubkey,
    pub authority: Pubkey,
    pub share_mint: Pubkey,
    pub reserve: Pubkey,
    pub pending_deposits: Pubkey,
    pub pending_redemptions: Pubkey,
    pub claims: Pubkey,
    pub unsolicited: Pubkey,
    pub locked_shares: Pubkey,
    pub event_authority: Pubkey,
}

impl Pdas {
    pub fn new(reserve_index: u32) -> Self {
        let pda = |seeds: &[&[u8]]| Pubkey::find_program_address(seeds, &mutav::ID).0;
        let config = reserve_pda(reserve_index);
        let c = config.as_ref();
        Self {
            protocol: pda(&[PROTOCOL_SEED]),
            config,
            state: pda(&[STATE_SEED, c]),
            authority: pda(&[AUTHORITY_SEED, c]),
            share_mint: pda(&[SHARE_MINT_SEED, c]),
            reserve: pda(&[RESERVE_SEED, c]),
            pending_deposits: pda(&[PENDING_DEPOSITS_SEED, c]),
            pending_redemptions: pda(&[PENDING_REDEMPTIONS_SEED, c]),
            claims: pda(&[CLAIMS_SEED, c]),
            unsolicited: pda(&[UNSOLICITED_SEED, c]),
            locked_shares: pda(&[LOCKED_SHARES_SEED, c]),
            event_authority: pda(&[b"__event_authority"]),
        }
    }
}

/// `ReserveConfig` of reserve `index`: `["segment", index LE]`.
pub fn reserve_pda(index: u32) -> Pubkey {
    Pubkey::find_program_address(&[SEGMENT_SEED, &index.to_le_bytes()], &mutav::ID).0
}

/// `ProtocolConfig`: `["protocol"]`.
pub fn protocol_pda() -> Pubkey {
    Pubkey::find_program_address(&[PROTOCOL_SEED], &mutav::ID).0
}

/// Test caps: the spec §8 proposed pilot values (not decided values).
pub fn test_caps() -> CapsInput {
    CapsInput {
        max_tvl: 100_000 * BRL,
        max_cover_per_guarantee: 30_000 * BRL,
        max_claim_per_call: 10_000 * BRL,
        max_claim_per_period: 20_000 * BRL,
        min_request: 1_000 * BRL,
        max_request: 30_000 * BRL,
        max_nav_move_bps: 100,
        stress_buffer: 0,
        max_queue_wait_secs: 0,
        max_reinstate_age: 0,
    }
}

/// Inputs to `initialize` other than the args.
pub struct InitAccounts {
    pub payer: Pubkey,
    pub upgrade_authority: Pubkey,
    pub reserve_mint: Pubkey,
    pub reserve_token_program: Pubkey,
    pub treasury: Pubkey,
    pub payments: Pubkey,
    /// The payer's reserve-mint account holding `LOCKED_MIN_SHARES`.
    pub locked_source: Pubkey,
}

/// The income inbox (ADR 0017): the vault authority's associated token
/// account for the reserve mint under its token program.
pub fn income_inbox_address(authority: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    anchor_spl::associated_token::get_associated_token_address_with_program_id(
        authority,
        mint,
        token_program,
    )
}

/// The arguments of the pilot `initialize`, split by `initialize` below
/// into `initialize_protocol` and `init_reserve(0)` (ADR 0033). The other
/// protocol and reserve fields take the plan defaults (D10–D12, D17).
#[derive(Clone, Debug)]
pub struct InitializeArgs {
    pub admin: Pubkey,
    pub operator: Pubkey,
    pub pauser: Pubkey,
    pub mutav_capital_wallet: Pubkey,
    pub coverage_ratio_bps: u16,
    pub fee_take_bps: u16,
    pub caps: CapsInput,
}

/// `ProtocolConfig.min_coverage_ratio_bps` and `.max_cover_adjust_bps_ceiling`
/// at init (plan D12).
pub const TEST_MIN_COVERAGE_RATIO_BPS: u16 = 1_000;
pub const TEST_MAX_COVER_ADJUST_BPS_CEILING: u16 = 5_000;
/// `ReserveConfig.settle_grace_secs` at init (plan D8).
pub const TEST_SETTLE_GRACE_SECS: i64 = 30 * 86_400;

impl InitializeArgs {
    pub fn protocol_args(&self) -> InitializeProtocolArgs {
        InitializeProtocolArgs {
            admin: self.admin,
            pauser: self.pauser,
            fee_take_bps: self.fee_take_bps,
            min_coverage_ratio_bps: TEST_MIN_COVERAGE_RATIO_BPS,
            max_cover_adjust_bps_ceiling: TEST_MAX_COVER_ADJUST_BPS_CEILING,
            rent_collector: Pubkey::default(),
        }
    }

    pub fn reserve_args(&self, reserve_index: u32) -> InitReserveArgs {
        InitReserveArgs {
            reserve_index,
            jurisdiction: *b"BR",
            operator: self.operator,
            mutav_capital_wallet: self.mutav_capital_wallet,
            coverage_ratio_bps: self.coverage_ratio_bps,
            caps: self.caps,
            product_mask: 0,
            risk_band_min: 0,
            risk_band_max: u8::MAX,
            settle_grace_secs: TEST_SETTLE_GRACE_SECS,
        }
    }
}

pub fn initialize_protocol_ix(
    payer: &Pubkey,
    upgrade_authority: &Pubkey,
    args: InitializeProtocolArgs,
) -> Instruction {
    Instruction::new_with_bytes(
        mutav::ID,
        &mutav::instruction::InitializeProtocol { args }.data(),
        mutav::accounts::InitializeProtocol {
            payer: *payer,
            upgrade_authority: *upgrade_authority,
            program_data: program_data_address(),
            protocol: protocol_pda(),
            system_program: anchor_lang::solana_program::system_program::ID,
            event_authority: Pdas::new(0).event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None),
    )
}

/// `["operator_key", key]` (audit #5 AV-P2-2).
pub fn operator_key_pda(key: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[OPERATOR_KEY_SEED, key.as_ref()], &mutav::ID).0
}

/// The marker addresses of the non-default `keys`, read-only: the remaining
/// accounts of the protocol-role instructions (audit #5 AV-P2-2).
pub fn operator_key_metas(keys: &[Pubkey]) -> Vec<anchor_lang::prelude::AccountMeta> {
    keys.iter()
        .filter(|k| **k != Pubkey::default())
        .map(|k| anchor_lang::prelude::AccountMeta::new_readonly(operator_key_pda(k), false))
        .collect()
}

pub fn init_reserve_ix(a: &InitAccounts, admin: &Pubkey, args: InitReserveArgs) -> Instruction {
    let p = Pdas::new(args.reserve_index);
    let operator_key = operator_key_pda(&args.operator);
    Instruction::new_with_bytes(
        mutav::ID,
        &mutav::instruction::InitReserve { args }.data(),
        mutav::accounts::InitReserve {
            admin: *admin,
            payer: a.payer,
            protocol: p.protocol,
            reserve_mint: a.reserve_mint,
            reserve_config: p.config,
            state: p.state,
            vault_authority: p.authority,
            share_mint: p.share_mint,
            reserve: p.reserve,
            pending_deposits: p.pending_deposits,
            pending_redemptions: p.pending_redemptions,
            claims: p.claims,
            unsolicited: p.unsolicited,
            income_inbox: income_inbox_address(
                &p.authority,
                &a.reserve_mint,
                &a.reserve_token_program,
            ),
            locked_shares: p.locked_shares,
            locked_source: a.locked_source,
            operator_key,
            treasury_account: a.treasury,
            payments_account: a.payments,
            reserve_token_program: a.reserve_token_program,
            share_token_program: TOKEN_PROGRAM,
            system_program: anchor_lang::solana_program::system_program::ID,
            associated_token_program: anchor_spl::associated_token::ID,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: p.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None),
    )
}

pub fn promote_reserve_ix(admin: &Pubkey, reserve_index: u32) -> Instruction {
    let p = Pdas::new(reserve_index);
    Instruction::new_with_bytes(
        mutav::ID,
        &mutav::instruction::PromoteReserve {}.data(),
        mutav::accounts::PromoteReserve {
            admin: *admin,
            protocol: p.protocol,
            reserve_config: p.config,
            state: p.state,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: p.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None),
    )
}

/// An LiteSVM with the program deployed, a BRS mint, MUTAV's treasury and
/// payments token accounts, role keys, and (after `initialize`) a reserve.
pub struct Fixture {
    pub svm: LiteSVM,
    /// Pays every transaction; also the program's upgrade authority.
    pub payer: Keypair,
    pub admin: Keypair,
    pub operator: Keypair,
    pub pauser: Keypair,
    pub mutav_capital_wallet: Keypair,
    pub freeze_authority: Keypair,
    pub reserve_mint: Pubkey,
    pub token_program: Pubkey,
    pub treasury_owner: Pubkey,
    pub payments_owner: Pubkey,
    pub treasury: Pubkey,
    pub payments: Pubkey,
    /// The payer's funded source for `init_reserve`'s locked shares.
    pub locked_source: Pubkey,
    pub pdas: Pdas,
}

impl Fixture {
    /// Everything except `initialize`, with a classic SPL BRS mint.
    pub fn uninitialized() -> Self {
        let (mut svm, payer) = setup();
        let freeze_authority = Keypair::new();
        let reserve_mint = create_brs_mint(&mut svm, &payer, &freeze_authority.pubkey());
        Self::with_mint(svm, payer, freeze_authority, reserve_mint, TOKEN_PROGRAM)
    }

    /// Everything except `initialize`, with a given mint.
    pub fn with_mint(
        mut svm: LiteSVM,
        payer: Keypair,
        freeze_authority: Keypair,
        reserve_mint: Pubkey,
        token_program: Pubkey,
    ) -> Self {
        let treasury_owner = Pubkey::new_unique();
        let payments_owner = Pubkey::new_unique();
        let treasury = create_token_account(
            &mut svm,
            &payer,
            &reserve_mint,
            &treasury_owner,
            &token_program,
        );
        let payments = create_token_account(
            &mut svm,
            &payer,
            &reserve_mint,
            &payments_owner,
            &token_program,
        );
        // The role keys hold SOL, as real ones do: the admin pays the
        // owner's token account when it cancels a deposit (ADR 0023).
        let locked_source = locked_source(
            &mut svm,
            &payer,
            &reserve_mint,
            &payer.pubkey(),
            &token_program,
        );
        let (admin, operator, pauser) = (Keypair::new(), Keypair::new(), Keypair::new());
        for k in [&admin, &operator, &pauser] {
            svm.airdrop(&k.pubkey(), 10_000_000_000).expect("airdrop");
        }
        Self {
            svm,
            payer,
            admin,
            operator,
            pauser,
            mutav_capital_wallet: Keypair::new(),
            freeze_authority,
            reserve_mint,
            token_program,
            treasury_owner,
            payments_owner,
            treasury,
            payments,
            locked_source,
            pdas: Pdas::new(0),
        }
    }

    /// The protocol and reserve 0, initialized with the default test args
    /// and promoted out of the sandbox.
    pub fn new() -> Self {
        let mut f = Self::uninitialized();
        f.initialize(f.init_args()).expect("initialize");
        f.promote().expect("promote_reserve");
        f
    }

    /// `promote_reserve(0)` signed by the admin.
    pub fn promote(&mut self) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        self.send(promote_reserve_ix(&admin.pubkey(), 0), &admin)
    }

    pub fn init_args(&self) -> InitializeArgs {
        InitializeArgs {
            admin: self.admin.pubkey(),
            operator: self.operator.pubkey(),
            pauser: self.pauser.pubkey(),
            mutav_capital_wallet: self.mutav_capital_wallet.pubkey(),
            coverage_ratio_bps: 10_000,
            fee_take_bps: 2_000,
            caps: test_caps(),
        }
    }

    pub fn init_accounts(&self) -> InitAccounts {
        InitAccounts {
            payer: self.payer.pubkey(),
            upgrade_authority: self.payer.pubkey(),
            reserve_mint: self.reserve_mint,
            reserve_token_program: self.token_program,
            treasury: self.treasury,
            payments: self.payments,
            locked_source: self.locked_source,
        }
    }

    /// Sends `initialize` with the same explicit compute-unit limit the deploy
    /// scripts use (`INITIALIZE_COMPUTE_UNIT_LIMIT`, scripts/devnet/lib/compute.ts):
    /// at opt-level "z" a Token-2022 initialize passes the 200k default.
    ///
    /// `initialize_protocol` then `init_reserve(0)` (signed by `args.admin`
    /// when it is the fixture's admin), in two transactions; the first
    /// failure is returned. The reserve stays in its sandbox.
    pub fn initialize(&mut self, args: InitializeArgs) -> TransactionResult {
        self.initialize_protocol(&args)?;
        self.init_reserve(&args)
    }

    /// `initialize_protocol` alone, signed by the payer (the upgrade
    /// authority).
    pub fn initialize_protocol(&mut self, args: &InitializeArgs) -> TransactionResult {
        let payer = self.payer.insecure_clone();
        let ix = initialize_protocol_ix(&payer.pubkey(), &payer.pubkey(), args.protocol_args());
        send_ix(&mut self.svm, ix, &[&payer])
    }

    /// `init_reserve(index)` on a fresh mint and money accounts, operated by
    /// `operator`; the fixture's admin signs.
    pub fn add_reserve(&mut self, index: u32, operator: Pubkey) -> TransactionResult {
        let payer = self.payer.insecure_clone();
        let mint = create_brs_mint(&mut self.svm, &payer, &Pubkey::new_unique());
        let mut account = || {
            create_token_account(
                &mut self.svm,
                &payer,
                &mint,
                &Pubkey::new_unique(),
                &TOKEN_PROGRAM,
            )
        };
        let (treasury, payments) = (account(), account());
        let locked_source = locked_source(
            &mut self.svm,
            &payer,
            &mint,
            &payer.pubkey(),
            &TOKEN_PROGRAM,
        );
        let accts = InitAccounts {
            payer: payer.pubkey(),
            upgrade_authority: payer.pubkey(),
            reserve_mint: mint,
            reserve_token_program: TOKEN_PROGRAM,
            treasury,
            payments,
            locked_source,
        };
        let admin = self.admin.pubkey();
        let mut args = self.init_args().reserve_args(index);
        args.operator = operator;
        let ix = init_reserve_ix(&accts, &admin, args);
        self.send_init(ix, &admin)
    }

    /// `init_reserve(0)` alone, with `args`' reserve fields.
    pub fn init_reserve(&mut self, args: &InitializeArgs) -> TransactionResult {
        let ix = init_reserve_ix(&self.init_accounts(), &args.admin, args.reserve_args(0));
        self.send_init(ix, &args.admin)
    }

    /// Sends an `init_reserve` instruction behind the compute-unit limit,
    /// signed by the payer and, when `admin` is the fixture's admin, by it.
    pub fn send_init(&mut self, ix: Instruction, admin: &Pubkey) -> TransactionResult {
        let payer = self.payer.insecure_clone();
        let admin_kp = self.admin.insecure_clone();
        let signers: Vec<&Keypair> = if *admin == admin_kp.pubkey() {
            vec![&payer, &admin_kp]
        } else {
            vec![&payer]
        };
        send_ixs(
            &mut self.svm,
            &[set_compute_unit_limit(INITIALIZE_COMPUTE_UNIT_LIMIT), ix],
            &signers,
        )
    }

    /// Sends `ix` paid by the payer and signed by `signer` too.
    pub fn send(&mut self, ix: Instruction, signer: &Keypair) -> TransactionResult {
        let payer = self.payer.insecure_clone();
        if signer.pubkey() == payer.pubkey() {
            send_ix(&mut self.svm, ix, &[&payer])
        } else {
            send_ix(&mut self.svm, ix, &[&payer, signer])
        }
    }

    /// The `OperatorKey` marker of `key`, if one exists (audit #5 AV-P2-2).
    pub fn operator_key(&self, key: &Pubkey) -> Option<mutav::state::OperatorKey> {
        let a = self.svm.get_account(&operator_key_pda(key))?;
        (a.owner == mutav::ID).then(|| {
            mutav::state::OperatorKey::try_deserialize(&mut a.data.as_slice()).expect("marker")
        })
    }

    /// Reserve 0's `ReserveConfig`.
    pub fn config(&self) -> ReserveConfig {
        let acc = self.svm.get_account(&self.pdas.config).expect("config");
        ReserveConfig::try_deserialize(&mut acc.data.as_slice()).expect("decode config")
    }

    pub fn protocol(&self) -> ProtocolConfig {
        let acc = self.svm.get_account(&self.pdas.protocol).expect("protocol");
        ProtocolConfig::try_deserialize(&mut acc.data.as_slice()).expect("decode protocol")
    }

    pub fn state(&self) -> VaultState {
        let acc = self.svm.get_account(&self.pdas.state).expect("state");
        VaultState::try_deserialize(&mut acc.data.as_slice()).expect("decode state")
    }

    /// A new BRS token account owned by `owner`.
    pub fn token_account(&mut self, owner: &Pubkey) -> Pubkey {
        let payer = self.payer.insecure_clone();
        let mint = self.reserve_mint;
        let tp = self.token_program;
        create_token_account(&mut self.svm, &payer, &mint, owner, &tp)
    }
}

// ---------------------------------------------------------------------------
// Admin instruction builders
// ---------------------------------------------------------------------------

/// Every `ReserveParam` at its current value in `c` (a no-op
/// `set_reserve_config`).
pub fn all_params(c: &ReserveConfig) -> Vec<ReserveParam> {
    use ReserveParam::*;
    let k = &c.caps;
    vec![
        CoverageRatioBps(c.coverage_ratio_bps),
        FeatureFlags(c.feature_flags),
        MutavCapitalWallet(c.mutav_capital_wallet),
        MaxTvl(k.max_tvl),
        MaxCoverPerGuarantee(k.max_cover_per_guarantee),
        MaxClaimPerCall(k.max_claim_per_call),
        MaxClaimPerPeriod(k.max_claim_per_period),
        MinRequest(k.min_request),
        MaxRequest(k.max_request),
        MaxNavMoveBps(k.max_nav_move_bps),
        StressBuffer(k.stress_buffer),
        MaxQueueWaitSecs(k.max_queue_wait_secs),
        MaxReinstateAge(k.max_reinstate_age),
        MaxCoverAdjustBps(k.max_cover_adjust_bps),
        MaxCoverAdjustUntil(c.max_cover_adjust_until),
        ProductMask(c.product_mask),
        RiskBandMin(c.risk_band_min),
        RiskBandMax(c.risk_band_max),
        CloseDelaySecs(c.close_delay_secs),
        SettleGraceSecs(c.settle_grace_secs),
        DisabledOps(c.disabled_ops),
        MaxNewCoverPerPeriod(k.max_new_cover_per_period),
        MaxOpenProvisions(k.max_open_provisions),
        MaxHeldBps(c.max_held_bps),
        MaxValueAgeSecs(c.max_value_age_secs),
    ]
}

/// The NAV bounds that accept every NAV.
pub const ANY_NAV: mutav::NavBounds = mutav::NavBounds {
    min: 0,
    max: u64::MAX,
};

impl Fixture {
    fn ix(&self, data: Vec<u8>, metas: Vec<anchor_lang::prelude::AccountMeta>) -> Instruction {
        Instruction::new_with_bytes(mutav::ID, &data, metas)
    }

    pub fn set_protocol_config_ix(
        &self,
        signer: &Pubkey,
        params: Vec<ProtocolParam>,
    ) -> Instruction {
        self.ix(
            mutav::instruction::SetProtocolConfig { params }.data(),
            mutav::accounts::SetProtocolConfig {
                admin: *signer,
                protocol: self.pdas.protocol,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `set_protocol_config(params)` signed by the admin. A loosening
    /// (ADR 0038 d7) goes through `loosen_protocol_config` instead.
    pub fn set_protocol_config(&mut self, params: Vec<ProtocolParam>) -> TransactionResult {
        let p = self.protocol();
        if params.iter().any(|x| x.loosens(&p)) {
            return self.loosen_protocol_config(params);
        }
        let admin = self.admin.insecure_clone();
        let ix = self.set_protocol_config_ix(&admin.pubkey(), params);
        self.send(ix, &admin)
    }

    pub fn set_config_ix(&self, signer: &Pubkey, params: Vec<ReserveParam>) -> Instruction {
        let c = self.config();
        self.ix(
            mutav::instruction::SetReserveConfig { params }.data(),
            mutav::accounts::SetReserveConfig {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                treasury_account: c.treasury_account,
                payments_account: c.payments_account,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    fn admin_role_metas(
        &self,
        signer: &Pubkey,
        keys: &[Pubkey],
    ) -> Vec<anchor_lang::prelude::AccountMeta> {
        let mut m = mutav::accounts::AdminRoleUpdate {
            admin: *signer,
            protocol: self.pdas.protocol,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        m.extend(operator_key_metas(keys));
        m
    }

    /// `propose_role`, or `propose_operator` for `ROLE_OPERATOR`.
    pub fn propose_role_ix(&self, signer: &Pubkey, role: u8, key: Pubkey) -> Instruction {
        if role == mutav::constants::ROLE_OPERATOR {
            return self.propose_operator_ix(signer, key);
        }
        self.ix(
            mutav::instruction::ProposeRole { role, key }.data(),
            self.admin_role_metas(signer, &[key]),
        )
    }

    pub fn propose_admin_ix(&self, signer: &Pubkey, key: Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::ProposeAdmin { key }.data(),
            self.admin_role_metas(signer, &[key]),
        )
    }

    /// `cancel_pending`, or `cancel_pending_operator` for `ROLE_OPERATOR`.
    pub fn cancel_pending_ix(&self, signer: &Pubkey, role: u8) -> Instruction {
        if role == mutav::constants::ROLE_OPERATOR {
            return self.cancel_pending_operator_ix(signer);
        }
        self.ix(
            mutav::instruction::CancelPending { role }.data(),
            mutav::accounts::CancelPending {
                authority: *signer,
                protocol: self.pdas.protocol,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn set_guardians_ix(&self, signer: &Pubkey, guardians: [Pubkey; 3]) -> Instruction {
        self.ix(
            mutav::instruction::SetGuardians { guardians }.data(),
            self.admin_role_metas(signer, &guardians),
        )
    }

    /// `accept_role` (the pauser), or `accept_operator` for
    /// `ROLE_OPERATOR`.
    pub fn accept_role_ix(&self, new_key: &Pubkey, role: u8) -> Instruction {
        if role == mutav::constants::ROLE_OPERATOR {
            let c = self.config();
            return self.accept_operator_ix(new_key, &c.treasury_account, &c.payments_account);
        }
        self.ix(
            mutav::instruction::AcceptRole { role }.data(),
            [
                mutav::accounts::AcceptRole {
                    new_key: *new_key,
                    protocol: self.pdas.protocol,
                    event_authority: self.pdas.event_authority,
                    program: mutav::ID,
                }
                .to_account_metas(None),
                operator_key_metas(&[*new_key]),
            ]
            .concat(),
        )
    }

    pub fn accept_operator_ix(
        &self,
        new_operator: &Pubkey,
        treasury_account: &Pubkey,
        payments_account: &Pubkey,
    ) -> Instruction {
        self.ix(
            mutav::instruction::AcceptOperator {}.data(),
            mutav::accounts::AcceptOperator {
                new_operator: *new_operator,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                treasury_account: *treasury_account,
                payments_account: *payments_account,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    fn operator_role_metas(&self, signer: &Pubkey) -> Vec<anchor_lang::prelude::AccountMeta> {
        mutav::accounts::OperatorRoleUpdate {
            admin: *signer,
            protocol: self.pdas.protocol,
            reserve_config: self.pdas.config,
            state: self.pdas.state,
            instructions_sysvar: crate::helpers::IX_SYSVAR,
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None)
    }

    /// `propose_operator`; the fixture's payer pays the marker's rent.
    pub fn propose_operator_ix(&self, signer: &Pubkey, key: Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::ProposeOperator { key }.data(),
            mutav::accounts::ProposeOperator {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                operator_key: operator_key_pda(&key),
                payer: self.payer.pubkey(),
                system_program: anchor_lang::solana_program::system_program::ID,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn cancel_pending_operator_ix(&self, signer: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::CancelPendingOperator {}.data(),
            self.operator_role_metas(signer),
        )
    }

    pub fn accept_admin_ix(&self, new_admin: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::AcceptAdmin {}.data(),
            [
                mutav::accounts::AcceptAdmin {
                    new_admin: *new_admin,
                    protocol: self.pdas.protocol,
                    instructions_sysvar: crate::helpers::IX_SYSVAR,
                    event_authority: self.pdas.event_authority,
                    program: mutav::ID,
                }
                .to_account_metas(None),
                operator_key_metas(&[*new_admin]),
            ]
            .concat(),
        )
    }

    /// A new key with 1 SOL.
    pub fn funded(&mut self) -> Keypair {
        let k = Keypair::new();
        self.svm.airdrop(&k.pubkey(), 1_000_000_000).unwrap();
        k
    }

    /// A funded guardian in slot 0, the other two empty.
    pub fn with_guardian(&mut self) -> Keypair {
        let admin = self.admin.insecure_clone();
        let g = self.funded();
        let d = Pubkey::default();
        let ix = self.set_guardians_ix(&admin.pubkey(), [g.pubkey(), d, d]);
        self.send(ix, &admin).expect("set_guardians");
        g
    }

    /// The admin proposes `key` for `role` and `key` accepts. A set pauser
    /// is first revoked through the config delay (audit #5 NEW-P2-1).
    pub fn handover(&mut self, role: u8, key: &Keypair) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let old = self.protocol().pauser;
        if role == ROLE_PAUSER && old != Pubkey::default() {
            let target = self.pdas.protocol;
            self.loosen(
                target,
                vec![mutav::PendingParam::RevokePauser { old }],
                None,
            )?;
        }
        let ix = self.propose_role_ix(&admin.pubkey(), role, key.pubkey());
        self.send(ix, &admin)?;
        // An operator accepts after the config delay (ADR 0040). The clock
        // stays there: time never runs backwards in a test.
        if role == ROLE_OPERATOR {
            self.pilot_ready("accept_operator");
        }
        let ix = self.accept_role_ix(&key.pubkey(), role);
        self.send(ix, key)
    }

    pub fn revoke_pauser_ix(&self, signer: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::RevokePauser {}.data(),
            mutav::accounts::RevokePauser {
                admin: *signer,
                protocol: self.pdas.protocol,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// The current money account `other_account` names for `kind`: the
    /// treasury for a payments destination, the payments account otherwise
    /// (not read for the rent collector).
    /// `other_account` of the destination instructions: the other money
    /// account for kinds 1-2, the `OperatorKey` marker of `new` for kind 4.
    pub fn destination_other(&self, kind: u8, new: &Pubkey) -> Pubkey {
        let c = self.config();
        if kind == DEST_COMPLIANCE {
            operator_key_pda(new)
        } else if kind == DEST_PAYMENTS {
            c.treasury_account
        } else {
            c.payments_account
        }
    }

    pub fn propose_destination_ix(&self, signer: &Pubkey, kind: u8, new: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::ProposeDestination { kind }.data(),
            mutav::accounts::ProposeDestination {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                new_account: *new,
                other_account: self.destination_other(kind, new),
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None)
            .into_iter()
            .chain(self.custody_metas(kind))
            .collect(),
        )
    }

    /// The remaining account of a custody destination (`DEST_CUSTODY`,
    /// ADR 0043): the reserve's external slot, writable. None otherwise.
    fn custody_metas(&self, kind: u8) -> Vec<anchor_lang::prelude::AccountMeta> {
        if kind == DEST_CUSTODY {
            vec![self.external_meta(true)]
        } else {
            vec![]
        }
    }

    /// `activate_pending_destination(kind)` of `new`; no signer.
    pub fn activate_destination_ix(&self, kind: u8, new: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::ActivatePendingDestination { kind }.data(),
            mutav::accounts::ActivatePendingDestination {
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                new_account: *new,
                other_account: self.destination_other(kind, new),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None)
            .into_iter()
            .chain(self.custody_metas(kind))
            .collect(),
        )
    }

    pub fn cancel_destination_ix(&self, signer: &Pubkey, kind: u8) -> Instruction {
        self.ix(
            mutav::instruction::CancelPendingDestination { kind }.data(),
            mutav::accounts::CancelPendingDestination {
                authority: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None)
            .into_iter()
            .chain(self.custody_metas(kind))
            .collect(),
        )
    }

    /// When the pending destination of `kind` may be activated (`0` = none).
    pub fn destination_at(&self, kind: u8) -> i64 {
        match kind {
            DEST_PAYMENTS => self.config().pending_payments_at,
            DEST_TREASURY => self.config().pending_treasury_at,
            DEST_COMPLIANCE => self.protocol().pending_compliance_at,
            DEST_CUSTODY => self.external().pending_custody_at,
            _ => self.protocol().pending_rent_collector_at,
        }
    }

    /// When the pending destination of `kind` expires (`0` = none).
    pub fn destination_expires_at(&self, kind: u8) -> i64 {
        match kind {
            DEST_PAYMENTS => self.config().pending_payments_expires_at,
            DEST_TREASURY => self.config().pending_treasury_expires_at,
            DEST_COMPLIANCE => self.protocol().pending_compliance_expires_at,
            DEST_CUSTODY => self.external().pending_custody_expires_at,
            _ => self.protocol().pending_rent_collector_expires_at,
        }
    }

    /// The admin proposes `new` for `kind` (unless it is already the pending
    /// key), the clock moves to its activation time, and anyone activates
    /// it. Returns the activation.
    pub fn install_destination(&mut self, kind: u8, new: &Pubkey) -> TransactionResult {
        let pending = match kind {
            DEST_PAYMENTS => self.config().pending_payments_account,
            DEST_TREASURY => self.config().pending_treasury_account,
            DEST_COMPLIANCE => self.protocol().pending_compliance_account,
            DEST_CUSTODY => self.external().pending_custody_account,
            _ => self.protocol().pending_rent_collector,
        };
        if pending != *new {
            let admin = self.admin.insecure_clone();
            let ix = self.propose_destination_ix(&admin.pubkey(), kind, new);
            self.send(ix, &admin)?;
        }
        let at = self.destination_at(kind);
        if clock(&self.svm).unix_timestamp < at {
            set_time(&mut self.svm, at);
        }
        let payer = self.payer.insecure_clone();
        let ix = self.activate_destination_ix(kind, new);
        self.send(ix, &payer)
    }

    /// Moves the clock to the pending admin's `ready_at` (ADR 0034
    /// decision 7), if it is later.
    pub fn wait_for_admin_delay(&mut self) {
        self.pilot_ready("accept_admin");
    }

    /// Moves the clock to the time a delayed instruction may run:
    /// `activate_pending_destination`, `accept_admin` (ADR 0034 decision 7),
    /// `accept_operator` (ADR 0040) and `activate_config_change`. Every other
    /// name is left alone. Callers of `pilot_instructions` call it before
    /// sending each entry.
    pub fn pilot_ready(&mut self, name: &str) {
        let at = match name {
            "activate_pending_destination" => [DEST_PAYMENTS, DEST_TREASURY, DEST_RENT_COLLECTOR]
                .iter()
                .map(|&k| self.destination_at(k))
                .max()
                .unwrap_or(0),
            "accept_admin" => self.protocol().pending_admin_ready_at,
            // ADR 0040: the ready time is the expiry less the window.
            "accept_operator" => self.config().pending_operator_expires_at - HANDOVER_WINDOW_SECS,
            "activate_config_change" => {
                let a = self
                    .svm
                    .get_account(&pending_config_pda(&self.pdas.protocol));
                a.map(|a| {
                    mutav::state::PendingConfigChange::try_deserialize(&mut a.data.as_slice())
                        .expect("pending config")
                        .ready_at
                })
                .unwrap_or(0)
            }
            _ => return,
        };
        warp_to(self, at);
    }

    pub fn set_allowlist_root_ix(&self, signer: &Pubkey, root: [u8; 32]) -> Instruction {
        self.ix(
            mutav::instruction::SetAllowlistRoot { root }.data(),
            mutav::accounts::SetAllowlistRoot {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn pause_ix(&self, signer: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::Pause {}.data(),
            mutav::accounts::Pause {
                signer: *signer,
                protocol: self.pdas.protocol,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn unpause_ix(&self, signer: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::Unpause {}.data(),
            mutav::accounts::Unpause {
                admin: *signer,
                protocol: self.pdas.protocol,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn revoke_operator_ix(&self, signer: &Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::RevokeOperator {}.data(),
            mutav::accounts::RevokeOperator {
                signer: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    /// `refresh` then `set_config(params)` signed by the admin, in one
    /// transaction, as `/admin` composes it (a change of `c`, the NAV-move
    /// bound or the stress buffer needs a `refresh` in the same slot).
    /// `refresh` + `set_reserve_config(params)` signed by the admin. A
    /// loosening (ADR 0038 d7) goes through `loosen_config` instead.
    pub fn set_config(&mut self, params: Vec<ReserveParam>) -> TransactionResult {
        let c = self.config();
        if params.iter().any(|p| p.loosens(&c)) {
            return self.loosen_config(params);
        }
        let ix = self.set_config_ix(&self.admin.pubkey(), params);
        let admin = self.admin.insecure_clone();
        let payer = self.payer.insecure_clone();
        let refresh = self.refresh_ix();
        send_ixs(&mut self.svm, &[refresh, ix], &[&payer, &admin])
    }

    /// `set_config(params)` alone, without a `refresh` first.
    pub fn set_config_alone(&mut self, params: Vec<ReserveParam>) -> TransactionResult {
        let ix = self.set_config_ix(&self.admin.pubkey(), params);
        let admin = self.admin.insecure_clone();
        self.send(ix, &admin)
    }
}

// ---------------------------------------------------------------------------
// ADR 0038: pending config changes, exposure limits, withdrawn filings
// ---------------------------------------------------------------------------

/// `["pending_config", target]`.
pub fn pending_config_pda(target: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[PENDING_CONFIG_SEED, target.as_ref()], &mutav::ID).0
}

impl Fixture {
    pub fn propose_config_change_ix(
        &self,
        signer: &Pubkey,
        target: Pubkey,
        params: Vec<mutav::PendingParam>,
    ) -> Instruction {
        // An external-slot param takes the slot, writable (ADR 0043).
        let slot = if params.iter().any(|p| p.is_external()) {
            vec![self.external_meta(true)]
        } else {
            vec![]
        };
        self.ix(
            mutav::instruction::ProposeConfigChange { target, params }.data(),
            mutav::accounts::ProposeConfigChange {
                admin: *signer,
                payer: self.payer.pubkey(),
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                pending_config: pending_config_pda(&target),
                system_program: anchor_lang::solana_program::system_program::ID,
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None)
            .into_iter()
            .chain(slot)
            .collect(),
        )
    }

    /// The external slot as the remaining account of activating or
    /// cancelling the pending change of `target`, when it carries a param
    /// for the slot (ADR 0043).
    fn pending_slot_metas(&self, target: &Pubkey) -> Vec<anchor_lang::prelude::AccountMeta> {
        let Some(a) = self.svm.get_account(&pending_config_pda(target)) else {
            return vec![];
        };
        match mutav::state::PendingConfigChange::try_deserialize(&mut a.data.as_slice()) {
            Ok(p) if p.params.iter().any(|x| x.is_external()) => vec![self.external_meta(true)],
            _ => vec![],
        }
    }

    /// `activate_config_change` for `target`, with the book of `agency_key`
    /// when the change sets an exposure limit. Paid back to the fixture's
    /// payer (the proposer). A protocol target also takes every
    /// `ReserveConfig` (a `Guardian` param checks the operator keys).
    pub fn activate_config_change_ix(
        &self,
        target: Pubkey,
        agency_key: Option<[u8; 16]>,
    ) -> Instruction {
        let c = self.config();
        let mut metas = mutav::accounts::ActivateConfigChange {
            protocol: self.pdas.protocol,
            reserve_config: self.pdas.config,
            state: self.pdas.state,
            treasury_account: c.treasury_account,
            payments_account: c.payments_account,
            book: agency_key.map(|k| crate::helpers::book::book_pda(&self.pdas.config, &k)),
            pending_config: pending_config_pda(&target),
            payer: self.payer.pubkey(),
            event_authority: self.pdas.event_authority,
            program: mutav::ID,
        }
        .to_account_metas(None);
        // A guardian change passes the new key's marker (audit #5 AV-P2-2).
        if let Some(a) = self.svm.get_account(&pending_config_pda(&target)) {
            let p = mutav::state::PendingConfigChange::try_deserialize(&mut a.data.as_slice())
                .expect("pending config");
            let keys: Vec<Pubkey> = p
                .params
                .iter()
                .filter_map(|x| match x {
                    mutav::state::PendingParam::Guardian { key, .. } => Some(*key),
                    _ => None,
                })
                .collect();
            metas.extend(operator_key_metas(&keys));
        }
        metas.extend(self.pending_slot_metas(&target));
        self.ix(mutav::instruction::ActivateConfigChange {}.data(), metas)
    }

    pub fn cancel_config_change_ix(&self, signer: &Pubkey, target: Pubkey) -> Instruction {
        self.ix(
            mutav::instruction::CancelConfigChange {}.data(),
            mutav::accounts::CancelConfigChange {
                authority: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                pending_config: pending_config_pda(&target),
                payer: self.payer.pubkey(),
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None)
            .into_iter()
            .chain(self.pending_slot_metas(&target))
            .collect(),
        )
    }

    /// Proposes `params` on `target`, waits out the delay, activates (after a
    /// `refresh` in the same transaction for a reserve), then puts the clock back, so a
    /// test's timeline is unchanged. Returns the activation.
    pub fn loosen(
        &mut self,
        target: Pubkey,
        params: Vec<mutav::PendingParam>,
        agency_key: Option<[u8; 16]>,
    ) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.propose_config_change_ix(&admin.pubkey(), target, params);
        self.send(ix, &admin)?;
        let now = clock(&self.svm).unix_timestamp;
        let delay = self.protocol().config_delay();
        set_time(&mut self.svm, now + delay);
        let payer = self.payer.insecure_clone();
        // Only a reserve change needs the same-slot refresh.
        let mut ixs = vec![self.activate_config_change_ix(target, agency_key)];
        if target != self.pdas.protocol {
            ixs.insert(0, self.refresh_ix());
        }
        let res = send_ixs(&mut self.svm, &ixs, &[&payer]);
        if res.is_err() {
            // A refused activation leaves the slot pending: clear it.
            let ix = self.cancel_config_change_ix(&admin.pubkey(), target);
            self.send(ix, &admin).expect("clear the refused change");
        }
        set_time(&mut self.svm, now);
        res
    }

    /// A loosening `set_reserve_config` through the delayed path.
    pub fn loosen_config(&mut self, params: Vec<ReserveParam>) -> TransactionResult {
        let target = self.pdas.config;
        self.loosen(
            target,
            params
                .into_iter()
                .map(mutav::PendingParam::Reserve)
                .collect(),
            None,
        )
    }

    /// A loosening `set_protocol_config` through the delayed path.
    pub fn loosen_protocol_config(&mut self, params: Vec<ProtocolParam>) -> TransactionResult {
        let target = self.pdas.protocol;
        self.loosen(
            target,
            params
                .into_iter()
                .map(mutav::PendingParam::Protocol)
                .collect(),
            None,
        )
    }

    pub fn set_agency_exposure_limit_ix(
        &self,
        signer: &Pubkey,
        agency_key: [u8; 16],
        limit: u64,
    ) -> Instruction {
        self.ix(
            mutav::instruction::SetAgencyExposureLimit { agency_key, limit }.data(),
            mutav::accounts::SetAgencyExposureLimit {
                admin: *signer,
                protocol: self.pdas.protocol,
                reserve_config: self.pdas.config,
                state: self.pdas.state,
                book: crate::helpers::book::book_pda(&self.pdas.config, &agency_key),
                instructions_sysvar: crate::helpers::IX_SYSVAR,
                event_authority: self.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn set_agency_exposure_limit(
        &mut self,
        agency_key: [u8; 16],
        limit: u64,
    ) -> TransactionResult {
        let admin = self.admin.insecure_clone();
        let ix = self.set_agency_exposure_limit_ix(&admin.pubkey(), agency_key, limit);
        self.send(ix, &admin)
    }
}

// ---------------------------------------------------------------------------
// Account injection and the pilot instruction set (spec §14.7)
// ---------------------------------------------------------------------------

impl Fixture {
    /// Raw bytes of an account (discriminator included).
    pub fn raw(&self, addr: &Pubkey) -> Vec<u8> {
        self.svm.get_account(addr).expect("account").data
    }

    /// `VaultState`'s bytes with `event_seq` and `event_hash` zeroed: what an
    /// instruction that only emits events must leave unchanged.
    pub fn raw_state_but_events(&self) -> Vec<u8> {
        let mut raw = self.raw(&self.pdas.state);
        raw[1120..1160].fill(0);
        raw
    }

    /// Overwrites an account's data in place, as a newer binary (or a test)
    /// could. Length and owner are kept.
    pub fn write_raw(&mut self, addr: &Pubkey, data: &[u8]) {
        let mut acc = self.svm.get_account(addr).expect("account");
        assert_eq!(acc.data.len(), data.len(), "injected length");
        acc.data.copy_from_slice(data);
        self.svm.set_account(*addr, acc).expect("set_account");
    }

    /// Serializes `c` over the config account (discriminator included).
    pub fn write_config(&mut self, c: &ReserveConfig) {
        let mut data = ReserveConfig::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(c, &mut data).unwrap();
        let addr = self.pdas.config;
        self.write_raw(&addr, &data);
    }

    /// Serializes `p` over the protocol account (discriminator included).
    pub fn write_protocol(&mut self, p: &ProtocolConfig) {
        let mut data = ProtocolConfig::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(p, &mut data).unwrap();
        let addr = self.pdas.protocol;
        self.write_raw(&addr, &data);
    }

    /// Serializes `s` over the state account (discriminator included).
    pub fn write_state(&mut self, s: &VaultState) {
        let mut data = VaultState::DISCRIMINATOR.to_vec();
        anchor_lang::AnchorSerialize::serialize(s, &mut data).unwrap();
        let addr = self.pdas.state;
        self.write_raw(&addr, &data);
    }

    /// One valid call of every instruction that exists after `initialize`,
    /// in an order where each succeeds on a fresh fixture. Each entry is
    /// `(name, instruction, signer)`. Extend this list as instructions land:
    /// padding, version and earmark tests walk it. The operator instructions
    /// come first, before the role handover and `revoke_operator` replace the
    /// operator.
    pub fn pilot_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let mut out = self.book_instructions();
        out.extend(self.income_instructions());
        out.extend(self.unsolicited_instructions());
        out.extend(self.capital_instructions());
        out.extend(self.admin_instructions());
        out
    }

    fn admin_instructions(&mut self) -> Vec<(&'static str, Instruction, Keypair)> {
        let admin = self.admin.insecure_clone();
        let c = self.config();

        // Tightening: applies at once (ADR 0038 d7). The loosening of the
        // same fields goes through the pending config change below.
        let set_config = self.set_config_ix(
            &admin.pubkey(),
            vec![ReserveParam::MaxTvl(c.caps.max_tvl - 1)],
        );
        let p = self.protocol();
        let set_protocol_config = self.set_protocol_config_ix(
            &admin.pubkey(),
            vec![ProtocolParam::FeeTakeBps(p.fee_take_bps - 1)],
        );
        let k = crate::helpers::book::unique_agency_key();
        self.ready_to_register(k);
        let (rc, pc) = (self.pdas.config, self.pdas.protocol);
        let loosen_reserve = vec![mutav::PendingParam::Reserve(ReserveParam::MaxTvl(
            c.caps.max_tvl,
        ))];
        // Revoking the pauser waits the config delay too (audit #5
        // NEW-P2-1), alone in its proposal (R5P-1); `revoke_pauser` and
        // `propose_role` then run with no pauser set.
        let loosen_protocol = vec![mutav::PendingParam::RevokePauser { old: p.pauser }];

        // A payments proposal is vetoed; a treasury proposal is activated
        // after its delay (`pilot_ready`), at the end of the list.
        let new_payments = self.token_account(&Pubkey::new_unique());
        let new_treasury = self.token_account(&Pubkey::new_unique());

        let (op, pa, ad) = (Keypair::new(), Keypair::new(), Keypair::new());
        for k in [&op, &pa, &ad] {
            self.svm
                .airdrop(&k.pubkey(), 1_000_000_000)
                .expect("airdrop");
        }
        let guardian = Pubkey::new_unique();
        let a = admin.pubkey();
        vec![
            ("set_reserve_config", set_config, admin.insecure_clone()),
            (
                "set_protocol_config",
                set_protocol_config,
                admin.insecure_clone(),
            ),
            (
                "set_agency_exposure_limit",
                self.set_agency_exposure_limit_ix(&admin.pubkey(), k, 50_000 * BRL),
                admin.insecure_clone(),
            ),
            (
                "propose_config_change",
                self.propose_config_change_ix(&admin.pubkey(), rc, loosen_reserve),
                admin.insecure_clone(),
            ),
            (
                "cancel_config_change",
                self.cancel_config_change_ix(&admin.pubkey(), rc),
                admin.insecure_clone(),
            ),
            (
                "propose_config_change",
                self.propose_config_change_ix(&admin.pubkey(), pc, loosen_protocol),
                admin.insecure_clone(),
            ),
            (
                "propose_operator",
                self.propose_role_ix(&a, ROLE_OPERATOR, op.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "accept_operator",
                self.accept_role_ix(&op.pubkey(), ROLE_OPERATOR),
                op.insecure_clone(),
            ),
            (
                "set_guardians",
                self.set_guardians_ix(&a, [guardian, Pubkey::default(), Pubkey::default()]),
                admin.insecure_clone(),
            ),
            (
                "propose_destination",
                self.propose_destination_ix(&a, DEST_PAYMENTS, &new_payments),
                admin.insecure_clone(),
            ),
            (
                "cancel_pending_destination",
                self.cancel_destination_ix(&a, DEST_PAYMENTS),
                admin.insecure_clone(),
            ),
            (
                "propose_destination",
                self.propose_destination_ix(&a, DEST_TREASURY, &new_treasury),
                admin.insecure_clone(),
            ),
            (
                "set_allowlist_root",
                self.set_allowlist_root_ix(&admin.pubkey(), [7; 32]),
                admin.insecure_clone(),
            ),
            (
                "pause",
                self.pause_ix(&admin.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "unpause",
                self.unpause_ix(&admin.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "revoke_operator",
                self.revoke_operator_ix(&admin.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "propose_admin",
                self.propose_admin_ix(&a, ad.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "activate_config_change",
                self.activate_config_change_ix(pc, None),
                self.payer.insecure_clone(),
            ),
            (
                "revoke_pauser",
                self.revoke_pauser_ix(&a),
                admin.insecure_clone(),
            ),
            (
                "propose_role",
                self.propose_role_ix(&a, ROLE_PAUSER, pa.pubkey()),
                admin.insecure_clone(),
            ),
            (
                "cancel_pending",
                self.cancel_pending_ix(&a, ROLE_PAUSER),
                admin.insecure_clone(),
            ),
            (
                "activate_pending_destination",
                self.activate_destination_ix(DEST_TREASURY, &new_treasury),
                self.payer.insecure_clone(),
            ),
            ("accept_admin", self.accept_admin_ix(&ad.pubkey()), ad),
        ]
    }
}

// ---------------------------------------------------------------------------
// Token movements and freezes
// ---------------------------------------------------------------------------

/// A token-program CPI made inside a transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenMove {
    Transfer(u64),
    MintTo(u64),
    Burn(u64),
}

/// Every SPL Token / Token-2022 `transfer`, `transfer_checked`, `mint_to`
/// (checked or not) and `burn` (checked or not) among the inner
/// instructions, in order. `keys` are the transaction's account keys.
pub fn token_moves(meta: &TransactionMetadata, keys: &[Pubkey]) -> Vec<TokenMove> {
    let mut out = vec![];
    for ix in meta.inner_instructions.iter().flatten() {
        let program = keys[ix.instruction.program_id_index as usize];
        if program != TOKEN_PROGRAM && program != TOKEN_2022_PROGRAM {
            continue;
        }
        let d = &ix.instruction.data;
        let amount = || u64::from_le_bytes(d[1..9].try_into().unwrap());
        match d[0] {
            3 | 12 => out.push(TokenMove::Transfer(amount())),
            7 | 14 => out.push(TokenMove::MintTo(amount())),
            8 | 15 => out.push(TokenMove::Burn(amount())),
            _ => {}
        }
    }
    out
}

impl Fixture {
    /// Like `send`, also returning the transaction's account keys (for
    /// `token_moves`).
    pub fn send_traced(
        &mut self,
        ix: Instruction,
        signer: &Keypair,
    ) -> (TransactionResult, Vec<Pubkey>) {
        let payer = self.payer.insecure_clone();
        let signers: Vec<&Keypair> = if signer.pubkey() == payer.pubkey() {
            vec![&payer]
        } else {
            vec![&payer, signer]
        };
        // init_reserve's worst case (~203k, marker bump search) is over the
        // 200k default; the composers give it the same limit.
        let msg = Message::new_with_blockhash(
            &[set_compute_unit_limit(INITIALIZE_COMPUTE_UNIT_LIMIT), ix],
            Some(&payer.pubkey()),
            &self.svm.latest_blockhash(),
        );
        let keys = msg.account_keys.clone();
        let tx =
            VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &signers).expect("sign");
        let res = self.svm.send_transaction(tx);
        self.svm.expire_blockhash();
        log_events(&res);
        (res, keys)
    }

    /// Freezes or thaws a BRS token account (the test holds the mint's
    /// freeze authority, as a BRS issuer would).
    pub fn set_frozen(&mut self, account: &Pubkey, frozen: bool) {
        use anchor_spl::token::spl_token::instruction::{freeze_account, thaw_account};
        let auth = self.freeze_authority.insecure_clone();
        let build = if frozen { freeze_account } else { thaw_account };
        let ix = build(
            &TOKEN_PROGRAM,
            account,
            &self.reserve_mint,
            &auth.pubkey(),
            &[],
        )
        .unwrap();
        self.send(ix, &auth).expect("freeze/thaw");
    }
}
