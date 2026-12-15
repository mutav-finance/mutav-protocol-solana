//! `create_product`, `activate_product`, `retire_product` (ADR 0035 §2a,
//! plan §3.1, D10, D11, D14, D15; audit #4 L-5).

use anchor_lang::prelude::Pubkey;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{ProductCreated, ProductStatusChanged},
    CreateProductArgs, LegRulesInput,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const DAY: i64 = 86_400;

/// `product_v1()` changed by `edit`, sent by the admin, refused with
/// `InvalidParameter`; and the unchanged args still pass afterwards.
fn refused(edits: &[fn(&mut CreateProductArgs)]) {
    let mut f = Fixture::new();
    for edit in edits {
        let mut a = product_v1();
        edit(&mut a);
        assert_mutav_err(f.create_product(a), MutavError::InvalidParameter);
    }
    f.create_product(product_v1()).expect("the base args pass");
}

fn accepted(edit: fn(&mut CreateProductArgs)) {
    let mut f = Fixture::new();
    let mut a = product_v1();
    edit(&mut a);
    f.create_product(a).expect("accepted");
}

// --- happy path, counter, chaining ------------------------------------------

#[test]
fn create_writes_a_draft_and_takes_the_next_id() {
    let mut f = Fixture::new();
    let now = clock(&f.svm).unix_timestamp;
    let meta = f.create_product(product_v1()).expect("create");
    let p = f.product(1, 1);
    let a = product_v1();
    assert_eq!(p.version, PROGRAM_LAYOUT_VERSION);
    assert_eq!((p.product_id, p.product_version, p.kind), (1, 1, 1));
    assert_eq!(p.status, PRODUCT_DRAFT);
    assert_eq!((p.created_at, p.activated_at), (now, 0));
    for (l, i) in p.legs.iter().zip(a.legs) {
        assert_eq!((l.meaning, l.category_mask), (i.meaning, i.category_mask));
        assert_eq!(l._reserved, [0; 11]);
    }
    assert_eq!(p.category_rules, a.category_rules);
    assert_eq!(p.adjust_enabled, 1);
    assert_eq!(
        (
            p.adjust_interval_secs,
            p.adjust_window_secs,
            p.adjust_delay_secs,
            p.adjust_proposal_lifetime_secs
        ),
        (365 * DAY, 30 * DAY, 48 * 3_600, 30 * DAY)
    );
    assert_eq!(
        (
            p.claims_tail_secs,
            p.payment_term_secs,
            p.guarantor_notice_secs
        ),
        (365 * DAY, 0, 120 * DAY)
    );
    assert_eq!(p.terms_hash, [0; 32]);
    assert_eq!(p.end_reason_rules, a.end_reason_rules);
    assert_eq!(p.ref_schema, REF_SCHEMA_V1);
    assert_eq!(p._reserved, [0; 127]);
    assert_eq!(f.protocol().product_count, 1);

    let ev = events::<ProductCreated>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].product, product_pda(1, 1));
    assert_eq!(ev[0].ts, now);
    assert_eq!(ev[0].rules, a);
}

#[test]
fn version_one_ids_are_sequential() {
    let mut f = Fixture::new();
    f.create_product(product_v1()).expect("id 1");
    for id in [0, 1, 3, u16::MAX] {
        let mut a = product_v1();
        a.product_id = id;
        let res = f.create_product(a);
        if id == 1 {
            assert_already_in_use(res);
        } else {
            assert_mutav_err(res, MutavError::InvalidParameter);
        }
    }
    let mut a = product_v1();
    a.product_id = 2;
    f.create_product(a).expect("id 2");
    assert_eq!(f.protocol().product_count, 2);
}

#[test]
fn a_new_version_chains_onto_the_previous_one() {
    let mut f = Fixture::new();
    f.create_product(product_v1()).expect("v1");
    let mut v2 = product_v1();
    v2.version = 2;
    v2.claims_tail_secs = 2 * 365 * DAY;
    f.create_product(v2.clone()).expect("v2");
    assert_eq!(f.product(1, 2).claims_tail_secs, 2 * 365 * DAY);
    assert_eq!(f.protocol().product_count, 1, "a version takes no id");

    // A gap: v4 needs v3, which does not exist.
    let mut v4 = product_v1();
    v4.version = 4;
    assert_anchor_err(
        f.create_product(v4),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
    // A version of an id never created.
    let mut other = product_v1();
    other.product_id = 2;
    other.version = 2;
    assert_anchor_err(
        f.create_product(other),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
    // `previous` omitted.
    let mut v3 = product_v1();
    v3.version = 3;
    let admin = f.admin.insecure_clone();
    let mut ix = f.create_product_ix(&admin.pubkey(), v3);
    ix.accounts[4].pubkey = mutav::ID; // the "None" placeholder
    ix.accounts[4].is_writable = false;
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    // Version 0 never exists.
    let mut v0 = product_v1();
    v0.version = 0;
    assert_mutav_err(f.create_product(v0), MutavError::InvalidParameter);
}

#[test]
fn id_65_is_refused_with_product_limit_reached() {
    let mut f = Fixture::new();
    for id in 1..=MAX_PRODUCTS {
        let mut a = product_v1();
        a.product_id = id;
        f.create_product(a).expect("create");
    }
    assert_eq!(f.protocol().product_count, MAX_PRODUCTS);
    // Audit #4 L-5: no id past MAX_PRODUCTS, checked before the id rule.
    for id in [MAX_PRODUCTS + 1, MAX_PRODUCTS + 2] {
        let mut a = product_v1();
        a.product_id = id;
        assert_mutav_err(f.create_product(a), MutavError::ProductLimitReached);
    }
    // New versions of existing ids still work.
    let mut a = product_v1();
    a.product_id = MAX_PRODUCTS;
    a.version = 2;
    f.create_product(a).expect("v2 of id 64");
    assert_eq!(f.protocol().product_count, MAX_PRODUCTS);
}

#[test]
fn only_the_admin_creates() {
    let mut f = Fixture::new();
    for k in [f.pauser.insecure_clone(), Keypair::new()] {
        let ix = f.create_product_ix(&k.pubkey(), product_v1());
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    assert_eq!(f.protocol().product_count, 0);
}

// --- rule 4: kind and legs --------------------------------------------------

#[test]
fn rule4_kind_and_legs() {
    refused(&[
        |a| a.kind = 0,
        |a| a.legs = [LegRulesInput::default(); 4],
        // A used leg with no category.
        |a| a.legs[0].category_mask = 0,
        // Category 0 is never valid.
        |a| a.legs[0].category_mask |= 1,
        // An unknown category.
        |a| a.legs[1].category_mask |= 1 << 8,
        |a| a.legs[1].category_mask |= 1 << 31,
        // An unused leg with categories.
        |a| a.legs[2].category_mask = 1 << CAT_DAMAGE,
    ]);
    // One leg is enough; any meaning id is a meaning.
    accepted(|a| {
        a.legs[1] = LegRulesInput::default();
        a.category_rules[CAT_DAMAGE as usize] = 0;
        a.category_rules[CAT_RECOVERY_COSTS as usize] = 0;
    });
    accepted(|a| {
        a.legs[3].meaning = u8::MAX;
        a.legs[3].category_mask = 1 << CAT_OTHER;
    });
    accepted(|a| a.legs[0].category_mask = KNOWN_CATEGORIES);
}

// --- rule 5: category rules -------------------------------------------------

#[test]
fn rule5_category_rules() {
    refused(&[
        // Early termination is in no mask.
        |a| a.category_rules[CAT_EARLY_TERMINATION as usize] = RULE_REQUIRES_RETURN,
        |a| a.category_rules[0] = RULE_ACCRUAL_WITHIN_LIABILITY,
        |a| a.category_rules[8] = RULE_ACCRUAL_WITHIN_LIABILITY,
        |a| a.category_rules[31] = RULE_REQUIRES_RETURN,
        // An unknown rule bit, on an allowed category.
        |a| a.category_rules[CAT_UNPAID_OBLIGATION as usize] |= 1 << 2,
        |a| a.category_rules[CAT_LEGAL_COSTS as usize] = 0x80,
    ]);
    accepted(|a| a.category_rules[CAT_LEGAL_COSTS as usize] = KNOWN_RULES);
    accepted(|a| a.category_rules = [0; 32]);
}

// --- rule 6: adjustment timings ---------------------------------------------

#[test]
fn rule6_adjustment_timings() {
    refused(&[
        |a| a.adjust_enabled = 2,
        // 0 < window <= interval.
        |a| a.adjust_window_secs = 0,
        |a| a.adjust_interval_secs = 30 * DAY - 1,
        // delay >= 24 h.
        |a| a.adjust_delay_secs = MIN_COVER_ADJUST_DELAY_SECS - 1,
        // delay < lifetime <= window.
        |a| a.adjust_delay_secs = a.adjust_proposal_lifetime_secs,
        |a| a.adjust_window_secs = 30 * DAY - 1,
        // lifetime + 30 d <= the 60-day claim cooldown (audit #3).
        |a| {
            a.adjust_window_secs = 31 * DAY;
            a.adjust_proposal_lifetime_secs = 30 * DAY + 1;
        },
        // Off: all four timings zero.
        |a| a.adjust_enabled = 0,
        |a| {
            a.adjust_enabled = 0;
            a.adjust_interval_secs = 0;
            a.adjust_window_secs = 0;
            a.adjust_proposal_lifetime_secs = 0;
        },
    ]);
    // The edges themselves pass.
    accepted(|a| {
        a.adjust_delay_secs = MIN_COVER_ADJUST_DELAY_SECS;
        a.adjust_proposal_lifetime_secs = MIN_COVER_ADJUST_DELAY_SECS + 1;
        a.adjust_window_secs = MIN_COVER_ADJUST_DELAY_SECS + 1;
        a.adjust_interval_secs = MIN_COVER_ADJUST_DELAY_SECS + 1;
    });
    accepted(|a| {
        a.adjust_window_secs = 40 * DAY;
        a.adjust_proposal_lifetime_secs = COVER_ADJUST_CLAIM_COOLDOWN_SECS - 30 * DAY;
    });
    accepted(|a| {
        a.adjust_enabled = 0;
        a.adjust_interval_secs = 0;
        a.adjust_window_secs = 0;
        a.adjust_delay_secs = 0;
        a.adjust_proposal_lifetime_secs = 0;
    });
}

// --- rule 7: timing ceilings ------------------------------------------------

#[test]
fn rule7_timing_ceilings() {
    refused(&[
        |a| a.claims_tail_secs = MAX_CLAIMS_TAIL_SECS + 1,
        |a| a.claims_tail_secs = -1,
        // No tail: an ended guarantee could never be released (finding 2).
        |a| a.claims_tail_secs = 0,
        |a| a.payment_term_secs = MAX_PAYMENT_TERM_SECS + 1,
        |a| a.payment_term_secs = -1,
        |a| a.guarantor_notice_secs = MAX_GUARANTOR_NOTICE_SECS + 1,
        |a| a.guarantor_notice_secs = i64::MIN,
    ]);
    accepted(|a| {
        a.claims_tail_secs = MAX_CLAIMS_TAIL_SECS;
        a.payment_term_secs = MAX_PAYMENT_TERM_SECS;
        a.guarantor_notice_secs = MAX_GUARANTOR_NOTICE_SECS;
    });
    accepted(|a| a.claims_tail_secs = 1);
}

// --- rule 8: end reasons ----------------------------------------------------

#[test]
fn rule8_end_reasons() {
    refused(&[
        |a| a.end_reason_rules[0] = END_DEFINED,
        // Unknown bits.
        |a| a.end_reason_rules[3] = END_DEFINED | 1 << 2,
        |a| a.end_reason_rules[7] = END_DEFINED | 1 << 6,
        // A non-zero slot without END_DEFINED.
        |a| a.end_reason_rules[1] = END_RETURNS_ASSET,
        // Notice with no notice period.
        |a| a.guarantor_notice_secs = 0,
        // Both ways at once.
        |a| a.end_reason_rules[4] = END_DEFINED | END_RETURNS_ASSET | END_BY_GUARANTOR_NOTICE,
        // No defined reason: no liability could ever end (finding 2).
        |a| {
            a.end_reason_rules = [0; 8];
            a.guarantor_notice_secs = 0;
        },
    ]);
    accepted(|a| a.end_reason_rules[7] = END_DEFINED);
    accepted(|a| {
        a.end_reason_rules = [0, END_DEFINED, 0, 0, 0, 0, 0, 0];
        a.guarantor_notice_secs = 0;
    });
}

// --- ADR 0036 decision 15b: the leaf format -------------------------------

#[test]
fn ref_schema_must_be_a_known_leaf_format() {
    refused(&[
        |a| a.ref_schema = 0,
        |a| a.ref_schema = REF_SCHEMA_V1 + 1,
        |a| a.ref_schema = u8::MAX,
    ]);
}

// --- activate and retire ----------------------------------------------------

fn with_product() -> Fixture {
    let mut f = Fixture::new();
    f.create_product(product_v1()).expect("create");
    f
}

#[test]
fn the_admin_activates_a_draft_once() {
    let mut f = with_product();
    for k in [f.pauser.insecure_clone(), Keypair::new()] {
        let ix = f.activate_product_ix(&k.pubkey(), 1, 1);
        assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
    }
    set_time(&mut f.svm, 1_900_000_000);
    let meta = f.activate_product(1, 1).expect("activate");
    let p = f.product(1, 1);
    assert_eq!((p.status, p.activated_at), (PRODUCT_ACTIVE, 1_900_000_000));
    let ev = events::<ProductStatusChanged>(&meta);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].product,
            ev[0].ts,
            ev[0].product_id,
            ev[0].product_version,
            ev[0].status,
            ev[0].by
        ),
        (
            product_pda(1, 1),
            1_900_000_000,
            1,
            1,
            PRODUCT_ACTIVE,
            f.admin.pubkey()
        )
    );
    assert_mutav_err(f.activate_product(1, 1), MutavError::ProductNotActive);
}

#[test]
fn an_unknown_product_cannot_change_status() {
    let mut f = with_product();
    assert_anchor_err(
        f.activate_product(1, 2),
        anchor_lang::error::ErrorCode::AccountNotInitialized,
    );
}

#[test]
fn the_admin_pauser_or_a_guardian_retires() {
    let mut f = Fixture::new();
    let guardian = Keypair::new();
    let admin = f.admin.insecure_clone();
    let ix = f.set_guardians_ix(
        &admin.pubkey(),
        [guardian.pubkey(), Pubkey::default(), Pubkey::default()],
    );
    f.send(ix, &admin).expect("set_guardians");
    let retirers = [admin, f.pauser.insecure_clone(), guardian];
    for (i, k) in retirers.iter().enumerate() {
        let id = i as u16 + 1;
        let mut a = product_v1();
        a.product_id = id;
        f.create_product(a).expect("create");
        // A draft may be retired too; the others are active first.
        if i > 0 {
            f.activate_product(id, 1).expect("activate");
        }
        let ix = f.retire_product_ix(&k.pubkey(), id, 1);
        let meta = f.send(ix, k).expect("retire");
        assert_eq!(f.product(id, 1).status, PRODUCT_RETIRED);
        let ev = events::<ProductStatusChanged>(&meta);
        assert_eq!((ev[0].status, ev[0].by), (PRODUCT_RETIRED, k.pubkey()));
    }
}

#[test]
fn a_stranger_cannot_retire() {
    let mut f = with_product();
    let stranger = Keypair::new();
    let ix = f.retire_product_ix(&stranger.pubkey(), 1, 1);
    assert_mutav_err(f.send(ix, &stranger), MutavError::Unauthorized);
    // The operator holds no protocol role either.
    let op = f.operator.insecure_clone();
    let ix = f.retire_product_ix(&op.pubkey(), 1, 1);
    assert_mutav_err(f.send(ix, &op), MutavError::Unauthorized);
    assert_eq!(f.product(1, 1).status, PRODUCT_DRAFT);
}

#[test]
fn retired_is_final() {
    let mut f = with_product();
    f.activate_product(1, 1).expect("activate");
    let admin = f.admin.insecure_clone();
    let ix = f.retire_product_ix(&admin.pubkey(), 1, 1);
    f.send(ix, &admin).expect("retire");
    // Retire twice, then try to bring it back.
    let ix = f.retire_product_ix(&admin.pubkey(), 1, 1);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidParameter);
    assert_mutav_err(f.activate_product(1, 1), MutavError::ProductNotActive);
    let p = f.product(1, 1);
    assert_eq!(p.status, PRODUCT_RETIRED);
}

/// Audit #5 NEW-P2-2: a new product version reaches every reserve whose
/// mask has its id, so activation waits the config delay counted from
/// `created_at`; in that window the pauser or a guardian retires the draft
/// (the veto).
#[test]
fn activation_waits_the_config_delay_from_creation() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, 1_900_000_000);
    f.create_product(product_v1()).expect("create");
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    let ready = f.product(1, 1).created_at + delay;
    assert_eq!(ready, 1_900_000_000 + delay);
    let admin = f.admin.insecure_clone();
    for t in [1_900_000_000, ready - 1] {
        set_time(&mut f.svm, t);
        let ix = f.activate_product_ix(&admin.pubkey(), 1, 1);
        assert_mutav_err(f.send(ix, &admin), MutavError::LooseningNeedsDelay);
        assert_eq!(f.product(1, 1).status, PRODUCT_DRAFT);
    }
    set_time(&mut f.svm, ready);
    let ix = f.activate_product_ix(&admin.pubkey(), 1, 1);
    f.send(ix, &admin).expect("ready");
    assert_eq!(f.product(1, 1).activated_at, ready);

    // The veto: the pauser retires a draft inside the window.
    let mut v2 = product_v1();
    v2.version = 2;
    f.create_product(v2).expect("create v2");
    let pauser = f.pauser.insecure_clone();
    let ix = f.retire_product_ix(&pauser.pubkey(), 1, 2);
    f.send(ix, &pauser).expect("veto");
    set_time(&mut f.svm, ready + delay);
    let ix = f.activate_product_ix(&admin.pubkey(), 1, 2);
    assert_mutav_err(f.send(ix, &admin), MutavError::ProductNotActive);
}
