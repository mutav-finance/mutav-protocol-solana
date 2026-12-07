//! Golden layouts of the guarantee-book and receipt accounts: size pins,
//! frozen v1 offset tables, v1 bytes decoding under the current structs, and
//! frozen discriminators.

use anchor_lang::{AccountDeserialize, AnchorDeserialize, Discriminator, Space};
use mutav::{
    constants::*,
    state::{Guarantee, IncomeReceipt},
};

use crate::{legacy_v1::*, pattern, ser, zeroed};

/// Re-decodes v1 bytes under the current account type and checks nothing
/// moved.
pub fn v1_round_trip<
    V: AnchorDeserialize + anchor_lang::AnchorSerialize,
    T: AccountDeserialize + anchor_lang::AnchorSerialize + Discriminator,
>(
    size: usize,
) {
    let bytes = pattern(size - 8, &[]);
    let v1 = V::deserialize(&mut bytes.as_slice()).unwrap();
    assert_eq!(ser(&v1), bytes);
    let mut account = T::DISCRIMINATOR.to_vec();
    account.extend(&bytes);
    let cur = T::try_deserialize(&mut account.as_slice()).unwrap();
    assert_eq!(ser(&cur), bytes, "bytes moved");
}

#[test]
fn guarantee_layout_is_frozen() {
    // The pilot guarantee struct is gone (layout pass 2.7); its frozen v1
    // table stays for the pilot layout history until step 4.7.
    assert_eq!(8 + GUARANTEE_V1_LEN, 377);
    assert_eq!(guarantee_fields!(GuaranteeV1), GUARANTEE_V1.to_vec());
    // sha256("account:Guarantee")[..8], computed independently and committed:
    // the layout `Guarantee` keeps the pilot name and so its discriminator.
    assert_eq!(
        Guarantee::DISCRIMINATOR,
        &[198, 16, 124, 172, 230, 249, 200, 37]
    );
}

#[test]
fn income_receipt_layout_is_frozen() {
    assert_eq!(8 + IncomeReceipt::INIT_SPACE, LEGACY_INCOME_RECEIPT_SIZE);
    assert_eq!(LEGACY_INCOME_RECEIPT_SIZE, 143);
    assert_eq!(8 + INCOME_RECEIPT_V1_LEN, LEGACY_INCOME_RECEIPT_SIZE);
    assert_eq!(
        8 + ser(&zeroed::<IncomeReceipt>()).len(),
        LEGACY_INCOME_RECEIPT_SIZE
    );
    assert_eq!(
        income_receipt_fields!(IncomeReceiptV1),
        INCOME_RECEIPT_V1.to_vec()
    );
    assert_eq!(
        income_receipt_fields!(IncomeReceipt),
        INCOME_RECEIPT_V1.to_vec()
    );
    v1_round_trip::<IncomeReceiptV1, IncomeReceipt>(LEGACY_INCOME_RECEIPT_SIZE);
    // sha256("account:IncomeReceipt")[..8], computed independently.
    assert_eq!(
        IncomeReceipt::DISCRIMINATOR,
        &[33, 167, 246, 148, 183, 13, 0, 79]
    );
}

#[test]
fn receipt_kinds_are_pinned() {
    assert_eq!(
        (
            INCOME_KIND_ISSUER_STATEMENT,
            INCOME_KIND_FEE,
            INCOME_KIND_UNSOLICITED,
            INCOME_KIND_BACKSTOP
        ),
        (0, 1, 2, 3)
    );
}

#[test]
fn claim_statuses_are_pinned() {
    assert_eq!(
        (CLAIM_FILED, CLAIM_PAID, CLAIM_WITHDRAWN, CLAIM_SETTLED),
        (0, 1, 2, 3)
    );
}
