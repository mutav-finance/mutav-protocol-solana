//! The v1 baseline of the layout pass (ADR 0033 to 0036; plan §2): golden
//! offset tables for the new deploy, the size pins (R7) and the R9 headroom
//! of every account.
//!
//! Tables here are **account** offsets (the 8-byte discriminator included),
//! exactly as plan §2 lists them, so a review can compare them line by line.
//! The nested types (`Caps`, `LegRules`, `Leg`) use offsets within the type.
//!
//! The pilot tables are in `legacy_v1.rs` until step 4.7 deletes them.

use anchor_lang::{Discriminator, Space};
use mutav::{
    constants::*,
    state::{AgencyBook, ClaimFiling, Guarantee, IncomeReceipt, Leg, PendingAdjustment},
    state::{Caps, LegRules, Product, ProtocolConfig, ReserveConfig, VaultState},
    state::{DepositRequest, ExternalSlot, OperatorKey, RedeemRequest},
};

use crate::{padding_of, ser, spans, zeroed, OffsetTable};

/// `(name, offset, size)` of a struct's fields shifted by the
/// discriminator, to compare with an account table.
fn account(v: Vec<(&'static str, usize, usize)>) -> Vec<(&'static str, usize, usize)> {
    v.into_iter().map(|(n, o, s)| (n, o + 8, s)).collect()
}

/// The table covers the account with no gap or overlap and ends at `size`.
fn contiguous(t: OffsetTable, start: usize, size: usize) {
    let mut at = start;
    for (name, o, n) in t {
        assert_eq!(*o, at, "{name} is not where the previous field ends");
        at += n;
    }
    assert_eq!(at, size, "table does not end at the pinned size");
}

pub const PROTOCOL_CONFIG: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("paused", 10, 1),
    ("fee_take_bps", 11, 2),
    ("min_coverage_ratio_bps", 13, 2),
    ("max_cover_adjust_bps_ceiling", 15, 2),
    ("product_count", 17, 2),
    ("reserve_count", 19, 4),
    ("admin", 23, 32),
    ("pauser", 55, 32),
    ("guardians", 87, 96),
    ("pending_admin", 183, 32),
    ("pending_admin_ready_at", 215, 8),
    ("pending_admin_expires_at", 223, 8),
    ("pending_pauser", 231, 32),
    ("pending_pauser_expires_at", 263, 8),
    ("rent_collector", 271, 32),
    ("pending_rent_collector", 303, 32),
    ("pending_rent_collector_at", 335, 8),
    ("config_seq", 343, 8),
    ("pending_rent_collector_expires_at", 351, 8),
    ("config_delay_secs", 359, 8),
    ("_reserved", 367, 177),
    ("compliance_account", 544, 32),
    ("pending_compliance_account", 576, 32),
    ("pending_compliance_at", 608, 8),
    ("pending_compliance_expires_at", 616, 8),
];

pub const RESERVE_CONFIG: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("authority_bump", 10, 1),
    ("status_flags", 11, 1),
    ("reserve_index", 12, 4),
    ("protocol", 16, 32),
    ("operator", 48, 32),
    ("reserve_admin", 80, 32),
    ("reserve_mint", 112, 32),
    ("reserve_token_program", 144, 32),
    ("reserve_decimals", 176, 1),
    ("share_mint", 177, 32),
    ("coverage_ratio_bps", 209, 2),
    ("payments_account", 211, 32),
    ("treasury_account", 243, 32),
    ("investor_allowlist_root", 275, 32),
    ("caps", 307, 106),
    ("feature_flags", 413, 8),
    ("mutav_capital_wallet", 421, 32),
    ("adapter_count", 453, 1),
    ("adapter_bitmap", 454, 1),
    ("pending_operator", 455, 32),
    ("pending_operator_expires_at", 487, 8),
    ("disabled_ops", 495, 1),
    ("kyc_attester", 496, 32),
    ("attestation_program", 528, 32),
    ("required_attestation_type", 560, 32),
    ("attester_epoch", 592, 4),
    ("max_cover_adjust_until", 596, 8),
    ("jurisdiction", 604, 2),
    ("product_mask", 606, 8),
    ("risk_band_min", 614, 1),
    ("risk_band_max", 615, 1),
    ("agency_root", 616, 32),
    ("close_delay_secs", 648, 8),
    ("settle_grace_secs", 656, 8),
    ("pending_payments_account", 664, 32),
    ("pending_payments_at", 696, 8),
    ("pending_treasury_account", 704, 32),
    ("pending_treasury_at", 736, 8),
    ("pending_payments_expires_at", 744, 8),
    ("pending_treasury_expires_at", 752, 8),
    // ADR 0041: carved from the front of the 496 reserved bytes.
    ("max_held_bps", 760, 2),
    ("max_value_age_secs", 762, 4),
    ("_reserved", 766, 490),
];

/// Offsets within `Caps` (unchanged from the pilot).
pub const CAPS: OffsetTable = &[
    ("max_tvl", 0, 8),
    ("max_cover_per_guarantee", 8, 8),
    ("max_claim_per_call", 16, 8),
    ("max_claim_per_period", 24, 8),
    ("min_request", 32, 8),
    ("max_request", 40, 8),
    ("max_nav_move_bps", 48, 2),
    ("stress_buffer", 50, 8),
    ("max_queue_wait_secs", 58, 8),
    ("max_reinstate_age", 66, 8),
    ("max_cover_adjust_bps", 74, 2),
    ("max_new_cover_per_period", 76, 8),
    ("max_open_provisions", 84, 8),
    ("_reserved", 92, 14),
];

pub const VAULT_STATE: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("mode", 10, 1),
    ("reserve_config", 11, 32),
    ("brs_balance", 43, 8),
    ("remaining_cover_total", 51, 8),
    ("coverage_required", 59, 8),
    ("provisions", 67, 8),
    ("shares_outstanding", 75, 8),
    ("nav_per_share", 83, 8),
    ("pending_deposits_total", 91, 8),
    ("pending_redeem_shares", 99, 8),
    ("claimable_assets_total", 107, 8),
    ("active_guarantees", 115, 4),
    ("next_deposit_seq", 119, 8),
    ("deposit_head", 127, 8),
    ("next_redeem_seq", 135, 8),
    ("redeem_head", 143, 8),
    ("fees_in_total", 151, 8),
    ("fee_take_total", 159, 8),
    ("claims_paid_total", 167, 8),
    ("fulfil_halted", 175, 1),
    ("last_refresh_ts", 176, 8),
    ("last_refresh_slot", 184, 8),
    ("income_total", 192, 8),
    ("inflow_nav", 200, 8),
    ("claim_day_buckets", 208, 248),
    ("claim_day_anchor", 456, 8),
    ("deposited_assets_total", 464, 8),
    ("minted_shares_total", 472, 8),
    ("redeemed_shares_total", 480, 8),
    ("redeemed_assets_total", 488, 8),
    ("books_opened", 496, 4),
    ("guarantees_created", 500, 8),
    ("closed_history_root", 508, 32),
    ("closed_history_count", 540, 8),
    ("mutation_seq", 548, 8),
    ("nav_guard_baseline", 556, 8),
    ("new_cover_day_buckets", 564, 124),
    ("new_cover_day_anchor", 688, 4),
    ("unsolicited_total", 692, 8),
    ("backstop_total", 700, 8),
    ("burned_surplus_shares_total", 708, 8),
    ("unclaimed_shares", 716, 8),
    // ADR 0041: carved from the front of the 396 reserved bytes.
    ("held_value_total", 724, 8),
    ("held_par_total", 732, 8),
    ("held_valued_at", 740, 8),
    ("_reserved", 748, 372),
    ("event_seq", 1120, 8),
    ("event_hash", 1128, 32),
    ("_reserved_tail", 1160, 24),
];

pub const PRODUCT: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("product_id", 10, 2),
    ("product_version", 12, 2),
    ("kind", 14, 1),
    ("status", 15, 1),
    ("created_at", 16, 8),
    ("activated_at", 24, 8),
    ("legs", 32, 64),
    ("category_rules", 96, 32),
    ("adjust_enabled", 128, 1),
    ("adjust_interval_secs", 129, 8),
    ("adjust_window_secs", 137, 8),
    ("adjust_delay_secs", 145, 8),
    ("adjust_proposal_lifetime_secs", 153, 8),
    ("claims_tail_secs", 161, 8),
    ("payment_term_secs", 169, 8),
    ("guarantor_notice_secs", 177, 8),
    ("terms_hash", 185, 32),
    ("end_reason_rules", 217, 8),
    ("ref_schema", 225, 1),
    ("_reserved", 226, 127),
];

/// Offsets within `LegRules`.
pub const LEG_RULES: OffsetTable = &[
    ("meaning", 0, 1),
    ("category_mask", 1, 4),
    ("_reserved", 5, 11),
];

pub const AGENCY_BOOK: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("agency_key", 10, 16),
    ("guarantee_count", 26, 4),
    ("next_agency_seq", 30, 4),
    ("remaining_cover_sum", 34, 8),
    ("provisions_sum", 42, 8),
    ("claims_filed_count", 50, 4),
    ("claims_paid_sum", 54, 8),
    ("exposure_limit", 62, 8),
    ("_reserved", 70, 186),
];

pub const GUARANTEE: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("status", 10, 1),
    ("prev_status", 11, 1),
    ("close_reason", 12, 1),
    ("end_reason", 13, 1),
    ("flags", 14, 1),
    ("open_claims", 15, 2),
    ("live_filings", 17, 2),
    ("product_id", 19, 2),
    ("product_version", 21, 2),
    ("extensions", 23, 2),
    ("agency_seq", 25, 4),
    ("legs", 29, 96),
    ("refs_root", 125, 32),
    ("liability_end_ts", 157, 4),
    ("closed_at", 161, 4),
    ("cover_anniversary_at", 165, 4),
    ("cover_adjusted_at", 169, 4),
    ("end_recorded_day", 173, 2),
    ("_reserved", 175, 17),
];

/// Offsets within `Leg`.
pub const LEG: OffsetTable = &[("cover", 0, 8), ("paid", 8, 8), ("provision", 16, 8)];

pub const CLAIM_FILING: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("leg", 10, 1),
    ("category", 11, 1),
    ("status", 12, 1),
    ("flags", 13, 1),
    ("revision", 14, 2),
    ("provision", 16, 8),
    ("approved_amount", 24, 8),
    ("filed_at", 32, 4),
    ("accrued_until_ts", 36, 4),
    ("guarantee", 40, 32),
    ("notice_ref_hash", 72, 32),
    ("settlement_hash", 104, 32),
    // ADR 0039 amendment: carved from the front of the 24 reserved bytes.
    ("approved_at", 136, 4),
    ("_reserved", 140, 20),
];

pub const PENDING_ADJUSTMENT: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("guarantee", 10, 32),
    ("covers", 42, 32),
    ("refs_root", 74, 32),
    ("pending_at", 106, 4),
    ("payer", 110, 32),
];

pub const DEPOSIT_REQUEST: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("reserve_config", 10, 32),
    ("owner", 42, 32),
    ("seq", 74, 8),
    ("assets", 82, 8),
    ("shares_out", 90, 8),
    ("nav_at_fulfil", 98, 8),
    ("requested_at", 106, 8),
    ("fulfilled_at", 114, 8),
    ("status", 122, 1),
    ("min_shares_out", 123, 8),
    ("_reserved", 131, 56),
];

pub const REDEEM_REQUEST: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("reserve_config", 10, 32),
    ("owner", 42, 32),
    ("seq", 74, 8),
    ("shares", 82, 8),
    ("assets_out", 90, 8),
    ("nav_at_fill", 98, 8),
    ("requested_at", 106, 8),
    ("filled_at", 114, 8),
    ("status", 122, 1),
    ("shares_filled", 123, 8),
    ("min_assets_out", 131, 8),
    ("_reserved", 139, 48),
];

pub const INCOME_RECEIPT: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("kind", 10, 1),
    ("reserve_config", 11, 32),
    ("ref_hash", 43, 32),
    ("period", 75, 4),
    ("gross", 79, 8),
    ("take", 87, 8),
    ("net", 95, 8),
    ("slot", 103, 8),
    ("_reserved", 111, 32),
];

/// `OperatorKey` (audit #5 AV-P2-2).
pub const OPERATOR_KEY: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("key", 10, 32),
    ("first_reserve_index", 42, 4),
    ("created_at", 46, 8),
    ("_reserved", 54, 16),
];

/// `ExternalSlot` (ADR 0043): the reserve's external holdings slot. A new
/// account, so its offsets are fixed by this table.
pub const EXTERNAL_SLOT: OffsetTable = &[
    ("version", 8, 1),
    ("bump", 9, 1),
    ("kind", 10, 1),
    ("slot", 11, 1),
    ("flags", 12, 1),
    ("reserve_config", 13, 32),
    ("value", 45, 8),
    ("posted_at", 53, 8),
    ("attestation_hash", 61, 32),
    ("cap_bps", 93, 2),
    ("haircut_bps", 95, 2),
    ("max_age_secs", 97, 4),
    ("raise_period_secs", 101, 4),
    ("max_raise_per_period", 105, 8),
    ("markdown_bps", 113, 2),
    ("raise_window_start", 115, 8),
    ("raised_in_window", 123, 8),
    ("custody_account", 131, 32),
    ("pending_custody_account", 163, 32),
    ("pending_custody_at", 195, 8),
    ("pending_custody_expires_at", 203, 8),
    ("sent_total", 211, 8),
    ("returned_total", 219, 8),
    ("_reserved", 227, 157),
];

/// Every account table with its pinned size.
fn accounts() -> [(&'static str, OffsetTable, usize); 13] {
    [
        ("ProtocolConfig", PROTOCOL_CONFIG, PROTOCOL_CONFIG_SIZE),
        ("ReserveConfig", RESERVE_CONFIG, RESERVE_CONFIG_SIZE),
        ("VaultState", VAULT_STATE, VAULT_STATE_SIZE),
        ("Product", PRODUCT, PRODUCT_SIZE),
        ("AgencyBook", AGENCY_BOOK, AGENCY_BOOK_SIZE),
        ("Guarantee", GUARANTEE, GUARANTEE_SIZE),
        ("ClaimFiling", CLAIM_FILING, CLAIM_FILING_SIZE),
        (
            "PendingAdjustment",
            PENDING_ADJUSTMENT,
            PENDING_ADJUSTMENT_SIZE,
        ),
        ("DepositRequest", DEPOSIT_REQUEST, DEPOSIT_REQUEST_SIZE),
        ("RedeemRequest", REDEEM_REQUEST, REDEEM_REQUEST_SIZE),
        ("IncomeReceipt", INCOME_RECEIPT, INCOME_RECEIPT_SIZE),
        ("OperatorKey", OPERATOR_KEY, OPERATOR_KEY_SIZE),
        ("ExternalSlot", EXTERNAL_SLOT, EXTERNAL_SLOT_SIZE),
    ]
}

// ---------------------------------------------------------------------------
// Size pins (R7)
// ---------------------------------------------------------------------------

macro_rules! pin {
    ($t:ty, $size:expr, $bytes:literal) => {
        assert_eq!($size, $bytes, stringify!($t));
        assert_eq!(8 + <$t>::INIT_SPACE, $size, stringify!($t));
        assert_eq!(8 + ser(&zeroed::<$t>()).len(), $size, stringify!($t));
    };
}

#[test]
fn sizes_are_pinned() {
    pin!(ProtocolConfig, PROTOCOL_CONFIG_SIZE, 624);
    pin!(ReserveConfig, RESERVE_CONFIG_SIZE, 1_256);
    pin!(VaultState, VAULT_STATE_SIZE, 1_184);
    pin!(Product, PRODUCT_SIZE, 353);
    pin!(AgencyBook, AGENCY_BOOK_SIZE, 256);
    pin!(Guarantee, GUARANTEE_SIZE, 192);
    pin!(ClaimFiling, CLAIM_FILING_SIZE, 160);
    pin!(PendingAdjustment, PENDING_ADJUSTMENT_SIZE, 142);
    pin!(DepositRequest, DEPOSIT_REQUEST_SIZE, 187);
    pin!(RedeemRequest, REDEEM_REQUEST_SIZE, 187);
    pin!(IncomeReceipt, INCOME_RECEIPT_SIZE, 143);
    pin!(OperatorKey, OPERATOR_KEY_SIZE, 70);
    pin!(ExternalSlot, EXTERNAL_SLOT_SIZE, 384);
    assert_eq!(Caps::INIT_SPACE, 106);
    assert_eq!(LegRules::INIT_SPACE, 16);
    assert_eq!(Leg::INIT_SPACE, 24);
    assert_eq!(std::mem::size_of::<Leg>(), 24);
    for (name, t, size) in accounts() {
        contiguous(t, 8, size);
        assert_eq!(t[0], ("version", 8, 1), "{name}: version first");
        assert_eq!(t[1], ("bump", 9, 1), "{name}: bump second");
    }
    contiguous(CAPS, 0, 106);
    contiguous(LEG_RULES, 0, 16);
    contiguous(LEG, 0, 24);
}

/// The accounts `initialize_protocol` and `init_reserve` create have the
/// pinned sizes, and the decoded structs re-serialize to exactly their bytes.
#[test]
fn live_accounts_match_the_pins() {
    use anchor_lang::{prelude::Pubkey, AnchorSerialize};
    let f = mutav_tests::helpers::Fixture::new();
    fn check<T: AnchorSerialize + Discriminator>(raw: Vec<u8>, size: usize, x: &T, at: &Pubkey) {
        assert_eq!(raw.len(), size, "{at}");
        let mut bytes = T::DISCRIMINATOR.to_vec();
        bytes.extend(ser(x));
        assert_eq!(bytes, raw, "{at}: round trip");
    }
    let p = f.pdas;
    check(
        f.raw(&p.protocol),
        PROTOCOL_CONFIG_SIZE,
        &f.protocol(),
        &p.protocol,
    );
    check(
        f.raw(&p.config),
        RESERVE_CONFIG_SIZE,
        &f.config(),
        &p.config,
    );
    check(f.raw(&p.state), VAULT_STATE_SIZE, &f.state(), &p.state);
}

// ---------------------------------------------------------------------------
// Golden offsets (plan §2), recomputed by sentinel serialization
// ---------------------------------------------------------------------------

#[test]
fn offsets_match_plan_section_2() {
    let protocol = spans!(ProtocolConfig;
        "version" => version, "bump" => bump, "paused" => paused,
        "fee_take_bps" => fee_take_bps,
        "min_coverage_ratio_bps" => min_coverage_ratio_bps,
        "max_cover_adjust_bps_ceiling" => max_cover_adjust_bps_ceiling,
        "product_count" => product_count, "reserve_count" => reserve_count,
        "admin" => admin, "pauser" => pauser, "guardians" => guardians,
        "pending_admin" => pending_admin,
        "pending_admin_ready_at" => pending_admin_ready_at,
        "pending_admin_expires_at" => pending_admin_expires_at,
        "pending_pauser" => pending_pauser,
        "pending_pauser_expires_at" => pending_pauser_expires_at,
        "rent_collector" => rent_collector,
        "pending_rent_collector" => pending_rent_collector,
        "pending_rent_collector_at" => pending_rent_collector_at,
        "config_seq" => config_seq,
        "pending_rent_collector_expires_at" => pending_rent_collector_expires_at,
        "config_delay_secs" => config_delay_secs,
        "_reserved" => _reserved,
        "compliance_account" => compliance_account,
        "pending_compliance_account" => pending_compliance_account,
        "pending_compliance_at" => pending_compliance_at,
        "pending_compliance_expires_at" => pending_compliance_expires_at,
    );
    assert_eq!(account(protocol), PROTOCOL_CONFIG.to_vec());

    let reserve = spans!(ReserveConfig;
        "version" => version, "bump" => bump, "authority_bump" => authority_bump,
        "status_flags" => status_flags, "reserve_index" => reserve_index,
        "protocol" => protocol, "operator" => operator,
        "reserve_admin" => reserve_admin, "reserve_mint" => reserve_mint,
        "reserve_token_program" => reserve_token_program,
        "reserve_decimals" => reserve_decimals, "share_mint" => share_mint,
        "coverage_ratio_bps" => coverage_ratio_bps,
        "payments_account" => payments_account,
        "treasury_account" => treasury_account,
        "investor_allowlist_root" => investor_allowlist_root, "caps" => caps,
        "feature_flags" => feature_flags,
        "mutav_capital_wallet" => mutav_capital_wallet,
        "adapter_count" => adapter_count, "adapter_bitmap" => adapter_bitmap,
        "pending_operator" => pending_operator,
        "pending_operator_expires_at" => pending_operator_expires_at,
        "disabled_ops" => disabled_ops, "kyc_attester" => kyc_attester,
        "attestation_program" => attestation_program,
        "required_attestation_type" => required_attestation_type,
        "attester_epoch" => attester_epoch,
        "max_cover_adjust_until" => max_cover_adjust_until,
        "jurisdiction" => jurisdiction, "product_mask" => product_mask,
        "risk_band_min" => risk_band_min, "risk_band_max" => risk_band_max,
        "agency_root" => agency_root, "close_delay_secs" => close_delay_secs,
        "settle_grace_secs" => settle_grace_secs,
        "pending_payments_account" => pending_payments_account,
        "pending_payments_at" => pending_payments_at,
        "pending_treasury_account" => pending_treasury_account,
        "pending_treasury_at" => pending_treasury_at,
        "pending_payments_expires_at" => pending_payments_expires_at,
        "pending_treasury_expires_at" => pending_treasury_expires_at,
        "max_held_bps" => max_held_bps,
        "max_value_age_secs" => max_value_age_secs,
        "_reserved" => _reserved,
    );
    assert_eq!(account(reserve), RESERVE_CONFIG.to_vec());
    assert_eq!(caps_current_fields!(Caps), CAPS.to_vec());

    let state = spans!(VaultState;
        "version" => version, "bump" => bump, "mode" => mode,
        "reserve_config" => reserve_config, "brs_balance" => brs_balance,
        "remaining_cover_total" => remaining_cover_total,
        "coverage_required" => coverage_required, "provisions" => provisions,
        "shares_outstanding" => shares_outstanding,
        "nav_per_share" => nav_per_share,
        "pending_deposits_total" => pending_deposits_total,
        "pending_redeem_shares" => pending_redeem_shares,
        "claimable_assets_total" => claimable_assets_total,
        "active_guarantees" => active_guarantees,
        "next_deposit_seq" => next_deposit_seq, "deposit_head" => deposit_head,
        "next_redeem_seq" => next_redeem_seq, "redeem_head" => redeem_head,
        "fees_in_total" => fees_in_total, "fee_take_total" => fee_take_total,
        "claims_paid_total" => claims_paid_total,
        "fulfil_halted" => fulfil_halted, "last_refresh_ts" => last_refresh_ts,
        "last_refresh_slot" => last_refresh_slot, "income_total" => income_total,
        "inflow_nav" => inflow_nav, "claim_day_buckets" => claim_day_buckets,
        "claim_day_anchor" => claim_day_anchor,
        "deposited_assets_total" => deposited_assets_total,
        "minted_shares_total" => minted_shares_total,
        "redeemed_shares_total" => redeemed_shares_total,
        "redeemed_assets_total" => redeemed_assets_total,
        "books_opened" => books_opened,
        "guarantees_created" => guarantees_created,
        "closed_history_root" => closed_history_root,
        "closed_history_count" => closed_history_count,
        "mutation_seq" => mutation_seq,
        "nav_guard_baseline" => nav_guard_baseline,
        "new_cover_day_buckets" => new_cover_day_buckets,
        "new_cover_day_anchor" => new_cover_day_anchor,
        "unsolicited_total" => unsolicited_total, "backstop_total" => backstop_total,
        "burned_surplus_shares_total" => burned_surplus_shares_total,
        "unclaimed_shares" => unclaimed_shares,
        "held_value_total" => held_value_total,
        "held_par_total" => held_par_total,
        "held_valued_at" => held_valued_at,
        "_reserved" => _reserved,
        "event_seq" => event_seq, "event_hash" => event_hash,
        "_reserved_tail" => _reserved_tail,
    );
    assert_eq!(account(state), VAULT_STATE.to_vec());

    let product = spans!(Product;
        "version" => version, "bump" => bump, "product_id" => product_id,
        "product_version" => product_version, "kind" => kind, "status" => status,
        "created_at" => created_at, "activated_at" => activated_at,
        "legs" => legs, "category_rules" => category_rules,
        "adjust_enabled" => adjust_enabled,
        "adjust_interval_secs" => adjust_interval_secs,
        "adjust_window_secs" => adjust_window_secs,
        "adjust_delay_secs" => adjust_delay_secs,
        "adjust_proposal_lifetime_secs" => adjust_proposal_lifetime_secs,
        "claims_tail_secs" => claims_tail_secs,
        "payment_term_secs" => payment_term_secs,
        "guarantor_notice_secs" => guarantor_notice_secs,
        "terms_hash" => terms_hash, "end_reason_rules" => end_reason_rules,
        "ref_schema" => ref_schema, "_reserved" => _reserved,
    );
    assert_eq!(account(product), PRODUCT.to_vec());
    let leg_rules = spans!(LegRules;
        "meaning" => meaning, "category_mask" => category_mask,
        "_reserved" => _reserved,
    );
    assert_eq!(leg_rules, LEG_RULES.to_vec());

    let book = spans!(AgencyBook;
        "version" => version, "bump" => bump, "agency_key" => agency_key,
        "guarantee_count" => guarantee_count,
        "next_agency_seq" => next_agency_seq,
        "remaining_cover_sum" => remaining_cover_sum,
        "provisions_sum" => provisions_sum,
        "claims_filed_count" => claims_filed_count,
        "claims_paid_sum" => claims_paid_sum,
        "exposure_limit" => exposure_limit, "_reserved" => _reserved,
    );
    assert_eq!(account(book), AGENCY_BOOK.to_vec());

    let guarantee = spans!(Guarantee;
        "version" => version, "bump" => bump, "status" => status,
        "prev_status" => prev_status, "close_reason" => close_reason,
        "end_reason" => end_reason, "flags" => flags,
        "open_claims" => open_claims, "live_filings" => live_filings,
        "product_id" => product_id, "product_version" => product_version,
        "extensions" => extensions, "agency_seq" => agency_seq, "legs" => legs,
        "refs_root" => refs_root, "liability_end_ts" => liability_end_ts,
        "closed_at" => closed_at, "cover_anniversary_at" => cover_anniversary_at,
        "cover_adjusted_at" => cover_adjusted_at, "end_recorded_day" => end_recorded_day,
        "_reserved" => _reserved,
    );
    assert_eq!(account(guarantee), GUARANTEE.to_vec());
    let leg = spans!(Leg; "cover" => cover, "paid" => paid, "provision" => provision);
    assert_eq!(leg, LEG.to_vec());
    // Leg i at 29 + 24·i (plan §2.7).
    let legs = account(spans!(Guarantee;
        "0" => legs[0].cover, "0" => legs[0].paid, "0" => legs[0].provision,
        "1" => legs[1].cover, "1" => legs[1].paid, "1" => legs[1].provision,
        "2" => legs[2].cover, "2" => legs[2].paid, "2" => legs[2].provision,
        "3" => legs[3].cover, "3" => legs[3].paid, "3" => legs[3].provision,
    ));
    for (k, (_, o, n)) in legs.into_iter().enumerate() {
        assert_eq!(
            (o, n),
            (29 + 24 * (k / 3) + 8 * (k % 3), 8),
            "leg field {k}"
        );
    }

    let filing = spans!(ClaimFiling;
        "version" => version, "bump" => bump, "leg" => leg,
        "category" => category, "status" => status, "flags" => flags,
        "revision" => revision, "provision" => provision,
        "approved_amount" => approved_amount, "filed_at" => filed_at,
        "accrued_until_ts" => accrued_until_ts, "guarantee" => guarantee,
        "notice_ref_hash" => notice_ref_hash,
        "settlement_hash" => settlement_hash, "approved_at" => approved_at,
        "_reserved" => _reserved,
    );
    assert_eq!(account(filing), CLAIM_FILING.to_vec());

    let pending = spans!(PendingAdjustment;
        "version" => version, "bump" => bump, "guarantee" => guarantee,
        "covers" => covers, "refs_root" => refs_root, "pending_at" => pending_at, "payer" => payer,
    );
    assert_eq!(account(pending), PENDING_ADJUSTMENT.to_vec());

    let deposit = spans!(DepositRequest;
        "version" => version, "bump" => bump, "reserve_config" => reserve_config,
        "owner" => owner, "seq" => seq, "assets" => assets,
        "shares_out" => shares_out, "nav_at_fulfil" => nav_at_fulfil,
        "requested_at" => requested_at, "fulfilled_at" => fulfilled_at,
        "status" => status, "min_shares_out" => min_shares_out,
        "_reserved" => _reserved,
    );
    assert_eq!(account(deposit), DEPOSIT_REQUEST.to_vec());

    let redeem = spans!(RedeemRequest;
        "version" => version, "bump" => bump, "reserve_config" => reserve_config,
        "owner" => owner, "seq" => seq, "shares" => shares,
        "assets_out" => assets_out, "nav_at_fill" => nav_at_fill,
        "requested_at" => requested_at, "filled_at" => filled_at,
        "status" => status, "shares_filled" => shares_filled,
        "min_assets_out" => min_assets_out, "_reserved" => _reserved,
    );
    assert_eq!(account(redeem), REDEEM_REQUEST.to_vec());

    let income = spans!(IncomeReceipt;
        "version" => version, "bump" => bump, "kind" => kind,
        "reserve_config" => reserve_config, "ref_hash" => ref_hash,
        "period" => period, "gross" => gross, "take" => take, "net" => net,
        "slot" => slot, "_reserved" => _reserved,
    );
    assert_eq!(account(income), INCOME_RECEIPT.to_vec());

    let marker = spans!(OperatorKey;
        "version" => version, "bump" => bump, "key" => key,
        "first_reserve_index" => first_reserve_index,
        "created_at" => created_at, "_reserved" => _reserved,
    );
    assert_eq!(account(marker), OPERATOR_KEY.to_vec());

    let external = spans!(ExternalSlot;
        "version" => version, "bump" => bump, "kind" => kind, "slot" => slot,
        "flags" => flags, "reserve_config" => reserve_config,
        "value" => value, "posted_at" => posted_at,
        "attestation_hash" => attestation_hash,
        "cap_bps" => cap_bps, "haircut_bps" => haircut_bps,
        "max_age_secs" => max_age_secs,
        "raise_period_secs" => raise_period_secs,
        "max_raise_per_period" => max_raise_per_period,
        "markdown_bps" => markdown_bps,
        "raise_window_start" => raise_window_start,
        "raised_in_window" => raised_in_window,
        "custody_account" => custody_account,
        "pending_custody_account" => pending_custody_account,
        "pending_custody_at" => pending_custody_at,
        "pending_custody_expires_at" => pending_custody_expires_at,
        "sent_total" => sent_total, "returned_total" => returned_total,
        "_reserved" => _reserved,
    );
    assert_eq!(account(external), EXTERNAL_SLOT.to_vec());
}

#[test]
fn account_discriminators_are_frozen() {
    // sha256("account:<Name>")[..8], committed (R5).
    assert_eq!(
        ProtocolConfig::DISCRIMINATOR,
        &[207, 91, 250, 28, 152, 179, 215, 209]
    );
    assert_eq!(
        ReserveConfig::DISCRIMINATOR,
        &[83, 241, 250, 200, 116, 95, 178, 70]
    );
    assert_eq!(
        Product::DISCRIMINATOR,
        &[102, 76, 55, 251, 38, 73, 224, 229]
    );
    assert_eq!(
        AgencyBook::DISCRIMINATOR,
        &[226, 77, 69, 164, 89, 101, 227, 212]
    );
    assert_eq!(
        PendingAdjustment::DISCRIMINATOR,
        &[202, 24, 104, 105, 4, 106, 50, 43]
    );
    assert_eq!(
        OperatorKey::DISCRIMINATOR,
        &[7, 185, 90, 106, 174, 184, 107, 143]
    );
    assert_eq!(
        ExternalSlot::DISCRIMINATOR,
        &[241, 162, 133, 225, 32, 193, 33, 81]
    );
    // Names kept from the pilot keep their discriminators.
    assert_eq!(
        Guarantee::DISCRIMINATOR,
        &[198, 16, 124, 172, 230, 249, 200, 37]
    );
    assert_eq!(
        ClaimFiling::DISCRIMINATOR,
        &[177, 42, 215, 113, 249, 140, 198, 201]
    );
    assert_eq!(
        VaultState::DISCRIMINATOR,
        &[228, 196, 82, 165, 98, 210, 235, 152]
    );
}

// ---------------------------------------------------------------------------
// Headroom: R9 as amended by ADR 0036, and the planned carves (plan §2)
// ---------------------------------------------------------------------------

/// The padding of every new account holds the carves already planned for it,
/// and the rest still meets R9:
///
/// - closable per-record (`Guarantee`, `ClaimFiling`): `>= 16` reserved and
///   a size that is a multiple of 32;
/// - never closed (`AgencyBook`, `IncomeReceipt`): at least 256 bytes and a
///   third of the account reserved (ADR 0036 R9 wording; the book is exactly
///   256 with 202 reserved, which the ADR calls its R9 floor);
/// - singletons (`ProtocolConfig`, `ReserveConfig`, `VaultState`, and
///   `Product`, which plan §2.5 keeps at the singleton floor): `>= 128`
///   spare after the planned carves;
/// - transient (`PendingAdjustment`): none.
#[test]
fn padding_holds_every_planned_carve() {
    const SINGLETON_FLOOR: usize = 128;

    // ProtocolConfig: the program time lock (spec §12 Q15) is carved as
    // `config_delay_secs` (ADR 0038 d7).
    assert!(padding_of(PROTOCOL_CONFIG) >= SINGLETON_FLOOR);

    // ReserveConfig: phase-2 `ExitParams` (275), the backstop amount and
    // commitment (8 + 32), ADR 0034 d2 per-reserve pause (`paused` 1,
    // `paused_until` 8, three fast-pause timestamps 24). The PC-43 cap moved
    // to `Caps` (ADR 0038 d2), releasing 8. The ADR 0041 settlement floor
    // (`u16`) and maximum age of a cached slot value (`u32`) are carved: 6
    // of the 496 bytes.
    let reserve_planned = 275 + (8 + 32) + (1 + 8 + 24);
    assert_eq!(reserve_planned, 348);
    assert_eq!(padding_of(RESERVE_CONFIG), 496 - 6);
    assert_eq!(padding_of(RESERVE_CONFIG) - reserve_planned, 142);
    assert!(padding_of(RESERVE_CONFIG) - reserve_planned >= SINGLETON_FLOOR);
    // `Caps` after the ADR 0038 carves: a later `max_guarantees` (8) fits.
    assert_eq!(padding_of(CAPS), 14);

    // VaultState: phase-2 `InstantExitState` 88 + buffer earmark 8, the
    // notice counter 4, the ADR 0012 counters 16; the ADR 0038 d2 new-cover
    // ring `[u32; 31]` + `u32` anchor (128, replacing ADR 0034's 256);
    // `tree_registry` + `registry_root`. `nav_guard_baseline` (ADR 0038 d4)
    // is carved. The event sequence and hash (ADR 0036 decision 14e) are
    // appended after `_reserved` with 24 more reserved, so these earmarks
    // are untouched. The ADR 0041 cached value of the asset slots is carved:
    // a haircut total and a par total (`u64` each) and their time (`i64`),
    // 24 of the 396 bytes.
    let state_planned = (88 + 8 + 4 + 16) + (32 + 32);
    assert_eq!(state_planned, 180);
    let state_reserved = VAULT_STATE.iter().find(|f| f.0 == "_reserved").unwrap().2;
    assert_eq!(state_reserved, 396 - 24);
    // `unsolicited_total` and `backstop_total` (ADR 0024, layout pass 2.13)
    // and `burned_surplus_shares_total` (audit #5 R5P-4) and
    // `unclaimed_shares` (audit #5 F-P2-1) were carved from the front: 32 of
    // the 248 spare.
    assert_eq!(state_reserved - state_planned, 192);
    assert!(state_reserved - state_planned >= SINGLETON_FLOOR);
    assert_eq!(VAULT_STATE.last().unwrap(), &("_reserved_tail", 1160, 24));

    // Product: immutable after creation (a new rule is a new product
    // version, a new account), so its padding is never carved in place.
    // `ref_schema` (ADR 0036 decision 15b, "from its reserved bytes") took
    // one byte of the 128-byte singleton floor.
    assert_eq!(padding_of(PRODUCT), SINGLETON_FLOOR - 1);

    // Closable per-record accounts.
    for (name, t, size) in [
        ("Guarantee", GUARANTEE, GUARANTEE_SIZE),
        ("ClaimFiling", CLAIM_FILING, CLAIM_FILING_SIZE),
    ] {
        assert!(padding_of(t) >= 16, "{name}: >= 16 reserved");
        assert_eq!(size % 32, 0, "{name}: size a multiple of 32");
    }
    // Guarantee: the last reserved byte is earmarked for `payer_slot`, and
    // 16 bytes stay free after it.
    assert!(padding_of(GUARANTEE) - 1 >= 16);

    // Never-closed accounts. The book: at least 256 bytes, a third reserved.
    assert!(AGENCY_BOOK_SIZE >= 256);
    assert!(3 * padding_of(AGENCY_BOOK) >= AGENCY_BOOK_SIZE);
    // `IncomeReceipt` is write-once: 32 reserved, 143 B (plan D11, overriding
    // D25's 256).
    assert_eq!(padding_of(INCOME_RECEIPT), 32);

    // Transient: no `_reserved`.
    assert_ne!(PENDING_ADJUSTMENT.last().unwrap().0, "_reserved");

    // RedeemRequest: the rest of the ADR 0010 partial fills
    // (`assets_claimed`, `fill_count`, `last_fill_at`).
    assert!(padding_of(REDEEM_REQUEST) >= 8 + 2 + 8);
    // DepositRequest: `asset_slot: u8` (0 = the settlement asset, ADR 0041).
    assert_eq!(padding_of(DEPOSIT_REQUEST) - 1, 55);

    // ExternalSlot (ADR 0043): per reserve and never closed, so it keeps
    // the singleton floor; its size is a multiple of 32.
    assert_eq!(padding_of(EXTERNAL_SLOT), 157);
    assert!(padding_of(EXTERNAL_SLOT) >= SINGLETON_FLOOR);
    assert_eq!(EXTERNAL_SLOT_SIZE % 32, 0);
    assert_eq!(zeroed::<ExternalSlot>()._reserved.len(), 157);

    // The structs carry the padding of the tables.
    assert_eq!(zeroed::<ProtocolConfig>()._reserved.len(), 177);
    assert_eq!(zeroed::<ReserveConfig>()._reserved.len(), 490);
    assert_eq!(zeroed::<VaultState>()._reserved.len(), 372);
    assert_eq!(zeroed::<Product>()._reserved.len(), 127);
    assert_eq!(zeroed::<AgencyBook>()._reserved.len(), 186);
    assert_eq!(zeroed::<Guarantee>()._reserved.len(), 17);
    assert_eq!(zeroed::<ClaimFiling>()._reserved.len(), 20);
    assert_eq!(zeroed::<IncomeReceipt>()._reserved.len(), 32);
}

/// A zeroed account has zero padding everywhere, including the nested
/// `_reserved` of `Caps` and each `LegRules`.
#[test]
fn padding_is_zero_at_default() {
    assert!(zeroed::<ReserveConfig>()
        .caps
        ._reserved
        .iter()
        .all(|b| *b == 0));
    assert!(zeroed::<Product>()
        .legs
        .iter()
        .all(|l| l._reserved == [0; 11]));
    assert_eq!(LegRules::default()._reserved, [0; 11]);
    assert_eq!(
        Leg::default(),
        Leg {
            cover: 0,
            paid: 0,
            provision: 0
        }
    );
}
