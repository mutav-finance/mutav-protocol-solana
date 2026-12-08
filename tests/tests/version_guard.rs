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
