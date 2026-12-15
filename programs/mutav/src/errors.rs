//! Program error codes (spec §10). Keep a single `#[error_code]` block.
//!
//! Codes are numbered by enum order, so this list is **append-only** from the
//! first devnet deploy: new errors go at the end; none is reordered or removed.
//! Errors no instruction could raise were removed before the freeze
//! (ADR 0019). The layout pass renumbered once (plan §5, step 2.8: every
//! variant was still raised, so only the appended block was reordered);
//! the list is append-only again from the `v2.0.0-devnet` tag.

use anchor_lang::prelude::*;

#[error_code]
pub enum MutavError {
    #[msg("Signer is not authorized for this instruction")]
    Unauthorized,
    #[msg("Roles must be distinct keys")]
    RolesNotDistinct,
    #[msg("The reserve is paused")]
    Paused,
    #[msg("Invalid parameter")]
    InvalidParameter,
    #[msg("Invalid mint")]
    InvalidMint,
    #[msg("Mint has an unsupported Token-2022 extension")]
    UnsupportedMintExtension,
    #[msg("A reserve token account is frozen")]
    ReserveFrozen,
    #[msg("The reserve is under-covered")]
    UnderCovered,
    #[msg("Insufficient free capital")]
    InsufficientFreeCapital,
    #[msg("Insufficient liquid balance")]
    InsufficientLiquidBalance,
    #[msg("Fulfilment is halted by the NAV-move guard")]
    FulfilHalted,
    #[msg("TVL cap exceeded")]
    TvlCapExceeded,
    #[msg("Per-guarantee cap exceeded")]
    GuaranteeCapExceeded,
    #[msg("Guarantee is not active")]
    GuaranteeNotActive,
    #[msg("Guarantee has open claims")]
    OpenClaims,
    #[msg("Amount exceeds the remaining cover")]
    ExceedsRemainingCover,
    #[msg("Claim has not been filed")]
    ClaimNotFiled,
    #[msg("Above the per-call claim cap without a matching approval")]
    ClaimCallCapExceeded,
    #[msg("Per-period claim payment cap exceeded")]
    ClaimPeriodCapExceeded,
    #[msg("Invalid payments account")]
    InvalidPaymentsAccount,
    #[msg("Payout already settled")]
    PayoutAlreadySettled,
    #[msg("Wallet is not allowlisted")]
    NotAllowlisted,
    #[msg("Request is below the minimum")]
    RequestTooSmall,
    #[msg("Request is above the maximum")]
    RequestTooLarge,
    #[msg("Invalid request status")]
    InvalidRequestStatus,
    #[msg("Queue order violation")]
    QueueOrderViolation,
    #[msg("Post-CPI check failed")]
    PostCpiCheckFailed,
    #[msg("Math overflow")]
    MathOverflow,
    #[msg("Feature not supported by this program version")]
    FeatureNotSupported,
    #[msg("Invalid treasury account")]
    InvalidTreasuryAccount,
    #[msg("Unsupported account version or status")]
    UnsupportedVersion,
    #[msg("Income source is not the reserve's income inbox")]
    InvalidIncomeSource,
    #[msg("Amount exceeds the income inbox balance")]
    IncomeExceedsInbox,
    #[msg("Token program is not the reserve's token program")]
    InvalidTokenProgram,
    #[msg("Claim has not been paid")]
    ClaimNotPaid,
    #[msg("A config parameter appears more than once")]
    DuplicateParam,
    #[msg("Expected amount does not match the claim's provision")]
    ExpectedAmountMismatch,
    #[msg("NAV per share is outside the given bounds")]
    NavOutOfBounds,
    #[msg("No handover is pending for this role")]
    NoPendingHandover,
    #[msg("The pending handover has expired")]
    HandoverExpired,
    #[msg("Guarantee has claim payments")]
    GuaranteeHasPayments,
    #[msg("A handover is already pending for this role")]
    HandoverPending,
    #[msg("Refresh the reserve in the same slot first")]
    RefreshRequired,
    #[msg("The head request's price limit is not met")]
    PriceLimitNotMet,
    #[msg("NAV per share is below the smallest published unit while shares are outstanding")]
    ReserveUnderwater,
    #[msg("No shares are outstanding beyond the locked minimum")]
    NoSharesOutstanding,
    #[msg("The claim filing changed since the approval was proposed")]
    ClaimRevisionMismatch,
    #[msg("Cover adjustments are off")]
    CoverAdjustmentOff,
    #[msg("Outside the guarantee's cover anniversary window, or already adjusted in it")]
    CoverAdjustTooSoon,
    #[msg("New cover is below the current cover or above the adjustment cap")]
    CoverAdjustmentOutOfBounds,
    #[msg("A cover adjustment is already pending on this guarantee")]
    AdjustmentPending,
    #[msg("No pending cover adjustment, or its delay has not passed")]
    AdjustmentNotReady,
    #[msg("The cover adjustment cap is undated or its date has passed")]
    CoverAdjustmentCapExpired,
    #[msg("The pending cover adjustment is older than its 30-day lifetime; cancel it")]
    AdjustmentExpired,
    #[msg("A claim filed soon after a cover adjustment needs the protocol admin's approval")]
    ClaimNeedsApproval,
    // -- Layout pass (ADR 0036, 0035, 0033), in plan §5 order. --
    #[msg("The product is not in the status this needs")]
    ProductNotActive,
    #[msg("Every product id is taken")]
    ProductLimitReached,
    #[msg("The product or risk band is not eligible on this reserve")]
    NotEligible,
    #[msg("The reserve is in its sandbox: no new cover")]
    ReserveSandboxed,
    #[msg("The claim category is not allowed on this leg of the product")]
    CategoryNotAllowed,
    #[msg("The claim accrues past the guarantee's liability end")]
    AccruedAfterLiabilityEnd,
    #[msg("This claim category needs the asset returned first")]
    AssetNotReturned,
    #[msg("The product has no claims tail, so an ended guarantee could never be released")]
    ClaimsTailNotSet,
    #[msg("The claims tail of this guarantee has ended")]
    ClaimsTailEnded,
    #[msg("The claims tail of this guarantee is still open")]
    ClaimsTailOpen,
    #[msg("The guarantee's status does not allow this")]
    InvalidGuaranteeStatus,
    #[msg("agency_seq is not the agency book's next sequence")]
    AgencySeqMismatch,
    #[msg("The guarantee is not closed")]
    GuaranteeNotClosed,
    #[msg("Record reclaim is off on this reserve")]
    ReclaimDisabled,
    #[msg("The rent collector is not set")]
    RentCollectorNotSet,
    #[msg("The reserve's close delay has not passed since the guarantee closed")]
    CloseDelayNotElapsed,
    #[msg("The guarantee still has claim filings")]
    LiveFilings,
    #[msg("The claim filing is not settled, or its settle grace has not passed")]
    FilingNotClosable,
    #[msg("An admin instruction may not run in a durable-nonce transaction")]
    DurableNonceRefused,
    #[msg("A destination of this kind is already pending")]
    DestinationPending,
    #[msg("No destination of this kind is pending")]
    NoPendingDestination,
    #[msg("The destination delay has not passed")]
    DestinationNotReady,
    #[msg("The proposed key may not accept before its delay has passed")]
    HandoverNotReady,
    #[msg("The guarantee's refs_root is not the expected one")]
    RefsRootMismatch,
    // -- ADR 0038 (layout pass step 2.12). --
    #[msg("New cover in the last 31 days would exceed the reserve's budget")]
    NewCoverBudgetExceeded,
    #[msg("The agency's exposure limit would be exceeded")]
    AgencyExposureLimitExceeded,
    #[msg("Open claim provisions would exceed the reserve's cap")]
    OpenProvisionsCapExceeded,
    #[msg("This change increases risk: propose it with propose_config_change")]
    LooseningNeedsDelay,
    #[msg("The pending config change's delay has not passed")]
    ConfigChangeNotReady,
    // -- Audit #5. --
    /// Unused since the L-P1-1 swap to `end_recorded_day`; kept so later
    /// codes do not renumber.
    #[msg("Unused (was: liability end before registration)")]
    EndBeforeRegistration,
    #[msg("The key this change removes is no longer in place")]
    StaleRoleTarget,
    #[msg("A vetoer may not veto its own removal")]
    CannotVetoOwnRemoval,
    // -- ADR 0024 (layout pass step 2.13). --
    #[msg("The account holds nothing above its tracked total")]
    NothingToSkim,
    #[msg("Only UNSOLICITED or BACKSTOP may be booked")]
    InvalidIncomeKind,
    #[msg("The amount exceeds the source's untracked balance")]
    UnsolicitedExceedsBalance,
    #[msg("This account may not be the source of a return")]
    InvalidReturnSource,
    // -- Audit #5 follow-up. --
    #[msg("A vetoer's removal or replacement must be the only param of its change")]
    VetoerChangeMustStandAlone,
    #[msg("The claim filing is still open: settle it with settle_payout")]
    FilingStillOpen,
    // -- Audit #5 program batch. --
    #[msg("Deposits are stopped on this reserve (disabled_ops bit 0)")]
    DepositsStopped,
    #[msg("No compliance account is set: propose one with propose_destination(4)")]
    ComplianceAccountNotSet,
    // -- ADR 0039 amendment. --
    #[msg(
        "An approved claim payment over the period cap waits the config delay from its approval"
    )]
    ApprovalNotReady,
    #[msg("The claim filing holds no approval")]
    ClaimNotApproved,
    // -- ADR 0041, ADR 0043 (asset slots; the external slot). --
    #[msg("The reserve's asset slot account is missing or is not the expected one")]
    AssetSlotMismatch,
    #[msg("The external portion is above its cap")]
    ExternalCapExceeded,
    #[msg("The settlement balance would fall below the settlement floor")]
    SettlementFloorBreached,
    #[msg("The posted external value is older than its maximum age")]
    ExternalValueStale,
    #[msg("The external slot is marked down: nothing is sent to custody and no deposit is filled")]
    ExternalMarkedDown,
    #[msg("A change that can raise the external value is pending: deposit fills wait for it")]
    ExternalRaisePending,
    #[msg("The raise would exceed the external slot's limit for the period")]
    ExternalRaiseLimitExceeded,
    #[msg("The markdown changed since this lowering was proposed")]
    ExternalMarkdownChanged,
    #[msg("Invalid custody account")]
    InvalidCustodyAccount,
}
