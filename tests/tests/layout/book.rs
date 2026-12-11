//! Golden layouts of the guarantee-book and receipt accounts: frozen v1
//! offset tables and frozen discriminators.

use anchor_lang::Discriminator;
use mutav::{
    constants::*,
    state::{Guarantee, IncomeReceipt},
};

use crate::legacy_v1::*;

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
    // The pilot receipt is gone (layout pass 2.9, plan D11); its frozen v1
    // table stays for the pilot layout history until step 4.7. The current
    // layout is pinned in `v1.rs`.
    assert_eq!(8 + INCOME_RECEIPT_V1_LEN, 143);
    assert_eq!(
        income_receipt_fields!(IncomeReceiptV1),
        INCOME_RECEIPT_V1.to_vec()
    );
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
