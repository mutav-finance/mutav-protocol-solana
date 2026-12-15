//! `ExternalSlot` (ADR 0043; spec §3.9): the one asset slot of kind
//! *external* a reserve may have. The assets sit in custody outside the
//! program; their value is posted by the protocol admin and attested by a
//! third party. The program never holds them and never signs for them.
//!
//! Every field zero is an inert slot: nothing counts, nothing can be sent.

use anchor_lang::prelude::*;

use crate::{
    constants::{
        ASSET_STATE_SEED, BPS_DENOMINATOR, EXTERNAL_RAISE_PENDING, EXTERNAL_SEED,
        EXTERNAL_SLOT_SIZE, PROGRAM_LAYOUT_VERSION,
    },
    coverage::{after_cut, counted_par},
    errors::MutavError,
    state::VaultState,
};

/// The bounds on the posted value (ADR 0043 d3), as an instruction argument
/// and a pending param. All zero is inert. Stored flat in [`ExternalSlot`].
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExternalBounds {
    /// The value counts up to this share of total assets at par.
    pub cap_bps: u16,
    /// Cut from the counted value in the coverage gate only.
    pub haircut_bps: u16,
    /// A post older than this counts `0`. `0` = it never counts.
    pub max_age_secs: u32,
    /// The window of `max_raise_per_period`.
    pub raise_period_secs: u32,
    /// The most the posted value may be raised in one window, in base units.
    /// `0` = no raise.
    pub max_raise_per_period: u64,
}

impl ExternalBounds {
    /// Shares are at most 100%, and a raise limit has a window.
    pub fn validate(&self) -> Result<()> {
        require!(
            self.cap_bps <= BPS_DENOMINATOR
                && self.haircut_bps <= BPS_DENOMINATOR
                && (self.max_raise_per_period == 0 || self.raise_period_secs != 0),
            MutavError::InvalidParameter
        );
        Ok(())
    }

    /// `true` when replacing `old` with `self` adds risk (ADR 0038 d7,
    /// ADR 0043 d3): a higher cap, age or raise limit, a lower haircut, or a
    /// shorter raise window.
    pub fn loosens(&self, old: &Self) -> bool {
        self.cap_bps > old.cap_bps
            || self.haircut_bps < old.haircut_bps
            || self.max_age_secs > old.max_age_secs
            || self.max_raise_per_period > old.max_raise_per_period
            || self.raise_period_secs < old.raise_period_secs
    }
}

/// Seeds: `["asset_state", reserve_config, "external"]`. Created inert by
/// `add_external_slot`; never closed.
#[account]
#[derive(InitSpace)]
pub struct ExternalSlot {
    pub version: u8,
    pub bump: u8,
    /// `ASSET_KIND_EXTERNAL`.
    pub kind: u8,
    /// The slot number, `1..=8`: bit `slot − 1` of `adapter_bitmap`.
    pub slot: u8,
    /// Bit 0 `EXTERNAL_RAISE_PENDING`; every other bit is 0.
    pub flags: u8,
    pub reserve_config: Pubkey,
    /// The booked value of the external portion, in settlement base units:
    /// what was sent, less what came back, plus posted gains, less posted
    /// losses.
    pub value: u64,
    /// When `value` was last posted. A move does not restart it, except the
    /// first move into an empty slot.
    pub posted_at: i64,
    /// Hash of the attestation document the last post is based on.
    pub attestation_hash: [u8; 32],
    // The bounds ([`ExternalBounds`]).
    pub cap_bps: u16,
    pub haircut_bps: u16,
    pub max_age_secs: u32,
    pub raise_period_secs: u32,
    pub max_raise_per_period: u64,
    /// The emergency markdown (ADR 0041 d9): cut from the value in NAV and
    /// in the coverage gate. Only rises at once.
    pub markdown_bps: u16,
    /// Start of the current raise window, and the gains activated in it.
    pub raise_window_start: i64,
    pub raised_in_window: u64,
    /// The pinned custody token account (ADR 0043 d5). Default = none.
    pub custody_account: Pubkey,
    /// A proposed custody account under the destination delay
    /// (ADR 0034 d7), when it may be activated (`0` = none) and when the
    /// proposal expires.
    pub pending_custody_account: Pubkey,
    pub pending_custody_at: i64,
    pub pending_custody_expires_at: i64,
    /// Settlement asset sent to custody and received back, lifetime.
    pub sent_total: u64,
    pub returned_total: u64,
    /// Zeroed. Never read or written by logic.
    pub _reserved: [u8; 157],
}

const _: () = assert!(8 + ExternalSlot::INIT_SPACE == EXTERNAL_SLOT_SIZE);

impl ExternalSlot {
    /// Version guard (spec §14.2 R1b): a known version and no unknown flag.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.flags & !EXTERNAL_RAISE_PENDING == 0
    }

    /// The slot account of `reserve_config`.
    pub fn address(reserve_config: &Pubkey) -> (Pubkey, u8) {
        Pubkey::find_program_address(
            &[ASSET_STATE_SEED, reserve_config.as_ref(), EXTERNAL_SEED],
            &crate::ID,
        )
    }

    /// Reads the slot of `reserve_config` from a remaining account: an
    /// account of this program, at the slot's address, of a version this
    /// binary knows. Anything else is `AssetSlotMismatch`. Boxed and never
    /// inlined, so the slot stays off the caller's stack frame (R8).
    #[inline(never)]
    pub fn load(info: &AccountInfo, reserve_config: &Pubkey) -> Result<Box<Self>> {
        require_keys_eq!(*info.owner, crate::ID, MutavError::AssetSlotMismatch);
        let slot = Self::try_deserialize(&mut &info.try_borrow_data()?[..])
            .map_err(|_| error!(MutavError::AssetSlotMismatch))?;
        let expected = Pubkey::create_program_address(
            &[
                ASSET_STATE_SEED,
                reserve_config.as_ref(),
                EXTERNAL_SEED,
                &[slot.bump],
            ],
            &crate::ID,
        )
        .map_err(|_| error!(MutavError::AssetSlotMismatch))?;
        require_keys_eq!(*info.key, expected, MutavError::AssetSlotMismatch);
        require_keys_eq!(
            slot.reserve_config,
            *reserve_config,
            MutavError::AssetSlotMismatch
        );
        require!(slot.is_supported(), MutavError::UnsupportedVersion);
        Ok(Box::new(slot))
    }

    /// Writes the slot back over its account, in place (spec §14.2 R6).
    pub fn store(&self, info: &AccountInfo) -> Result<()> {
        require!(info.is_writable, MutavError::AssetSlotMismatch);
        self.try_serialize(&mut &mut info.try_borrow_mut_data()?[..])
    }

    pub fn bounds(&self) -> ExternalBounds {
        ExternalBounds {
            cap_bps: self.cap_bps,
            haircut_bps: self.haircut_bps,
            max_age_secs: self.max_age_secs,
            raise_period_secs: self.raise_period_secs,
            max_raise_per_period: self.max_raise_per_period,
        }
    }

    /// Validates `b` and writes it, field by field.
    pub fn set_bounds(&mut self, b: &ExternalBounds) -> Result<()> {
        b.validate()?;
        self.cap_bps = b.cap_bps;
        self.haircut_bps = b.haircut_bps;
        self.max_age_secs = b.max_age_secs;
        self.raise_period_secs = b.raise_period_secs;
        self.max_raise_per_period = b.max_raise_per_period;
        Ok(())
    }

    pub fn raise_pending(&self) -> bool {
        self.flags & EXTERNAL_RAISE_PENDING != 0
    }

    pub fn set_raise_pending(&mut self, pending: bool) {
        if pending {
            self.flags |= EXTERNAL_RAISE_PENDING;
        } else {
            self.flags &= !EXTERNAL_RAISE_PENDING;
        }
    }

    /// The post is young enough to count (ADR 0043 d3). A zero limit never
    /// counts; a clock step back reads as age 0.
    pub fn is_fresh(&self, now: i64) -> bool {
        let age = now.saturating_sub(self.posted_at).max(0);
        self.max_age_secs != 0 && age <= i64::from(self.max_age_secs)
    }

    /// What the slot counts now, `(par, haircut)` (ADR 0043 d4): the value
    /// after the markdown, within the cap, and `0` once stale; the coverage
    /// gate's figure also takes the haircut. Never fails (isolation).
    pub fn counted(&self, brs_balance: u64, now: i64) -> (u64, u64) {
        if !self.is_fresh(now) {
            return (0, 0);
        }
        let par = counted_par(self.value, self.markdown_bps, self.cap_bps, brs_balance);
        (par, after_cut(par, self.haircut_bps))
    }

    /// Values the slot now and writes the reserve's cached totals
    /// (ADR 0041 d8). Called by the gates and by every instruction that
    /// changes the slot or moves the settlement asset to or from custody.
    pub fn value_into(&self, state: &mut VaultState, now: i64) {
        (state.held_par_total, state.held_value_total) = self.counted(state.brs_balance, now);
        state.held_valued_at = now;
    }

    /// Refuses unless NAV counts the whole booked value (ADR 0043): fresh,
    /// not marked down and within the cap. `state` holds the totals
    /// `value_into` just wrote. An empty slot passes: nothing is left out.
    pub fn require_fully_counted(
        &self,
        state: &VaultState,
        max_value_age_secs: u32,
        now: i64,
    ) -> Result<()> {
        if self.value == 0 {
            return Ok(());
        }
        require!(
            self.is_fresh(now) && max_value_age_secs != 0,
            MutavError::ExternalValueStale
        );
        require!(self.markdown_bps == 0, MutavError::ExternalMarkedDown);
        let (held_par, _) = state.held(now, max_value_age_secs);
        require!(held_par == self.value, MutavError::ExternalCapExceeded);
        Ok(())
    }

    /// Lowers the posted value by `loss` (floored at 0) on a new
    /// attestation (ADR 0043 d2): applies at once. `loss = 0` confirms the
    /// value and restarts its age.
    pub fn post_loss(&mut self, loss: u64, attestation_hash: [u8; 32], now: i64) {
        self.value = self.value.saturating_sub(loss);
        self.posted_at = now;
        self.attestation_hash = attestation_hash;
    }

    /// Raises the posted value by `gain` (ADR 0043 d2, d3), after its delay:
    /// at most `max_raise_per_period` per window of `raise_period_secs`
    /// (`ExternalRaiseLimitExceeded`). A fixed window that restarts at the
    /// first raise after it ends.
    pub fn post_gain(&mut self, gain: u64, attestation_hash: [u8; 32], now: i64) -> Result<()> {
        require!(gain > 0, MutavError::InvalidParameter);
        let new_window =
            now.saturating_sub(self.raise_window_start) >= i64::from(self.raise_period_secs);
        let raised = if new_window { 0 } else { self.raised_in_window }
            .checked_add(gain)
            .ok_or(MutavError::MathOverflow)?;
        require!(
            raised <= self.max_raise_per_period,
            MutavError::ExternalRaiseLimitExceeded
        );
        if new_window {
            self.raise_window_start = now;
        }
        self.raised_in_window = raised;
        self.value = self
            .value
            .checked_add(gain)
            .ok_or(MutavError::MathOverflow)?;
        self.posted_at = now;
        self.attestation_hash = attestation_hash;
        Ok(())
    }

    /// Raises the emergency markdown (ADR 0041 d9): strictly higher, at most
    /// 100%.
    pub fn mark_down(&mut self, markdown_bps: u16) -> Result<()> {
        require!(
            markdown_bps > self.markdown_bps && markdown_bps <= BPS_DENOMINATOR,
            MutavError::InvalidParameter
        );
        self.markdown_bps = markdown_bps;
        Ok(())
    }

    /// Lowers the markdown from `from` to `to`, after its delay. Refused
    /// when the markdown is no longer `from` (`ExternalMarkdownChanged`), so
    /// a lowering proposed before a new markdown never undoes it.
    pub fn lower_markdown(&mut self, from: u16, to: u16) -> Result<()> {
        require!(to < from, MutavError::InvalidParameter);
        require!(
            self.markdown_bps == from,
            MutavError::ExternalMarkdownChanged
        );
        self.markdown_bps = to;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn zeroed() -> ExternalSlot {
        ExternalSlot::deserialize(&mut &[0u8; EXTERNAL_SLOT_SIZE][..]).unwrap()
    }

    /// A slot that counts: cap 100%, fresh for an hour from `t = 1_000`.
    fn live(value: u64) -> ExternalSlot {
        let mut x = zeroed();
        (x.value, x.posted_at, x.cap_bps, x.max_age_secs) = (value, 1_000, 10_000, 3_600);
        x
    }

    fn state(brs_balance: u64) -> VaultState {
        let mut s = VaultState::deserialize(&mut &[0u8; 2048][..]).unwrap();
        s.brs_balance = brs_balance;
        s
    }

    #[test]
    fn a_zeroed_slot_is_inert() {
        let mut x = zeroed();
        assert!(x.is_supported() && !x.raise_pending());
        assert_eq!(x.bounds(), ExternalBounds::default());
        // Nothing counts at any time, whatever the value.
        x.value = u64::MAX;
        for now in [0, 1, i64::MAX] {
            assert_eq!(x.counted(u64::MAX, now), (0, 0));
        }
        // No raise fits a zero limit.
        assert!(x.post_gain(1, [1; 32], 10).is_err());
    }

    #[test]
    fn unknown_flags_and_versions_fail_closed() {
        let mut x = zeroed();
        x.flags = EXTERNAL_RAISE_PENDING;
        assert!(x.is_supported() && x.raise_pending());
        x.set_raise_pending(false);
        assert_eq!(x.flags, 0);
        for bit in 1..8 {
            x.flags = 1 << bit;
            assert!(!x.is_supported(), "bit {bit}");
        }
        x.flags = 0;
        x.version = PROGRAM_LAYOUT_VERSION + 1;
        assert!(!x.is_supported());
    }

    #[test]
    fn par_for_nav_and_the_haircut_for_the_gate() {
        let mut x = live(20_000);
        x.haircut_bps = 1_000;
        assert_eq!(x.counted(80_000, 1_000), (20_000, 18_000));
        // The cap clamps both; the haircut applies to the clamped value.
        x.cap_bps = 1_000; // 10% of the total: 80,000 / 9 = 8,888
        assert_eq!(x.counted(80_000, 1_000), (8_888, 7_999));
        // A markdown cuts NAV too (ADR 0041 d6).
        x.cap_bps = 10_000;
        x.markdown_bps = 5_000;
        assert_eq!(x.counted(80_000, 1_000), (10_000, 9_000));
    }

    #[test]
    fn a_stale_post_counts_zero() {
        let x = live(20_000);
        assert_eq!(x.counted(0, 1_000 + 3_600), (20_000, 20_000));
        assert_eq!(x.counted(0, 1_000 + 3_601), (0, 0));
        // A clock step back reads as fresh.
        assert_eq!(x.counted(0, 0), (20_000, 20_000));
    }

    #[test]
    fn valuing_writes_both_totals_and_the_time() {
        let mut x = live(20_000);
        x.haircut_bps = 2_500;
        let mut s = state(80_000);
        x.value_into(&mut s, 1_500);
        assert_eq!(
            (s.held_par_total, s.held_value_total, s.held_valued_at),
            (20_000, 15_000, 1_500)
        );
        // A stale slot writes zeros with the new time; nothing else moves.
        x.value_into(&mut s, 9_999);
        assert_eq!(
            (s.held_par_total, s.held_value_total, s.held_valued_at),
            (0, 0, 9_999)
        );
        assert_eq!((s.brs_balance, s._reserved), (80_000, [0; 372]));
    }

    #[test]
    fn a_loss_applies_at_once_and_floors_at_zero() {
        let mut x = live(20_000);
        x.post_loss(5_000, [7; 32], 2_000);
        assert_eq!(
            (x.value, x.posted_at, x.attestation_hash),
            (15_000, 2_000, [7; 32])
        );
        // A zero loss confirms the value and restarts its age.
        x.post_loss(0, [8; 32], 3_000);
        assert_eq!(
            (x.value, x.posted_at, x.attestation_hash),
            (15_000, 3_000, [8; 32])
        );
        x.post_loss(u64::MAX, [9; 32], 4_000);
        assert_eq!(x.value, 0);
    }

    #[test]
    fn a_gain_is_limited_per_window() {
        let mut x = live(20_000);
        (x.max_raise_per_period, x.raise_period_secs) = (1_000, 100);
        assert!(x.post_gain(0, [1; 32], 5_000).is_err(), "a zero gain");
        x.post_gain(600, [1; 32], 5_000).unwrap();
        assert_eq!(
            (
                x.value,
                x.posted_at,
                x.attestation_hash,
                x.raise_window_start,
                x.raised_in_window
            ),
            (20_600, 5_000, [1; 32], 5_000, 600)
        );
        // The same window: 400 more fit, 401 do not, and a refusal writes
        // nothing.
        let before = (x.value, x.raised_in_window, x.posted_at);
        assert!(x.post_gain(401, [2; 32], 5_099).is_err());
        assert_eq!((x.value, x.raised_in_window, x.posted_at), before);
        x.post_gain(400, [2; 32], 5_099).unwrap();
        assert!(x.post_gain(1, [3; 32], 5_099).is_err());
        // The window restarts once it has run out.
        x.post_gain(1_000, [3; 32], 5_100).unwrap();
        assert_eq!((x.raise_window_start, x.raised_in_window), (5_100, 1_000));
        assert_eq!(x.value, 22_000);
        // A value that does not fit is refused, never wrapped.
        x.value = u64::MAX;
        assert!(x.post_gain(1, [4; 32], 9_000).is_err());
    }

    #[test]
    fn a_markdown_only_rises_at_once() {
        let mut x = live(20_000);
        assert!(x.mark_down(0).is_err(), "not higher");
        x.mark_down(2_000).unwrap();
        assert!(x.mark_down(2_000).is_err() && x.mark_down(1_999).is_err());
        assert!(x.mark_down(10_001).is_err());
        x.mark_down(10_000).unwrap();
        assert_eq!(x.counted(0, 1_000), (0, 0));
        // Undoing it names the markdown it lowers.
        assert!(x.lower_markdown(5_000, 0).is_err(), "no longer 5,000");
        assert!(x.lower_markdown(10_000, 10_000).is_err(), "not lower");
        x.lower_markdown(10_000, 2_500).unwrap();
        assert_eq!(x.markdown_bps, 2_500);
    }

    #[test]
    fn bounds_validate_and_name_their_loosenings() {
        let b = ExternalBounds {
            cap_bps: 2_000,
            haircut_bps: 1_000,
            max_age_secs: 3_600,
            raise_period_secs: 86_400,
            max_raise_per_period: 500,
        };
        b.validate().unwrap();
        ExternalBounds::default().validate().unwrap();
        for bad in [
            ExternalBounds {
                cap_bps: 10_001,
                ..b
            },
            ExternalBounds {
                haircut_bps: 10_001,
                ..b
            },
            ExternalBounds {
                raise_period_secs: 0,
                ..b
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(!b.loosens(&b));
        let looser = [
            ExternalBounds {
                cap_bps: 2_001,
                ..b
            },
            ExternalBounds {
                haircut_bps: 999,
                ..b
            },
            ExternalBounds {
                max_age_secs: 3_601,
                ..b
            },
            ExternalBounds {
                max_raise_per_period: 501,
                ..b
            },
            ExternalBounds {
                raise_period_secs: 86_399,
                ..b
            },
        ];
        for l in looser {
            assert!(l.loosens(&b), "{l:?}");
            assert!(!b.loosens(&l), "the reverse tightens: {l:?}");
        }
        // Any bound from inert is a loosening. Back to cap 0 is not, as
        // long as the haircut and the raise window are kept.
        assert!(b.loosens(&ExternalBounds::default()));
        let inert = ExternalBounds {
            haircut_bps: b.haircut_bps,
            raise_period_secs: b.raise_period_secs,
            ..Default::default()
        };
        assert!(!inert.loosens(&b));

        let mut x = zeroed();
        x.set_bounds(&b).unwrap();
        assert_eq!(x.bounds(), b);
        assert!(x
            .set_bounds(&ExternalBounds {
                cap_bps: 10_001,
                ..b
            })
            .is_err());
        assert_eq!((x.bounds(), x._reserved), (b, [0; 157]));
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 256,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        /// Isolation (ADR 0043 d4): whatever the slot holds, valuing it
        /// never fails, never counts above the booked value, and the gate's
        /// figure is never above NAV's.
        #[test]
        fn valuing_never_fails_and_never_overstates(
            value in prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)],
            brs in prop_oneof![Just(0u64), 0u64..=1u64 << 50, Just(u64::MAX)],
            cap in any::<u16>(),
            haircut in any::<u16>(),
            markdown in any::<u16>(),
            max_age in any::<u32>(),
            posted_at in any::<i64>(),
            now in any::<i64>(),
        ) {
            let mut x = zeroed();
            (x.value, x.posted_at, x.max_age_secs) = (value, posted_at, max_age);
            (x.cap_bps, x.haircut_bps, x.markdown_bps) = (cap, haircut, markdown);
            let (par, cut) = x.counted(brs, now);
            prop_assert!(cut <= par && par <= value);
            if cap == 0 || max_age == 0 || markdown >= 10_000 {
                prop_assert_eq!((par, cut), (0, 0));
            }
            let mut s = state(brs);
            x.value_into(&mut s, now);
            prop_assert_eq!((s.held_par_total, s.held_value_total), (par, cut));
        }
    }
}
