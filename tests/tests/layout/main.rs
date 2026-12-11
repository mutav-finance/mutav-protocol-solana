//! Layout stability (spec §14.2, §14.7; plan Task 2a; ADR 0019).
//!
//! - `v1`: the v1 baseline of the layout pass (ADR 0033 to 0036): offset
//!   tables of the new deploy, size pins and R9 headroom.
//! - `legacy_v1`: frozen pilot structs and golden field-offset tables, kept
//!   while the pilot structs live (deleted in layout-pass step 4.7).
//! - `fields`: the field list of each v1 account, for the tables.
//! - `v2_carve`: a test-only phase-2 `VaultState` with `InstantExitState`
//!   carved from `_reserved`.
//! - `book`, `capital`: the per-record accounts.
//!
//! `main.rs` holds the shared machinery, the pilot table and size checks
//! against the frozen structs, the pilot planned-carve padding test and the
//! committed pilot fixtures in `tests/fixtures/layout/v1/`. The pilot
//! `VaultConfig` and `VaultState` structs are gone (ADR 0033, step 2.1): their
//! layouts are checked through the frozen `legacy_v1` structs only, and the
//! live accounts against the `v1` tables.

#[macro_use]
mod fields;
mod book;
mod capital;
mod legacy_v1;
mod v1;
mod v2_carve;

use std::path::PathBuf;

use anchor_lang::{prelude::Pubkey, AnchorDeserialize, AnchorSerialize, Discriminator};
use legacy_v1::*;
use mutav::state::{Caps, Leg, LegRules, RedeemRequest, VaultState};

// ---------------------------------------------------------------------------
// Machinery
// ---------------------------------------------------------------------------

/// All-ones value of a field, used to find where the field's bytes are.
pub trait Sentinel {
    fn sentinel() -> Self;
}
macro_rules! sentinel_int {
    ($($t:ty),*) => {$(impl Sentinel for $t { fn sentinel() -> Self { !0 } })*};
}
sentinel_int!(u8, u16, u32, u64, i64);
impl Sentinel for bool {
    fn sentinel() -> Self {
        true
    }
}
impl Sentinel for Pubkey {
    fn sentinel() -> Self {
        Pubkey::new_from_array([0xff; 32])
    }
}
impl<T: Sentinel + Copy, const N: usize> Sentinel for [T; N] {
    fn sentinel() -> Self {
        [T::sentinel(); N]
    }
}
/// Nested structs without `bool`s: every byte `0xff`.
macro_rules! sentinel_bytes {
    ($($t:ty),*) => {$(impl Sentinel for $t {
        fn sentinel() -> Self { <$t>::deserialize(&mut &[0xffu8; 4096][..]).unwrap() }
    })*};
}
sentinel_bytes!(Caps, CapsV1, LegRules, Leg);

pub fn ser<T: AnchorSerialize>(x: &T) -> Vec<u8> {
    let mut v = Vec::new();
    x.serialize(&mut v).unwrap();
    v
}

/// `T` decoded from zero bytes.
pub fn zeroed<T: AnchorDeserialize>() -> T {
    T::deserialize(&mut &[0u8; 4096][..]).unwrap()
}

/// `(offset, size)` of the bytes `set` changes in a zeroed `T`.
pub fn span<T: AnchorSerialize + AnchorDeserialize>(set: impl Fn(&mut T)) -> (usize, usize) {
    let base = ser(&zeroed::<T>());
    let mut x = zeroed::<T>();
    set(&mut x);
    let after = ser(&x);
    assert_eq!(base.len(), after.len());
    let first = (0..base.len()).find(|i| base[*i] != after[*i]).unwrap();
    let last = (0..base.len()).rfind(|i| base[*i] != after[*i]).unwrap();
    (first, last - first + 1)
}

/// `(name, offset, size)` for each listed field path of `$t`.
#[macro_export]
macro_rules! spans {
    ($t:ty; $($name:literal => $($f:ident).+ $([$i:literal] $(.$g:ident)+)?),* $(,)?) => {
        vec![$({
            let (o, n) = $crate::span::<$t>(|x| {
                x.$($f).+ $([$i] $(.$g)+)? = $crate::Sentinel::sentinel();
            });
            ($name, o, n)
        }),*]
    };
}

fn table(t: OffsetTable) -> Vec<(&'static str, usize, usize)> {
    t.to_vec()
}

/// `t` with a field of `n` bytes carved from the front of its trailing
/// `_reserved`: every earlier offset and the total size unchanged.
pub fn carved(
    t: &[(&'static str, usize, usize)],
    name: &'static str,
    n: usize,
) -> Vec<(&'static str, usize, usize)> {
    let mut v = t.to_vec();
    let (last, at, len) = v.pop().unwrap();
    assert_eq!(last, "_reserved");
    v.push((name, at, n));
    v.push(("_reserved", at + n, len - n));
    v
}

/// Deterministic bytes where every byte differs from its neighbours; the
/// listed offsets are forced to `1` (Borsh `bool`s must be 0 or 1).
pub fn pattern(len: usize, bools: &[usize]) -> Vec<u8> {
    let mut v: Vec<u8> = (0..len).map(|i| (i * 31 + 7) as u8).collect();
    for b in bools {
        v[*b] = 1;
    }
    v
}

/// Offset of the one `bool` in each singleton (`paused`, `fulfil_halted`).
fn bool_at(t: OffsetTable, name: &str) -> usize {
    t.iter().find(|(n, _, _)| *n == name).unwrap().1
}

fn config_bools() -> Vec<usize> {
    vec![bool_at(VAULT_CONFIG_V1, "paused")]
}

pub fn state_bools() -> Vec<usize> {
    vec![bool_at(VAULT_STATE_V1, "fulfil_halted")]
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/layout/v1")
}

/// Length of the trailing `_reserved` of an offset table.
pub fn padding_of(t: OffsetTable) -> usize {
    // Fields appended after `_reserved` (e.g. `ProtocolConfig`'s compliance
    // account, audit #5 R5T-2) leave it as the padding.
    t.iter()
        .find(|(name, _, _)| *name == "_reserved")
        .unwrap()
        .2
}

// ---------------------------------------------------------------------------
// Size pins (R7)
// ---------------------------------------------------------------------------

/// Account sizes of the pilot `VaultConfig` and `VaultState` (the constants
/// were deleted with the structs, ADR 0033).
const PILOT_VAULT_CONFIG_SIZE: usize = 1_181;
const PILOT_VAULT_STATE_SIZE: usize = 688;

#[test]
fn legacy_sizes_are_pinned() {
    assert_eq!(PILOT_VAULT_CONFIG_SIZE, 8 + VAULT_CONFIG_V1_LEN);
    assert_eq!(PILOT_VAULT_STATE_SIZE, 8 + VAULT_STATE_V1_LEN);
    // Serialized length of the frozen v1 structs equals the allocation.
    assert_eq!(
        8 + ser(&zeroed::<VaultConfigV1>()).len(),
        PILOT_VAULT_CONFIG_SIZE
    );
    assert_eq!(
        8 + ser(&zeroed::<VaultStateV1>()).len(),
        PILOT_VAULT_STATE_SIZE
    );
    assert_eq!(ser(&zeroed::<Caps>()).len(), CAPS_V1_LEN);
}

// ---------------------------------------------------------------------------
// Golden offsets
// ---------------------------------------------------------------------------

#[test]
fn v1_offset_tables_match_the_frozen_structs() {
    assert_eq!(vault_state_fields!(VaultStateV1), table(VAULT_STATE_V1));
    assert_eq!(vault_config_fields!(VaultConfigV1), table(VAULT_CONFIG_V1));
    assert_eq!(caps_fields!(CapsV1), table(CAPS_V1));
}

#[test]
fn current_caps_keep_every_v1_offset() {
    // `Caps` lives on in `ReserveConfig`: `max_cover_adjust_bps` carved from
    // the front of `_reserved` (ADR 0032), then the ADR 0038 d2 and d5 caps.
    assert_eq!(
        caps_current_fields!(Caps),
        carved(
            &carved(
                &carved(CAPS_V1, "max_cover_adjust_bps", 2),
                "max_new_cover_per_period",
                8
            ),
            "max_open_provisions",
            8
        )
    );
}

#[test]
fn v1_bytes_round_trip_through_the_frozen_structs() {
    // Every byte distinct-ish, so a shifted field would read different bytes.
    let state = pattern(PILOT_VAULT_STATE_SIZE - 8, &state_bools());
    let v1 = VaultStateV1::deserialize(&mut state.as_slice()).unwrap();
    assert_eq!(ser(&v1), state);
    let config = pattern(PILOT_VAULT_CONFIG_SIZE - 8, &config_bools());
    let v1 = VaultConfigV1::deserialize(&mut config.as_slice()).unwrap();
    assert_eq!(ser(&v1), config);
}

#[test]
fn legacy_account_discriminators_are_frozen() {
    // Renaming an account struct changes its discriminator (R5):
    // sha256("account:<Name>")[..8], committed. `VaultState` keeps its name
    // (and discriminator) in the layout pass.
    assert_eq!(
        VaultState::DISCRIMINATOR,
        &[228, 196, 82, 165, 98, 210, 235, 152]
    );
}

// ---------------------------------------------------------------------------
// Planned carves (ADR 0019): removed and later features still fit
// ---------------------------------------------------------------------------

/// Each account's padding holds every carve already planned for it, so the
/// features removed from v1 (or not built yet) return as carves, without a
/// migration of live accounts.
#[test]
fn legacy_padding_holds_every_planned_carve() {
    // Phase-2 `ExitParams` (spec §13.2) and the ADR 0012 config fields
    // (`claims_tail_secs`, `payment_term_secs`, `optional_categories`,
    // `backstop_amount`, `backstop_commitment_hash`).
    const EXIT_PARAMS: usize = 275;
    const ADR_0012_CONFIG: usize = 8 + 8 + 1 + 8 + 32;
    assert!(padding_of(VAULT_CONFIG_V1) >= EXIT_PARAMS + ADR_0012_CONFIG);
    // Later caps (PC-43: `max_guarantees`, a concentration limit, new cover
    // per period).
    assert!(padding_of(CAPS_V1) >= 3 * 8);
    // Phase-2 `InstantExitState` (88), the buffer earmark (8), the
    // claim-notice counter (4) and the ADR 0012 counters (16).
    assert!(padding_of(VAULT_STATE_V1) >= 88 + 8 + 4 + 16);
    // ADR 0012 lifecycle fields.
    assert!(padding_of(GUARANTEE_V1) >= 32 + 32 + 8 + 8 + 8);
    // ADR 0012 claim fields (`category`, `accrued_until_ts`,
    // `request_complete_ts`, `debt_calc_hash`: 49) and the settlement fields
    // of the former `Payout` that the filing does not already carry
    // (`flags`, `landlord_mandate_hash`, `quitacao_hash`: 65), with at least
    // 64 bytes to spare after the freeze.
    const ADR_0012_CLAIM: usize = (1 + 8 + 8 + 32) + (1 + 32 + 32);
    assert_eq!(ADR_0012_CLAIM, 114);
    assert!(padding_of(CLAIM_FILING_V1) >= ADR_0012_CLAIM + 64);
    // After the `revision` carve (2 bytes, ADR 0021 decision 8) the
    // ADR 0012 fields and the 64 spare bytes still fit.
    assert!(padding_of(CLAIM_FILING_V1) - 2 >= ADR_0012_CLAIM + 64);
    // The rest of the ADR 0010 partial fills: `assets_claimed`, `fill_count`,
    // `last_fill_at`. `shares_filled` is already a v1 field; the remainder
    // (`shares − shares_filled`) and the claimable amount are derived.
    assert!(padding_of(v1::REDEEM_REQUEST) >= 8 + 2 + 8);
    // The pilot structs still live carry the same padding as the tables
    // (the pilot config and state are checked in `v1.rs` now).
    // Less the ADR 0032 carve `max_cover_adjust_bps` (2). The pilot
    // guarantee struct is gone (layout pass 2.7).
    // ... and the ADR 0038 carves (16).
    assert_eq!(
        zeroed::<Caps>()._reserved.len(),
        padding_of(CAPS_V1) - 2 - 16
    );
    assert_eq!(
        zeroed::<RedeemRequest>()._reserved.len(),
        padding_of(v1::REDEEM_REQUEST)
    );
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// The committed pilot fixtures (`vault_config.bin`, `vault_state.bin`,
/// written by the pilot program) still decode under the frozen v1 structs.
/// Their generator was removed with the pilot structs (ADR 0033): the new
/// program cannot write pilot-layout accounts.
#[test]
fn committed_fixtures_decode() {
    const PILOT_VAULT_CONFIG_DISC: [u8; 8] = [99, 86, 43, 216, 184, 102, 119, 77];
    let mut seen = 0;
    for entry in std::fs::read_dir(fixtures_dir()).expect("fixtures dir") {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "bin") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.display();
        let disc = &bytes[..8];
        if disc == PILOT_VAULT_CONFIG_DISC {
            assert_eq!(bytes.len(), PILOT_VAULT_CONFIG_SIZE, "{name}");
            let c = VaultConfigV1::deserialize(&mut &bytes[8..]).expect("v1 decode");
            assert_eq!(c.feature_flags, 0, "{name}");
            assert_eq!(ser(&c), bytes[8..], "{name}: round trip");
        } else if disc == VaultState::DISCRIMINATOR {
            assert_eq!(bytes.len(), PILOT_VAULT_STATE_SIZE, "{name}");
            let s = VaultStateV1::deserialize(&mut &bytes[8..]).expect("v1 decode");
            assert_eq!(ser(&s), bytes[8..], "{name}: round trip");
        } else {
            panic!("{name}: unknown discriminator");
        }
        seen += 1;
    }
    assert!(seen >= 2, "expected the committed v1 fixtures");
}

// ---------------------------------------------------------------------------
// Fixed-size types only (R2)
// ---------------------------------------------------------------------------

/// Walks the IDL: every account field is an integer, `bool`, `pubkey`, a
/// fixed array, or a struct of those. No `option`, `vec`, `string`, `bytes`
/// or enums.
#[test]
fn accounts_use_fixed_size_types_only() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/idl/mutav.json");
    let idl: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("target/idl/mutav.json; run `anchor build`"),
    )
    .unwrap();
    let types = idl["types"].as_array().unwrap();

    fn check(ty: &serde_json::Value, at: &str, types: &[serde_json::Value]) {
        const OK: &[&str] = &["u8", "u16", "u32", "u64", "i64", "bool", "pubkey"];
        match ty {
            serde_json::Value::String(s) => {
                assert!(OK.contains(&s.as_str()), "{at}: type {s}");
            }
            serde_json::Value::Object(o) if o.contains_key("array") => {
                check(&o["array"][0], at, types);
            }
            serde_json::Value::Object(o) if o.contains_key("defined") => {
                let name = o["defined"]["name"].as_str().unwrap();
                let def = types
                    .iter()
                    .find(|t| t["name"] == name)
                    .unwrap_or_else(|| panic!("type {name} not in IDL"));
                assert_eq!(
                    def["type"]["kind"], "struct",
                    "{at}: {name} is not a struct"
                );
                for field in def["type"]["fields"].as_array().unwrap() {
                    let f = field["name"].as_str().unwrap();
                    check(&field["type"], &format!("{at}.{f}"), types);
                }
            }
            other => panic!("{at}: unsupported type {other}"),
        }
    }

    let accounts = idl["accounts"].as_array().unwrap();
    assert!(accounts.len() >= 2);
    for acc in accounts {
        let name = acc["name"].as_str().unwrap();
        // ADR 0038 d7: the transient pending config change keeps its params as
        // a Borsh `Vec<PendingParam>` in an allocation fixed at the maximum
        // (8 × 66 bytes), so the guardians can read on-chain what they may
        // veto. Transient: never migrated, closed on activate or cancel.
        if name == "PendingConfigChange" {
            continue;
        }
        check(
            &serde_json::json!({ "defined": { "name": name } }),
            name,
            types,
        );
    }
}
