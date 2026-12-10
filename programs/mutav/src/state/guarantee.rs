//! `Guarantee` of the layout pass (ADR 0036): a 192-byte closable record
//! addressed by `(reserve_config, agency_key, agency_seq)`, with up to four
//! generic legs (ADR 0035), and the transient `PendingAdjustment`.
//!
//! The guarantee rules shared by several instructions are pure methods over
//! `&Guarantee` and `&Product` here (the "guarantee core"), so the
//! instructions and the property tests use one definition.

use anchor_lang::prelude::*;

use crate::state::Product;
use crate::{
    constants::{
        CLOSE_RELEASED, CLOSE_VOID, GUARANTEE_ACTIVE, GUARANTEE_ENDED, GUARANTEE_ENDING,
        GUARANTEE_EXHAUSTED, GUARANTEE_SIZE, MAX_LEGS, PENDING_ADJUSTMENT_SIZE,
        PROGRAM_LAYOUT_VERSION, SECONDS_PER_DAY,
    },
    errors::MutavError,
};

/// One leg's amounts, in BRS base units.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, InitSpace, PartialEq, Eq, Debug, Default,
)]
pub struct Leg {
    pub cover: u64,
    pub paid: u64,
    /// Open provisions (filed, unpaid claims).
    pub provision: u64,
}

/// Seeds: `["guarantee", reserve_config, agency_key, agency_seq u32 LE]`.
/// Stores neither the key nor the reserve: the seeds bind both. Created by
/// `register_guarantee`; closed by `close_guarantee_account`.
#[account]
#[derive(InitSpace)]
pub struct Guarantee {
    pub version: u8,
    pub bump: u8,
    /// `GUARANTEE_ACTIVE` / `CLOSED` / `ENDING` / `ENDED` / `EXHAUSTED`.
    pub status: u8,
    /// The status before `close_guarantee`.
    pub prev_status: u8,
    /// `CLOSE_RELEASED` / `CLOSE_VOID`; `0` while not closed.
    pub close_reason: u8,
    /// The product's end reason that set `liability_end_ts`.
    pub end_reason: u8,
    /// `G_FLAG_RETURNED`, `G_FLAG_PENDING_ADJ`.
    pub flags: u8,
    pub open_claims: u16,
    /// `ClaimFiling` accounts not yet closed.
    pub live_filings: u16,
    pub product_id: u16,
    pub product_version: u16,
    /// Extension accounts (none in v1).
    pub extensions: u16,
    pub agency_seq: u32,
    /// Leg id `n` (`1..=MAX_LEGS`) is `legs[n − 1]`.
    pub legs: [Leg; MAX_LEGS],
    /// Merkle root of the salted lease references.
    pub refs_root: [u8; 32],
    /// `0` until a liability end is recorded.
    pub liability_end_ts: u32,
    pub closed_at: u32,
    pub cover_anniversary_at: u32,
    pub cover_adjusted_at: u32,
    /// UTC day (`unix_ts / 86_400`) the current liability end was recorded,
    /// `0` until then (audit #5 L-P1-1). The claims tail never starts before
    /// the next UTC day, so a backdated end cannot release at once. A day,
    /// not a second, so R9 keeps 16 bytes after the `payer_slot` earmark.
    pub end_recorded_day: u16,
    /// Zeroed. Never read or written by logic. The last byte is earmarked
    /// for `payer_slot`.
    pub _reserved: [u8; 17],
}

const _: () = assert!(8 + Guarantee::INIT_SPACE == GUARANTEE_SIZE);
const _: () = assert!(Leg::INIT_SPACE == 24);

/// `legs[n − 1]` for a leg id `n` in `1..=MAX_LEGS`.
fn leg_index(n: u8) -> Result<usize> {
    match n as usize {
        1..=MAX_LEGS => Ok(n as usize - 1),
        _ => err!(MutavError::InvalidParameter),
    }
}

impl Guarantee {
    /// Version guard (spec §14.2 R1b): known version and status.
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION && self.status <= GUARANTEE_EXHAUSTED
    }

    /// The leg with id `n`; `InvalidParameter` for 0 or `> MAX_LEGS`.
    pub fn leg(&self, n: u8) -> Result<&Leg> {
        Ok(&self.legs[leg_index(n)?])
    }

    pub fn leg_mut(&mut self, n: u8) -> Result<&mut Leg> {
        Ok(&mut self.legs[leg_index(n)?])
    }

    /// `Σ cover`, checked.
    pub fn total_cover(&self) -> Result<u64> {
        self.legs.iter().try_fold(0u64, |t, l| {
            t.checked_add(l.cover)
                .ok_or_else(|| MutavError::MathOverflow.into())
        })
    }

    /// `Σ paid`, checked.
    pub fn total_paid(&self) -> Result<u64> {
        self.legs.iter().try_fold(0u64, |t, l| {
            t.checked_add(l.paid)
                .ok_or_else(|| MutavError::MathOverflow.into())
        })
    }

    /// `Σ (cover − paid)`, checked (spec §4).
    pub fn remaining_cover(&self) -> Result<u64> {
        self.legs.iter().try_fold(0u64, |t, l| {
            l.cover
                .checked_sub(l.paid)
                .and_then(|r| t.checked_add(r))
                .ok_or_else(|| MutavError::MathOverflow.into())
        })
    }

    /// End of the claims tail: `max(liability_end_ts, (end_recorded_day + 1)
    /// × 86_400) + product.claims_tail_secs` (audit #5 L-P1-1). The tail runs
    /// from the end or from the day after it was recorded, whichever is later.
    pub fn tail_until(&self, product: &Product) -> Result<i64> {
        let recorded = (i64::from(self.end_recorded_day) + 1) * SECONDS_PER_DAY;
        Ok(i64::from(self.liability_end_ts)
            .max(recorded)
            .checked_add(product.claims_tail_secs)
            .ok_or(MutavError::MathOverflow)?)
    }

    /// Whether a claim may be filed now (`file_claim` rules 3 and 7): status
    /// `ACTIVE`, or `ENDING` / `ENDED` within the claims tail.
    pub fn can_file(&self, product: &Product, now: i64) -> Result<()> {
        match self.status {
            GUARANTEE_ACTIVE => Ok(()),
            GUARANTEE_ENDING | GUARANTEE_ENDED => {
                require!(
                    now <= self.tail_until(product)?,
                    MutavError::ClaimsTailEnded
                );
                Ok(())
            }
            _ => err!(MutavError::GuaranteeNotActive),
        }
    }

    /// Whether `close_guarantee(reason)` may close this guarantee now (ADR
    /// 0012, plan D26): no open claim; `VOID` only from `ACTIVE` with nothing
    /// paid; `RELEASED` from `EXHAUSTED`, or from `ENDING` / `ENDED` once the
    /// claims tail has run out. `ACTIVE → RELEASED` is refused.
    pub fn close_allowed(&self, reason: u8, product: &Product, now: i64) -> Result<()> {
        require!(
            matches!(reason, CLOSE_RELEASED | CLOSE_VOID),
            MutavError::InvalidParameter
        );
        require!(self.open_claims == 0, MutavError::OpenClaims);
        match (reason, self.status) {
            (CLOSE_VOID, GUARANTEE_ACTIVE) => {
                require!(
                    self.legs.iter().all(|l| l.paid == 0),
                    MutavError::GuaranteeHasPayments
                );
                Ok(())
            }
            (CLOSE_RELEASED, GUARANTEE_EXHAUSTED) => Ok(()),
            (CLOSE_RELEASED, GUARANTEE_ENDING | GUARANTEE_ENDED) => {
                // Strictly after: the tail's last second still takes a
                // filing (`can_file`), so no instant is in both (L-P1-2).
                require!(now > self.tail_until(product)?, MutavError::ClaimsTailOpen);
                Ok(())
            }
            _ => err!(MutavError::InvalidGuaranteeStatus),
        }
    }
}

/// Seeds: `["adjustment", guarantee]`. Created by `adjust_cover`; closed to
/// `payer` by `finalize_cover_adjustment`, `cancel_cover_adjustment` or
/// `close_guarantee`. Transient (≤ 30 days), so no `_reserved` (R9).
#[account]
#[derive(InitSpace)]
pub struct PendingAdjustment {
    pub version: u8,
    pub bump: u8,
    /// The guarantee it adjusts (audit #4 NEW-4): ties a pending adjustment
    /// to its guarantee without re-deriving the seeds.
    pub guarantee: Pubkey,
    /// The proposed covers, by leg.
    pub covers: [u64; MAX_LEGS],
    /// The proposed `refs_root`.
    pub refs_root: [u8; 32],
    /// When it was proposed.
    pub pending_at: u32,
    /// Who paid the rent; it is returned there.
    pub payer: Pubkey,
}

const _: () = assert!(8 + PendingAdjustment::INIT_SPACE == PENDING_ADJUSTMENT_SIZE);

impl PendingAdjustment {
    /// Version guard (spec §14.2 R1b).
    pub fn is_supported(&self) -> bool {
        self.version <= PROGRAM_LAYOUT_VERSION
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::GUARANTEE_CLOSED;

    fn zeroed<T: AnchorDeserialize>() -> T {
        T::deserialize(&mut &[0u8; 1024][..]).unwrap()
    }

    fn code(r: Result<()>) -> Option<u32> {
        match r {
            Ok(()) => None,
            Err(Error::AnchorError(e)) => Some(e.error_code_number),
            Err(e) => panic!("{e:?}"),
        }
    }

    fn e(x: MutavError) -> Option<u32> {
        Some(anchor_lang::error::ERROR_CODE_OFFSET + x as u32)
    }

    fn product(tail: i64) -> Product {
        let mut p: Product = zeroed();
        p.claims_tail_secs = tail;
        p
    }

    #[test]
    fn leg_is_rust_24_bytes() {
        assert_eq!(std::mem::size_of::<Leg>(), 24);
    }

    #[test]
    fn leg_ids_are_one_to_four() {
        let mut g: Guarantee = zeroed();
        for n in 1..=4u8 {
            g.leg_mut(n).unwrap().cover = n as u64;
        }
        assert_eq!(g.legs.map(|l| l.cover), [1, 2, 3, 4]);
        assert_eq!(g.leg(3).unwrap().cover, 3);
        for n in [0u8, 5, u8::MAX] {
            assert!(g.leg(n).is_err(), "leg {n}");
            assert!(g.leg_mut(n).is_err(), "leg {n}");
        }
    }

    #[test]
    fn totals_and_remaining_cover() {
        let mut g: Guarantee = zeroed();
        g.legs[0] = Leg {
            cover: 100,
            paid: 30,
            provision: 5,
        };
        g.legs[3] = Leg {
            cover: 50,
            paid: 50,
            provision: 0,
        };
        assert_eq!(g.total_cover().unwrap(), 150);
        assert_eq!(g.total_paid().unwrap(), 80);
        assert_eq!(g.remaining_cover().unwrap(), 70);
        g.legs[1].cover = u64::MAX;
        assert!(g.total_cover().is_err(), "overflow is checked");
        g.legs[1] = Leg {
            cover: 1,
            paid: 2,
            provision: 0,
        };
        assert!(g.remaining_cover().is_err(), "paid above cover is checked");
    }

    #[test]
    fn version_and_status_guard() {
        let mut g: Guarantee = zeroed();
        for s in 0..=GUARANTEE_EXHAUSTED {
            g.status = s;
            assert!(g.is_supported(), "status {s}");
        }
        g.status = GUARANTEE_EXHAUSTED + 1;
        assert!(!g.is_supported());
    }

    #[test]
    fn filing_is_open_while_active_and_within_the_tail() {
        let p = product(100);
        let mut g: Guarantee = zeroed();
        assert_eq!(code(g.can_file(&p, 1_000_000)), None);
        g.liability_end_ts = 1_000_000;
        for s in [GUARANTEE_ENDING, GUARANTEE_ENDED] {
            g.status = s;
            assert_eq!(code(g.can_file(&p, 1_000_100)), None);
            assert_eq!(
                code(g.can_file(&p, 1_000_101)),
                e(MutavError::ClaimsTailEnded)
            );
        }
        for s in [GUARANTEE_CLOSED, GUARANTEE_EXHAUSTED] {
            g.status = s;
            assert_eq!(code(g.can_file(&p, 0)), e(MutavError::GuaranteeNotActive));
        }
    }

    #[test]
    fn the_close_matrix() {
        let p = product(100);
        let mut g: Guarantee = zeroed();
        g.liability_end_ts = 1_000_000;
        let at = |g: &Guarantee, r, now| code(g.close_allowed(r, &p, now));
        // Unknown reasons.
        assert_eq!(at(&g, 0, 0), e(MutavError::InvalidParameter));
        assert_eq!(at(&g, 3, 0), e(MutavError::InvalidParameter));
        // ACTIVE: VOID only, and only with nothing paid.
        assert_eq!(at(&g, CLOSE_VOID, 0), None);
        assert_eq!(
            at(&g, CLOSE_RELEASED, 0),
            e(MutavError::InvalidGuaranteeStatus)
        );
        g.legs[2].paid = 1;
        assert_eq!(at(&g, CLOSE_VOID, 0), e(MutavError::GuaranteeHasPayments));
        // EXHAUSTED: RELEASED any time.
        g.status = GUARANTEE_EXHAUSTED;
        assert_eq!(at(&g, CLOSE_RELEASED, 0), None);
        assert_eq!(at(&g, CLOSE_VOID, 0), e(MutavError::InvalidGuaranteeStatus));
        // ENDING / ENDED: RELEASED once the tail has run out.
        for s in [GUARANTEE_ENDING, GUARANTEE_ENDED] {
            g.status = s;
            assert_eq!(
                at(&g, CLOSE_RELEASED, 1_000_100),
                e(MutavError::ClaimsTailOpen)
            );
            assert_eq!(at(&g, CLOSE_RELEASED, 1_000_101), None);
            assert_eq!(
                at(&g, CLOSE_VOID, 1_000_100),
                e(MutavError::InvalidGuaranteeStatus)
            );
        }
        // CLOSED: never again.
        g.status = GUARANTEE_CLOSED;
        assert_eq!(
            at(&g, CLOSE_RELEASED, 9_999_999),
            e(MutavError::InvalidGuaranteeStatus)
        );
        // An open claim refuses every close first.
        g.status = GUARANTEE_EXHAUSTED;
        g.open_claims = 1;
        assert_eq!(at(&g, CLOSE_RELEASED, 0), e(MutavError::OpenClaims));
    }

    /// Audit #5 L-P1-1: the tail starts no earlier than the UTC day after
    /// the end was recorded, whatever end was stated.
    #[test]
    fn a_backdated_end_starts_the_tail_after_the_recording_day() {
        let p = product(100);
        let mut g: Guarantee = zeroed();
        g.status = GUARANTEE_ENDED;
        g.liability_end_ts = 1;
        g.end_recorded_day = 400;
        let start = 401 * SECONDS_PER_DAY;
        assert_eq!(g.tail_until(&p).unwrap(), start + 100);
        assert_eq!(code(g.can_file(&p, start + 100)), None);
        assert_eq!(
            code(g.close_allowed(CLOSE_RELEASED, &p, start + 99)),
            e(MutavError::ClaimsTailOpen)
        );
        assert_eq!(
            code(g.close_allowed(CLOSE_RELEASED, &p, start + 100)),
            e(MutavError::ClaimsTailOpen)
        );
        // An end after the recording day's end keeps its own tail.
        g.liability_end_ts = (start + 5) as u32;
        assert_eq!(g.tail_until(&p).unwrap(), start + 105);
    }
}
