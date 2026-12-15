//! The registry of rounding sites (spec §4 Conventions: "explicit rounding,
//! always in the reserve's favour"; round-2 plan item B1).
//!
//! Every division, remainder or explicit rounding in the program's non-test
//! code (every `#[cfg(test)]` item is skipped) is listed in [`REGISTRY`] with its direction and the test that checks
//! it against an oracle. The scan reads the program sources and fails if a
//! site appears, moves to another function or disappears without the
//! registry changing too, so "rounding favours the reserve" stays a claim
//! about a known, complete list.
//!
//! Why a source scan: the sites are spread over pure helpers and handlers,
//! and the compiler gives no hook for "every `/`". Keying by (file, function,
//! token) instead of line numbers keeps the registry stable under unrelated
//! edits, and the scan is plain string handling with no extra dependency.

use std::{collections::BTreeMap, fs, path::Path};

/// `(file under programs/mutav/src, enclosing fn, token, count, oracle test)`.
///
/// The direction of each site is stated in its comment. `oracle` names a
/// test (`fn <oracle>`) in the program or the tests crate that checks the
/// site against an exact (u128 or rational) oracle; the scan checks it
/// exists.
const REGISTRY: &[(&str, &str, &str, usize, &str)] = &[
    // The helper itself: floor, or ceiling when the remainder is non-zero.
    (
        "math.rs",
        "mul_div_u128",
        "/",
        1,
        "mul_div_brackets_the_exact_quotient",
    ),
    (
        "math.rs",
        "mul_div_u128",
        "%",
        1,
        "mul_div_brackets_the_exact_quotient",
    ),
    (
        "math.rs",
        "mul_div_u128",
        "Rounding::Down",
        1,
        "mul_div_brackets_the_exact_quotient",
    ),
    (
        "math.rs",
        "mul_div_u128",
        "Rounding::Up",
        2,
        "mul_div_brackets_the_exact_quotient",
    ),
    (
        "math.rs",
        "mul_div",
        "mul_div_u128",
        1,
        "mul_div_brackets_the_exact_quotient",
    ),
    // Deposit: shares minted, down.
    (
        "math.rs",
        "shares_for",
        "mul_div_u128",
        1,
        "conversions_round_in_the_reserves_favour",
    ),
    (
        "math.rs",
        "shares_for",
        "Rounding::Down",
        1,
        "conversions_round_in_the_reserves_favour",
    ),
    // Redemption: assets paid, down (see `redemption_overpay_is_sub_unit`
    // for the virtual-offset bias below NAV 1).
    (
        "math.rs",
        "assets_for",
        "mul_div_u128",
        1,
        "conversions_round_in_the_reserves_favour",
    ),
    (
        "math.rs",
        "assets_for",
        "Rounding::Down",
        1,
        "conversions_round_in_the_reserves_favour",
    ),
    // The recorded conversion NAV, down.
    (
        "math.rs",
        "conversion_nav",
        "mul_div_u128",
        1,
        "conversion_nav_is_the_floor_of_the_conversion_price",
    ),
    (
        "math.rs",
        "conversion_nav",
        "Rounding::Down",
        1,
        "conversion_nav_is_the_floor_of_the_conversion_price",
    ),
    // A size threshold, not an amount moved: the sub-minimum exit floor
    // `min_request / 10`, down (ADR 0029).
    (
        "math.rs",
        "redeem_size_error",
        "/",
        1,
        "the_redeem_size_rule",
    ),
    // `coverage_required` ratio term, up.
    (
        "coverage.rs",
        "coverage_required",
        "mul_div",
        1,
        "free_capital_is_surplus",
    ),
    (
        "coverage.rs",
        "coverage_required",
        "Rounding::Up",
        1,
        "free_capital_is_surplus",
    ),
    // Published NAV per share, down.
    (
        "coverage.rs",
        "nav_per_share",
        "mul_div",
        1,
        "nav_per_share_is_the_floor",
    ),
    (
        "coverage.rs",
        "nav_per_share",
        "Rounding::Down",
        1,
        "nav_per_share_is_the_floor",
    ),
    // A markdown or a haircut on a slot's value, down (ADR 0041): the
    // reserve never counts more than the cut leaves.
    (
        "coverage.rs",
        "after_cut",
        "/",
        1,
        "a_cut_and_the_floor_match_an_exact_oracle",
    ),
    // The cap's limit on a slot's counted value, down (ADR 0043).
    (
        "coverage.rs",
        "counted_par",
        "mul_div_u128",
        1,
        "the_counted_value_is_within_its_cap",
    ),
    (
        "coverage.rs",
        "counted_par",
        "Rounding::Down",
        1,
        "the_counted_value_is_within_its_cap",
    ),
    // The settlement floor's share term, up (ADR 0041 d5): the reserve
    // never keeps less than the share.
    (
        "coverage.rs",
        "settlement_floor",
        "div_ceil",
        1,
        "a_cut_and_the_floor_match_an_exact_oracle",
    ),
    // NAV-move guard inflow counter, up (a fall is never understated).
    (
        "pricing.rs",
        "inflow_nav",
        "mul_div_u128",
        1,
        "inflow_nav_is_the_ceiling",
    ),
    (
        "pricing.rs",
        "inflow_nav",
        "Rounding::Up",
        1,
        "inflow_nav_is_the_ceiling",
    ),
    // Fee take to the treasury, down: the rest goes to the reserve.
    (
        "instructions/operator/contribute_fees.rs",
        "handle_contribute_fees",
        "mul_div",
        1,
        "fee_take_is_the_floor",
    ),
    (
        "instructions/operator/contribute_fees.rs",
        "handle_contribute_fees",
        "Rounding::Down",
        1,
        "fee_take_is_the_floor",
    ),
    // Not amounts: calendar and index arithmetic, listed so the scan stays
    // exhaustive. The UTC day of a payment, floor (ADR 0019).
    (
        "instructions/operator/pay_claim.rs",
        "handle_pay_claim",
        "div_euclid",
        1,
        "pay_claim_per_period_cap_over_31_sliding_days",
    ),
    // The UTC day of a registration and of a finalized cover increase,
    // floor: the new-cover ring's day (ADR 0038 d2).
    (
        "instructions/operator/register_guarantee.rs",
        "handle_register_guarantee",
        "div_euclid",
        1,
        "the_new_cover_budget_bounds_registrations_over_31_days",
    ),
    (
        "instructions/operator/adjust_cover.rs",
        "handle_finalize_cover_adjustment",
        "div_euclid",
        1,
        "a_finalize_counts_the_increase",
    ),
    // The UTC day a liability end is recorded, floor: the claims tail starts
    // the day after (audit #5 L-P1-1).
    (
        "instructions/operator/record_liability_end.rs",
        "handle_record_liability_end",
        "/",
        1,
        "a_backdated_end_cannot_skip_the_claims_tail",
    ),
    // The 31-day ring index of the claim window and the new-cover window.
    (
        "state/state.rs",
        "claim_bucket_mut",
        "rem_euclid",
        1,
        "the_ring_matches_a_naive_oracle",
    ),
    (
        "state/state.rs",
        "roll_ring",
        "rem_euclid",
        1,
        "the_ring_matches_a_naive_oracle",
    ),
    (
        "state/state.rs",
        "charge_new_cover",
        "rem_euclid",
        1,
        "the_new_cover_budget_bounds_registrations_over_31_days",
    ),
    // New cover booked in whole reserve-mint units, up: the window never
    // understates the cover added (ADR 0038 d2).
    (
        "state/state.rs",
        "charge_new_cover",
        "div_ceil",
        1,
        "whole_units_round_up_so_the_window_never_exceeds_the_cap",
    ),
    // NAV-move guard credit of a surplus-share burn, `nav × b / (S − b)`,
    // up (a fall is never understated; ADR 0024 §3).
    (
        "instructions/admin/unsolicited.rs",
        "handle_return_unsolicited",
        "mul_div",
        1,
        "burning_surplus_shares_raises_nav_for_every_holder",
    ),
    (
        "instructions/admin/unsolicited.rs",
        "handle_return_unsolicited",
        "Rounding::Up",
        1,
        "burning_surplus_shares_raises_nav_for_every_holder",
    ),
    // The month of a `YYYYMM` statement period, a validation.
    (
        "instructions/operator/sweep_income.rs",
        "is_valid_period",
        "%",
        1,
        "periods_are_yyyymm",
    ),
    // The most a cover adjustment may raise to, floor: the reserve is never
    // asked to cover more than the cap allows (ADR 0032).
    (
        "instructions/operator/adjust_cover.rs",
        "max_adjusted_cover",
        "/",
        1,
        "max_adjusted_cover_is_the_floor",
    ),
    // The anniversary index and the offset inside its year, floor (ADR 0032).
    (
        "instructions/operator/adjust_cover.rs",
        "in_new_window",
        "/",
        2,
        "in_new_window_matches_enumeration",
    ),
    (
        "instructions/operator/adjust_cover.rs",
        "in_new_window",
        "%",
        1,
        "in_new_window_matches_enumeration",
    ),
];

const TOKENS: &[&str] = &[
    "Rounding::Up",
    "Rounding::Down",
    "mul_div_u128",
    "mul_div",
    "div_ceil",
    "div_floor",
    "div_euclid",
    "rem_euclid",
    "checked_div",
    "checked_rem",
    "saturating_div",
    "wrapping_div",
    "/",
    "%",
];

fn src_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../programs/mutav/src")
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The line without its `//` comment and with string literals emptied.
fn code_of(line: &str) -> String {
    let mut out = String::new();
    let mut in_str = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (in_str, c) {
            (true, '\\') => {
                chars.next();
            }
            (true, '"') => {
                in_str = false;
                out.push('"');
            }
            (true, _) => {}
            (false, '"') => {
                in_str = true;
                out.push('"');
            }
            (false, '/') if chars.peek() == Some(&'/') => break,
            (false, _) => out.push(c),
        }
    }
    out
}

/// The name of the fn declared on this line, if any.
fn fn_name(code: &str) -> Option<String> {
    let i = code.find("fn ")?;
    if i > 0 && !code[..i].ends_with(' ') {
        return None;
    }
    let name: String = code[i + 3..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Counts every token occurrence in `code`, longest token first, so
/// `mul_div_u128` is not also counted as `mul_div`. A token directly after
/// `fn ` is the definition, not a site.
fn tokens_in(code: &str, out: &mut Vec<&'static str>) {
    let mut rest = code.to_string();
    for t in TOKENS {
        let mut i = 0;
        while let Some(j) = rest[i..].find(t) {
            let at = i + j;
            let end = at + t.len();
            let ident = t.chars().all(|c| c.is_alphanumeric() || c == '_');
            let next = rest[end..].chars().next();
            let boundary = !ident || !next.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if boundary && !rest[..at].ends_with("fn ") {
                out.push(t);
            }
            // Blank it out so shorter tokens do not match inside it.
            rest.replace_range(at..end, &" ".repeat(t.len()));
            i = end;
        }
    }
}

fn scan() -> BTreeMap<(String, String, &'static str), usize> {
    let root = src_dir();
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let mut sites = BTreeMap::new();
    for p in files {
        let rel = p
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&p).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let mut current = String::from("<module>");
        let mut in_use = false;
        // Brace depth of a skipped `#[cfg(test)]` item, while inside it.
        let mut skip: Option<i32> = None;
        for line in &lines {
            let code = code_of(line);
            if let Some(d) = skip.as_mut() {
                // Skip the test-only item (`mod tests`, a test macro) by its
                // braces, or up to `;` if it has none, so the production
                // code after it is still scanned.
                let opened = *d > 0 || code.contains('{');
                *d += code.matches('{').count() as i32 - code.matches('}').count() as i32;
                if (opened && *d <= 0) || (!opened && code.contains(';')) {
                    skip = None;
                }
                continue;
            }
            if line.trim_start().starts_with("#[cfg(test)]") {
                skip = Some(0);
                continue;
            }
            // Imports (one line or a block up to `;`) name helpers; the
            // calls are the sites.
            let t = code.trim_start();
            if in_use || t.starts_with("use ") || t.starts_with("pub use ") {
                in_use = !code.contains(';');
                continue;
            }
            if let Some(name) = fn_name(&code) {
                current = name;
            }
            let mut found = Vec::new();
            tokens_in(&code, &mut found);
            for t in found {
                *sites.entry((rel.clone(), current.clone(), t)).or_insert(0) += 1;
            }
        }
    }
    sites
}

#[test]
fn every_rounding_site_is_registered() {
    let found = scan();
    let registered: BTreeMap<_, _> = REGISTRY
        .iter()
        .map(|(f, func, t, n, _)| ((f.to_string(), func.to_string(), *t), *n))
        .collect();
    let show = |m: &BTreeMap<(String, String, &str), usize>| {
        m.iter()
            .map(|((f, func, t), n)| format!("  ({f:?}, {func:?}, {t:?}, {n})"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        found,
        registered,
        "rounding sites changed: register each new site with its direction and an \
         oracle test (spec §4).\nfound:\n{}\nregistered:\n{}",
        show(&found),
        show(&registered)
    );
}

#[test]
fn every_registered_site_names_an_existing_oracle_test() {
    let mut files = Vec::new();
    rust_files(&src_dir(), &mut files);
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"),
        &mut files,
    );
    let all: String = files
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect();
    for (file, func, _, _, oracle) in REGISTRY {
        assert!(
            all.contains(&format!("fn {oracle}(")),
            "{file}::{func}: oracle test `{oracle}` not found"
        );
    }
}

#[test]
fn the_scanner_sees_what_it_should() {
    let mut t = Vec::new();
    tokens_in(&code_of(r#"let x = a / b % c; // d / e"#), &mut t);
    assert_eq!(t, ["/", "%"]);
    let mut t = Vec::new();
    tokens_in(
        &code_of(r#"msg!("a/b"); mul_div_u128(a, b, c, Rounding::Up)"#),
        &mut t,
    );
    assert_eq!(t, ["Rounding::Up", "mul_div_u128"]);
    let mut t = Vec::new();
    tokens_in(&code_of("pub fn mul_div(a: u64) { x.div_ceil(2) }"), &mut t);
    assert_eq!(t, ["div_ceil"]);
    assert_eq!(
        fn_name("pub fn assets_for(shares: u64)"),
        Some("assets_for".into())
    );
    assert_eq!(fn_name("let f = |x| x;"), None);
}
