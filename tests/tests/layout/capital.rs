//! Investor-capital request accounts: frozen discriminators and statuses.
//! Sizes, offsets and padding of the 187 B layout are pinned in `v1.rs`.

use anchor_lang::Discriminator;
use mutav::{
    constants::*,
    state::{DepositRequest, RedeemRequest},
};

#[test]
fn capital_discriminators_are_frozen() {
    // sha256("account:<Name>")[..8], computed independently and committed.
    assert_eq!(
        DepositRequest::DISCRIMINATOR,
        &[86, 27, 56, 8, 25, 62, 62, 243]
    );
    assert_eq!(
        RedeemRequest::DISCRIMINATOR,
        &[103, 82, 139, 51, 199, 234, 111, 115]
    );
}

#[test]
fn request_statuses_are_pinned() {
    assert_eq!(
        (DEPOSIT_PENDING, DEPOSIT_FULFILLED, DEPOSIT_CANCELLED),
        (0, 1, 2)
    );
    assert_eq!((REDEEM_PENDING, REDEEM_FILLED, REDEEM_CANCELLED), (0, 1, 2));
}
