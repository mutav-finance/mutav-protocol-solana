//! T2 acceptance suite for the `AgencyBook` (ADR 0036; plan §4, step 4.1),
//! ported from the spike harness (`19fa1a0`) and re-keyed on `(k, s)`.
//!
//! - `t2_full`: random op sequences over 5 agencies (every book writer, the
//!   reclaim instructions, the clock, wrong books), the model checked after
//!   every step against the records, the books and `VaultState`: the five
//!   Σ equalities of plan §4, `Σ claims_paid_sum == claims_paid_total`, the
//!   per-agency book (with `claims_filed_count` / `claims_paid_sum`),
//!   `event_seq`, the book totals carried by `GuaranteeState`, and the
//!   enumeration of every agency's records.
//! - Every writer refuses a foreign book (`ConstraintSeeds`), a non-book
//!   account and a missing book, moving no byte of any book or of `S`.
//! - The same-`agency_key` lint over every context that takes a book, and
//!   no instruction closes or reallocs a book.
//!
//! The book-drift property (T2 criterion 3) lives in `claims.rs`
//! (`pay_claim_is_never_refused_for_coverage`, `book_drift_pct`).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use anchor_lang::{error::ErrorCode, AnchorDeserialize, Discriminator};
use litesvm::types::TransactionResult;
use mutav::{
    constants::*,
    events::{GuaranteeFinalized, GuaranteeRegistered, GuaranteeState, RentWithdrawn},
    state::Guarantee,
    AdjustCoverArgs, ReserveParam,
};
use mutav_tests::helpers::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
use solana_keypair::Keypair;
use solana_signer::Signer;

const N_AG: usize = 5;
const T0: i64 = 1_700_000_000;
const CAP_BPS: u16 = 450;
const DAY: u32 = 86_400;

/// Ops carry indices, resolved modulo the current sets at run time, so a
/// shrunk sequence stays valid.
#[derive(Clone, Copy, Debug)]
enum Op {
    Register {
        ag: u8,
        d: u16,
        e: u16,
    },
    File {
        pick: u8,
        leg: u8,
        pct: u8,
    },
    Approve {
        pick: u8,
    },
    /// ADR 0038 d5: the protocol admin withdraws an open filing.
    Withdraw {
        pick: u8,
    },
    Pay {
        pick: u8,
    },
    Propose {
        pick: u8,
        bps: u16,
    },
    /// `wait`: the keeper waits until the delay has passed first.
    Finalize {
        pick: u8,
        wait: bool,
    },
    Cancel {
        pick: u8,
        signer: u8,
    },
    Close {
        pick: u8,
    },
    LiabilityEnd {
        pick: u8,
        notice: bool,
        back: u32,
    },
    /// ADR 0036 decision 15c: reads the book (for `GuaranteeState`), never
    /// writes it.
    AmendRefs {
        pick: u8,
    },
    CloseFiling {
        pick: u8,
    },
    CloseAccount {
        pick: u8,
    },
    Warp {
        secs: u32,
    },
    WrongBook {
        writer: Writer,
        ag: u8,
        kind: u8,
        other: u8,
    },
}

/// Every instruction that takes a book (plan §4 writers, plus the contexts
/// that read it for `GuaranteeState`, ADR 0036 decision 14c).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Writer {
    Register,
    Propose,
    Finalize,
    Cancel,
    File,
    Pay,
    Close,
    LiabilityEnd,
    AmendRefs,
    CloseFiling,
    /// ADR 0038 d5: writer 7.
    Withdraw,
}

const WRITERS: [Writer; 11] = [
    Writer::Register,
    Writer::Propose,
    Writer::Finalize,
    Writer::Cancel,
    Writer::File,
    Writer::Pay,
    Writer::Close,
    Writer::LiabilityEnd,
    Writer::AmendRefs,
    Writer::CloseFiling,
    Writer::Withdraw,
];

/// What an agency's book must hold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MBook {
    count: u32,
    next_seq: u32,
    cover: u64,
    prov: u64,
    filed: u32,
    paid: u64,
}

/// A registered guarantee: its agency, `agency_seq`, and whether its account
/// was reclaimed.
#[derive(Clone, Copy, Debug)]
struct Rec {
    a: usize,
    s: u32,
    reclaimed: bool,
}

struct H {
    f: Fixture,
    keys: [[u8; 16]; N_AG],
    books: HashMap<usize, MBook>,
    recs: Vec<Rec>,
    /// Filed, unpaid claims.
    open: Vec<Claim>,
    /// Filings still open on chain (filed or paid), for `close_claim_filing`.
    filings: Vec<Claim>,
    created: u64,
    event_seq: u64,
    finalized: u32,
    stranger: Keypair,
}

fn decode<E: AnchorDeserialize + Discriminator>(data: &[u8]) -> Option<E> {
    let body = data[8..].strip_prefix(E::DISCRIMINATOR)?;
    Some(E::try_from_slice(body).expect("decode event"))
}

impl H {
    fn new() -> Self {
        record_events();
        let mut f = Fixture::new();
        set_time(&mut f.svm, T0);
        f.fund_reserve(2_000_000 * BRL);
        f.create_product(product_v1()).expect("create_product");
        f.activate_product(1, 1).expect("activate_product");
        let mut c = f.config();
        c.product_mask |= 1;
        f.write_config(&c);
        f.set_config(vec![
            ReserveParam::MaxClaimPerPeriod(1_000_000 * BRL),
            ReserveParam::MaxCoverAdjustBps(CAP_BPS),
        ])
        .expect("caps");
        f.enable_reclaim();
        let event_seq = f.state().event_seq;
        Self {
            f,
            keys: std::array::from_fn(|_| unique_agency_key()),
            books: HashMap::new(),
            recs: vec![],
            open: vec![],
            filings: vec![],
            created: 0,
            event_seq,
            finalized: 0,
            stranger: Keypair::new(),
        }
    }

    fn now(&self) -> i64 {
        clock(&self.f.svm).unix_timestamp
    }

    fn ensure_book(&mut self, a: usize) {
        if !self.books.contains_key(&a) {
            self.f.open_book(self.keys[a]).expect("open_agency_book");
            self.books.insert(a, MBook::default());
        }
    }

    fn mbook(&mut self, a: usize) -> &mut MBook {
        self.books.get_mut(&a).expect("model book")
    }

    fn record(&self, r: &Rec) -> Guarantee {
        self.f.record(&self.keys[r.a], r.s)
    }

    fn agency_of(&self, k: &[u8; 16]) -> usize {
        self.keys.iter().position(|x| x == k).expect("agency")
    }

    /// The `pick`-th record (not reclaimed) matching `want`.
    fn pick(&self, pick: u8, want: impl Fn(&Guarantee) -> bool) -> Option<Rec> {
        let c: Vec<Rec> = self
            .recs
            .iter()
            .filter(|r| !r.reclaimed && want(&self.record(r)))
            .copied()
            .collect();
        (!c.is_empty()).then(|| c[pick as usize % c.len()])
    }

    /// Raw bytes of every book slot and of the state.
    fn snapshot(&self) -> (Vec<Option<Vec<u8>>>, Vec<u8>) {
        let books = self
            .keys
            .iter()
            .map(|k| {
                self.f
                    .svm
                    .get_account(&book_pda(&self.f.pdas.config, k))
                    .map(|a| a.data)
            })
            .collect();
        (books, self.f.raw(&self.f.pdas.state))
    }

    fn send_payer(
        &mut self,
        ix: anchor_lang::solana_program::instruction::Instruction,
    ) -> TransactionResult {
        let payer = self.f.payer.insecure_clone();
        self.f.send(ix, &payer)
    }

    fn apply(&mut self, op: &Op) {
        match *op {
            Op::Register { ag, d, e } => {
                let a = ag as usize % N_AG;
                self.ensure_book(a);
                let s = self.books[&a].next_seq;
                let covers = [d as u64 * BRL, e as u64 * BRL, 0, 0];
                // A refusal (cap, zero cover) consumes no seq.
                if self
                    .f
                    .register_layout(layout_args(self.keys[a], s, covers))
                    .is_ok()
                {
                    let b = self.mbook(a);
                    b.count += 1;
                    b.next_seq += 1;
                    b.cover += covers.iter().sum::<u64>();
                    self.created += 1;
                    self.recs.push(Rec {
                        a,
                        s,
                        reclaimed: false,
                    });
                }
            }
            Op::File { pick, leg, pct } => {
                let Some(r) = self.pick(pick, |g| g.status != GUARANTEE_CLOSED) else {
                    return;
                };
                let leg = 1 + leg % 2;
                let l = *self.record(&r).leg(leg).unwrap();
                let free = l.cover - l.paid - l.provision;
                let c = Claim::at(self.keys[r.a], r.s, free * (pct % 101) as u64 / 100).leg(leg);
                if self.f.file_claim(c).is_ok() {
                    let b = self.mbook(r.a);
                    b.prov += c.amount;
                    b.filed += 1;
                    self.open.push(c);
                    self.filings.push(c);
                }
            }
            Op::Approve { pick } => {
                if let Some(&c) = self.open.get(pick as usize % self.open.len().max(1)) {
                    let _ = self.f.approve_claim(c);
                }
            }
            Op::Withdraw { pick } => {
                if self.open.is_empty() {
                    return;
                }
                let i = pick as usize % self.open.len();
                let c = self.open[i];
                if self.f.withdraw_filing(c).is_ok() {
                    let b = self.mbook(self.agency_of(&c.k));
                    b.prov -= c.amount;
                    self.open.swap_remove(i);
                }
            }
            Op::Pay { pick } => {
                if self.open.is_empty() {
                    return;
                }
                let i = pick as usize % self.open.len();
                let c = self.open[i];
                if self.f.pay_claim(c).is_ok() {
                    let b = self.mbook(self.agency_of(&c.k));
                    b.prov -= c.amount;
                    b.cover -= c.amount;
                    b.paid += c.amount;
                    self.open.swap_remove(i);
                }
            }
            Op::Propose { pick, bps } => {
                // Records that may be adjusted (most refusals are tested in
                // adjust_cover.rs), so finalize is reached often.
                let Some(r) = self.pick(pick, |g| {
                    g.status == GUARANTEE_ACTIVE
                        && g.open_claims == 0
                        && g.total_paid().unwrap() == 0
                        && g.flags & G_FLAG_PENDING_ADJ == 0
                }) else {
                    return;
                };
                let until = self.f.config().max_cover_adjust_until;
                if self.now() > until {
                    let until = self.now() + MAX_COVER_ADJUST_VALIDITY_SECS;
                    self.f
                        .set_config(vec![ReserveParam::MaxCoverAdjustUntil(until)])
                        .expect("date the cap");
                }
                let bps = (bps % (CAP_BPS + 1)) as u64;
                let covers = self
                    .record(&r)
                    .legs
                    .map(|l| l.cover * (10_000 + bps) / 10_000);
                let _ = self.f.adjust_cover(AdjustCoverArgs {
                    agency_key: self.keys[r.a],
                    agency_seq: r.s,
                    covers,
                    refs_root: unique_hash(),
                });
            }
            Op::Finalize { pick, wait } => {
                let Some(r) = self.pick(pick, |g| g.flags & G_FLAG_PENDING_ADJ != 0) else {
                    return;
                };
                if wait {
                    let p = self.f.pending_adjustment(&self.keys[r.a], r.s).unwrap();
                    let ready = p.pending_at as i64 + product_v1().adjust_delay_secs;
                    if self.now() < ready {
                        set_time(&mut self.f.svm, ready);
                    }
                }
                let before = self.record(&r).remaining_cover().unwrap();
                if self
                    .f
                    .finalize_cover_adjustment(self.keys[r.a], r.s)
                    .is_ok()
                {
                    let after = self.record(&r).remaining_cover().unwrap();
                    self.mbook(r.a).cover += after - before;
                    self.finalized += 1;
                }
            }
            Op::Cancel { pick, signer } => {
                let Some(r) = self.pick(pick, |g| g.flags & G_FLAG_PENDING_ADJ != 0) else {
                    return;
                };
                let k = match signer % 3 {
                    0 => self.f.operator.insecure_clone(),
                    1 => self.f.pauser.insecure_clone(),
                    _ => self.stranger.insecure_clone(),
                };
                let res = self.f.cancel_cover_adjustment(&k, self.keys[r.a], r.s);
                assert_eq!(res.is_ok(), signer % 3 != 2, "cancel by signer {signer}");
            }
            Op::Close { pick } => {
                let Some(r) = self.pick(pick, |g| g.status != GUARANTEE_CLOSED) else {
                    return;
                };
                let g = self.record(&r);
                let reason = if g.status == GUARANTEE_ACTIVE && g.total_paid().unwrap() == 0 {
                    CLOSE_VOID
                } else {
                    CLOSE_RELEASED
                };
                let released = g.remaining_cover().unwrap();
                if self.f.close_guarantee(self.keys[r.a], r.s, reason).is_ok() {
                    let b = self.mbook(r.a);
                    b.count -= 1;
                    b.cover -= released;
                }
            }
            Op::LiabilityEnd { pick, notice, back } => {
                let Some(r) = self.pick(pick, |g| {
                    matches!(
                        g.status,
                        GUARANTEE_ACTIVE | GUARANTEE_ENDING | GUARANTEE_ENDED
                    )
                }) else {
                    return;
                };
                let (reason, ts) = if notice {
                    (2, 0)
                } else {
                    (1, (self.now() - (back % (30 * DAY)) as i64).max(1) as u32)
                };
                let _ = self.f.record_liability_end(self.keys[r.a], r.s, reason, ts);
            }
            Op::AmendRefs { pick } => {
                let Some(r) = self.pick(pick, |g| g.status != GUARANTEE_CLOSED) else {
                    return;
                };
                let _ = self
                    .f
                    .amend_refs(self.keys[r.a], r.s, unique_hash(), 1 + pick % 4);
            }
            Op::CloseFiling { pick } => {
                if self.filings.is_empty() {
                    return;
                }
                let i = pick as usize % self.filings.len();
                let c = self.filings[i];
                let ix = self.f.close_claim_filing_ix(c.k, c.s, &c.notice);
                if self.send_payer(ix).is_ok() {
                    self.filings.swap_remove(i);
                }
            }
            Op::CloseAccount { pick } => {
                let Some(r) = self.pick(pick, |g| g.status == GUARANTEE_CLOSED) else {
                    return;
                };
                let ix = self.f.close_guarantee_account_ix(self.keys[r.a], r.s);
                if self.send_payer(ix).is_ok() {
                    let i = self
                        .recs
                        .iter()
                        .position(|x| x.a == r.a && x.s == r.s)
                        .unwrap();
                    self.recs[i].reclaimed = true;
                }
            }
            Op::Warp { secs } => {
                let t = self.now() + secs as i64;
                set_time(&mut self.f.svm, t);
            }
            Op::WrongBook {
                writer,
                ag,
                kind,
                other,
            } => {
                self.wrong_book(writer, ag as usize % N_AG, kind, other);
            }
        }
    }

    /// T2b: `writer`, called for agency `a`, with another agency's book
    /// (`kind` 0), a non-book account (1) or a book never opened (2) in the
    /// book slot, fails and moves no byte of any book or of the state.
    /// Returns `false` when `a` has no record the writer can name.
    fn wrong_book(&mut self, writer: Writer, a: usize, kind: u8, other: u8) -> bool {
        let k = self.keys[a];
        let op = self.f.operator.insecure_clone();
        let any = |_: &Guarantee| true;
        let pending = |g: &Guarantee| g.flags & G_FLAG_PENDING_ADJ != 0;
        let rec = |h: &Self, want: &dyn Fn(&Guarantee) -> bool| {
            h.recs
                .iter()
                .find(|r| r.a == a && !r.reclaimed && want(&h.record(r)))
                .copied()
        };
        let (ix, signer) = match writer {
            Writer::Register => {
                let s = self.books.get(&a).map_or(0, |b| b.next_seq);
                let ix = self
                    .f
                    .register_layout_ix(&op.pubkey(), layout_args(k, s, [BRL, 0, 0, 0]));
                (ix, op.insecure_clone())
            }
            Writer::Finalize | Writer::Cancel => {
                let Some(r) = rec(self, &pending) else {
                    return false;
                };
                if writer == Writer::Finalize {
                    let ix = self.f.finalize_cover_adjustment_ix(k, r.s);
                    (ix, self.f.payer.insecure_clone())
                } else {
                    let ix = self.f.cancel_cover_adjustment_ix(&op.pubkey(), k, r.s);
                    (ix, op.insecure_clone())
                }
            }
            // Signed by the protocol admin (ADR 0038 d5); the filing must
            // exist, as Anchor loads it before the book's seeds are checked.
            Writer::Withdraw => {
                let Some(c) = self.open.iter().find(|c| c.k == k).copied() else {
                    return false;
                };
                let admin = self.f.admin.insecure_clone();
                let ix = self.f.withdraw_filing_ix(&admin.pubkey(), c, c.amount, 0);
                (ix, admin)
            }
            Writer::CloseFiling => {
                let Some(c) = self.filings.iter().find(|c| c.k == k).copied() else {
                    return false;
                };
                let ix = self.f.close_claim_filing_ix(k, c.s, &c.notice);
                (ix, self.f.payer.insecure_clone())
            }
            _ => {
                // `adjust_cover` creates `pending` while Anchor loads the
                // accounts, before the book's seeds are checked: name a
                // record with none, so the book check is what refuses.
                let free = |g: &Guarantee| g.flags & G_FLAG_PENDING_ADJ == 0;
                let want: &dyn Fn(&Guarantee) -> bool = if writer == Writer::Propose {
                    &free
                } else {
                    &any
                };
                let Some(r) = rec(self, want) else {
                    return false;
                };
                let ix = match writer {
                    Writer::Propose => {
                        let covers = self.record(&r).legs.map(|l| l.cover + 1);
                        self.f.adjust_cover_ix(
                            &op.pubkey(),
                            &self.f.payer.pubkey(),
                            AdjustCoverArgs {
                                agency_key: k,
                                agency_seq: r.s,
                                covers,
                                refs_root: unique_hash(),
                            },
                        )
                    }
                    Writer::File => self.f.file_claim_ix(&op.pubkey(), Claim::at(k, r.s, 1)),
                    Writer::Pay => {
                        let payments = self.f.config().payments_account;
                        self.f
                            .pay_claim_ix(&op.pubkey(), Claim::at(k, r.s, 1), &payments)
                    }
                    Writer::Close => self.f.close_guarantee_ix(&op.pubkey(), k, r.s, CLOSE_VOID),
                    Writer::LiabilityEnd => {
                        self.f.record_liability_end_ix(&op.pubkey(), k, r.s, 2, 0)
                    }
                    Writer::AmendRefs => {
                        let root = self.f.record(&k, r.s).refs_root;
                        self.f
                            .amend_refs_ix(&op.pubkey(), k, r.s, root, unique_hash(), 1)
                    }
                    _ => unreachable!(),
                };
                (ix, op.insecure_clone())
            }
        };
        let wrong = match kind % 3 {
            0 => {
                let o = (a + 1 + other as usize % (N_AG - 1)) % N_AG;
                // The foreign book must exist, or Anchor fails earlier.
                self.ensure_book(o);
                book_pda(&self.f.pdas.config, &self.keys[o])
            }
            1 => self.f.pdas.state,
            _ => book_pda(&self.f.pdas.config, &unique_agency_key()),
        };
        let mut ix = ix;
        let right = book_pda(&self.f.pdas.config, &k);
        let slots: Vec<_> = ix
            .accounts
            .iter_mut()
            .filter(|m| m.pubkey == right)
            .collect();
        assert_eq!(slots.len(), 1, "{writer:?}: one book slot");
        slots.into_iter().for_each(|m| m.pubkey = wrong);

        let before = self.snapshot();
        let res = self.f.send(ix, &signer);
        match kind % 3 {
            0 => assert_anchor_err(res, ErrorCode::ConstraintSeeds),
            // The state PDA: owned by the program, another discriminator.
            1 => assert_anchor_err(res, ErrorCode::AccountDiscriminatorMismatch),
            _ => assert_anchor_err(res, ErrorCode::AccountNotInitialized),
        }
        assert!(
            self.snapshot() == before,
            "{writer:?} with a wrong book (kind {kind}) moved bytes"
        );
        true
    }

    /// After every step: the model against the records, the books against
    /// the model, the Σ equalities, `event_seq` and the enumeration.
    fn check(&self, ctx: &str) {
        let s = self.f.state();
        let config = self.f.pdas.config;

        // The model against the records (holds on any binary).
        for (&a, m) in &self.books {
            let recs: Vec<Guarantee> = self
                .recs
                .iter()
                .filter(|r| r.a == a && !r.reclaimed)
                .map(|r| self.record(r))
                .filter(|g| g.status != GUARANTEE_CLOSED)
                .collect();
            assert_eq!(m.count as usize, recs.len(), "{ctx}: agency {a} count");
            let cover: u64 = recs.iter().map(|g| g.remaining_cover().unwrap()).sum();
            let prov: u64 = recs
                .iter()
                .flat_map(|g| g.legs.iter().map(|l| l.provision))
                .sum();
            assert_eq!(
                (m.cover, m.prov),
                (cover, prov),
                "{ctx}: agency {a} records"
            );
        }

        // Every book against the model.
        let mut sum = MBook::default();
        for (&a, m) in &self.books {
            let b = self.f.book(&self.keys[a]);
            assert_eq!(b.agency_key, self.keys[a]);
            let got = MBook {
                count: b.guarantee_count,
                next_seq: b.next_agency_seq,
                cover: b.remaining_cover_sum,
                prov: b.provisions_sum,
                filed: b.claims_filed_count,
                paid: b.claims_paid_sum,
            };
            assert_eq!(&got, m, "{ctx}: book of agency {a} vs model");
            sum.count += got.count;
            sum.next_seq += got.next_seq;
            sum.cover += got.cover;
            sum.prov += got.prov;
            sum.paid += got.paid;
        }
        for (a, k) in self.keys.iter().enumerate() {
            if !self.books.contains_key(&a) {
                assert!(self.f.svm.get_account(&book_pda(&config, k)).is_none());
            }
        }

        // The five Σ equalities (plan §4) and the paid sum.
        assert_eq!(
            sum.cover, s.remaining_cover_total,
            "{ctx}: Σ remaining_cover_sum"
        );
        assert_eq!(sum.prov, s.provisions, "{ctx}: Σ provisions_sum");
        assert_eq!(
            sum.next_seq as u64, s.guarantees_created,
            "{ctx}: Σ next_agency_seq"
        );
        assert_eq!(sum.count, s.active_guarantees, "{ctx}: Σ guarantee_count");
        assert_eq!(self.books.len() as u32, s.books_opened, "{ctx}: #books");
        assert_eq!(sum.paid, s.claims_paid_total, "{ctx}: Σ claims_paid_sum");
        assert_eq!(s.guarantees_created, self.created, "{ctx}: created");
        assert_eq!(s.event_seq, self.event_seq, "{ctx}: event_seq");

        // Enumeration: for each agency the PDAs over `0..next_agency_seq` are
        // exactly its registrations; a missing one was reclaimed, with its
        // `GuaranteeFinalized`; nothing beyond `next_agency_seq`.
        let events = recorded_events();
        let finalized: HashSet<([u8; 16], u32)> = events
            .iter()
            .filter_map(|d| decode::<GuaranteeFinalized>(d))
            .map(|e| (e.agency_key, e.agency_seq))
            .collect();
        let registered: Vec<([u8; 16], u32)> = events
            .iter()
            .filter_map(|d| decode::<GuaranteeRegistered>(d))
            .map(|e| (e.agency_key, e.agency_seq))
            .collect();
        let unique: HashSet<_> = registered.iter().collect();
        assert_eq!(
            unique.len(),
            registered.len(),
            "{ctx}: an address initialised twice"
        );
        assert_eq!(registered.len() as u64, s.guarantees_created);
        let (mut live, mut closed) = (0u64, 0u64);
        for (&a, m) in &self.books {
            let k = self.keys[a];
            for seq in 0..m.next_seq {
                assert!(unique.contains(&(k, seq)), "{ctx}: ({a}, {seq}) registered");
                if self
                    .f
                    .svm
                    .get_account(&record_pda(&config, &k, seq))
                    .is_some()
                {
                    assert!(!finalized.contains(&(k, seq)));
                    live += 1;
                } else {
                    assert!(
                        finalized.contains(&(k, seq)),
                        "{ctx}: ({a}, {seq}) finalized"
                    );
                    closed += 1;
                }
            }
            assert!(self
                .f
                .svm
                .get_account(&record_pda(&config, &k, m.next_seq))
                .is_none());
        }
        assert_eq!(live + closed, s.guarantees_created, "{ctx}: closed + live");
        assert_eq!(closed as usize, finalized.len());
    }
}

impl H {
    /// One step: `op`, then `event_seq` (+1 per reserve event, each carrying
    /// its number), the book totals of the last `GuaranteeState` per agency,
    /// and `check`.
    fn step(&mut self, op: &Op, ctx: &str) {
        let n0 = recorded_events().len();
        self.apply(op);
        let new = recorded_events()[n0..].to_vec();
        let config = self.f.pdas.config.to_bytes();
        for d in new
            .iter()
            .filter(|d| &d[8..16] != RentWithdrawn::DISCRIMINATOR && d[16..48] == config)
        {
            self.event_seq += 1;
            let seq = u64::from_le_bytes(d[48..56].try_into().unwrap());
            assert_eq!(seq, self.event_seq, "{ctx}: event sequence");
        }
        let mut last = HashMap::new();
        for e in new.iter().filter_map(|d| decode::<GuaranteeState>(d)) {
            last.insert(e.agency_key, e);
        }
        for (k, e) in last {
            let m = self.books[&self.agency_of(&k)];
            assert_eq!(
                (e.remaining_cover_sum, e.provisions_sum, e.guarantee_count),
                (m.cover, m.prov, m.count),
                "{ctx}: GuaranteeState book totals"
            );
        }
        self.check(ctx);
    }
}

/// Runs `ops`, checking after every step; returns the harness.
fn run_ops(ops: &[Op]) -> H {
    let mut h = H::new();
    h.check("start");
    for (step, op) in ops.iter().enumerate() {
        h.step(op, &format!("step {step} {op:?}"));
    }
    h
}

fn writer() -> impl Strategy<Value = Writer> {
    // Finalize is permissionless: three times the draws.
    prop_oneof![
        1 => Just(Writer::Register),
        1 => Just(Writer::Propose),
        3 => Just(Writer::Finalize),
        1 => Just(Writer::Cancel),
        1 => Just(Writer::File),
        1 => Just(Writer::Pay),
        1 => Just(Writer::Close),
        1 => Just(Writer::LiabilityEnd),
        1 => Just(Writer::AmendRefs),
        1 => Just(Writer::CloseFiling),
        1 => Just(Writer::Withdraw),
    ]
}

fn any_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        // Room under `max_cover_per_guarantee` (30k) for a 4.5% step.
        4 => (any::<u8>(), 0u16..20_000, 0u16..8_000)
            .prop_map(|(ag, d, e)| Op::Register { ag, d, e }),
        2 => (any::<u8>(), any::<u8>(), any::<u8>())
            .prop_map(|(pick, leg, pct)| Op::File { pick, leg, pct }),
        1 => any::<u8>().prop_map(|pick| Op::Approve { pick }),
        1 => any::<u8>().prop_map(|pick| Op::Withdraw { pick }),
        3 => any::<u8>().prop_map(|pick| Op::Pay { pick }),
        // Weighted so finalize is reached in most cases (acceptance: >= 25%).
        5 => (any::<u8>(), any::<u16>()).prop_map(|(pick, bps)| Op::Propose { pick, bps }),
        5 => (any::<u8>(), prop::bool::weighted(0.7))
            .prop_map(|(pick, wait)| Op::Finalize { pick, wait }),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(pick, signer)| Op::Cancel { pick, signer }),
        2 => any::<u8>().prop_map(|pick| Op::Close { pick }),
        1 => (any::<u8>(), any::<bool>(), any::<u32>())
            .prop_map(|(pick, notice, back)| Op::LiabilityEnd { pick, notice, back }),
        1 => any::<u8>().prop_map(|pick| Op::AmendRefs { pick }),
        1 => any::<u8>().prop_map(|pick| Op::CloseFiling { pick }),
        1 => any::<u8>().prop_map(|pick| Op::CloseAccount { pick }),
        // Mostly past the 48 h delay and inside the proposal lifetime; the
        // long jumps run out claims tails, close delays and windows.
        6 => prop_oneof![
            3 => (2 * DAY)..=(5 * DAY),
            1 => 0u32..=(2 * DAY),
            1 => 0u32..=(400 * DAY),
        ].prop_map(|secs| Op::Warp { secs }),
        2 => (writer(), any::<u8>(), any::<u8>(), any::<u8>())
            .prop_map(|(writer, ag, kind, other)| Op::WrongBook { writer, ag, kind, other }),
    ]
}

/// T2a/T2b: every op, the model checked after every step; finalize is
/// reached in at least a quarter of the cases.
#[test]
fn t2_full() {
    const CASES: u32 = 48;
    // A fixed seed: the reach counts below are repeatable, never flaky.
    let mut runner = TestRunner::new_with_rng(
        Config {
            cases: CASES,
            failure_persistence: None,
            ..Config::default()
        },
        TestRng::deterministic_rng(RngAlgorithm::ChaCha),
    );
    let reached = Cell::new(0u32);
    // Cases that paid a claim, closed a guarantee, reclaimed a record.
    let (paid, closed, reclaimed) = (Cell::new(0u32), Cell::new(0u32), Cell::new(0u32));
    let bump = |c: &Cell<u32>, hit: bool| c.set(c.get() + hit as u32);
    runner
        .run(&prop::collection::vec(any_op(), 8..=64), |ops| {
            let h = run_ops(&ops);
            let s = h.f.state();
            bump(&reached, h.finalized > 0);
            bump(&paid, s.claims_paid_total > 0);
            bump(&closed, s.guarantees_created > s.active_guarantees as u64);
            bump(&reclaimed, s.closed_history_count > 0);
            Ok(())
        })
        .unwrap();
    println!(
        "of {CASES} cases: finalize {}, pay {}, close {}, reclaim {}",
        reached.get(),
        paid.get(),
        closed.get(),
        reclaimed.get()
    );
    assert!(paid.get() > 0 && closed.get() > 0 && reclaimed.get() > 0);
    assert!(
        4 * reached.get() >= CASES,
        "finalize reached in {}",
        reached.get()
    );
}

/// The spike's failing case, kept as a fixed regression: `file_claim`
/// books the provision in the book too.
#[test]
fn t2_register_then_file() {
    let h = run_ops(&[
        Op::Register {
            ag: 0,
            d: 10_000,
            e: 0,
        },
        Op::File {
            pick: 0,
            leg: 0,
            pct: 50,
        },
    ]);
    let b = h.f.book(&h.keys[0]);
    assert_eq!((b.provisions_sum, b.claims_filed_count), (5_000 * BRL, 1));
}

/// A guarantee adjusted, claimed, paid, ended and closed leaves its book at
/// zero.
#[test]
fn close_after_pay_and_adjust_brings_the_book_to_zero() {
    let mut h = H::new();
    let ops = [
        Op::Register {
            ag: 0,
            d: 10_000,
            e: 2_000,
        },
        Op::Propose { pick: 0, bps: 400 },
        Op::Warp { secs: 2 * DAY },
        Op::Finalize {
            pick: 0,
            wait: false,
        },
        Op::Warp { secs: 61 * DAY },
        Op::File {
            pick: 0,
            leg: 0,
            pct: 30,
        },
        Op::Pay { pick: 0 },
        Op::LiabilityEnd {
            pick: 0,
            notice: false,
            back: 0,
        },
        Op::Warp { secs: 366 * DAY },
        Op::Close { pick: 0 },
    ];
    for op in &ops {
        h.step(op, &format!("{op:?}"));
    }
    assert_eq!(h.finalized, 1, "the adjustment was finalized");
    let b = h.f.book(&h.keys[0]);
    assert!(b.claims_paid_sum > 0, "a claim was paid");
    assert_eq!(
        (b.guarantee_count, b.remaining_cover_sum, b.provisions_sum),
        (0, 0, 0)
    );
    assert_eq!(b.next_agency_seq, 1);
    assert_eq!(h.f.record(&h.keys[0], 0).status, GUARANTEE_CLOSED);
}

/// T2b, every writer and every kind of wrong book, on a state where each
/// writer has a record to name (a pending adjustment, an open filing).
#[test]
fn every_writer_refuses_a_foreign_a_non_book_and_a_missing_book() {
    let mut h = H::new();
    for op in [
        Op::Register {
            ag: 0,
            d: 1_000,
            e: 0,
        },
        Op::Register {
            ag: 0,
            d: 1_000,
            e: 0,
        },
        Op::Register {
            ag: 1,
            d: 1_000,
            e: 0,
        },
        Op::Propose { pick: 0, bps: 100 },
        Op::File {
            pick: 1,
            leg: 0,
            pct: 10,
        },
        // An open filing of agency 0 for the `withdraw_filing` case.
        Op::File {
            pick: 0,
            leg: 0,
            pct: 10,
        },
    ] {
        h.step(&op, &format!("{op:?}"));
    }
    assert!(h.f.pending_adjustment(&h.keys[0], 0).is_some());
    for w in WRITERS {
        for kind in 0..3 {
            let op = Op::WrongBook {
                writer: w,
                ag: 0,
                kind,
                other: 0,
            };
            h.step(&op, &format!("{op:?}"));
            assert!(h.wrong_book(w, 0, kind, 0), "{w:?}: no record to name");
        }
    }
    h.check("after every refusal");
}

/// The writer contexts' source: `(file, struct body)` for every
/// `#[derive(Accounts)]` struct that takes an `AgencyBook`.
fn book_contexts() -> Vec<(String, String)> {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../programs/mutav/src/instructions");
    let mut out = vec![];
    for dir in ["admin", "operator", "public"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            let src = std::fs::read_to_string(&path).unwrap();
            for part in src.split("#[derive(Accounts)]").skip(1) {
                let body = &part[..part.find("\n}\n").unwrap_or(part.len())];
                if body.contains("AgencyBook>") {
                    out.push((path.display().to_string(), body.to_owned()));
                }
            }
        }
    }
    out
}

/// The `#[account(...)]` attribute of field `name` in a context body.
fn attr_of<'a>(body: &'a str, name: &str) -> &'a str {
    let at = body
        .find(&format!("pub {name}:"))
        .unwrap_or_else(|| panic!("field {name}"));
    &body[body[..at].rfind("#[account(").unwrap()..at]
}

/// The seed list `[...]` of an attribute, whitespace removed.
fn seeds_of(attr: &str) -> String {
    let s = &attr[attr.find("seeds = [").expect("seeds") + "seeds = [".len()..];
    let s = &s[..s.find(']').unwrap()];
    s.split_whitespace().collect()
}

/// Plan §4 lint: in every context that takes a book, the book and the
/// guarantee derive from one `agency_key` expression, and the book checks
/// its stored key against the same one.
#[test]
fn every_book_context_binds_book_and_guarantee_to_one_agency_key() {
    let ctxs = book_contexts();
    assert!(ctxs.len() >= 10, "found {} book contexts", ctxs.len());
    for (file, body) in ctxs {
        // ADR 0038 d3: activation takes the book of its param as an
        // optional account and checks its PDA from the param's `agency_key`
        // in the handler; it writes only `exposure_limit`.
        if body.contains("pub struct ActivateConfigChange") {
            continue;
        }
        let book = seeds_of(attr_of(&body, "book"));
        let key = book
            .split(',')
            .nth(2)
            .unwrap_or_else(|| panic!("{file}: book seeds {book}"))
            .trim_end_matches(".as_ref()")
            .to_owned();
        assert!(
            key == "agency_key" || key == "args.agency_key",
            "{file}: book keyed on {key}"
        );
        assert_eq!(
            book,
            format!("BOOK_SEED,reserve_config.key().as_ref(),{key}.as_ref()"),
            "{file}"
        );
        if body.contains("pub guarantee:") {
            let g = seeds_of(attr_of(&body, "guarantee"));
            assert!(
                g.starts_with(&format!(
                    "GUARANTEE_SEED,reserve_config.key().as_ref(),{key}.as_ref(),"
                )),
                "{file}: guarantee seeds {g}"
            );
        } else {
            // `open_agency_book` creates the book; `set_agency_exposure_limit`
            // writes only its limit (ADR 0038 d3). Neither names a guarantee.
            assert!(
                body.contains("init,") || body.contains("pub struct SetAgencyExposureLimit"),
                "{file}: a book context without a guarantee"
            );
            if body.contains("init,") {
                continue;
            }
        }
        let attr = attr_of(&body, "book");
        assert!(
            attr.contains(&format!("book.agency_key == {key} @")),
            "{file}: stored key check"
        );
    }
}

/// No instruction closes or reallocs an `AgencyBook`: no book attribute
/// carries `close` or `realloc`, and the IDL lists the book only on the
/// contexts found in the source.
#[test]
fn no_instruction_closes_or_reallocs_a_book() {
    let ctxs = book_contexts();
    for (file, body) in &ctxs {
        let attr = attr_of(body, "book");
        assert!(
            !attr.contains("close") && !attr.contains("realloc"),
            "{file}: {attr}"
        );
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let idl: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("target/idl/mutav.json"))
            .expect("target/idl/mutav.json: run `anchor build`"),
    )
    .unwrap();
    let users = idl["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|ix| {
            ix["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|acc| acc["name"] == "book")
        })
        .count();
    assert_eq!(users, ctxs.len(), "IDL book users vs source contexts");
}
