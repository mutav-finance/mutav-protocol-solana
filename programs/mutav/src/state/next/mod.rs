//! The account layouts of the layout pass (ADR 0033 to 0036): a reset of the
//! pilot layout for a new program ID, `PROGRAM_LAYOUT_VERSION = 1` again.
//!
//! Stage 1 defined them beside the pilot structs. Stage 2 moves each one up
//! to `state::` as it ports the instructions that read it, and deletes the
//! pilot struct it replaces (`ProtocolConfig`, `ReserveConfig` and
//! `VaultState` moved in step 2.1, `Product` in step 2.3, `AgencyBook`,
//! `Guarantee` and `PendingAdjustment` in step 2.4, `ClaimFiling` in step
//! 2.5). Until then
//! nothing creates or reads the ones still here.
//!
//! Every account starts with `version`, `bump`, ends with `_reserved` (except
//! the transient `PendingAdjustment`, R9), uses fixed-size types only (R2) and
//! has its size pinned against `constants` (R7).

pub mod income;
pub mod request;

pub use income::*;
pub use request::*;

/// Asserts, for each listed account, that a zeroed account decodes, that it
/// re-serializes to `SIZE - 8` bytes, and that a newer `version` fails the
/// guard.
#[cfg(test)]
macro_rules! account_basics {
    ($($t:ty => $size:expr),* $(,)?) => {
        #[test]
        fn zeroed_accounts_fill_their_allocation_and_guard_the_version() {
            use anchor_lang::{AnchorDeserialize, AnchorSerialize, Space};
            $({
                assert_eq!(8 + <$t>::INIT_SPACE, $size, stringify!($t));
                let bytes = vec![0u8; $size - 8];
                let mut x = <$t>::deserialize(&mut bytes.as_slice()).unwrap();
                let mut out = Vec::new();
                x.serialize(&mut out).unwrap();
                assert_eq!(out, bytes, stringify!($t));
                x.version = crate::constants::PROGRAM_LAYOUT_VERSION + 1;
                assert!(!x.is_supported(), "{}: newer version", stringify!($t));
                x.version = u8::MAX;
                assert!(!x.is_supported(), "{}: unknown version", stringify!($t));
            })*
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::*;
    use crate::state::{
        AgencyBook, ClaimFiling, Guarantee, PendingAdjustment, Product, ProtocolConfig,
        ReserveConfig, VaultState,
    };

    account_basics!(
        ProtocolConfig => PROTOCOL_CONFIG_SIZE,
        ReserveConfig => RESERVE_CONFIG_SIZE,
        VaultState => VAULT_STATE_SIZE,
        Product => PRODUCT_SIZE,
        AgencyBook => AGENCY_BOOK_SIZE,
        Guarantee => GUARANTEE_SIZE,
        ClaimFiling => CLAIM_FILING_SIZE,
        PendingAdjustment => PENDING_ADJUSTMENT_SIZE,
        DepositRequest => DEPOSIT_REQUEST_SIZE,
        RedeemRequest => REDEEM_REQUEST_SIZE,
        IncomeReceipt => INCOME_RECEIPT_SIZE,
    );
}
