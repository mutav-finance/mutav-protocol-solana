//! The valuation seam and the external holdings slot (ADR 0041, ADR 0043;
//! spec §3.9, §5.7): an inert slot, NAV at par and the coverage gate at the
//! haircut, stale values, the cap, moves to custody and back, posts,
//! markdowns, the pending-raise rule, the settlement floor in redemption
//! fills, the custody destination, and the guards on the slot account.
//!
//! A reserve with no slot is every other suite: its totals are 0 and each
//! figure is the settlement-only one. `pay_claim` and the external slot are
//! in `claims.rs` (`pay_claim_is_never_refused_for_coverage`).

use anchor_lang::prelude::Pubkey;
use litesvm::types::TransactionResult;
use mutav::{
    constants::*,
    errors::MutavError,
    events::{
        DestinationActivated, DestinationProposed, ExternalBoundsSet, ExternalMarkdownSet,
        ExternalMoved, ExternalSlotAdded, ExternalValuePosted,
    },
    state::ExternalBounds,
    PendingParam, ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_message::{Hash, Message, VersionedMessage};
use solana_signer::Signer;
use solana_system_interface::instruction::{advance_nonce_account, create_nonce_account};
use solana_transaction::versioned::VersionedTransaction;

const T0: i64 = 1_760_000_000;
const DAY: i64 = 86_400;
/// Hashes of two attestation documents.
const H1: [u8; 32] = [0xa1; 32];
const H2: [u8; 32] = [0xa2; 32];

/// Bounds with a 40-day maximum age and a raise limit of 5,000 per 30 days.
/// Test values, not decided ones.
fn bounds(cap_bps: u16, haircut_bps: u16) -> ExternalBounds {
    ExternalBounds {
        cap_bps,
        haircut_bps,
        max_age_secs: 40 * DAY as u32,
        raise_period_secs: 30 * DAY as u32,
        max_raise_per_period: 5_000 * BRL,
    }
}

/// A reserve of 50,000 with a slot ready to use: `b`, the floor's
/// complement `max_held_bps`, a one-day maximum age of the cached totals,
/// and a pinned custody account whose owner is returned.
fn live(b: ExternalBounds, max_held_bps: u16) -> (Fixture, Keypair) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(50_000 * BRL);
    let owner = f.live_external(b, max_held_bps, DAY as u32);
    (f, owner)
}

fn now(f: &Fixture) -> i64 {
    clock(&f.svm).unix_timestamp
}

/// NAV per share as `refresh` publishes it.
fn nav(f: &mut Fixture) -> u64 {
    f.refresh().expect("refresh");
    f.state().nav_per_share
}

fn gain(amount: u64, attestation_hash: [u8; 32]) -> PendingParam {
    PendingParam::ExternalGain {
        amount,
        attestation_hash,
    }
}

/// The admin proposes `params` on the reserve.
fn propose(f: &mut Fixture, params: Vec<PendingParam>) -> TransactionResult {
    let admin = f.admin.insecure_clone();
    let ix = f.propose_config_change_ix(&admin.pubkey(), f.pdas.config, params);
    f.send(ix, &admin)
}

/// Moves the clock to the pending change's `ready_at` and activates it
/// (after a `refresh` in the same transaction). The clock stays there.
fn activate(f: &mut Fixture) -> TransactionResult {
    let target = f.pdas.config;
    let delay = f.protocol().config_delay_secs.max(MIN_CONFIG_DELAY_SECS);
    let at = now(f) + delay;
    set_time(&mut f.svm, at);
    let payer = f.payer.insecure_clone();
    let ixs = [f.refresh_ix(), f.activate_config_change_ix(target, None)];
    send_ixs(&mut f.svm, &ixs, &[&payer])
}

/// Proposes `params`, waits the config delay and activates.
fn delayed(f: &mut Fixture, params: Vec<PendingParam>) -> TransactionResult {
    propose(f, params)?;
    activate(f)
}

/// The admin drops the pending change.
fn cancel(f: &mut Fixture) {
    let admin = f.admin.insecure_clone();
    let ix = f.cancel_config_change_ix(&admin.pubkey(), f.pdas.config);
    f.send(ix, &admin).expect("cancel");
}

// ===========================================================================
// The slot account
// ===========================================================================

#[test]
fn a_new_slot_is_inert() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(50_000 * BRL);
    let nav0 = nav(&mut f);

    let meta = f.add_external_slot().expect("add_external_slot");
    let x = f.external();
    assert_eq!(
        (x.version, x.kind, x.slot, x.flags, x.reserve_config),
        (
            PROGRAM_LAYOUT_VERSION,
            ASSET_KIND_EXTERNAL,
            1,
            0,
            f.pdas.config
        )
    );
    assert_eq!(
        (x.value, x.posted_at, x.markdown_bps, x.custody_account),
        (0, 0, 0, Pubkey::default())
    );
    assert_eq!(x.bounds(), ExternalBounds::default());
    assert_eq!(x._reserved, [0; 157]);
    let c = f.config();
    assert_eq!((c.adapter_count, c.adapter_bitmap), (1, 1));
    let e = &events::<ExternalSlotAdded>(&meta)[0];
    assert_eq!(
        (e.reserve, e.slot, e.slot_index),
        (f.pdas.config, f.external_pda(), 1)
    );
    // One external slot per reserve.
    assert_already_in_use(f.add_external_slot());

    // It counts nothing: the gates run as before, now with the slot.
    assert_eq!(nav(&mut f), nav0);
    let s = f.state();
    assert_eq!((s.held_par_total, s.held_value_total), (0, 0));
    assert_eq!(s.brs_balance, 50_000 * BRL);

    // Nothing is usable until its bounds are set, each through the delay:
    // a loosening is refused at once, and no raise fits a zero limit.
    assert_mutav_err(
        f.set_external_bounds(bounds(1, 0)),
        MutavError::LooseningNeedsDelay,
    );
    assert_mutav_err(
        propose(&mut f, vec![gain(1, H1)]),
        MutavError::ExternalRaiseLimitExceeded,
    );
    // No custody account is pinned, so nothing can be sent.
    let (_, account) = f.custody();
    let admin = f.admin.insecure_clone();
    let ix = f.move_to_custody_ix(&admin.pubkey(), &account, BRL);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidCustodyAccount);
}

#[test]
fn a_pinned_slot_with_no_bounds_still_takes_nothing() {
    // The custody account alone does not open the slot: every bound is 0.
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(50_000 * BRL);
    f.add_external_slot().unwrap();
    let (_, account) = f.custody();
    f.install_destination(DEST_CUSTODY, &account).unwrap();
    assert_mutav_err(f.move_to_custody(BRL), MutavError::ExternalValueStale);
    assert_eq!(f.balance(&account), 0);
    assert_eq!(f.state().brs_balance, 50_000 * BRL);
}

#[test]
fn only_the_protocol_admin_manages_the_slot() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    let custody = f.external().custody_account;
    let stranger = f.funded();
    for by in [
        f.pauser.insecure_clone(),
        f.operator.insecure_clone(),
        stranger,
    ] {
        let k = by.pubkey();
        let ix = f.set_external_bounds_ix(&k, ExternalBounds::default());
        assert_mutav_err(f.send(ix, &by), MutavError::Unauthorized);
        let ix = f.post_external_value_ix(&k, 0, H1);
        assert_mutav_err(f.send(ix, &by), MutavError::Unauthorized);
        let ix = f.move_to_custody_ix(&k, &custody, BRL);
        assert_mutav_err(f.send(ix, &by), MutavError::Unauthorized);
    }
    // Nor does anyone else add a slot.
    let mut g = Fixture::new();
    let stranger = g.funded();
    let ix = g.add_external_slot_ix(&stranger.pubkey());
    assert_mutav_err(g.send(ix, &stranger), MutavError::Unauthorized);
}

#[test]
fn the_gates_take_the_slot_and_only_the_slot() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    let payer = f.payer.insecure_clone();
    // Without it a gate refuses.
    let mut ix = f.refresh_ix();
    ix.accounts.pop();
    assert_mutav_err(
        send_ix(&mut f.svm, ix, &[&payer]),
        MutavError::AssetSlotMismatch,
    );
    // A copy of the slot at another address is not the slot.
    let forged = Pubkey::new_unique();
    let acc = f.svm.get_account(&f.external_pda()).unwrap();
    f.svm.set_account(forged, acc).unwrap();
    let mut ix = f.refresh_ix();
    ix.accounts.last_mut().unwrap().pubkey = forged;
    assert_mutav_err(
        send_ix(&mut f.svm, ix, &[&payer]),
        MutavError::AssetSlotMismatch,
    );
    // Nor is another account of this program.
    let mut ix = f.refresh_ix();
    ix.accounts.last_mut().unwrap().pubkey = f.pdas.state;
    assert_mutav_err(
        send_ix(&mut f.svm, ix, &[&payer]),
        MutavError::AssetSlotMismatch,
    );
    f.refresh().expect("with the slot");
}

#[test]
fn a_newer_slot_layout_is_refused() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    let mut x = f.external();
    x.version = PROGRAM_LAYOUT_VERSION + 1;
    f.write_external(&x);
    assert_mutav_err(f.refresh(), MutavError::UnsupportedVersion);
    assert_mutav_err(
        f.set_external_bounds(ExternalBounds::default()),
        MutavError::UnsupportedVersion,
    );
    assert_mutav_err(f.move_to_custody(BRL), MutavError::UnsupportedVersion);
    assert_mutav_err(f.post_external_value(0, H1), MutavError::UnsupportedVersion);
    // An unknown flag fails the same way.
    x.version = PROGRAM_LAYOUT_VERSION;
    x.flags = 1 << 1;
    f.write_external(&x);
    assert_mutav_err(f.refresh(), MutavError::UnsupportedVersion);
    x.flags = 0;
    f.write_external(&x);
    f.refresh().expect("the current layout");
}

#[test]
fn the_slots_padding_survives_every_instruction() {
    let (mut f, owner) = live(bounds(3_000, 0), 4_000);
    let mut x = f.external();
    x._reserved = [0xa5; 157];
    f.write_external(&x);
    let pauser = f.pauser.insecure_clone();

    f.move_to_custody(5_000 * BRL).unwrap();
    f.return_from_custody(&owner, 1_000 * BRL).unwrap();
    f.post_external_value(1, H1).unwrap();
    f.mark_down_external(&pauser, 1).unwrap();
    f.set_external_bounds(ExternalBounds {
        cap_bps: 2_999,
        ..bounds(3_000, 0)
    })
    .unwrap();
    f.refresh().unwrap();
    delayed(
        &mut f,
        vec![
            PendingParam::ExternalMarkdown { from: 1, to: 0 },
            gain(BRL, H2),
        ],
    )
    .unwrap();
    let (_, other) = f.custody();
    f.install_destination(DEST_CUSTODY, &other).unwrap();
    assert_eq!(f.external()._reserved, [0xa5; 157]);
}

// ===========================================================================
// Valuation: par for NAV, the haircut for the coverage gate
// ===========================================================================

#[test]
fn a_move_out_leaves_nav_where_it_was() {
    // Cap 30%, haircut 10%, floor 60%.
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    let nav0 = nav(&mut f);
    let custody = f.external().custody_account;

    let meta = f.move_to_custody(10_000 * BRL).expect("move_to_custody");
    let t = now(&f);
    let (s, x) = (f.state(), f.external());
    assert_eq!(
        (x.value, x.sent_total, x.returned_total, x.posted_at),
        (10_000 * BRL, 10_000 * BRL, 0, t)
    );
    // Booked at once: at par for NAV, at the haircut for the gate.
    assert_eq!(
        (
            s.brs_balance,
            s.held_par_total,
            s.held_value_total,
            s.held_valued_at
        ),
        (40_000 * BRL, 10_000 * BRL, 9_000 * BRL, t)
    );
    assert_eq!(
        (f.balance(&f.pdas.reserve), f.balance(&custody)),
        (40_000 * BRL, 10_000 * BRL)
    );
    let e = &events::<ExternalMoved>(&meta)[0];
    assert_eq!(
        (
            e.reserve,
            e.direction,
            e.custody_account,
            e.amount,
            e.value_before,
            e.value_after,
            e.brs_balance_after
        ),
        (
            f.pdas.config,
            EXTERNAL_OUT,
            custody,
            10_000 * BRL,
            0,
            10_000 * BRL,
            40_000 * BRL
        )
    );

    // NAV counts the external portion at par: it did not move.
    assert_eq!(nav(&mut f), nav0);
    assert!(!f.state().fulfil_halted);

    // The coverage gate counts it at its haircut: 40,000 + 9,000 back
    // 49,000 of cover at c = 1.0, and not one unit more.
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .expect("30,000");
    f.register(guarantee_args(unique_hash(), 19_000 * BRL, 0))
        .expect("19,000: 49,000 in all");
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 1, 0)),
        MutavError::InsufficientFreeCapital,
    );
}

#[test]
fn a_move_out_is_refused_over_the_cap() {
    // Cap 30% of 50,000 is 15,000 (the floor, 60%, is not reached).
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    assert_mutav_err(
        f.move_to_custody(15_000 * BRL + 1),
        MutavError::ExternalCapExceeded,
    );
    assert_eq!(f.state().brs_balance, 50_000 * BRL, "nothing moved");
    f.move_to_custody(15_000 * BRL).expect("exactly the cap");
    assert_mutav_err(f.move_to_custody(1), MutavError::ExternalCapExceeded);
    assert_eq!(f.external().value, 15_000 * BRL);
}

#[test]
fn a_move_out_is_refused_under_the_floor() {
    // Floor 80% of 50,000 is 40,000 (the cap, 50%, is not reached).
    let (mut f, _) = live(bounds(5_000, 0), 2_000);
    assert_mutav_err(
        f.move_to_custody(10_000 * BRL + 1),
        MutavError::SettlementFloorBreached,
    );
    f.move_to_custody(10_000 * BRL).expect("exactly the floor");
    assert_mutav_err(f.move_to_custody(1), MutavError::SettlementFloorBreached);

    // The floor's second term: `provisions + max_claim_per_period` (20,000
    // in the test caps), with no share floor and no cap in the way.
    let (mut f, _) = live(bounds(10_000, 0), 10_000);
    assert_eq!(f.config().caps.max_claim_per_period, 20_000 * BRL);
    assert_mutav_err(
        f.move_to_custody(30_000 * BRL + 1),
        MutavError::SettlementFloorBreached,
    );
    f.move_to_custody(30_000 * BRL)
        .expect("20,000 stays for claims");
}

#[test]
fn a_move_out_never_leaves_the_reserve_under_covered() {
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    f.register(guarantee_args(unique_hash(), 19_000 * BRL, 0))
        .unwrap();
    // 49,000 of cover. Sending 10,000 leaves 40,000 + 9,000: just enough.
    f.move_to_custody(10_000 * BRL).expect("49,000 counted");
    // 1,000 more would leave 39,000 + 9,900.
    assert_mutav_err(f.move_to_custody(1_000 * BRL), MutavError::UnderCovered);
    assert_eq!(f.external().value, 10_000 * BRL);
}

#[test]
fn a_move_out_has_its_own_refusals() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    let admin = f.admin.insecure_clone();
    assert_mutav_err(f.move_to_custody(0), MutavError::InvalidParameter);
    // Only to the pinned account.
    let (_, other) = f.custody();
    let ix = f.move_to_custody_ix(&admin.pubkey(), &other, BRL);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidCustodyAccount);
    assert_mutav_err(
        f.move_to_custody(50_000 * BRL + 1),
        MutavError::InsufficientLiquidBalance,
    );
    f.move_to_custody(5_000 * BRL).unwrap();

    // A marked-down slot takes no more.
    let pauser = f.pauser.insecure_clone();
    f.mark_down_external(&pauser, 1).unwrap();
    assert_mutav_err(f.move_to_custody(BRL), MutavError::ExternalMarkedDown);

    // Nor does anything leave while the protocol is paused.
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    assert_mutav_err(f.move_to_custody(BRL), MutavError::Paused);
}

#[test]
fn a_stale_post_counts_zero_and_stops_no_valuation() {
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    assert_eq!(nav(&mut f), NAV_SCALE);

    // 40 days and a second later the post is too old: it counts 0 in NAV
    // and in the gate. `refresh` still runs and publishes the rest.
    let t = now(&f) + 40 * DAY + 1;
    set_time(&mut f.svm, t);
    assert_eq!(nav(&mut f), NAV_SCALE / 10 * 8, "40,000 for 50,000 shares");
    let s = f.state();
    assert_eq!(
        (s.held_par_total, s.held_value_total, s.held_valued_at),
        (0, 0, t)
    );
    assert_eq!(f.external().value, 10_000 * BRL, "the booking stays");
    // The move is beyond the NAV guard: fills halt (fail closed).
    assert!(s.fulfil_halted);
    // Nothing more is sent on a stale value.
    assert_mutav_err(f.move_to_custody(BRL), MutavError::ExternalValueStale);

    // A new post, even one that only confirms the value, restarts its age.
    f.post_external_value(0, H1).unwrap();
    assert_eq!(nav(&mut f), NAV_SCALE);
    assert_eq!(f.state().held_par_total, 10_000 * BRL);
    // The halt stays until the protocol admin clears it.
    assert!(f.state().fulfil_halted);
    f.clear_fulfil_halt().expect("clear_fulfil_halt");
    f.move_to_custody(BRL).expect("fresh again");
}

#[test]
fn stale_cached_totals_count_zero_until_the_next_valuation() {
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    f.register(guarantee_args(unique_hash(), 30_000 * BRL, 0))
        .unwrap();
    // A day and a second later the cached totals are too old for a gate
    // that only reads them: 19,000 more needs 49,000, and 40,000 count.
    let t = now(&f) + DAY + 1;
    set_time(&mut f.svm, t);
    assert_mutav_err(
        f.register(guarantee_args(unique_hash(), 19_000 * BRL, 0)),
        MutavError::InsufficientFreeCapital,
    );
    // Anyone re-values with `refresh`; the post itself is still fresh.
    assert_eq!(nav(&mut f), NAV_SCALE);
    f.register(guarantee_args(unique_hash(), 19_000 * BRL, 0))
        .expect("after refresh");
}

#[test]
fn the_cap_clamps_the_counted_value() {
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    // A lower cap applies at once. 10% of the total, with 40,000 in the
    // settlement asset, is 40,000 / 9: the rest of the 10,000 stops counting.
    let old = bounds(3_000, 1_000);
    let new = ExternalBounds {
        cap_bps: 1_000,
        ..old
    };
    let meta = f.set_external_bounds(new).expect("tighten");
    let par = 40_000 * BRL / 9;
    let s = f.state();
    assert_eq!(par, 4_444_444_444);
    assert_eq!(
        (s.held_par_total, s.held_value_total),
        (par, par * 9_000 / 10_000)
    );
    assert_eq!(s.held_value_total, 3_999_999_999);
    assert_eq!(f.external().value, 10_000 * BRL, "the booking stays");
    let e = &events::<ExternalBoundsSet>(&meta)[0];
    assert_eq!((e.reserve, e.old, e.new), (f.pdas.config, old, new));
    // Raising it back is a loosening: not at once.
    assert_mutav_err(f.set_external_bounds(old), MutavError::LooseningNeedsDelay);
    assert_mutav_err(
        f.set_external_bounds(ExternalBounds {
            cap_bps: 10_001,
            ..new
        }),
        MutavError::LooseningNeedsDelay,
    );
    // After its delay it counts in full again.
    delayed(&mut f, vec![PendingParam::ExternalBounds(old)]).expect("loosen");
    assert_eq!(f.state().held_par_total, 10_000 * BRL);
    assert_eq!(f.external().bounds(), old);
    // Bounds that are not shares, or a raise limit with no window, never
    // enter, by either path.
    for bad in [
        ExternalBounds {
            haircut_bps: 10_001,
            ..old
        },
        ExternalBounds {
            raise_period_secs: 0,
            max_raise_per_period: 1,
            ..ExternalBounds::default()
        },
    ] {
        assert_mutav_err(
            propose(&mut f, vec![PendingParam::ExternalBounds(bad)]),
            MutavError::InvalidParameter,
        );
    }
}

// ===========================================================================
// Returns
// ===========================================================================

#[test]
fn a_return_books_the_measured_amount_and_floors_at_zero() {
    let (mut f, owner) = live(bounds(3_000, 1_000), 4_000);
    let custody = f.external().custody_account;
    f.move_to_custody(10_000 * BRL).unwrap();
    let nav0 = nav(&mut f);

    let meta = f
        .return_from_custody(&owner, 4_000 * BRL)
        .expect("return_from_custody");
    let (s, x) = (f.state(), f.external());
    assert_eq!(
        (x.value, x.sent_total, x.returned_total),
        (6_000 * BRL, 10_000 * BRL, 4_000 * BRL)
    );
    assert_eq!(
        (s.brs_balance, s.held_par_total, s.held_value_total),
        (44_000 * BRL, 6_000 * BRL, 5_400 * BRL)
    );
    assert_eq!(
        (f.balance(&f.pdas.reserve), f.balance(&custody)),
        (44_000 * BRL, 6_000 * BRL)
    );
    let e = &events::<ExternalMoved>(&meta)[0];
    assert_eq!(
        (e.direction, e.amount, e.value_before, e.value_after),
        (EXTERNAL_BACK, 4_000 * BRL, 10_000 * BRL, 6_000 * BRL)
    );
    assert_eq!(e.brs_balance_after, 44_000 * BRL);
    assert_eq!(nav(&mut f), nav0, "value-neutral");

    // Only the pinned account returns, signed by its own token authority.
    assert_mutav_err(
        f.return_from_custody(&owner, 0),
        MutavError::InvalidParameter,
    );
    let (other_owner, other) = f.custody();
    f.mint_brs(&other, 1_000 * BRL);
    let ix = f.return_from_custody_ix(&other_owner.pubkey(), &other, 1_000 * BRL);
    assert_mutav_err(f.send(ix, &other_owner), MutavError::InvalidCustodyAccount);
    let ix = f.return_from_custody_ix(&other_owner.pubkey(), &custody, 1_000 * BRL);
    assert!(f.send(ix, &other_owner).is_err(), "not its authority");
    assert_eq!(f.external().value, 6_000 * BRL);

    // A return is never paused. One above the booked value floors it at 0:
    // the excess (300 here, earned in custody) is already in the settlement
    // asset, and NAV rises by it.
    let pauser = f.pauser.insecure_clone();
    f.send(f.pause_ix(&pauser.pubkey()), &pauser).unwrap();
    f.mint_brs(&custody, 300 * BRL);
    let meta = f
        .return_from_custody(&owner, 6_300 * BRL)
        .expect("more than was booked");
    let e = &events::<ExternalMoved>(&meta)[0];
    assert_eq!(
        (e.amount, e.value_before, e.value_after, e.brs_balance_after),
        (6_300 * BRL, 6_000 * BRL, 0, 50_300 * BRL)
    );
    let (s, x) = (f.state(), f.external());
    assert_eq!((x.value, x.returned_total), (0, 10_300 * BRL));
    assert_eq!(
        (s.brs_balance, s.held_par_total, s.held_value_total),
        (50_300 * BRL, 0, 0)
    );
    assert_eq!(nav(&mut f), NAV_SCALE / 1_000 * 1_006);
}

// ===========================================================================
// Posts: a lowering at once, a raise after its delay
// ===========================================================================

#[test]
fn a_lowering_is_immediate_and_a_raise_waits_its_delay() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();

    // A loss applies at once and records the attestation it is based on.
    let t = now(&f) + 10;
    set_time(&mut f.svm, t);
    let meta = f.post_external_value(100 * BRL, H1).expect("a loss");
    let x = f.external();
    assert_eq!(
        (x.value, x.posted_at, x.attestation_hash),
        (9_900 * BRL, t, H1)
    );
    assert_eq!(f.state().held_par_total, 9_900 * BRL);
    let e = &events::<ExternalValuePosted>(&meta)[0];
    assert_eq!(
        (e.reserve, e.value_before, e.value_after, e.attestation_hash),
        (f.pdas.config, 10_000 * BRL, 9_900 * BRL, H1)
    );

    // A raise is proposed: nothing changes, and it is pending.
    propose(&mut f, vec![gain(300 * BRL, H2)]).expect("propose a raise");
    let x = f.external();
    assert!(x.raise_pending());
    assert_eq!((x.value, x.attestation_hash), (9_900 * BRL, H1));
    assert_eq!(f.state().held_par_total, 9_900 * BRL);
    // Not before the config delay.
    let payer = f.payer.insecure_clone();
    let ix = f.activate_config_change_ix(f.pdas.config, None);
    assert_mutav_err(f.send(ix, &payer), MutavError::ConfigChangeNotReady);

    let meta = activate(&mut f).expect("activate the raise");
    let t = now(&f);
    let x = f.external();
    assert!(!x.raise_pending());
    assert_eq!(
        (x.value, x.posted_at, x.attestation_hash),
        (10_200 * BRL, t, H2)
    );
    assert_eq!((x.raise_window_start, x.raised_in_window), (t, 300 * BRL));
    assert_eq!(f.state().held_par_total, 10_200 * BRL);
    let e = &events::<ExternalValuePosted>(&meta)[0];
    assert_eq!(
        (e.value_before, e.value_after, e.attestation_hash),
        (9_900 * BRL, 10_200 * BRL, H2)
    );
    // A loss larger than the value floors it at 0.
    f.post_external_value(u64::MAX, H1).unwrap();
    assert_eq!(f.external().value, 0);
    assert_eq!(f.state().held_par_total, 0);
}

#[test]
fn a_pending_raise_can_be_vetoed() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    let g = f.with_guardian();
    let (pauser, admin) = (f.pauser.insecure_clone(), f.admin.insecure_clone());
    let stranger = f.funded();
    let target = f.pdas.config;

    for by in [&pauser, &g, &admin] {
        propose(&mut f, vec![gain(300 * BRL, H2)]).unwrap();
        assert!(f.external().raise_pending());
        let ix = f.cancel_config_change_ix(&stranger.pubkey(), target);
        assert_mutav_err(f.send(ix, &stranger), MutavError::Unauthorized);
        let ix = f.cancel_config_change_ix(&by.pubkey(), target);
        f.send(ix, by).expect("veto");
        let x = f.external();
        assert!(!x.raise_pending(), "no longer pending");
        assert_eq!((x.value, x.raised_in_window), (10_000 * BRL, 0));
        // The pending change is closed.
        assert!(f
            .svm
            .get_account(&pending_config_pda(&target))
            .is_none_or(|a| a.data.is_empty()));
    }

    // A veto that leaves the slot out is refused, so the flag never sticks.
    propose(&mut f, vec![gain(300 * BRL, H2)]).unwrap();
    let mut ix = f.cancel_config_change_ix(&pauser.pubkey(), target);
    ix.accounts.pop();
    assert_mutav_err(f.send(ix, &pauser), MutavError::AssetSlotMismatch);
    // So is an activation without it.
    let at = now(&f) + f.protocol().config_delay_secs;
    set_time(&mut f.svm, at);
    let mut ix = f.activate_config_change_ix(target, None);
    ix.accounts.pop();
    let payer = f.payer.insecure_clone();
    assert_mutav_err(f.send(ix, &payer), MutavError::AssetSlotMismatch);
    assert!(f.external().raise_pending());
}

#[test]
fn the_raise_limit_holds_per_period() {
    // 5,000 per 30 days; a 100% cap and no share floor, so only the limit
    // is in the way.
    let (mut f, _) = live(bounds(10_000, 0), 10_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    assert_mutav_err(
        propose(&mut f, vec![gain(0, H1)]),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        propose(&mut f, vec![gain(5_000 * BRL + 1, H1)]),
        MutavError::ExternalRaiseLimitExceeded,
    );
    delayed(&mut f, vec![gain(3_000 * BRL, H1)]).expect("3,000");
    let window = now(&f);
    assert_eq!(f.external().raise_window_start, window);
    // 2,000 more fit the window, and not one unit beyond.
    assert_mutav_err(
        propose(&mut f, vec![gain(2_000 * BRL + 1, H2)]),
        MutavError::ExternalRaiseLimitExceeded,
    );
    delayed(&mut f, vec![gain(2_000 * BRL, H2)]).expect("2,000: the limit");
    assert_mutav_err(
        propose(&mut f, vec![gain(1, H2)]),
        MutavError::ExternalRaiseLimitExceeded,
    );
    assert_eq!(f.external().raised_in_window, 5_000 * BRL);
    // A new window starts 30 days after the last one did.
    set_time(&mut f.svm, window + 30 * DAY);
    delayed(&mut f, vec![gain(5_000 * BRL, H1)]).expect("a new window");
    let x = f.external();
    assert_eq!((x.value, x.raised_in_window), (20_000 * BRL, 5_000 * BRL));
    assert!(x.raise_window_start > window);
    // One raise per proposal.
    assert_mutav_err(
        propose(&mut f, vec![gain(1, H1), gain(1, H2)]),
        MutavError::DuplicateParam,
    );
}

#[test]
fn a_raise_is_checked_again_when_it_is_activated() {
    let (mut f, _) = live(bounds(10_000, 0), 10_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    propose(&mut f, vec![gain(3_000 * BRL, H1)]).unwrap();
    // The limit is tightened while the raise waits.
    f.set_external_bounds(ExternalBounds {
        max_raise_per_period: 2_000 * BRL,
        ..bounds(10_000, 0)
    })
    .expect("tighten at once");
    assert_mutav_err(activate(&mut f), MutavError::ExternalRaiseLimitExceeded);
    let x = f.external();
    assert!(x.raise_pending());
    assert_eq!(x.value, 10_000 * BRL);
    cancel(&mut f);
    assert!(!f.external().raise_pending());
}

#[test]
fn a_large_post_halts_fills_until_the_halt_is_cleared() {
    // The NAV guard is as it was: a value change beyond `max_nav_move_bps`
    // (1% in the test caps) halts fills, fail closed.
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    f.post_external_value(1_000 * BRL, H1).unwrap();
    assert_eq!(nav(&mut f), NAV_SCALE / 100 * 98);
    assert!(f.state().fulfil_halted);
    assert_mutav_err(f.fulfil_redeems(1, u64::MAX, &[]), MutavError::FulfilHalted);
    f.clear_fulfil_halt().expect("clear_fulfil_halt");
    assert!(!f.state().fulfil_halted);
}

// ===========================================================================
// Markdowns
// ===========================================================================

#[test]
fn guardians_and_the_pauser_mark_down_and_only_upwards() {
    let (mut f, _) = live(bounds(3_000, 1_000), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    let g = f.with_guardian();
    let (pauser, admin) = (f.pauser.insecure_clone(), f.admin.insecure_clone());
    let (operator, stranger) = (f.operator.insecure_clone(), f.funded());

    // A guardian marks 20% down, at once: in NAV and in the gate.
    let meta = f.mark_down_external(&g, 2_000).expect("a guardian");
    let (s, x) = (f.state(), f.external());
    assert_eq!((x.value, x.markdown_bps), (10_000 * BRL, 2_000));
    assert_eq!(
        (s.held_par_total, s.held_value_total),
        (8_000 * BRL, 7_200 * BRL)
    );
    let e = &events::<ExternalMarkdownSet>(&meta)[0];
    assert_eq!(
        (e.reserve, e.by, e.old_bps, e.new_bps),
        (f.pdas.config, g.pubkey(), 0, 2_000)
    );

    // The pauser raises it. Nobody lowers or repeats it at once.
    f.mark_down_external(&pauser, 5_000).expect("the pauser");
    for (by, bps) in [(&pauser, 4_999), (&g, 5_000), (&admin, 0), (&g, 10_001)] {
        assert_mutav_err(f.mark_down_external(by, bps), MutavError::InvalidParameter);
    }
    for by in [&operator, &stranger] {
        assert_mutav_err(f.mark_down_external(by, 6_000), MutavError::Unauthorized);
    }
    f.mark_down_external(&admin, 6_000)
        .expect("the protocol admin");
    assert_eq!(f.state().held_par_total, 4_000 * BRL);

    // Undoing it is a delayed change, bound to the markdown it lowers.
    assert_mutav_err(
        propose(
            &mut f,
            vec![PendingParam::ExternalMarkdown {
                from: 6_000,
                to: 6_000,
            }],
        ),
        MutavError::InvalidParameter,
    );
    assert_mutav_err(
        propose(
            &mut f,
            vec![PendingParam::ExternalMarkdown { from: 5_000, to: 0 }],
        ),
        MutavError::ExternalMarkdownChanged,
    );
    propose(
        &mut f,
        vec![PendingParam::ExternalMarkdown { from: 6_000, to: 0 }],
    )
    .expect("propose the lowering");
    assert_eq!(f.external().markdown_bps, 6_000, "not yet");
    // A new markdown while it waits: the old lowering no longer applies.
    f.mark_down_external(&g, 7_000).expect("a new emergency");
    assert_mutav_err(activate(&mut f), MutavError::ExternalMarkdownChanged);
    assert_eq!(f.external().markdown_bps, 7_000);
    cancel(&mut f);

    let meta = delayed(
        &mut f,
        vec![PendingParam::ExternalMarkdown {
            from: 7_000,
            to: 1_000,
        }],
    )
    .expect("the lowering, after its delay");
    assert_eq!(f.external().markdown_bps, 1_000);
    let s = f.state();
    assert_eq!(
        (s.held_par_total, s.held_value_total),
        (9_000 * BRL, 8_100 * BRL)
    );
    let e = &events::<ExternalMarkdownSet>(&meta)[0];
    assert_eq!((e.by, e.old_bps, e.new_bps), (admin.pubkey(), 7_000, 1_000));
}

// ===========================================================================
// Fills
// ===========================================================================

#[test]
fn deposit_fills_wait_for_a_pending_raise() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    let inv = f.investor(10_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 5_000 * BRL);
    let (r, d) = f.request_deposit(&inv, &list, 2_000 * BRL);
    r.unwrap();
    let (r, redeem) = f.request_redeem(&inv, &list, 1_000 * BRL);
    r.unwrap();

    propose(&mut f, vec![gain(300 * BRL, H2)]).expect("propose a raise");
    // Requests, cancels and redemption fills still run.
    let (r, d2) = f.request_deposit(&inv, &list, 1_000 * BRL);
    r.expect("a request while a raise is pending");
    f.cancel_deposit(&inv, d2).expect("a cancel");
    f.fulfil_redeems(1, u64::MAX, &[redeem])
        .expect("a redemption fill");
    // No deposit is filled at the price before a known raise.
    let before = f.raw_state_but_events();
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::ExternalRaisePending);
    assert_eq!(f.raw_state_but_events(), before);
    assert_eq!(f.deposit_request(d).unwrap().status, DEPOSIT_PENDING);

    activate(&mut f).expect("activate the raise");
    f.fulfil_deposits(1, &[d]).expect("after the raise");
    let r = f.deposit_request(d).unwrap();
    assert_eq!(r.status, DEPOSIT_FULFILLED);
    assert!(r.nav_at_fulfil > NAV_SCALE, "priced after the raise");
    assert!(r.shares_out < 2_000 * BRL);
}

#[test]
fn deposit_fills_run_again_after_a_veto() {
    let (mut f, _) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    let inv = f.investor(10_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    let (r, d) = f.request_deposit(&inv, &list, 2_000 * BRL);
    r.unwrap();
    propose(&mut f, vec![gain(300 * BRL, H2)]).unwrap();
    assert_mutav_err(f.fulfil_deposits(1, &[d]), MutavError::ExternalRaisePending);
    cancel(&mut f);
    f.fulfil_deposits(1, &[d]).expect("after the veto");
    assert_eq!(f.deposit_request(d).unwrap().nav_at_fulfil, NAV_SCALE);
}

/// Publishes the NAV as it is now and clears the halt a large move raises,
/// so only the external slot's own rule is left to refuse a fill.
fn accept_nav(f: &mut Fixture) {
    f.refresh().expect("refresh");
    if f.state().fulfil_halted {
        f.clear_fulfil_halt().expect("clear_fulfil_halt");
    }
}

/// `live`, with 10,000 of the 50,000 in custody, an investor holding 5,000
/// shares and its pending deposit request of 2,000.
fn with_a_deposit() -> (Fixture, Keypair, Investor, Allowlist, u64) {
    let (mut f, owner) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(10_000 * BRL).unwrap();
    let inv = f.investor(20_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 5_000 * BRL);
    let (r, d) = f.request_deposit(&inv, &list, 2_000 * BRL);
    r.unwrap();
    (f, owner, inv, list, d)
}

/// The deposit fill is refused with `e` and changes nothing.
fn assert_fill_refused(f: &mut Fixture, d: u64, e: MutavError) {
    let before = f.raw_state_but_events();
    assert_mutav_err(f.fulfil_deposits(1, &[d]), e);
    assert_eq!(f.raw_state_but_events(), before);
    assert_eq!(f.deposit_request(d).unwrap().status, DEPOSIT_PENDING);
}

#[test]
fn deposit_fills_wait_for_a_stale_external_value() {
    let (mut f, _, inv, list, d) = with_a_deposit();
    let t = now(&f) + 40 * DAY + 1;
    set_time(&mut f.svm, t);
    // The protocol admin accepts the lower NAV: the value counts 0, and a
    // post that loses nothing would bring all of it back at once.
    accept_nav(&mut f);
    assert!(f.state().nav_per_share < NAV_SCALE);
    assert_fill_refused(&mut f, d, MutavError::ExternalValueStale);

    // Requests, cancels and redemption fills still run.
    let (r, d2) = f.request_deposit(&inv, &list, 1_000 * BRL);
    r.expect("a request");
    f.cancel_deposit(&inv, d2).expect("a cancel");
    let (r, redeem) = f.request_redeem(&inv, &list, 2_000 * BRL);
    r.unwrap();
    f.fulfil_redeems(1, u64::MAX, &[redeem])
        .expect("a redemption fill");

    // A post that confirms the value: it counts again, and so do fills.
    f.post_external_value(0, H1).unwrap();
    accept_nav(&mut f);
    f.fulfil_deposits(1, &[d]).expect("after a post");
    assert!(f.deposit_request(d).unwrap().nav_at_fulfil >= NAV_SCALE);
}

#[test]
fn deposit_fills_wait_while_the_reserve_counts_no_external_value() {
    // The post is fresh, but the reserve's own maximum age is 0: the cached
    // totals never count, whatever the slot says.
    let (mut f, _, _, _, d) = with_a_deposit();
    f.set_config(vec![ReserveParam::MaxValueAgeSecs(0)])
        .expect("tighten");
    accept_nav(&mut f);
    assert!(f.external().is_fresh(now(&f)));
    assert_fill_refused(&mut f, d, MutavError::ExternalValueStale);
}

#[test]
fn deposit_fills_wait_while_the_external_value_is_marked_down() {
    let (mut f, _, _, _, d) = with_a_deposit();
    // One basis point moves NAV by less than its guard (no halt), and is
    // refused all the same.
    let pauser = f.pauser.insecure_clone();
    f.mark_down_external(&pauser, 1).unwrap();
    f.refresh().unwrap();
    assert!(!f.state().fulfil_halted);
    assert_fill_refused(&mut f, d, MutavError::ExternalMarkedDown);

    // A post that writes the whole value off leaves nothing that could come
    // back: fills run, with the markdown still in place.
    f.post_external_value(u64::MAX, H1).unwrap();
    accept_nav(&mut f);
    assert_eq!((f.external().value, f.external().markdown_bps), (0, 1));
    f.fulfil_deposits(1, &[d]).expect("an empty slot");
}

#[test]
fn deposit_fills_wait_while_the_external_value_is_capped() {
    let (mut f, owner, _, _, d) = with_a_deposit();
    f.set_external_bounds(ExternalBounds {
        cap_bps: 1_000,
        ..bounds(3_000, 0)
    })
    .expect("tighten");
    accept_nav(&mut f);
    assert!(f.state().held_par_total < f.external().value);
    assert_fill_refused(&mut f, d, MutavError::ExternalCapExceeded);

    // Back within the cap, the whole value counts and fills run.
    f.return_from_custody(&owner, 6_000 * BRL).unwrap();
    accept_nav(&mut f);
    assert_eq!(f.state().held_par_total, 4_000 * BRL);
    f.fulfil_deposits(1, &[d]).expect("within the cap");
}

/// Each kind of pending change that can raise the value NAV counts, and the
/// refusal left once it is dropped: none, or the markdown still in place.
fn raising_changes() -> [(PendingParam, Option<MutavError>); 4] {
    let b = bounds(3_000, 0);
    let wider = ExternalBounds {
        cap_bps: b.cap_bps + 1,
        ..b
    };
    let older = ExternalBounds {
        max_age_secs: b.max_age_secs + 1,
        ..b
    };
    [
        (gain(30 * BRL, H2), None),
        (PendingParam::ExternalBounds(wider), None),
        (PendingParam::ExternalBounds(older), None),
        (
            PendingParam::ExternalMarkdown { from: 10, to: 0 },
            Some(MutavError::ExternalMarkedDown),
        ),
    ]
}

/// `with_a_deposit` with `change` pending: the flag is set, and deposit
/// fills are refused for it.
fn with_a_pending_raise(change: PendingParam) -> (Fixture, u64) {
    let (mut f, _, _, _, d) = with_a_deposit();
    if let PendingParam::ExternalMarkdown { from, .. } = change {
        let pauser = f.pauser.insecure_clone();
        f.mark_down_external(&pauser, from).unwrap();
    }
    propose(&mut f, vec![change]).expect("propose");
    assert!(f.external().raise_pending(), "{change:?}");
    assert_fill_refused(&mut f, d, MutavError::ExternalRaisePending);
    (f, d)
}

/// The flag is clear; a fill runs, unless the slot itself still refuses it.
fn assert_raise_dropped(f: &mut Fixture, d: u64, left: Option<MutavError>) {
    assert!(!f.external().raise_pending());
    match left {
        Some(e) => assert_fill_refused(f, d, e),
        None => {
            f.fulfil_deposits(1, &[d]).expect("a fill");
        }
    }
}

#[test]
fn a_vetoed_raise_of_any_kind_is_no_longer_pending() {
    for (change, left) in raising_changes() {
        let (mut f, d) = with_a_pending_raise(change);
        let pauser = f.pauser.insecure_clone();
        let ix = f.cancel_config_change_ix(&pauser.pubkey(), f.pdas.config);
        // Never without the slot, so the flag cannot stay behind.
        let mut without = ix.clone();
        without.accounts.pop();
        assert_mutav_err(f.send(without, &pauser), MutavError::AssetSlotMismatch);
        assert!(f.external().raise_pending());
        f.send(ix, &pauser).expect("veto");
        assert_raise_dropped(&mut f, d, left);
    }
}

#[test]
fn an_activated_raise_of_any_kind_is_no_longer_pending() {
    for (change, _) in raising_changes() {
        let (mut f, d) = with_a_pending_raise(change);
        activate(&mut f).expect("activate");
        // The whole value counts now, the raise included.
        assert_eq!(f.state().held_par_total, f.external().value);
        assert_raise_dropped(&mut f, d, None);
    }
}

#[test]
fn an_expired_raise_of_any_kind_waits_for_anyone_to_clear_it() {
    for (change, left) in raising_changes() {
        let (mut f, d) = with_a_pending_raise(change);
        let at = now(&f) + f.protocol().config_delay_secs + HANDOVER_WINDOW_SECS;
        set_time(&mut f.svm, at);
        // It can no longer be activated; the flag stands until it is cleared.
        let payer = f.payer.insecure_clone();
        let ix = f.activate_config_change_ix(f.pdas.config, None);
        assert_mutav_err(f.send(ix, &payer), MutavError::HandoverExpired);
        assert_fill_refused(&mut f, d, MutavError::ExternalRaisePending);
        let stranger = f.funded();
        let ix = f.cancel_config_change_ix(&stranger.pubkey(), f.pdas.config);
        f.send(ix, &stranger).expect("anyone clears it");
        assert_raise_dropped(&mut f, d, left);
    }
}

#[test]
fn a_change_that_cannot_raise_the_counted_value_is_no_raise() {
    // The raise limit is read by a later raise only, and the haircut by the
    // coverage gate only: NAV counts the same value.
    let (mut f, _, _, _, d) = with_a_deposit();
    let b = f.external().bounds();
    f.set_external_bounds(ExternalBounds {
        haircut_bps: 1_000,
        ..b
    })
    .unwrap();
    let looser = ExternalBounds {
        max_raise_per_period: b.max_raise_per_period + 1,
        raise_period_secs: b.raise_period_secs - 1,
        ..b
    };
    propose(&mut f, vec![PendingParam::ExternalBounds(looser)]).unwrap();
    assert_raise_dropped(&mut f, d, None);
}

#[test]
fn the_pending_raise_flag_stands_for_the_reserves_one_pending_change() {
    let (mut f, _, _, _, d) = with_a_deposit();
    let wider = ExternalBounds {
        cap_bps: 3_500,
        ..bounds(3_000, 0)
    };
    // A gain and wider bounds in one proposal: one veto drops both.
    let both = vec![gain(30 * BRL, H2), PendingParam::ExternalBounds(wider)];
    propose(&mut f, both.clone()).unwrap();
    // No second change can wait beside it, so nothing else stands when the
    // flag is cleared.
    assert_already_in_use(propose(&mut f, vec![PendingParam::ExternalBounds(wider)]));
    assert!(f.external().raise_pending());
    cancel(&mut f);
    let x = f.external();
    assert!(!x.raise_pending());
    assert_eq!((x.value, x.bounds()), (10_000 * BRL, bounds(3_000, 0)));

    // One activation applies both.
    propose(&mut f, both).unwrap();
    activate(&mut f).expect("activate");
    let x = f.external();
    assert!(!x.raise_pending());
    assert_eq!((x.value, x.bounds()), (10_030 * BRL, wider));
    accept_nav(&mut f);
    f.fulfil_deposits(1, &[d]).expect("after both");
}

#[test]
fn redemption_fills_respect_the_settlement_floor() {
    // 50,000: 20,000 funded and 30,000 from one holder. Cap 50%, floor 50%.
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(20_000 * BRL);
    let inv = f.investor(30_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 30_000 * BRL);
    let owner = f.live_external(bounds(5_000, 0), 5_000, DAY as u32);

    f.move_to_custody(20_000 * BRL).expect("30,000 stay");
    let (r, first) = f.request_redeem(&inv, &list, 5_000 * BRL);
    r.unwrap();
    let (r, second) = f.request_redeem(&inv, &list, 6_000 * BRL);
    r.unwrap();
    // 30,000 in the settlement asset and a floor of 25,000 (50% of the
    // 50,000 total): 5,000 may leave. The second request waits.
    f.fulfil_redeems(2, u64::MAX, &[first, second])
        .expect("the first fits");
    assert_eq!(f.redeem_request(first).unwrap().status, REDEEM_FILLED);
    assert_eq!(f.redeem_request(second).unwrap().status, REDEEM_PENDING);
    assert_eq!(f.state().brs_balance, 25_000 * BRL);
    // 6,000 more would leave 19,000: at the share term (50% of 39,000 is
    // 19,500) and the claim term (20,000) alike, below the floor.
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[second]),
        MutavError::InsufficientLiquidBalance,
    );
    assert_eq!(f.state().brs_balance, 25_000 * BRL);

    // A return frees the settlement asset: 35,000 against the same floor.
    f.return_from_custody(&owner, 10_000 * BRL).unwrap();
    f.fulfil_redeems(1, u64::MAX, &[second])
        .expect("after the return");
    assert_eq!(f.state().brs_balance, 29_000 * BRL);
    f.assert_capital_invariants("after the floor");
}

#[test]
fn the_floor_holds_while_the_external_value_counts_zero() {
    // A marked-down slot counts nothing, but its assets are still outside:
    // redemptions keep the floor's claim term (20,000) back.
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(20_000 * BRL);
    let inv = f.investor(30_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 30_000 * BRL);
    // No share floor (`max_held_bps` 100%): only the claim term.
    f.live_external(bounds(10_000, 0), 10_000, DAY as u32);
    f.move_to_custody(28_000 * BRL).expect("22,000 stay");
    let pauser = f.pauser.insecure_clone();
    f.mark_down_external(&pauser, 10_000).unwrap();
    assert_eq!(f.state().held_par_total, 0);
    // NAV fell by more than the guard: the admin clears the halt to fill.
    f.refresh().unwrap();
    f.clear_fulfil_halt().unwrap();

    let (r, seq) = f.request_redeem(&inv, &list, 5_000 * BRL);
    r.unwrap();
    // 5,000 shares are worth 2,200 now; 22,000 − 20,000 leaves 2,000.
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[seq]),
        MutavError::InsufficientLiquidBalance,
    );
    assert_eq!(f.state().brs_balance, 22_000 * BRL);
}

/// A reserve of 50,000 at NAV 1.0, 30,000 of it one holder's, with 10,000
/// in custody: 40,000 stay. `max_held_bps` sets the floor's share term and
/// `per_period` its claim term. Requests of any size.
fn floored(max_held_bps: u16, per_period: u64) -> (Fixture, Keypair, Investor, Allowlist) {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.fund_reserve_to(20_000 * BRL);
    let inv = f.investor(30_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 30_000 * BRL);
    let owner = f.live_external(bounds(5_000, 0), max_held_bps, DAY as u32);
    let mut c = f.config();
    (c.caps.min_request, c.caps.max_claim_per_period) = (1, per_period);
    c.caps.max_claim_per_call = c.caps.max_claim_per_call.min(per_period);
    f.write_config(&c);
    f.move_to_custody(10_000 * BRL).expect("40,000 stay");
    (f, owner, inv, list)
}

/// The fewest shares whose fill pays exactly `assets` at the NAV now.
fn shares_paying(f: &Fixture, assets: u64) -> u64 {
    let s = f.state();
    let (par, _) = s.held(now(f), f.config().max_value_age_secs);
    let (net, supply) = (
        s.brs_balance + par - s.provisions,
        s.shares_outstanding as u128,
    );
    let shares = (assets as u128 * (supply + 1)).div_ceil(net as u128 + 1) as u64;
    assert_eq!(
        mutav::math::assets_for(shares, s.shares_outstanding, net).unwrap(),
        assets
    );
    shares
}

/// A redemption that pays `assets` and no other request beside it.
fn request_paying(f: &mut Fixture, inv: &Investor, list: &Allowlist, assets: u64) -> u64 {
    let shares = shares_paying(f, assets);
    let (r, seq) = f.request_redeem(inv, list, shares);
    r.expect("request_redeem");
    seq
}

/// The most one fill may take now is exactly `limit`: one base unit more is
/// refused and writes nothing, `limit` itself is filled.
fn assert_limit(f: &mut Fixture, inv: &Investor, list: &Allowlist, limit: u64) {
    let over = request_paying(f, inv, list, limit + 1);
    let before = f.raw_state_but_events();
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[over]),
        MutavError::InsufficientLiquidBalance,
    );
    assert_eq!(f.raw_state_but_events(), before);
    f.cancel_redeem(inv, over).expect("cancel");

    let brs = f.state().brs_balance;
    let fits = request_paying(f, inv, list, limit);
    f.fulfil_redeems(1, u64::MAX, &[over, fits])
        .expect("at the floor");
    assert_eq!(f.redeem_request(fits).unwrap().assets_out, limit);
    assert_eq!(f.state().brs_balance, brs - limit);
    f.assert_capital_invariants("at the floor");
}

#[test]
fn a_fill_may_leave_the_balance_exactly_at_the_floors_share() {
    // ADR 0045. Floor 75%: after a fill of 10,000, 30,000 stay of 40,000.
    // Measured before the fill it was 40,000 - 75% of 50,000 = 2,500.
    let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
    assert_limit(&mut f, &inv, &list, 10_000 * BRL);
    // At the floor, nothing more leaves, not even one base unit.
    let one = request_paying(&mut f, &inv, &list, 1);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[one]),
        MutavError::InsufficientLiquidBalance,
    );
}

#[test]
fn a_fill_may_leave_the_balance_exactly_at_the_floors_claim_term() {
    // No share term. 3,000 of filed claims and a claim budget of 20,000.
    let (mut f, _, inv, list) = floored(10_000, 20_000 * BRL);
    f.fund_reserve_brs(3_000 * BRL);
    let mut s = f.state();
    (s.provisions, s.remaining_cover_total) = (3_000 * BRL, 3_000 * BRL);
    f.write_state(&s);
    // 43,000 - 23,000.
    assert_limit(&mut f, &inv, &list, 20_000 * BRL);
    assert_eq!(f.state().brs_balance, 23_000 * BRL);
}

#[test]
fn the_floor_is_taken_on_the_booked_value_whatever_counts() {
    // The trap: with the counted value in the total, a slot that counts 0
    // would make the share term `75% of what stays`, which always holds.
    type Change = fn(&mut Fixture);
    let cases: [(&str, u64, Change); 3] = [
        ("stale", 0, |f| {
            let t = now(f) + 40 * DAY + 1;
            set_time(&mut f.svm, t);
        }),
        ("marked down", 5_000 * BRL, |f| {
            let pauser = f.pauser.insecure_clone();
            f.mark_down_external(&pauser, 5_000).unwrap();
        }),
        ("over its cap", 40_000 * BRL / 9, |f| {
            let b = ExternalBounds {
                cap_bps: 1_000,
                ..bounds(5_000, 0)
            };
            f.set_external_bounds(b).unwrap();
        }),
    ];
    for (case, counted, change) in cases {
        let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
        change(&mut f);
        accept_nav(&mut f);
        assert_eq!(f.state().held_par_total, counted, "{case}");
        assert_eq!(f.external().value, 10_000 * BRL, "{case}");
        assert_limit(&mut f, &inv, &list, 10_000 * BRL);
    }
}

#[test]
fn posting_the_loss_frees_what_a_markdown_still_holds_back() {
    // Booked above counted is the stricter reading: 30,000 stay, at the
    // floor for a booked 10,000, while nothing of it counts.
    let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
    let exit = request_paying(&mut f, &inv, &list, 10_000 * BRL);
    f.fulfil_redeems(1, u64::MAX, &[exit]).unwrap();
    let pauser = f.pauser.insecure_clone();
    f.mark_down_external(&pauser, 10_000).unwrap();
    accept_nav(&mut f);
    let seq = request_paying(&mut f, &inv, &list, 5_000 * BRL);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[seq]),
        MutavError::InsufficientLiquidBalance,
    );
    // The loss posted, the slot is empty and the floor is off.
    f.post_external_value(u64::MAX, H1).unwrap();
    f.fulfil_redeems(1, u64::MAX, &[seq])
        .expect("after the post");
}

#[test]
fn a_full_floor_refuses_every_fill_while_the_slot_holds_value() {
    let (mut f, owner, inv, list) = floored(2_500, 1_000 * BRL);
    f.set_config(vec![ReserveParam::MaxHeldBps(0)])
        .expect("tighten to a 100% floor");
    let seqs = [1, 1_000 * BRL].map(|x| {
        let seq = request_paying(&mut f, &inv, &list, x);
        let queue: Vec<u64> = (0..=seq).collect();
        assert_mutav_err(
            f.fulfil_redeems(1, u64::MAX, &queue),
            MutavError::InsufficientLiquidBalance,
        );
        f.cancel_redeem(&inv, seq).unwrap();
        seq
    });
    // Empty, the slot asks for nothing.
    f.return_from_custody(&owner, 10_000 * BRL).unwrap();
    let seq = request_paying(&mut f, &inv, &list, 1_000 * BRL);
    f.fulfil_redeems(1, u64::MAX, &[seqs[0], seqs[1], seq])
        .expect("no value held");
}

#[test]
fn a_batch_stops_at_the_first_request_under_the_floor() {
    let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
    // 10,000 may leave. The last request would fit, but the third is first.
    let seqs = [4_000, 4_000, 4_000, 1_000].map(|x| request_paying(&mut f, &inv, &list, x * BRL));
    f.fulfil_redeems(4, u64::MAX, &seqs).expect("two fit");
    let status = seqs.map(|s| f.redeem_request(s).unwrap().status);
    assert_eq!(
        status,
        [REDEEM_FILLED, REDEEM_FILLED, REDEEM_PENDING, REDEEM_PENDING]
    );
    assert_eq!(f.state().brs_balance, 32_000 * BRL);
    assert_eq!(f.state().redeem_head, seqs[2]);
    assert_mutav_err(
        f.fulfil_redeems(2, u64::MAX, &seqs[2..]),
        MutavError::InsufficientLiquidBalance,
    );
    // With it gone, the next one fits.
    f.cancel_redeem(&inv, seqs[2]).unwrap();
    f.fulfil_redeems(2, u64::MAX, &seqs[2..])
        .expect("the fourth");
    assert_eq!(f.state().brs_balance, 31_000 * BRL);
}

#[test]
fn splitting_an_exit_takes_out_no_more_than_one_request() {
    // `a_fill_may_leave_..._share` takes 10,000 in one request. Eight of
    // 1,250 in one batch reach the same balance, and the same end.
    let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
    let seqs = [1_250; 8].map(|x| request_paying(&mut f, &inv, &list, x * BRL));
    f.fulfil_redeems(8, u64::MAX, &seqs).expect("all eight");
    assert_eq!(f.state().brs_balance, 30_000 * BRL);
    assert_eq!(f.state().redeem_head, seqs[7] + 1);
    let one = request_paying(&mut f, &inv, &list, 1);
    assert_mutav_err(
        f.fulfil_redeems(1, u64::MAX, &[one]),
        MutavError::InsufficientLiquidBalance,
    );
}

#[test]
fn no_slot_and_an_empty_slot_keep_back_only_coverage() {
    // 80,000, 30,000 of it provisions, and cover that needs 60,000: 20,000
    // of free capital, whatever the floor (100% with no slot, 75% here).
    for slot in [false, true] {
        let (mut f, owner, inv, list) = floored(2_500, 20_000 * BRL);
        f.return_from_custody(&owner, 10_000 * BRL).unwrap();
        if !slot {
            let mut c = f.config();
            (c.adapter_count, c.adapter_bitmap, c.max_held_bps) = (0, 0, 0);
            f.write_config(&c);
        }
        f.fund_reserve_brs(30_000 * BRL);
        let mut s = f.state();
        (s.provisions, s.remaining_cover_total) = (30_000 * BRL, 60_000 * BRL);
        f.write_state(&s);
        assert_eq!(f.config().coverage_ratio_bps, 10_000);
        let over = request_paying(&mut f, &inv, &list, 20_000 * BRL + 1);
        assert_mutav_err(
            f.fulfil_redeems(1, u64::MAX, &[over]),
            MutavError::InsufficientFreeCapital,
        );
        f.cancel_redeem(&inv, over).unwrap();
        let fits = request_paying(&mut f, &inv, &list, 20_000 * BRL);
        f.fulfil_redeems(1, u64::MAX, &[over, fits])
            .expect("all of it");
        assert_eq!(f.state().brs_balance, 60_000 * BRL, "slot: {slot}");
    }
}

#[test]
fn a_claim_payment_goes_below_the_floor() {
    let (mut f, _, inv, list) = floored(2_500, 1_000 * BRL);
    let g = f.registered(guarantee_args(unique_hash(), 5_000 * BRL, 0));
    let exit = request_paying(&mut f, &inv, &list, 10_000 * BRL);
    f.fulfil_redeems(1, u64::MAX, &[exit])
        .expect("to the floor");
    assert_eq!(f.state().brs_balance, 30_000 * BRL);
    let c = Claim::on(&g, 1_000 * BRL);
    f.file_claim(c).unwrap();
    f.approve_claim(c).unwrap();
    f.pay_claim(c).expect("never gated by the floor");
    assert_eq!(f.state().brs_balance, 29_000 * BRL);
}

// ===========================================================================
// The custody destination
// ===========================================================================

#[test]
fn the_custody_account_changes_only_after_the_destination_delay() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.add_external_slot().unwrap();
    let (_, account) = f.custody();
    let (admin, pauser, payer) = (
        f.admin.insecure_clone(),
        f.pauser.insecure_clone(),
        f.payer.insecure_clone(),
    );

    // Only the protocol admin proposes.
    let ix = f.propose_destination_ix(&pauser.pubkey(), DEST_CUSTODY, &account);
    assert_mutav_err(f.send(ix, &pauser), MutavError::Unauthorized);
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &account);
    let meta = f.send(ix, &admin).expect("propose");
    let x = f.external();
    assert_eq!(
        (
            x.custody_account,
            x.pending_custody_account,
            x.pending_custody_at,
            x.pending_custody_expires_at
        ),
        (
            Pubkey::default(),
            account,
            T0 + DESTINATION_DELAY_SECS,
            T0 + DESTINATION_DELAY_SECS + HANDOVER_WINDOW_SECS
        )
    );
    let e = &events::<DestinationProposed>(&meta)[0];
    assert_eq!(
        (e.reserve, e.kind, e.key, e.effective_at),
        (
            f.pdas.config,
            DEST_CUSTODY,
            account,
            T0 + DESTINATION_DELAY_SECS
        )
    );
    // Not before the delay, and one proposal at a time.
    let ix = f.activate_destination_ix(DEST_CUSTODY, &account);
    assert_mutav_err(f.send(ix, &payer), MutavError::DestinationNotReady);
    let (_, other) = f.custody();
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &other);
    assert_mutav_err(f.send(ix, &admin), MutavError::DestinationPending);

    // The pauser vetoes it.
    let ix = f.cancel_destination_ix(&pauser.pubkey(), DEST_CUSTODY);
    f.send(ix, &pauser).expect("veto");
    let x = f.external();
    assert_eq!(
        (x.pending_custody_account, x.pending_custody_at),
        (Pubkey::default(), 0)
    );

    // Proposed again and activated by anyone after 48 hours.
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &account);
    f.send(ix, &admin).unwrap();
    set_time(&mut f.svm, T0 + DESTINATION_DELAY_SECS);
    let ix = f.activate_destination_ix(DEST_CUSTODY, &account);
    let meta = f.send(ix, &payer).expect("activate");
    let x = f.external();
    assert_eq!(
        (
            x.custody_account,
            x.pending_custody_account,
            x.pending_custody_at
        ),
        (account, Pubkey::default(), 0)
    );
    let e = &events::<DestinationActivated>(&meta)[0];
    assert_eq!(
        (e.kind, e.old, e.new),
        (DEST_CUSTODY, Pubkey::default(), account)
    );
    // The reserve's own destinations are untouched.
    let c = f.config();
    assert_eq!(
        (c.payments_account, c.treasury_account),
        (f.payments, f.treasury)
    );
}

#[test]
fn only_a_plain_outside_account_can_be_the_custody_account() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    let admin = f.admin.insecure_clone();
    let (_, good) = f.custody();
    // No slot yet: nothing to pin it on.
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &good);
    assert_mutav_err(f.send(ix, &admin), MutavError::AssetSlotMismatch);
    f.add_external_slot().unwrap();
    // The slot must be passed.
    let mut ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &good);
    ix.accounts.pop();
    assert_mutav_err(f.send(ix, &admin), MutavError::AssetSlotMismatch);

    // One of the reserve's own accounts, the treasury, the payments
    // account, and accounts of the operator or the capital wallet.
    let (operator, capital) = (f.operator.pubkey(), f.mutav_capital_wallet.pubkey());
    let bad = [
        f.pdas.reserve,
        f.pdas.unsolicited,
        f.treasury,
        f.payments,
        f.token_account(&operator),
        f.token_account(&capital),
        // Not a token account at all.
        f.pdas.state,
        Pubkey::new_unique(),
    ];
    for account in bad {
        let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &account);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidCustodyAccount);
    }
    // A frozen account is not plain.
    let (_, frozen) = f.custody();
    f.set_frozen(&frozen, true);
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &frozen);
    assert_mutav_err(f.send(ix, &admin), MutavError::InvalidCustodyAccount);
    assert_eq!(f.external().pending_custody_account, Pubkey::default());

    // The rules run again at every move: a pinned account frozen later
    // takes nothing.
    let mut f = live(bounds(3_000, 0), 4_000).0;
    let custody = f.external().custody_account;
    f.set_frozen(&custody, true);
    assert_mutav_err(f.move_to_custody(BRL), MutavError::InvalidCustodyAccount);
}

#[test]
fn no_protocol_key_owns_the_custody_account() {
    let mut f = Fixture::new();
    set_time(&mut f.svm, T0);
    f.add_external_slot().unwrap();
    let g = f.with_guardian();
    let (admin, pauser) = (f.admin.insecure_clone(), f.pauser.pubkey());
    // Refused when it is proposed.
    for key in [admin.pubkey(), pauser, g.pubkey()] {
        let account = f.token_account(&key);
        let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &account);
        assert_mutav_err(f.send(ix, &admin), MutavError::InvalidCustodyAccount);
    }
    assert_eq!(f.external().pending_custody_account, Pubkey::default());

    // And when it is activated: its owner became a guardian meanwhile.
    let (owner, account) = f.custody();
    let ix = f.propose_destination_ix(&admin.pubkey(), DEST_CUSTODY, &account);
    f.send(ix, &admin).unwrap();
    let guardians = [g.pubkey(), owner.pubkey(), Pubkey::default()];
    let ix = f.set_guardians_ix(&admin.pubkey(), guardians);
    f.send(ix, &admin).expect("a second guardian");
    set_time(&mut f.svm, T0 + DESTINATION_DELAY_SECS);
    let payer = f.payer.insecure_clone();
    let ix = f.activate_destination_ix(DEST_CUSTODY, &account);
    assert_mutav_err(f.send(ix, &payer), MutavError::InvalidCustodyAccount);
    assert_eq!(f.external().custody_account, Pubkey::default());
}

#[test]
fn a_custody_owner_that_takes_a_role_receives_nothing_more() {
    let (mut f, owner) = live(bounds(3_000, 0), 4_000);
    f.move_to_custody(5_000 * BRL).unwrap();
    // Nothing stops the role change: the pinned account stays, the next
    // move out is refused, and the money can still come back.
    let admin = f.admin.insecure_clone();
    let d = Pubkey::default();
    let ix = f.set_guardians_ix(&admin.pubkey(), [owner.pubkey(), d, d]);
    f.send(ix, &admin).expect("set_guardians");
    assert_mutav_err(f.move_to_custody(BRL), MutavError::InvalidCustodyAccount);
    f.return_from_custody(&owner, 5_000 * BRL)
        .expect("a return");
    assert_eq!(f.external().value, 0);
}

// ===========================================================================
// Durable nonces (ADR 0034 §3)
// ===========================================================================

/// A real durable-nonce transaction, as in `nonce.rs`: `AdvanceNonceAccount`
/// first, the stored nonce as the blockhash.
fn send_nonced(
    f: &mut Fixture,
    ix: anchor_lang::solana_program::instruction::Instruction,
    signer: &Keypair,
) -> TransactionResult {
    let payer = f.payer.insecure_clone();
    let nonce = Keypair::new();
    let create = create_nonce_account(
        &payer.pubkey(),
        &nonce.pubkey(),
        &payer.pubkey(),
        10_000_000,
    );
    send_ixs(&mut f.svm, &create, &[&payer, &nonce]).expect("create nonce account");
    // `Versions` tag (4) ‖ `State` tag (4) ‖ authority (32) ‖ durable nonce (32).
    let data = f.svm.get_account(&nonce.pubkey()).unwrap().data;
    let durable = Hash::new_from_array(data[40..72].try_into().unwrap());
    let ixs = [advance_nonce_account(&nonce.pubkey(), &payer.pubkey()), ix];
    let msg = Message::new_with_blockhash(&ixs, Some(&payer.pubkey()), &durable);
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &[&payer, signer])
        .expect("sign");
    let res = f.svm.send_transaction(tx);
    f.svm.expire_blockhash();
    res
}

#[test]
fn the_protocol_admins_slot_instructions_refuse_a_durable_nonce() {
    let (mut f, owner) = live(bounds(3_000, 0), 4_000);
    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let custody = f.external().custody_account;
    f.move_to_custody(5_000 * BRL).unwrap();
    for ix in [
        f.set_external_bounds_ix(&a, bounds(3_000, 0)),
        f.post_external_value_ix(&a, 0, H1),
        f.move_to_custody_ix(&a, &custody, BRL),
    ] {
        assert_mutav_err(
            send_nonced(&mut f, ix, &admin),
            MutavError::DurableNonceRefused,
        );
    }
    let mut g = Fixture::new();
    let g_admin = g.admin.insecure_clone();
    let ix = g.add_external_slot_ix(&g_admin.pubkey());
    assert_mutav_err(
        send_nonced(&mut g, ix, &g_admin),
        MutavError::DurableNonceRefused,
    );
    // The fast roles and the custody side stay usable from one.
    let pauser = f.pauser.insecure_clone();
    let ix = f.mark_down_external_ix(&pauser.pubkey(), 1);
    send_nonced(&mut f, ix, &pauser).expect("a markdown");
    let ix = f.return_from_custody_ix(&owner.pubkey(), &custody, BRL);
    send_nonced(&mut f, ix, &owner).expect("a return");
}
