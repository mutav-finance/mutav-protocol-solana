//! CPI depth budget (#165). Solana allows an instruction stack height of 5:
//! the top-level instruction plus 4 nested CPI levels (SIMD-0268 raises it
//! to 8, but its feature gate is not active on mainnet). Executed from a
//! Squads v4 vault transaction, MUTAV runs one level down, at height 2.
//!
//! The deepest path today is the owner's associated token account created
//! with `create_idempotent` (`capital::create_owner_ata`): MUTAV (1) → ATA
//! program (2) → System / Token (3) top-level, so 4 of 5 under Squads. These
//! tests pin that at 3 top-level: a new nested CPI (an adapter calling a
//! protocol that CPIs, a Token-2022 hook) fails here first, and its depth
//! under Squads has to be mapped before the budget is raised.
//! docs/architecture/components.md states the budget.

use anchor_spl::token::spl_token;
use litesvm::types::TransactionMetadata;
use mutav_tests::helpers::*;
use solana_signer::Signer;

/// The runtime's stack height limit (top-level included).
const MAX_STACK_HEIGHT: u32 = 5;
/// The levels a Squads v4 `vault_transaction_execute` adds above MUTAV.
const SQUADS_LEVELS: u32 = 1;
/// The deepest height a top-level MUTAV instruction may reach.
const MUTAV_BUDGET: u32 = 3;

/// The deepest stack height in `meta`, read twice: from the inner
/// instructions' `stack_height` and from the runtime's `invoke [N]` logs.
fn max_height(meta: &TransactionMetadata) -> u32 {
    let inner = meta
        .inner_instructions
        .iter()
        .flatten()
        .map(|ix| ix.stack_height as u32)
        .max()
        .unwrap_or(1);
    let logged = meta
        .logs
        .iter()
        .filter_map(|l| {
            let (_, n) = l.strip_prefix("Program ")?.split_once(" invoke [")?;
            n.strip_suffix(']')?.parse::<u32>().ok()
        })
        .max()
        .unwrap_or(0);
    assert_eq!(
        inner,
        logged,
        "inner instructions vs logs\n{}",
        meta.logs.join("\n")
    );
    inner
}

fn assert_budget(meta: &TransactionMetadata, what: &str) {
    assert!(MUTAV_BUDGET + SQUADS_LEVELS <= MAX_STACK_HEIGHT);
    let h = max_height(meta);
    assert!(
        h <= MUTAV_BUDGET,
        "{what}: height {h} top-level, {} under Squads (limit {MAX_STACK_HEIGHT})\n{}",
        h + SQUADS_LEVELS,
        meta.logs.join("\n")
    );
    // Not vacuous: the ATA create really nested System / Token under it.
    assert_eq!(h, MUTAV_BUDGET, "{what}: the ATA create path did not run");
}

#[test]
fn initialize_income_inbox_create_fits_under_squads() {
    let mut f = Fixture::uninitialized();
    let meta = f.initialize(f.init_args()).expect("initialize");
    assert_budget(&meta, "initialize");
}

#[test]
fn claim_shares_ata_create_fits_under_squads() {
    let mut f = Fixture::new();
    let a = f.investor(2_000 * BRL);
    let list = f.allowlist(&[a.pubkey()]);
    let (r, seq) = f.request_deposit(&a, &list, 2_000 * BRL);
    r.unwrap();
    f.fulfil_deposits(1, &[seq]).unwrap();
    // The empty shares account is closed, so the claim creates it again.
    let close = spl_token::instruction::close_account(
        &TOKEN_PROGRAM,
        &a.shares,
        &a.pubkey(),
        &a.pubkey(),
        &[],
    )
    .unwrap();
    send_ixs(&mut f.svm, &[close], &[&a.key]).expect("close the shares ATA");
    let meta = f.claim_shares(&a, seq).expect("claim");
    assert_eq!(f.balance(&a.shares), 2_000 * BRL);
    assert_budget(&meta, "claim_shares");
}
