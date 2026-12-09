//! `register_guarantee` (spec §5.2; ADR 0036, plan §3.3): coverage-gated,
//! capped per guarantee and eligible on the reserve. AgencyBook writer 1
//! (plan §4).

use anchor_lang::prelude::*;
use anchor_spl::token_interface::TokenAccount;

use crate::{
    constants::*,
    coverage::coverage_required,
    errors::MutavError,
    events::{GuaranteeRegistered, GuaranteeState},
    hashing::{state_hash, GUARANTEE_RECORD_LEN},
    instructions::operator::coverage_snapshot,
    state::{AgencyBook, Guarantee, Leg, Product, ProtocolConfig, ReserveConfig, VaultState},
};

/// Arguments of `register_guarantee` (plan §3.3).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct RegisterGuaranteeArgs {
    /// `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]`, computed off-chain.
    pub agency_key: [u8; 16],
    /// Must equal the book's `next_agency_seq`.
    pub agency_seq: u32,
    /// The platform's opaque id; event only (not unique on-chain, plan D1).
    pub guarantee_id: [u8; 32],
    pub product_id: u16,
    pub product_version: u16,
    /// Event only.
    pub risk_band: u8,
    pub refs_root: [u8; 32],
    /// Cover per leg; leg id `n` is `covers[n − 1]`.
    pub covers: [u64; MAX_LEGS],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: RegisterGuaranteeArgs)]
pub struct RegisterGuarantee<'info> {
    pub operator: Signer<'info>,

    /// Pays the record's rent; never the operator key (plan D28).
    #[account(
        mut,
        constraint = payer.key() != operator.key() @ MutavError::InvalidParameter,
    )]
    pub payer: Signer<'info>,

    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        has_one = protocol,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// The seq check is the first constraint checked (audit #4 NEW-1). Anchor
    /// creates `guarantee` (`init`) while deserializing, before any
    /// constraint, so a replayed seq fails "already in use" there.
    #[account(
        mut,
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), args.agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == args.agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
        constraint = args.agency_seq == book.next_agency_seq @ MutavError::AgencySeqMismatch,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(
        seeds = [
            PRODUCT_SEED,
            &args.product_id.to_le_bytes(),
            &args.product_version.to_le_bytes(),
        ],
        bump = product.bump,
        constraint = product.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub product: Box<Account<'info, Product>>,

    #[account(
        init,
        payer = payer,
        space = GUARANTEE_SIZE,
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            args.agency_key.as_ref(),
            &args.agency_seq.to_le_bytes(),
        ],
        bump,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    /// Read for its freeze state (ADR 0020): a frozen reserve counts as 0
    /// BRS, so no new cover is accepted against it.
    #[account(seeds = [RESERVE_SEED, reserve_config.key().as_ref()], bump)]
    pub reserve: Box<InterfaceAccount<'info, TokenAccount>>,

    pub system_program: Program<'info, System>,
}

pub fn handle_register_guarantee(
    ctx: Context<RegisterGuarantee>,
    args: RegisterGuaranteeArgs,
) -> Result<()> {
    let reserve_config = &ctx.accounts.reserve_config;
    let product = &ctx.accounts.product;
    let state = &mut ctx.accounts.state;
    let now = Clock::get()?.unix_timestamp;

    // Rules 3–5: not paused, not sandboxed, normal mode (stored, and checked
    // inline, spec §6), not frozen.
    require!(!ctx.accounts.protocol.is_paused(), MutavError::Paused);
    require!(!reserve_config.is_sandboxed(), MutavError::ReserveSandboxed);
    require!(state.mode == MODE_NORMAL, MutavError::UnderCovered);
    // A frozen reserve counts as 0 BRS: refused before any coverage figure.
    require!(!ctx.accounts.reserve.is_frozen(), MutavError::ReserveFrozen);
    let before = coverage_snapshot(reserve_config, &ctx.accounts.protocol, state)?;
    require!(!before.under_covered(), MutavError::UnderCovered);

    // Rule 6: eligibility (ADR 0033 §4, plan D18). Product ids are 1..=64.
    require!(
        product.status == PRODUCT_ACTIVE,
        MutavError::ProductNotActive
    );
    let bit = u32::from(args.product_id)
        .checked_sub(1)
        .and_then(|n| 1u64.checked_shl(n))
        .ok_or(MutavError::NotEligible)?;
    require!(
        reserve_config.product_mask & bit != 0,
        MutavError::NotEligible
    );
    require!(
        (reserve_config.risk_band_min..=reserve_config.risk_band_max).contains(&args.risk_band),
        MutavError::NotEligible
    );

    // Rule 7: an unused leg carries no cover; the total is positive.
    let mut new_cover: u64 = 0;
    for (rules, &cover) in product.legs.iter().zip(args.covers.iter()) {
        require!(
            rules.meaning != 0 || cover == 0,
            MutavError::InvalidParameter
        );
        new_cover = new_cover
            .checked_add(cover)
            .ok_or(MutavError::MathOverflow)?;
    }
    require!(new_cover > 0, MutavError::InvalidParameter);

    // Rule 8: the per-guarantee cap. There is no per-agency cap (ADR 0019).
    require!(
        new_cover <= reserve_config.caps.max_cover_per_guarantee,
        MutavError::GuaranteeCapExceeded
    );

    // Rule 9: coverage post-condition.
    let cover_total_after = state
        .remaining_cover_total
        .checked_add(new_cover)
        .ok_or(MutavError::MathOverflow)?;
    let coverage_after = coverage_required(
        cover_total_after,
        reserve_config.c_eff(&ctx.accounts.protocol),
        state.provisions,
        reserve_config.caps.stress_buffer,
    )?;
    require!(
        coverage_after <= before.stable_assets,
        MutavError::InsufficientFreeCapital
    );

    // Rule 10 (ADR 0038 d3): the agency's exposure limit, when set.
    let book = &mut ctx.accounts.book;
    require_within_exposure(book, new_cover)?;
    // Rule 11 (ADR 0038 d2): the new-cover budget of the last 31 days.
    state.charge_new_cover(
        now.div_euclid(SECONDS_PER_DAY),
        new_cover,
        reserve_config.caps.max_new_cover_per_period,
    )?;

    // Effects, in place (spec §14.2 R6). The book moves with `state` by the
    // same amounts (plan §4), checked.
    book.next_agency_seq = book
        .next_agency_seq
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    book.guarantee_count = book
        .guarantee_count
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    book.remaining_cover_sum = book
        .remaining_cover_sum
        .checked_add(new_cover)
        .ok_or(MutavError::MathOverflow)?;

    let creation_index = state.guarantees_created;
    state.remaining_cover_total = cover_total_after;
    state.coverage_required = coverage_after;
    state.active_guarantees = state
        .active_guarantees
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    state.guarantees_created = creation_index
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    state.mutation_seq = state
        .mutation_seq
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;

    let g = &mut ctx.accounts.guarantee;
    g.version = PROGRAM_LAYOUT_VERSION;
    g.bump = ctx.bumps.guarantee;
    g.status = GUARANTEE_ACTIVE;
    g.product_id = args.product_id;
    g.product_version = args.product_version;
    g.agency_seq = args.agency_seq;
    for (leg, &cover) in g.legs.iter_mut().zip(args.covers.iter()) {
        *leg = Leg {
            cover,
            ..Leg::default()
        };
    }
    g.refs_root = args.refs_root;
    // Registration starts the claim cooldown (ADR 0038 d6, #143): the field
    // means "when the cover was last set", so close VOID and re-register
    // with a higher cover cannot skip `approve_claim`.
    g.cover_adjusted_at = u32::try_from(now).map_err(|_| MutavError::MathOverflow)?;
    g.registered_day =
        u16::try_from(now / SECONDS_PER_DAY).map_err(|_| MutavError::MathOverflow)?;

    let mut record = [0u8; GUARANTEE_RECORD_LEN];
    g.serialize(&mut record.as_mut_slice())?;
    let reserve = reserve_config.key();

    emit_event!(
        ctx,
        GuaranteeRegistered {
            reserve,
            ts: now,
            guarantee_id: args.guarantee_id,
            agency_key: args.agency_key,
            agency_seq: args.agency_seq,
            creation_index,
            product_id: args.product_id,
            product_version: args.product_version,
            risk_band: args.risk_band,
            refs_root: args.refs_root,
            covers: args.covers,
            remaining_cover_total: state.remaining_cover_total,
            coverage_required: state.coverage_required,
            active_guarantees: state.active_guarantees,
        }
    );
    emit_event!(
        ctx,
        GuaranteeState {
            reserve,
            agency_key: args.agency_key,
            agency_seq: args.agency_seq,
            record,
            state_hash: state_hash(&reserve, &args.agency_key, args.agency_seq, &record),
            mutation_seq: ctx.accounts.state.mutation_seq,
            remaining_cover_sum: ctx.accounts.book.remaining_cover_sum,
            provisions_sum: ctx.accounts.book.provisions_sum,
            guarantee_count: ctx.accounts.book.guarantee_count,
        }
    );
    Ok(())
}

/// `remaining_cover_sum + added <= exposure_limit` when the limit is set
/// (ADR 0038 d3).
pub(crate) fn require_within_exposure(book: &AgencyBook, added: u64) -> Result<()> {
    if book.exposure_limit != 0 {
        let after = (book.remaining_cover_sum as u128) + (added as u128);
        require!(
            after <= book.exposure_limit as u128,
            MutavError::AgencyExposureLimitExceeded
        );
    }
    Ok(())
}
