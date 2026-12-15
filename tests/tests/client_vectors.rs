//! Test vectors shared with the TypeScript client (plan Task 11).
//!
//! The Rust program is the reference. This test computes the math, PDA,
//! allowlist, record-hash, instruction-encoding and rule vectors from the
//! program crate and compares them with `tests/fixtures/client/vectors.json`.
//! The client's Bun tests (`clients/js/test/`) check the TypeScript mirror
//! against the same file, so the two sides cannot drift apart silently.
//!
//! Regenerate after a deliberate change:
//!
//! ```text
//! MUTAV_WRITE_VECTORS=1 cargo test -p mutav-tests --test client_vectors
//! ```
//!
//! Every `u64` / `i64` is a decimal string (JSON numbers lose precision above
//! 2^53); byte arrays are lowercase hex; pubkeys are base58. A result the
//! program rejects is the string `"error"`.
//!
//! Not covered: the partial-fill sizing of `fulfil_redeems` (deferred with
//! partial fills, ADR 0010). The pilot fills whole requests only, which the
//! client previews with `assets_for`.

use std::path::PathBuf;

use anchor_lang::{
    prelude::Pubkey, AccountSerialize, AnchorDeserialize, AnchorSerialize, InstructionData, Space,
};
use mutav::{
    allowlist,
    constants::*,
    coverage::{
        after_cut, counted_par, is_underwater, nav_per_share, settlement_floor,
        settlement_floor_holds, Coverage, CoverageInputs,
    },
    errors::MutavError,
    hashing,
    instructions::operator::sweep_income::is_valid_period,
    math::{assets_for, conversion_nav, mul_div, redeem_size_error, shares_for, Rounding},
    pricing::published_nav,
    state::{CapsInput, ExternalSlot, ProtocolConfig, ReserveConfig, VaultState},
    Eligibility, InitReserveArgs, InitializeProtocolArgs, NavBounds, ProtocolParam,
    RegisterGuaranteeArgs, ReserveParam,
};
use serde_json::{json, Value};

const MAX: u64 = u64::MAX;

/// A fixed income statement reference (ADR 0017). Fixed rather than drawn
/// from the generator, so adding it moved no other vector.
const INCOME_REF_HASH: [u8; 32] = [0x17; 32];

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/client/vectors.json")
}

/// Deterministic xorshift64*, so regenerating gives the same file.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value spread over magnitudes: small, BRS-sized and near `u64::MAX`.
    fn amount(&mut self) -> u64 {
        let r = self.next();
        match r % 5 {
            0 => r % 1_000,
            1 => r % 1_000_000_000_000, // up to R$ 1,000,000 (6 dp)
            2 => r % 1_000_000_000_000_000_000, // large but convertible
            3 => MAX - (r % 1_000),
            _ => r,
        }
    }

    fn bps(&mut self) -> u16 {
        let r = self.next();
        match r % 3 {
            0 => 10_000,
            1 => 10_000 + (r % 10_000) as u16,
            _ => (r % 20_001) as u16,
        }
    }

    fn bytes32(&mut self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.next().to_le_bytes());
        }
        out
    }

    fn pubkey(&mut self) -> Pubkey {
        Pubkey::new_from_array(self.bytes32())
    }
}

fn s(x: u64) -> Value {
    Value::String(x.to_string())
}

fn res(r: anchor_lang::Result<u64>) -> Value {
    r.map(s).unwrap_or_else(|_| Value::String("error".into()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ---------------------------------------------------------------------------
// Math
// ---------------------------------------------------------------------------

fn mul_div_vectors(rng: &mut Rng) -> Value {
    let mut cases = vec![
        (7, 3, 2),
        (8, 3, 2),
        (0, 3, 2),
        (MAX, MAX, MAX),
        (MAX, 10_000, 10_000),
        (MAX, 2, 1),
        (MAX, 3, 2),
        (1, 1, 0),
        (MAX, MAX, 1),
    ];
    for _ in 0..200 {
        let d = rng.amount();
        cases.push((rng.amount(), rng.amount(), d));
    }
    Value::Array(
        cases
            .into_iter()
            .map(|(a, b, d)| {
                json!({
                    "a": s(a), "b": s(b), "d": s(d),
                    "down": res(mul_div(a, b, d, Rounding::Down)),
                    "up": res(mul_div(a, b, d, Rounding::Up)),
                })
            })
            .collect(),
    )
}

fn conversion_vectors(rng: &mut Rng) -> Value {
    let mut cases = vec![
        (5_000_000, 0, 0),
        (5_000_000, 5_000_000, 5_000_000),
        (10, 100, 333),
        (32, 100, 333),
        (MAX, MAX, 0),
        (MAX, MAX, MAX - 1),
        (MAX, MAX - 1, MAX),
        (0, 0, MAX),
        (1_000_000, 1_000_000, 2_000_000),
    ];
    for _ in 0..200 {
        cases.push((rng.amount(), rng.amount(), rng.amount()));
    }
    Value::Array(
        cases
            .into_iter()
            .map(|(x, so, na)| {
                json!({
                    "x": s(x), "sharesOutstanding": s(so), "netAssets": s(na),
                    "sharesFor": res(shares_for(x, so, na)),
                    "assetsFor": res(assets_for(x, so, na)),
                    "conversionNav": res(conversion_nav(so, na)),
                    "navPerShare": res(nav_per_share(na, so)),
                })
            })
            .collect(),
    )
}

fn coverage_case(i: &CoverageInputs) -> Value {
    let out = match Coverage::compute(i) {
        Ok(o) => json!({
            "stableAssets": s(o.stable_assets),
            "coverageRequired": s(o.coverage_required),
            "surplus": s(o.surplus),
            "freeCapital": s(o.free_capital),
            "liquidBudget": s(o.liquid_budget),
            "netAssets": s(o.net_assets),
            "mode": o.mode(),
            "deficit": s(o.deficit()),
        }),
        Err(_) => Value::String("error".into()),
    };
    json!({
        "input": {
            "brsBalance": s(i.brs_balance),
            "remainingCoverTotal": s(i.remaining_cover_total),
            "coverageRatioBps": i.coverage_ratio_bps,
            "provisions": s(i.provisions),
            "stressBuffer": s(i.stress_buffer),
        },
        "output": out,
    })
}

/// The valuation seam and the external slot's valuation (ADR 0041,
/// ADR 0043): cuts, the cap, the settlement floor, and coverage with slot
/// totals. Fixed inputs, no generator, so no other vector moves.
fn seam_vectors() -> Value {
    let amounts = [0u64, 3, 50_000_000_000, MAX];
    let bps = [
        0u16,
        1,
        1_000,
        3_333,
        5_000,
        9_999,
        10_000,
        10_001,
        u16::MAX,
    ];
    let mut cut = vec![];
    let mut counted = vec![];
    let mut floor = vec![];
    for b in bps {
        for v in amounts {
            cut.push(json!({ "value": s(v), "cutBps": b, "out": s(after_cut(v, b)) }));
            for markdown in [0u16, 2_000] {
                for brs in [0u64, 40_000_000_000, MAX] {
                    counted.push(json!({
                        "value": s(v),
                        "markdownBps": markdown,
                        "capBps": b,
                        "brsBalance": s(brs),
                        "out": s(counted_par(v, markdown, b, brs)),
                    }));
                }
            }
            for (provisions, per_period) in [(0u64, 0u64), (5_000, 10_000), (MAX, 1)] {
                floor.push(json!({
                    "minSettlementBps": b,
                    "totalAssets": s(v),
                    "provisions": s(provisions),
                    "maxClaimPerPeriod": s(per_period),
                    "out": s(settlement_floor(b, v, provisions, per_period)),
                }));
            }
        }
    }
    // ADR 0045: the balance left, the booked value, and the floor's inputs.
    let holds: Vec<Value> = [
        // The share term, at the unit: 112 booked and a floor of 70%.
        (261_333_334u64, 112_000_000u64, 7_000u16, 0u64, 0u64),
        (261_333_333, 112_000_000, 7_000, 0, 0),
        // The claim term, at the unit.
        (15_000, 112_000_000, 0, 5_000, 10_000),
        (14_999, 112_000_000, 0, 5_000, 10_000),
        // A 100% floor, with one unit booked and with none.
        (MAX - 1, 1, 10_000, 0, 0),
        (0, 0, 10_000, MAX, MAX),
        // Shares above 100% are 100%; sums that do not fit saturate.
        (5, 1, u16::MAX, 0, 0),
        (5, MAX, 1, 0, 0),
        (MAX, MAX, 10_000, MAX, 1),
    ]
    .iter()
    .map(|&(left, booked, b, provisions, per_period)| {
        json!({
            "brsAfter": s(left),
            "booked": s(booked),
            "minSettlementBps": b,
            "provisions": s(provisions),
            "maxClaimPerPeriod": s(per_period),
            "out": settlement_floor_holds(left, booked, b, provisions, per_period),
        })
    })
    .collect();
    let base = CoverageInputs {
        brs_balance: 100_000,
        held_par: 20_000,
        held_haircut: 18_000,
        remaining_cover_total: 110_000,
        coverage_ratio_bps: 10_000,
        provisions: 5_000,
        stress_buffer: 0,
    };
    let cases = [
        base,
        // No slot value: under-covered on the settlement asset alone.
        CoverageInputs {
            held_par: 0,
            held_haircut: 0,
            ..base
        },
        // A 100% haircut: NAV counts the slot, the gate does not.
        CoverageInputs {
            held_haircut: 0,
            ..base
        },
        // Totals that do not fit saturate.
        CoverageInputs {
            held_par: MAX,
            held_haircut: MAX,
            ..base
        },
        CoverageInputs {
            brs_balance: 0,
            ..base
        },
    ];
    let coverage: Vec<Value> = cases
        .iter()
        .map(|i| {
            let o = Coverage::compute(i).unwrap();
            json!({
                "input": {
                    "brsBalance": s(i.brs_balance),
                    "heldPar": s(i.held_par),
                    "heldHaircut": s(i.held_haircut),
                    "remainingCoverTotal": s(i.remaining_cover_total),
                    "coverageRatioBps": i.coverage_ratio_bps,
                    "provisions": s(i.provisions),
                    "stressBuffer": s(i.stress_buffer),
                },
                "output": {
                    "totalAssets": s(o.total_assets),
                    "stableAssets": s(o.stable_assets),
                    "coverageRequired": s(o.coverage_required),
                    "surplus": s(o.surplus),
                    "freeCapital": s(o.free_capital),
                    "liquidBudget": s(o.liquid_budget),
                    "netAssets": s(o.net_assets),
                    "mode": o.mode(),
                    "deficit": s(o.deficit()),
                },
            })
        })
        .collect();
    json!({
        "afterCut": cut,
        "countedPar": counted,
        "settlementFloor": floor,
        "settlementFloorHolds": holds,
        "coverage": coverage,
        "heldTotals": held_vectors(),
        "externalCounted": external_vectors(),
    })
}

/// The cached totals as a gate counts them (`VaultState::held`): at, before
/// and past the maximum age, before the valuation, and with no limit.
fn held_vectors() -> Vec<Value> {
    let mut st = VaultState::deserialize(&mut &vec![0u8; VaultState::INIT_SPACE][..]).unwrap();
    (st.held_par_total, st.held_value_total, st.held_valued_at) = (20_000, 18_000, 1_000);
    let mut out = vec![];
    for max_age in [0u32, 1, 60, u32::MAX] {
        for now in [0i64, 999, 1_000, 1_001, 1_060, 1_061, 1 << 33] {
            let (par, haircut) = st.held(now, max_age);
            out.push(json!({
                "maxValueAgeSecs": max_age,
                "heldParTotal": s(st.held_par_total),
                "heldValueTotal": s(st.held_value_total),
                "heldValuedAt": st.held_valued_at.to_string(),
                "now": now.to_string(),
                "out": { "par": s(par), "haircut": s(haircut) },
            }));
        }
    }
    out
}

/// The external slot valued now (`ExternalSlot::counted`, `is_fresh`).
fn external_vectors() -> Vec<Value> {
    let mut x = ExternalSlot::deserialize(&mut &vec![0u8; ExternalSlot::INIT_SPACE][..]).unwrap();
    x.posted_at = 1_000;
    let mut out = vec![];
    for (value, cap, haircut, markdown) in [
        (0u64, 3_000u16, 1_000u16, 0u16),
        (10_000_000_001, 3_000, 1_000, 0),
        (10_000_000_001, 1_000, 1_000, 0),
        (10_000_000_001, 3_000, 3_333, 1),
        (10_000_000_001, 10_000, 0, 10_000),
        (10_000_000_001, 0, 0, 0),
        (MAX, 10_000, 10_000, 0),
    ] {
        (x.value, x.cap_bps, x.haircut_bps, x.markdown_bps) = (value, cap, haircut, markdown);
        for (max_age, now) in [(0u32, 1_000i64), (60, 0), (60, 1_060), (60, 1_061)] {
            x.max_age_secs = max_age;
            for brs in [0u64, 40_000_000_000] {
                let (par, cut) = x.counted(brs, now);
                out.push(json!({
                    "value": s(value),
                    "capBps": cap,
                    "haircutBps": haircut,
                    "markdownBps": markdown,
                    "maxAgeSecs": max_age,
                    "postedAt": x.posted_at.to_string(),
                    "brsBalance": s(brs),
                    "now": now.to_string(),
                    "out": { "fresh": x.is_fresh(now), "par": s(par), "haircut": s(cut) },
                }));
            }
        }
    }
    out
}

fn coverage_vectors(rng: &mut Rng) -> Value {
    let base = CoverageInputs {
        brs_balance: 60_000,
        remaining_cover_total: 80_000,
        coverage_ratio_bps: 10_000,
        provisions: 2_000,
        stress_buffer: 0,
        ..Default::default()
    };
    let mut cases = vec![
        base,
        // Under-covered.
        CoverageInputs {
            remaining_cover_total: 200_000,
            ..base
        },
        // Provisions bind.
        CoverageInputs {
            provisions: 58_000,
            ..base
        },
        // c at the 0.10 floor (ADR 0016): the ratio term binds, then the
        // provisions term binds.
        CoverageInputs {
            coverage_ratio_bps: MIN_COVERAGE_RATIO_BPS,
            ..base
        },
        CoverageInputs {
            coverage_ratio_bps: MIN_COVERAGE_RATIO_BPS,
            provisions: 30_000,
            ..base
        },
        // Overflow paths.
        CoverageInputs {
            remaining_cover_total: MAX,
            coverage_ratio_bps: 10_001,
            ..base
        },
        CoverageInputs {
            brs_balance: MAX,
            provisions: MAX,
            remaining_cover_total: MAX,
            ..base
        },
        // The stress buffer (ADR 0022): it binds over the ratio term, is
        // limited by the unprovisioned cover, and saturates.
        CoverageInputs {
            coverage_ratio_bps: MIN_COVERAGE_RATIO_BPS,
            provisions: 4_000,
            stress_buffer: 19_000,
            ..base
        },
        CoverageInputs {
            remaining_cover_total: 10_000,
            coverage_ratio_bps: MIN_COVERAGE_RATIO_BPS,
            provisions: 4_000,
            stress_buffer: 19_000,
            ..base
        },
        CoverageInputs {
            remaining_cover_total: MAX,
            provisions: MAX - 1,
            stress_buffer: MAX,
            ..base
        },
        CoverageInputs {
            remaining_cover_total: 5,
            provisions: 9,
            stress_buffer: MAX,
            ..base
        },
        CoverageInputs::default(),
    ];
    for k in 0..300u64 {
        let (brs, cover, c, prov) = (rng.amount(), rng.amount(), rng.bps(), rng.amount());
        // Derived without drawing from `rng`, so the vectors after these
        // stay where they were.
        let stress = match k % 4 {
            0 => 0,
            1 => cover / 7,
            2 => brs ^ prov,
            _ => MAX,
        };
        cases.push(CoverageInputs {
            brs_balance: brs,
            remaining_cover_total: cover,
            coverage_ratio_bps: c,
            provisions: prov,
            stress_buffer: stress,
            ..Default::default()
        });
    }
    Value::Array(cases.iter().map(coverage_case).collect())
}

/// The underwater test and the `request_redeem` size rule (ADR 0029).
fn capital_rule_vectors(rng: &mut Rng) -> Value {
    let mut under: Vec<(u64, u64)> = vec![
        (0, 0),
        (0, 1),
        (1, 1_000_000_000),
        (1, 1_000_000_001),
        (MAX, MAX),
        (0, MAX),
    ];
    for _ in 0..100 {
        let shares = rng.amount();
        let net = match rng.next() % 3 {
            0 => shares / 1_000_000_000,
            1 => (shares / 1_000_000_000).saturating_sub(1),
            _ => rng.amount(),
        };
        under.push((net, shares));
    }
    let name = |e: Option<MutavError>| match e {
        None => Value::Null,
        Some(MutavError::RequestTooSmall) => Value::String("RequestTooSmall".into()),
        Some(MutavError::RequestTooLarge) => Value::String("RequestTooLarge".into()),
        Some(other) => panic!("unexpected {}", other as u32),
    };
    let mut sizes: Vec<(u64, u64, bool, u64, u64)> = vec![
        (0, 0, true, 1_000, 100_000),
        (100_001, 0, true, 1_000, 100_000),
        (1_000, 50_000, false, 1_000, 100_000),
        (500, 0, true, 1_000, 100_000),
        (500, 999, true, 1_000, 100_000),
        (500, 1_000, true, 1_000, 100_000),
        (500, 0, false, 1_000, 100_000),
        (100, 0, true, 1_000, 100_000),
        (99, 0, true, 1_000, 100_000),
        (1, 0, true, 5, 10),
    ];
    for _ in 0..200 {
        let min = 1 + rng.next() % 2_000_000_000;
        let max = min + rng.next() % 200_000_000_000;
        let value = rng.next() % (max + max / 10 + 1);
        let remainder = rng.next() % (2 * min);
        sizes.push((value, remainder, rng.next() % 2 == 0, min, max));
    }
    json!({
        "underwater": under
            .iter()
            .map(|(n, sh)| json!({ "netAssets": s(*n), "sharesOutstanding": s(*sh), "underwater": is_underwater(*n, *sh) }))
            .collect::<Vec<_>>(),
        "redeemSize": sizes
            .iter()
            .map(|(v, r, c, mn, mx)| json!({
                "value": s(*v), "remainder": s(*r), "canonical": c,
                "minRequest": s(*mn), "maxRequest": s(*mx),
                "error": name(redeem_size_error(*v, *r, *c, *mn, *mx)),
            }))
            .collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// PDAs, allowlist, instruction data
// ---------------------------------------------------------------------------

fn pda_vectors(rng: &mut Rng) -> Value {
    let program = mutav::ID;
    let reserve_mint = rng.pubkey();
    let owner = rng.pubkey();
    let id = rng.bytes32();
    // Was the `AgencyExposure` seed input (retired, ADR 0019). Still drawn so
    // the vectors after it do not move.
    let _ = rng.bytes32();
    let invoice = rng.bytes32();
    let notice = rng.bytes32();
    let seq: u64 = 42;
    let pda = |seeds: &[&[u8]]| Pubkey::find_program_address(seeds, &program).0;
    // ADR 0033: one `ReserveConfig` per index; the mint is no longer a seed.
    let reserve_index: u32 = 0;
    let config = pda(&[SEGMENT_SEED, &reserve_index.to_le_bytes()]);
    let c = config.as_ref();
    // The layout record's address inputs (ADR 0036), derived, so no vector
    // after them moves. `id` doubles as the agency id.
    let agency_key = mutav::hashing::agency_key(&id);
    let agency_seq: u32 = 7;
    let guarantee = pda(&[GUARANTEE_SEED, c, &agency_key, &agency_seq.to_le_bytes()]);
    let (product_id, product_version): (u16, u16) = (3, 2);
    json!({
        "programAddress": program.to_string(),
        "inputs": {
            "reserveMint": reserve_mint.to_string(),
            "reserveIndex": reserve_index,
            "owner": owner.to_string(),
            "guaranteeId": hex(&id),
            "invoiceRefHash": hex(&invoice),
            "noticeRefHash": hex(&notice),
            "agencyKey": hex(&agency_key),
            "agencySeq": agency_seq,
            "productId": product_id,
            "productVersion": product_version,
            "seq": s(seq),
            "incomeRefHash": hex(&INCOME_REF_HASH),
        },
        "expected": {
            "protocol": pda(&[PROTOCOL_SEED]).to_string(),
            "config": config.to_string(),
            "state": pda(&[STATE_SEED, c]).to_string(),
            "vaultAuthority": pda(&[AUTHORITY_SEED, c]).to_string(),
            "shareMint": pda(&[SHARE_MINT_SEED, c]).to_string(),
            "reserve": pda(&[RESERVE_SEED, c]).to_string(),
            "pendingDeposits": pda(&[PENDING_DEPOSITS_SEED, c]).to_string(),
            "pendingRedemptions": pda(&[PENDING_REDEMPTIONS_SEED, c]).to_string(),
            "claims": pda(&[CLAIMS_SEED, c]).to_string(),
            "unsolicited": pda(&[UNSOLICITED_SEED, c]).to_string(),
            "lockedShares": pda(&[LOCKED_SHARES_SEED, c]).to_string(),
            "eventAuthority": pda(&[b"__event_authority"]).to_string(),
            "guarantee": guarantee.to_string(),
            "book": pda(&[BOOK_SEED, c, &agency_key]).to_string(),
            "product": pda(&[PRODUCT_SEED, &product_id.to_le_bytes(), &product_version.to_le_bytes()]).to_string(),
            "adjustment": pda(&[ADJUSTMENT_SEED, guarantee.as_ref()]).to_string(),
            "feeReceipt": pda(&[FEE_SEED, c, &invoice]).to_string(),
            "claimFiling": pda(&[FILING_SEED, c, &agency_key, &agency_seq.to_le_bytes(), &notice]).to_string(),
            "depositRequest": pda(&[DEPOSIT_SEED, c, &seq.to_le_bytes()]).to_string(),
            "redeemRequest": pda(&[REDEEM_SEED, c, &seq.to_le_bytes()]).to_string(),
            "incomeReceipt": pda(&[INCOME_SEED, c, &INCOME_REF_HASH]).to_string(),
            // Audit #5 AV-P2-2: the permanent marker of a key ever used as an operator.
            "operatorKey": pda(&[OPERATOR_KEY_SEED, owner.as_ref()]).to_string(),
            // ADR 0017: the vault authority's associated token account for
            // the reserve mint, under the classic SPL Token program.
            "incomeInbox": anchor_spl::associated_token::get_associated_token_address_with_program_id(
                &pda(&[AUTHORITY_SEED, c]),
                &reserve_mint,
                &anchor_spl::token::ID,
            )
            .to_string(),
        },
    })
}

fn allowlist_vectors(rng: &mut Rng) -> Value {
    let owners: Vec<Pubkey> = (0..5).map(|_| rng.pubkey()).collect();
    let leaves: Vec<[u8; 32]> = owners.iter().map(allowlist::leaf).collect();
    let pairs: Vec<Value> = leaves
        .windows(2)
        .map(|w| json!({ "a": hex(&w[0]), "b": hex(&w[1]), "node": hex(&allowlist::node(&w[0], &w[1])) }))
        .collect();
    json!({
        "leaves": owners.iter().zip(&leaves).map(|(o, l)| json!({ "owner": o.to_string(), "leaf": hex(l) })).collect::<Vec<_>>(),
        "nodes": pairs,
    })
}

fn ix(name: &str, args: Value, data: Vec<u8>) -> Value {
    json!({ "name": name, "args": args, "data": hex(&data) })
}

fn instruction_vectors(rng: &mut Rng) -> Value {
    let (operator, pauser) = (rng.pubkey(), rng.pubkey());
    let root = rng.bytes32();
    let invoice = rng.bytes32();
    let notice = rng.bytes32();
    let pix = rng.bytes32();
    let proof = vec![rng.bytes32(), rng.bytes32()];
    let reg = RegisterGuaranteeArgs {
        guarantee_id: rng.bytes32(),
        agency_key: mutav::hashing::agency_key(&rng.bytes32()),
        agency_seq: 7,
        product_id: 1,
        product_version: 1,
        risk_band: 3,
        refs_root: rng.bytes32(),
        covers: [10_500_000_000, 3_500_000_000, 0, 0],
    };
    let caps = CapsInput {
        max_tvl: 100_000_000_000,
        max_cover_per_guarantee: 30_000_000_000,
        max_claim_per_call: 10_000_000_000,
        max_claim_per_period: 20_000_000_000,
        min_request: 1_000_000_000,
        max_request: 30_000_000_000,
        max_nav_move_bps: 10_000,
        stress_buffer: 19_000_000_000,
        max_queue_wait_secs: 0,
        max_reinstate_age: 30 * 86_400,
    };
    let protocol_args = InitializeProtocolArgs {
        admin: rng.pubkey(),
        pauser,
        fee_take_bps: 2_000,
        min_coverage_ratio_bps: 1_000,
        max_cover_adjust_bps_ceiling: 500,
        rent_collector: Pubkey::default(),
    };
    let reserve_args = InitReserveArgs {
        reserve_index: 0,
        jurisdiction: *b"BR",
        operator,
        mutav_capital_wallet: rng.pubkey(),
        coverage_ratio_bps: 10_000,
        caps,
        product_mask: 0,
        risk_band_min: 0,
        risk_band_max: u8::MAX,
        settle_grace_secs: 30 * 86_400,
    };
    let caps_json = json!({
        "maxTvl": s(caps.max_tvl),
        "maxCoverPerGuarantee": s(caps.max_cover_per_guarantee),
        "maxClaimPerCall": s(caps.max_claim_per_call),
        "maxClaimPerPeriod": s(caps.max_claim_per_period),
        "minRequest": s(caps.min_request),
        "maxRequest": s(caps.max_request),
        "maxNavMoveBps": caps.max_nav_move_bps,
        "stressBuffer": s(caps.stress_buffer),
        "maxQueueWaitSecs": s(caps.max_queue_wait_secs as u64),
        "maxReinstateAge": s(caps.max_reinstate_age as u64),
    });
    let nav_bounds = NavBounds {
        min: 990_000_000,
        max: 1_010_000_000,
    };
    let nav_json = json!({ "min": s(nav_bounds.min), "max": s(nav_bounds.max) });
    let params = vec![
        ReserveParam::CoverageRatioBps(1_000),
        ReserveParam::MaxTvl(300_000_000_000),
        ReserveParam::MutavCapitalWallet(operator),
        ReserveParam::MaxReinstateAge(-1),
        ReserveParam::SettleGraceSecs(7 * 86_400),
        ReserveParam::DisabledOps(0b101),
    ];
    let params_json = json!([
        { "__kind": "CoverageRatioBps", "fields": [1_000] },
        { "__kind": "MaxTvl", "fields": [s(300_000_000_000)] },
        { "__kind": "MutavCapitalWallet", "fields": [operator.to_string()] },
        { "__kind": "MaxReinstateAge", "fields": ["-1"] },
        { "__kind": "SettleGraceSecs", "fields": [s(7 * 86_400)] },
        { "__kind": "DisabledOps", "fields": [0b101] },
    ]);
    let protocol_params = vec![
        ProtocolParam::FeeTakeBps(2_500),
        ProtocolParam::MinCoverageRatioBps(2_000),
        ProtocolParam::MaxCoverAdjustBpsCeiling(450),
    ];
    let protocol_params_json = json!([
        { "__kind": "FeeTakeBps", "fields": [2_500] },
        { "__kind": "MinCoverageRatioBps", "fields": [2_000] },
        { "__kind": "MaxCoverAdjustBpsCeiling", "fields": [450] },
    ]);
    let guardians = [rng.pubkey(), Pubkey::default(), rng.pubkey()];
    let hexes = |v: &[[u8; 32]]| v.iter().map(|p| hex(p)).collect::<Vec<_>>();
    Value::Array(vec![
        ix(
            "initializeProtocol",
            json!({ "args": {
                "admin": protocol_args.admin.to_string(),
                "pauser": protocol_args.pauser.to_string(),
                "feeTakeBps": protocol_args.fee_take_bps,
                "minCoverageRatioBps": protocol_args.min_coverage_ratio_bps,
                "maxCoverAdjustBpsCeiling": protocol_args.max_cover_adjust_bps_ceiling,
                "rentCollector": protocol_args.rent_collector.to_string(),
            }}),
            mutav::instruction::InitializeProtocol {
                args: protocol_args.clone(),
            }
            .data(),
        ),
        ix(
            "initReserve",
            json!({ "args": {
                "reserveIndex": reserve_args.reserve_index,
                "jurisdiction": hex(&reserve_args.jurisdiction),
                "operator": reserve_args.operator.to_string(),
                "mutavCapitalWallet": reserve_args.mutav_capital_wallet.to_string(),
                "coverageRatioBps": reserve_args.coverage_ratio_bps,
                "caps": caps_json,
                "productMask": s(reserve_args.product_mask),
                "riskBandMin": reserve_args.risk_band_min,
                "riskBandMax": reserve_args.risk_band_max,
                "settleGraceSecs": s(reserve_args.settle_grace_secs as u64),
            }}),
            mutav::instruction::InitReserve {
                args: reserve_args.clone(),
            }
            .data(),
        ),
        ix(
            "promoteReserve",
            json!({}),
            mutav::instruction::PromoteReserve {}.data(),
        ),
        ix(
            "setReserveConfig",
            json!({ "params": params_json }),
            mutav::instruction::SetReserveConfig { params }.data(),
        ),
        ix(
            "setProtocolConfig",
            json!({ "params": protocol_params_json }),
            mutav::instruction::SetProtocolConfig {
                params: protocol_params,
            }
            .data(),
        ),
        ix(
            "proposeRole",
            json!({ "role": ROLE_PAUSER, "key": pauser.to_string() }),
            mutav::instruction::ProposeRole {
                role: ROLE_PAUSER,
                key: pauser,
            }
            .data(),
        ),
        ix(
            "acceptRole",
            json!({ "role": ROLE_PAUSER }),
            mutav::instruction::AcceptRole { role: ROLE_PAUSER }.data(),
        ),
        ix(
            "proposeOperator",
            json!({ "key": operator.to_string() }),
            mutav::instruction::ProposeOperator { key: operator }.data(),
        ),
        ix(
            "acceptOperator",
            json!({}),
            mutav::instruction::AcceptOperator {}.data(),
        ),
        ix(
            "cancelPendingOperator",
            json!({}),
            mutav::instruction::CancelPendingOperator {}.data(),
        ),
        ix(
            "proposeAdmin",
            json!({ "key": operator.to_string() }),
            mutav::instruction::ProposeAdmin { key: operator }.data(),
        ),
        ix(
            "acceptAdmin",
            json!({}),
            mutav::instruction::AcceptAdmin {}.data(),
        ),
        ix(
            "cancelPending",
            json!({ "role": ROLE_ADMIN }),
            mutav::instruction::CancelPending { role: ROLE_ADMIN }.data(),
        ),
        ix(
            "setGuardians",
            json!({ "guardians": guardians.iter().map(|g| g.to_string()).collect::<Vec<_>>() }),
            mutav::instruction::SetGuardians { guardians }.data(),
        ),
        ix(
            "revokePauser",
            json!({}),
            mutav::instruction::RevokePauser {}.data(),
        ),
        ix(
            "proposeDestination",
            json!({ "kind": DEST_TREASURY }),
            mutav::instruction::ProposeDestination {
                kind: DEST_TREASURY,
            }
            .data(),
        ),
        ix(
            "closeGuarantee",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "reason": CLOSE_VOID,
            }),
            mutav::instruction::CloseGuarantee {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
                reason: CLOSE_VOID,
            }
            .data(),
        ),
        ix(
            "recordLiabilityEnd",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "reason": 1,
                "ts": 1_700_000_000u32,
            }),
            mutav::instruction::RecordLiabilityEnd {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
                reason: 1,
                ts: 1_700_000_000,
            }
            .data(),
        ),
        ix(
            "closeClaimFiling",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
            }),
            mutav::instruction::CloseClaimFiling {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
            }
            .data(),
        ),
        ix(
            "closeGuaranteeAccount",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
            }),
            mutav::instruction::CloseGuaranteeAccount {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
            }
            .data(),
        ),
        ix(
            "withdrawExcessRent",
            json!({}),
            mutav::instruction::WithdrawExcessRent {}.data(),
        ),
        ix(
            "setAllowlistRoot",
            json!({ "root": hex(&root) }),
            mutav::instruction::SetAllowlistRoot { root }.data(),
        ),
        ix(
            "registerGuarantee",
            json!({ "args": {
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "guaranteeId": hex(&reg.guarantee_id),
                "productId": reg.product_id,
                "productVersion": reg.product_version,
                "riskBand": reg.risk_band,
                "refsRoot": hex(&reg.refs_root),
                "covers": reg.covers.iter().map(|c| s(*c)).collect::<Vec<_>>(),
            }}),
            mutav::instruction::RegisterGuarantee { args: reg.clone() }.data(),
        ),
        ix(
            "contributeFees",
            json!({ "invoiceRefHash": hex(&invoice), "amount": s(350_000_000) }),
            mutav::instruction::ContributeFees {
                invoice_ref_hash: invoice,
                amount: 350_000_000,
            }
            .data(),
        ),
        ix(
            "fileClaim",
            json!({ "args": {
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "leg": LEG_DEFAULT,
                "category": CAT_UNPAID_OBLIGATION,
                "amount": s(3_500_000_000),
                "noticeRefHash": hex(&notice),
                "accruedUntilTs": 1_767_225_600u32,
                "requestCompleteTs": 1_768_435_200u32,
                "debtCalcHash": hex(&pix),
            }}),
            mutav::instruction::FileClaim {
                args: mutav::FileClaimArgs {
                    agency_key: reg.agency_key,
                    agency_seq: reg.agency_seq,
                    leg: LEG_DEFAULT,
                    category: CAT_UNPAID_OBLIGATION,
                    amount: 3_500_000_000,
                    notice_ref_hash: notice,
                    accrued_until_ts: 1_767_225_600,
                    request_complete_ts: 1_768_435_200,
                    debt_calc_hash: pix,
                },
            }
            .data(),
        ),
        ix(
            "payClaim",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "noticeRefHash": hex(&notice),
                "expectedAmount": s(MAX),
            }),
            mutav::instruction::PayClaim {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
                notice_ref_hash: notice,
                expected_amount: MAX,
            }
            .data(),
        ),
        ix(
            "settlePayout",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "noticeRefHash": hex(&notice),
                "settlementHash": hex(&pix),
            }),
            mutav::instruction::SettlePayout {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
                notice_ref_hash: notice,
                settlement_hash: pix,
            }
            .data(),
        ),
        ix(
            "requestDeposit",
            json!({
                "assets": s(5_000_000_000),
                "minSharesOut": s(4_950_000_000),
                "eligibility": { "__kind": "Merkle", "proof": hexes(&proof) },
            }),
            mutav::instruction::RequestDeposit {
                assets: 5_000_000_000,
                min_shares_out: 4_950_000_000,
                eligibility: Eligibility::Merkle {
                    proof: proof.clone(),
                },
            }
            .data(),
        ),
        ix(
            "requestRedeem",
            json!({
                "shares": s(1),
                "minAssetsOut": s(0),
                "eligibility": { "__kind": "Merkle", "proof": Vec::<String>::new() },
            }),
            mutav::instruction::RequestRedeem {
                shares: 1,
                min_assets_out: 0,
                eligibility: Eligibility::Merkle { proof: vec![] },
            }
            .data(),
        ),
        ix(
            "fulfilDeposits",
            json!({ "count": 8, "navBounds": nav_json.clone() }),
            mutav::instruction::FulfilDeposits {
                count: 8,
                nav_bounds,
            }
            .data(),
        ),
        ix(
            "fulfilRedeems",
            json!({ "count": 3, "maxAssets": s(MAX), "navBounds": nav_json.clone() }),
            mutav::instruction::FulfilRedeems {
                count: 3,
                max_assets: MAX,
                nav_bounds,
            }
            .data(),
        ),
        ix(
            "advanceQueueHead",
            json!({ "queue": QUEUE_REDEEM, "max": 255 }),
            mutav::instruction::AdvanceQueueHead {
                queue: QUEUE_REDEEM,
                max: 255,
            }
            .data(),
        ),
        ix("refresh", json!({}), mutav::instruction::Refresh {}.data()),
        ix("pause", json!({}), mutav::instruction::Pause {}.data()),
        ix(
            "clearFulfilHalt",
            json!({ "navBounds": nav_json }),
            mutav::instruction::ClearFulfilHalt { nav_bounds }.data(),
        ),
        ix(
            "sweepIncome",
            json!({
                "incomeRefHash": hex(&INCOME_REF_HASH),
                "period": 202_610,
                "amount": s(1_234_567_890),
            }),
            mutav::instruction::SweepIncome {
                income_ref_hash: INCOME_REF_HASH,
                period: 202_610,
                amount: 1_234_567_890,
            }
            .data(),
        ),
        // ADR 0036 decision 15c: appended, fixed roots, so nothing above moves.
        ix(
            "amendRefs",
            json!({
                "agencyKey": hex(&reg.agency_key),
                "agencySeq": reg.agency_seq,
                "expectedRefsRoot": hex(&[0x15; 32]),
                "newRefsRoot": hex(&[0x16; 32]),
                "reason": AMEND_BENEFICIARY_CHANGE,
            }),
            mutav::instruction::AmendRefs {
                agency_key: reg.agency_key,
                agency_seq: reg.agency_seq,
                expected_refs_root: [0x15; 32],
                new_refs_root: [0x16; 32],
                reason: AMEND_BENEFICIARY_CHANGE,
            }
            .data(),
        ),
    ])
}

// ---------------------------------------------------------------------------
// The document layer (ADR 0036 decision 15)
// ---------------------------------------------------------------------------

/// Leaf format v1 (15b): trees of 1 to 7 documents given out of order, each
/// with its root and every document's proof; and the 15e attestation data
/// and envelope commitment.
fn document_vectors(rng: &mut Rng) -> Value {
    use mutav_tests::helpers::refs::*;
    let trees: Vec<Value> = [1usize, 2, 3, 4, 5, 7]
        .iter()
        .map(|&n| {
            let docs: Vec<(u8, u16, [u8; 32], [u8; 32])> = (0..n)
                .rev()
                .map(|i| {
                    // Two revisions of doc_type 1 in the larger trees.
                    let doc_type = (i % 4) as u8 + 1;
                    let revision = (i / 4) as u16 * 0x0102 + (rng.next() % 3) as u16;
                    let doc = rng.bytes32();
                    (doc_type, revision, rng.bytes32(), sha256(&doc))
                })
                .collect();
            let entries: Vec<RefEntry> = docs
                .iter()
                .map(|(t, r, salt, h)| RefEntry {
                    doc_type: *t,
                    revision: *r,
                    leaf: ref_leaf(*t, *r, salt, h),
                })
                .collect();
            let root = refs_root(&entries);
            json!({
                "docs": docs.iter().zip(&entries).map(|((t, r, salt, h), e)| json!({
                    "docType": t, "revision": r, "salt": hex(salt), "docHash": hex(h),
                    "leaf": hex(&e.leaf),
                    "proof": ref_proof(&entries, *t, *r).iter().map(|p| hex(p)).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "root": hex(&root),
            })
        })
        .collect();
    let attestations: Vec<Value> = (0..4)
        .map(|i| {
            let (salt, evidence) = (rng.bytes32(), rng.bytes32());
            let a = ContractSignatureV1 {
                ref_leaf: rng.bytes32(),
                reserve: Pubkey::new_from_array(rng.bytes32()),
                agency_key: rng.bytes32()[..16].try_into().unwrap(),
                agency_seq: rng.next() as u32,
                doc_type: 2,
                revision: i as u16,
                signer_roles: [0b1111, 0b0001, 0b1010, 0b1101][i],
                signed_at: [1_765_000_000, 0, -1, i64::MAX][i],
                method: (i % 3) as u8 + 1,
                envelope_commitment: envelope_commitment(&salt, &evidence),
            };
            json!({
                "envelopeSalt": hex(&salt), "evidenceHash": hex(&evidence),
                "data": {
                    "refLeaf": hex(&a.ref_leaf), "reserve": a.reserve.to_string(),
                    "agencyKey": hex(&a.agency_key), "agencySeq": a.agency_seq,
                    "docType": a.doc_type, "revision": a.revision,
                    "signerRoles": a.signer_roles, "signedAt": a.signed_at.to_string(),
                    "method": a.method, "envelopeCommitment": hex(&a.envelope_commitment),
                },
                "encoded": hex(&a.encode()),
            })
        })
        .collect();
    json!({ "refTrees": trees, "contractSignature": attestations })
}

// ---------------------------------------------------------------------------
// Record hashes (layout pass, ADR 0036 decision 2 and 9)
// ---------------------------------------------------------------------------

/// `agency_key`, `state_hash`, `filing_hash` and the closed-history fold over
/// random inputs. `record` is the account data after the discriminator.
fn record_hash_vectors(rng: &mut Rng) -> Value {
    let key16 = |rng: &mut Rng| -> [u8; 16] { rng.bytes32()[..16].try_into().unwrap() };
    let agency_key: Vec<Value> = (0..8)
        .map(|_| {
            let id = rng.bytes32();
            json!({ "agencyId": hex(&id), "agencyDigest": hex(&hashing::agency_key(&id)) })
        })
        .collect();
    let state_hash: Vec<Value> = (0..8)
        .map(|_| {
            let reserve = rng.pubkey();
            let k = key16(rng);
            let seq = rng.next() as u32;
            let mut record = [0u8; hashing::GUARANTEE_RECORD_LEN];
            for chunk in record.chunks_mut(32) {
                chunk.copy_from_slice(&rng.bytes32()[..chunk.len()]);
            }
            json!({
                "reserve": reserve.to_string(), "agencyDigest": hex(&k), "agencySeq": seq,
                "record": hex(&record),
                "hash": hex(&hashing::state_hash(&reserve, &k, seq, &record)),
            })
        })
        .collect();
    let filing_hash: Vec<Value> = (0..8)
        .map(|_| {
            let reserve = rng.pubkey();
            let k = key16(rng);
            let seq = rng.next() as u32;
            let notice = rng.bytes32();
            let mut record = [0u8; hashing::FILING_RECORD_LEN];
            for chunk in record.chunks_mut(32) {
                chunk.copy_from_slice(&rng.bytes32()[..chunk.len()]);
            }
            json!({
                "reserve": reserve.to_string(), "agencyDigest": hex(&k), "agencySeq": seq,
                "noticeRefHash": hex(&notice), "record": hex(&record),
                "hash": hex(&hashing::filing_hash(&reserve, &k, seq, &notice, &record)),
            })
        })
        .collect();
    // A chain of folds from the zero root, as `VaultState` starts.
    let mut root = [0u8; 32];
    let history: Vec<Value> = (0..8)
        .map(|_| {
            let account = rng.pubkey();
            let final_state_hash = rng.bytes32();
            let next = hashing::fold_history(&root, &account, &final_state_hash);
            let v = json!({
                "root": hex(&root), "account": account.to_string(),
                "finalStateHash": hex(&final_state_hash), "next": hex(&next),
            });
            root = next;
            v
        })
        .collect();
    // A chain of event folds from the zero hash, as `VaultState` starts
    // (decision 14b); `data` is the event's self-CPI instruction data.
    let mut prev = [0u8; 32];
    let events: Vec<Value> = (1..=8u64)
        .map(|event_seq| {
            let len = (rng.next() % 300) as usize;
            let data: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            let next = hashing::fold_event(&prev, event_seq, &data);
            let v = json!({
                "prev": hex(&prev), "eventSeq": s(event_seq), "data": hex(&data), "next": hex(&next),
            });
            prev = next;
            v
        })
        .collect();
    json!({
        "agencyDigest": agency_key,
        "stateHash": state_hash,
        "filingHash": filing_hash,
        "history": history,
        "events": events,
    })
}

// ---------------------------------------------------------------------------
// Rules: fixed inputs, no generator, so adding them moved no other vector
// ---------------------------------------------------------------------------

fn zeroed<T: AnchorDeserialize + Space>() -> T {
    T::deserialize(&mut vec![0u8; T::INIT_SPACE].as_slice()).unwrap()
}

fn borsh_hex<T: AnchorSerialize>(x: &T) -> String {
    let mut v = Vec::new();
    x.serialize(&mut v).unwrap();
    hex(&v)
}

fn account_hex<T: AccountSerialize>(x: &T) -> String {
    let mut v = Vec::new();
    x.try_serialize(&mut v).unwrap();
    hex(&v)
}

fn rule_vectors() -> Value {
    // `pricing::published_nav`: zero shares fail closed (`NoSharesOutstanding`).
    let navs: [(u64, u64); 9] = [
        (0, 0),
        (1_000, 0),
        (0, 1_000),
        (1, 1_000_000_000_000),
        (1_000, 1_000),
        (3, 7),
        (2_000_000_000, 1_000_000_000),
        (MAX, 1),
        (MAX, MAX),
    ];

    // `VaultState::roll_claim_window` then `claim_window_paid`, as `pay_claim`
    // reads the window at `now`.
    let anchor = 20_000i64;
    let mut buckets = [0u64; CLAIM_WINDOW_DAYS];
    for (i, b) in buckets.iter_mut().enumerate() {
        *b = (i as u64 + 1) * 1_000;
    }
    let day = |d: i64| d * SECONDS_PER_DAY;
    let nows = [
        day(anchor - 10),
        day(anchor),
        day(anchor) + SECONDS_PER_DAY - 1,
        day(anchor + 1),
        day(anchor + 10),
        day(anchor + 30),
        day(anchor + 31),
        day(anchor + 100),
    ];
    let windows: Vec<Value> = nows
        .iter()
        .map(|&now| {
            let mut st: VaultState = zeroed();
            st.claim_day_buckets = buckets;
            st.claim_day_anchor = anchor;
            st.roll_claim_window(now.div_euclid(SECONDS_PER_DAY));
            json!({ "now": now.to_string(), "paid": st.claim_window_paid().to_string() })
        })
        .collect();

    // `contribute_fees`: take = amount × fee_take_bps / 10_000, rounded down.
    let mut takes = Vec::new();
    for amount in [0u64, 1, 9_999, 10_000, 123_456_789, MAX] {
        for bps in [0u16, 1, 2_500, MAX_FEE_TAKE_BPS] {
            let take = mul_div(amount, bps as u64, BPS_DENOMINATOR as u64, Rounding::Down).unwrap();
            takes.push(json!({
                "amount": s(amount), "takeBps": bps, "take": s(take), "net": s(amount - take),
            }));
        }
    }

    // `sweep_income`: a `YYYYMM` month.
    let periods: Vec<Value> = [
        0u32,
        200_000,
        200_001,
        200_012,
        200_013,
        202_600,
        202_610,
        202_612,
        202_613,
        999_912,
        999_913,
        1_000_001,
        u32::MAX,
    ]
    .iter()
    .map(|&p| json!({ "period": p, "valid": is_valid_period(p) }))
    .collect();

    // `ReserveParam::loosens` / `ProtocolParam::loosens`: one tightening (or
    // no-op) and one loosening value per param, against a fixed config.
    let mut c: ReserveConfig = zeroed();
    c.coverage_ratio_bps = 5_000;
    c.feature_flags = 1;
    c.mutav_capital_wallet = Pubkey::new_from_array([7; 32]);
    c.caps.max_tvl = 1_000;
    c.caps.max_cover_per_guarantee = 2_000;
    c.caps.max_claim_per_call = 300;
    c.caps.max_claim_per_period = 400;
    c.caps.min_request = 50;
    c.caps.max_request = 600;
    c.caps.max_nav_move_bps = 100;
    c.caps.stress_buffer = 70;
    c.caps.max_queue_wait_secs = 86_400;
    c.caps.max_reinstate_age = 3_600;
    c.caps.max_cover_adjust_bps = 450;
    c.caps.max_new_cover_per_period = 900;
    c.max_cover_adjust_until = 1_000;
    c.product_mask = 0b0110;
    c.risk_band_min = 2;
    c.risk_band_max = 200;
    c.close_delay_secs = 60;
    c.settle_grace_secs = 120;
    c.disabled_ops = DISABLED_OP_DEPOSITS;
    c.max_held_bps = 2_000;
    c.max_value_age_secs = 3_600;
    use ReserveParam as R;
    let reserve_params = [
        R::CoverageRatioBps(5_001),
        R::CoverageRatioBps(4_999),
        R::FeatureFlags(1),
        R::FeatureFlags(3),
        R::MutavCapitalWallet(Pubkey::new_from_array([7; 32])),
        R::MutavCapitalWallet(Pubkey::new_from_array([8; 32])),
        R::MaxTvl(999),
        R::MaxTvl(1_001),
        R::MaxCoverPerGuarantee(1_999),
        R::MaxCoverPerGuarantee(2_001),
        R::MaxClaimPerCall(299),
        R::MaxClaimPerCall(301),
        R::MaxClaimPerPeriod(399),
        R::MaxClaimPerPeriod(401),
        R::MinRequest(51),
        R::MinRequest(49),
        R::MaxRequest(599),
        R::MaxRequest(601),
        R::MaxNavMoveBps(99),
        R::MaxNavMoveBps(101),
        R::StressBuffer(71),
        R::StressBuffer(69),
        R::MaxQueueWaitSecs(86_400),
        R::MaxQueueWaitSecs(86_401),
        R::MaxReinstateAge(3_600),
        R::MaxReinstateAge(-1),
        R::MaxCoverAdjustBps(449),
        R::MaxCoverAdjustBps(451),
        R::MaxCoverAdjustUntil(999),
        R::MaxCoverAdjustUntil(1_001),
        R::ProductMask(0b0010),
        R::ProductMask(0b1000),
        R::RiskBandMin(3),
        R::RiskBandMin(1),
        R::RiskBandMax(199),
        R::RiskBandMax(201),
        R::CloseDelaySecs(60),
        R::CloseDelaySecs(61),
        R::SettleGraceSecs(120),
        R::SettleGraceSecs(0),
        R::DisabledOps(DISABLED_OP_DEPOSITS | DISABLED_OP_RECLAIM),
        R::DisabledOps(0),
        R::DisabledOps(DISABLED_OP_DEPOSITS | DISABLED_OP_REDEEMS),
        R::MaxNewCoverPerPeriod(800),
        R::MaxNewCoverPerPeriod(901),
        R::MaxNewCoverPerPeriod(0),
        R::MaxOpenProvisions(0),
        R::MaxOpenProvisions(5),
        R::MaxHeldBps(1_999),
        R::MaxHeldBps(2_001),
        R::MaxValueAgeSecs(3_599),
        R::MaxValueAgeSecs(3_601),
    ];
    let mut p: ProtocolConfig = zeroed();
    p.fee_take_bps = 2_000;
    p.min_coverage_ratio_bps = 1_000;
    p.max_cover_adjust_bps_ceiling = 5_000;
    p.config_delay_secs = 172_800;
    let protocol_params = [
        ProtocolParam::FeeTakeBps(1_999),
        ProtocolParam::FeeTakeBps(2_001),
        ProtocolParam::MinCoverageRatioBps(1_001),
        ProtocolParam::MinCoverageRatioBps(999),
        ProtocolParam::MaxCoverAdjustBpsCeiling(4_999),
        ProtocolParam::MaxCoverAdjustBpsCeiling(5_001),
        ProtocolParam::ConfigDelaySecs(172_801),
        ProtocolParam::ConfigDelaySecs(172_799),
    ];

    json!({
        "publishedNav": navs
            .iter()
            .map(|&(n, sh)| json!({ "netAssets": s(n), "sharesOutstanding": s(sh), "nav": res(published_nav(n, sh)) }))
            .collect::<Vec<_>>(),
        "claimWindow": {
            "anchor": anchor.to_string(),
            "buckets": buckets.iter().map(|b| s(*b)).collect::<Vec<_>>(),
            "cases": windows,
        },
        "takeSplit": takes,
        "incomePeriods": periods,
        "reserveLoosens": {
            "config": account_hex(&c),
            "cases": reserve_params
                .iter()
                .map(|x| json!({ "param": borsh_hex(x), "loosens": x.loosens(&c) }))
                .collect::<Vec<_>>(),
        },
        "protocolLoosens": {
            "config": account_hex(&p),
            "cases": protocol_params
                .iter()
                .map(|x| json!({ "param": borsh_hex(x), "loosens": x.loosens(&p) }))
                .collect::<Vec<_>>(),
        },
    })
}

fn build() -> Value {
    let mut rng = Rng(0x4d55_5441_565f_5631); // "MUTAV_V1"
    json!({
        "_comment": "Generated by tests/tests/client_vectors.rs (MUTAV_WRITE_VECTORS=1). Do not edit by hand.",
        "constants": {
            "navScale": s(NAV_SCALE),
            "virtualOffset": s(VIRTUAL_OFFSET),
            "bpsDenominator": BPS_DENOMINATOR,
            "minCoverageRatioBps": MIN_COVERAGE_RATIO_BPS,
            "instantExit": s(INSTANT_EXIT),
            "modeNormal": MODE_NORMAL,
            "modeUnderCovered": MODE_UNDER_COVERED,
            "maxAllowlistProofLen": MAX_ALLOWLIST_PROOF_LEN,
            "maxFulfilBatch": MAX_FULFIL_BATCH,
            "subMinimumExitFloorDivisor": s(SUB_MINIMUM_EXIT_FLOOR_DIVISOR),
        },
        "mulDiv": mul_div_vectors(&mut rng),
        "conversion": conversion_vectors(&mut rng),
        "coverage": coverage_vectors(&mut rng),
        "pdas": pda_vectors(&mut rng),
        "allowlist": allowlist_vectors(&mut rng),
        "instructions": instruction_vectors(&mut rng),
        // Own seed, after the others, so the vectors above do not move.
        "capitalRules": capital_rule_vectors(&mut Rng(0x4558_4954_5f52_554c)),
        // Layout pass (ADR 0036): own seed, so nothing above moves.
        "records": record_hash_vectors(&mut Rng(0x5245_434f_5244_5331)),
        // ADR 0036 decision 15: own seed.
        "documents": document_vectors(&mut Rng(0x444f_4353_5f56_3135)),
        // Audit 2026-12-14: fixed inputs, no generator.
        "rules": rule_vectors(),
        // ADR 0041, ADR 0043: fixed inputs, no generator.
        "seam": seam_vectors(),
    })
}

#[test]
fn client_vectors_match_the_program() {
    let built = build();
    let path = fixture_path();
    if std::env::var_os("MUTAV_WRITE_VECTORS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&built).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read {}: {e}; run MUTAV_WRITE_VECTORS=1 cargo test -p mutav-tests --test client_vectors",
            path.display()
        )
    });
    let committed: Value = serde_json::from_str(&text).unwrap();
    assert!(
        committed == built,
        "tests/fixtures/client/vectors.json is stale; regenerate with MUTAV_WRITE_VECTORS=1 and re-run the client tests"
    );
}

/// The allowlist trees the TypeScript builder produced
/// (`tests/fixtures/client/allowlist-proofs.json`, written by
/// `bun scripts/devnet/allowlist.ts --write-fixture` and reproduced by the
/// client tests) verify under the program's own `allowlist::verify`.
#[test]
fn client_built_allowlist_proofs_verify_in_the_program() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/client/allowlist-proofs.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let unhex = |h: &str| -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    };
    let trees = v["trees"].as_array().unwrap();
    assert_eq!(trees.len(), 5);
    for tree in trees {
        let root = unhex(tree["root"].as_str().unwrap());
        for entry in tree["proofs"].as_array().unwrap() {
            let owner: Pubkey = entry["owner"].as_str().unwrap().parse().unwrap();
            let proof: Vec<[u8; 32]> = entry["proof"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| unhex(p.as_str().unwrap()))
                .collect();
            assert!(
                allowlist::verify(&root, &owner, &proof),
                "proof for {owner} does not verify"
            );
            // A proof never verifies for another owner.
            assert!(!allowlist::verify(&root, &Pubkey::new_unique(), &proof));
        }
    }
}
