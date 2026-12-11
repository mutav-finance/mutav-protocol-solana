//! Stateful proptest of the claim book with `approve_claim` above the
//! per-call cap (spec §4 invariants 2 and 3, §5.4; ADR 0014, ADR 0021;
//! round-2 plan item B3). Random sequences of register, file (within and
//! over the leg's unprovisioned cover), approve, pay, settle and close across
//! several guarantees, at a random coverage ratio. After every step:
//!
//! - per leg, `paid ≤ cover` and `provision ≤ cover − paid` (T3c);
//! - `provisions = Σ open provisions`, `remaining_cover_total = Σ remaining
//!   cover` of the guarantees not closed, and the agency books sum to the
//!   reserve;
//! - `claims_paid_total = Σ payments = payments-account balance`, and
//!   `brs_balance` fell by exactly that.
//!
//! Unlike `claim_invariants.rs` (covers under the cap, every payment
//! approved, a fixed `c`), proptest shrinks a failure to a minimal sequence,
//! files land above `max_claim_per_call` (R$10k), `c` is fuzzed, and an
//! unapproved payment is refused above the cap (`ClaimCallCapExceeded`) or
//! inside the registration cooldown (`ClaimNeedsApproval`, ADR 0038 d6) and
//! paid otherwise.

use mutav::{constants::*, errors::MutavError, hashing::agency_key, state::Guarantee};
use mutav_tests::helpers::*;
use proptest::prelude::*;

const CALL_CAP: u64 = 10_000 * BRL;

#[derive(Clone, Debug)]
enum Op {
    Register {
        agency: u8,
        default: u64,
        exit: u64,
    },
    File {
        g: usize,
        exit: bool,
        frac: u64,
        over: bool,
    },
    Approve {
        i: usize,
    },
    Pay {
        i: usize,
    },
    Settle {
        i: usize,
    },
    Close {
        g: usize,
    },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        // Total cover within the test's `max_cover_per_guarantee` (R$30k).
        2 => (0u8..3, 1u64..=30_000, 0u64..=30_000).prop_map(|(agency, d, e)| Op::Register {
            agency,
            default: d * BRL,
            exit: e % (30_001 - d) * BRL,
        }),
        3 => (any::<usize>(), any::<bool>(), any::<u64>(), prop::bool::weighted(0.1))
            .prop_map(|(g, exit, frac, over)| Op::File { g, exit, frac, over }),
        2 => any::<usize>().prop_map(|i| Op::Approve { i }),
        3 => any::<usize>().prop_map(|i| Op::Pay { i }),
        1 => any::<usize>().prop_map(|i| Op::Settle { i }),
        1 => any::<usize>().prop_map(|g| Op::Close { g }),
    ]
}

/// `(cover, paid, provision)` of `leg`.
fn leg(g: &Guarantee, leg: u8) -> (u64, u64, u64) {
    let l = g.leg(leg).unwrap();
    (l.cover, l.paid, l.provision)
}

/// An open filing: the claim, whether the admin approved it, and whether it
/// was filed inside its guarantee's registration cooldown.
#[derive(Clone, Copy)]
struct Open {
    c: Claim,
    approved: bool,
    in_cooldown: bool,
}

#[derive(Default)]
struct Model {
    agencies: Vec<[u8; 32]>,
    /// Guarantees not closed: (agency key, agency seq, registered at).
    active: Vec<([u8; 16], u32, i64)>,
    open: Vec<Open>,
    /// Paid, unsettled filings.
    paid: Vec<Claim>,
    paid_total: u64,
    brs0: u64,
}

impl Model {
    fn check(&self, f: &Fixture, ctx: &str) -> Result<(), TestCaseError> {
        let s = f.state();
        let mut sum_prov = 0u64;
        for o in &self.open {
            let x = f.claim_filing(&o.c);
            prop_assert_eq!(x.status, CLAIM_FILED, "{}: filing status", ctx);
            prop_assert_eq!(x.provision, o.c.amount, "{}: filing provision", ctx);
            sum_prov += x.provision;
        }
        prop_assert_eq!(s.provisions, sum_prov, "{}: provisions", ctx);

        let mut total = 0u64;
        for &(k, sq, _) in &self.active {
            let g = f.record(&k, sq);
            for l in [LEG_DEFAULT, LEG_EXIT] {
                let (cover, paid, prov) = leg(&g, l);
                prop_assert!(paid <= cover, "{}: paid > cover on leg {}", ctx, l);
                prop_assert!(
                    prov <= cover - paid,
                    "{}: provision > cover − paid on leg {}",
                    ctx,
                    l
                );
                let filed: u64 = self
                    .open
                    .iter()
                    .filter(|o| (o.c.k, o.c.s, o.c.leg) == (k, sq, l))
                    .map(|o| o.c.amount)
                    .sum();
                prop_assert_eq!(prov, filed, "{}: leg {} provision vs open filings", ctx, l);
            }
            total += g.remaining_cover().unwrap();
        }
        prop_assert_eq!(
            s.remaining_cover_total,
            total,
            "{}: remaining_cover_total",
            ctx
        );
        let keys: Vec<[u8; 16]> = self.agencies.iter().map(agency_key).collect();
        f.assert_book_invariant(&keys, 0);

        prop_assert_eq!(
            s.claims_paid_total,
            self.paid_total,
            "{}: claims_paid_total",
            ctx
        );
        prop_assert_eq!(
            f.balance(&f.config().payments_account),
            self.paid_total,
            "{}: payments",
            ctx
        );
        prop_assert_eq!(
            s.brs_balance,
            self.brs0 - self.paid_total,
            "{}: brs_balance",
            ctx
        );
        Ok(())
    }
}

/// Closes `(k, s)` the way ADR 0012 allows (plan D26), as in
/// `claim_invariants.rs`: `VOID` with nothing paid, `RELEASED` when
/// exhausted, else a liability end and `RELEASED` after the claims tail.
fn close(f: &mut Fixture, k: [u8; 16], s: u32) -> litesvm::types::TransactionResult {
    let g = f.record(&k, s);
    if g.total_paid().unwrap() == 0 {
        f.close_guarantee(k, s, CLOSE_VOID)
    } else if g.status == GUARANTEE_EXHAUSTED {
        f.close_guarantee(k, s, CLOSE_RELEASED)
    } else {
        f.end_and_release(k, s)
    }
}

/// A fresh 31-day window per payment keeps the period cap out of play; the
/// per-call cap is the one under test.
fn next_window(f: &mut Fixture) {
    let now = clock(&f.svm).unix_timestamp;
    set_time(&mut f.svm, now + 31 * 86_400);
}

/// How often each path of interest ran, so a run that never reaches them
/// fails instead of passing vacuously.
#[derive(Default, Debug)]
struct Hits {
    paid_approved_over_cap: u64,
    paid_unapproved: u64,
    refused_unapproved_over_cap: u64,
    refused_in_cooldown: u64,
    refused_over_bound: u64,
    settled: u64,
    closed: u64,
}

fn run(c_bps: u16, ops: Vec<Op>, hits: &mut Hits) -> Result<(), TestCaseError> {
    let mut f = Fixture::new();
    f.fund_reserve(1_000_000 * BRL);
    let mut cfg = f.config();
    cfg.coverage_ratio_bps = c_bps;
    cfg.caps.max_claim_per_period = 100_000 * BRL;
    f.write_config(&cfg);
    assert_eq!(f.config().caps.max_claim_per_call, CALL_CAP);
    let mut m = Model {
        agencies: (0..3).map(|_| unique_hash()).collect(),
        brs0: f.state().brs_balance,
        ..Model::default()
    };
    for ag in &m.agencies {
        f.ready_to_register(agency_key(ag));
    }
    // A real clock, so registration starts the claim cooldown (ADR 0038 d6).
    let start = clock(&f.svm).unix_timestamp.max(1_750_000_000);
    set_time(&mut f.svm, start);

    for (step, op) in ops.into_iter().enumerate() {
        let ctx = format!("c {c_bps} step {step} {op:?}");
        let now = clock(&f.svm).unix_timestamp;
        match op {
            Op::Register {
                agency,
                default,
                exit,
            } if m.active.len() < 6 => {
                let args = guarantee_args(m.agencies[agency as usize], default, exit);
                f.register(args.clone())
                    .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                m.active
                    .push((args.k, f.book(&args.k).next_agency_seq - 1, now));
            }
            Op::File {
                g,
                exit,
                frac,
                over,
            } if !m.active.is_empty() => {
                let (k, s, reg_at) = m.active[g % m.active.len()];
                let rec = f.record(&k, s);
                let l = if exit { LEG_EXIT } else { LEG_DEFAULT };
                let (cover, paid, prov) = leg(&rec, l);
                let unprov = cover - paid - prov;
                if rec.status != GUARANTEE_ACTIVE {
                    // Exhausted: nothing left to file against.
                } else if over {
                    // One base unit or more above the unprovisioned cover.
                    let c = Claim::at(k, s, unprov + 1 + frac % CALL_CAP).leg(l);
                    assert_mutav_err(f.file_claim(c), MutavError::ExceedsRemainingCover);
                    hits.refused_over_bound += 1;
                } else if unprov > 0 {
                    let c = Claim::at(k, s, 1 + frac % unprov).leg(l);
                    f.file_claim(c)
                        .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    m.open.push(Open {
                        c,
                        approved: false,
                        in_cooldown: now < reg_at + COVER_ADJUST_CLAIM_COOLDOWN_SECS,
                    });
                }
            }
            Op::Approve { i } if !m.open.is_empty() => {
                let i = i % m.open.len();
                f.approve_claim(m.open[i].c)
                    .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                m.open[i].approved = true;
            }
            Op::Pay { i } if !m.open.is_empty() => {
                let i = i % m.open.len();
                let o = m.open[i];
                next_window(&mut f);
                let res = f.pay_claim(o.c);
                if o.c.amount > CALL_CAP && !o.approved {
                    assert_mutav_err(res, MutavError::ClaimCallCapExceeded);
                    hits.refused_unapproved_over_cap += 1;
                } else if o.in_cooldown && !o.approved {
                    assert_mutav_err(res, MutavError::ClaimNeedsApproval);
                    hits.refused_in_cooldown += 1;
                } else {
                    res.map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    hits.paid_approved_over_cap += (o.c.amount > CALL_CAP) as u64;
                    hits.paid_unapproved += (!o.approved) as u64;
                    m.open.swap_remove(i);
                    m.paid.push(o.c);
                    m.paid_total += o.c.amount;
                }
            }
            Op::Settle { i } if !m.paid.is_empty() => {
                let c = m.paid.swap_remove(i % m.paid.len());
                f.settle_payout(c, unique_hash())
                    .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                assert_mutav_err(f.approve_claim(c), MutavError::ClaimNotFiled);
                hits.settled += 1;
            }
            Op::Close { g } if !m.active.is_empty() => {
                let g = g % m.active.len();
                let (k, s, _) = m.active[g];
                if m.open.iter().any(|o| (o.c.k, o.c.s) == (k, s)) {
                    assert_mutav_err(f.close_guarantee(k, s, CLOSE_VOID), MutavError::OpenClaims);
                } else {
                    close(&mut f, k, s)
                        .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    m.active.swap_remove(g);
                    hits.closed += 1;
                }
            }
            _ => {}
        }
        m.check(&f, &ctx)?;
    }

    // Liveness: every open filing can be approved and paid, and then every
    // guarantee can close.
    while let Some(o) = m.open.pop() {
        if !o.approved {
            f.approve_claim(o.c).unwrap();
        }
        next_window(&mut f);
        f.pay_claim(o.c)
            .map_err(|e| TestCaseError::fail(format!("drain: {:?}", e.err)))?;
        m.paid_total += o.c.amount;
        m.check(&f, "drain")?;
    }
    for (k, s, _) in std::mem::take(&mut m.active) {
        close(&mut f, k, s).map_err(|e| TestCaseError::fail(format!("close: {:?}", e.err)))?;
    }
    m.check(&f, "closed")?;
    let s = f.state();
    prop_assert_eq!((s.provisions, s.remaining_cover_total), (0, 0));
    Ok(())
}

#[test]
fn approved_payments_above_the_cap_keep_the_book_consistent() {
    use proptest::test_runner::{Config, TestRunner};
    use std::cell::RefCell;
    let hits = RefCell::new(Hits::default());
    let mut runner = TestRunner::new(Config {
        cases: 48,
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(
            &(
                MIN_COVERAGE_RATIO_BPS..=MAX_COVERAGE_RATIO_BPS,
                prop::collection::vec(op(), 1..60),
            ),
            |(c_bps, ops)| run(c_bps, ops, &mut hits.borrow_mut()),
        )
        .unwrap();
    let h = hits.into_inner();
    // The paths under test must run, not just be reachable.
    assert!(
        h.paid_approved_over_cap > 0
            && h.paid_unapproved > 0
            && h.refused_unapproved_over_cap > 0
            && h.refused_in_cooldown > 0
            && h.refused_over_bound > 0
            && h.settled > 0
            && h.closed > 0,
        "a path never ran: {h:?}"
    );
    eprintln!("{h:?}");
}
