//! SPIKE (throwaway): `AgencyBook` compute units and transaction size.
//! Run on the same code before and after the book lands.
//!
//! ```text
//! cargo test -p mutav-tests --test agency_book -- --nocapture
//! ```

use std::collections::HashMap;

use anchor_lang::error::ErrorCode;
use mutav::{
    constants::*, errors::MutavError, events::GuaranteeRegistered, AdjustCoverArgs, ConfigParam,
};
use mutav_tests::helpers::*;
use proptest::prelude::*;
use solana_keypair::Keypair;
use solana_signer::Signer;

const SAMPLES: usize = 12;

fn range(v: &[u64]) -> (u64, u64) {
    (*v.iter().min().unwrap(), *v.iter().max().unwrap())
}

fn tx_size(f: &Fixture, ix: anchor_lang::solana_program::instruction::Instruction) -> usize {
    // payer + operator signatures (1 B count + 64 B each) + the legacy message.
    let msg = solana_message::Message::new(&[ix], Some(&f.payer.pubkey()));
    1 + 2 * 64 + msg.serialize().len()
}

#[test]
fn spike_cu_register_and_close() {
    let (mut reg, mut reg2, mut close) = (vec![], vec![], vec![]);
    let (mut reg_sz, mut close_sz) = (0, 0);
    for _ in 0..SAMPLES {
        let mut f = Fixture::new();
        f.fund_reserve(100_000 * BRL);
        let ag = unique_hash();
        let a = guarantee_args(ag, 10_000 * BRL, 5_000 * BRL);
        reg.push(
            f.register(a.clone())
                .expect("register")
                .compute_units_consumed,
        );
        let b = guarantee_args(ag, 10_000 * BRL, 5_000 * BRL);
        reg2.push(
            f.register(b.clone())
                .expect("register 2")
                .compute_units_consumed,
        );
        close.push(
            f.close_guarantee(a.id)
                .expect("close")
                .compute_units_consumed,
        );
        let op = f.operator.pubkey();
        reg_sz = tx_size(&f, f.register_guarantee_ix(&op, guarantee_args(ag, BRL, 0)));
        close_sz = tx_size(&f, f.close_guarantee_ix(&op, b.id));
    }
    let mut open = vec![];
    for _ in 0..SAMPLES {
        let mut f = Fixture::new();
        open.push(
            f.open_agency_book(&unique_hash())
                .expect("open")
                .compute_units_consumed,
        );
    }
    println!("open_agency_book CU {:?}", range(&open));
    println!("register_guarantee (1st of agency) CU {:?}", range(&reg));
    println!("register_guarantee (2nd of agency) CU {:?}", range(&reg2));
    println!("close_guarantee CU {:?}", range(&close));
    println!("tx bytes: register {reg_sz}, close {close_sz}");
}

// ---------------------------------------------------------------------------
// T2a: Σ books = VaultState, per-agency book = its live records
// (index-based `Vec<Op>` proptest, 5 agencies)
// ---------------------------------------------------------------------------

const N_AG: usize = 5;
const T0: i64 = 1_700_000_000;
const CAP_BPS: u16 = 450;

/// Ops carry indices, resolved modulo the live set at run time, so a shrunk
/// sequence stays valid.
#[derive(Clone, Debug)]
enum Op {
    Register { ag: u8, d: u16, e: u16 },
    Close { pick: u8 },
    Propose { pick: u8, bps: u16 },
    Finalize { pick: u8 },
    Cancel { pick: u8, signer: u8 },
    File { pick: u8, pct: u8 },
    Pay { pick: u8 },
    Warp { secs: u32 },
    WrongBook { writer: Writer, ag: u8, other: u8 },
}

/// The writers that take a book. On the spike only `Register` and `Close` do.
#[derive(Clone, Copy, Debug)]
enum Writer {
    Register,
    Close,
    Finalize,
    File,
    Pay,
}

/// What the book of an agency must hold (ADR 0036 semantics).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MBook {
    count: u64,
    next_seq: u64,
    cover: u64,
    prov: u64,
}

struct H {
    f: Fixture,
    ags: [[u8; 32]; N_AG],
    live: Vec<(usize, [u8; 32])>,
    claims: Vec<Claim>,
    books: HashMap<[u8; 16], MBook>,
    created: u64,
    stranger: Keypair,
}

fn key(ag: &[u8; 32]) -> [u8; 16] {
    ag[..16].try_into().unwrap()
}

impl H {
    fn new() -> Self {
        let mut f = Fixture::new();
        f.fund_reserve(2_000_000 * BRL);
        f.set_config(vec![ConfigParam::MaxCoverAdjustBps(CAP_BPS)])
            .expect("post the cap");
        set_time(&mut f.svm, T0);
        Self {
            f,
            ags: std::array::from_fn(|_| unique_hash()),
            live: vec![],
            claims: vec![],
            books: HashMap::new(),
            created: 0,
            stranger: Keypair::new(),
        }
    }

    fn ensure_book(&mut self, a: usize) {
        let k = key(&self.ags[a]);
        if !self.books.contains_key(&k) {
            self.f
                .open_agency_book(&self.ags[a])
                .expect("open_agency_book");
            self.books.insert(k, MBook::default());
        }
    }

    fn mbook(&mut self, a: usize) -> &mut MBook {
        self.books.get_mut(&key(&self.ags[a])).expect("model book")
    }

    fn now(&self) -> i64 {
        clock(&self.f.svm).unix_timestamp
    }

    fn remaining(&self, id: &[u8; 32]) -> u64 {
        remaining_cover(&self.f.guarantee(id))
    }

    /// The `pick`-th live guarantee with a pending adjustment.
    fn pending(&self, pick: u8) -> Option<(usize, [u8; 32])> {
        let p: Vec<_> = self
            .live
            .iter()
            .filter(|(_, id)| self.f.guarantee(id).pending_at != 0)
            .collect();
        p.get(pick as usize % p.len().max(1)).map(|x| **x)
    }

    /// Raw bytes of every book slot and of the state (binding: A0).
    fn snapshot(&self) -> (Vec<Option<Vec<u8>>>, Vec<u8>) {
        let books = self
            .ags
            .iter()
            .map(|ag| {
                self.f
                    .svm
                    .get_account(&book_pda(&self.f.pdas.config, ag))
                    .map(|a| a.data)
            })
            .collect();
        (
            books,
            self.f.svm.get_account(&self.f.pdas.state).unwrap().data,
        )
    }

    fn apply(&mut self, op: &Op) {
        let op_key = self.f.operator.insecure_clone();
        match *op {
            Op::Register { ag, d, e } => {
                let a = ag as usize % N_AG;
                self.ensure_book(a);
                let args = guarantee_args(self.ags[a], d as u64 * BRL, e as u64 * BRL);
                let seq = self.mbook(a).next_seq;
                let ix = self
                    .f
                    .register_guarantee_seq_ix(&op_key.pubkey(), args.clone(), seq);
                // A refusal (cap, free capital, zero cover) consumes no seq.
                if self.f.send(ix, &op_key).is_ok() {
                    let b = self.mbook(a);
                    b.count += 1;
                    b.next_seq += 1;
                    b.cover += (d as u64 + e as u64) * BRL;
                    self.created += 1;
                    self.live.push((a, args.id));
                }
            }
            Op::Close { pick } => {
                if self.live.is_empty() {
                    return;
                }
                let i = pick as usize % self.live.len();
                let (a, id) = self.live[i];
                let released = self.remaining(&id);
                if self.f.close_guarantee(id).is_ok() {
                    let b = self.mbook(a);
                    b.count -= 1;
                    b.cover -= released;
                    self.live.swap_remove(i);
                }
            }
            Op::Propose { pick, bps } => {
                let Some(&(_, id)) = self.live.get(pick as usize % self.live.len().max(1)) else {
                    return;
                };
                let g = self.f.guarantee(&id);
                let bps = (bps % (CAP_BPS + 1)) as u64;
                let up = |c: u64| c * (10_000 + bps) / 10_000;
                let until = self.now() + MAX_COVER_ADJUST_VALIDITY_SECS;
                self.f
                    .set_config(vec![ConfigParam::MaxCoverAdjustUntil(until)])
                    .expect("date the cap");
                let args = AdjustCoverArgs {
                    default_cover: up(g.default_cover),
                    exit_cover: up(g.exit_cover),
                    refs_hash: unique_hash(),
                };
                let _ = self.f.adjust_cover(id, args);
            }
            Op::Finalize { pick } => {
                let Some((a, id)) = self.pending(pick) else {
                    return;
                };
                let before = self.remaining(&id);
                if self.f.finalize_cover_adjustment(id).is_ok() {
                    let after = self.remaining(&id);
                    self.mbook(a).cover += after - before;
                }
            }
            Op::Cancel { pick, signer } => {
                let Some((_, id)) = self.pending(pick) else {
                    return;
                };
                let k = match signer % 3 {
                    0 => self.f.operator.insecure_clone(),
                    1 => self.f.pauser.insecure_clone(),
                    _ => self.stranger.insecure_clone(),
                };
                if self.f.cancel_cover_adjustment(&k, id).is_ok() {
                    assert!(signer % 3 != 2, "a stranger cancelled an adjustment");
                }
            }
            Op::File { pick, pct } => {
                let Some(&(a, id)) = self.live.get(pick as usize % self.live.len().max(1)) else {
                    return;
                };
                let g = self.f.guarantee(&id);
                let free = g.default_cover - g.default_paid - g.provision_default;
                let c = Claim {
                    id,
                    agency_id: g.agency_id,
                    leg: LEG_DEFAULT,
                    amount: free * (pct % 101) as u64 / 100,
                    notice: unique_hash(),
                };
                if self.f.file_claim(c).is_ok() {
                    self.mbook(a).prov += c.amount;
                    self.claims.push(c);
                }
            }
            Op::Pay { pick } => {
                if self.claims.is_empty() {
                    return;
                }
                let i = pick as usize % self.claims.len();
                let c = self.claims[i];
                let a = self.ags.iter().position(|ag| *ag == c.agency_id).unwrap();
                if self.f.pay_claim(c).is_ok() {
                    let b = self.mbook(a);
                    b.prov -= c.amount;
                    b.cover -= c.amount;
                    self.claims.swap_remove(i);
                }
            }
            Op::Warp { secs } => {
                let t = self.now() + secs as i64;
                set_time(&mut self.f.svm, t);
            }
            Op::WrongBook { writer, ag, other } => self.wrong_book(writer, ag, other),
        }
    }

    /// T2b: a writer handed another agency's book fails with `ConstraintSeeds`
    /// and moves no byte of any book or of the state.
    fn wrong_book(&mut self, writer: Writer, ag: u8, other: u8) {
        let a = ag as usize % N_AG;
        let o = (a + 1 + other as usize % (N_AG - 1)) % N_AG;
        self.ensure_book(o); // the wrong book must exist, or Anchor fails earlier
        let op_key = self.f.operator.insecure_clone();
        let wrong = book_pda(&self.f.pdas.config, &self.ags[o]);
        let ix = match writer {
            Writer::Register => {
                let seq = self.books.get(&key(&self.ags[a])).map_or(0, |b| b.next_seq);
                let args = guarantee_args(self.ags[a], BRL, 0);
                let mut ix = self
                    .f
                    .register_guarantee_seq_ix(&op_key.pubkey(), args, seq);
                ix.accounts[4].pubkey = wrong; // operator, config, state, guarantee, book
                ix
            }
            Writer::Close => {
                let Some(&(_, id)) = self.live.iter().find(|(x, _)| *x == a) else {
                    return;
                };
                self.f
                    .close_guarantee_book_ix(&op_key.pubkey(), id, CLOSE_RELEASED, wrong)
            }
            // shortcut: finalize/file/pay take no book on the spike; wire them
            // here when ADR 0036 adds the account.
            Writer::Finalize | Writer::File | Writer::Pay => return,
        };
        let before = self.snapshot();
        assert_anchor_err(self.f.send(ix, &op_key), ErrorCode::ConstraintSeeds);
        assert!(
            self.snapshot() == before,
            "{writer:?} with a wrong book moved bytes"
        );
    }

    /// T2a, after every step. The model is first checked against the live
    /// records and `VaultState` (it must hold on any binary), then, when
    /// `books`, the on-chain books against the model.
    fn check(&self, ctx: &str, books: bool) {
        let s = self.f.state();
        let mut sum = MBook::default();
        for (i, ag) in self.ags.iter().enumerate() {
            let recs: Vec<_> = self
                .live
                .iter()
                .filter(|(a, _)| *a == i)
                .map(|(_, id)| self.f.guarantee(id))
                .collect();
            assert!(
                recs.iter().all(|g| g.status == GUARANTEE_ACTIVE),
                "{ctx}: live set"
            );
            let m = self.books.get(&key(ag)).copied().unwrap_or_default();
            let rec = MBook {
                count: recs.len() as u64,
                next_seq: m.next_seq,
                cover: recs.iter().map(remaining_cover).sum(),
                prov: recs
                    .iter()
                    .map(|g| g.provision_default + g.provision_exit)
                    .sum(),
            };
            assert_eq!(m, rec, "{ctx}: model of agency {i} vs its records");
            sum.count += m.count;
            sum.cover += m.cover;
            sum.prov += m.prov;
        }
        assert_eq!(sum.cover, s.remaining_cover_total, "{ctx}: Σ model cover");
        assert_eq!(sum.prov, s.provisions, "{ctx}: Σ model provisions");
        assert_eq!(
            sum.count, s.active_guarantees as u64,
            "{ctx}: Σ model count"
        );
        if !books {
            return;
        }

        let (mut opened, mut chain) = (0, MBook::default());
        let mut seen = std::collections::HashSet::new();
        for ag in &self.ags {
            if !seen.insert(key(ag)) {
                continue;
            }
            let Some(b) = self.f.book(ag) else { continue };
            opened += 1;
            let got = MBook {
                count: b.guarantee_count as u64,
                next_seq: b.next_agency_seq,
                cover: b.remaining_cover_sum,
                prov: b.provisions_sum,
            };
            chain.count += got.count;
            chain.next_seq += got.next_seq;
            chain.cover += got.cover;
            chain.prov += got.prov;
        }
        assert_eq!(
            chain.cover, s.remaining_cover_total,
            "{ctx}: Σ remaining_cover_sum"
        );
        assert_eq!(chain.prov, s.provisions, "{ctx}: Σ provisions_sum");
        assert_eq!(
            chain.count, s.active_guarantees as u64,
            "{ctx}: Σ guarantee_count"
        );
        // shortcut: after ADR 0036 compare with `state.guarantees_created`.
        assert_eq!(chain.next_seq, self.created, "{ctx}: Σ next_agency_seq");
        // shortcut: after ADR 0036 compare with `state.books_opened`.
        assert_eq!(opened, self.books.len(), "{ctx}: #books");
        for (i, ag) in self.ags.iter().enumerate() {
            let Some(b) = self.f.book(ag) else { continue };
            let got = MBook {
                count: b.guarantee_count as u64,
                next_seq: b.next_agency_seq,
                cover: b.remaining_cover_sum,
                prov: b.provisions_sum,
            };
            assert_eq!(
                got,
                self.books[&key(ag)],
                "{ctx}: book of agency {i} vs model"
            );
        }
    }
}

fn run_ops(ops: &[Op], books: bool) {
    let mut h = H::new();
    h.check("start", books);
    for (step, op) in ops.iter().enumerate() {
        h.apply(op);
        h.check(&format!("step {step} {op:?}"), books);
    }
}

fn register_close() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (any::<u8>(), 0u16..40_000, 0u16..20_000).prop_map(|(ag, d, e)| Op::Register { ag, d, e }),
        1 => any::<u8>().prop_map(|pick| Op::Close { pick }),
    ]
}

fn wrong_book() -> impl Strategy<Value = Op> {
    // Finalize is permissionless: highest weight once it takes a book.
    let writer = prop_oneof![
        2 => Just(Writer::Register),
        2 => Just(Writer::Close),
        4 => Just(Writer::Finalize),
        1 => Just(Writer::File),
        1 => Just(Writer::Pay),
    ];
    (writer, any::<u8>(), any::<u8>()).prop_map(|(writer, ag, other)| Op::WrongBook {
        writer,
        ag,
        other,
    })
}

fn any_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => register_close(),
        2 => (any::<u8>(), any::<u16>()).prop_map(|(pick, bps)| Op::Propose { pick, bps }),
        3 => any::<u8>().prop_map(|pick| Op::Finalize { pick }),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(pick, signer)| Op::Cancel { pick, signer }),
        2 => (any::<u8>(), any::<u8>()).prop_map(|(pick, pct)| Op::File { pick, pct }),
        2 => any::<u8>().prop_map(|pick| Op::Pay { pick }),
        // Mostly past the 48 h delay and inside the 45-day cap date; the long
        // jumps reach the next anniversary window.
        3 => prop_oneof![
            3 => (2 * 86_400u32)..=(5 * 86_400),
            1 => 0u32..=(2 * 86_400),
            1 => 0u32..=(400 * 86_400),
        ].prop_map(|secs| Op::Warp { secs }),
        1 => wrong_book(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    /// T2a(a): Register and Close only. Must pass on the spike.
    #[test]
    fn t2_register_close(ops in prop::collection::vec(register_close(), 1..=64)) {
        run_ops(&ops, true);
    }

    /// T2b: wrong-book calls interleaved with Register and Close.
    #[test]
    fn t2b_wrong_book(ops in prop::collection::vec(prop_oneof![3 => register_close(), 1 => wrong_book()], 1..=64)) {
        run_ops(&ops, true);
    }

    /// T2a(b): every op. Required once ADR 0036 lands.
    #[test]
    #[ignore = "ADR 0036 writers not built"]
    fn t2_full(ops in prop::collection::vec(any_op(), 1..=64)) {
        run_ops(&ops, true);
    }

    /// The `t2_full` model against the records and `VaultState` only (no
    /// books), so the model itself is checked on the spike.
    #[test]
    fn t2_full_model(ops in prop::collection::vec(any_op(), 1..=64)) {
        run_ops(&ops, false);
    }
}

/// `t2_full` can fail: on the spike `file_claim` books the provision in
/// `VaultState` but not in the book.
#[test]
#[should_panic(expected = "Σ provisions_sum")]
fn t2_full_fails_on_the_spike() {
    run_ops(
        &[
            Op::Register {
                ag: 0,
                d: 10_000,
                e: 0,
            },
            Op::File { pick: 0, pct: 50 },
        ],
        true,
    );
}

/// Spike hazard: the book key is `agency_id[..16]`, so two agencies sharing
/// their first 16 bytes share one book. After ADR 0036, assert two books.
#[test]
fn spike_agencies_sharing_a_16_byte_prefix_share_a_book() {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    let a = unique_hash();
    let mut b = a;
    b[31] ^= 1;
    assert_eq!(book_pda(&f.pdas.config, &a), book_pda(&f.pdas.config, &b));
    f.register(guarantee_args(a, 1_000 * BRL, 0)).unwrap();
    f.register(guarantee_args(b, 2_000 * BRL, 0)).unwrap();
    let book = f.book(&b).unwrap();
    assert_eq!(book.guarantee_count, 2);
    assert_eq!(book.next_agency_seq, 2);
    assert_eq!(book.remaining_cover_sum, 3_000 * BRL);
}

/// No instruction closes or reallocs an `AgencyBook`: the IDL lists the book
/// only on its three writers, and none of their account attributes on it
/// carries `close` or `realloc`.
#[test]
fn no_instruction_closes_or_reallocs_a_book() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let idl: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("target/idl/mutav.json"))
            .expect("target/idl/mutav.json: run `anchor build`"),
    )
    .unwrap();
    // Seeds over a slice (`agency_id[..16]`) are not in the IDL, so match the
    // account name too.
    let is_book = |acc: &serde_json::Value| {
        acc["name"].as_str().is_some_and(|n| n.contains("book"))
            || acc["pda"]["seeds"][0]["value"].as_array().is_some_and(|v| {
                v.iter()
                    .map(|x| x.as_u64().unwrap() as u8)
                    .collect::<Vec<_>>()
                    == AGENCY_BOOK_SEED
            })
    };
    let mut users: Vec<String> = idl["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|ix| ix["accounts"].as_array().unwrap().iter().any(is_book))
        .map(|ix| ix["name"].as_str().unwrap().to_owned())
        .collect();
    users.sort();
    assert_eq!(
        users,
        ["close_guarantee", "open_agency_book", "register_guarantee"]
    );
    // The IDL does not record `close =` or `realloc`: read the attributes.
    for name in &users {
        let src = std::fs::read_to_string(root.join(format!(
            "programs/mutav/src/instructions/operator/{name}.rs"
        )))
        .unwrap();
        let at = src.find("AgencyBook>").expect("book field");
        let attr = &src[src[..at].rfind("#[account(").unwrap()..at];
        assert!(
            !attr.contains("close") && !attr.contains("realloc"),
            "{name}: {attr}"
        );
    }
}

// ---------------------------------------------------------------------------
// Binding: another agency's book is refused
// ---------------------------------------------------------------------------

fn two_agencies() -> (Fixture, [u8; 32], [u8; 32], [u8; 32]) {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    let (a, b) = (unique_hash(), unique_hash());
    let ga = guarantee_args(a, 10_000 * BRL, 0);
    f.register(ga.clone()).unwrap();
    f.register(guarantee_args(b, 10_000 * BRL, 0)).unwrap();
    (f, a, b, ga.id)
}

#[test]
fn spike_close_with_another_agencys_book_is_refused() {
    let (mut f, a, b, id) = two_agencies();
    let op = f.operator.insecure_clone();
    let (ba, bb) = (f.book(&a).unwrap(), f.book(&b).unwrap());
    let wrong = book_pda(&f.pdas.config, &b);
    let ix = f.close_guarantee_book_ix(&op.pubkey(), id, CLOSE_RELEASED, wrong);
    assert_anchor_err(f.send(ix, &op), ErrorCode::ConstraintSeeds);
    // Nothing moved.
    assert_eq!(
        f.book(&a).unwrap().remaining_cover_sum,
        ba.remaining_cover_sum
    );
    assert_eq!(
        f.book(&b).unwrap().remaining_cover_sum,
        bb.remaining_cover_sum
    );
    assert_eq!(f.guarantee(&id).status, GUARANTEE_ACTIVE);
    // A random account at the book slot fails too (not a book PDA).
    let ix = f.close_guarantee_book_ix(&op.pubkey(), id, CLOSE_RELEASED, f.pdas.state);
    assert!(f.send(ix, &op).is_err());
    f.close_guarantee(id).expect("the right book closes it");
}

#[test]
fn spike_register_with_another_agencys_book_is_refused() {
    let (mut f, _a, b, _) = two_agencies();
    let op = f.operator.insecure_clone();
    // The ix names agency `c` but passes agency `b`'s book.
    let args = guarantee_args(unique_hash(), BRL, 0);
    let mut ix = f.register_guarantee_seq_ix(&op.pubkey(), args, 1);
    let wrong = book_pda(&f.pdas.config, &b);
    ix.accounts[4].pubkey = wrong; // operator, config, state, guarantee, book
    assert_anchor_err(f.send(ix, &op), ErrorCode::ConstraintSeeds);
    assert_eq!(f.book(&b).unwrap().next_agency_seq, 1);
}

#[test]
fn spike_register_needs_an_open_book() {
    let mut f = Fixture::new();
    f.fund_reserve(10_000 * BRL);
    let op = f.operator.insecure_clone();
    let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(unique_hash(), BRL, 0), 0);
    assert_anchor_err(f.send(ix, &op), ErrorCode::AccountNotInitialized);
}

#[test]
fn spike_seq_must_be_the_books_next() {
    let mut f = Fixture::new();
    f.fund_reserve(100_000 * BRL);
    let ag = unique_hash();
    let op = f.operator.insecure_clone();
    let meta = f.register(guarantee_args(ag, BRL, 0)).unwrap(); // seq 0
    assert_eq!(events::<GuaranteeRegistered>(&meta)[0].agency_seq, 0);
    for bad in [0u64, 2, u64::MAX] {
        let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(ag, BRL, 0), bad);
        assert_mutav_err(f.send(ix, &op), MutavError::AgencySeqMismatch);
    }
    let ix = f.register_guarantee_seq_ix(&op.pubkey(), guarantee_args(ag, BRL, 0), 1);
    f.send(ix, &op).expect("seq 1");
    assert_eq!(f.book(&ag).unwrap().next_agency_seq, 2);
}

#[test]
fn spike_open_twice_fails_and_needs_the_operator() {
    let mut f = Fixture::new();
    let ag = unique_hash();
    f.open_agency_book(&ag).unwrap();
    assert_already_in_use(f.open_agency_book(&ag));
    let k = f.admin.insecure_clone();
    let ix = f.open_agency_book_ix(&k.pubkey(), &unique_hash());
    assert_mutav_err(f.send(ix, &k), MutavError::Unauthorized);
}
