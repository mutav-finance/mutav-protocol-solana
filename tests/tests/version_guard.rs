//! Version guard (spec §14.2 R1b, §14.7 item 8): every instruction refuses a
//! program-owned account whose `version` is newer than this binary's
//! `PROGRAM_LAYOUT_VERSION` (or whose status/mode it does not know) with
//! `UnsupportedVersion`, instead of misreading it.
//!
//! Both config accounts are guarded: a newer `ReserveConfig` is refused by
//! every instruction that takes it, a newer `ProtocolConfig` by every
//! instruction that takes it (ADR 0033). `VaultState`'s guard (version and
//! unknown `mode`) is unit-tested in `state/state.rs`.

use anchor_lang::prelude::Pubkey;
use mutav::{constants::PROGRAM_LAYOUT_VERSION, errors::MutavError};
use mutav_tests::helpers::*;

#[derive(Clone, Copy, Debug)]
enum Target {
    Reserve,
    Protocol,
}

fn refuses_a_newer_layout(target: Target) {
    let names: Vec<&str> = {
        let mut f = Fixture::new();
        f.pilot_instructions().iter().map(|(n, _, _)| *n).collect()
    };
    let mut checked = 0;
    for (i, name) in names.iter().enumerate() {
        for version in [PROGRAM_LAYOUT_VERSION + 1, u8::MAX] {
            let mut f = Fixture::new();
            let ixs = f.pilot_instructions();
            let addr: Pubkey = match target {
                Target::Reserve => f.pdas.config,
                Target::Protocol => f.pdas.protocol,
            };
            let (_, ix, signer) = &ixs[i];
            if !ix.accounts.iter().any(|m| m.pubkey == addr) {
                continue;
            }
            // Run the earlier instructions so this one is valid (e.g. unpause
            // after pause), then inject the newer version.
            for (n, ix, signer) in &ixs[..i] {
                f.pilot_ready(n);
                f.send(ix.clone(), signer).expect("prefix");
            }
            f.pilot_ready(name);
            match target {
                Target::Reserve => {
                    let mut c = f.config();
                    c.version = version;
                    f.write_config(&c);
                }
                Target::Protocol => {
                    let mut p = f.protocol();
                    p.version = version;
                    f.write_protocol(&p);
                }
            }
            let before = f.raw(&addr);

            let res = f.send(ix.clone(), signer);
            assert!(res.is_err(), "{name} accepted {target:?} version {version}");
            assert_mutav_err(res, MutavError::UnsupportedVersion);
            assert_eq!(f.raw(&addr), before, "{name} wrote the account");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn every_instruction_refuses_a_newer_reserve_config_layout() {
    refuses_a_newer_layout(Target::Reserve);
}

#[test]
fn every_instruction_refuses_a_newer_protocol_config_layout() {
    refuses_a_newer_layout(Target::Protocol);
}

#[test]
fn every_pilot_instruction_takes_a_config_account() {
    // Nothing escapes both guards.
    let mut f = Fixture::new();
    let (p, c) = (f.pdas.protocol, f.pdas.config);
    for (name, ix, _) in f.pilot_instructions() {
        assert!(
            ix.accounts.iter().any(|m| m.pubkey == p || m.pubkey == c),
            "{name} takes neither config"
        );
    }
}

#[test]
fn the_current_version_is_accepted() {
    let mut f = Fixture::new();
    for (name, ix, signer) in f.pilot_instructions() {
        f.pilot_ready(name);
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
    }
}

/// The new accounts of the layout pass (plan step 4.2): every instruction of
/// the lifecycle refuses, with `UnsupportedVersion` and no byte written, a
/// `Product`, `AgencyBook`, `Guarantee`, `ClaimFiling` or
/// `PendingAdjustment` it takes whose `version` is newer than this binary's
/// (2, 255), or whose status it does not know (a guarantee status past
/// `EXHAUSTED`; a filing `WITHDRAWN`, reserved and refused, or past
/// `SETTLED`; a product status past `RETIRED`). The refused call changes
/// nothing, so the bytes are restored and the step runs for real.
///
/// `withdraw_excess_rent` is left out: it moves rent above the minimum of
/// any program account and decodes only the discriminator (plan §3.5).
#[test]
fn every_layout_instruction_refuses_newer_or_unknown_records() {
    use anchor_lang::Discriminator;
    use mutav::constants::*;
    use mutav::state::{AgencyBook, ClaimFiling, Guarantee, PendingAdjustment, Product};

    // (discriminator, name, byte offset of `status`, unknown statuses)
    let guarded: [(&[u8], &str, Option<usize>, &[u8]); 5] = [
        (
            Product::DISCRIMINATOR,
            "Product",
            Some(15),
            &[PRODUCT_RETIRED + 1, u8::MAX],
        ),
        (AgencyBook::DISCRIMINATOR, "AgencyBook", None, &[]),
        (
            Guarantee::DISCRIMINATOR,
            "Guarantee",
            Some(10),
            &[GUARANTEE_EXHAUSTED + 1, u8::MAX],
        ),
        (
            ClaimFiling::DISCRIMINATOR,
            "ClaimFiling",
            Some(12),
            &[CLAIM_WITHDRAWN, CLAIM_SETTLED + 1, u8::MAX],
        ),
        (
            PendingAdjustment::DISCRIMINATOR,
            "PendingAdjustment",
            None,
            &[],
        ),
    ];
    let mut f = Fixture::new();
    let mut lc = f.lifecycle();
    let mut checked = std::collections::BTreeMap::<&str, usize>::new();
    for (name, build) in Fixture::layout_steps() {
        let (ix, signer) = build(&mut f, &mut lc);
        if name != "withdraw_excess_rent" {
            for m in &ix.accounts {
                let Some(acc) = f.svm.get_account(&m.pubkey) else {
                    continue;
                };
                if acc.owner != mutav::ID || acc.data.len() < 8 {
                    continue;
                }
                let Some(&(_, kind, status_at, statuses)) =
                    guarded.iter().find(|g| g.0 == &acc.data[..8])
                else {
                    continue;
                };
                let mut bad: Vec<(usize, u8)> = [PROGRAM_LAYOUT_VERSION + 1, u8::MAX]
                    .iter()
                    .map(|&v| (8, v))
                    .collect();
                if let Some(at) = status_at {
                    bad.extend(statuses.iter().map(|&s| (at, s)));
                }
                for (at, value) in bad {
                    let mut raw = acc.data.clone();
                    raw[at] = value;
                    f.write_raw(&m.pubkey, &raw);
                    let before = f.raw(&m.pubkey);
                    let res = f.send(ix.clone(), &signer);
                    assert!(res.is_err(), "{name} accepted {kind} byte {at} = {value}");
                    assert_mutav_err(res, MutavError::UnsupportedVersion);
                    assert_eq!(f.raw(&m.pubkey), before, "{name} wrote {kind}");
                    f.write_raw(&m.pubkey, &acc.data);
                    *checked.entry(kind).or_default() += 1;
                }
            }
        }
        f.send(ix, &signer)
            .unwrap_or_else(|e| panic!("{name}: {:?}", e.err));
    }
    println!("{checked:?}");
    for (_, kind, _, _) in guarded {
        assert!(
            checked.get(kind).is_some_and(|n| *n > 0),
            "{kind} never checked"
        );
    }
}
