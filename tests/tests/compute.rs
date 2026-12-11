//! Compute units measured in LiteSVM (not the plan's Mollusk benchmark,
//! which is skipped for the hackathon build; see `MAX_FULFIL_BATCH`).
//! A guard against regressions only: a Squads vault transaction adds its own
//! overhead on top of these figures.
//!
//! `compute_unit_table` prints every instruction's cost and the worst cases
//! the off-chain composers size their `SetComputeUnitLimit` from
//! (docs/technical-resources/compute-units.md):
//!
//! ```text
//! cargo test -p mutav-tests --test compute -- --nocapture
//! ```
//!
//! `squads_execute_overhead` runs the same calls inside a Squads v4
//! `vault_transaction_execute`. It needs the Squads v4 program binary, which
//! this repo does not vendor, so it is ignored by default:
//!
//! ```text
//! solana program dump -u m SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf /tmp/squads_v4.so
//! SQUADS_V4_SO=/tmp/squads_v4.so cargo test -p mutav-tests --test compute -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;

use anchor_lang::{
    prelude::{pubkey, AccountMeta, Pubkey},
    solana_program::instruction::Instruction,
    AnchorSerialize, InstructionData, ToAccountMetas,
};
use litesvm::types::TransactionMetadata;
use mutav::{
    constants::{
        DEST_COMPLIANCE, MAX_FULFIL_BATCH, MIN_CLOSE_DELAY_SECS, ROLE_OPERATOR, ROLE_PAUSER,
    },
    ReserveParam,
};
use mutav_tests::helpers::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

/// The runtime's per-instruction default when a transaction sets no limit
/// (one top-level instruction, so also the transaction's budget).
const DEFAULT_LIMIT: u64 = 200_000;
/// The most a transaction can request with `SetComputeUnitLimit`.
const MAX_LIMIT: u64 = 1_400_000;

#[test]
fn a_full_fulfil_redeems_batch_fits_the_default_budget() {
    let mut f = Fixture::new();
    let n = MAX_FULFIL_BATCH as usize;
    let inv: Vec<Investor> = (0..n).map(|_| f.investor(5_000 * BRL)).collect();
    let keys: Vec<_> = inv.iter().map(|i| i.pubkey()).collect();
    let list = f.allowlist(&keys);
    for i in &inv {
        f.deposit(i, &list, 5_000 * BRL);
    }
    f.contribute(1_000 * BRL).0.unwrap();
    let seqs: Vec<u64> = inv
        .iter()
        .map(|i| f.request_redeem(i, &list, 2_000 * BRL).1)
        .collect();
    let admin = f.admin.insecure_clone();
    let ix = f.fulfil_redeems_ix(&admin.pubkey(), MAX_FULFIL_BATCH, u64::MAX, &seqs);
    let meta = f.send(ix, &admin).expect("full batch");
    let cu = meta.compute_units_consumed;
    println!("fulfil_redeems, {n} whole fills: {cu} CU");
    assert!(cu < DEFAULT_LIMIT, "{cu} CU");

    let meta = f.refresh().unwrap();
    println!("refresh: {} CU", meta.compute_units_consumed);
    let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
    let c = Claim::on(&g, 1_000 * BRL);
    f.file_claim(c).unwrap();
    let meta = f.pay_claim(c).unwrap();
    println!("pay_claim: {} CU", meta.compute_units_consumed);
}

// ---------------------------------------------------------------------------
// The compute-unit table
// ---------------------------------------------------------------------------

/// Fresh fixtures per worst-case sample: PDA bump searches depend on the
/// random mint and wallet keys, so a single run under-reports the spread.
const SAMPLES: usize = 12;

/// Rows of `(call, min CU, max CU)`, printed as a Markdown table.
#[derive(Default)]
struct Table(Vec<(String, u64, u64)>);

impl Table {
    /// Runs `call` `n` times (each on a fresh fixture) and records the range.
    fn sample(&mut self, what: impl Into<String>, n: usize, mut call: impl FnMut() -> u64) -> u64 {
        let cus: Vec<u64> = (0..n).map(|_| call()).collect();
        let (min, max) = (*cus.iter().min().unwrap(), *cus.iter().max().unwrap());
        self.0.push((what.into(), min, max));
        max
    }

    fn print(&self, title: &str) {
        println!("\n{title}\n\n| call | CU min | CU max |\n| --- | ---: | ---: |");
        for (what, min, max) in &self.0 {
            println!("| {what} | {min} | {max} |");
        }
    }
}

const fn cu(meta: &TransactionMetadata) -> u64 {
    meta.compute_units_consumed
}

/// A reserve with `n` pending deposit requests (whole fills at the head),
/// after one deposit that minted the first shares.
fn pending_deposits(n: usize) -> (Fixture, Vec<u64>) {
    let mut f = Fixture::new();
    let first = f.investor(5_000 * BRL);
    let inv: Vec<Investor> = (0..n).map(|_| f.investor(5_000 * BRL)).collect();
    let mut keys: Vec<_> = inv.iter().map(|i| i.pubkey()).collect();
    keys.push(first.pubkey());
    let list = f.allowlist(&keys);
    f.deposit(&first, &list, 5_000 * BRL);
    let seqs = inv
        .iter()
        .map(|i| {
            let (res, seq) = f.request_deposit(i, &list, 2_000 * BRL);
            res.expect("request_deposit");
            seq
        })
        .collect();
    (f, seqs)
}

/// A reserve with `n` pending redeem requests (whole fills at the head).
fn pending_redeems(n: usize) -> (Fixture, Vec<u64>) {
    let mut f = Fixture::new();
    let inv: Vec<Investor> = (0..n).map(|_| f.investor(5_000 * BRL)).collect();
    let keys: Vec<_> = inv.iter().map(|i| i.pubkey()).collect();
    let list = f.allowlist(&keys);
    for i in &inv {
        f.deposit(i, &list, 5_000 * BRL);
    }
    f.contribute(1_000 * BRL).0.unwrap();
    let seqs = inv
        .iter()
        .map(|i| {
            let (res, seq) = f.request_redeem(i, &list, 2_000 * BRL);
            res.expect("request_redeem");
            seq
        })
        .collect();
    (f, seqs)
}

/// Every settable `set_reserve_config` field changed at once
/// (`feature_flags` has no supported bit, `product_mask` no product to name
/// and `max_cover_adjust_until` is bound to the clock, so they are listed at
/// their current values).
fn every_field_changed(f: &Fixture) -> Vec<ReserveParam> {
    use ReserveParam::*;
    let c = f.config();
    let k = &c.caps;
    vec![
        CoverageRatioBps(c.coverage_ratio_bps - 1_000),
        FeatureFlags(c.feature_flags),
        MutavCapitalWallet(Pubkey::new_unique()),
        MaxTvl(k.max_tvl + 1),
        MaxCoverPerGuarantee(k.max_cover_per_guarantee + 1),
        MaxClaimPerCall(k.max_claim_per_call + 1),
        MaxClaimPerPeriod(k.max_claim_per_period + 1),
        MinRequest(k.min_request + 1),
        MaxRequest(k.max_request + 1),
        MaxNavMoveBps(k.max_nav_move_bps + 1),
        StressBuffer(k.stress_buffer + 1),
        MaxQueueWaitSecs(k.max_queue_wait_secs + 1),
        MaxReinstateAge(k.max_reinstate_age + 1),
        MaxCoverAdjustBps(k.max_cover_adjust_bps + 1),
        MaxCoverAdjustUntil(c.max_cover_adjust_until),
        ProductMask(c.product_mask),
        RiskBandMin(c.risk_band_min + 1),
        RiskBandMax(c.risk_band_max - 1),
        CloseDelaySecs(MIN_CLOSE_DELAY_SECS),
        SettleGraceSecs(c.settle_grace_secs + 1),
        DisabledOps(c.disabled_ops ^ 1),
    ]
}

/// A claim above `max_claim_per_call`, filed for the whole cover: it needs
/// `approve_claim` before `pay_claim` (ADR 0021), and its payment exhausts
/// the guarantee. Returns the filing's CU too.
fn filed_over_the_call_cap() -> (Fixture, Claim, u64) {
    let mut f = Fixture::new();
    let over = 10_000 * BRL + 1;
    f.fund_reserve(30_000 * BRL);
    let k = unique_agency_key();
    f.ready_to_register(k);
    f.register_layout(layout_args(k, 0, [over, 0, 0, 0]))
        .expect("register");
    let c = Claim::at(k, 0, over);
    let file = cu(&f.file_claim(c).expect("file"));
    (f, c, file)
}

// One worst-case call each, on a fresh fixture; each returns its CU.

fn initialize_protocol() -> u64 {
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    cu(&f.initialize_protocol(&args).expect("initialize_protocol"))
}

fn init_reserve() -> u64 {
    // Pilot: a classic SPL Token reserve mint, behind the same explicit limit
    // the deploy scripts send: some fresh fixtures' bump searches push
    // init_reserve past the 200k default.
    let mut f = Fixture::uninitialized();
    let args = f.init_args();
    f.initialize_protocol(&args).expect("initialize_protocol");
    cu(&f.init_reserve(&args).expect("init_reserve"))
}

fn fill_deposits() -> u64 {
    let (mut f, seqs) = pending_deposits(MAX_FULFIL_BATCH as usize);
    let admin = f.admin.insecure_clone();
    let ix = f.fulfil_deposits_ix(&admin.pubkey(), MAX_FULFIL_BATCH, &seqs);
    cu(&f.send(ix, &admin).expect("fulfil_deposits"))
}

/// Fills the redeem batch; returns the fill's CU and the next `refresh`'s.
fn fill_redeems_then_refresh() -> (u64, u64) {
    let (mut f, seqs) = pending_redeems(MAX_FULFIL_BATCH as usize);
    let admin = f.admin.insecure_clone();
    let ix = f.fulfil_redeems_ix(&admin.pubkey(), MAX_FULFIL_BATCH, u64::MAX, &seqs);
    let fill = cu(&f.send(ix, &admin).expect("fulfil_redeems"));
    (fill, cu(&f.refresh().expect("refresh")))
}

/// Moves the config to loosened values (injected) and returns the params
/// that write every field back: the directional ones tighten, the
/// any-change ones are written unchanged. A loosening waits its delay
/// (ADR 0038 d7), so this is the widest `set_reserve_config` there is.
fn tighten_every_field(f: &mut Fixture) -> Vec<ReserveParam> {
    let orig = f.config();
    let mut loose = orig.clone();
    let mut ch = mutav::events::ConfigChanges::default();
    for p in every_field_changed(f) {
        p.apply(&mut loose, &mut ch);
    }
    // The any-change fields stay as they are.
    loose.mutav_capital_wallet = orig.mutav_capital_wallet;
    loose.caps.max_queue_wait_secs = orig.caps.max_queue_wait_secs;
    loose.caps.max_reinstate_age = orig.caps.max_reinstate_age;
    loose.close_delay_secs = orig.close_delay_secs;
    loose.settle_grace_secs = orig.settle_grace_secs;
    loose.disabled_ops = orig.disabled_ops;
    // `every_field_changed` tightens these: their way back would loosen.
    loose.risk_band_min = orig.risk_band_min;
    loose.risk_band_max = orig.risk_band_max;
    loose.caps.min_request = orig.caps.min_request;
    loose.caps.stress_buffer = orig.caps.stress_buffer;
    f.write_config(&loose);
    let params = all_params(&orig);
    assert!(params.iter().all(|p| !p.loosens(&f.config())));
    params
}

fn set_config_every_field() -> u64 {
    let mut f = Fixture::new();
    let params = tighten_every_field(&mut f);
    f.refresh().unwrap();
    cu(&f.set_config_alone(params).expect("set_config"))
}

/// What the app sends when c, the NAV-move bound or the stress buffer
/// changes: refresh, set_config, refresh in one transaction.
fn set_config_bundle() -> u64 {
    let mut f = Fixture::new();
    let params = tighten_every_field(&mut f);
    let admin = f.admin.insecure_clone();
    let payer = f.payer.insecure_clone();
    let ixs = [
        f.refresh_ix(),
        f.set_config_ix(&admin.pubkey(), params),
        f.refresh_ix(),
    ];
    cu(&send_ixs(&mut f.svm, &ixs, &[&payer, &admin]).expect("bundle"))
}

/// `approve_claim` above the call cap, then the `pay_claim` it unlocks.
fn open_agency_book() -> u64 {
    let mut f = Fixture::new();
    cu(&f.open_book(unique_agency_key()).unwrap())
}

/// `pay_claim`'s worst case: approved above the call cap, exhausting the
/// guarantee, with both book totals clamped (two `AgencyBookDrift`).
/// Returns `(file_claim, approve_claim, pay_claim)` CU.
fn file_approve_pay() -> (u64, u64, u64) {
    let (mut f, c, file) = filed_over_the_call_cap();
    let approve = cu(&f.approve_claim(c).expect("approve_claim"));
    let mut b = f.book(&c.k);
    (b.remaining_cover_sum, b.provisions_sum) = (0, 0);
    f.write_book(&b);
    (file, approve, cu(&f.pay_claim(c).expect("pay_claim")))
}

/// Every lifecycle step (`Fixture::layout_steps`) on a fresh fixture: CU by
/// instruction (the larger where a name runs twice). Rent-collector
/// destinations are kind 3.
fn layout_steps_cu() -> BTreeMap<String, u64> {
    let mut f = Fixture::new();
    let mut lc = f.lifecycle();
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    for (name, build) in Fixture::layout_steps() {
        let (ix, signer) = build(&mut f, &mut lc);
        let meta = f
            .send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        let key = if name.contains("destination") {
            format!("{name} (rent collector)")
        } else {
            name.to_string()
        };
        let cu = out.entry(key).or_default();
        *cu = (*cu).max(meta.compute_units_consumed);
    }
    out
}

/// `pay_claim` of one claim, with the book clamped on both totals (two
/// `AgencyBookDrift` events more) or not: the difference over two is what
/// one sequenced event costs (the `emit_cpi!` self-CPI plus the
/// `event_hash` fold, ADR 0036 decision 14).
fn pay_with_and_without_drift() -> (u64, u64) {
    let run = |drift: bool| {
        let mut f = Fixture::new();
        f.fund_reserve(20_000 * BRL);
        let g = f.registered(guarantee_args(unique_hash(), 10_000 * BRL, 0));
        let c = Claim::on(&g, 1_000 * BRL);
        f.file_claim(c).unwrap();
        if drift {
            let mut b = f.book(&g.k);
            (b.remaining_cover_sum, b.provisions_sum) = (0, 0);
            f.write_book(&b);
        }
        cu(&f.pay_claim(c).expect("pay_claim"))
    };
    (run(false), run(true))
}

/// The admin and role calls neither list runs, one fixture each:
/// `promote_reserve`, `accept_role` (pauser), `cancel_pending_operator`,
/// `clear_fulfil_halt`.
fn other_admin_calls() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let mut f = Fixture::uninitialized();
    f.initialize(f.init_args()).expect("initialize");
    out.insert("promote_reserve".into(), cu(&f.promote().expect("promote")));
    // The compliance account (kind 4 also reads the new key's operator marker).
    let c = Pubkey::new_unique();
    let ix = f.propose_destination_ix(&f.admin.pubkey(), DEST_COMPLIANCE, &c);
    let admin_kp = f.admin.insecure_clone();
    out.insert(
        "propose_destination (compliance)".into(),
        cu(&f.send(ix, &admin_kp).expect("propose compliance")),
    );
    let at = f.destination_at(DEST_COMPLIANCE);
    set_time(&mut f.svm, at);
    let ix = f.activate_destination_ix(DEST_COMPLIANCE, &c);
    let payer = f.payer.insecure_clone();
    out.insert(
        "activate_pending_destination (compliance)".into(),
        cu(&f.send(ix, &payer).expect("activate compliance")),
    );

    let admin = f.admin.insecure_clone();
    let a = admin.pubkey();
    let (pa, op) = (Keypair::new(), Keypair::new());
    f.svm.airdrop(&pa.pubkey(), 1_000_000_000).unwrap();
    // A set pauser is revoked through the config delay first (audit #5 NEW-P2-1).
    let (target, old) = (f.pdas.protocol, f.protocol().pauser);
    f.loosen(
        target,
        vec![mutav::PendingParam::RevokePauser { old }],
        None,
    )
    .expect("revoke the pauser");
    f.send(f.propose_role_ix(&a, ROLE_PAUSER, pa.pubkey()), &admin)
        .expect("propose pauser");
    let ix = f.accept_role_ix(&pa.pubkey(), ROLE_PAUSER);
    out.insert(
        "accept_role".into(),
        cu(&f.send(ix, &pa).expect("accept_role")),
    );
    f.send(f.propose_role_ix(&a, ROLE_OPERATOR, op.pubkey()), &admin)
        .expect("propose operator");
    let ix = f.cancel_pending_ix(&a, ROLE_OPERATOR);
    out.insert(
        "cancel_pending_operator".into(),
        cu(&f.send(ix, &admin).expect("cancel_pending_operator")),
    );

    let mut st = f.state();
    st.fulfil_halted = true;
    f.write_state(&st);
    out.insert(
        "clear_fulfil_halt".into(),
        cu(&f.clear_fulfil_halt().expect("clear_fulfil_halt")),
    );
    out.extend(unsolicited_returns());
    out
}

/// `return_unsolicited` by source (ADR 0024): the pilot list runs only
/// `Unsolicited`.
fn unsolicited_returns() -> BTreeMap<String, u64> {
    use mutav::UnsolicitedSource::*;
    let mut out = BTreeMap::new();
    let mut f = Fixture::new();
    f.fund_reserve_to(50_000 * BRL);
    let inv = f.investor(5_000 * BRL);
    let list = f.allowlist(&[inv.pubkey()]);
    f.deposit(&inv, &list, 3_000 * BRL);
    let ix = anchor_spl::token::spl_token::instruction::transfer(
        &TOKEN_PROGRAM,
        &inv.shares,
        &f.pdas.pending_redemptions,
        &inv.pubkey(),
        &[],
        2 * BRL,
    )
    .unwrap();
    f.send_as(ix, &inv.key).expect("stray shares");
    let compliance = f.set_compliance();
    let share_mint = f.pdas.share_mint;
    let to = f.create_ata(&compliance, &share_mint, &TOKEN_PROGRAM);
    let acc = f.return_shares_accounts(Some(to));
    let meta = f.return_unsolicited(acc, PendingRedemptionsSurplus, BRL);
    out.insert(
        "return_unsolicited, surplus shares".into(),
        cu(&meta.expect("return shares")),
    );
    f.refresh().expect("refresh");
    let meta = f.return_unsolicited(
        f.return_shares_accounts(None),
        PendingRedemptionsSurplus,
        BRL,
    );
    out.insert(
        "return_unsolicited, burn surplus shares".into(),
        cu(&meta.expect("burn")),
    );

    let payer = f.payer.insecure_clone();
    let fa = f.freeze_authority.pubkey();
    let other = create_brs_mint(&mut f.svm, &payer, &fa);
    let auth = f.pdas.authority;
    let held = f.create_ata(&auth, &other, &TOKEN_PROGRAM);
    litesvm_token::MintTo::new(&mut f.svm, &payer, &other, &held, 50)
        .send()
        .unwrap();
    let to = f.create_ata(&compliance, &other, &TOKEN_PROGRAM);
    let acc = ReturnAccounts {
        from: held,
        to: Some(to),
        mint: Some(other),
        token_program: Some(TOKEN_PROGRAM),
    };
    out.insert(
        "return_unsolicited, foreign".into(),
        cu(&f.return_unsolicited(acc, Foreign, 50).expect("foreign")),
    );

    for (name, from) in [
        (
            "return_unsolicited, lamports (program account)",
            f.pdas.state,
        ),
        (
            "return_unsolicited, lamports (vault authority)",
            f.pdas.authority,
        ),
    ] {
        f.svm.airdrop(&from, 5_000_000).unwrap();
        let acc = ReturnAccounts {
            from,
            to: Some(compliance),
            mint: None,
            token_program: None,
        };
        out.insert(
            name.into(),
            cu(&f.return_unsolicited(acc, Lamports, 1_000_000).expect(name)),
        );
    }
    out
}

/// 60% of the 200,000 default (plan step 4.2): the budget of one
/// instruction.
const BUDGET: u64 = DEFAULT_LIMIT * 6 / 10;

#[test]
fn compute_unit_table() {
    // Every instruction once, as the pilot list runs them (max per name).
    let mut f = Fixture::new();
    let mut each: BTreeMap<&'static str, u64> = BTreeMap::new();
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        let meta = f
            .send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let cu = each.entry(name).or_default();
        *cu = (*cu).max(meta.compute_units_consumed);
    }
    let mut every = Table::default();
    for (name, cu) in &each {
        every.0.push((name.to_string(), *cu, *cu));
    }

    let n = MAX_FULFIL_BATCH;
    let mut t = Table::default();
    t.sample("initialize_protocol", SAMPLES, initialize_protocol);
    t.sample("init_reserve", SAMPLES, init_reserve);
    t.sample("open_agency_book", SAMPLES, open_agency_book);
    t.sample(
        format!("fulfil_deposits, {n} whole fills"),
        SAMPLES,
        fill_deposits,
    );
    let fills: Vec<_> = (0..SAMPLES).map(|_| fill_redeems_then_refresh()).collect();
    let mut it = fills.iter();
    t.sample(format!("fulfil_redeems, {n} whole fills"), SAMPLES, || {
        it.next().unwrap().0
    });
    let mut it = fills.iter();
    t.sample("refresh (after the redeem fills)", SAMPLES, || {
        it.next().unwrap().1
    });
    t.sample(
        "set_reserve_config, every field changed",
        SAMPLES,
        set_config_every_field,
    );
    t.sample(
        "refresh + set_reserve_config (every field) + refresh, one transaction",
        SAMPLES,
        set_config_bundle,
    );
    let claims: Vec<_> = (0..SAMPLES).map(|_| file_approve_pay()).collect();
    let mut it = claims.iter();
    t.sample("file_claim (creates the filing)", SAMPLES, || {
        it.next().unwrap().0
    });
    let mut it = claims.iter();
    t.sample("approve_claim, above max_claim_per_call", SAMPLES, || {
        it.next().unwrap().1
    });
    let mut it = claims.iter();
    t.sample(
        "pay_claim, approved, exhausting, both book totals clamped",
        SAMPLES,
        || it.next().unwrap().2,
    );

    // The lifecycle the pilot list does not run, worst of the samples.
    let runs: Vec<_> = (0..SAMPLES).map(|_| layout_steps_cu()).collect();
    let mut layout = Table::default();
    for name in runs[0].keys() {
        let mut it = runs.iter();
        layout.sample(name.clone(), SAMPLES, || it.next().unwrap()[name]);
    }
    let others: Vec<_> = (0..SAMPLES).map(|_| other_admin_calls()).collect();
    for name in others[0].keys() {
        let mut it = others.iter();
        layout.sample(name.clone(), SAMPLES, || it.next().unwrap()[name]);
    }
    let pays: Vec<_> = (0..SAMPLES).map(|_| pay_with_and_without_drift()).collect();
    let mut it = pays.iter();
    t.sample("pay_claim, book in step", SAMPLES, || it.next().unwrap().0);
    let mut it = pays.iter();
    t.sample("pay_claim, both book totals clamped", SAMPLES, || {
        it.next().unwrap().1
    });
    // The two runs use different agency keys, so PDA bump searches can make
    // the drift run the cheaper one; the row is an estimate either way.
    let per_event: Vec<u64> = pays.iter().map(|(a, b)| b.abs_diff(*a) / 2).collect();
    t.0.push((
        "one sequenced event (self-CPI + event_hash fold), from the two pay_claim rows".into(),
        *per_event.iter().min().unwrap(),
        *per_event.iter().max().unwrap(),
    ));

    every.print("Every instruction (pilot list, max per name)");
    layout.print(&format!(
        "Layout lifecycle (Fixture::layout_steps, worst of {SAMPLES} fresh fixtures)"
    ));
    t.print(&format!("Worst cases ({SAMPLES} fresh fixtures each)"));

    // Budget: every instruction under 60% of 200k. Above it, only the
    // worst cases the composers size explicitly: init_reserve, the 8-fill
    // batches, set_reserve_config with every field (admin, Squads) and its
    // refresh bundle.
    for (what, _, max) in every.0.iter().chain(layout.0.iter()) {
        assert!(*max < BUDGET, "{what}: {max} CU, budget {BUDGET}");
    }
    let over: Vec<_> =
        t.0.iter()
            .filter(|r| r.2 >= BUDGET)
            .map(|r| r.0.as_str())
            .collect();
    println!("\nAbove the {BUDGET} CU budget: {over:?}");
    for what in &over {
        assert!(
            [
                "init_reserve",
                "fulfil_",
                "set_reserve_config, every field",
                "refresh + set_reserve_config",
            ]
            .iter()
            .any(|p| what.starts_with(p)),
            "{what}: above the budget"
        );
    }

    // Fall back to opt-level "s" if any call comes within 30% of the max.
    for (what, _, max) in every.0.iter().chain(t.0.iter()) {
        assert!(*max < MAX_LIMIT * 7 / 10, "{what}: {max} CU");
    }
}

// ---------------------------------------------------------------------------
// Squads v4 `vault_transaction_execute` overhead
// ---------------------------------------------------------------------------

mod squads {
    use super::*;

    pub const PROGRAM: Pubkey = pubkey!("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");
    const COMPUTE_BUDGET: Pubkey = pubkey!("ComputeBudget111111111111111111111111111111");
    const SYSTEM: Pubkey = pubkey!("11111111111111111111111111111111");

    // Anchor discriminators, sha256("global:<name>")[..8] / ("account:Multisig").
    const VAULT_TRANSACTION_CREATE: [u8; 8] = [48, 250, 78, 168, 208, 226, 218, 211];
    const PROPOSAL_CREATE: [u8; 8] = [220, 60, 73, 224, 30, 108, 79, 159];
    const PROPOSAL_APPROVE: [u8; 8] = [144, 37, 164, 136, 188, 216, 42, 248];
    const VAULT_TRANSACTION_EXECUTE: [u8; 8] = [194, 8, 161, 87, 153, 164, 25, 171];
    const MULTISIG: [u8; 8] = [224, 116, 121, 186, 68, 161, 79, 236];

    /// `SetComputeUnitLimit(units)`.
    pub fn set_limit(units: u32) -> Instruction {
        let mut data = vec![2u8];
        data.extend_from_slice(&units.to_le_bytes());
        Instruction::new_with_bytes(COMPUTE_BUDGET, &data, vec![])
    }

    /// A 1-of-1 multisig (time lock 0) whose only member holds every
    /// permission, written straight into the account.
    pub struct Multisig {
        pub address: Pubkey,
        pub vault: Pubkey,
        pub member: Keypair,
        index: u64,
    }

    impl Multisig {
        pub fn new(f: &mut Fixture) -> Self {
            let create_key = Pubkey::new_unique();
            let (address, bump) = Pubkey::find_program_address(
                &[b"multisig", b"multisig", create_key.as_ref()],
                &PROGRAM,
            );
            let (vault, _) = Pubkey::find_program_address(
                &[b"multisig", address.as_ref(), b"vault", &[0]],
                &PROGRAM,
            );
            let member = Keypair::new();
            f.svm.airdrop(&member.pubkey(), 10_000_000_000).unwrap();
            f.svm.airdrop(&vault, 10_000_000_000).unwrap();
            let mut data = MULTISIG.to_vec();
            data.extend_from_slice(create_key.as_ref());
            data.extend_from_slice(Pubkey::default().as_ref()); // autonomous
            data.extend_from_slice(&1u16.to_le_bytes()); // threshold
            data.extend_from_slice(&0u32.to_le_bytes()); // time lock
            data.extend_from_slice(&0u64.to_le_bytes()); // transaction index
            data.extend_from_slice(&0u64.to_le_bytes()); // stale index
            data.push(0); // rent collector: None
            data.push(bump);
            data.extend_from_slice(&1u32.to_le_bytes());
            data.extend_from_slice(member.pubkey().as_ref());
            data.push(7); // initiate | vote | execute
            data.resize(data.len() + 64, 0);
            // Any system account as a template: only its fields are reused.
            let mut acc = f.svm.get_account(&member.pubkey()).unwrap();
            acc.lamports = f.svm.minimum_balance_for_rent_exemption(data.len());
            acc.data = data;
            acc.owner = PROGRAM;
            f.svm.set_account(address, acc).unwrap();
            Self {
                address,
                vault,
                member,
                index: 0,
            }
        }

        fn pda(&self, index: u64, tail: &[&[u8]]) -> Pubkey {
            let i = index.to_le_bytes();
            let mut seeds: Vec<&[u8]> =
                vec![b"multisig", self.address.as_ref(), b"transaction", &i];
            seeds.extend_from_slice(tail);
            Pubkey::find_program_address(&seeds, &PROGRAM).0
        }

        /// The member's `vault_transaction_create`, `proposal_create`,
        /// `proposal_approve` and `vault_transaction_execute` of the next
        /// index for `ixs` (the vault the only signer).
        pub fn build(&self, ixs: &[Instruction]) -> [Instruction; 4] {
            let index = self.index + 1;
            let transaction = self.pda(index, &[]);
            let proposal = self.pda(index, &[b"proposal"]);
            let (message, keys) = compile(&self.vault, ixs);
            let m = self.member.pubkey();

            let mut data = VAULT_TRANSACTION_CREATE.to_vec();
            data.push(0); // vault index
            data.push(0); // ephemeral signers
            message.serialize(&mut data).unwrap(); // Vec<u8>: u32 length + bytes
            data.push(0); // memo: None
            let create = Instruction::new_with_bytes(
                PROGRAM,
                &data,
                vec![
                    AccountMeta::new(self.address, false),
                    AccountMeta::new(transaction, false),
                    AccountMeta::new_readonly(m, true),
                    AccountMeta::new(m, true),
                    AccountMeta::new_readonly(SYSTEM, false),
                ],
            );
            let mut data = PROPOSAL_CREATE.to_vec();
            data.extend_from_slice(&index.to_le_bytes());
            data.push(0); // not a draft
            let propose = Instruction::new_with_bytes(
                PROGRAM,
                &data,
                vec![
                    AccountMeta::new_readonly(self.address, false),
                    AccountMeta::new(proposal, false),
                    AccountMeta::new_readonly(m, true),
                    AccountMeta::new(m, true),
                    AccountMeta::new_readonly(SYSTEM, false),
                ],
            );
            let mut data = PROPOSAL_APPROVE.to_vec();
            data.push(0); // memo: None
            let approve = Instruction::new_with_bytes(
                PROGRAM,
                &data,
                vec![
                    AccountMeta::new_readonly(self.address, false),
                    AccountMeta::new(m, true),
                    AccountMeta::new(proposal, false),
                ],
            );
            let mut metas = vec![
                AccountMeta::new_readonly(self.address, false),
                AccountMeta::new(proposal, false),
                AccountMeta::new_readonly(transaction, false),
                AccountMeta::new_readonly(m, true),
            ];
            metas.extend(keys);
            let execute = Instruction::new_with_bytes(PROGRAM, &VAULT_TRANSACTION_EXECUTE, metas);
            [create, propose, approve, execute]
        }

        /// Serialized sizes of the member's two transactions for `ixs`: the
        /// create (`vault_transaction_create` + `proposal_create`, as the
        /// app sends it, no memo) and the execute (with `SetComputeUnitLimit`).
        /// Legacy transactions, no lookup table.
        pub fn sizes(&self, ixs: &[Instruction]) -> (usize, usize) {
            let [create, propose, _, execute] = self.build(ixs);
            let m = self.member.pubkey();
            (
                tx_size(&[create, propose], &m, 1),
                tx_size(&[set_limit(1_400_000), execute], &m, 1),
            )
        }

        /// Create, propose and approve a vault transaction of `ixs`, then
        /// execute it under `limit`. Returns the execute transaction's
        /// metadata.
        pub fn run(
            &mut self,
            f: &mut Fixture,
            ixs: &[Instruction],
            limit: u32,
        ) -> TransactionMetadata {
            let [create, propose, approve, execute] = self.build(ixs);
            self.index += 1;
            let member = self.member.insecure_clone();
            send_ixs(
                &mut f.svm,
                &[set_limit(1_400_000), create, propose, approve],
                &[&member],
            )
            .expect("create, propose, approve");
            send_ixs(&mut f.svm, &[set_limit(limit), execute], &[&member])
                .unwrap_or_else(|e| panic!("execute: {:?}\n{}", e.err, e.meta.logs.join("\n")))
        }
    }

    /// The Squads `TransactionMessage` bytes for `ixs` (small-vec encoding:
    /// u8 lengths, u16 for instruction data), and the execute instruction's
    /// remaining accounts: the message keys in order, none a signer.
    fn compile(vault: &Pubkey, ixs: &[Instruction]) -> (Vec<u8>, Vec<AccountMeta>) {
        // (key, signer, writable), the vault first: it pays.
        let mut keys: Vec<(Pubkey, bool, bool)> = vec![(*vault, true, true)];
        let mut put = |k: Pubkey, s: bool, w: bool| match keys.iter_mut().find(|x| x.0 == k) {
            Some(x) => {
                x.1 |= s;
                x.2 |= w;
            }
            None => keys.push((k, s, w)),
        };
        for ix in ixs {
            for a in &ix.accounts {
                put(a.pubkey, a.is_signer, a.is_writable);
            }
            put(ix.program_id, false, false);
        }
        let rank = |&(_, s, w): &(Pubkey, bool, bool)| match (s, w) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        };
        keys.sort_by_key(rank); // stable: the vault stays first
        for (k, s, _) in &keys {
            assert!(!*s || k == vault, "{k} must sign; only the vault can");
        }
        let idx = |k: &Pubkey| keys.iter().position(|x| x.0 == *k).unwrap() as u8;
        let count = |r: u8| keys.iter().filter(|x| rank(x) == r).count() as u8;

        let mut m = vec![count(0) + count(1), count(0), count(2), keys.len() as u8];
        for (k, _, _) in &keys {
            m.extend_from_slice(k.as_ref());
        }
        m.push(ixs.len() as u8);
        for ix in ixs {
            m.push(idx(&ix.program_id));
            m.push(ix.accounts.len() as u8);
            m.extend(ix.accounts.iter().map(|a| idx(&a.pubkey)));
            m.extend_from_slice(&(ix.data.len() as u16).to_le_bytes());
            m.extend_from_slice(&ix.data);
        }
        m.push(0); // no address table lookups
        let metas = keys
            .iter()
            .map(|&(k, _, w)| AccountMeta {
                pubkey: k,
                is_signer: false,
                is_writable: w,
            })
            .collect();
        (m, metas)
    }
}

/// Through a Squads vault transaction: each call with the vault as its
/// signer (the upgrade authority and payer for `initialize`, the admin for
/// the rest). Returns the execute transaction's CU.
mod via {
    use super::*;
    use squads::Multisig;

    fn squads_so() -> Vec<u8> {
        let so = std::env::var("SQUADS_V4_SO").expect("SQUADS_V4_SO");
        std::fs::read(&so).expect("read SQUADS_V4_SO")
    }

    fn multisig(f: &mut Fixture) -> Multisig {
        f.svm
            .add_program(squads::PROGRAM, &squads_so())
            .expect("add squads");
        Multisig::new(f)
    }

    pub fn admin_multisig_pub(f: &mut Fixture) -> Multisig {
        admin_multisig(f)
    }

    /// A multisig whose vault is `ProtocolConfig.admin`.
    fn admin_multisig(f: &mut Fixture) -> Multisig {
        let ms = multisig(f);
        let mut p = f.protocol();
        p.admin = ms.vault;
        f.write_protocol(&p);
        ms
    }

    pub fn initialize() -> u64 {
        let mut f = Fixture::uninitialized();
        let mut ms = multisig(&mut f);
        set_upgrade_authority(&mut f.svm, Some(ms.vault));
        let mut args = f.init_args();
        args.admin = ms.vault;
        let ix = initialize_protocol_ix(&ms.vault, &ms.vault, args.protocol_args());
        cu(&ms.run(&mut f, &[ix], MAX_LIMIT as u32))
    }

    pub fn init_reserve() -> u64 {
        let mut f = Fixture::uninitialized();
        let mut ms = multisig(&mut f);
        let mut args = f.init_args();
        args.admin = ms.vault;
        f.initialize_protocol(&args).expect("initialize_protocol");
        let mut a = f.init_accounts();
        a.payer = ms.vault;
        let payer = f.payer.insecure_clone();
        a.locked_source = locked_source(
            &mut f.svm,
            &payer,
            &f.reserve_mint.clone(),
            &ms.vault,
            &f.token_program.clone(),
        );
        let ix = init_reserve_ix(&a, &ms.vault, args.reserve_args(0));
        cu(&ms.run(&mut f, &[ix], MAX_LIMIT as u32))
    }

    /// The reserve-init proposal `scripts/devnet/init.ts --step reserve`
    /// writes: `init_reserve` + `set_reserve_config(MaxNewCoverPerPeriod)`
    /// (ADR 0038 d2) in one vault transaction.
    pub fn init_reserve_with_new_cover() -> u64 {
        let mut f = Fixture::uninitialized();
        let mut ms = multisig(&mut f);
        let mut args = f.init_args();
        args.admin = ms.vault;
        f.initialize_protocol(&args).expect("initialize_protocol");
        let mut a = f.init_accounts();
        a.payer = ms.vault;
        let payer = f.payer.insecure_clone();
        a.locked_source = locked_source(
            &mut f.svm,
            &payer,
            &f.reserve_mint.clone(),
            &ms.vault,
            &f.token_program.clone(),
        );
        let init = init_reserve_ix(&a, &ms.vault, args.reserve_args(0));
        let budget = Instruction::new_with_bytes(
            mutav::ID,
            &mutav::instruction::SetReserveConfig {
                params: vec![ReserveParam::MaxNewCoverPerPeriod(1_350_000 * BRL)],
            }
            .data(),
            mutav::accounts::SetReserveConfig {
                admin: ms.vault,
                protocol: f.pdas.protocol,
                reserve_config: f.pdas.config,
                state: f.pdas.state,
                treasury_account: a.treasury,
                payments_account: a.payments,
                instructions_sysvar: IX_SYSVAR,
                event_authority: f.pdas.event_authority,
                program: mutav::ID,
            }
            .to_account_metas(None),
        );
        let meta = ms.run(&mut f, &[init, budget], MAX_LIMIT as u32);
        assert_eq!(f.config().caps.max_new_cover_per_period, 1_350_000 * BRL);
        cu(&meta)
    }

    pub fn fill_deposits() -> u64 {
        let (mut f, seqs) = pending_deposits(MAX_FULFIL_BATCH as usize);
        let mut ms = admin_multisig(&mut f);
        let ix = f.fulfil_deposits_ix(&ms.vault, MAX_FULFIL_BATCH, &seqs);
        cu(&ms.run(&mut f, &[ix], MAX_LIMIT as u32))
    }

    pub fn fill_redeems() -> u64 {
        let (mut f, seqs) = pending_redeems(MAX_FULFIL_BATCH as usize);
        let mut ms = admin_multisig(&mut f);
        let ix = f.fulfil_redeems_ix(&ms.vault, MAX_FULFIL_BATCH, u64::MAX, &seqs);
        cu(&ms.run(&mut f, &[ix], MAX_LIMIT as u32))
    }

    pub fn set_config_bundle() -> u64 {
        let mut f = Fixture::new();
        let mut ms = admin_multisig(&mut f);
        // A loosening waits its delay (ADR 0038 d7): the widest direct call.
        let params = tighten_every_field(&mut f);
        let ixs = [
            f.refresh_ix(),
            f.set_config_ix(&ms.vault, params),
            f.refresh_ix(),
        ];
        cu(&ms.run(&mut f, &ixs, MAX_LIMIT as u32))
    }

    pub fn approve_claim() -> u64 {
        let (mut f, c, _) = filed_over_the_call_cap();
        let mut ms = admin_multisig(&mut f);
        let ix = f.approve_claim_ix(&ms.vault, c, c.amount);
        cu(&ms.run(&mut f, &[ix], MAX_LIMIT as u32))
    }
}

#[test]
#[ignore = "needs the Squads v4 binary: set SQUADS_V4_SO (see the module docs)"]
fn squads_execute_overhead() {
    let n = MAX_FULFIL_BATCH;
    let k = SAMPLES / 2;
    let mut t = Table::default();
    t.sample(
        "initialize_protocol, through the upgrade multisig",
        k,
        via::initialize,
    );
    t.sample(
        "init_reserve, through the admin multisig",
        k,
        via::init_reserve,
    );
    let init_budget = t.sample(
        "init_reserve + set_reserve_config(MaxNewCoverPerPeriod), the init.ts reserve proposal",
        k,
        via::init_reserve_with_new_cover,
    );
    t.sample(
        format!("fulfil_deposits, {n} whole fills"),
        k,
        via::fill_deposits,
    );
    t.sample(
        format!("fulfil_redeems, {n} whole fills"),
        k,
        via::fill_redeems,
    );
    t.sample(
        "refresh + set_reserve_config (every field) + refresh",
        k,
        via::set_config_bundle,
    );
    t.sample("approve_claim", k, via::approve_claim);
    t.print(&format!(
        "Squads v4 vault_transaction_execute transaction, SetComputeUnitLimit included ({k} fresh fixtures each)"
    ));
    // The init proposal runs under SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT
    // (scripts/devnet/lib/compute.ts): keep a 15% margin.
    assert!(
        init_budget < SQUADS_INIT_LIMIT * 85 / 100,
        "init proposal {init_budget} CU, limit {SQUADS_INIT_LIMIT}"
    );
}

/// `SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT` in scripts/devnet/lib/compute.ts.
const SQUADS_INIT_LIMIT: u64 = 455_000;

/// A reserve with `n` filed claims above `max_claim_per_call` (1 BRS), each
/// on its own guarantee: two accounts of its own per `approve_claim`, the
/// worst case for a batch.
fn filed_over_cap(n: u32) -> (Fixture, Vec<Claim>) {
    let mut f = Fixture::new();
    let mut c = f.config();
    c.caps.max_claim_per_call = BRL;
    f.write_config(&c);
    f.fund_reserve(1_000 * BRL);
    let k = unique_agency_key();
    f.ready_to_register(k);
    let claims = (0..n)
        .map(|s| {
            f.register_layout(layout_args(k, s, [2 * BRL, 0, 0, 0]))
                .expect("register");
            let c = Claim::at(k, s, 2 * BRL);
            f.file_claim(c).expect("file");
            c
        })
        .collect();
    (f, claims)
}

/// The most a legacy transaction may serialize to (the packet size).
const PACKET: usize = 1_232;

/// `approve_claim` batching (Julia 2026-12-08: the 60-day cooldown stays,
/// approvals go out once a day in one proposal): how many fit in one Squads
/// vault transaction, by the create transaction's size, the execute
/// transaction's size and compute. Prints the table; asserts the composers'
/// `MAX_APPROVALS_PER_PROPOSAL` (scripts/devnet/lib/compute.ts) fits all three.
#[test]
#[ignore = "needs the Squads v4 binary: set SQUADS_V4_SO (see the module docs)"]
fn approve_claim_batch_capacity() {
    const MAX_APPROVALS_PER_PROPOSAL: u32 = 4;
    const SQUADS_APPROVE_BATCH_LIMIT: u64 = 380_000;
    println!("\n| approvals | create tx bytes | execute tx bytes | execute CU |\n| ---: | ---: | ---: | ---: |");
    let (mut by_create, mut by_execute, mut by_cu) = (0, 0, 0);
    // Nine approvals fail inside Squads v4 `vault_transaction_execute` with
    // an access violation in the heap (the default 32 KiB frame): eight is
    // the most one execute runs without a `RequestHeapFrame`.
    for n in 1..=8u32 {
        let (mut f, claims) = filed_over_cap(n);
        let mut ms = via::admin_multisig_pub(&mut f);
        let ixs: Vec<_> = claims
            .iter()
            .map(|c| f.approve_claim_ix(&ms.vault, *c, c.amount))
            .collect();
        let (create, execute) = ms.sizes(&ixs);
        let units = cu(&ms.run(&mut f, &ixs, MAX_LIMIT as u32));
        for c in &claims {
            assert_eq!(f.claim_filing(c).approved_amount, c.amount);
        }
        println!("| {n} | {create} | {execute} | {units} |");
        if create <= PACKET {
            by_create = n;
        }
        if execute <= PACKET {
            by_execute = n;
        }
        if units <= MAX_LIMIT {
            by_cu = n;
        }
        if n == MAX_APPROVALS_PER_PROPOSAL {
            assert!(
                create <= PACKET && execute <= PACKET,
                "{create} / {execute} bytes"
            );
            assert!(units < SQUADS_APPROVE_BATCH_LIMIT * 85 / 100, "{units} CU");
        }
    }
    println!(
        "\nmost approvals (of 8 tried) by the create tx size: {by_create}; by the execute tx size: {by_execute}; by 1.4M CU: {by_cu}"
    );
    assert_eq!(
        by_create, MAX_APPROVALS_PER_PROPOSAL,
        "the create transaction binds"
    );
}
