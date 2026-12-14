//! Model-based property tests for the `adjust_cover` lifecycle (spec §5.2;
//! ADR 0032): random sequences of propose / finalize / cancel interleaved with
//! register, file, pay, close, config changes, pause, freeze, forced modes,
//! role changes and clock warps (forward and back), checked step by step
//! against a reference model.
//!
//! Every instruction's result (Ok or the exact error) must equal the model's
//! prediction, and after every step the invariants A0–A11 hold. Each case
//! ends with a wind-down to an empty book. The runs also count outcomes so a
//! vacuous run (no finalize, a refusal never reached) fails. A claim filed
//! within `COVER_ADJUST_CLAIM_COOLDOWN_SECS` of an adjustment's proposal is
//! refused without the protocol admin's approval, then approved and paid
//! (audit #3 NEW-R1-1).
//!
//! `MUTAV_MODEL_CASES` (default 128) sets the short run's cases,
//! `MUTAV_MODEL_LONG_CASES` (default 40) the long run's,
//! `MUTAV_MODEL_HUGE_CASES` (default 64) the near-overflow run's.
//! `MUTAV_MODEL_SEED` picks the seed; CI runs the default and 11, and every
//! required outcome must be reached on both.

use std::{cell::RefCell, collections::BTreeMap};

use litesvm::types::TransactionResult;
use mutav::state::PendingAdjustment;
use mutav::{
    constants::*, coverage::coverage_required_saturating, errors::MutavError, hashing::agency_key,
    state::Guarantee, AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use proptest::{
    prelude::*,
    sample::Index,
    strategy::{Union, ValueTree},
    test_runner::{
        Config, FileFailurePersistence, RngAlgorithm, TestCaseError, TestError, TestRng, TestRunner,
    },
};
use solana_instruction::error::InstructionError;
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction_error::TransactionError;

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;
/// The rental product's timings: `product_v1()`'s `adjust_interval_secs`,
/// `adjust_window_secs` (= `adjust_proposal_lifetime_secs`) and
/// `adjust_delay_secs` (checked in `oracles_self_check`).
const YEAR: i64 = 365 * DAY;
const WINDOW: i64 = 30 * DAY;
const DELAY: i64 = 48 * 3_600;
const VALID: i64 = MAX_COVER_ADJUST_VALIDITY_SECS;
const COOLDOWN: i64 = COVER_ADJUST_CLAIM_COOLDOWN_SECS;
/// The claim caps, set high enough never to bind.
const CLAIM_CAP: u64 = 1_000_000 * BRL;
/// `test_caps().max_tvl`: the bound of the stress buffer.
const MAX_TVL: u64 = 100_000 * BRL;
const MAX_LIVE: usize = 6;

// ---------------------------------------------------------------------------
// Oracles
// ---------------------------------------------------------------------------

/// `⌊old × (10,000 + cap) / 10,000⌋` in u128.
fn oracle128(old: u64, cap: u16) -> u128 {
    (old as u128) * (10_000 + cap as u128) / 10_000
}

/// [`oracle128`], saturated to `u64::MAX` (where the program's own
/// `max_adjusted_cover` fails with `MathOverflow`).
fn oracle(old: u64, cap: u16) -> u64 {
    oracle128(old, cap).min(u64::MAX as u128) as u64
}

/// Naive window check: some `k` in `1..=200` with
/// `anchor + k·Y ≤ now < anchor + k·Y + W`, later than the anniversary of
/// `last`. Fails closed where the program's i64 subtraction would overflow.
fn naive_window(anchor: i64, last: i64, now: i64) -> bool {
    if now.checked_sub(anchor).is_none() || last.checked_sub(anchor).is_none() {
        return false;
    }
    let (a, l, n) = (anchor as i128, last as i128, now as i128);
    let last_k = (1..=200i128)
        .filter(|k| a + k * YEAR as i128 <= l.max(a))
        .max()
        .unwrap_or(0);
    (1..=200i128).any(|k| {
        let start = a + k * YEAR as i128;
        start <= n && n < start + WINDOW as i128 && k > last_k
    })
}

fn cov(total: u64, c: u16, provisions: u64, stress: u64) -> u64 {
    coverage_required_saturating(total, c, provisions, stress)
}

fn code(e: MutavError) -> u32 {
    anchor_lang::error::ERROR_CODE_OFFSET + e as u32
}

/// The program's custom error code, or `u32::MAX` for any other failure.
fn result_code(res: &TransactionResult) -> Result<(), u32> {
    match res {
        Ok(_) => Ok(()),
        Err(f) => match &f.err {
            TransactionError::InstructionError(_, InstructionError::Custom(c)) => Err(*c),
            _ => Err(u32::MAX),
        },
    }
}

fn logs(res: &TransactionResult) -> String {
    match res {
        Ok(m) => m.logs.join("\n"),
        Err(f) => format!("{:?}\n{}", f.err, f.meta.logs.join("\n")),
    }
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Bump {
    /// `old + ⌊old × bps / 10,000⌋`.
    Bps(u16),
    /// Exactly the cap.
    Cap,
    /// One unit above the cap.
    CapPlus1,
    /// `old − ⌊old × bps / 10,000⌋`: a decrease (the lower bound).
    Down(u16),
    /// One unit below `old`.
    Minus1,
}

/// What changes during a proposal's delay, so the finalize re-check (T1d)
/// refuses it.
#[derive(Clone, Copy, Debug)]
enum Disturb {
    /// A claim filed on the guarantee: `OpenClaims`.
    File,
    /// A claim filed and paid: `GuaranteeHasPayments`.
    FileAndPay,
    Pause,
    /// The stored mode forced to under-covered.
    ForceUnder,
    /// The free capital used up, then c raised to 1.0: an under-covered
    /// snapshot under a Normal stored mode.
    RaiseRatio,
    Freeze,
    /// The cap set to 0.
    CapOff,
    /// The cap lowered to 1 bp.
    CapLower,
    /// The cap's date moved into the past.
    Expire,
    /// The per-guarantee cap lowered to R$5k.
    PerGuaranteeCap,
    /// The free capital used up by new registrations.
    UseCapital,
}

/// A registration sized against the live config, not a fixed amount.
#[derive(Clone, Copy, Debug)]
enum Rel {
    /// Exactly the per-guarantee cap.
    AtCap,
    /// One unit over the per-guarantee cap.
    CapPlus1,
    /// The largest cover the free capital allows (at most the cap).
    Free,
    /// 70% of `Free`: room left for an adjustment under the caps.
    Near,
    /// `u64::MAX + 1` in total: the legs' sum overflows.
    SumOverflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Operator,
    OldOperator,
    Pauser,
    Guardian,
    RemovedGuardian,
    Admin,
    Stranger,
}

#[derive(Clone, Copy, Debug)]
enum Warp {
    By(i64),
    Back(i64),
    /// `pending_at + DELAY + off` of the target.
    PendingDelay(i64),
    /// `pending_at + WINDOW + off` of the target.
    PendingWindow(i64),
    /// `anchor + k·YEAR + off` of the target.
    Anniversary(i64, i64),
}

#[derive(Clone, Copy, Debug)]
enum Amount {
    Unprovisioned,
    OneOver,
    Percent(u8),
}

#[derive(Clone, Copy, Debug)]
enum Until {
    Zero,
    NowMinus1,
    Now,
    Latest,
    LatestPlus1,
}

#[derive(Clone, Debug)]
enum Op {
    Warp(Warp, Index),
    Propose(Index, Bump, Bump, bool),
    Finalize(Index),
    /// The yearly flow in one op, each sub-step checked like the others: on
    /// an adjusted guarantee warp into its next window (`+ jitter`), date
    /// the cap, propose, wait `DELAY + jitter`, finalize.
    Cycle(Index, Bump, Bump, i64),
    /// Finalize a given guarantee (only built by `Cycle`).
    FinalizeAt(usize),
    /// `Cycle` with the cap's full step, disturbed during the delay: the
    /// finalize, the undo of the disturbance, the finalize again, and a
    /// cancel by `Who` (or a close, for `None`) if the proposal still stands.
    Disturbed(Index, Disturb, Option<Who>),
    /// Revoke a role (the operator handed over, the pauser revoked, the
    /// guardian dropped) if it still stands, then cancel with its old key.
    CancelRevoked(Index, Who),
    Cancel(Index, Who),
    Register(u64, u64),
    /// A large registration: the `Rel` total, `pct` % of it on the default
    /// leg.
    RegisterRel(Rel, u8),
    File(Index, bool, Amount),
    Pay(Index, i8),
    Close(Index),
    SetCap(u16),
    SetUntil(Until),
    SetPerGuaranteeCap(u64),
    SetRatio(u16),
    SetStress(u64),
    Pause,
    Unpause,
    Freeze(bool),
    ForceStoredMode(bool),
    Refresh,
    RevokePauser,
    HandoverOperator,
    DropGuardian,
}

#[derive(Clone, Copy)]
struct Weights {
    warp: u32,
    propose: u32,
    finalize: u32,
    cycle: u32,
    cancel: u32,
    register: u32,
    file: u32,
    pay: u32,
    close: u32,
    set_ratio_stress: u32,
    misc: u32,
    big: u32,
    disturb: u32,
}

const SHORT: Weights = Weights {
    warp: 35,
    propose: 15,
    finalize: 15,
    cycle: 12,
    cancel: 10,
    register: 8,
    file: 5,
    pay: 5,
    close: 3,
    set_ratio_stress: 2,
    misc: 2,
    big: 1,
    disturb: 40,
};

const LONG: Weights = Weights {
    warp: 20,
    propose: 12,
    finalize: 12,
    cycle: 36,
    cancel: 8,
    register: 12,
    file: 10,
    pay: 10,
    close: 6,
    set_ratio_stress: 4,
    misc: 2,
    big: 2,
    disturb: 30,
};

/// Near the u64 edge: a whale reserve, no claims (their payments would
/// mint past the supply), mostly large registrations and adjustments.
const HUGE: Weights = Weights {
    warp: 15,
    propose: 15,
    finalize: 10,
    cycle: 40,
    cancel: 4,
    register: 0,
    file: 0,
    pay: 0,
    close: 8,
    set_ratio_stress: 1,
    misc: 1,
    big: 10,
    disturb: 0,
};

fn bump() -> impl Strategy<Value = Bump> {
    prop_oneof![
        2 => (0u16..=1_100).prop_map(Bump::Bps),
        5 => Just(Bump::Cap),
        1 => Just(Bump::CapPlus1),
        1 => prop_oneof![(1u16..=1_000).prop_map(Bump::Down), Just(Bump::Minus1)],
    ]
}

fn who() -> impl Strategy<Value = Who> {
    use Who::*;
    prop::sample::select(vec![
        Operator,
        OldOperator,
        Pauser,
        Guardian,
        RemovedGuardian,
        Admin,
        Stranger,
    ])
}

fn warp() -> impl Strategy<Value = Warp> {
    prop_oneof![
        1 => Just(Warp::By(1)),
        1 => Just(Warp::By(DELAY - 1)),
        3 => Just(Warp::By(DELAY)),
        6 => (-1i64..=1).prop_map(Warp::PendingDelay),
        2 => (-1i64..=1).prop_map(Warp::PendingWindow),
        3 => (
            1i64..=3,
            prop::sample::select(vec![-1, 0, 1, WINDOW - 1, WINDOW])
        )
            .prop_map(|(k, o)| Warp::Anniversary(k, o)),
        2 => (0i64..=20 * DAY).prop_map(Warp::By),
        1 => (0i64..=400 * DAY).prop_map(Warp::By),
        1 => (1i64..=40 * DAY).prop_map(Warp::Back),
    ]
}

/// A cover in `lo..=5k BRL`, often exactly 5k (to reach the gates).
fn big(lo: u64) -> impl Strategy<Value = u64> {
    prop_oneof![Just(5_000 * BRL), lo..=5_000 * BRL]
}

fn op(w: Weights) -> BoxedStrategy<Op> {
    let ix = any::<Index>;
    let arms: Vec<(u32, BoxedStrategy<Op>)> = vec![
        (
            w.warp,
            (warp(), ix()).prop_map(|(k, i)| Op::Warp(k, i)).boxed(),
        ),
        (
            w.propose,
            (ix(), bump(), bump(), prop::bool::weighted(0.05))
                .prop_map(|(i, d, e, old)| Op::Propose(i, d, e, old))
                .boxed(),
        ),
        (w.finalize, ix().prop_map(Op::Finalize).boxed()),
        (
            w.cycle,
            (
                ix(),
                bump(),
                bump(),
                prop_oneof![Just(0i64), 0i64..=2 * DAY],
            )
                .prop_map(|(i, d, e, j)| Op::Cycle(i, d, e, j))
                .boxed(),
        ),
        (
            w.cancel,
            (ix(), who()).prop_map(|(i, s)| Op::Cancel(i, s)).boxed(),
        ),
        (
            w.register,
            (big(1), big(0))
                .prop_map(|(d, e)| Op::Register(d, e))
                .boxed(),
        ),
        (
            w.file,
            (
                ix(),
                any::<bool>(),
                prop_oneof![
                    3 => Just(Amount::Unprovisioned),
                    1 => Just(Amount::OneOver),
                    2 => (0u8..=100).prop_map(Amount::Percent),
                ],
            )
                .prop_map(|(i, exit, a)| Op::File(i, exit, a))
                .boxed(),
        ),
        (
            w.pay,
            (
                ix(),
                prop_oneof![3 => Just(0i8), 1 => Just(1i8), 1 => Just(-1i8)],
            )
                .prop_map(|(i, d)| Op::Pay(i, d))
                .boxed(),
        ),
        (w.close, ix().prop_map(Op::Close).boxed()),
        (
            w.disturb,
            (
                ix(),
                prop::sample::select(vec![
                    Disturb::File,
                    Disturb::FileAndPay,
                    Disturb::Pause,
                    Disturb::ForceUnder,
                    Disturb::RaiseRatio,
                    Disturb::Freeze,
                    Disturb::CapOff,
                    Disturb::CapLower,
                    Disturb::Expire,
                    Disturb::PerGuaranteeCap,
                    Disturb::UseCapital,
                ]),
                prop::option::weighted(0.75, who()),
            )
                .prop_map(|(i, d, w)| Op::Disturbed(i, d, w))
                .boxed(),
        ),
        (
            w.cancel / 4,
            (
                ix(),
                prop::sample::select(vec![Who::OldOperator, Who::Pauser, Who::RemovedGuardian]),
            )
                .prop_map(|(i, w)| Op::CancelRevoked(i, w))
                .boxed(),
        ),
        (
            w.big,
            (
                prop_oneof![
                    3 => Just(Rel::AtCap),
                    1 => Just(Rel::CapPlus1),
                    3 => Just(Rel::Free),
                    3 => Just(Rel::Near),
                    1 => Just(Rel::SumOverflow),
                ],
                prop_oneof![3 => Just(50u8), 1 => Just(0u8), 1 => Just(100u8), 1 => 0u8..=100],
            )
                .prop_map(|(r, p)| Op::RegisterRel(r, p))
                .boxed(),
        ),
        (
            w.misc + 1,
            prop_oneof![0u16..=1_000, Just(0u16), Just(5_000u16), Just(5_001u16)]
                .prop_map(Op::SetCap)
                .boxed(),
        ),
        (
            w.misc + 5,
            prop::sample::select(vec![
                Until::Zero,
                Until::NowMinus1,
                Until::Now,
                Until::Latest,
                Until::Latest,
                Until::Latest,
                Until::LatestPlus1,
            ])
            .prop_map(Op::SetUntil)
            .boxed(),
        ),
        (
            w.misc,
            prop::sample::select(vec![5_000, 8_000, 10_000, 11_000, 30_000])
                .prop_map(|v: u64| Op::SetPerGuaranteeCap(v * BRL))
                .boxed(),
        ),
        (
            w.set_ratio_stress,
            prop::sample::select(vec![1_000u16, 2_500, 5_000, 10_000])
                .prop_map(Op::SetRatio)
                .boxed(),
        ),
        (
            w.set_ratio_stress,
            prop::sample::select(vec![0, 5_000 * BRL])
                .prop_map(Op::SetStress)
                .boxed(),
        ),
        // The gates (pause, freeze, a stored under-covered mode) are sticky:
        // they are set rarely and lifted often, so a case spends most of its
        // steps where an adjustment can pass.
        (1, Just(Op::Pause).boxed()),
        (w.misc + 3, Just(Op::Unpause).boxed()),
        (3, Just(Op::Freeze(true)).boxed()),
        (w.misc + 3, Just(Op::Freeze(false)).boxed()),
        (1, Just(Op::ForceStoredMode(true)).boxed()),
        (w.misc, Just(Op::ForceStoredMode(false)).boxed()),
        (w.misc + 3, Just(Op::Refresh).boxed()),
        (1, Just(Op::RevokePauser).boxed()),
        (1, Just(Op::HandoverOperator).boxed()),
        (1, Just(Op::DropGuardian).boxed()),
    ];
    Union::new_weighted(arms.into_iter().filter(|(w, _)| *w > 0).collect()).boxed()
}

#[derive(Clone, Debug)]
struct Setup {
    fund: u64,
    c: u16,
    cap: u16,
    stress: u64,
    /// The per-guarantee cap, when not `test_caps()`'s.
    per_g: Option<u64>,
}

fn setup() -> impl Strategy<Value = Setup> {
    (
        prop_oneof![Just(20_000 * BRL), 20_000 * BRL..=200_000 * BRL],
        prop::sample::select(vec![1_000u16, 2_500, 5_000, 10_000]),
        prop::sample::select(vec![0u16, 1, 450, 450, 1_000, 5_000, 5_000]),
        prop::sample::select(vec![0, 5_000 * BRL]),
    )
        .prop_map(|(fund, c, cap, stress)| Setup {
            fund,
            c,
            cap,
            stress,
            per_g: None,
        })
}

/// A whale reserve (u64::MAX / 8 BRS at c = 0.10) under a per-guarantee cap
/// of ¾ u64::MAX: a guarantee can be large enough that `old × (1 + cap)`
/// leaves u64, and two legs or two guarantees can overflow their sums.
fn huge_setup() -> impl Strategy<Value = Setup> {
    (Just(1_000u16), prop::sample::select(vec![450u16, 5_000])).prop_map(|(c, cap)| Setup {
        fund: u64::MAX / 8,
        c,
        cap,
        stress: 0,
        per_g: Some(u64::MAX / 4 * 3),
    })
}

// ---------------------------------------------------------------------------
// The reference model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Pending {
    d: u64,
    e: u64,
    refs: [u8; 32],
    at: i64,
}

#[derive(Clone, Debug)]
struct MG {
    /// The record address `(agency_key, agency_seq)`.
    k: [u8; 16],
    s: u32,
    agency: [u8; 32],
    refs: [u8; 32],
    d: u64,
    e: u64,
    dp: u64,
    ep: u64,
    dprov: u64,
    eprov: u64,
    open: u16,
    active: bool,
    /// Every leg fully paid: `pay_claim` set `EXHAUSTED`.
    exhausted: bool,
    /// `record_liability_end` ran (wind-down only): status `ENDED`.
    ended: bool,
    closed_at: i64,
    close_reason: u8,
    pending: Option<Pending>,
    adjusted_at: i64,
    anchor: i64,
}

impl MG {
    fn remaining(&self) -> u64 {
        (self.d - self.dp) + (self.e - self.ep)
    }
}

/// The guarantee fields the model predicts.
#[derive(Debug, PartialEq, Eq)]
struct GView {
    refs: [u8; 32],
    covers: (u64, u64),
    paid: (u64, u64),
    prov: (u64, u64),
    open: u16,
    status: u8,
    closed_at: i64,
    close_reason: u8,
    adjusted_at: i64,
    anchor: i64,
    pending: (u64, u64, [u8; 32], i64),
}

/// The record `g` and its `PendingAdjustment` `p` as the model sees them.
fn view(g: &Guarantee, p: Option<&PendingAdjustment>) -> GView {
    GView {
        refs: g.refs_root,
        covers: (g.legs[0].cover, g.legs[1].cover),
        paid: (g.legs[0].paid, g.legs[1].paid),
        prov: (g.legs[0].provision, g.legs[1].provision),
        open: g.open_claims,
        status: g.status,
        closed_at: g.closed_at.into(),
        close_reason: g.close_reason,
        adjusted_at: g.cover_adjusted_at.into(),
        anchor: g.cover_anniversary_at.into(),
        pending: p.map_or((0, 0, [0; 32], 0), |p| {
            (p.covers[0], p.covers[1], p.refs_root, p.pending_at.into())
        }),
    }
}

impl MG {
    fn view(&self) -> GView {
        let p = self.pending.as_ref();
        GView {
            refs: self.refs,
            covers: (self.d, self.e),
            paid: (self.dp, self.ep),
            prov: (self.dprov, self.eprov),
            open: self.open,
            status: if !self.active {
                GUARANTEE_CLOSED
            } else if self.exhausted {
                GUARANTEE_EXHAUSTED
            } else if self.ended {
                GUARANTEE_ENDED
            } else {
                GUARANTEE_ACTIVE
            },
            closed_at: self.closed_at,
            close_reason: self.close_reason,
            adjusted_at: self.adjusted_at,
            anchor: self.anchor,
            pending: p.map_or((0, 0, [0; 32], 0), |p| (p.d, p.e, p.refs, p.at)),
        }
    }

    /// The layout record `(k, s)`.
    fn ks(&self) -> ([u8; 16], u32) {
        (self.k, self.s)
    }
}

#[derive(Clone, Debug)]
struct Filing {
    g: usize,
    leg: u8,
    amount: u64,
    notice: [u8; 32],
    open: bool,
    filed_at: i64,
    /// The protocol admin approved its exact amount (`approve_claim`).
    approved: bool,
}

#[derive(Clone, Debug)]
struct Model {
    now: i64,
    cap: u16,
    until: i64,
    until_written_at: i64,
    per_g_cap: u64,
    c: u16,
    stress: u64,
    paused: bool,
    frozen: bool,
    under: bool,
    funded: u64,
    paid_total: u64,
    total: u64,
    provisions: u64,
    pauser_set: bool,
    removed_is_guardian: bool,
    gs: Vec<MG>,
    filings: Vec<Filing>,
}

type Pred = Result<(), (MutavError, &'static str)>;

impl Model {
    fn brs(&self) -> u64 {
        self.funded - self.paid_total
    }

    fn cov_now(&self) -> u64 {
        cov(self.total, self.c, self.provisions, self.stress)
    }

    /// The mode `refresh` stores, under the current config.
    fn refresh_mode(&self) -> bool {
        let stable = if self.frozen { 0 } else { self.brs() };
        stable < self.cov_now()
    }

    fn entry_checks(&self) -> Pred {
        use MutavError::*;
        if self.paused {
            return Err((Paused, ""));
        }
        if self.under {
            return Err((UnderCovered, "(mode)"));
        }
        if self.frozen {
            return Err((ReserveFrozen, ""));
        }
        if self.brs() < self.cov_now() {
            return Err((UnderCovered, "(snapshot)"));
        }
        Ok(())
    }

    /// `check_step`: the rules an adjustment must meet now. Returns the new
    /// remaining cover total.
    fn check_step(&self, g: &MG, nd: u64, ne: u64) -> Result<u64, (MutavError, &'static str)> {
        use MutavError::*;
        self.entry_checks()?;
        if !g.active || g.exhausted {
            return Err((GuaranteeNotActive, ""));
        }
        if g.open > 0 {
            return Err((OpenClaims, ""));
        }
        if g.dp > 0 || g.ep > 0 {
            return Err((GuaranteeHasPayments, ""));
        }
        if self.cap == 0 {
            return Err((CoverAdjustmentOff, ""));
        }
        if self.now > self.until {
            return Err((CoverAdjustmentCapExpired, ""));
        }
        for (old, new) in [(g.d, nd), (g.e, ne)] {
            if old > new {
                return Err((CoverAdjustmentOutOfBounds, "(down)"));
            }
            if oracle128(old, self.cap) > u64::MAX as u128 {
                return Err((MathOverflow, "(leg)"));
            }
            if new > oracle(old, self.cap) {
                return Err((CoverAdjustmentOutOfBounds, ""));
            }
        }
        let Some(new_total) = nd.checked_add(ne) else {
            return Err((MathOverflow, "(sum)"));
        };
        if new_total <= g.d + g.e {
            return Err((CoverAdjustmentOutOfBounds, "(total)"));
        }
        if new_total > self.per_g_cap {
            return Err((GuaranteeCapExceeded, ""));
        }
        let Some(after) = self.total.checked_add(new_total - g.d - g.e) else {
            return Err((MathOverflow, "(total)"));
        };
        if cov(after, self.c, self.provisions, self.stress) > self.brs() {
            return Err((InsufficientFreeCapital, ""));
        }
        Ok(after)
    }

    fn can_cancel(&self, who: Who) -> bool {
        match who {
            Who::Operator | Who::Guardian => true,
            Who::Pauser => self.pauser_set,
            Who::RemovedGuardian => self.removed_is_guardian,
            Who::OldOperator | Who::Admin | Who::Stranger => false,
        }
    }

    /// `validate_config` on the config after a `set_config`.
    fn valid(&self, m: &Model) -> Pred {
        let ok = (MIN_COVERAGE_RATIO_BPS..=MAX_COVERAGE_RATIO_BPS).contains(&m.c)
            && m.stress <= MAX_TVL
            && m.per_g_cap > 0
            && m.cap <= MAX_COVER_ADJUST_BPS
            && (0..=self.now + VALID).contains(&m.until);
        if ok {
            Ok(())
        } else {
            Err((MutavError::InvalidParameter, ""))
        }
    }
}

// ---------------------------------------------------------------------------
// The harness
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Stats {
    outcomes: BTreeMap<String, u64>,
    steps: u64,
    cases: u64,
}

impl Stats {
    fn hit(&mut self, key: String) {
        *self.outcomes.entry(key).or_default() += 1;
    }
    fn get(&self, key: &str) -> u64 {
        self.outcomes.get(key).copied().unwrap_or(0)
    }
}

struct H<'a> {
    f: Fixture,
    m: Model,
    guardian: Keypair,
    removed: Keypair,
    old_op: Keypair,
    stranger: Keypair,
    /// An operator handover happened: `old_op` held the role once.
    handed_over: bool,
    stats: &'a RefCell<Stats>,
    trace: Vec<String>,
}

macro_rules! check {
    ($h:expr, $cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err(TestCaseError::fail(format!(
                "{}\ntrace:\n{}",
                format!($($arg)+),
                $h.trace.join("\n")
            )));
        }
    };
}

type R = Result<(), TestCaseError>;

impl<'a> H<'a> {
    fn new(s: &Setup, stats: &'a RefCell<Stats>) -> Self {
        let mut f = Fixture::new();
        set_time(&mut f.svm, T0);
        f.fund_reserve(s.fund);
        f.set_config(vec![
            ReserveParam::MaxClaimPerCall(CLAIM_CAP),
            ReserveParam::MaxClaimPerPeriod(CLAIM_CAP),
            ReserveParam::CoverageRatioBps(s.c),
            ReserveParam::MaxCoverAdjustBps(s.cap),
            ReserveParam::StressBuffer(s.stress),
            ReserveParam::MaxCoverAdjustUntil(T0 + VALID),
            ReserveParam::MaxCoverPerGuarantee(
                s.per_g.unwrap_or(test_caps().max_cover_per_guarantee),
            ),
        ])
        .expect("setup config");
        let (guardian, removed, old_op, stranger) = (
            Keypair::new(),
            Keypair::new(),
            Keypair::new(),
            Keypair::new(),
        );
        f.svm
            .airdrop(&stranger.pubkey(), 1_000_000_000)
            .expect("airdrop");
        let admin = f.admin.insecure_clone();
        let ix = f.set_guardians_ix(
            &admin.pubkey(),
            [guardian.pubkey(), removed.pubkey(), Default::default()],
        );
        f.send(ix, &admin).expect("guardians");
        let m = Model {
            now: T0,
            cap: s.cap,
            until: T0 + VALID,
            until_written_at: T0,
            per_g_cap: s.per_g.unwrap_or(test_caps().max_cover_per_guarantee),
            c: s.c,
            stress: s.stress,
            paused: false,
            frozen: false,
            under: false,
            funded: s.fund + LOCKED_MIN_SHARES,
            paid_total: 0,
            total: 0,
            provisions: 0,
            pauser_set: true,
            removed_is_guardian: true,
            gs: vec![],
            filings: vec![],
        };
        Self {
            f,
            m,
            guardian,
            removed,
            old_op,
            stranger,
            handed_over: false,
            stats,
            trace: vec![],
        }
    }

    fn key(&self, w: Who) -> Keypair {
        match w {
            Who::Operator => self.f.operator.insecure_clone(),
            Who::OldOperator => self.old_op.insecure_clone(),
            Who::Pauser => self.f.pauser.insecure_clone(),
            Who::Guardian => self.guardian.insecure_clone(),
            Who::RemovedGuardian => self.removed.insecure_clone(),
            Who::Admin => self.f.admin.insecure_clone(),
            Who::Stranger => self.stranger.insecure_clone(),
        }
    }

    fn raws(&self) -> Vec<Vec<u8>> {
        let p = &self.f.pdas;
        let mut v = vec![
            self.f.raw(&p.config),
            self.f.raw(&p.state),
            self.f.raw(&p.reserve),
        ];
        for g in &self.m.gs {
            let (k, s) = g.ks();
            v.push(self.f.raw(&record_pda(&p.config, &k, s)));
            v.push(self.f.raw(&book_pda(&p.config, &k)));
            let pending = self.f.svm.get_account(&adjustment_pda(&p.config, &k, s));
            v.push(pending.map(|a| a.data).unwrap_or_default());
        }
        v
    }

    /// Compares a result with the prediction (A0 on a refusal) and counts it.
    fn expect(&mut self, what: &str, pred: Pred, res: TransactionResult, raws: Vec<Vec<u8>>) -> R {
        let key = match pred {
            Ok(()) => format!("{what}:ok"),
            Err((e, d)) => format!("{what}:{e:?}{d}"),
        };
        self.stats.borrow_mut().hit(key.clone());
        let want = pred.map_err(|(e, d)| match (e, d) {
            // The `PendingAdjustment` exists: its `init` refuses first
            // (System `AccountAlreadyInUse`, custom 0).
            (MutavError::AdjustmentPending, _) => 0,
            // None exists: Anchor cannot load it.
            (MutavError::AdjustmentNotReady, "(none)") => {
                anchor_lang::error::ErrorCode::AccountNotInitialized as u32
            }
            _ => code(e),
        });
        let got = result_code(&res);
        check!(
            self,
            got == want,
            "{what}: predicted {key} ({want:?}), got {got:?}\nlogs:\n{}",
            logs(&res)
        );
        if got.is_err() {
            check!(self, self.raws() == raws, "A0: {what} refused but wrote");
        }
        Ok(())
    }

    fn set_config(&mut self, what: &str, params: Vec<ReserveParam>, next: Model) -> R {
        let raws = self.raws();
        let pred = self.m.valid(&next);
        let res = self.f.set_config(params);
        self.expect(what, pred, res, raws)?;
        if pred.is_ok() {
            // The bundled refresh runs first, under the old config.
            let under = self.m.refresh_mode();
            self.m = next;
            self.m.under = under;
        }
        Ok(())
    }

    fn step(&mut self, op: &Op) -> R {
        self.trace.push(format!("{op:?}"));
        self.stats.borrow_mut().steps += 1;
        let before: Vec<(u64, u64)> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
        let mut finalized: Option<usize> = None;
        let n = self.m.gs.len();
        let now = self.m.now;
        match *op {
            Op::Warp(k, ref i) => {
                let g = match k {
                    Warp::Anniversary(..) => self.pick(i, |g| g.anchor != 0),
                    _ => self.pick(i, |g| g.pending.is_some()),
                }
                .map(|gi| &self.m.gs[gi]);
                let pending_at = g.and_then(|g| g.pending.as_ref().map(|p| p.at));
                let anchor = g.map(|g| g.anchor).filter(|a| *a != 0);
                let t = match k {
                    Warp::By(d) => now + d,
                    Warp::Back(d) => now - d,
                    Warp::PendingDelay(o) => pending_at.map_or(now + 1, |p| p + DELAY + o),
                    Warp::PendingWindow(o) => pending_at.map_or(now + 1, |p| p + WINDOW + o),
                    Warp::Anniversary(k, o) => anchor.map_or(now + 1, |a| a + k * YEAR + o),
                };
                set_time(&mut self.f.svm, t);
                self.m.now = t;
            }
            Op::Propose(ref i, bd, be, by_old) => {
                // Mostly an active guarantee; one in five draws from all.
                let any = i.index(5) == 0;
                let Some(gi) = self.pick(i, |g| g.active && !any) else {
                    return Ok(());
                };
                let g = self.m.gs[gi].clone();
                let leg = |old: u64, b: Bump| match b {
                    Bump::Bps(bps) => {
                        old.saturating_add(((old as u128 * bps as u128) / 10_000) as u64)
                    }
                    Bump::Cap => oracle(old, self.m.cap),
                    Bump::CapPlus1 => oracle(old, self.m.cap).saturating_add(1),
                    Bump::Down(bps) => old - ((old as u128 * bps as u128) / 10_000) as u64,
                    Bump::Minus1 => old.saturating_sub(1),
                };
                let (nd, ne) = (leg(g.d, bd), leg(g.e, be));
                // Anchor creates the `PendingAdjustment` before any
                // constraint: an existing one refuses first.
                let pred = if g.pending.is_some() {
                    Err((MutavError::AdjustmentPending, ""))
                } else if by_old {
                    Err((MutavError::Unauthorized, ""))
                } else if now > u32::MAX as i64 {
                    Err((MutavError::MathOverflow, "(ts)"))
                } else if g.anchor != 0 && !naive_window(g.anchor, g.adjusted_at, now) {
                    Err((MutavError::CoverAdjustTooSoon, ""))
                } else {
                    self.m.check_step(&g, nd, ne).map(|_| ())
                };
                let refs = unique_hash();
                let (k, s) = g.ks();
                let args = AdjustCoverArgs {
                    agency_key: k,
                    agency_seq: s,
                    covers: [nd, ne, 0, 0],
                    refs_root: refs,
                };
                let signer = if by_old {
                    self.old_op.insecure_clone()
                } else {
                    self.f.operator.insecure_clone()
                };
                let raws = self.raws();
                let ix = self
                    .f
                    .adjust_cover_ix(&signer.pubkey(), &self.f.payer.pubkey(), args);
                let res = self.f.send(ix, &signer);
                self.expect("propose", pred, res, raws)?;
                if pred.is_ok() {
                    self.m.gs[gi].pending = Some(Pending {
                        d: nd,
                        e: ne,
                        refs,
                        at: now,
                    });
                }
            }
            Op::Cycle(ref i, bd, be, jitter) => {
                self.trace.pop();
                self.trace.push(format!("{op:?} ->"));
                let any = i.index(5) == 0;
                let Some(gi) = self.pick(i, |g| g.active && !any) else {
                    return Ok(());
                };
                // The yearly flow: wait for the next anniversary's window,
                // the admin posts the index, the operator proposes.
                let g = &self.m.gs[gi];
                if g.anchor != 0 {
                    let last_k = (g.adjusted_at - g.anchor).max(0) / YEAR;
                    let t = g.anchor + (last_k + 1) * YEAR + jitter;
                    if t > self.m.now {
                        let by = t - self.m.now;
                        self.step(&Op::Warp(Warp::By(by), i.clone()))?;
                    }
                }
                self.step(&Op::SetUntil(Until::Latest))?;
                self.step(&Op::Propose(i.clone(), bd, be, false))?;
                if self.m.gs[gi].pending.as_ref().map(|p| p.at) == Some(self.m.now) {
                    self.step(&Op::Warp(Warp::By(DELAY + jitter), i.clone()))?;
                    self.step(&Op::FinalizeAt(gi))?;
                }
                return Ok(());
            }
            Op::CancelRevoked(ref i, who) => {
                self.trace.pop();
                self.trace.push(format!("{op:?} ->"));
                match who {
                    Who::OldOperator if !self.handed_over => self.step(&Op::HandoverOperator)?,
                    Who::Pauser => self.step(&Op::RevokePauser)?,
                    Who::RemovedGuardian => self.step(&Op::DropGuardian)?,
                    _ => {}
                }
                // A missing `PendingAdjustment` refuses before the signer is
                // checked: propose one first, so the revoked role meets a
                // real proposal.
                let none = !self.m.gs.iter().any(|g| g.pending.is_some());
                if let Some(gi) = self.pick(i, |g| g.active).filter(|_| none) {
                    let (at, g) = (idx(gi, self.m.gs.len()), &self.m.gs[gi]);
                    if g.anchor != 0 {
                        let last_k = (g.adjusted_at - g.anchor).max(0) / YEAR;
                        let t = g.anchor + (last_k + 1) * YEAR;
                        if t > self.m.now {
                            self.step(&Op::Warp(Warp::By(t - self.m.now), at.clone()))?;
                        }
                    }
                    self.step(&Op::SetUntil(Until::Latest))?;
                    self.step(&Op::Propose(at, Bump::Bps(1), Bump::Bps(1), false))?;
                }
                return self.step(&Op::Cancel(i.clone(), who));
            }
            Op::Disturbed(ref i, d, who) => {
                self.trace.pop();
                self.trace.push(format!("{op:?} ->"));
                return self.disturbed(i, d, who);
            }
            Op::Finalize(_) | Op::FinalizeAt(_) => {
                let gi = match *op {
                    Op::FinalizeAt(gi) => Some(gi),
                    Op::Finalize(ref i) => self.pick(i, |g| g.pending.is_some()),
                    _ => unreachable!(),
                };
                let Some(gi) = gi else {
                    return Ok(());
                };
                let g = self.m.gs[gi].clone();
                let pred = match &g.pending {
                    None => Err((MutavError::AdjustmentNotReady, "(none)")),
                    Some(p) if now < p.at + DELAY => {
                        Err((MutavError::AdjustmentNotReady, "(early)"))
                    }
                    Some(p) if now >= p.at + WINDOW => Err((MutavError::AdjustmentExpired, "")),
                    Some(p) => self.m.check_step(&g, p.d, p.e).map(|_| ()),
                };
                let raws = self.raws();
                let (k, s) = g.ks();
                let res = self.f.finalize_cover_adjustment(k, s);
                self.expect("finalize", pred, res, raws)?;
                if pred.is_ok() {
                    let p = g.pending.clone().unwrap();
                    // A7: inside [at + DELAY, at + WINDOW).
                    check!(self, p.at + DELAY <= now && now < p.at + WINDOW, "A7");
                    // A6: a later anniversary's window, at proposal time.
                    if g.anchor != 0 {
                        let since = p.at - g.anchor;
                        let k = since / YEAR;
                        let last_k = (g.adjusted_at - g.anchor).max(0) / YEAR;
                        check!(
                            self,
                            k >= 1 && since % YEAR < WINDOW && k > last_k,
                            "A6: k {k}, last {last_k}"
                        );
                    }
                    if self.m.under || self.m.brs() < self.m.cov_now() {
                        self.stats.borrow_mut().hit("BUG:finalize_ok_under".into());
                    }
                    if p.d + p.e > u64::MAX / 2 {
                        self.stats.borrow_mut().hit("finalize_ok_huge".into());
                    }
                    let mg = &mut self.m.gs[gi];
                    let delta = p.d + p.e - mg.d - mg.e;
                    mg.d = p.d;
                    mg.e = p.e;
                    mg.refs = p.refs;
                    mg.adjusted_at = p.at;
                    if mg.anchor == 0 {
                        mg.anchor = p.at;
                    }
                    mg.pending = None;
                    self.m.total += delta;
                    finalized = Some(gi);
                    if matches!(op, Op::Finalize(_)) {
                        self.stats.borrow_mut().hit("finalize_free:ok".into());
                    }
                }
            }
            Op::Cancel(ref i, who) => {
                let Some(gi) = self.pick(i, |g| g.pending.is_some()) else {
                    return Ok(());
                };
                self.cancel(gi, who)?;
            }
            Op::RegisterRel(r, pct) => {
                let m = &self.m;
                let free = |cap: u64| {
                    // The largest t ≤ cap with cov(total + t) ≤ brs.
                    let room = cap.min(u64::MAX - m.total);
                    let fits = |t: u64| cov(m.total + t, m.c, m.provisions, m.stress) <= m.brs();
                    let (mut lo, mut hi) = (0u64, room);
                    while lo < hi {
                        let mid = lo + (hi - lo).div_ceil(2);
                        if fits(mid) {
                            lo = mid;
                        } else {
                            hi = mid - 1;
                        }
                    }
                    lo
                };
                let (d, e) = match r {
                    Rel::SumOverflow => (u64::MAX, 1),
                    _ => {
                        let t = match r {
                            Rel::AtCap => m.per_g_cap,
                            Rel::CapPlus1 => m.per_g_cap.saturating_add(1),
                            Rel::Near => free(m.per_g_cap) / 10 * 7,
                            _ => free(m.per_g_cap),
                        };
                        let d = (t as u128 * pct as u128 / 100) as u64;
                        (d, t - d)
                    }
                };
                return self.step_register(d, e);
            }
            Op::Register(d, e) => {
                return self.step_register(d, e);
            }
            Op::File(ref i, exit, a) => {
                if n == 0 {
                    return Ok(());
                }
                let gi = i.index(n);
                let g = &self.m.gs[gi];
                let leg = if exit { LEG_EXIT } else { LEG_DEFAULT };
                let unprov = if exit {
                    g.e - g.ep - g.eprov
                } else {
                    g.d - g.dp - g.dprov
                };
                let amount = match a {
                    Amount::Unprovisioned => unprov,
                    Amount::OneOver => unprov + 1,
                    Amount::Percent(p) => unprov * p as u64 / 100,
                };
                let pred = if !g.active || g.exhausted {
                    Err((MutavError::GuaranteeNotActive, ""))
                } else if amount == 0 {
                    Err((MutavError::InvalidParameter, ""))
                } else if amount > unprov {
                    Err((MutavError::ExceedsRemainingCover, ""))
                } else {
                    Ok(())
                };
                let (k, s) = g.ks();
                let c = Claim::at(k, s, amount).leg(leg);
                let raws = self.raws();
                let res = self.f.file_claim(c);
                self.expect("file", pred, res, raws)?;
                if pred.is_ok() {
                    let g = &mut self.m.gs[gi];
                    if exit {
                        g.eprov += amount;
                    } else {
                        g.dprov += amount;
                    }
                    g.open += 1;
                    self.m.provisions += amount;
                    self.m.filings.push(Filing {
                        g: gi,
                        leg,
                        amount,
                        notice: c.notice,
                        open: true,
                        filed_at: now,
                        approved: false,
                    });
                }
            }
            Op::Pay(ref i, delta) => {
                let open: Vec<usize> = (0..self.m.filings.len())
                    .filter(|&k| self.m.filings[k].open)
                    .collect();
                if open.is_empty() {
                    return Ok(());
                }
                self.pay(open[i.index(open.len())], delta)?;
            }
            Op::Close(ref i) => {
                if n == 0 {
                    return Ok(());
                }
                // One in three targets a pending proposal: close clears it.
                let gi = if i.index(3) == 0 {
                    self.pick(i, |g| g.active && g.open == 0 && g.pending.is_some())
                        .unwrap()
                } else {
                    i.index(n)
                };
                // One in four sends the reason the operator would not pick
                // (#161). Read from the index's middle bits, which the picks
                // above barely use, so no extra draw shifts the sequences.
                let flip = i.index(1 << 16) % 4 == 1;
                let pending = self.m.gs[gi].pending.is_some();
                self.close(gi, flip)?;
                if pending && !self.m.gs[gi].active {
                    self.stats
                        .borrow_mut()
                        .hit("close_with_pending:free".into());
                }
            }
            Op::SetCap(v) => {
                let mut next = self.m.clone();
                next.cap = v;
                self.set_config("set_cap", vec![ReserveParam::MaxCoverAdjustBps(v)], next)?;
            }
            Op::SetUntil(u) => {
                let v = match u {
                    Until::Zero => 0,
                    Until::NowMinus1 => now - 1,
                    Until::Now => now,
                    Until::Latest => now + VALID,
                    Until::LatestPlus1 => now + VALID + 1,
                };
                let mut next = self.m.clone();
                next.until = v;
                next.until_written_at = now;
                self.set_config(
                    "set_until",
                    vec![ReserveParam::MaxCoverAdjustUntil(v)],
                    next,
                )?;
            }
            Op::SetPerGuaranteeCap(v) => {
                let mut next = self.m.clone();
                next.per_g_cap = v;
                self.set_config(
                    "set_per_g_cap",
                    vec![ReserveParam::MaxCoverPerGuarantee(v)],
                    next,
                )?;
            }
            Op::SetRatio(v) => {
                let mut next = self.m.clone();
                next.c = v;
                self.set_config("set_ratio", vec![ReserveParam::CoverageRatioBps(v)], next)?;
            }
            Op::SetStress(v) => {
                let mut next = self.m.clone();
                next.stress = v;
                self.set_config("set_stress", vec![ReserveParam::StressBuffer(v)], next)?;
            }
            Op::Pause => {
                let pauser = self.f.pauser.insecure_clone();
                let pred = if self.m.pauser_set {
                    Ok(())
                } else {
                    Err((MutavError::Unauthorized, ""))
                };
                let raws = self.raws();
                let res = self.f.send(self.f.pause_ix(&pauser.pubkey()), &pauser);
                self.expect("pause", pred, res, raws)?;
                if pred.is_ok() {
                    self.m.paused = true;
                }
            }
            Op::Unpause => {
                let admin = self.f.admin.insecure_clone();
                let raws = self.raws();
                let res = self.f.send(self.f.unpause_ix(&admin.pubkey()), &admin);
                self.expect("unpause", Ok(()), res, raws)?;
                self.m.paused = false;
            }
            Op::Freeze(b) => {
                if b != self.m.frozen {
                    let reserve = self.f.pdas.reserve;
                    self.f.set_frozen(&reserve, b);
                    self.m.frozen = b;
                }
            }
            Op::ForceStoredMode(under) => {
                let mut s = self.f.state();
                s.mode = if under {
                    MODE_UNDER_COVERED
                } else {
                    MODE_NORMAL
                };
                self.f.write_state(&s);
                self.m.under = under;
            }
            Op::Refresh => {
                let raws = self.raws();
                let res = self.f.refresh();
                self.expect("refresh", Ok(()), res, raws)?;
                self.m.under = self.m.refresh_mode();
            }
            Op::RevokePauser => {
                if self.m.pauser_set {
                    // Behind the config delay (audit #5 NEW-P2-1).
                    let raws = self.raws();
                    let target = self.f.pdas.protocol;
                    let old = self.f.protocol().pauser;
                    let res = self.f.loosen(
                        target,
                        vec![mutav::PendingParam::RevokePauser { old }],
                        None,
                    );
                    self.expect("revoke_pauser", Ok(()), res, raws)?;
                    self.m.pauser_set = false;
                }
            }
            Op::HandoverOperator => {
                let new = Keypair::new();
                let res = self.f.handover(ROLE_OPERATOR, &new);
                check!(self, res.is_ok(), "handover: {}", logs(&res));
                // The accept waited the config delay (ADR 0040); the clock
                // stays there.
                self.m.now = clock(&self.f.svm).unix_timestamp;
                self.old_op = std::mem::replace(&mut self.f.operator, new);
                self.handed_over = true;
            }
            Op::DropGuardian => {
                if self.m.removed_is_guardian {
                    // Behind the config delay (audit #5 NEW-P2-1).
                    let target = self.f.pdas.protocol;
                    let res = self.f.loosen(
                        target,
                        vec![mutav::PendingParam::Guardian {
                            slot: 1,
                            key: Default::default(),
                            old: self.f.protocol().guardians[1],
                        }],
                        None,
                    );
                    check!(self, res.is_ok(), "drop guardian: {}", logs(&res));
                    self.m.removed_is_guardian = false;
                }
            }
        }
        self.invariants(&before, finalized)
    }

    fn step_register(&mut self, d: u64, e: u64) -> R {
        if self.m.gs.iter().filter(|g| g.active).count() >= MAX_LIVE {
            return Ok(());
        }
        let before: Vec<(u64, u64)> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
        let pred = self.m.entry_checks().and_then(|_| {
            let m = &self.m;
            let Some(t) = d.checked_add(e) else {
                return Err((MutavError::MathOverflow, "(sum)"));
            };
            if t == 0 {
                return Err((MutavError::InvalidParameter, ""));
            }
            if t > m.per_g_cap {
                return Err((MutavError::GuaranteeCapExceeded, ""));
            }
            let Some(after) = m.total.checked_add(t) else {
                return Err((MutavError::MathOverflow, "(total)"));
            };
            if cov(after, m.c, m.provisions, m.stress) > m.brs() {
                return Err((MutavError::InsufficientFreeCapital, ""));
            }
            Ok(())
        });
        let args = guarantee_args(unique_hash(), d, e);
        // Product and book first: the snapshot covers the registration only.
        self.f
            .ready_to_register(mutav::hashing::agency_key(&args.agency_id));
        let raws = self.raws();
        let res = self.f.register(args.clone());
        self.expect("register", pred, res, raws)?;
        if pred.is_ok() {
            self.m.total += d + e;
            self.m.gs.push(MG {
                k: args.k,
                s: self.f.book(&args.k).next_agency_seq - 1,
                agency: args.agency_id,
                refs: args.refs_hash,
                d,
                e,
                dp: 0,
                ep: 0,
                dprov: 0,
                eprov: 0,
                open: 0,
                active: true,
                exhausted: false,
                ended: false,
                closed_at: 0,
                close_reason: 0,
                pending: None,
                // Registration starts the claim cooldown (ADR 0038 d6).
                adjusted_at: self.m.now,
                anchor: 0,
            });
        }
        self.invariants(&before, None)
    }

    /// `Op::Disturbed`: propose the full step in the guarantee's window,
    /// disturb during the delay, finalize, undo, finalize again, cancel.
    fn disturbed(&mut self, i: &Index, d: Disturb, who: Option<Who>) -> R {
        let Some(gi) = self.pick(i, |g| g.active && g.pending.is_none() && g.open == 0) else {
            return Ok(());
        };
        let at = idx(gi, self.m.gs.len());
        let g = &self.m.gs[gi];
        if g.anchor != 0 {
            let last_k = (g.adjusted_at - g.anchor).max(0) / YEAR;
            let t = g.anchor + (last_k + 1) * YEAR;
            if t > self.m.now {
                self.step(&Op::Warp(Warp::By(t - self.m.now), at.clone()))?;
            }
        }
        self.step(&Op::SetUntil(Until::Latest))?;
        self.step(&Op::Propose(at.clone(), Bump::Cap, Bump::Cap, false))?;
        if self.m.gs[gi].pending.as_ref().map(|p| p.at) != Some(self.m.now) {
            return Ok(());
        }
        self.stats.borrow_mut().hit(format!("disturbed:{d:?}"));
        let (cap, per_g, c) = (self.m.cap, self.m.per_g_cap, self.m.c);
        let target = self.m.gs[gi].d + self.m.gs[gi].e;
        // A per-guarantee cap this large lets one registration use up all
        // the free capital (c ≤ 1.0 keeps the totals in u64).
        let wide = u64::MAX / 4;
        let pay = Op::Pay(i.clone(), 0);
        let n = self.m.gs.len();
        let (disturb, undo): (Vec<Op>, Vec<Op>) = match d {
            Disturb::File | Disturb::FileAndPay => {
                let mut v = vec![Op::File(idx(gi, n), false, Amount::Percent(50))];
                if matches!(d, Disturb::FileAndPay) {
                    // The new filing is the last open one; pay it when filed.
                    let open = self.m.filings.iter().filter(|x| x.open).count() + 1;
                    v.push(Op::Pay(idx(open - 1, open), 0));
                }
                (v, vec![])
            }
            // A claim payment inside each gate (T3a): never refused for it.
            Disturb::Pause => (vec![Op::Pause, pay.clone()], vec![Op::Unpause]),
            Disturb::ForceUnder => (
                vec![Op::ForceStoredMode(true), pay.clone()],
                vec![Op::ForceStoredMode(false)],
            ),
            Disturb::RaiseRatio => (
                vec![
                    Op::SetPerGuaranteeCap(wide),
                    Op::RegisterRel(Rel::Free, 50),
                    Op::SetPerGuaranteeCap(per_g),
                    Op::SetRatio(10_000),
                    pay.clone(),
                ],
                vec![Op::SetRatio(c), Op::Refresh],
            ),
            Disturb::Freeze => (vec![Op::Freeze(true)], vec![Op::Freeze(false)]),
            Disturb::CapOff => (vec![Op::SetCap(0)], vec![Op::SetCap(cap)]),
            Disturb::CapLower => (vec![Op::SetCap(1)], vec![Op::SetCap(cap)]),
            Disturb::Expire => (
                vec![Op::SetUntil(Until::NowMinus1)],
                vec![Op::SetUntil(Until::Latest)],
            ),
            Disturb::PerGuaranteeCap => (
                vec![Op::SetPerGuaranteeCap(target)],
                vec![Op::SetPerGuaranteeCap(per_g)],
            ),
            Disturb::UseCapital => (
                vec![
                    Op::SetPerGuaranteeCap(wide),
                    Op::RegisterRel(Rel::Free, 50),
                    Op::SetPerGuaranteeCap(per_g),
                ],
                vec![],
            ),
        };
        for o in &disturb {
            self.step(o)?;
        }
        self.step(&Op::Warp(Warp::By(DELAY), at.clone()))?;
        self.step(&Op::FinalizeAt(gi))?;
        for o in &undo {
            self.step(o)?;
        }
        // The registrations made to use up capital are released again.
        for k in n..self.m.gs.len() {
            if self.m.gs[k].active && self.m.gs[k].open == 0 {
                let before: Vec<_> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
                self.close(k, false)?;
                self.invariants(&before, None)?;
            }
        }
        self.step(&Op::FinalizeAt(gi))?;
        if self.m.gs[gi].pending.is_some() {
            let before: Vec<_> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
            match who {
                Some(who) => self.cancel(gi, who)?,
                None => {
                    self.close(gi, false)?;
                    if !self.m.gs[gi].active {
                        self.stats
                            .borrow_mut()
                            .hit("close_with_pending:free".into());
                    }
                }
            }
            self.invariants(&before, None)?;
        }
        Ok(())
    }

    /// A target among the guarantees matching `prefer`, else among all.
    fn pick(&self, i: &Index, prefer: impl Fn(&MG) -> bool) -> Option<usize> {
        let all: Vec<usize> = (0..self.m.gs.len()).collect();
        let hit: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&k| prefer(&self.m.gs[k]))
            .collect();
        let from = if hit.is_empty() { all } else { hit };
        (!from.is_empty()).then(|| from[i.index(from.len())])
    }

    fn cancel(&mut self, gi: usize, who: Who) -> R {
        let g = &self.m.gs[gi];
        // Anchor loads the `PendingAdjustment` before any constraint.
        let pred = if g.pending.is_none() {
            Err((MutavError::AdjustmentNotReady, "(none)"))
        } else if !self.m.can_cancel(who) {
            Err((MutavError::Unauthorized, ""))
        } else {
            Ok(())
        };
        // A role this signer held once and has lost.
        let revoked = match who {
            Who::OldOperator => self.handed_over,
            Who::Pauser => !self.m.pauser_set,
            Who::RemovedGuardian => !self.m.removed_is_guardian,
            _ => false,
        };
        let ((gk, gs), k) = (g.ks(), self.key(who));
        let raws = self.raws();
        let res = self.f.cancel_cover_adjustment(&k, gk, gs);
        self.expect("cancel", pred, res, raws)?;
        if revoked {
            let out = pred.map_or_else(|(e, _)| format!("{e:?}"), |_| "ok".into());
            self.stats
                .borrow_mut()
                .hit(format!("cancel_revoked:{who:?}:{out}"));
        }
        if pred.is_ok() {
            self.stats.borrow_mut().hit(format!("cancel_ok_by:{who:?}"));
            self.m.gs[gi].pending = None;
            // A9.
            check!(self, self.no_pending(gi), "A9 cancel");
        }
        Ok(())
    }

    fn pay(&mut self, fi: usize, delta: i8) -> R {
        let x = self.m.filings[fi].clone();
        let g = &self.m.gs[x.g];
        let expected = (x.amount as i128 + delta as i128) as u64;
        let (cover, paid, legprov) = if x.leg == LEG_EXIT {
            (g.e, g.ep, g.eprov)
        } else {
            (g.d, g.dp, g.dprov)
        };
        let pred = if expected != x.amount {
            Err((MutavError::ExpectedAmountMismatch, ""))
        } else if x.amount > (cover - paid) - (legprov - x.amount) {
            Err((MutavError::ExceedsRemainingCover, ""))
        } else if g.adjusted_at != 0 && x.filed_at < g.adjusted_at + COOLDOWN && !x.approved {
            // NEW-R1-1: filed within the cooldown after an adjustment's
            // proposal. (The per-call cap never binds here.)
            Err((MutavError::ClaimNeedsApproval, ""))
        } else if self.m.brs() < x.amount {
            Err((MutavError::InsufficientLiquidBalance, ""))
        } else if self.m.frozen {
            Err((MutavError::ReserveFrozen, ""))
        } else {
            Ok(())
        };
        let (k, s) = g.ks();
        let c = Claim {
            leg: x.leg,
            notice: x.notice,
            ..Claim::at(k, s, expected)
        };
        // T3a, read from the chain before the payment (A2 keeps the stored
        // `coverage_required` current, so the snapshot is the live one).
        let s = self.f.state();
        let gates = [
            ("paused", self.f.protocol().paused != 0),
            ("under(mode)", s.mode == MODE_UNDER_COVERED),
            ("under(snapshot)", s.brs_balance < s.coverage_required),
        ];
        check!(
            self,
            gates[1].1 == self.m.under && gates[2].1 == (self.m.brs() < self.m.cov_now()),
            "T3a: chain gates {gates:?} differ from the model"
        );
        let raws = self.raws();
        let res = self.f.pay_claim(c);
        self.expect("pay", pred, res, raws)?;
        if let Err((MutavError::ClaimNeedsApproval, _)) = pred {
            // The protocol admin approves the exact amount; the payment then
            // passes the rule (never refused for coverage, T3a).
            let raws = self.raws();
            let res = self.f.approve_claim(Claim {
                amount: x.amount,
                ..c
            });
            self.expect("approve", Ok(()), res, raws)?;
            self.m.filings[fi].approved = true;
            self.stats
                .borrow_mut()
                .hit("pay_after_adjust_approved".into());
            return self.pay(fi, delta);
        }
        if pred.is_ok() {
            for (k, on) in gates {
                if on {
                    self.stats.borrow_mut().hit(format!("pay_ok_while_{k}"));
                }
            }
            let g = &mut self.m.gs[x.g];
            if x.leg == LEG_EXIT {
                g.ep += x.amount;
                g.eprov -= x.amount;
            } else {
                g.dp += x.amount;
                g.dprov -= x.amount;
            }
            g.open -= 1;
            g.exhausted = g.dp + g.ep == g.d + g.e;
            self.m.provisions -= x.amount;
            self.m.paid_total += x.amount;
            self.m.total -= x.amount;
            self.m.filings[fi].open = false;
        }
        Ok(())
    }

    /// `close_guarantee` with the reason the operator would pick: `VOID`
    /// with nothing paid, `RELEASED` otherwise; `flip` sends the other one
    /// (#161). Only the wind-down records liability ends (and runs the clock
    /// past the claims tail), so before it a paid, unexhausted guarantee is
    /// refused (ADR 0012, plan D26): `VOID` from `ACTIVE` only with nothing
    /// paid, `RELEASED` only once exhausted or ended.
    fn close(&mut self, gi: usize, flip: bool) -> R {
        let g = &self.m.gs[gi];
        let unpaid = g.dp + g.ep == 0;
        let void = (unpaid && !g.exhausted) != flip;
        let pred = if g.open > 0 {
            Err((MutavError::OpenClaims, ""))
        } else if !g.active {
            Err((MutavError::InvalidGuaranteeStatus, ""))
        } else if void {
            if g.exhausted || g.ended {
                Err((MutavError::InvalidGuaranteeStatus, ""))
            } else if !unpaid {
                Err((MutavError::GuaranteeHasPayments, ""))
            } else {
                Ok(())
            }
        } else if g.exhausted || g.ended {
            Ok(())
        } else {
            Err((MutavError::InvalidGuaranteeStatus, ""))
        };
        let (what, reason) = if void {
            ("close_void", CLOSE_VOID)
        } else {
            ("close", CLOSE_RELEASED)
        };
        let ((k, s), pending) = (g.ks(), g.pending.is_some());
        let raws = self.raws();
        let res = self.f.close_guarantee(k, s, reason);
        self.expect(what, pred, res, raws)?;
        if pred.is_ok() && pending {
            self.stats.borrow_mut().hit("close_with_pending:ok".into());
        }
        if pred.is_ok() {
            let now = self.m.now;
            let g = &mut self.m.gs[gi];
            self.m.total -= g.remaining();
            g.active = false;
            g.closed_at = now;
            g.close_reason = reason;
            g.pending = None;
            check!(self, self.no_pending(gi), "A9 close");
        }
        Ok(())
    }

    /// A9: no `PendingAdjustment` and `PENDING_ADJ` clear.
    fn no_pending(&self, gi: usize) -> bool {
        let (k, s) = self.m.gs[gi].ks();
        self.f.pending_adjustment(&k, s).is_none()
            && self.f.record(&k, s).flags & G_FLAG_PENDING_ADJ == 0
    }

    fn invariants(&self, before: &[(u64, u64)], finalized: Option<usize>) -> R {
        let (s, cfg, m) = (self.f.state(), self.f.config(), &self.m);
        let chain: Vec<Guarantee> =
            m.gs.iter()
                .map(|g| {
                    let (k, s) = g.ks();
                    self.f.record(&k, s)
                })
                .collect();
        let pendings: Vec<Option<PendingAdjustment>> =
            m.gs.iter()
                .map(|g| {
                    let (k, s) = g.ks();
                    self.f.pending_adjustment(&k, s)
                })
                .collect();
        // A1.
        let sum: u64 = chain
            .iter()
            .filter(|g| g.status != GUARANTEE_CLOSED)
            .map(|g| g.remaining_cover().unwrap())
            .sum();
        check!(
            self,
            s.remaining_cover_total == sum && sum == m.total,
            "A1: state {} chain {} model {}",
            s.remaining_cover_total,
            sum,
            m.total
        );
        // A1 per agency (T2a): each book holds its guarantees' remaining
        // cover, count and provisions, and the books sum to `state`.
        let mut keys: Vec<[u8; 16]> = m.gs.iter().map(|g| agency_key(&g.agency)).collect();
        keys.sort();
        keys.dedup();
        for k in &keys {
            let b = self.f.book(k);
            let mine = || {
                m.gs.iter()
                    .zip(&chain)
                    .filter(|(g, _)| agency_key(&g.agency) == *k)
            };
            let cover: u64 = mine()
                .filter(|(_, r)| r.status != GUARANTEE_CLOSED)
                .map(|(_, r)| r.remaining_cover().unwrap())
                .sum();
            let prov: u64 = mine()
                .flat_map(|(_, r)| r.legs.iter().map(|l| l.provision))
                .sum();
            let count = mine().filter(|(g, _)| g.active).count() as u32;
            check!(
                self,
                b.remaining_cover_sum == cover
                    && b.provisions_sum == prov
                    && b.guarantee_count == count,
                "A1 book {k:?}: {} / {} / {} vs {cover} / {prov} / {count}",
                b.remaining_cover_sum,
                b.provisions_sum,
                b.guarantee_count
            );
        }
        // A2.
        let want = cov(
            s.remaining_cover_total,
            cfg.coverage_ratio_bps,
            s.provisions,
            cfg.caps.stress_buffer,
        );
        check!(
            self,
            s.coverage_required == want,
            "A2: {} != {want}",
            s.coverage_required
        );
        // A3.
        let open_sum: u64 = m.filings.iter().filter(|x| x.open).map(|x| x.amount).sum();
        check!(
            self,
            s.provisions == open_sum && open_sum == m.provisions,
            "A3: provisions {} filings {open_sum}",
            s.provisions
        );
        for (gi, g) in chain.iter().enumerate() {
            let on = |leg| -> (u64, u16) {
                let xs = m
                    .filings
                    .iter()
                    .filter(|x| x.open && x.g == gi && x.leg == leg);
                (xs.clone().map(|x| x.amount).sum(), xs.count() as u16)
            };
            let ((pd, nd), (pe, ne)) = (on(LEG_DEFAULT), on(LEG_EXIT));
            let (l0, l1) = (g.legs[0], g.legs[1]);
            check!(
                self,
                l0.provision <= l0.cover - l0.paid
                    && l1.provision <= l1.cover - l1.paid
                    && l0.provision == pd
                    && l1.provision == pe
                    && g.open_claims == nd + ne
                    && g.legs[2..] == [Default::default(); 2],
                "A3 leg: guarantee {gi} {:?}",
                view(g, pendings[gi].as_ref())
            );
            // A4, and A9: the flag and the account agree, the account names
            // its guarantee (audit #4 NEW-4) and its rent payer.
            let p = pendings[gi].as_ref();
            let (k, sq) = m.gs[gi].ks();
            check!(
                self,
                (g.flags & G_FLAG_PENDING_ADJ != 0) == p.is_some()
                    && p.is_none_or(|p| p.guarantee == record_pda(&self.f.pdas.config, &k, sq)
                        && p.payer == self.f.payer.pubkey()
                        && p.covers[2..] == [0, 0]),
                "A9: guarantee {gi} flags {} pending {:?}",
                g.flags,
                view(g, p).pending
            );
            let (got, want) = (view(g, p), m.gs[gi].view());
            check!(
                self,
                got == want,
                "A4 guarantee {gi}:\nchain {got:?}\nmodel {want:?}"
            );
            // A5.
            let (old, now) = (before.get(gi).copied(), (g.legs[0].cover, g.legs[1].cover));
            if let Some((od, oe)) = old {
                check!(self, now.0 >= od && now.1 >= oe, "A5: a cover fell");
                if now != (od, oe) {
                    check!(
                        self,
                        finalized == Some(gi)
                            && now.0 <= oracle(od, cfg.caps.max_cover_adjust_bps)
                            && now.1 <= oracle(oe, cfg.caps.max_cover_adjust_bps)
                            && now.0 + now.1 > od + oe,
                        "A5: cover moved outside a finalize"
                    );
                }
            }
        }
        // A10.
        let until = cfg.max_cover_adjust_until;
        check!(
            self,
            until >= 0 && until <= m.until_written_at + VALID && until == m.until,
            "A10: until {until}"
        );
        // A11.
        check!(
            self,
            s.brs_balance == m.funded - m.paid_total
                && self.f.balance(&self.f.pdas.reserve) == s.brs_balance,
            "A11: brs {}",
            s.brs_balance
        );
        let active = m.gs.iter().filter(|g| g.active).count() as u32;
        check!(self, s.active_guarantees == active, "A11: active");
        // The rest of the model.
        check!(
            self,
            (self.f.protocol().paused != 0) == m.paused
                && (s.mode == MODE_UNDER_COVERED) == m.under
                && cfg.caps.max_cover_adjust_bps == m.cap
                && cfg.coverage_ratio_bps == m.c
                && cfg.caps.stress_buffer == m.stress
                && cfg.caps.max_cover_per_guarantee == m.per_g_cap,
            "model scalars: paused {} mode {}",
            self.f.protocol().paused,
            s.mode
        );
        Ok(())
    }

    /// Cancel every pending proposal, unfreeze, pay every filing, close
    /// everything; the book is then empty.
    fn wind_down(&mut self) -> R {
        self.trace.push("-- wind-down".into());
        // Odd guarantees keep their proposal: the close below clears it.
        for gi in 0..self.m.gs.len() {
            if self.m.gs[gi].pending.is_some() {
                self.stats.borrow_mut().hit("winddown:pending".into());
                if gi % 2 == 1 {
                    self.stats.borrow_mut().hit("winddown:close_pending".into());
                    continue;
                }
                let before: Vec<_> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
                self.cancel(gi, Who::Operator)?;
                self.invariants(&before, None)?;
            }
        }
        if self.m.frozen {
            let reserve = self.f.pdas.reserve;
            self.f.set_frozen(&reserve, false);
            self.m.frozen = false;
        }
        for fi in 0..self.m.filings.len() {
            if !self.m.filings[fi].open {
                continue;
            }
            let short = self.m.filings[fi].amount.saturating_sub(self.m.brs());
            if short > 0 {
                self.f.fund_reserve(short);
                self.m.funded += short;
            }
            let before: Vec<_> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
            self.pay(fi, 0)?;
            self.invariants(&before, None)?;
        }
        // A paid guarantee that is not exhausted closes only after a liability
        // end and its claims tail (ADR 0012): end them all now, then let the
        // tail run out.
        let mut ended = false;
        for gi in 0..self.m.gs.len() {
            let g = &self.m.gs[gi];
            if g.active && !g.exhausted && g.dp + g.ep > 0 {
                let (k, s) = g.ks();
                let raws = self.raws();
                let res = self.f.record_liability_end(k, s, 1, self.m.now as u32);
                self.expect("end", Ok(()), res, raws)?;
                self.m.gs[gi].ended = true;
                ended = true;
            }
        }
        if ended {
            // The tail starts the UTC day after the end is recorded (L-P1-1).
            self.m.now += product_v1().claims_tail_secs + 86_400 + 1;
            set_time(&mut self.f.svm, self.m.now);
        }
        // Every third guarantee first tries the other reason (refused), then
        // the operator's (#161).
        for gi in 0..self.m.gs.len() {
            for flip in [gi % 3 == 0, false] {
                if self.m.gs[gi].active {
                    let before: Vec<_> = self.m.gs.iter().map(|g| (g.d, g.e)).collect();
                    self.close(gi, flip)?;
                    self.invariants(&before, None)?;
                }
            }
        }
        let s = self.f.state();
        check!(
            self,
            s.remaining_cover_total == 0
                && s.provisions == 0
                && s.active_guarantees == 0
                && s.coverage_required == 0,
            "wind-down left {} / {} / {} / {}",
            s.remaining_cover_total,
            s.provisions,
            s.active_guarantees,
            s.coverage_required
        );
        Ok(())
    }
}

fn run_case(s: &Setup, ops: &[Op], stats: &RefCell<Stats>) -> R {
    stats.borrow_mut().cases += 1;
    let mut h = H::new(s, stats);
    h.trace.push(format!("{s:?}"));
    h.invariants(&[], None)?;
    for op in ops {
        h.step(op)?;
    }
    h.wind_down()
}

/// `var` parsed, or `default` when unset. A set value that does not parse
/// panics, so a typo never quietly reruns the default (audit #3 S-R3-6).
fn env_num<T: std::str::FromStr>(var: &str, default: T) -> T {
    match std::env::var(var) {
        Ok(v) => v
            .parse()
            .unwrap_or_else(|_| panic!("{var}={v:?} is not a decimal number")),
        Err(_) => default,
    }
}

fn run(
    cases: u32,
    w: Weights,
    len: std::ops::RangeInclusive<usize>,
    setup: BoxedStrategy<Setup>,
) -> Stats {
    let stats = RefCell::new(Stats::default());
    // A fixed seed by default, so the outcome counts below are stable in
    // CI; `MUTAV_MODEL_SEED=<u64>` explores other sequences.
    let seed: u64 = env_num("MUTAV_MODEL_SEED", 0x6d75_7461_76);
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(&seed.to_le_bytes());
    let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &bytes);
    eprintln!("seed {seed}");
    let mut runner = TestRunner::new_with_rng(
        Config {
            cases,
            max_shrink_iters: 1024,
            max_shrink_time: 60_000,
            failure_persistence: Some(Box::new(FileFailurePersistence::WithSource("regressions"))),
            source_file: Some(file!()),
            ..Config::default()
        },
        rng,
    );
    // A few registrations first, so the early ops have targets.
    let seed = prop::collection::vec(
        (big(1), big(0)).prop_map(|(d, e)| Op::Register(d, e)),
        0..=3,
    );
    let strat = (setup, seed, prop::collection::vec(op(w), len)).prop_map(|(s, mut seed, ops)| {
        seed.extend(ops);
        (s, seed)
    });
    let t = std::time::Instant::now();
    let result = runner.run(&strat, |(s, ops)| run_case(&s, &ops, &stats));
    match result {
        Ok(()) => {}
        Err(TestError::Fail(why, (s, ops))) => {
            panic!(
                "minimal counterexample ({} ops):\n{s:?}\n{ops:#?}\n{why}",
                ops.len()
            )
        }
        Err(e) => panic!("{e}"),
    }
    let st = stats.into_inner();
    eprintln!(
        "{} cases, {} steps, {:.1}s\n{:#?}",
        st.cases,
        st.steps,
        t.elapsed().as_secs_f64(),
        st.outcomes
    );
    st
}

/// Every refusal the short run must reach at least once.
const REFUSALS: &[&str] = &[
    "propose:Unauthorized",
    "propose:AdjustmentPending",
    "propose:CoverAdjustTooSoon",
    "propose:Paused",
    "propose:UnderCovered(mode)",
    "propose:ReserveFrozen",
    "propose:GuaranteeNotActive",
    "propose:OpenClaims",
    "propose:CoverAdjustmentOff",
    "propose:CoverAdjustmentCapExpired",
    "propose:CoverAdjustmentOutOfBounds",
    "propose:CoverAdjustmentOutOfBounds(down)",
    "propose:GuaranteeCapExceeded",
    "finalize:AdjustmentNotReady(none)",
    "finalize:AdjustmentNotReady(early)",
    "finalize:AdjustmentExpired",
    "cancel:Unauthorized",
    "cancel:AdjustmentNotReady(none)",
    "set_until:InvalidParameter",
    "set_cap:InvalidParameter",
    "pay:ClaimNeedsApproval",
];

/// The accounting refusals, reached in the long run (they need many
/// filings and payments in one case).
const LONG_REFUSALS: &[&str] = &[
    "propose:GuaranteeHasPayments",
    "propose:GuaranteeCapExceeded",
    "pay:ExpectedAmountMismatch",
    "pay:ReserveFrozen",
    "register:GuaranteeCapExceeded",
];

/// T1d: every rule `finalize` re-checks, refused at finalize.
const FINALIZE_RECHECKS: &[&str] = &[
    "finalize:OpenClaims",
    "finalize:GuaranteeHasPayments",
    "finalize:Paused",
    "finalize:UnderCovered(mode)",
    "finalize:UnderCovered(snapshot)",
    "finalize:ReserveFrozen",
    "finalize:CoverAdjustmentOff",
    "finalize:CoverAdjustmentCapExpired",
    "finalize:CoverAdjustmentOutOfBounds",
    "finalize:GuaranteeCapExceeded",
    "finalize:InsufficientFreeCapital",
];

/// T1e: cancels by roles since revoked, all refused.
const REVOKED_CANCELS: &[&str] = &[
    "cancel_revoked:OldOperator:Unauthorized",
    "cancel_revoked:Pauser:Unauthorized",
    "cancel_revoked:RemovedGuardian:Unauthorized",
];

/// T1e: close drops a pending proposal, in a random step and (short run,
/// which has the most case ends) in the wind-down, which leaves odd
/// guarantees' proposals to the close.
const CLOSE_PENDING: &[&str] = &["close_with_pending:free"];

/// #161: closes as `CLOSE_VOID`, and the refusals of the reason the operator
/// would not pick: `VOID` once a leg is paid, `RELEASED` while unpaid and
/// active, `VOID` once exhausted or ended (the wind-down tries it).
const CLOSE_VOID_OK: &[&str] = &[
    "close_void:ok",
    "close:InvalidGuaranteeStatus",
    "close_void:InvalidGuaranteeStatus",
];
const CLOSE_VOID_PAID: &[&str] = &["close_void:GuaranteeHasPayments"];

/// NEW-R1-1: a filing inside the post-adjustment cooldown is refused without
/// the protocol admin's approval, and paid with it.
const COOLDOWN_APPROVAL: &[&str] = &["pay:ClaimNeedsApproval", "pay_after_adjust_approved"];

/// The overflow paths, reached in the whale run, and the lower bound and a
/// finalize above u64::MAX / 2.
const OVERFLOWS: &[&str] = &[
    "propose:CoverAdjustmentOutOfBounds(down)",
    "finalize_ok_huge",
    "register:GuaranteeCapExceeded",
    "register:MathOverflow(sum)",
    "register:MathOverflow(total)",
    "propose:MathOverflow(leg)",
    "propose:MathOverflow(sum)",
];

fn missing<'a>(st: &Stats, keys: &[&'a str]) -> Vec<&'a str> {
    keys.iter().copied().filter(|k| st.get(k) == 0).collect()
}

/// Every key in each list reached at least once.
fn require(st: &Stats, lists: &[&[&str]]) {
    let m: Vec<_> = lists.iter().flat_map(|l| missing(st, l)).collect();
    let counts: Vec<_> = lists
        .iter()
        .flat_map(|l| l.iter())
        .map(|k| (k, st.get(k)))
        .collect();
    eprintln!("required: {counts:?}");
    assert!(m.is_empty(), "never reached: {m:?}");
}

/// T3a: payments went through while paused, and (separately) while
/// really under-covered, read from the chain.
fn assert_t3a(st: &Stats) {
    assert!(
        st.get("pay_ok_while_paused") >= 1,
        "no payment while paused"
    );
    assert!(
        st.get("pay_ok_while_under(mode)") >= 1,
        "no payment in stored under-covered mode"
    );
    assert!(
        st.get("pay_ok_while_under(snapshot)") >= 1,
        "no payment with an under-covered snapshot"
    );
    assert_eq!(st.get("BUG:finalize_ok_under"), 0);
}

/// T1a–e, T1g, T3a: short random lifecycles against the model. Every
/// finalize re-check (T1d) and every revoked-role cancel (T1e) is required.
#[test]
fn t1_model_short() {
    let cases = env_num::<u32>("MUTAV_MODEL_CASES", 128);
    let st = run(cases, SHORT, 1..=32, setup().boxed());
    let c = st.cases.min(cases as u64);
    assert!(
        st.get("finalize:ok") >= c / 4,
        "finalize_ok {}",
        st.get("finalize:ok")
    );
    assert!(
        st.get("propose:ok") >= c / 2,
        "propose_ok {}",
        st.get("propose:ok")
    );
    require(
        &st,
        &[
            REFUSALS,
            FINALIZE_RECHECKS,
            REVOKED_CANCELS,
            CLOSE_PENDING,
            CLOSE_VOID_OK,
            COOLDOWN_APPROVAL,
            &["winddown:close_pending"],
            &[
                "cancel_ok_by:Operator",
                "cancel_ok_by:Pauser",
                "cancel_ok_by:Guardian",
            ],
        ],
    );
    // T3a: some payment passed a gate (each gate is required in the long run).
    assert!(
        st.get("pay_ok_while_paused")
            + st.get("pay_ok_while_under(mode)")
            + st.get("pay_ok_while_under(snapshot)")
            >= 1
    );
    assert_eq!(st.get("BUG:finalize_ok_under"), 0);
}

/// T1d–f, T3a–c: long, accounting-heavy lifecycles.
#[test]
fn t1_model_long() {
    let cases = env_num::<u32>("MUTAV_MODEL_LONG_CASES", 40);
    let st = run(cases, LONG, 32..=96, setup().boxed());
    require(
        &st,
        &[
            LONG_REFUSALS,
            FINALIZE_RECHECKS,
            REVOKED_CANCELS,
            CLOSE_PENDING,
            CLOSE_VOID_OK,
            CLOSE_VOID_PAID,
            COOLDOWN_APPROVAL,
        ],
    );
    assert_t3a(&st);
    let c = st.cases.min(cases as u64);
    assert!(
        st.get("finalize:ok") >= 2 * c,
        "finalize_ok {} over {c} cases",
        st.get("finalize:ok")
    );
}

/// T1a, T1d near the u64 edge: covers up to ¾ u64::MAX, adjustments whose
/// cap product, leg sum or book total overflows (each predicted exactly).
#[test]
fn t1_model_huge() {
    let cases = env_num::<u32>("MUTAV_MODEL_HUGE_CASES", 64);
    let st = run(cases, HUGE, 8..=32, huge_setup().boxed());
    require(&st, &[OVERFLOWS]);
    assert_eq!(st.get("BUG:finalize_ok_under"), 0);
}

/// An `Index` that resolves to `target` among `n` (proptest has no public
/// constructor): drawn until one fits.
fn idx(target: usize, n: usize) -> Index {
    let mut r = TestRunner::deterministic();
    loop {
        let i = any::<Index>().new_tree(&mut r).unwrap().current();
        if i.index(n) == target {
            return i;
        }
    }
}

/// Three refusals a random run seldom reaches, driven through the same harness
/// and model: a claim payment larger than the liquid BRS (a thin reserve at
/// c = 0.10 can hold more provisions than BRS), a proposal the coverage
/// gate refuses, and one only the live coverage snapshot refuses.
#[test]
fn t1_model_directed() {
    let stats = RefCell::new(Stats::default());
    let thin = Setup {
        fund: 20_000 * BRL,
        c: 1_000,
        cap: 450,
        stress: 0,
        per_g: None,
    };
    let five = 5_000 * BRL;
    let mut ops: Vec<Op> = (0..4).map(|_| Op::Register(five, five)).collect();
    for g in 0..4 {
        ops.push(Op::File(idx(g, 4), false, Amount::Unprovisioned));
    }
    ops.push(Op::File(idx(0, 4), true, Amount::Unprovisioned));
    // Open filings are re-indexed as they close: always the first.
    for _ in 0..5 {
        ops.push(Op::Pay(idx(0, 5), 0));
    }
    run_case(&thin, &ops, &stats).unwrap_or_else(|e| panic!("{e}"));

    let full = Setup {
        fund: 20_000 * BRL,
        c: 10_000,
        cap: 5_000,
        stress: 0,
        per_g: None,
    };
    let ops = vec![
        Op::Register(five, five),
        Op::Register(five, five),
        Op::Propose(idx(0, 2), Bump::Cap, Bump::Cap, false),
    ];
    run_case(&full, &ops, &stats).unwrap_or_else(|e| panic!("{e}"));

    // A raise of c leaves the stored mode Normal (the bundled refresh ran
    // under the old c), so only the live snapshot refuses.
    let mut low = full.clone();
    low.c = 2_500;
    let ops = vec![
        Op::Register(five, five),
        Op::Register(five, five),
        Op::Register(five, five),
        Op::SetRatio(10_000),
        Op::Propose(idx(0, 3), Bump::Cap, Bump::Cap, false),
    ];
    run_case(&low, &ops, &stats).unwrap_or_else(|e| panic!("{e}"));

    let st = stats.into_inner();
    eprintln!("{:#?}", st.outcomes);
    assert_eq!(
        st.get("pay:ok"),
        4 + 1,
        "four paid, one after the wind-down top-up"
    );
    assert_eq!(st.get("pay:InsufficientLiquidBalance"), 1);
    assert_eq!(st.get("propose:InsufficientFreeCapital"), 1);
    assert_eq!(st.get("propose:UnderCovered(snapshot)"), 1);
}

/// The oracles agree with the program's own rules on hand-picked points.
#[test]
fn oracles_self_check() {
    assert_eq!(oracle(10_000, 450), 10_450);
    assert_eq!(oracle(999, 1), 999);
    let p = product_v1();
    assert_eq!(
        (
            p.adjust_interval_secs,
            p.adjust_window_secs,
            p.adjust_delay_secs
        ),
        (YEAR, WINDOW, DELAY)
    );
    assert_eq!(p.adjust_proposal_lifetime_secs, WINDOW);
    let a = T0;
    assert!(!naive_window(a, a, a + YEAR - 1));
    assert!(naive_window(a, a, a + YEAR));
    assert!(!naive_window(a, a, a + YEAR + WINDOW));
    assert!(!naive_window(a, a + YEAR + 5, a + YEAR + 6));
    assert!(naive_window(a, a + YEAR + 5, a + 2 * YEAR));
}
