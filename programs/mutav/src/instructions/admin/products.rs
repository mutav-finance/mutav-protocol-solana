//! `create_product`, `activate_product`, `retire_product` (ADR 0035 §2a,
//! plan §3.1). A product is an immutable guarantee type and version:
//! created in `DRAFT`, activated by the admin, retired by the admin, the
//! pauser or a guardian. `RETIRED → ACTIVE` does not exist; create a new
//! version instead.
//!
//! The admin's calls refuse a durable-nonce transaction (ADR 0034 §3).

use anchor_lang::prelude::*;

use crate::instructions::admin::refuse_advance_nonce;
use crate::{
    constants::*,
    errors::MutavError,
    events::{ProductCreated, ProductStatusChanged},
    state::{LegRules, Product, ProtocolConfig},
};

/// One leg's rules as `create_product` takes them. `meaning == 0` = unused.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct LegRulesInput {
    pub meaning: u8,
    pub category_mask: u32,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq, Debug)]
pub struct CreateProductArgs {
    pub product_id: u16,
    pub version: u16,
    pub kind: u8,
    pub legs: [LegRulesInput; 4],
    pub category_rules: [u8; 32],
    pub adjust_enabled: u8,
    pub adjust_interval_secs: i64,
    pub adjust_window_secs: i64,
    pub adjust_delay_secs: i64,
    pub adjust_proposal_lifetime_secs: i64,
    pub claims_tail_secs: i64,
    pub payment_term_secs: i64,
    pub guarantor_notice_secs: i64,
    pub terms_hash: [u8; 32],
    pub end_reason_rules: [u8; 8],
    /// ADR 0036 decision 15b: `REF_SCHEMA_V1`.
    pub ref_schema: u8,
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(args: CreateProductArgs)]
pub struct CreateProduct<'info> {
    pub admin: Signer<'info>,

    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.admin == admin.key() @ MutavError::Unauthorized,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        init,
        payer = payer,
        space = PRODUCT_SIZE,
        seeds = [PRODUCT_SEED, &args.product_id.to_le_bytes(), &args.version.to_le_bytes()],
        bump,
    )]
    pub product: Box<Account<'info, Product>>,

    /// The previous version, required iff `version > 1`.
    #[account(
        seeds = [
            PRODUCT_SEED,
            &args.product_id.to_le_bytes(),
            &args.version.wrapping_sub(1).to_le_bytes(),
        ],
        bump = previous.bump,
        constraint = previous.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub previous: Option<Box<Account<'info, Product>>>,

    pub system_program: Program<'info, System>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// The product named by `(product_id, version)`, for a status change.
#[event_cpi]
#[derive(Accounts)]
#[instruction(product_id: u16, version: u16)]
pub struct SetProductStatus<'info> {
    /// `activate_product`: the admin. `retire_product`: the admin, the
    /// pauser or a guardian.
    pub authority: Signer<'info>,

    #[account(
        mut,
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        mut,
        seeds = [PRODUCT_SEED, &product_id.to_le_bytes(), &version.to_le_bytes()],
        bump = product.bump,
        constraint = product.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub product: Box<Account<'info, Product>>,

    /// CHECK: the instructions sysvar, by address; `refuse_advance_nonce`
    /// reads it (ADR 0034 §3).
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

/// Every product rule of plan §3.1 `create_product` rules 4 to 8, on the
/// arguments alone.
pub fn validate_product_args(a: &CreateProductArgs) -> Result<()> {
    // 4: a kind, at least one used leg, each used leg a non-empty set of
    // known categories (category 0 is never valid), unused legs empty.
    require!(a.kind != 0, MutavError::InvalidParameter);
    require!(
        a.legs.iter().any(|l| l.meaning != 0),
        MutavError::InvalidParameter
    );
    let mut claimable = 0u32;
    for l in &a.legs {
        if l.meaning == 0 {
            require!(l.category_mask == 0, MutavError::InvalidParameter);
        } else {
            require!(l.category_mask != 0, MutavError::InvalidParameter);
            require!(
                l.category_mask & !KNOWN_CATEGORIES == 0,
                MutavError::InvalidParameter
            );
            claimable |= l.category_mask;
        }
    }
    // 5: rules only on a category some leg allows, only known rule bits.
    // Slot 0 and slots 8.. are never in a mask, so they stay 0.
    for (c, r) in a.category_rules.iter().enumerate() {
        require!(*r & !KNOWN_RULES == 0, MutavError::InvalidParameter);
        require!(
            *r == 0 || claimable & (1 << c) != 0,
            MutavError::InvalidParameter
        );
    }
    // 6: the adjustment timings (ADR 0035, audit #3): the 60-day claim
    // cooldown still runs >= 30 days past any finalize.
    match a.adjust_enabled {
        0 => require!(
            a.adjust_interval_secs == 0
                && a.adjust_window_secs == 0
                && a.adjust_delay_secs == 0
                && a.adjust_proposal_lifetime_secs == 0,
            MutavError::InvalidParameter
        ),
        1 => {
            require!(
                0 < a.adjust_window_secs && a.adjust_window_secs <= a.adjust_interval_secs,
                MutavError::InvalidParameter
            );
            require!(
                a.adjust_delay_secs >= MIN_COVER_ADJUST_DELAY_SECS,
                MutavError::InvalidParameter
            );
            require!(
                a.adjust_delay_secs < a.adjust_proposal_lifetime_secs
                    && a.adjust_proposal_lifetime_secs <= a.adjust_window_secs,
                MutavError::InvalidParameter
            );
            require!(
                a.adjust_proposal_lifetime_secs <= COVER_ADJUST_CLAIM_COOLDOWN_SECS - 30 * 86_400,
                MutavError::InvalidParameter
            );
        }
        _ => return err!(MutavError::InvalidParameter),
    }
    // 7: the timing ceilings; none is negative.
    // A zero tail would leave an ended guarantee unreleasable (finding 2).
    require!(
        (1..=MAX_CLAIMS_TAIL_SECS).contains(&a.claims_tail_secs),
        MutavError::InvalidParameter
    );
    require!(
        (0..=MAX_PAYMENT_TERM_SECS).contains(&a.payment_term_secs),
        MutavError::InvalidParameter
    );
    require!(
        (0..=MAX_GUARANTOR_NOTICE_SECS).contains(&a.guarantor_notice_secs),
        MutavError::InvalidParameter
    );
    // 8: end reasons. Slot 0 is no reason; a defined reason ends the
    // liability either by the asset's return or by the guarantor's notice,
    // never both, and the notice needs a notice period.
    require!(a.end_reason_rules[0] == 0, MutavError::InvalidParameter);
    for r in a.end_reason_rules {
        require!(r & !KNOWN_END_BITS == 0, MutavError::InvalidParameter);
        require!(r == 0 || r & END_DEFINED != 0, MutavError::InvalidParameter);
        require!(
            r & END_BY_GUARANTOR_NOTICE == 0 || a.guarantor_notice_secs > 0,
            MutavError::InvalidParameter
        );
        require!(
            r & (END_RETURNS_ASSET | END_BY_GUARANTOR_NOTICE)
                != (END_RETURNS_ASSET | END_BY_GUARANTOR_NOTICE),
            MutavError::InvalidParameter
        );
    }
    // At least one reason can end a liability (finding 2).
    require!(
        a.end_reason_rules.iter().any(|r| r & END_DEFINED != 0),
        MutavError::InvalidParameter
    );
    // ADR 0036 decision 15b: a leaf format this program knows.
    require!(a.ref_schema == REF_SCHEMA_V1, MutavError::InvalidParameter);
    Ok(())
}

pub fn handle_create_product(ctx: Context<CreateProduct>, args: CreateProductArgs) -> Result<()> {
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    let p = &mut ctx.accounts.protocol;
    // 3: version 1 takes the next id (audit #4 L-5: never past
    // MAX_PRODUCTS); a later version chains onto the one before it.
    match args.version {
        0 => return err!(MutavError::InvalidParameter),
        1 => {
            require!(
                p.product_count < MAX_PRODUCTS,
                MutavError::ProductLimitReached
            );
            require!(
                u32::from(args.product_id) == u32::from(p.product_count) + 1,
                MutavError::InvalidParameter
            );
            p.product_count += 1;
        }
        _ => require!(
            ctx.accounts.previous.is_some(),
            MutavError::InvalidParameter
        ),
    }
    validate_product_args(&args)?;

    let now = Clock::get()?.unix_timestamp;
    let product = &mut ctx.accounts.product;
    product.version = PROGRAM_LAYOUT_VERSION;
    product.bump = ctx.bumps.product;
    product.product_id = args.product_id;
    product.product_version = args.version;
    product.kind = args.kind;
    product.status = PRODUCT_DRAFT;
    product.created_at = now;
    product.activated_at = 0;
    for (dst, src) in product.legs.iter_mut().zip(args.legs) {
        *dst = LegRules {
            meaning: src.meaning,
            category_mask: src.category_mask,
            _reserved: [0; 11],
        };
    }
    product.category_rules = args.category_rules;
    product.adjust_enabled = args.adjust_enabled;
    product.adjust_interval_secs = args.adjust_interval_secs;
    product.adjust_window_secs = args.adjust_window_secs;
    product.adjust_delay_secs = args.adjust_delay_secs;
    product.adjust_proposal_lifetime_secs = args.adjust_proposal_lifetime_secs;
    product.claims_tail_secs = args.claims_tail_secs;
    product.payment_term_secs = args.payment_term_secs;
    product.guarantor_notice_secs = args.guarantor_notice_secs;
    product.terms_hash = args.terms_hash;
    product.end_reason_rules = args.end_reason_rules;
    product.ref_schema = args.ref_schema;

    let product = product.key();
    emit_protocol_event!(
        ctx,
        ProductCreated {
            product,
            ts: now,
            rules: args,
        }
    );
    Ok(())
}

pub fn handle_activate_product(ctx: Context<SetProductStatus>) -> Result<()> {
    require_keys_eq!(
        ctx.accounts.authority.key(),
        ctx.accounts.protocol.admin,
        MutavError::Unauthorized
    );
    refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    require!(
        ctx.accounts.product.status == PRODUCT_DRAFT,
        MutavError::ProductNotActive
    );
    let now = Clock::get()?.unix_timestamp;
    // A new product version loosens what reaches every reserve, so it waits
    // the config delay from its creation; guardians veto with
    // `retire_product` (audit #5 NEW-P2-2, ADR 0038 d7).
    let delay = ctx
        .accounts
        .protocol
        .config_delay_secs
        .max(MIN_CONFIG_DELAY_SECS);
    let ready_at = ctx
        .accounts
        .product
        .created_at
        .checked_add(delay)
        .ok_or(MutavError::MathOverflow)?;
    require!(now >= ready_at, MutavError::LooseningNeedsDelay);
    ctx.accounts.product.activated_at = now;
    set_status(ctx, PRODUCT_ACTIVE, now)
}

pub fn handle_retire_product(ctx: Context<SetProductStatus>) -> Result<()> {
    if ctx.accounts.authority.key() == ctx.accounts.protocol.admin {
        refuse_advance_nonce(&ctx.accounts.instructions_sysvar)?;
    }
    // The pause set: admin, pauser or a guardian (plan D14).
    require!(
        ctx.accounts
            .protocol
            .can_pause(&ctx.accounts.authority.key()),
        MutavError::Unauthorized
    );
    require!(
        ctx.accounts.product.status != PRODUCT_RETIRED,
        MutavError::InvalidParameter
    );
    set_status(ctx, PRODUCT_RETIRED, Clock::get()?.unix_timestamp)
}

fn set_status(ctx: Context<SetProductStatus>, status: u8, ts: i64) -> Result<()> {
    let p = &mut ctx.accounts.product;
    p.status = status;
    let event = ProductStatusChanged {
        product: p.key(),
        config_seq: 0,
        ts,
        product_id: p.product_id,
        product_version: p.product_version,
        status,
        by: ctx.accounts.authority.key(),
    };
    emit_protocol_event!(ctx, event);
    Ok(())
}
