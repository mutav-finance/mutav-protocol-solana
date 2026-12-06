//! Stateful proptest of the claim book with `approve_claim` above the
//! per-call cap (spec §4 invariants 2 and 3, §5.4; ADR 0014, ADR 0021;
//! round-2 plan item B3). Random sequences of register, file (within and
//! over the leg's unprovisioned cover), approve, pay, settle and close across
//! several guarantees, at a random coverage ratio. After every step:
//!
//! - per leg, `paid ≤ cover` and `provision ≤ cover − paid` (T3c);
//! - `provisions = Σ open provisions`, `remaining_cover_total = Σ remaining
//!   cover` of the active guarantees, `active_guarantees`;
//! - `claims_paid_total = Σ payments = payments-account balance`, and
//!   `brs_balance` fell by exactly that.
//!
//! Unlike `claim_invariants.rs`, proptest shrinks a failure to a minimal
//! sequence, files land above `max_claim_per_call` (R$10k), and an
//! unapproved payment above it must be refused.

use mutav::{constants::*, errors::MutavError, state::Guarantee, ConfigParam};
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
    match leg {
        LEG_DEFAULT => (g.default_cover, g.default_paid, g.provision_default),
        _ => (g.exit_cover, g.exit_paid, g.provision_exit),
    }
}

#[derive(Default)]
struct Model {
    agencies: Vec<[u8; 32]>,
    /// Active guarantees: (id, agency).
    active: Vec<([u8; 32], [u8; 32])>,
    /// Open filings, with whether they were approved.
    open: Vec<(Claim, bool)>,
    /// Paid, unsettled filings.
    paid: Vec<Claim>,
    paid_total: u64,
    brs0: u64,
}

impl Model {
    fn check(&self, f: &Fixture, ctx: &str) -> Result<(), TestCaseError> {
        let s = f.state();
        let mut sum_prov = 0u64;
        for (c, _) in &self.open {
            let x = f.claim_filing(c);
            prop_assert_eq!(x.status, CLAIM_FILED, "{}: filing status", ctx);
            prop_assert_eq!(x.provision, c.amount, "{}: filing provision", ctx);
            sum_prov += x.provision;
        }
        prop_assert_eq!(s.provisions, sum_prov, "{}: provisions", ctx);

        let mut total = 0u64;
        for (id, _) in &self.active {
            let g = f.guarantee(id);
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
                    .filter(|(c, _)| c.id == *id && c.leg == l)
                    .map(|(c, _)| c.amount)
                    .sum();
                prop_assert_eq!(prov, filed, "{}: leg {} provision vs open filings", ctx, l);
            }
            total += remaining_cover(&g);
        }
        prop_assert_eq!(
            s.remaining_cover_total,
            total,
            "{}: remaining_cover_total",
            ctx
        );
        prop_assert_eq!(
            s.active_guarantees as usize,
            self.active.len(),
            "{}: active",
            ctx
        );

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

/// A fresh 31-day window per payment keeps the period cap out of play; the
/// per-call cap is the one under test.
fn next_window(f: &mut Fixture, now: &mut i64) {
    *now += 31 * 86_400;
    set_time(&mut f.svm, *now);
}

/// How often each path of interest ran, so a run that never reaches them
/// fails instead of passing vacuously.
#[derive(Default, Debug)]
struct Hits {
    paid_approved_over_cap: u64,
    refused_unapproved_over_cap: u64,
    refused_over_bound: u64,
    settled: u64,
    closed: u64,
}

fn run(c_bps: u16, ops: Vec<Op>, hits: &mut Hits) -> Result<(), TestCaseError> {
    let mut f = Fixture::new();
    f.fund_reserve(1_000_000 * BRL);
    f.set_config(vec![
        ConfigParam::CoverageRatioBps(c_bps),
        ConfigParam::MaxClaimPerPeriod(100_000 * BRL),
    ])
    .unwrap();
    assert_eq!(f.config().caps.max_claim_per_call, CALL_CAP);
    let mut m = Model {
        agencies: (0..3).map(|_| unique_hash()).collect(),
        brs0: f.state().brs_balance,
        ..Model::default()
    };
    let mut now = clock(&f.svm).unix_timestamp.max(1_750_000_000);

    for (step, op) in ops.into_iter().enumerate() {
        let ctx = format!("c {c_bps} step {step} {op:?}");
        match op {
            Op::Register {
                agency,
                default,
                exit,
            } if m.active.len() < 6 => {
                let ag = m.agencies[agency as usize];
                let args = guarantee_args(ag, default, exit);
                f.register(args.clone())
                    .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                m.active.push((args.id, ag));
            }
            Op::File {
                g,
                exit,
                frac,
                over,
            } if !m.active.is_empty() => {
                let (id, ag) = m.active[g % m.active.len()];
                let l = if exit { LEG_EXIT } else { LEG_DEFAULT };
                let (cover, paid, prov) = leg(&f.guarantee(&id), l);
                let unprov = cover - paid - prov;
                let notice = unique_hash();
                let claim = |amount| Claim {
                    id,
                    agency_id: ag,
                    leg: l,
                    amount,
                    notice,
                };
                if over {
                    // One base unit or more above the unprovisioned cover.
                    let c = claim(unprov + 1 + frac % CALL_CAP);
                    assert_mutav_err(f.file_claim(c), MutavError::ExceedsRemainingCover);
                    hits.refused_over_bound += 1;
                } else if unprov > 0 {
                    let c = claim(1 + frac % unprov);
                    f.file_claim(c)
                        .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    m.open.push((c, false));
                }
            }
            Op::Approve { i } if !m.open.is_empty() => {
                let i = i % m.open.len();
                f.approve_claim(m.open[i].0)
                    .map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                m.open[i].1 = true;
            }
            Op::Pay { i } if !m.open.is_empty() => {
                let i = i % m.open.len();
                let (c, approved) = m.open[i];
                next_window(&mut f, &mut now);
                let res = f.pay_claim(c);
                if c.amount > CALL_CAP && !approved {
                    assert_mutav_err(res, MutavError::ClaimCallCapExceeded);
                    hits.refused_unapproved_over_cap += 1;
                } else {
                    res.map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    hits.paid_approved_over_cap += (c.amount > CALL_CAP) as u64;
                    m.open.swap_remove(i);
                    m.paid.push(c);
                    m.paid_total += c.amount;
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
                let id = m.active[g].0;
                let res = f.close_guarantee(id);
                if m.open.iter().any(|(c, _)| c.id == id) {
                    assert_mutav_err(res, MutavError::OpenClaims);
                } else {
                    res.map_err(|e| TestCaseError::fail(format!("{ctx}: {:?}", e.err)))?;
                    m.active.swap_remove(g);
                    hits.closed += 1;
                }
            }
            _ => {}
        }
        m.check(&f, &ctx)?;
    }

    // Liveness: every open filing can be approved where needed and paid,
    // and then every guarantee can close.
    while let Some((c, approved)) = m.open.pop() {
        if c.amount > CALL_CAP && !approved {
            f.approve_claim(c).unwrap();
        }
        next_window(&mut f, &mut now);
        f.pay_claim(c)
            .map_err(|e| TestCaseError::fail(format!("drain: {:?}", e.err)))?;
        m.paid_total += c.amount;
        m.check(&f, "drain")?;
    }
    for (id, _) in std::mem::take(&mut m.active) {
        f.close_guarantee(id).unwrap();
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
            && h.refused_unapproved_over_cap > 0
            && h.refused_over_bound > 0
            && h.settled > 0
            && h.closed > 0,
        "a path never ran: {h:?}"
    );
    eprintln!("{h:?}");
}
