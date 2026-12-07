//! Golden layouts of the guarantee-book and receipt accounts: size pins,
//! frozen v1 offset tables, v1 bytes decoding under the current structs, and
//! frozen discriminators.

use anchor_lang::{AccountDeserialize, AnchorDeserialize, Discriminator, Space};
use mutav::{
    constants::*,
    state::{ClaimFiling, IncomeReceipt, LegacyGuarantee as Guarantee},
};

use crate::{carved, legacy_v1::*, pattern, ser, zeroed};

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
    assert_eq!(8 + Guarantee::INIT_SPACE, LEGACY_GUARANTEE_SIZE);
    assert_eq!(LEGACY_GUARANTEE_SIZE, 377);
    assert_eq!(8 + GUARANTEE_V1_LEN, LEGACY_GUARANTEE_SIZE);
    assert_eq!(8 + ser(&zeroed::<Guarantee>()).len(), LEGACY_GUARANTEE_SIZE);
    assert_eq!(guarantee_fields!(GuaranteeV1), GUARANTEE_V1.to_vec());
    // The ADR 0032 fields carved from the front of `_reserved`, in order:
    // live v1 guarantees read `0` (no adjustment, none pending).
    assert_eq!(
        guarantee_current_fields!(Guarantee),
        [
            ("cover_adjusted_at", 8),
            ("cover_anniversary_at", 8),
            ("pending_default_cover", 8),
            ("pending_exit_cover", 8),
            ("pending_refs_hash", 32),
            ("pending_at", 8),
        ]
        .iter()
        .fold(GUARANTEE_V1.to_vec(), |t, &(n, len)| carved(&t, n, len))
    );
    v1_round_trip::<GuaranteeV1, Guarantee>(LEGACY_GUARANTEE_SIZE);
    let mut v1_bytes = Guarantee::DISCRIMINATOR.to_vec();
    v1_bytes.extend(ser(&zeroed::<GuaranteeV1>()));
    let x = Guarantee::try_deserialize(&mut v1_bytes.as_slice()).unwrap();
    // All six carves read 0 on v1 bytes (audit #3 L-R2-4).
    assert_eq!(
        (
            x.cover_adjusted_at,
            x.cover_anniversary_at,
            x.pending_default_cover,
            x.pending_exit_cover,
            x.pending_refs_hash,
            x.pending_at
        ),
        (0, 0, 0, 0, [0; 32], 0)
    );
    // sha256("account:Guarantee")[..8], computed independently and committed:
    // the layout `Guarantee` keeps the pilot name and so its discriminator
    // (the bridge `LegacyGuarantee` has its own until step 2.7 deletes it).
    assert_eq!(
        mutav::state::Guarantee::DISCRIMINATOR,
        &[198, 16, 124, 172, 230, 249, 200, 37]
    );
}

#[test]
fn claim_filing_layout_is_frozen() {
    assert_eq!(8 + ClaimFiling::INIT_SPACE, LEGACY_CLAIM_FILING_SIZE);
    assert_eq!(LEGACY_CLAIM_FILING_SIZE, 380);
    assert_eq!(8 + CLAIM_FILING_V1_LEN, LEGACY_CLAIM_FILING_SIZE);
    assert_eq!(
        8 + ser(&zeroed::<ClaimFiling>()).len(),
        LEGACY_CLAIM_FILING_SIZE
    );
    assert_eq!(
        claim_filing_fields!(ClaimFilingV1),
        CLAIM_FILING_V1.to_vec()
    );
    // `revision` is carved from the front of the v1 `_reserved` (ADR 0021
    // decision 8): every v1 field keeps its offset, live v1 filings read
    // `revision = 0`, and the size is unchanged.
    let mut current = CLAIM_FILING_V1.to_vec();
    let (name, at, n) = current.pop().unwrap();
    assert_eq!(name, "_reserved");
    current.push(("revision", at, 2));
    current.push(("_reserved", at + 2, n - 2));
    assert_eq!(claim_filing_current_fields!(ClaimFiling), current);
    v1_round_trip::<ClaimFilingV1, ClaimFiling>(LEGACY_CLAIM_FILING_SIZE);
    let mut v1_bytes = ClaimFiling::DISCRIMINATOR.to_vec();
    v1_bytes.extend(ser(&zeroed::<ClaimFilingV1>()));
    let x = ClaimFiling::try_deserialize(&mut v1_bytes.as_slice()).unwrap();
    assert_eq!(x.revision, 0);
    assert_eq!(
        ClaimFiling::DISCRIMINATOR,
        &[177, 42, 215, 113, 249, 140, 198, 201]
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
