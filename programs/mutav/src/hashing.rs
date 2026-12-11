//! Record hashes of the layout pass (ADR 0036 decision 9 and §6): the hash of
//! a guarantee's state (`GuaranteeState`, `GuaranteeFinalized`), of a claim
//! filing's final state, and the fold of the closed-history root. SHA-256 is
//! the syscall on-chain.
//!
//! The per-reserve creation index is not in the `state_hash` preimage (plan
//! D24): the record does not store it, so an account close could not
//! recompute it; `GuaranteeRegistered` carries it.

use anchor_lang::prelude::*;
use solana_sha256_hasher::hashv;

use crate::constants::{
    CLAIM_FILING_SIZE, CLOSED_HISTORY_TAG, FILING_HASH_TAG, GUARANTEE_HASH_TAG, GUARANTEE_SIZE,
};

/// A `Guarantee`'s data after the discriminator: `data[8..192]`.
pub const GUARANTEE_RECORD_LEN: usize = GUARANTEE_SIZE - 8;
/// A `ClaimFiling`'s data after the discriminator: `data[8..160]`.
pub const FILING_RECORD_LEN: usize = CLAIM_FILING_SIZE - 8;

/// `sha256("mutav:guarantee:v1" ‖ reserve_config ‖ agency_key ‖
/// agency_seq LE ‖ record)`.
pub fn state_hash(
    reserve_config: &Pubkey,
    agency_key: &[u8; 16],
    agency_seq: u32,
    record: &[u8; GUARANTEE_RECORD_LEN],
) -> [u8; 32] {
    hashv(&[
        GUARANTEE_HASH_TAG,
        reserve_config.as_ref(),
        agency_key,
        &agency_seq.to_le_bytes(),
        record,
    ])
    .to_bytes()
}

/// `sha256("mutav:filing:v1" ‖ reserve_config ‖ agency_key ‖ agency_seq LE ‖
/// notice_ref_hash ‖ record)`.
pub fn filing_hash(
    reserve_config: &Pubkey,
    agency_key: &[u8; 16],
    agency_seq: u32,
    notice_ref_hash: &[u8; 32],
    record: &[u8; FILING_RECORD_LEN],
) -> [u8; 32] {
    hashv(&[
        FILING_HASH_TAG,
        reserve_config.as_ref(),
        agency_key,
        &agency_seq.to_le_bytes(),
        notice_ref_hash,
        record,
    ])
    .to_bytes()
}

/// The next closed-history root: `sha256("mutav:closed-history:v1" ‖ root ‖
/// account ‖ final_state_hash)`.
pub fn fold_history(root: &[u8; 32], account: &Pubkey, final_state_hash: &[u8; 32]) -> [u8; 32] {
    hashv(&[CLOSED_HISTORY_TAG, root, account.as_ref(), final_state_hash]).to_bytes()
}

/// The next running event hash (ADR 0036 decision 14b):
/// `sha256("mutav:events:v1" ‖ prev ‖ event_seq LE ‖ sha256(data))`, `data`
/// the event's self-CPI instruction data (tag ‖ discriminator ‖ body).
pub fn fold_event(prev: &[u8; 32], event_seq: u64, data: &[u8]) -> [u8; 32] {
    let inner = hashv(&[data]).to_bytes();
    hashv(&[
        crate::constants::EVENTS_HASH_TAG,
        prev,
        &event_seq.to_le_bytes(),
        &inner,
    ])
    .to_bytes()
}

/// `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]` (ADR 0036 decision 2).
/// Off-chain only: the program never derives the key, it is an instruction
/// argument. Host builds only, for tests and the golden vectors.
#[cfg(not(target_os = "solana"))]
pub fn agency_key(agency_id: &[u8; 32]) -> [u8; 16] {
    let h = hashv(&[crate::constants::AGENCY_KEY_TAG, agency_id]).to_bytes();
    h[..16].try_into().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    // Expected values computed independently with Python's `hashlib` over
    // the same preimages.

    #[test]
    fn state_hash_golden() {
        let record: [u8; GUARANTEE_RECORD_LEN] = core::array::from_fn(|i| i as u8);
        let h = state_hash(
            &Pubkey::new_from_array([1; 32]),
            &[2; 16],
            0x0102_0304,
            &record,
        );
        assert_eq!(
            hex(&h),
            "34ee245d0bc3ec93828dbddb1a48d14153a951d71c06f45a6e2939ff3ae2a46a"
        );
    }

    #[test]
    fn filing_hash_golden() {
        let record: [u8; FILING_RECORD_LEN] = core::array::from_fn(|i| i as u8);
        let h = filing_hash(
            &Pubkey::new_from_array([1; 32]),
            &[2; 16],
            0x0102_0304,
            &[3; 32],
            &record,
        );
        assert_eq!(
            hex(&h),
            "ad3fe9416a439a0102261f1b3b181c81d2d41b220a9ee8710cdafdf9ba6ae50f"
        );
    }

    #[test]
    fn fold_history_golden() {
        let h = fold_history(&[0; 32], &Pubkey::new_from_array([4; 32]), &[5; 32]);
        assert_eq!(
            hex(&h),
            "ce821c061fad5c0c449548c5127c416e182c504891e11cd609e00626aa9a7ed9"
        );
    }

    #[test]
    fn fold_event_golden() {
        // Computed independently: sha256(tag ‖ [1;32] ‖ 3u64 LE ‖ sha256([9;10])).
        assert_eq!(
            hex(&fold_event(&[1; 32], 3, &[9; 10])),
            "1976685cb17ac0a1d7e23f61b21ae8e041b4ed0cdc6e1f8cab61eda6aebe97f0"
        );
    }

    #[test]
    fn agency_key_golden() {
        assert_eq!(
            hex(&agency_key(&[7; 32])),
            "9e2928ac3f691a35e8a2d9379f908544"
        );
    }

    #[test]
    fn record_lengths() {
        assert_eq!((GUARANTEE_RECORD_LEN, FILING_RECORD_LEN), (184, 152));
    }
}
