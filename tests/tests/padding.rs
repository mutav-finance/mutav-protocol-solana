//! Padding (spec §14.2 R4, R6; §14.7 items 4 and 5): every `init` leaves
//! `_reserved` all zero, and bytes a newer binary may have written into
//! `_reserved` survive every instruction (accounts are updated in place).

use mutav::{
    constants::{LOCKED_MIN_SHARES, NAV_SCALE, PROGRAM_LAYOUT_VERSION},
    state::ReserveConfig,
};
use mutav_tests::helpers::*;

/// Top-level `_reserved` length of `ReserveConfig`, `VaultState` and
/// `ProtocolConfig` (the ADR 0033 layouts).
const CONFIG_PAD: usize = 496;
const STATE_PAD: usize = 396;
const PROTOCOL_PAD: usize = 177;
/// `VaultState._reserved_tail`, after `event_seq` and `event_hash`.
const STATE_TAIL_PAD: usize = 24;

/// Every `_reserved` region of `ReserveConfig`, top-level and nested.
fn config_padding(c: &ReserveConfig) -> Vec<Vec<u8>> {
    vec![c._reserved.to_vec(), c.caps._reserved.to_vec()]
}

/// Deterministic pseudo-random bytes (xorshift), never all zero.
fn noise(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8 | 1
        })
        .collect()
}

fn inject_noise(f: &mut Fixture, seed: u64) {
    let mut c = f.config();
    c._reserved.copy_from_slice(&noise(seed, CONFIG_PAD));
    let n = c.caps._reserved.len();
    c.caps._reserved.copy_from_slice(&noise(seed + 1, n));
    f.write_config(&c);
    let mut s = f.state();
    s._reserved.copy_from_slice(&noise(seed + 100, STATE_PAD));
    s._reserved_tail
        .copy_from_slice(&noise(seed + 300, STATE_TAIL_PAD));
    f.write_state(&s);
    let mut p = f.protocol();
    p._reserved
        .copy_from_slice(&noise(seed + 200, PROTOCOL_PAD));
    f.write_protocol(&p);
}

#[test]
fn init_leaves_padding_zero() {
    let mut f = Fixture::new();
    let c = f.config();
    for (i, pad) in config_padding(&c).iter().enumerate() {
        assert!(pad.iter().all(|b| *b == 0), "config padding region {i}");
    }
    assert_eq!(config_padding(&c).len(), 2);
    assert_eq!(f.state()._reserved, [0; STATE_PAD]);
    assert_eq!(f.state()._reserved_tail, [0; STATE_TAIL_PAD]);
    assert_eq!(f.protocol()._reserved, [0; PROTOCOL_PAD]);

    // `VaultState` starts empty: after the discriminator, only `version`,
    // `bump`, the `reserve_config` back-reference (ADR 0033) and the event
    // sequence (ADR 0036 decision 14: `ReserveInitialized`, then
    // `promote_reserve`'s `ConfigUpdated` and `ReservePromoted`) are set.
    let raw = f.raw(&f.pdas.state);
    assert_eq!(raw[8], PROGRAM_LAYOUT_VERSION);
    assert_eq!(raw[10], 0, "mode");
    assert_eq!(&raw[11..43], f.pdas.config.as_ref());
    // Apart from the locked minimum shares booked at par (ADR 0038 d1).
    let mut s = f.state();
    assert_eq!(
        (
            s.brs_balance,
            s.shares_outstanding,
            s.deposited_assets_total,
            s.minted_shares_total
        ),
        (
            LOCKED_MIN_SHARES,
            LOCKED_MIN_SHARES,
            LOCKED_MIN_SHARES,
            LOCKED_MIN_SHARES
        )
    );
    assert_eq!(
        (s.nav_per_share, s.nav_guard_baseline),
        (NAV_SCALE, NAV_SCALE)
    );
    s.brs_balance = 0;
    s.shares_outstanding = 0;
    s.deposited_assets_total = 0;
    s.minted_shares_total = 0;
    s.nav_per_share = 0;
    s.nav_guard_baseline = 0;
    f.write_state(&s);
    let raw = f.raw(&f.pdas.state);
    assert!(
        raw[43..1120].iter().all(|b| *b == 0),
        "state not empty at init"
    );
    assert_eq!(f.state().event_seq, 3);
    assert!(raw[1160..].iter().all(|b| *b == 0));
}

#[test]
fn padding_survives_every_instruction() {
    let mut f = Fixture::new();
    inject_noise(&mut f, 0x5eed);
    let config_before = config_padding(&f.config());
    let state_before = (f.state()._reserved, f.state()._reserved_tail);
    let protocol_before = f.protocol()._reserved;

    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
        assert_eq!(
            config_padding(&f.config()),
            config_before,
            "{name} changed ReserveConfig padding"
        );
        assert_eq!(
            (f.state()._reserved, f.state()._reserved_tail),
            state_before,
            "{name} changed VaultState padding"
        );
        assert_eq!(
            f.protocol()._reserved,
            protocol_before,
            "{name} changed ProtocolConfig padding"
        );
    }
}

#[test]
fn padding_bytes_are_where_the_layout_says() {
    // Raw-byte check, independent of the struct decode: the last `CONFIG_PAD` bytes of
    // `ReserveConfig` and the last `STATE_PAD` of `VaultState` are the `_reserved`
    // arrays (after the carves), and the injected noise sits exactly
    // there.
    let mut f = Fixture::new();
    inject_noise(&mut f, 42);
    let c = f.raw(&f.pdas.config);
    assert_eq!(&c[c.len() - CONFIG_PAD..], noise(42, CONFIG_PAD).as_slice());
    let s = f.raw(&f.pdas.state);
    assert_eq!(&s[724..724 + STATE_PAD], noise(142, STATE_PAD).as_slice());
    assert_eq!(
        &s[s.len() - STATE_TAIL_PAD..],
        noise(342, STATE_TAIL_PAD).as_slice()
    );
    let p = f.raw(&f.pdas.protocol);
    // `_reserved` ends where the compliance fields (80 bytes, audit #5
    // R5T-2) begin.
    let end = p.len() - 80;
    assert_eq!(
        &p[end - PROTOCOL_PAD..end],
        noise(242, PROTOCOL_PAD).as_slice()
    );
}

#[test]
fn request_padding_is_zero_at_init_and_preserved() {
    let mut f = Fixture::new();
    let a = f.investor(20_000 * BRL);
    let list = f.allowlist(&[a.pubkey()]);
    let (r, d) = f.request_deposit(&a, &list, 5_000 * BRL);
    r.unwrap();
    let config = f.pdas.config;
    let dep = deposit_pda(&config, d);
    // Zero at init.
    let raw = f.raw(&dep);
    assert_eq!(&raw[raw.len() - 56..], &[0; 56]);

    // Preserved by fulfil (in-place update).
    let tail = |f: &mut Fixture, addr: &anchor_lang::prelude::Pubkey, seed: u64, pad: usize| {
        let mut raw = f.raw(addr);
        let n = raw.len();
        raw[n - pad..].copy_from_slice(&noise(seed, pad));
        f.write_raw(addr, &raw);
    };
    tail(&mut f, &dep, 1, 56);
    f.fulfil_deposits(1, &[d]).unwrap();
    let raw = f.raw(&dep);
    assert_eq!(&raw[raw.len() - 56..], noise(1, 56).as_slice());
    f.claim_shares(&a, d).unwrap();

    let (r, seq) = f.request_redeem(&a, &list, 2_000 * BRL);
    r.unwrap();
    let red = redeem_pda(&config, seq);
    // `RedeemRequest` keeps 48 bytes of padding after `shares_filled` and
    // `min_assets_out` (ADR 0019).
    let raw = f.raw(&red);
    assert_eq!(&raw[raw.len() - 48..], &[0; 48]);
    tail(&mut f, &red, 3, 48);
    f.fulfil_redeems(1, u64::MAX, &[seq]).unwrap();
    let raw = f.raw(&red);
    assert_eq!(&raw[raw.len() - 48..], noise(3, 48).as_slice());
}

#[test]
fn income_receipt_padding_is_zero_at_init_and_never_written() {
    let mut f = Fixture::new();
    // Income is swept once shares exist (ADR 0023).
    f.inject_shares(1_000 * BRL);
    let r = f.pay_and_sweep(1_000 * BRL);
    let raw = f.raw(&income_receipt_pda(&f.pdas.config, &r));
    assert_eq!(raw.len(), mutav::constants::INCOME_RECEIPT_SIZE);
    assert_eq!(&raw[raw.len() - 32..], &[0; 32]);
    let receipt = f.income_receipt(&r);
    assert_eq!(receipt._reserved, [0; 32]);
    assert_eq!(receipt.reserve_config, f.pdas.config);
    assert_eq!(receipt.kind, mutav::constants::INCOME_KIND_ISSUER_STATEMENT);
}

/// `_reserved` lengths at the tail of the per-record accounts, by
/// discriminator (plan §2).
fn record_tail_pad(data: &[u8]) -> Option<usize> {
    use anchor_lang::Discriminator;
    use mutav::state::{AgencyBook, ClaimFiling, Guarantee, Product};
    let d = data.get(..8)?;
    [
        (Product::DISCRIMINATOR, 128),
        (AgencyBook::DISCRIMINATOR, 186),
        (Guarantee::DISCRIMINATOR, 17),
        (ClaimFiling::DISCRIMINATOR, 24),
    ]
    .into_iter()
    .find(|(disc, _)| *disc == d)
    .map(|(_, n)| n)
}

/// The layout-pass lifecycle (`Fixture::layout_steps`): before each step,
/// noise in the padding of the three singletons and of every product, book,
/// guarantee and filing the instruction takes; after it, the noise is where
/// it was (accounts are updated in place, padding never written).
#[test]
fn padding_survives_every_layout_instruction() {
    let mut f = Fixture::new();
    let mut lc = f.lifecycle();
    for (i, (name, build)) in Fixture::layout_steps().into_iter().enumerate() {
        let (ix, signer) = build(&mut f, &mut lc);
        let seed = 0x1000 + i as u64 * 16;
        inject_noise(&mut f, seed);
        let mut tails = vec![];
        for (j, m) in ix.accounts.iter().enumerate() {
            let Some(acc) = f.svm.get_account(&m.pubkey) else {
                continue;
            };
            if acc.owner != mutav::ID {
                continue;
            }
            if let Some(n) = record_tail_pad(&acc.data) {
                let mut raw = acc.data.clone();
                let len = raw.len();
                let pad = noise(seed + 1 + j as u64, n);
                raw[len - n..].copy_from_slice(&pad);
                f.write_raw(&m.pubkey, &raw);
                tails.push((m.pubkey, pad));
            }
        }
        let config_before = config_padding(&f.config());
        let state_before = (f.state()._reserved, f.state()._reserved_tail);
        let protocol_before = f.protocol()._reserved;
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}\n{}", e.err, e.meta.logs.join("\n")));
        assert_eq!(
            config_padding(&f.config()),
            config_before,
            "{name}: ReserveConfig"
        );
        assert_eq!(
            (f.state()._reserved, f.state()._reserved_tail),
            state_before,
            "{name}: VaultState"
        );
        assert_eq!(
            f.protocol()._reserved,
            protocol_before,
            "{name}: ProtocolConfig"
        );
        for (addr, pad) in tails {
            if let Some(acc) = f.svm.get_account(&addr).filter(|a| !a.data.is_empty()) {
                assert_eq!(
                    &acc.data[acc.data.len() - pad.len()..],
                    pad.as_slice(),
                    "{name}: {addr}"
                );
            }
        }
    }
}
