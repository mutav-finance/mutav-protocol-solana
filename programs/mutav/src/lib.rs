//! MUTAV core program: an on-chain, verifiable BRL guarantee reserve.
//!
//! `lib.rs` is thin dispatch only. Each handler lives under `instructions/`,
//! grouped by the role allowed to call it (admin, operator, capital, reserve,
//! public). Business logic lands in later PRs; see `docs/spec.md`.

pub mod allowlist;
pub mod constants;
pub mod coverage;
pub mod errors;
#[macro_use]
pub mod events;
pub mod hashing;
pub mod instructions;
pub mod math;
pub mod pricing;
#[allow(clippy::module_inception)]
pub mod state;
pub mod token_guard;

use anchor_lang::prelude::*;

pub use instructions::*;
pub use state::{ExternalBounds, PendingParam};

declare_id!("8scC79jkU7SPM9v6M4nB833R8EeqKknfwdRdjn73Qqv9");

// Contact data for security researchers, read by explorers (BM-164). Left out
// of CPI clients, which build with `no-entrypoint`.
#[cfg(not(feature = "no-entrypoint"))]
solana_security_txt::security_txt! {
    name: "MUTAV",
    project_url: "https://github.com/mutav-finance/mutav-protocol-solana",
    contacts: "email:jhoffmann@mutav.finance,link:https://github.com/mutav-finance/mutav-protocol-solana/security/advisories/new",
    policy: "https://github.com/mutav-finance/mutav-protocol-solana/blob/main/SECURITY.md",
    source_code: "https://github.com/mutav-finance/mutav-protocol-solana"
}

#[program]
pub mod mutav {
    use super::*;

    /// Create the `ProtocolConfig` singleton (ADR 0033). Only the program's
    /// upgrade authority may call it.
    pub fn initialize_protocol(
        ctx: Context<InitializeProtocol>,
        args: InitializeProtocolArgs,
    ) -> Result<()> {
        instructions::admin::init::handle_initialize_protocol(ctx, args)
    }

    /// Create reserve `reserve_index` in its sandbox (ADR 0033): its
    /// `ReserveConfig`, an empty `VaultState`, the vault authority's token
    /// accounts and the share mint.
    pub fn init_reserve(ctx: Context<InitReserve>, args: InitReserveArgs) -> Result<()> {
        instructions::admin::init::handle_init_reserve(ctx, args)
    }

    /// Clear a reserve's sandbox (ADR 0033 §7).
    pub fn promote_reserve(ctx: Context<PromoteReserve>) -> Result<()> {
        instructions::admin::init::handle_promote_reserve(ctx)
    }

    /// Create a product version in `DRAFT` (ADR 0035). Admin.
    pub fn create_product(ctx: Context<CreateProduct>, args: CreateProductArgs) -> Result<()> {
        instructions::admin::products::handle_create_product(ctx, args)
    }

    /// Move a `DRAFT` product to `ACTIVE`. Admin.
    pub fn activate_product(
        ctx: Context<SetProductStatus>,
        _product_id: u16,
        _version: u16,
    ) -> Result<()> {
        instructions::admin::products::handle_activate_product(ctx)
    }

    /// Retire a product: no new guarantee may use it. Admin, pauser or a
    /// guardian.
    pub fn retire_product(
        ctx: Context<SetProductStatus>,
        _product_id: u16,
        _version: u16,
    ) -> Result<()> {
        instructions::admin::products::handle_retire_product(ctx)
    }

    pub fn set_protocol_config(
        ctx: Context<SetProtocolConfig>,
        params: Vec<ProtocolParam>,
    ) -> Result<()> {
        instructions::admin::set_config::handle_set_protocol_config(ctx, params)
    }

    pub fn set_reserve_config(
        ctx: Context<SetReserveConfig>,
        params: Vec<ReserveParam>,
    ) -> Result<()> {
        instructions::admin::set_config::handle_set_reserve_config(ctx, params)
    }

    pub fn propose_operator(ctx: Context<ProposeOperator>, key: Pubkey) -> Result<()> {
        instructions::admin::roles::handle_propose_operator(ctx, key)
    }

    pub fn accept_operator(ctx: Context<AcceptOperator>) -> Result<()> {
        instructions::admin::roles::handle_accept_operator(ctx)
    }

    pub fn cancel_pending_operator(ctx: Context<OperatorRoleUpdate>) -> Result<()> {
        instructions::admin::roles::handle_cancel_pending_operator(ctx)
    }

    /// Propose a pauser (`ROLE_PAUSER`, the only role taken) into the empty
    /// seat; the key accepts within 72 hours (ADR 0020). A set pauser is
    /// first revoked through `propose_config_change`. Protocol admin.
    pub fn propose_role(ctx: Context<AdminRoleUpdate>, role: u8, key: Pubkey) -> Result<()> {
        instructions::admin::roles::handle_propose_role(ctx, role, key)
    }

    /// Take the proposed pauser role (`ROLE_PAUSER` only). The proposed key.
    pub fn accept_role(ctx: Context<AcceptRole>, role: u8) -> Result<()> {
        instructions::admin::roles::handle_accept_role(ctx, role)
    }

    /// Propose the next protocol admin; it accepts once
    /// `ADMIN_HANDOVER_DELAY_SECS` has passed, within 72 hours from then
    /// (ADR 0020, ADR 0034 decision 7). Protocol admin.
    pub fn propose_admin(ctx: Context<AdminRoleUpdate>, key: Pubkey) -> Result<()> {
        instructions::admin::roles::handle_propose_admin(ctx, key)
    }

    /// Take the proposed admin role. The proposed admin.
    pub fn accept_admin(ctx: Context<AcceptAdmin>) -> Result<()> {
        instructions::admin::roles::handle_accept_admin(ctx)
    }

    /// Clear the pending handover of the pauser (admin) or the admin
    /// (admin, or a veto by the pauser or a guardian, ADR 0034 decision 7).
    pub fn cancel_pending(ctx: Context<CancelPending>, role: u8) -> Result<()> {
        instructions::admin::roles::handle_cancel_pending(ctx, role)
    }

    /// Set the three guardian slots in one step; the default key
    /// empties a slot (ADR 0020). Admin.
    pub fn set_guardians(ctx: Context<AdminRoleUpdate>, guardians: [Pubkey; 3]) -> Result<()> {
        instructions::admin::roles::handle_set_guardians(ctx, guardians)
    }

    /// Clear a pending pauser at once (ADR 0020). Refused while a pauser is
    /// set: removing it waits the config delay, through
    /// `propose_config_change` (`PendingParam::RevokePauser`). Protocol admin.
    pub fn revoke_pauser(ctx: Context<RevokePauser>) -> Result<()> {
        instructions::admin::revoke_operator::handle_revoke_pauser(ctx)
    }

    /// Propose a new money destination (`DEST_PAYMENTS`, `DEST_TREASURY`,
    /// `DEST_RENT_COLLECTOR`, `DEST_COMPLIANCE` or `DEST_CUSTODY`); it may be
    /// activated `DESTINATION_DELAY_SECS` later (ADR 0034 decision 7).
    /// Protocol admin.
    pub fn propose_destination(ctx: Context<ProposeDestination>, kind: u8) -> Result<()> {
        instructions::admin::destinations::handle_propose_destination(ctx, kind)
    }

    /// Install a proposed destination once its delay has passed; its checks
    /// run again. Permissionless.
    pub fn activate_pending_destination(
        ctx: Context<ActivatePendingDestination>,
        kind: u8,
    ) -> Result<()> {
        instructions::admin::destinations::handle_activate_pending_destination(ctx, kind)
    }

    /// Drop a proposed destination (the veto). Admin, pauser or a guardian.
    pub fn cancel_pending_destination(
        ctx: Context<CancelPendingDestination>,
        kind: u8,
    ) -> Result<()> {
        instructions::admin::destinations::handle_cancel_pending_destination(ctx, kind)
    }

    /// Set the investor allowlist Merkle root. Admin.
    pub fn set_allowlist_root(ctx: Context<SetAllowlistRoot>, root: [u8; 32]) -> Result<()> {
        instructions::admin::set_allowlist_root::handle_set_allowlist_root(ctx, root)
    }

    /// Clear `fulfil_halted` and reset the NAV-move guard's baseline to the
    /// current NAV, which must lie within `nav_bounds` (ADR 0015, ADR 0023).
    /// Admin.
    pub fn clear_fulfil_halt(ctx: Context<ClearFulfilHalt>, nav_bounds: NavBounds) -> Result<()> {
        instructions::admin::clear_fulfil_halt::handle_clear_fulfil_halt(ctx, nav_bounds)
    }

    /// Pause capital flows and new guarantees. Pauser, admin or a guardian.
    pub fn pause(ctx: Context<Pause>) -> Result<()> {
        instructions::admin::pause::handle_pause(ctx)
    }

    /// Lift the pause. Admin.
    pub fn unpause(ctx: Context<Unpause>) -> Result<()> {
        instructions::admin::pause::handle_unpause(ctx)
    }

    /// Revoke the operator key immediately and clear the pending operator
    /// key. Pauser, protocol admin or a guardian.
    pub fn revoke_operator(ctx: Context<RevokeOperator>) -> Result<()> {
        instructions::admin::revoke_operator::handle_revoke_operator(ctx)
    }

    /// Approve the exact amount a filed claim takes out of the reserve, so
    /// `pay_claim` can pay it above `max_claim_per_call` (ADR 0021). The
    /// amount must equal the filing's provision and `expected_revision` its
    /// revision. Moves no funds; never paused, never coverage-gated. Admin.
    pub fn approve_claim(
        ctx: Context<ApproveClaim>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
        amount: u64,
        expected_revision: u16,
    ) -> Result<()> {
        instructions::admin::approve_claim::handle_approve_claim(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
            amount,
            expected_revision,
        )
    }

    /// Open an agency's `AgencyBook` on a reserve (ADR 0036). Operator; a
    /// separate payer pays the rent.
    pub fn open_agency_book(ctx: Context<OpenAgencyBook>, agency_key: [u8; 16]) -> Result<()> {
        instructions::operator::open_agency_book::handle_open_agency_book(ctx, agency_key)
    }

    /// Register a guarantee: coverage-gated and capped per guarantee.
    /// Operator.
    pub fn register_guarantee(
        ctx: Context<RegisterGuarantee>,
        args: RegisterGuaranteeArgs,
    ) -> Result<()> {
        instructions::operator::register_guarantee::handle_register_guarantee(ctx, args)
    }

    /// Propose raising an active guarantee's covers after the lease's yearly
    /// rent adjustment, within the dated `cap_eff`, once per anniversary
    /// window of the product (ADR 0032). Coverage-gated. Operator; a
    /// separate payer pays the `PendingAdjustment` rent and gets it back.
    pub fn adjust_cover(ctx: Context<AdjustCover>, args: AdjustCoverArgs) -> Result<()> {
        instructions::operator::adjust_cover::handle_adjust_cover(ctx, args)
    }

    /// Apply a pending cover adjustment once the product's
    /// `adjust_delay_secs` have passed, re-checking every rule (ADR 0032).
    /// Permissionless.
    pub fn finalize_cover_adjustment(
        ctx: Context<FinalizeCoverAdjustment>,
        agency_key: [u8; 16],
        agency_seq: u32,
    ) -> Result<()> {
        instructions::operator::adjust_cover::handle_finalize_cover_adjustment(
            ctx, agency_key, agency_seq,
        )
    }

    /// Drop a pending cover adjustment (ADR 0032). Operator, pauser or a
    /// guardian; never paused.
    pub fn cancel_cover_adjustment(
        ctx: Context<CancelCoverAdjustment>,
        agency_key: [u8; 16],
        agency_seq: u32,
    ) -> Result<()> {
        instructions::operator::adjust_cover::handle_cancel_cover_adjustment(
            ctx, agency_key, agency_seq,
        )
    }

    /// Record why and when a guarantee's liability ends (product end
    /// reason); starts its claims tail. The end only moves earlier. Operator.
    pub fn record_liability_end(
        ctx: Context<RecordLiabilityEnd>,
        agency_key: [u8; 16],
        agency_seq: u32,
        reason: u8,
        ts: u32,
    ) -> Result<()> {
        instructions::operator::record_liability_end::handle_record_liability_end(
            ctx, agency_key, agency_seq, reason, ts,
        )
    }

    /// Replace a guarantee's `refs_root` (ADR 0036 decision 15c): an
    /// addendum, a correction or a beneficiary change. No cover or money
    /// effect; refused on a closed guarantee or a stale root. Operator.
    pub fn amend_refs(
        ctx: Context<AmendRefs>,
        agency_key: [u8; 16],
        agency_seq: u32,
        expected_refs_root: [u8; 32],
        new_refs_root: [u8; 32],
        reason: u8,
    ) -> Result<()> {
        instructions::operator::amend_refs::handle_amend_refs(
            ctx,
            agency_key,
            agency_seq,
            expected_refs_root,
            new_refs_root,
            reason,
        )
    }

    /// Close a guarantee with no open claims, releasing its remaining cover
    /// (ADR 0012): `CLOSE_VOID` from `ACTIVE` with nothing paid,
    /// `CLOSE_RELEASED` from `EXHAUSTED` or after the claims tail. Drops a
    /// pending adjustment. Operator. AgencyBook writer 5.
    pub fn close_guarantee(
        ctx: Context<CloseGuarantee>,
        agency_key: [u8; 16],
        agency_seq: u32,
        reason: u8,
    ) -> Result<()> {
        instructions::operator::close_guarantee::handle_close_guarantee(
            ctx, agency_key, agency_seq, reason,
        )
    }

    /// Record one invoice's guarantee fee: MUTAV's take to the treasury, the
    /// rest to the reserve. Never paused, never coverage-gated. Operator.
    pub fn contribute_fees(
        ctx: Context<ContributeFees>,
        invoice_ref_hash: [u8; 32],
        amount: u64,
    ) -> Result<()> {
        instructions::operator::contribute_fees::handle_contribute_fees(
            ctx,
            invoice_ref_hash,
            amount,
        )
    }

    /// Sweep one issuer income statement from the income inbox into the
    /// reserve and book it (ADR 0017): NAV rises, never shares. Never paused,
    /// never coverage-gated. Operator.
    pub fn sweep_income(
        ctx: Context<SweepIncome>,
        income_ref_hash: [u8; 32],
        period: u32,
        amount: u64,
    ) -> Result<()> {
        instructions::operator::sweep_income::handle_sweep_income(
            ctx,
            income_ref_hash,
            period,
            amount,
        )
    }

    /// File a claim on one leg of a guarantee: books the provision, so NAV
    /// reflects it at once. Never paused, never coverage-gated. Operator.
    pub fn file_claim(ctx: Context<FileClaim>, args: FileClaimArgs) -> Result<()> {
        instructions::operator::file_claim::handle_file_claim(ctx, args)
    }

    /// Pay a filed claim's provision, exactly (`expected_amount`), to the
    /// whitelisted payments account (ADR 0021). Never paused, never
    /// coverage-gated, no mode check. Operator.
    pub fn pay_claim(
        ctx: Context<PayClaim>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
        expected_amount: u64,
    ) -> Result<()> {
        instructions::operator::pay_claim::handle_pay_claim(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
            expected_amount,
        )
    }

    /// Commit the settlement of a paid claim on its filing. Operator.
    pub fn settle_payout(
        ctx: Context<SettlePayout>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
        settlement_hash: [u8; 32],
    ) -> Result<()> {
        instructions::operator::settle_payout::handle_settle_payout(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
            settlement_hash,
        )
    }

    /// Record a settlement made after its filing was closed. Event only.
    /// Operator.
    pub fn record_late_settlement(
        ctx: Context<RecordLateSettlement>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
        settlement_hash: [u8; 32],
    ) -> Result<()> {
        instructions::operator::record_late_settlement::handle_record_late_settlement(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
            settlement_hash,
        )
    }

    /// Escrow BRS in `pending_deposits` and join the deposit queue. Not
    /// paused; allowlisted; size-limited; owner signs. Investor.
    pub fn request_deposit(
        ctx: Context<RequestDeposit>,
        assets: u64,
        min_shares_out: u64,
        eligibility: Eligibility,
    ) -> Result<()> {
        instructions::capital::request_deposit::handle_request_deposit(
            ctx,
            assets,
            min_shares_out,
            eligibility,
        )
    }

    /// Refund a pending deposit request to its owner and close it. Never
    /// paused. Owner or admin (ADR 0023).
    pub fn cancel_deposit(ctx: Context<CancelDeposit>) -> Result<()> {
        instructions::capital::cancel_deposit::handle_cancel_deposit(ctx)
    }

    /// Fulfil up to `count` deposit requests in FIFO order at the NAV at
    /// fulfil, inside `nav_bounds` (ADR 0023). Allowed in under-coverage.
    /// Admin.
    pub fn fulfil_deposits(
        ctx: Context<FulfilDeposits>,
        count: u8,
        nav_bounds: NavBounds,
    ) -> Result<()> {
        instructions::capital::fulfil_deposits::handle_fulfil_deposits(ctx, count, nav_bounds)
    }

    /// Mint a fulfilled request's shares to its owner and close it. Never
    /// paused. Owner.
    pub fn claim_shares(ctx: Context<ClaimShares>) -> Result<()> {
        instructions::capital::claim_shares::handle_claim_shares(ctx)
    }

    /// Escrow shares in `pending_redemptions` and join the redemption queue.
    /// Not paused; allowlisted; size-limited at the current NAV; owner, never
    /// a delegate. Investor.
    pub fn request_redeem(
        ctx: Context<RequestRedeem>,
        shares: u64,
        min_assets_out: u64,
        eligibility: Eligibility,
    ) -> Result<()> {
        instructions::capital::request_redeem::handle_request_redeem(
            ctx,
            shares,
            min_assets_out,
            eligibility,
        )
    }

    /// Return a redeem request's unfilled shares to its owner and close it.
    /// Never paused. Owner or admin (ADR 0023).
    pub fn cancel_redeem(ctx: Context<CancelRedeem>) -> Result<()> {
        instructions::capital::cancel_redeem::handle_cancel_redeem(ctx)
    }

    /// Fill redeem requests in strict FIFO order out of `free_capital` and
    /// `liquid_budget`, each at its own NAV inside `nav_bounds`, up to
    /// `max_assets`. While the external slot holds value, each fill must
    /// leave the settlement floor (ADR 0045). Admin.
    pub fn fulfil_redeems(
        ctx: Context<FulfilRedeems>,
        count: u8,
        max_assets: u64,
        nav_bounds: NavBounds,
    ) -> Result<()> {
        instructions::capital::fulfil_redeems::handle_fulfil_redeems(
            ctx, count, max_assets, nav_bounds,
        )
    }

    /// Pay a redeem request's filled BRS to its owner. Never paused. Owner.
    pub fn claim_assets(ctx: Context<ClaimAssets>) -> Result<()> {
        instructions::capital::claim_assets::handle_claim_assets(ctx)
    }

    /// Move the head of one queue (`QUEUE_DEPOSIT` or `QUEUE_REDEEM`) over
    /// dead seqs (skip proof). Moves no funds. Never paused. Anyone.
    pub fn advance_queue_head(ctx: Context<AdvanceQueueHead>, queue: u8, max: u8) -> Result<()> {
        instructions::public::advance_queue_head::handle_advance_queue_head(ctx, queue, max)
    }

    /// Recompute and publish `coverage_required`, NAV per
    /// share and `mode`; run the NAV-move guard. Anyone.
    pub fn refresh(ctx: Context<Refresh>) -> Result<()> {
        instructions::public::refresh::handle_refresh(ctx)
    }

    /// Close a settled (or long-paid) claim filing of a closed guarantee to
    /// the rent collector and fold it into the closed history (ADR 0036 §6).
    /// Anyone; the caller earns nothing.
    pub fn close_claim_filing(
        ctx: Context<CloseClaimFiling>,
        agency_key: [u8; 16],
        agency_seq: u32,
    ) -> Result<()> {
        instructions::public::reclaim::handle_close_claim_filing(ctx, agency_key, agency_seq)
    }

    /// Close a closed guarantee with no filing left to the rent collector and
    /// fold it into the closed history (ADR 0036 §6). Anyone.
    pub fn close_guarantee_account(
        ctx: Context<CloseGuaranteeAccount>,
        agency_key: [u8; 16],
        agency_seq: u32,
    ) -> Result<()> {
        instructions::public::reclaim::handle_close_guarantee_account(ctx, agency_key, agency_seq)
    }

    /// Move lamports above the rent-exempt minimum of a protocol-owned
    /// account to the rent collector (ADR 0036 §6). Anyone.
    pub fn withdraw_excess_rent(ctx: Context<WithdrawExcessRent>) -> Result<()> {
        instructions::public::reclaim::handle_withdraw_excess_rent(ctx)
    }

    /// Clear the protocol admin's approval of a filed claim, so an over-cap
    /// payment waiting its delay is not paid (ADR 0039). The pauser or a
    /// guardian; never paused, no nonce check.
    pub fn veto_approval(
        ctx: Context<VetoApproval>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
    ) -> Result<()> {
        instructions::admin::veto_approval::handle_veto_approval(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
        )
    }

    /// Release a filed claim's provision exactly, with nothing paid
    /// (ADR 0038 d5). Moves no tokens; never paused. Protocol admin.
    pub fn withdraw_filing(
        ctx: Context<WithdrawFiling>,
        agency_key: [u8; 16],
        agency_seq: u32,
        notice_ref_hash: [u8; 32],
        amount: u64,
        expected_revision: u16,
    ) -> Result<()> {
        instructions::admin::withdraw_filing::handle_withdraw_filing(
            ctx,
            agency_key,
            agency_seq,
            notice_ref_hash,
            amount,
            expected_revision,
        )
    }

    /// Set one agency's exposure limit (ADR 0038 d3). A tightening applies at
    /// once; a loosening goes through `propose_config_change`. Protocol admin.
    pub fn set_agency_exposure_limit(
        ctx: Context<SetAgencyExposureLimit>,
        agency_key: [u8; 16],
        limit: u64,
    ) -> Result<()> {
        instructions::admin::config_change::handle_set_agency_exposure_limit(ctx, agency_key, limit)
    }

    /// Propose a loosening change of a reserve's or the protocol's config; it
    /// may be activated after `config_delay_secs` (ADR 0038 d7). Protocol
    /// admin.
    pub fn propose_config_change(
        ctx: Context<ProposeConfigChange>,
        target: Pubkey,
        params: Vec<PendingParam>,
    ) -> Result<()> {
        instructions::admin::config_change::handle_propose_config_change(ctx, target, params)
    }

    /// Apply a pending config change once its delay has passed, re-running
    /// every check. Permissionless.
    pub fn activate_config_change(ctx: Context<ActivateConfigChange>) -> Result<()> {
        instructions::admin::config_change::handle_activate_config_change(ctx)
    }

    /// Drop a pending config change (the veto). Protocol admin, pauser or a
    /// guardian; anyone once it has expired.
    pub fn cancel_config_change(ctx: Context<CancelConfigChange>) -> Result<()> {
        instructions::admin::config_change::handle_cancel_config_change(ctx)
    }

    /// Move the untracked surplus of `reserve`, `pending_deposits` or
    /// `claims` (`account`: `SKIM_*`) into `unsolicited` (ADR 0024). Refuses
    /// a frozen account. Never paused. Anyone.
    pub fn skim(ctx: Context<Skim>, account: u8) -> Result<()> {
        instructions::public::skim::handle_skim(ctx, account)
    }

    /// Move BRS from the income inbox to `unsolicited`, after every issuer
    /// statement of the period was swept (ADR 0024). Never paused. Protocol
    /// admin.
    pub fn classify_unsolicited(ctx: Context<ClassifyUnsolicited>, amount: u64) -> Result<()> {
        instructions::admin::unsolicited::handle_classify_unsolicited(ctx, amount)
    }

    /// Book BRS from `unsolicited` into `reserve` as a verified inflow with
    /// an `IncomeReceipt` of `kind` `UNSOLICITED` or `BACKSTOP`: no take, no
    /// shares minted. A backstop is accepted at the locked minimum shares
    /// (wind-down). Never paused. Protocol admin.
    pub fn book_unsolicited(
        ctx: Context<BookUnsolicited>,
        amount: u64,
        ref_hash: [u8; 32],
        kind: u8,
    ) -> Result<()> {
        instructions::admin::unsolicited::handle_book_unsolicited(ctx, amount, ref_hash, kind)
    }

    /// Send unsolicited money to MUTAV's compliance account (audit #5
    /// R5T-2, design B; `ref_hash` names the original transfer), never from
    /// the income inbox or `reserve`; or burn surplus shares (no `to`).
    /// Never paused. Protocol admin.
    pub fn return_unsolicited(
        ctx: Context<ReturnUnsolicited>,
        source: UnsolicitedSource,
        amount: u64,
        ref_hash: [u8; 32],
    ) -> Result<()> {
        instructions::admin::unsolicited::handle_return_unsolicited(ctx, source, amount, ref_hash)
    }

    /// Create the reserve's one external holdings slot (ADR 0043), inert:
    /// every bound 0, value 0, no custody account. It moves nothing and
    /// counts nothing. Protocol admin.
    pub fn add_external_slot(ctx: Context<AddExternalSlot>) -> Result<()> {
        instructions::admin::external::handle_add_external_slot(ctx)
    }

    /// Tighten the external slot's bounds at once (ADR 0043 d3). A
    /// loosening is refused and goes through `propose_config_change`.
    /// Protocol admin.
    pub fn set_external_bounds(ctx: Context<ManageExternal>, bounds: ExternalBounds) -> Result<()> {
        instructions::admin::external::handle_set_external_bounds(ctx, bounds)
    }

    /// Send `amount` of the settlement asset from `reserve` to the external
    /// slot's pinned custody account, booked as external value at once
    /// (ADR 0043 d5). Refused when paused, when the slot's value is stale or
    /// marked down, over the cap, under the settlement floor, or when the
    /// coverage gate would fail. Protocol admin.
    pub fn move_to_custody(ctx: Context<MoveToCustody>, amount: u64) -> Result<()> {
        instructions::admin::custody::handle_move_to_custody(ctx, amount)
    }

    /// Return `amount` of the settlement asset from the pinned custody
    /// account to `reserve`: the amount measured on arrival is booked and
    /// the external value falls by it, floored at 0 (ADR 0043 d5). Never
    /// paused. Signed by the custody account's token authority.
    pub fn return_from_custody(ctx: Context<ReturnFromCustody>, amount: u64) -> Result<()> {
        instructions::admin::custody::handle_return_from_custody(ctx, amount)
    }

    /// Lower the external slot's posted value by `loss` on a new
    /// attestation, at once (ADR 0043 d2); `loss = 0` confirms the value and
    /// restarts its age. `attestation_hash` is the hash of the attestation
    /// document. A raise goes through `propose_config_change`. Protocol
    /// admin.
    pub fn post_external_value(
        ctx: Context<ManageExternal>,
        loss: u64,
        attestation_hash: [u8; 32],
    ) -> Result<()> {
        instructions::admin::external_value::handle_post_external_value(ctx, loss, attestation_hash)
    }

    /// Mark the external slot down at once, in NAV and in the coverage gate
    /// (ADR 0041 d9). The markdown only rises here; lowering it goes through
    /// `propose_config_change`. Protocol admin, pauser or a guardian.
    pub fn mark_down_external(ctx: Context<MarkDownExternal>, markdown_bps: u16) -> Result<()> {
        instructions::admin::external_value::handle_mark_down_external(ctx, markdown_bps)
    }
}

// Build-flavour marker (#188, audit #5 S-R4-6): a `short-delays` build says
// what it is. The deploy, upgrade, release and watch tooling scan a binary for
// this string and refuse it outside localnet and devnet. The linker keeps it
// the way it keeps `security_txt!`'s string above (`#[no_mangle] pub static`),
// and `#[used]` says so. The NUL ends the value, so a tool can read it exactly.
// The default build has no such item, and it sits last in the file so that it
// moves no line of that build.
#[cfg(all(feature = "short-delays", not(feature = "no-entrypoint")))]
#[used]
#[no_mangle]
pub static MUTAV_BUILD_FLAVOUR: &str = "MUTAV_BUILD_FLAVOUR=short-delays\0";
