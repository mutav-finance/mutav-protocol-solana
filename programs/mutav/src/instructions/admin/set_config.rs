//! `set_reserve_config(params)` and `set_protocol_config(params)` (spec §5.1,
//! §14.3; ADR 0026, ADR 0033 §5): sparse updates of one reserve and of the
//! protocol bounds.
//!
//! Each `ReserveParam` / `ProtocolParam` sets one field. The params are applied in place, then
//! the **whole** resulting config is validated (`validate_reserve_config` and
//! the money-account rules, or `validate_protocol_config`), so a cross-field rule such as
//! `max_claim_per_period ≥ max_claim_per_call` holds whichever fields a
//! proposal touches. A refusal reverts every param of the call.
//!
//! A change of a field that moves the coverage figures or the NAV-move
//! guard (`coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer`,
//! `max_value_age_secs`) needs a `refresh` in the same slot first
//! (`RefreshRequired`): `/admin` puts the `refresh` in the same transaction,
//! so the change applies to the state the admin saw and the guard's baseline
//! is current.
//!
//! Also recomputes the cached `VaultState.coverage_required` with the
//! resulting `c` and `stress_buffer` (#29, ADR 0022), so readers of the cache
//! see the new values at once. `mode` stays `refresh`'s: it needs the bounded price and emits
//! `ModeChanged`. Every gate recomputes both, so neither cache is a safety
//! input.

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::{
        field, DISABLED_OP_REDEEMS, MAX_CONFIG_PARAMS, PROTOCOL_SEED, SEGMENT_SEED, STATE_SEED,
    },
    coverage::coverage_required,
    errors::MutavError,
    events::{emit_config_changes, ConfigChanges},
    instructions::admin::{
        load_money_account, validate_money_accounts, validate_protocol_config,
        validate_reserve_config, vault_authority_key, Installing, Money,
    },
    state::{ProtocolConfig, ReserveConfig, VaultState},
};

/// One settable `ReserveConfig` field (ADR 0026, ADR 0033). Append-only: the
/// Borsh tag is the variant index.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveParam {
    CoverageRatioBps(u16),
    FeatureFlags(u64),
    MutavCapitalWallet(Pubkey),
    MaxTvl(u64),
    MaxCoverPerGuarantee(u64),
    MaxClaimPerCall(u64),
    MaxClaimPerPeriod(u64),
    MinRequest(u64),
    MaxRequest(u64),
    MaxNavMoveBps(u16),
    StressBuffer(u64),
    MaxQueueWaitSecs(i64),
    MaxReinstateAge(i64),
    MaxCoverAdjustBps(u16),
    MaxCoverAdjustUntil(i64),
    ProductMask(u64),
    RiskBandMin(u8),
    RiskBandMax(u8),
    CloseDelaySecs(i64),
    SettleGraceSecs(i64),
    DisabledOps(u8),
    /// ADR 0038 d2: new cover per 31 days, base units; `0` = off.
    MaxNewCoverPerPeriod(u64),
    /// ADR 0038 d5: open provisions, base units; `0` = off.
    MaxOpenProvisions(u64),
    /// ADR 0041 d5: the settlement floor as its complement, in bps of total
    /// assets at par; `0` = everything in the settlement asset.
    MaxHeldBps(u16),
    /// ADR 0041 d8: the age after which the cached slot totals count `0`;
    /// `0` = they never count.
    MaxValueAgeSecs(u32),
}

/// `old → new` loosens a cap whose `0` means off: it turns it off, or raises
/// it while on (ADR 0038 d2, d3, d5).
pub(crate) fn off_cap_loosens(old: u64, new: u64) -> bool {
    old != 0 && (new == 0 || new > old)
}

impl ReserveParam {
    pub fn field(&self) -> u16 {
        use ReserveParam::*;
        match self {
            CoverageRatioBps(_) => field::COVERAGE_RATIO_BPS,
            FeatureFlags(_) => field::FEATURE_FLAGS,
            MutavCapitalWallet(_) => field::MUTAV_CAPITAL_WALLET,
            MaxTvl(_) => field::CAPS_MAX_TVL,
            MaxCoverPerGuarantee(_) => field::CAPS_MAX_COVER_PER_GUARANTEE,
            MaxClaimPerCall(_) => field::CAPS_MAX_CLAIM_PER_CALL,
            MaxClaimPerPeriod(_) => field::CAPS_MAX_CLAIM_PER_PERIOD,
            MinRequest(_) => field::CAPS_MIN_REQUEST,
            MaxRequest(_) => field::CAPS_MAX_REQUEST,
            MaxNavMoveBps(_) => field::MAX_NAV_MOVE_BPS,
            StressBuffer(_) => field::CAPS_STRESS_BUFFER,
            MaxQueueWaitSecs(_) => field::CAPS_MAX_QUEUE_WAIT_SECS,
            MaxReinstateAge(_) => field::CAPS_MAX_REINSTATE_AGE,
            MaxCoverAdjustBps(_) => field::CAPS_MAX_COVER_ADJUST_BPS,
            MaxCoverAdjustUntil(_) => field::MAX_COVER_ADJUST_UNTIL,
            ProductMask(_) => field::PRODUCT_MASK,
            RiskBandMin(_) => field::RISK_BAND_MIN,
            RiskBandMax(_) => field::RISK_BAND_MAX,
            CloseDelaySecs(_) => field::CLOSE_DELAY_SECS,
            SettleGraceSecs(_) => field::SETTLE_GRACE_SECS,
            DisabledOps(_) => field::DISABLED_OPS,
            MaxNewCoverPerPeriod(_) => field::CAPS_MAX_NEW_COVER_PER_PERIOD,
            MaxOpenProvisions(_) => field::CAPS_MAX_OPEN_PROVISIONS,
            MaxHeldBps(_) => field::MAX_HELD_BPS,
            MaxValueAgeSecs(_) => field::MAX_VALUE_AGE_SECS,
        }
    }

    /// `true` when writing this value into `c` increases risk (ADR 0038 d7,
    /// the directions of `app/lib/config-diff.ts`): it raises a limit, lowers
    /// a floor, widens eligibility, clears a disabled operation, or changes a
    /// field that is delayed on any change. `set_reserve_config` refuses it
    /// (`LooseningNeedsDelay`); it goes through `propose_config_change`.
    pub fn loosens(&self, c: &ReserveConfig) -> bool {
        use ReserveParam::*;
        let k = &c.caps;
        match *self {
            CoverageRatioBps(v) => v < c.coverage_ratio_bps,
            FeatureFlags(v) => v != c.feature_flags,
            MutavCapitalWallet(v) => v != c.mutav_capital_wallet,
            MaxTvl(v) => v > k.max_tvl,
            MaxCoverPerGuarantee(v) => v > k.max_cover_per_guarantee,
            MaxClaimPerCall(v) => v > k.max_claim_per_call,
            MaxClaimPerPeriod(v) => v > k.max_claim_per_period,
            MinRequest(v) => v < k.min_request,
            MaxRequest(v) => v > k.max_request,
            MaxNavMoveBps(v) => v > k.max_nav_move_bps,
            StressBuffer(v) => v < k.stress_buffer,
            MaxQueueWaitSecs(v) => v != k.max_queue_wait_secs,
            MaxReinstateAge(v) => v != k.max_reinstate_age,
            MaxCoverAdjustBps(v) => v > k.max_cover_adjust_bps,
            MaxCoverAdjustUntil(v) => v > c.max_cover_adjust_until,
            ProductMask(v) => v & !c.product_mask != 0,
            RiskBandMin(v) => v < c.risk_band_min,
            RiskBandMax(v) => v > c.risk_band_max,
            CloseDelaySecs(v) => v != c.close_delay_secs,
            SettleGraceSecs(v) => v != c.settle_grace_secs,
            // Clearing a bit re-enables an operation; the redemption bit is
            // delayed on any change (holders' exit).
            DisabledOps(v) => {
                c.disabled_ops & !v != 0 || (v ^ c.disabled_ops) & DISABLED_OP_REDEEMS != 0
            }
            MaxNewCoverPerPeriod(v) => off_cap_loosens(k.max_new_cover_per_period, v),
            MaxOpenProvisions(v) => off_cap_loosens(k.max_open_provisions, v),
            // A lower floor, or an older cached value that still counts.
            MaxHeldBps(v) => v > c.max_held_bps,
            MaxValueAgeSecs(v) => v > c.max_value_age_secs,
        }
    }

    pub fn apply(&self, c: &mut ReserveConfig, ch: &mut ConfigChanges) {
        use ReserveParam::*;
        let id = self.field();
        let k = &mut c.caps;
        match *self {
            CoverageRatioBps(v) => ch.set(id, &mut c.coverage_ratio_bps, v),
            FeatureFlags(v) => ch.set(id, &mut c.feature_flags, v),
            MutavCapitalWallet(v) => ch.set(id, &mut c.mutav_capital_wallet, v),
            MaxTvl(v) => ch.set(id, &mut k.max_tvl, v),
            MaxCoverPerGuarantee(v) => ch.set(id, &mut k.max_cover_per_guarantee, v),
            MaxClaimPerCall(v) => ch.set(id, &mut k.max_claim_per_call, v),
            MaxClaimPerPeriod(v) => ch.set(id, &mut k.max_claim_per_period, v),
            MinRequest(v) => ch.set(id, &mut k.min_request, v),
            MaxRequest(v) => ch.set(id, &mut k.max_request, v),
            MaxNavMoveBps(v) => ch.set(id, &mut k.max_nav_move_bps, v),
            StressBuffer(v) => ch.set(id, &mut k.stress_buffer, v),
            MaxQueueWaitSecs(v) => ch.set(id, &mut k.max_queue_wait_secs, v),
            MaxReinstateAge(v) => ch.set(id, &mut k.max_reinstate_age, v),
            MaxCoverAdjustBps(v) => ch.set(id, &mut k.max_cover_adjust_bps, v),
            MaxCoverAdjustUntil(v) => ch.set(id, &mut c.max_cover_adjust_until, v),
            ProductMask(v) => ch.set(id, &mut c.product_mask, v),
            RiskBandMin(v) => ch.set(id, &mut c.risk_band_min, v),
            RiskBandMax(v) => ch.set(id, &mut c.risk_band_max, v),
            CloseDelaySecs(v) => ch.set(id, &mut c.close_delay_secs, v),
            SettleGraceSecs(v) => ch.set(id, &mut c.settle_grace_secs, v),
            DisabledOps(v) => ch.set(id, &mut c.disabled_ops, v),
            MaxNewCoverPerPeriod(v) => ch.set(id, &mut k.max_new_cover_per_period, v),
            MaxOpenProvisions(v) => ch.set(id, &mut k.max_open_provisions, v),
            MaxHeldBps(v) => ch.set(id, &mut c.max_held_bps, v),
            MaxValueAgeSecs(v) => ch.set(id, &mut c.max_value_age_secs, v),
        }
    }
}

/// One settable `ProtocolConfig` bound (ADR 0033 §5). Append-only.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolParam {
    FeeTakeBps(u16),
    MinCoverageRatioBps(u16),
    MaxCoverAdjustBpsCeiling(u16),
    /// ADR 0038 d7: the delay of a loosening config change, `>=
    /// MIN_CONFIG_DELAY_SECS`.
    ConfigDelaySecs(i64),
}

impl ProtocolParam {
    pub fn field(&self) -> u16 {
        match self {
            ProtocolParam::FeeTakeBps(_) => field::FEE_TAKE_BPS,
            ProtocolParam::MinCoverageRatioBps(_) => field::MIN_COVERAGE_RATIO_BPS,
            ProtocolParam::MaxCoverAdjustBpsCeiling(_) => field::MAX_COVER_ADJUST_BPS_CEILING,
            ProtocolParam::ConfigDelaySecs(_) => field::CONFIG_DELAY_SECS,
        }
    }

    /// `true` when writing this value into `p` increases risk (ADR 0038 d7):
    /// a higher fee take or adjustment ceiling, a lower coverage floor or
    /// config delay.
    pub fn loosens(&self, p: &ProtocolConfig) -> bool {
        match *self {
            ProtocolParam::FeeTakeBps(v) => v > p.fee_take_bps,
            ProtocolParam::MinCoverageRatioBps(v) => v < p.min_coverage_ratio_bps,
            ProtocolParam::MaxCoverAdjustBpsCeiling(v) => v > p.max_cover_adjust_bps_ceiling,
            ProtocolParam::ConfigDelaySecs(v) => v < p.config_delay_secs,
        }
    }

    pub fn apply(&self, p: &mut ProtocolConfig, ch: &mut ConfigChanges) {
        let id = self.field();
        match *self {
            ProtocolParam::FeeTakeBps(v) => ch.set(id, &mut p.fee_take_bps, v),
            ProtocolParam::MinCoverageRatioBps(v) => ch.set(id, &mut p.min_coverage_ratio_bps, v),
            ProtocolParam::MaxCoverAdjustBpsCeiling(v) => {
                ch.set(id, &mut p.max_cover_adjust_bps_ceiling, v)
            }
            ProtocolParam::ConfigDelaySecs(v) => ch.set(id, &mut p.config_delay_secs, v),
        }
    }
}

/// `1 ≤ len ≤ max` and no field twice (ADR 0026).
fn check_params(fields: &[u16], max: usize) -> Result<()> {
    require!(
        !fields.is_empty() && fields.len() <= max,
        MutavError::InvalidParameter
    );
    for (i, f) in fields.iter().enumerate() {
        require!(!fields[..i].contains(f), MutavError::DuplicateParam);
    }
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct SetProtocolConfig<'info> {
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

pub fn handle_set_protocol_config(
    ctx: Context<SetProtocolConfig>,
    params: Vec<ProtocolParam>,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let protocol = &mut ctx.accounts.protocol;
    // Tightening applies at once; a loosening waits (ADR 0038 d7).
    require!(
        !params.iter().any(|p| p.loosens(protocol)),
        MutavError::LooseningNeedsDelay
    );
    let mut ch = ConfigChanges::default();
    apply_protocol_params(protocol, &params, &mut ch)?;
    let key = protocol.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.protocol,
        key,
        ts,
        &ch,
    )
}

#[event_cpi]
#[derive(Accounts)]
pub struct SetReserveConfig<'info> {
    pub admin: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        mut,
        has_one = protocol,
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        has_one = reserve_config,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// CHECK: address-bound to `reserve_config.treasury_account`; decoded in the handler.
    #[account(address = reserve_config.treasury_account @ MutavError::InvalidTreasuryAccount)]
    pub treasury_account: UncheckedAccount<'info>,

    /// CHECK: address-bound to `reserve_config.payments_account`; decoded in the handler.
    #[account(address = reserve_config.payments_account @ MutavError::InvalidPaymentsAccount)]
    pub payments_account: UncheckedAccount<'info>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Fields whose change moves the coverage figures or the NAV-move guard: a
/// `refresh` in the same slot must come first. `max_value_age_secs` decides
/// whether the cached slot totals count (ADR 0041 d8).
const NEEDS_REFRESH: [u16; 4] = [
    field::COVERAGE_RATIO_BPS,
    field::MAX_NAV_MOVE_BPS,
    field::CAPS_STRESS_BUFFER,
    field::MAX_VALUE_AGE_SECS,
];

/// Applies `params` to the protocol, then validates the whole result.
pub(crate) fn apply_protocol_params(
    protocol: &mut ProtocolConfig,
    params: &[ProtocolParam],
    ch: &mut ConfigChanges,
) -> Result<()> {
    let fields: Vec<u16> = params.iter().map(ProtocolParam::field).collect();
    check_params(&fields, 4)?;
    for p in params {
        p.apply(protocol, ch);
    }
    validate_protocol_config(protocol)
}

/// Applies `params` to one reserve, then the checks of `set_reserve_config`
/// on the whole result: the program bounds, the refresh-in-slot rule, the
/// money accounts; and recomputes the cached `coverage_required`. Shared by
/// `set_reserve_config` and `activate_config_change`.
pub(crate) fn apply_reserve_params(
    reserve_key: Pubkey,
    reserve_config: &mut ReserveConfig,
    protocol: &ProtocolConfig,
    state: &mut VaultState,
    treasury_account: &AccountInfo,
    payments_account: &AccountInfo,
    params: &[ReserveParam],
    ch: &mut ConfigChanges,
) -> Result<()> {
    let fields: Vec<u16> = params.iter().map(ReserveParam::field).collect();
    check_params(&fields, MAX_CONFIG_PARAMS)?;
    for p in params {
        p.apply(reserve_config, ch);
    }
    let clock = Clock::get()?;
    validate_reserve_config(reserve_config, protocol, clock.unix_timestamp)?;
    if ch.0.iter().any(|(id, _, _)| NEEDS_REFRESH.contains(id)) {
        require!(
            state.last_refresh_slot == clock.slot,
            MutavError::RefreshRequired
        );
    }
    let vault_authority = vault_authority_key(&reserve_key, reserve_config.authority_bump)?;
    let treasury = load_money_account(
        treasury_account,
        &reserve_config.reserve_token_program,
        MutavError::InvalidTreasuryAccount,
    )?;
    let payments = load_money_account(
        payments_account,
        &reserve_config.reserve_token_program,
        MutavError::InvalidPaymentsAccount,
    )?;
    validate_money_accounts(
        &reserve_config.reserve_mint,
        Money::loaded(treasury_account.key(), &treasury),
        Money::loaded(payments_account.key(), &payments),
        &reserve_config.mutav_capital_wallet,
        &vault_authority,
        &reserve_config.operator,
        Installing::Neither,
    )?;
    state.coverage_required = coverage_required(
        state.remaining_cover_total,
        reserve_config.c_eff(protocol),
        state.provisions,
        reserve_config.caps.stress_buffer,
    )?;
    Ok(())
}

pub fn handle_set_reserve_config(
    mut ctx: Context<SetReserveConfig>,
    params: Vec<ReserveParam>,
) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let a = &mut ctx.accounts;
    // Tightening applies at once; a loosening waits (ADR 0038 d7).
    require!(
        !params.iter().any(|p| p.loosens(&a.reserve_config)),
        MutavError::LooseningNeedsDelay
    );
    let mut ch = ConfigChanges::default();
    let reserve_key = a.reserve_config.key();
    apply_reserve_params(
        reserve_key,
        &mut a.reserve_config,
        &a.protocol,
        &mut a.state,
        &a.treasury_account,
        &a.payments_account,
        &params,
        &mut ch,
    )?;

    let config_key = ctx.accounts.reserve_config.key();
    let ts = Clock::get()?.unix_timestamp;
    emit_config_changes(
        &ctx.accounts.event_authority,
        &mut **ctx.accounts.state,
        config_key,
        ts,
        &ch,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::CONFIG_FIELDS;

    fn every_variant() -> Vec<ReserveParam> {
        use ReserveParam::*;
        vec![
            CoverageRatioBps(1),
            FeatureFlags(3),
            MutavCapitalWallet(Pubkey::new_unique()),
            MaxTvl(5),
            MaxCoverPerGuarantee(6),
            MaxClaimPerCall(7),
            MaxClaimPerPeriod(8),
            MinRequest(9),
            MaxRequest(10),
            MaxNavMoveBps(11),
            StressBuffer(12),
            MaxQueueWaitSecs(13),
            MaxReinstateAge(14),
            MaxCoverAdjustBps(15),
            MaxCoverAdjustUntil(16),
            ProductMask(17),
            RiskBandMin(18),
            RiskBandMax(19),
            CloseDelaySecs(20),
            SettleGraceSecs(21),
            DisabledOps(22),
            MaxNewCoverPerPeriod(23),
            MaxOpenProvisions(24),
            MaxHeldBps(25),
            MaxValueAgeSecs(26),
        ]
    }

    #[test]
    fn variant_indexes_are_append_only() {
        // Borsh tags: a reorder or removal breaks every stored proposal and
        // client. Pin each variant's tag to its field.
        let expect = [
            field::COVERAGE_RATIO_BPS,
            field::FEATURE_FLAGS,
            field::MUTAV_CAPITAL_WALLET,
            field::CAPS_MAX_TVL,
            field::CAPS_MAX_COVER_PER_GUARANTEE,
            field::CAPS_MAX_CLAIM_PER_CALL,
            field::CAPS_MAX_CLAIM_PER_PERIOD,
            field::CAPS_MIN_REQUEST,
            field::CAPS_MAX_REQUEST,
            field::MAX_NAV_MOVE_BPS,
            field::CAPS_STRESS_BUFFER,
            field::CAPS_MAX_QUEUE_WAIT_SECS,
            field::CAPS_MAX_REINSTATE_AGE,
            field::CAPS_MAX_COVER_ADJUST_BPS,
            field::MAX_COVER_ADJUST_UNTIL,
            field::PRODUCT_MASK,
            field::RISK_BAND_MIN,
            field::RISK_BAND_MAX,
            field::CLOSE_DELAY_SECS,
            field::SETTLE_GRACE_SECS,
            field::DISABLED_OPS,
            field::CAPS_MAX_NEW_COVER_PER_PERIOD,
            field::CAPS_MAX_OPEN_PROVISIONS,
            field::MAX_HELD_BPS,
            field::MAX_VALUE_AGE_SECS,
        ];
        let vs = every_variant();
        assert_eq!(vs.len(), expect.len());
        for (tag, (p, id)) in vs.iter().zip(expect).enumerate() {
            let mut bytes = vec![];
            p.serialize(&mut bytes).unwrap();
            assert_eq!(bytes[0] as usize, tag, "{p:?}");
            assert_eq!(p.field(), id, "{p:?}");
        }
        let protocol = [
            (ProtocolParam::FeeTakeBps(1), field::FEE_TAKE_BPS),
            (
                ProtocolParam::MinCoverageRatioBps(2),
                field::MIN_COVERAGE_RATIO_BPS,
            ),
            (
                ProtocolParam::MaxCoverAdjustBpsCeiling(3),
                field::MAX_COVER_ADJUST_BPS_CEILING,
            ),
        ];
        for (tag, (p, id)) in protocol.iter().enumerate() {
            let mut bytes = vec![];
            p.serialize(&mut bytes).unwrap();
            assert_eq!(bytes[0] as usize, tag, "{p:?}");
            assert_eq!(p.field(), *id, "{p:?}");
        }
    }

    #[test]
    fn the_floor_and_the_value_age_loosen_when_raised() {
        // ADR 0041 d9: lowering the floor (a higher `max_held_bps`) and
        // counting an older value add risk; the reverse removes it.
        let mut c = ReserveConfig::deserialize(&mut &[0u8; 2048][..]).unwrap();
        (c.max_held_bps, c.max_value_age_secs) = (2_000, 3_600);
        use ReserveParam::*;
        assert!(MaxHeldBps(2_001).loosens(&c) && MaxValueAgeSecs(3_601).loosens(&c));
        for p in [
            MaxHeldBps(2_000),
            MaxHeldBps(0),
            MaxValueAgeSecs(3_600),
            MaxValueAgeSecs(0),
        ] {
            assert!(!p.loosens(&c), "{p:?}");
        }
        let mut ch = ConfigChanges::default();
        MaxHeldBps(0).apply(&mut c, &mut ch);
        MaxValueAgeSecs(60).apply(&mut c, &mut ch);
        assert_eq!((c.max_held_bps, c.max_value_age_secs), (0, 60));
        assert_eq!(c._reserved, [0; 490]);
        assert_eq!(ch.0.len(), 2);
    }

    #[test]
    fn every_param_maps_to_a_mutable_field() {
        let vs = every_variant();
        assert!(vs.len() <= MAX_CONFIG_PARAMS);
        for (i, p) in vs.iter().enumerate() {
            let row = CONFIG_FIELDS.iter().find(|r| r.id == p.field()).unwrap();
            assert!(row.mutable, "{}", row.name);
            assert!(vs[..i].iter().all(|q| q.field() != p.field()));
        }
    }
}
