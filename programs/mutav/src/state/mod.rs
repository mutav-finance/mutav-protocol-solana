//! Account state. Every program-owned account starts with `version`, `bump`
//! and ends with `_reserved` (spec §14.2).

pub mod book;
pub mod claim;
pub mod config;
pub mod external;
pub mod guarantee;
pub mod income;
pub mod operator_key;
pub mod pending_config;
pub mod product;
pub mod protocol;
pub mod request;
pub mod reserve;
pub mod state;

pub use book::*;
pub use claim::*;
pub use config::*;
pub use external::*;
pub use guarantee::*;
pub use income::*;
pub use operator_key::*;
pub use pending_config::*;
pub use product::*;
pub use protocol::*;
pub use request::*;
pub use reserve::*;
pub use state::*;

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
        OperatorKey => OPERATOR_KEY_SIZE,
        ExternalSlot => EXTERNAL_SLOT_SIZE,
    );
}
