//! `file_claim`, `pay_claim`, `settle_payout` and `record_late_settlement`
//! on the layout record (spec §3.6, §3.7, §4, §5.4; ADR 0003, ADR 0036; plan
//! §3.4, step 2.5): AgencyBook writers 3 and 4, `EXHAUSTED`, the product's
//! category and rule checks, the claims tail and the post-adjustment
//! cooldown.

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    coverage::{Coverage, CoverageInputs},
    errors::MutavError,
    events::{
        AgencyBookDrift, ClaimFiled, ClaimPaid, GuaranteeState, LateSettlementRecorded,
        PayoutSettled,
    },
    hashing::state_hash,
    state::{ReserveConfig, VaultState},
};
use mutav_tests::helpers::*;
use proptest::{prelude::*, test_runner::FileFailurePersistence};
use solana_keypair::Keypair;
use solana_signer::Signer;

const DAY: i64 = 86_400;
const T: i64 = 1_760_000_000;

/// A reserve holding exactly `capital` with one guarantee of covers
/// `[default_cover, exit_cover, 0, 0]` registered as the record `(k, 0)`.
fn book(capital: u64, default_cover: u64, exit_cover: u64) -> (Fixture, [u8; 16]) {
    let mut f = Fixture::new();
    // `capital` in all, the locked minimum included (ADR 0038 d1).
    f.fund_reserve(capital - LOCKED_MIN_SHARES);
    let k = unique_agency_key();
    f.ready_to_register(k);
    f.register_layout(layout_args(k, 0, [default_cover, exit_cover, 0, 0]))
        .expect("register");
    (f, k)
}

/// A default-leg claim on the record `(k, 0)`.
fn on(k: [u8; 16], amount: u64) -> Claim {
    Claim::at(k, 0, amount)
}

fn coverage(c: &ReserveConfig, s: &VaultState) -> Coverage {
    Coverage::compute(&CoverageInputs {
        brs_balance: s.brs_balance,
        remaining_cover_total: s.remaining_cover_total,
        coverage_ratio_bps: c.coverage_ratio_bps,
        provisions: s.provisions,
        stress_buffer: c.caps.stress_buffer,
        ..Default::default()
    })
    .unwrap()
}

fn stranger_signers(f: &Fixture) -> Vec<Keypair> {
    vec![
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        Keypair::new(),
    ]
}

/// The one `GuaranteeState` of `meta` is the record `(k, s)` as it is now.
fn assert_guarantee_state(f: &Fixture, meta: &litesvm::types::TransactionMetadata, c: &Claim) {
    let ev = events::<GuaranteeState>(meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    let raw = f.raw(&record_pda(&f.pdas.config, &c.k, c.s));
    assert_eq!(
        (e.reserve, e.agency_key, e.agency_seq),
        (f.pdas.config, c.k, c.s)
    );
    assert_eq!(&e.record[..], &raw[8..]);
    assert_eq!(
        e.state_hash,
        state_hash(&f.pdas.config, &c.k, c.s, &e.record)
    );
    assert_eq!(e.mutation_seq, f.state().mutation_seq);
}

/// Replaces the account `from` by `to` in `ix`.
fn swap(ix: &mut anchor_lang::solana_program::instruction::Instruction, from: Pubkey, to: Pubkey) {
    let at = ix.accounts.iter().position(|m| m.pubkey == from).unwrap();
    ix.accounts[at].pubkey = to;
}

/// Writes the record `(k, 0)` with `edit` applied.
fn edit_record(f: &mut Fixture, k: &[u8; 16], edit: impl FnOnce(&mut mutav::state::Guarantee)) {
    let mut g = f.record(k, 0);
    edit(&mut g);
    f.write_record(k, 0, &g);
}

// ---------------------------------------------------------------------------
// file_claim
// ---------------------------------------------------------------------------

#[test]
fn file_claim_books_the_provision() {
    let (mut f, k) = book(30_000 * BRL, 20_000 * BRL, 10_000 * BRL);
    set_time(&mut f.svm, T);
    let before = f.state();
    let c = on(k, 6_000 * BRL)
        .leg(LEG_EXIT)
        .category(CAT_LEGAL_COSTS)
        .accrued_until(T as u32 - 5);
    let meta = f.file_claim(c).expect("file");

    let x = f.claim_filing(&c);
    assert_eq!(
        (x.version, x.leg, x.category, x.status, x.flags),
        (
            PROGRAM_LAYOUT_VERSION,
            LEG_EXIT,
            CAT_LEGAL_COSTS,
            CLAIM_FILED,
            0
        )
    );
    assert_ne!(x.bump, 0);
    assert_eq!(x.guarantee, record_pda(&f.pdas.config, &k, 0));
    assert_eq!(
        (
            x.notice_ref_hash,
            x.provision,
            x.filed_at,
            x.accrued_until_ts
        ),
        (c.notice, 6_000 * BRL, T as u32, T as u32 - 5)
    );
    assert_eq!((x.settlement_hash, x._reserved), ([0; 32], [0; 20]));
    // The first version of the filing (ADR 0021 decision 8).
    assert_eq!((x.revision, x.approved_amount), (0, 0));

    let g = f.record(&k, 0);
    assert_eq!((g.legs[1].provision, g.legs[0].provision), (6_000 * BRL, 0));
    assert_eq!((g.open_claims, g.live_filings), (1, 1));
    let s = f.state();
    assert_eq!(s.provisions, 6_000 * BRL);
    assert_eq!(s.mutation_seq, before.mutation_seq + 1);
    // Not counted twice (invariant 6): stable assets and cover unchanged.
    assert_eq!(s.brs_balance, before.brs_balance);
    assert_eq!(s.remaining_cover_total, before.remaining_cover_total);
    assert_eq!(s.coverage_required, before.coverage_required);
    // Writer 3: the book's provisions move with the reserve's.
    let b = f.book(&k);
    assert_eq!(
        (b.provisions_sum, b.remaining_cover_sum),
        (6_000 * BRL, 30_000 * BRL)
    );

    let ev = events::<ClaimFiled>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.agency_key, e.agency_seq),
        (f.pdas.config, T, k, 0)
    );
    assert_eq!(
        (e.leg, e.category, e.amount, e.notice_ref_hash),
        (LEG_EXIT, CAT_LEGAL_COSTS, 6_000 * BRL, c.notice)
    );
    assert_eq!(
        (e.accrued_until_ts, e.request_complete_ts, e.debt_calc_hash),
        (T as u32 - 5, T as u32 - 5, c.debt_calc_hash)
    );
    assert_eq!(
        (e.provisions_after, e.coverage_required_after),
        (s.provisions, s.coverage_required)
    );
    assert_guarantee_state(&f, &meta, &c);
}

/// Demo step: "a filed claim lowers NAV". 100,000 shares at NAV 1.00; a
/// R$2,000 claim filed today lowers NAV to 0.98 immediately, before any
/// payment, while `stable_assets` is unchanged.
#[test]
fn demo_filed_claim_lowers_nav() {
    let (mut f, k) = book(100_000 * BRL, 20_000 * BRL, 0);
    assert_eq!(f.nav(), NAV_SCALE);
    let stable = coverage(&f.config(), &f.state()).stable_assets;

    f.file_claim(on(k, 2_000 * BRL)).expect("file");
    assert_eq!(f.nav(), 980_000_000); // 0.98
    assert_eq!(coverage(&f.config(), &f.state()).stable_assets, stable);
}

#[test]
fn file_claim_is_bounded_by_the_unprovisioned_cover_on_the_leg() {
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 5_000 * BRL);
    // leg_cover − leg_paid − leg_provision, one base unit above, then exact.
    assert_mutav_err(
        f.file_claim(on(k, 10_000 * BRL + 1)),
        MutavError::ExceedsRemainingCover,
    );
    f.file_claim(on(k, 4_000 * BRL)).unwrap();
    assert_mutav_err(
        f.file_claim(on(k, 6_000 * BRL + 1)),
        MutavError::ExceedsRemainingCover,
    );
    f.file_claim(on(k, 6_000 * BRL))
        .expect("rest of the default leg");
    assert_mutav_err(f.file_claim(on(k, 1)), MutavError::ExceedsRemainingCover);
    // The exit leg is separate.
    f.file_claim(on(k, 5_000 * BRL).leg(LEG_EXIT)).unwrap();
    let g = f.record(&k, 0);
    assert_eq!(
        (g.legs[0].provision, g.legs[1].provision, g.open_claims),
        (10_000 * BRL, 5_000 * BRL, 3)
    );
    assert_eq!(f.state().provisions, 15_000 * BRL);
    assert_eq!(f.book(&k).provisions_sum, 15_000 * BRL);
}

#[test]
fn file_claim_rejects_bad_parameters() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let before = f.raw(&f.pdas.state);
    assert_mutav_err(f.file_claim(on(k, 0)), MutavError::InvalidParameter);
    // Leg ids are 1..=4: 0 and 5+ name no leg.
    for leg in [0, MAX_LEGS as u8 + 1, u8::MAX] {
        assert_mutav_err(
            f.file_claim(on(k, BRL).leg(leg)),
            MutavError::InvalidParameter,
        );
    }
    let mut c = on(k, BRL);
    c.debt_calc_hash = [0; 32];
    assert_mutav_err(f.file_claim(c), MutavError::InvalidParameter);
    assert_mutav_err(
        f.file_claim(on(k, BRL).accrued_until(0)),
        MutavError::InvalidParameter,
    );
    assert_eq!(f.raw(&f.pdas.state), before);
}

#[test]
fn file_claim_takes_only_the_categories_of_the_leg() {
    // Product 1 v1 (plan D10): leg 1 takes categories 1, 2, 7; leg 2 takes
    // 1, 2, 3, 4, 6, 7; legs 3 and 4 nothing. Early termination (5) is in no
    // mask; 0 and codes past the mask are never categories.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 10_000 * BRL);
    edit_record(&mut f, &k, |g| g.flags |= G_FLAG_RETURNED);
    let refused = [
        (LEG_DEFAULT, 0),
        (LEG_DEFAULT, CAT_DAMAGE),
        (LEG_DEFAULT, CAT_LEGAL_COSTS),
        (LEG_DEFAULT, CAT_EARLY_TERMINATION),
        (LEG_DEFAULT, CAT_RECOVERY_COSTS),
        (LEG_EXIT, CAT_EARLY_TERMINATION),
        (LEG_EXIT, 0),
        (LEG_EXIT, 8),
        (LEG_EXIT, 31),
        (LEG_EXIT, 32),
        (LEG_EXIT, u8::MAX),
        (3, CAT_UNPAID_OBLIGATION),
        (4, CAT_OTHER),
    ];
    for (leg, cat) in refused {
        assert_mutav_err(
            f.file_claim(on(k, BRL).leg(leg).category(cat)),
            MutavError::CategoryNotAllowed,
        );
    }
    let allowed = [
        (LEG_DEFAULT, CAT_UNPAID_OBLIGATION),
        (LEG_DEFAULT, CAT_CHARGES),
        (LEG_DEFAULT, CAT_OTHER),
        (LEG_EXIT, CAT_UNPAID_OBLIGATION),
        (LEG_EXIT, CAT_CHARGES),
        (LEG_EXIT, CAT_DAMAGE),
        (LEG_EXIT, CAT_LEGAL_COSTS),
        (LEG_EXIT, CAT_RECOVERY_COSTS),
        (LEG_EXIT, CAT_OTHER),
    ];
    for (leg, cat) in allowed {
        f.file_claim(on(k, BRL).leg(leg).category(cat))
            .unwrap_or_else(|e| panic!("leg {leg} category {cat}: {:?}", e.err));
    }
    assert_eq!(f.record(&k, 0).open_claims, allowed.len() as u16);
}

#[test]
fn damage_and_recovery_need_the_asset_returned() {
    // `RULE_REQUIRES_RETURN` (categories 3 and 6): refused until the record
    // carries `RETURNED` (written by `record_liability_end`, see
    // `lifecycle.rs`; injected here).
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 10_000 * BRL);
    for cat in [CAT_DAMAGE, CAT_RECOVERY_COSTS] {
        assert_mutav_err(
            f.file_claim(on(k, BRL).leg(LEG_EXIT).category(cat)),
            MutavError::AssetNotReturned,
        );
    }
    // A category without the rule files.
    f.file_claim(on(k, BRL).leg(LEG_EXIT).category(CAT_LEGAL_COSTS))
        .unwrap();
    edit_record(&mut f, &k, |g| g.flags |= G_FLAG_RETURNED);
    for cat in [CAT_DAMAGE, CAT_RECOVERY_COSTS] {
        f.file_claim(on(k, BRL).leg(LEG_EXIT).category(cat))
            .expect("returned");
    }
}

#[test]
fn an_accrual_claim_stops_at_the_liability_end() {
    // `RULE_ACCRUAL_WITHIN_LIABILITY` (categories 1, 2, 7): once a liability
    // end is recorded, the debt may not accrue past it.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 10_000 * BRL);
    set_time(&mut f.svm, T);
    // No end recorded: any accrual date.
    f.file_claim(on(k, BRL).accrued_until(u32::MAX)).unwrap();
    let end = (T - 10 * DAY) as u32;
    edit_record(&mut f, &k, |g| {
        g.status = GUARANTEE_ENDED;
        g.liability_end_ts = end;
    });
    for cat in [CAT_UNPAID_OBLIGATION, CAT_CHARGES, CAT_OTHER] {
        assert_mutav_err(
            f.file_claim(on(k, BRL).category(cat).accrued_until(end + 1)),
            MutavError::AccruedAfterLiabilityEnd,
        );
        f.file_claim(on(k, BRL).category(cat).accrued_until(end))
            .expect("up to the end");
    }
    // Legal costs carry no accrual rule.
    f.file_claim(
        on(k, BRL)
            .leg(LEG_EXIT)
            .category(CAT_LEGAL_COSTS)
            .accrued_until(end + 1),
    )
    .expect("no accrual rule");
}

#[test]
fn an_ended_guarantee_takes_claims_until_the_tail_ends() {
    // ENDING / ENDED: claims until `liability_end_ts + claims_tail_secs`
    // (365 days for product 1 v1), inclusive.
    let tail = product_v1().claims_tail_secs;
    for status in [GUARANTEE_ENDING, GUARANTEE_ENDED] {
        let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 0);
        let end = T as u32;
        edit_record(&mut f, &k, |g| {
            g.status = status;
            g.liability_end_ts = end;
        });
        set_time(&mut f.svm, T + tail);
        f.file_claim(on(k, BRL)).expect("the tail's last second");
        set_time(&mut f.svm, T + tail + 1);
        assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::ClaimsTailEnded);
    }
}

#[test]
fn file_claim_needs_a_guarantee_that_takes_claims() {
    for status in [GUARANTEE_CLOSED, GUARANTEE_EXHAUSTED] {
        let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
        edit_record(&mut f, &k, |g| g.status = status);
        assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::GuaranteeNotActive);
    }
}

#[test]
fn a_retired_product_still_takes_claims() {
    // A signed guarantee keeps its product's terms (ADR 0035).
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let pauser = f.pauser.insecure_clone();
    let ix = f.retire_product_ix(&pauser.pubkey(), 1, 1);
    f.send(ix, &pauser).unwrap();
    f.file_claim(on(k, BRL)).expect("retired product");
}

#[test]
fn the_same_notice_files_once() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    assert_already_in_use(f.file_claim(c.amount(2 * BRL)));
    assert_eq!(f.state().provisions, BRL);
}

#[test]
fn file_claim_rejects_a_non_operator() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    for s in stranger_signers(&f) {
        let ix = f.file_claim_ix(&s.pubkey(), on(k, BRL));
        assert_mutav_err(f.send(ix, &s), MutavError::Unauthorized);
    }
}

#[test]
fn the_operator_never_pays_the_filing_rent() {
    // Plan D28: a separate payer.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let op = f.operator.insecure_clone();
    let mut ix = f.file_claim_ix(&op.pubkey(), on(k, BRL));
    swap(&mut ix, f.payer.pubkey(), op.pubkey());
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidParameter);
}

#[test]
fn file_claim_works_while_paused_and_under_covered() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    s.brs_balance = 0;
    f.write_state(&s);
    f.file_claim(on(k, BRL)).expect("never gated");
}

#[test]
fn the_book_of_another_agency_is_refused() {
    // One `agency_key` feeds the book and guarantee seeds (plan §4): another
    // agency's book fails the seeds, for the filing and the payment.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let other = unique_agency_key();
    f.open_book(other).unwrap();
    let c = on(k, BRL);
    let op = f.operator.insecure_clone();
    let (own, foreign) = (
        book_pda(&f.pdas.config, &k),
        book_pda(&f.pdas.config, &other),
    );
    let mut ix = f.file_claim_ix(&op.pubkey(), c);
    swap(&mut ix, own, foreign);
    let before = (f.raw(&own), f.raw(&foreign), f.raw(&f.pdas.state));
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    f.file_claim(c).unwrap();
    let payments = f.config().payments_account;
    let mut ix = f.pay_claim_ix(&op.pubkey(), c, &payments);
    swap(&mut ix, own, foreign);
    assert_anchor_err(
        f.send(ix, &op),
        anchor_lang::error::ErrorCode::ConstraintSeeds,
    );
    assert_eq!(f.raw(&foreign), before.1, "foreign book untouched");
}

// ---------------------------------------------------------------------------
// pay_claim
// ---------------------------------------------------------------------------

#[test]
fn pay_claim_pays_the_payments_account_and_releases_the_provision() {
    let (mut f, k) = book(30_000 * BRL, 20_000 * BRL, 10_000 * BRL);
    let c = on(k, 5_000 * BRL);
    f.file_claim(c).unwrap();
    set_time(&mut f.svm, 1_770_000_000);
    let payments = f.config().payments_account;
    let seq_before = f.state().mutation_seq;
    let meta = f.pay_claim(c).expect("pay");

    assert_eq!(f.balance(&payments), 5_000 * BRL);
    assert_eq!(f.balance(&f.pdas.reserve), 25_000 * BRL);

    let g = f.record(&k, 0);
    assert_eq!(
        (g.legs[0].paid, g.legs[0].provision, g.open_claims),
        (5_000 * BRL, 0, 0)
    );
    // The filing stays live until it is closed for rent (step 2.8).
    assert_eq!((g.status, g.live_filings), (GUARANTEE_ACTIVE, 1));

    let s = f.state();
    assert_eq!(s.brs_balance, 25_000 * BRL);
    assert_eq!(s.provisions, 0);
    assert_eq!(s.remaining_cover_total, 25_000 * BRL);
    assert_eq!(s.coverage_required, 25_000 * BRL);
    assert_eq!(s.claims_paid_total, 5_000 * BRL);
    assert_eq!(s.claim_window_paid(), 5_000 * BRL as u128);
    assert_eq!(s.claim_day_anchor, 1_770_000_000 / 86_400);
    assert_eq!(s.mutation_seq, seq_before + 1);
    // Writer 4: the book falls with the reserve.
    let b = f.book(&k);
    assert_eq!(
        (b.remaining_cover_sum, b.provisions_sum, b.guarantee_count),
        (25_000 * BRL, 0, 1)
    );

    let x = f.claim_filing(&c);
    assert_eq!(
        (x.version, x.status, x.leg, x.flags),
        (PROGRAM_LAYOUT_VERSION, CLAIM_PAID, LEG_DEFAULT, 0)
    );
    assert_eq!((x.provision, x.approved_amount), (5_000 * BRL, 0));
    assert_eq!((x.settlement_hash, x._reserved), ([0; 32], [0; 20]));

    let ev = events::<ClaimPaid>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.agency_key, e.agency_seq),
        (f.pdas.config, 1_770_000_000, k, 0)
    );
    assert_eq!(
        (e.leg, e.amount, e.notice_ref_hash, e.payments_account),
        (LEG_DEFAULT, 5_000 * BRL, c.notice, payments)
    );
    assert!(events::<AgencyBookDrift>(&meta).is_empty());
    assert_guarantee_state(&f, &meta, &c);
}

#[test]
fn pay_claim_pays_exactly_the_provision() {
    // ADR 0021: the payment is the filing's provision, stated by the caller;
    // any other amount is refused and nothing moves.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 10_000 * BRL);
    let c = on(k, 2_000 * BRL);
    f.file_claim(c).unwrap();
    for wrong in [0, 2_000 * BRL - 1, 2_000 * BRL + 1, 9_000 * BRL, u64::MAX] {
        assert_mutav_err(
            f.pay_claim(c.amount(wrong)),
            MutavError::ExpectedAmountMismatch,
        );
    }
    assert_eq!(f.state().brs_balance, 30_000 * BRL);
    let meta = f.pay_claim(c).expect("exactly the provision");
    let g = f.record(&k, 0);
    assert_eq!((g.legs[0].paid, g.legs[0].provision), (2_000 * BRL, 0));
    assert_eq!(f.state().provisions, 0);
    // The event carries the totals after the payment.
    let s = f.state();
    let ev = events::<ClaimPaid>(&meta);
    assert_eq!(ev[0].leg, LEG_DEFAULT, "the leg comes from the filing");
    assert_eq!(
        (
            ev[0].provisions_after,
            ev[0].coverage_required_after,
            ev[0].window_paid,
            ev[0].brs_balance_after,
            ev[0].claims_paid_total
        ),
        (
            s.provisions,
            s.coverage_required,
            2_000 * BRL,
            s.brs_balance,
            2_000 * BRL
        )
    );
}

#[test]
fn a_zero_provision_is_never_paid() {
    // `file_claim` refuses 0; a zero provision (injected) is refused too.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    let mut x = f.claim_filing(&c);
    x.provision = 0;
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.pay_claim(c.amount(0)), MutavError::InvalidParameter);
}

#[test]
fn paying_every_leg_in_full_exhausts_the_guarantee() {
    let (mut f, k) = book(30_000 * BRL, 8_000 * BRL, 2_000 * BRL);
    let a = on(k, 8_000 * BRL);
    f.file_claim(a).unwrap();
    f.pay_claim(a).expect("exactly the leg");
    // One leg paid in full: still active, the other leg takes claims.
    assert_eq!(f.record(&k, 0).status, GUARANTEE_ACTIVE);
    assert_mutav_err(f.file_claim(on(k, 1)), MutavError::ExceedsRemainingCover);
    let b = on(k, 2_000 * BRL).leg(LEG_EXIT);
    f.file_claim(b).unwrap();
    let meta = f.pay_claim(b).expect("the rest");
    let g = f.record(&k, 0);
    assert_eq!((g.status, g.open_claims), (GUARANTEE_EXHAUSTED, 0));
    assert_eq!(g.remaining_cover().unwrap(), 0);
    // `EXHAUSTED` is not `CLOSED`: the guarantee still counts (plan §4).
    assert_eq!(f.state().active_guarantees, 1);
    assert_eq!(
        (f.book(&k).guarantee_count, f.book(&k).remaining_cover_sum),
        (1, 0)
    );
    assert_guarantee_state(&f, &meta, &b);
    assert_mutav_err(
        f.file_claim(on(k, 1).leg(LEG_EXIT)),
        MutavError::GuaranteeNotActive,
    );
}

#[test]
fn an_ended_guarantee_paid_in_full_is_exhausted_too() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    set_time(&mut f.svm, T);
    edit_record(&mut f, &k, |g| {
        g.status = GUARANTEE_ENDED;
        g.liability_end_ts = T as u32;
    });
    let c = on(k, 10_000 * BRL).accrued_until(T as u32);
    f.file_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_eq!(f.record(&k, 0).status, GUARANTEE_EXHAUSTED);
}

#[test]
fn pay_claim_cannot_take_another_open_filings_provision() {
    // Two open filings on one leg (6k + 4k = the whole 10k cover). Each pays
    // exactly its own provision, so neither can take the other's.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 0);
    let a = on(k, 6_000 * BRL);
    let b = on(k, 4_000 * BRL);
    f.file_claim(a).unwrap();
    f.file_claim(b).unwrap();
    assert_mutav_err(
        f.pay_claim(a.amount(6_000 * BRL + 1)),
        MutavError::ExpectedAmountMismatch,
    );
    f.pay_claim(a).expect("its own provision's worth");
    f.pay_claim(b).expect("the other filing still pays in full");
    let g = f.record(&k, 0);
    assert_eq!(
        (g.legs[0].paid, g.legs[0].provision, g.open_claims),
        (10_000 * BRL, 0, 0)
    );
}

#[test]
fn pay_claim_surfaces_a_broken_leg_invariant_instead_of_masking_it() {
    // ADR 0014: the bound uses checked subtraction. If the leg's other
    // provisions already exceed its remaining cover (invariant 2 broken,
    // injected here), the payment fails with `MathOverflow`, not a clamp.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 0);
    let a = on(k, 6_000 * BRL);
    let b = on(k, 4_000 * BRL);
    f.file_claim(a).unwrap();
    f.file_claim(b).unwrap();
    edit_record(&mut f, &k, |g| g.legs[0].paid = 7_000 * BRL); // 3k < b's 4k
    assert_mutav_err(f.pay_claim(a), MutavError::MathOverflow);
}

#[test]
fn pay_claim_only_to_the_payments_account() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    let op = f.operator.insecure_clone();
    let stranger = f.token_account(&op.pubkey());
    for dest in [f.config().treasury_account, stranger] {
        let ix = f.pay_claim_ix(&op.pubkey(), c, &dest);
        assert_mutav_err(f.send(ix, &op), MutavError::InvalidPaymentsAccount);
    }
    assert_eq!(f.state().brs_balance, 10_000 * BRL);
    f.pay_claim(c).expect("to payments_account");
}

#[test]
fn pay_claim_per_call_cap_at_the_boundary() {
    // Test caps: R$10k per call. Above it only an approval of the exact
    // amount lets the reserve pay (ADR 0021). The approval is injected here
    // to test `pay_claim`'s check on its own: `approve_claim` refuses any
    // amount but the provision (`approve_claim.rs`).
    let (mut f, k) = book(40_000 * BRL, 30_000 * BRL, 0);
    // The admin raises the period cap so the window does not bind here.
    f.set_config(vec![mutav::ReserveParam::MaxClaimPerPeriod(30_000 * BRL)])
        .unwrap();
    let at = on(k, 10_000 * BRL);
    f.file_claim(at).unwrap();
    f.pay_claim(at).expect("exactly the per-call cap");
    assert_eq!(f.claim_filing(&at).flags, 0);

    let over = on(k, 10_000 * BRL + 1);
    f.file_claim(over).unwrap();
    assert_mutav_err(f.pay_claim(over), MutavError::ClaimCallCapExceeded);
    // An approval of any other amount does not count.
    for approved in [10_000 * BRL, 10_000 * BRL + 2, u64::MAX] {
        let mut x = f.claim_filing(&over);
        x.approved_amount = approved;
        f.write_claim_filing(&over, &x);
        assert_mutav_err(f.pay_claim(over), MutavError::ClaimCallCapExceeded);
    }
    let mut x = f.claim_filing(&over);
    x.approved_amount = 10_000 * BRL + 1;
    f.write_claim_filing(&over, &x);
    f.pay_claim(over).expect("approved exactly");
    assert_eq!(f.state().claims_paid_total, 20_000 * BRL + 1);
    // Paid on the admin's approval: recorded on the filing.
    assert_eq!(f.claim_filing(&over).flags, PAYOUT_ADMIN_PATH);
}

#[test]
fn pay_claim_per_period_cap_over_31_sliding_days() {
    // Test caps: R$20k per 31-day window (ADR 0019): the payments of the
    // last 31 UTC days, this one included. Two guarantees of one agency:
    // records `(k, 0)` and `(k, 1)`.
    let (mut f, k) = book(60_000 * BRL, 30_000 * BRL, 0);
    f.register_layout(layout_args(k, 1, [30_000 * BRL, 0, 0, 0]))
        .unwrap();
    let t0 = 1_700_006_400; // the start of a UTC day
    set_time(&mut f.svm, t0);

    let claims: Vec<Claim> = [
        (0, 10_000 * BRL),
        (0, 9_000 * BRL),
        (1, 1_000 * BRL + 1),
        (1, 1_000 * BRL),
        (1, 1_000 * BRL),
        (1, 9_000 * BRL),
    ]
    .iter()
    .map(|&(s, a)| Claim::at(k, s, a))
    .collect();
    for c in &claims {
        f.file_claim(*c).unwrap();
    }
    f.pay_claim(claims[0]).unwrap();
    // Day 15: R$9k more is still inside the window with the first.
    set_time(&mut f.svm, t0 + 15 * DAY);
    f.pay_claim(claims[1]).unwrap();
    // R$19k paid: R$1k + 1 base unit is over, R$1k is exactly the cap.
    assert_mutav_err(f.pay_claim(claims[2]), MutavError::ClaimPeriodCapExceeded);
    f.pay_claim(claims[3]).expect("exactly the period cap");

    // The last second of day 30: the day-0 payment is still in the window.
    set_time(&mut f.svm, t0 + 31 * DAY - 1);
    assert_mutav_err(f.pay_claim(claims[4]), MutavError::ClaimPeriodCapExceeded);
    // Day 31: the day-0 R$10k leaves; the day-15 R$10k stays.
    set_time(&mut f.svm, t0 + 31 * DAY);
    f.pay_claim(claims[4]).expect("day 0 left the window");
    f.pay_claim(claims[5]).expect("R$20k in the last 31 days");
    assert_eq!(f.state().claim_window_paid(), 20_000 * BRL as u128);
    // One book for both records.
    let b = f.book(&k);
    assert_eq!(b.remaining_cover_sum, 30_000 * BRL);
    assert_eq!(b.provisions_sum, 1_000 * BRL + 1);
}

#[test]
fn pay_claim_is_idempotent_per_notice() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    let before = f.state();
    // The filing records the payment: a second call finds it `Paid`.
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNotFiled);
    assert_eq!(f.state().brs_balance, before.brs_balance);
    assert_eq!(f.state().claims_paid_total, BRL);
}

#[test]
fn pay_claim_needs_a_filed_claim() {
    let (mut f, k) = book(20_000 * BRL, 10_000 * BRL, 10_000 * BRL);
    // No filing for this notice.
    assert_mutav_err(f.pay_claim(on(k, BRL)), MutavError::ClaimNotFiled);

    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    // The leg comes from the filing, not the caller: the `Claim` helper's
    // leg is not on the wire.
    f.pay_claim(c.leg(LEG_EXIT))
        .expect("leg read from the filing");
    assert_eq!(f.record(&k, 0).legs[0].paid, BRL);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();

    // A filing that is no longer `Filed`.
    let mut x = f.claim_filing(&c);
    x.status = CLAIM_PAID;
    f.write_claim_filing(&c, &x);
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNotFiled);
}

#[test]
fn pay_claim_needs_liquid_brs() {
    // Rule 7: a claim is paid from liquid BRS only. Liquid BRS below the
    // amount is injected (the reserve token account still holds it).
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, 5_000 * BRL);
    f.file_claim(c).unwrap();
    let mut s = f.state();
    s.brs_balance = 5_000 * BRL - 1;
    f.write_state(&s);
    assert_mutav_err(f.pay_claim(c), MutavError::InsufficientLiquidBalance);
    let mut s = f.state();
    s.brs_balance = 5_000 * BRL;
    f.write_state(&s);
    f.pay_claim(c).expect("exactly the liquid balance");
    assert_eq!(f.state().brs_balance, 0);
}

#[test]
fn paying_at_c_one_leaves_free_capital_unchanged() {
    // Invariant 7: stable_assets and remaining_cover_total fall by the same
    // amount.
    let (mut f, k) = book(50_000 * BRL, 30_000 * BRL, 0);
    let c = on(k, 7_000 * BRL);
    f.file_claim(c).unwrap();
    let before = coverage(&f.config(), &f.state());
    f.pay_claim(c).unwrap();
    let after = coverage(&f.config(), &f.state());
    assert_eq!(after.free_capital, before.free_capital);
    assert_eq!(after.free_capital, 20_000 * BRL);
    assert_eq!(before.stable_assets - after.stable_assets, 7_000 * BRL);
}

#[test]
fn pay_claim_rejects_a_non_operator() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    let payments = f.config().payments_account;
    for s in stranger_signers(&f) {
        let ix = f.pay_claim_ix(&s.pubkey(), c, &payments);
        assert_mutav_err(f.send(ix, &s), MutavError::Unauthorized);
    }
}

/// Demo step: "`pay_claim` succeeds while under-covered". Cover injected far
/// above the stable assets leaves the reserve under-covered and paused; the
/// claim is still paid.
#[test]
fn demo_pay_claim_succeeds_while_under_covered() {
    let (mut f, k) = book(30_000 * BRL, 30_000 * BRL, 0);
    let c = on(k, 8_000 * BRL);
    f.file_claim(c).unwrap();
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    let mut s = f.state();
    s.mode = MODE_UNDER_COVERED;
    s.remaining_cover_total += 50_000 * BRL; // coverage far above stable assets
    f.write_state(&s);
    assert!(coverage(&f.config(), &f.state()).under_covered());

    let payments = f.config().payments_account;
    f.pay_claim(c).expect("never refused by the coverage gate");
    assert_eq!(f.balance(&payments), 8_000 * BRL);
    assert_eq!(f.state().mode, MODE_UNDER_COVERED);
}

// ---------------------------------------------------------------------------
// pay_claim: the book never refuses (ADR 0036 F-T2-3 option (a))
// ---------------------------------------------------------------------------

#[test]
fn a_drifted_book_is_clamped_and_reported_not_refused() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, 3_000 * BRL);
    f.file_claim(c).unwrap();
    // The book has drifted below `state` on both totals.
    let mut b = f.book(&k);
    (b.remaining_cover_sum, b.provisions_sum) = (2_000 * BRL, BRL);
    f.write_book(&b);
    let meta = f.pay_claim(c).expect("never refused by the book");
    let b = f.book(&k);
    assert_eq!((b.remaining_cover_sum, b.provisions_sum), (0, 0));
    // `state` moves as always, checked.
    let s = f.state();
    assert_eq!((s.remaining_cover_total, s.provisions), (7_000 * BRL, 0));
    let ev = events::<AgencyBookDrift>(&meta);
    assert_eq!(ev.len(), 2);
    for (e, (field, before)) in ev.iter().zip([
        (BOOK_DRIFT_COVER, 2_000 * BRL),
        (BOOK_DRIFT_PROVISIONS, BRL),
    ]) {
        assert_eq!(
            (e.reserve, e.agency_key, e.agency_seq, e.mutation_seq),
            (f.pdas.config, k, 0, s.mutation_seq)
        );
        assert_eq!(
            (e.field, e.book_before, e.delta),
            (field, before, 3_000 * BRL)
        );
    }
}

#[test]
fn only_the_clamped_field_is_reported() {
    // Exactly enough is no drift; one unit short is.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, 3_000 * BRL);
    f.file_claim(c).unwrap();
    let mut b = f.book(&k);
    (b.remaining_cover_sum, b.provisions_sum) = (3_000 * BRL, 3_000 * BRL - 1);
    f.write_book(&b);
    let meta = f.pay_claim(c).unwrap();
    let ev = events::<AgencyBookDrift>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (ev[0].field, ev[0].book_before, ev[0].delta),
        (BOOK_DRIFT_PROVISIONS, 3_000 * BRL - 1, 3_000 * BRL)
    );
    let b = f.book(&k);
    assert_eq!((b.remaining_cover_sum, b.provisions_sum), (0, 0));
}

#[test]
fn every_other_book_writer_stays_checked() {
    // `file_claim` (writer 3) fails `MathOverflow` on a book at the top of
    // its range rather than clamp; nothing moves.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let mut b = f.book(&k);
    b.provisions_sum = u64::MAX;
    f.write_book(&b);
    let before = f.raw(&f.pdas.state);
    assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::MathOverflow);
    assert_eq!(f.raw(&f.pdas.state), before);
}

// ---------------------------------------------------------------------------
// pay_claim: the post-adjustment cooldown (ADR 0032, audit #3 NEW-R1-1)
// ---------------------------------------------------------------------------

const COOLDOWN: i64 = COVER_ADJUST_CLAIM_COOLDOWN_SECS;

/// A guarantee whose cover was adjusted at `T` (injected: the ported
/// `finalize_cover_adjustment` lands in step 2.6).
fn adjusted() -> (Fixture, [u8; 16]) {
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 15_000 * BRL);
    edit_record(&mut f, &k, |g| {
        g.cover_adjusted_at = T as u32;
        g.cover_anniversary_at = T as u32;
    });
    (f, k)
}

#[test]
fn the_cooldown_runs_from_the_adjustment_and_then_the_per_call_cap_applies() {
    let (mut f, k) = adjusted();
    // Filed one second before the cooldown ends: approval needed.
    set_time(&mut f.svm, T + COOLDOWN - 1);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();

    // Filed at the cooldown's end: the normal rules.
    set_time(&mut f.svm, T + COOLDOWN);
    let small = on(k, BRL);
    let big = on(k, 11_000 * BRL).leg(LEG_EXIT);
    assert!(big.amount > test_caps().max_claim_per_call);
    f.file_claim(small).unwrap();
    f.file_claim(big).unwrap();

    // The earlier filing, paid after the cooldown: the filing time decides.
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    assert_eq!(f.claim_filing(&c).flags, PAYOUT_ADMIN_PATH);
    // Within the per-call cap no approval; above it, still the approval of
    // the exact amount.
    f.pay_claim(small).expect("no approval after the cooldown");
    assert_mutav_err(f.pay_claim(big), MutavError::ClaimCallCapExceeded);
    f.approve_claim(big).unwrap();
    f.pay_claim(big).expect("approved above the per-call cap");
}

#[test]
fn a_claim_filed_with_the_adjustment_needs_the_approval_at_any_amount() {
    let (mut f, k) = adjusted();
    set_time(&mut f.svm, T);
    let c = on(k, 1);
    f.file_claim(c).unwrap();
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
    f.approve_claim(c).unwrap();
    f.pay_claim(c).expect("with the approval");
}

#[test]
fn a_guarantee_never_adjusted_pays_without_approval() {
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 0);
    assert_eq!(f.record(&k, 0).cover_adjusted_at, 0);
    let c = on(k, 10_000 * BRL);
    f.file_claim(c).unwrap();
    f.pay_claim(c).expect("no cooldown without an adjustment");
}

#[test]
fn the_cooldown_sum_cannot_overflow() {
    // `cover_adjusted_at` at the top of `u32`: the sum is taken in `u64`, so
    // the filing stays inside the cooldown instead of wrapping out of it.
    let (mut f, k) = book(30_000 * BRL, 10_000 * BRL, 0);
    edit_record(&mut f, &k, |g| g.cover_adjusted_at = u32::MAX);
    set_time(&mut f.svm, T);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
}

/// Any state of the reserve's external slot and of the seam around it
/// (ADR 0041, ADR 0043), as stored values: the booked value, the bounds, the
/// markdown, the post's time, a pending raise, the cached totals and their
/// time, the settlement floor and the maximum age of the totals.
#[derive(Clone, Debug)]
struct SlotState {
    value: u64,
    cap_bps: u16,
    haircut_bps: u16,
    markdown_bps: u16,
    max_age_secs: u32,
    posted_at: i64,
    raise_pending: bool,
    held_par: u64,
    held_haircut: u64,
    held_valued_at: i64,
    max_held_bps: u16,
    max_value_age_secs: u32,
}

fn slot_state() -> impl Strategy<Value = SlotState> {
    let amount = || prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)];
    (
        (amount(), any::<u16>(), any::<u16>(), any::<u16>()),
        (any::<u32>(), any::<i64>(), any::<bool>()),
        (amount(), amount(), any::<i64>()),
        (any::<u16>(), any::<u32>()),
    )
        .prop_map(|(v, post, held, reserve)| SlotState {
            value: v.0,
            cap_bps: v.1,
            haircut_bps: v.2,
            markdown_bps: v.3,
            max_age_secs: post.0,
            posted_at: post.1,
            raise_pending: post.2,
            held_par: held.0,
            held_haircut: held.1,
            held_valued_at: held.2,
            max_held_bps: reserve.0,
            max_value_age_secs: reserve.1,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: Some(Box::new(FileFailurePersistence::WithSource("regressions"))), ..ProptestConfig::default() })]

    /// `pay_claim` is never refused by the coverage gate, for
    /// under-coverage or by the book (spec §1 principle 4, §5.4 rule 8; ADR
    /// 0036 T2 criterion 3), nor because of any state of the reserve's
    /// external slot, the cached slot totals or the settlement floor
    /// (ADR 0041 d5, ADR 0043 d4: it reads none of them): fuzz `stable_assets` far below
    /// `coverage_required`, the stored mode, other provisions, the pause
    /// flag, any coverage ratio in `[0.10, 2.0]` (ADR 0016; above 1.0 only
    /// as a stored value from an older binary), any stress buffer, up to
    /// `u64::MAX` as a stored value (ADR 0022: the recompute saturates),
    /// issuer income, partly swept and partly still in the inbox (ADR 0017),
    /// the guarantee mid-adjustment (ADR 0032), and the agency's book drifted
    /// anywhere from 0 % to 100 % of its true totals (F-T2-3).
    #[test]
    fn pay_claim_is_never_refused_for_coverage(
        cover in 1u64..=10_000,
        filed_frac in 1u64..=100,
        extra_cover in 0u64..=1u64 << 50,
        extra_provisions in 0u64..=1u64 << 50,
        under_covered: bool,
        paused: bool,
        drain in 0u64..=100,
        coverage_ratio_bps in MIN_COVERAGE_RATIO_BPS..=20_000,
        stress_buffer in prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)],
        pending_proposal: bool,
        adjusted_bps in prop_oneof![Just(0u64), 1u64..=1_000],
        stale_cap: bool,
        income in 0u64..=10_000,
        book_drift_pct in 0u64..=100,
        slot in proptest::option::weighted(0.75, slot_state()),
    ) {
        let cover = cover * BRL;
        // A reserve always holds its locked minimum (ADR 0038 d1), so covers
        // below it still get a reserve of at least that.
        let (mut f, k) = book(cover.max(LOCKED_MIN_SHARES), cover, 0);
        // The external slot, in any state: stale, marked down, over its
        // cap, with a raise pending, with any bound.
        if let Some(x) = &slot {
            f.add_external_slot().unwrap();
            let mut e = f.external();
            (e.value, e.posted_at, e.max_age_secs) = (x.value, x.posted_at, x.max_age_secs);
            (e.cap_bps, e.haircut_bps, e.markdown_bps) = (x.cap_bps, x.haircut_bps, x.markdown_bps);
            e.flags = if x.raise_pending { EXTERNAL_RAISE_PENDING } else { 0 };
            f.write_external(&e);
        }
        let filed = (cover * filed_frac / 100).max(1);
        // `pay_claim` pays exactly the provision (ADR 0021).
        let amount = filed;
        let c = on(k, filed);
        f.file_claim(c).unwrap();
        // Issuer income: half swept into the reserve, the rest left in the
        // inbox, where `pay_claim` never reaches.
        let income = income * BRL;
        // Income is swept only once shares exist (ADR 0023).
        f.inject_shares(cover);
        f.pay_income(income);
        if income / 2 > 0 {
            f.sweep(income / 2).0.unwrap();
        }
        let inbox = f.balance(&f.income_inbox());
        if paused {
            let pauser = f.pauser.insecure_clone();
            f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
        }
        // Mid-adjustment: covers raised as a finalized adjustment would
        // (state and book with them), a proposal pending, a stale cap.
        let now = clock(&f.svm).unix_timestamp as u32;
        let mut g = f.record(&k, 0);
        let raised = g.legs[0].cover * adjusted_bps / 10_000;
        if raised > 0 {
            g.legs[0].cover += raised;
            g.cover_adjusted_at = now;
            g.cover_anniversary_at = now;
        }
        if pending_proposal {
            g.flags |= G_FLAG_PENDING_ADJ;
        }
        f.write_record(&k, 0, &g);
        let mut b = f.book(&k);
        b.remaining_cover_sum += raised;
        // The book drifted: only `book_drift_pct` % of its true totals.
        b.remaining_cover_sum = b.remaining_cover_sum * book_drift_pct / 100;
        b.provisions_sum = b.provisions_sum * book_drift_pct / 100;
        f.write_book(&b);
        let mut cfg = f.config();
        if stale_cap {
            cfg.caps.max_cover_adjust_bps = 450;
            cfg.max_cover_adjust_until = i64::from(now) - 1;
        }
        // Any c the program accepts, below and above 1.0 (ADR 0016).
        cfg.coverage_ratio_bps = coverage_ratio_bps;
        cfg.caps.stress_buffer = stress_buffer;
        if let Some(x) = &slot {
            // Any settlement floor and any age limit of the cached totals.
            (cfg.max_held_bps, cfg.max_value_age_secs) = (x.max_held_bps, x.max_value_age_secs);
        }
        f.write_config(&cfg);
        let mut s = f.state();
        if let Some(x) = &slot {
            (s.held_par_total, s.held_value_total, s.held_valued_at) =
                (x.held_par, x.held_haircut, x.held_valued_at);
        }
        s.mode = if under_covered { MODE_UNDER_COVERED } else { MODE_NORMAL };
        s.remaining_cover_total += raised + extra_cover;
        s.provisions += extra_provisions;
        // Liquid BRS anywhere between the amount and the whole reserve.
        s.brs_balance = amount + (cover - amount) * drain / 100;
        if under_covered {
            // Really under-covered, not only the stored flag: at c ≥ 0.10,
            // a book over 10× the liquid BRS needs more than it.
            s.remaining_cover_total = s
                .remaining_cover_total
                .max(s.brs_balance.saturating_mul(10).saturating_add(10));
        }
        f.write_state(&s);
        if under_covered {
            prop_assert!(coverage(&f.config(), &f.state()).under_covered());
        }

        if f.record(&k, 0).cover_adjusted_at != 0 {
            // Inside the post-adjustment cooldown the only refusal is the
            // missing approval, never coverage (audit #3 NEW-R1-1); the
            // protocol admin's `approve_claim` (never gated) then unlocks it.
            assert_mutav_err(f.pay_claim(c), MutavError::ClaimNeedsApproval);
            f.approve_claim(c).unwrap();
        }
        let slot_before = slot.as_ref().map(|_| f.raw(&f.external_pda()));
        let res = f.pay_claim(c);
        prop_assert!(res.is_ok(), "refused: {:?}", res.as_ref().err().map(|e| &e.err));
        let after = f.state();
        // It wrote none of the seam either: the slot and the cached totals
        // are as they were.
        prop_assert_eq!(slot.as_ref().map(|_| f.raw(&f.external_pda())), slot_before);
        prop_assert_eq!(
            (after.held_par_total, after.held_value_total, after.held_valued_at),
            (s.held_par_total, s.held_value_total, s.held_valued_at)
        );
        prop_assert_eq!(after.mode, s.mode);
        prop_assert_eq!(after.brs_balance, s.brs_balance - amount);
        prop_assert_eq!(after.provisions, s.provisions - filed);
        prop_assert_eq!(f.balance(&f.income_inbox()), inbox);
        // The book fell saturating, and each clamp was reported.
        let ba = f.book(&k);
        prop_assert_eq!(ba.remaining_cover_sum, b.remaining_cover_sum.saturating_sub(amount));
        prop_assert_eq!(ba.provisions_sum, b.provisions_sum.saturating_sub(filed));
        let clamps = (b.remaining_cover_sum < amount) as usize + (b.provisions_sum < filed) as usize;
        prop_assert_eq!(events::<AgencyBookDrift>(&res.unwrap()).len(), clamps);
    }
}

// ---------------------------------------------------------------------------
// settle_payout, record_late_settlement
// ---------------------------------------------------------------------------

fn paid(capital: u64, amount: u64) -> (Fixture, Claim) {
    let (mut f, k) = book(capital, capital, 0);
    let c = on(k, amount);
    f.file_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    (f, c)
}

/// Demo step: "`settle_payout` commits the settlement". MUTAV offramps
/// BRS→BRL, pays the agency by PIX and commits the settlement's hash.
#[test]
fn demo_settle_payout_records_the_settlement_hash() {
    let (mut f, c) = paid(10_000 * BRL, 4_000 * BRL);
    set_time(&mut f.svm, T + 3 * DAY);
    let hash = unique_hash();
    let (record, book, state) = (
        f.raw(&record_pda(&f.pdas.config, &c.k, c.s)),
        f.raw(&book_pda(&f.pdas.config, &c.k)),
        f.raw_state_but_events(),
    );
    let meta = f.settle_payout(c, hash).expect("settle");

    let x = f.claim_filing(&c);
    assert_eq!((x.status, x.settlement_hash), (CLAIM_SETTLED, hash));
    // Not a guarantee mutation, not a book writer.
    assert_eq!(f.raw(&record_pda(&f.pdas.config, &c.k, c.s)), record);
    assert_eq!(f.raw(&book_pda(&f.pdas.config, &c.k)), book);
    assert_eq!(f.raw_state_but_events(), state);
    let ev = events::<PayoutSettled>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.agency_key, e.agency_seq),
        (f.pdas.config, T + 3 * DAY, c.k, c.s)
    );
    assert_eq!((e.notice_ref_hash, e.settlement_hash), (c.notice, hash));
    assert!(events::<GuaranteeState>(&meta).is_empty());
}

/// ADR 0019: the program sets no settlement deadline.
#[test]
fn settle_payout_has_no_deadline() {
    for delay in [DAY, 365 * DAY] {
        let (mut f, c) = paid(10_000 * BRL, BRL);
        set_time(&mut f.svm, T + delay);
        let hash = unique_hash();
        let meta = f.settle_payout(c, hash).unwrap();
        assert_eq!(f.claim_filing(&c).status, CLAIM_SETTLED);
        assert_eq!(events::<PayoutSettled>(&meta)[0].settlement_hash, hash);
    }
}

#[test]
fn settle_payout_twice_fails() {
    let (mut f, c) = paid(10_000 * BRL, BRL);
    let first = unique_hash();
    f.settle_payout(c, first).unwrap();
    assert_mutav_err(
        f.settle_payout(c, unique_hash()),
        MutavError::PayoutAlreadySettled,
    );
    assert_eq!(f.claim_filing(&c).settlement_hash, first);
}

#[test]
fn settle_payout_needs_a_paid_claim_and_a_hash() {
    let (mut f, c) = paid(10_000 * BRL, BRL);
    assert_mutav_err(f.settle_payout(c, [0; 32]), MutavError::InvalidParameter);
    assert_eq!(f.claim_filing(&c).status, CLAIM_PAID);
    let open = on(c.k, BRL);
    f.file_claim(open).unwrap();
    assert_mutav_err(
        f.settle_payout(open, unique_hash()),
        MutavError::ClaimNotPaid,
    );
}

#[test]
fn settle_payout_of_an_unknown_payout_fails() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    assert_anchor_err(
        f.settle_payout(on(k, BRL), unique_hash()),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn settle_payout_rejects_a_non_operator_and_works_while_paused() {
    let (mut f, c) = paid(10_000 * BRL, BRL);
    for s in stranger_signers(&f) {
        let ix = f.settle_payout_ix(&s.pubkey(), c, unique_hash());
        assert_mutav_err(f.send(ix, &s), MutavError::Unauthorized);
    }
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.settle_payout(c, unique_hash()).expect("paused");
}

#[test]
fn record_late_settlement_emits_one_event_and_writes_nothing() {
    // For a filing already closed for rent (step 2.8): it reads no record.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    set_time(&mut f.svm, T);
    let c = on(k, BRL);
    let hash = unique_hash();
    let state = f.raw_state_but_events();
    let op = f.operator.insecure_clone();
    let ix = f.record_late_settlement_ix(&op.pubkey(), c, hash);
    let meta = f.send(ix, &op).expect("late settlement");
    assert_eq!(f.raw_state_but_events(), state);
    let ev = events::<LateSettlementRecorded>(&meta);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!(
        (e.reserve, e.ts, e.agency_key, e.agency_seq),
        (f.pdas.config, T, k, 0)
    );
    assert_eq!((e.notice_ref_hash, e.settlement_hash), (c.notice, hash));
}

#[test]
fn record_late_settlement_needs_the_operator_and_a_hash() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    let op = f.operator.insecure_clone();
    let ix = f.record_late_settlement_ix(&op.pubkey(), c, [0; 32]);
    assert_mutav_err(f.send(ix, &op), MutavError::InvalidParameter);
    for s in stranger_signers(&f) {
        let ix = f.record_late_settlement_ix(&s.pubkey(), c, unique_hash());
        assert_mutav_err(f.send(ix, &s), MutavError::Unauthorized);
    }
}

#[test]
fn record_late_settlement_refuses_a_live_filing_and_takes_a_reclaimed_one() {
    // Audit #5 E-P1-1: the filing's address must be empty.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    let op = f.operator.insecure_clone();
    f.file_claim(c).unwrap();
    let late = |f: &Fixture| f.record_late_settlement_ix(&op.pubkey(), c, unique_hash());
    let ix = late(&f);
    assert_mutav_err(f.send(ix, &op), MutavError::FilingStillOpen);
    f.approve_claim(c).unwrap();
    f.pay_claim(c).unwrap();
    f.settle_payout(c, unique_hash()).unwrap();
    let ix = late(&f);
    assert_mutav_err(f.send(ix, &op), MutavError::FilingStillOpen);

    f.end_and_release(k, 0).unwrap();
    f.enable_reclaim();
    let delay_end = f.record(&k, 0).closed_at as i64 + f.config().close_delay_secs;
    let grace = f.config().settle_grace_secs;
    set_time(&mut f.svm, delay_end + grace + 1);
    let ix = f.close_claim_filing_ix(k, 0, &c.notice);
    send_ixs(&mut f.svm, &[ix], &[&f.payer.insecure_clone()]).unwrap();
    let ix = late(&f);
    let meta = f.send(ix, &op).expect("reclaimed filing");
    assert_eq!(events::<LateSettlementRecorded>(&meta).len(), 1);
}

// ---------------------------------------------------------------------------
// Roles, version guard, padding
// ---------------------------------------------------------------------------

#[test]
fn revoked_operator_cannot_file_pay_or_settle() {
    let (mut f, k) = book(20_000 * BRL, 20_000 * BRL, 0);
    let filed = on(k, BRL);
    f.file_claim(filed).unwrap();
    let settle = on(k, BRL);
    f.file_claim(settle).unwrap();
    f.pay_claim(settle).unwrap();

    let pauser = f.pauser.insecure_clone();
    f.send(f.revoke_operator_ix(&pauser.pubkey()), &pauser)
        .unwrap();
    let op = f.operator.insecure_clone();
    let payments = f.config().payments_account;
    for ix in [
        f.file_claim_ix(&op.pubkey(), on(k, BRL)),
        f.pay_claim_ix(&op.pubkey(), filed, &payments),
        f.settle_payout_ix(&op.pubkey(), settle, unique_hash()),
        f.record_late_settlement_ix(&op.pubkey(), settle, unique_hash()),
    ] {
        assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    }
}

#[test]
fn unknown_leg_or_status_is_refused() {
    // ClaimFiling: newer version, unknown leg, unknown status.
    for (version, leg, status) in [
        (PROGRAM_LAYOUT_VERSION + 1, LEG_DEFAULT, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, 0, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, MAX_LEGS as u8 + 1, CLAIM_FILED),
        (PROGRAM_LAYOUT_VERSION, LEG_DEFAULT, CLAIM_SETTLED + 1),
    ] {
        let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
        let c = on(k, BRL);
        f.file_claim(c).unwrap();
        let mut x = f.claim_filing(&c);
        (x.version, x.leg, x.status) = (version, leg, status);
        f.write_claim_filing(&c, &x);
        assert_mutav_err(f.pay_claim(c), MutavError::UnsupportedVersion);
    }
    // Paid filing: newer version, an unknown status, an unknown leg.
    // (`CLAIM_WITHDRAWN` is written by `withdraw_filing`, ADR 0038 d5.)
    for (version, status, leg) in [
        (PROGRAM_LAYOUT_VERSION + 1, CLAIM_PAID, LEG_DEFAULT),
        (PROGRAM_LAYOUT_VERSION, CLAIM_SETTLED + 1, LEG_DEFAULT),
        (PROGRAM_LAYOUT_VERSION, CLAIM_PAID, u8::MAX),
    ] {
        let (mut f, c) = paid(10_000 * BRL, BRL);
        let mut p = f.claim_filing(&c);
        (p.version, p.status, p.leg) = (version, status, leg);
        f.write_claim_filing(&c, &p);
        assert_mutav_err(
            f.settle_payout(c, unique_hash()),
            MutavError::UnsupportedVersion,
        );
    }
    // Guarantee, book and VaultState read by the claim instructions.
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    for (version, status) in [
        (PROGRAM_LAYOUT_VERSION, GUARANTEE_EXHAUSTED + 1),
        (PROGRAM_LAYOUT_VERSION + 1, GUARANTEE_ACTIVE),
    ] {
        edit_record(&mut f, &k, |g| (g.version, g.status) = (version, status));
        assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::UnsupportedVersion);
        assert_mutav_err(f.pay_claim(c), MutavError::UnsupportedVersion);
    }
    edit_record(&mut f, &k, |g| {
        (g.version, g.status) = (PROGRAM_LAYOUT_VERSION, GUARANTEE_ACTIVE)
    });
    let mut b = f.book(&k);
    b.version = PROGRAM_LAYOUT_VERSION + 1;
    f.write_book(&b);
    assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::UnsupportedVersion);
    assert_mutav_err(f.pay_claim(c), MutavError::UnsupportedVersion);
    b.version = PROGRAM_LAYOUT_VERSION;
    f.write_book(&b);
    let mut s = f.state();
    s.version = PROGRAM_LAYOUT_VERSION + 1;
    f.write_state(&s);
    assert_mutav_err(f.pay_claim(c), MutavError::UnsupportedVersion);
    assert_mutav_err(f.file_claim(on(k, BRL)), MutavError::UnsupportedVersion);
}

#[test]
fn claim_padding_is_preserved_in_place() {
    let (mut f, k) = book(10_000 * BRL, 10_000 * BRL, 0);
    let c = on(k, BRL);
    f.file_claim(c).unwrap();
    let mut x = f.claim_filing(&c);
    x._reserved = [0x3c; 20];
    f.write_claim_filing(&c, &x);
    edit_record(&mut f, &k, |g| g._reserved = [0xc3; 17]);
    let mut b = f.book(&k);
    b._reserved = [0x5a; 186];
    f.write_book(&b);
    f.pay_claim(c).unwrap();
    assert_eq!(f.claim_filing(&c)._reserved, [0x3c; 20]);
    assert_eq!(f.record(&k, 0)._reserved, [0xc3; 17]);
    assert_eq!(f.book(&k)._reserved, [0x5a; 186]);
    let mut p = f.claim_filing(&c);
    p._reserved = [0x77; 20];
    f.write_claim_filing(&c, &p);
    f.settle_payout(c, unique_hash()).unwrap();
    assert_eq!(f.claim_filing(&c)._reserved, [0x77; 20]);
    // A filing keeps its own padding through `file_claim` of another.
    edit_record(&mut f, &k, |g| g._reserved = [0x11; 17]);
    f.file_claim(on(k, BRL)).unwrap();
    assert_eq!(f.record(&k, 0)._reserved, [0x11; 17]);
    assert_eq!(f.book(&k)._reserved, [0x5a; 186]);
}
