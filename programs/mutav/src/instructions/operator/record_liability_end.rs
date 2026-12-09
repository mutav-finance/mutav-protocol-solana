//! `record_liability_end(k, s, reason, ts)` (ADR 0012, ADR 0035, ADR 0036;
//! plan §3.3): records why and when the guarantee's liability ends, which
//! starts its claims tail. Replaces the pilot's exoneration notice and
//! keys-returned instructions with one generic one driven by the product's
//! `end_reason_rules`. Not a book writer. Never paused, never
//! coverage-gated: it only narrows liability.
//!
//! The end only ever moves earlier: a later end (a guarantor notice after
//! the keys came back) leaves it, while `RETURNED` is still set.

use anchor_lang::prelude::*;

use crate::{
    constants::*,
    errors::MutavError,
    events::LiabilityEnded,
    instructions::operator::{adjust_cover::bump_mutation_seq, guarantee_state},
    state::{AgencyBook, Guarantee, Product, ReserveConfig, VaultState},
};

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct RecordLiabilityEnd<'info> {
    pub operator: Signer<'info>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
        constraint = reserve_config.is_operator(&operator.key()) @ MutavError::Unauthorized,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    /// Written for `mutation_seq` only.
    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    /// Read for its totals, carried by `GuaranteeState` (ADR 0036 decision 14c).
    #[account(
        seeds = [BOOK_SEED, reserve_config.key().as_ref(), agency_key.as_ref()],
        bump = book.bump,
        constraint = book.agency_key == agency_key @ anchor_lang::error::ErrorCode::ConstraintSeeds,
        constraint = book.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub book: Box<Account<'info, AgencyBook>>,

    #[account(
        mut,
        seeds = [
            GUARANTEE_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
        ],
        bump = guarantee.bump,
        constraint = guarantee.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub guarantee: Box<Account<'info, Guarantee>>,

    #[account(
        seeds = [
            PRODUCT_SEED,
            &guarantee.product_id.to_le_bytes(),
            &guarantee.product_version.to_le_bytes(),
        ],
        bump = product.bump,
        constraint = product.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub product: Box<Account<'info, Product>>,
}

/// The liability end after recording `new_end`: the earlier of the two, and
/// whether it moved.
pub fn earlier_end(current: u32, new_end: u32) -> (u32, bool) {
    if current == 0 || new_end < current {
        (new_end, true)
    } else {
        (current, false)
    }
}

pub fn handle_record_liability_end(
    ctx: Context<RecordLiabilityEnd>,
    agency_key: [u8; 16],
    agency_seq: u32,
    reason: u8,
    ts: u32,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let product = &ctx.accounts.product;
    let g = &mut ctx.accounts.guarantee;
    require!(
        matches!(
            g.status,
            GUARANTEE_ACTIVE | GUARANTEE_ENDING | GUARANTEE_ENDED
        ),
        MutavError::GuaranteeNotActive
    );
    let rules = match reason {
        1..=7 => product.end_reason_rules[reason as usize],
        _ => 0,
    };
    require!(rules & END_DEFINED != 0, MutavError::InvalidParameter);
    // With no tail an ended guarantee could never be released (plan R6).
    require!(product.claims_tail_secs != 0, MutavError::ClaimsTailNotSet);
    let new_end = if rules & END_BY_GUARANTOR_NOTICE != 0 {
        let end = now
            .checked_add(product.guarantor_notice_secs)
            .ok_or(MutavError::MathOverflow)?;
        u32::try_from(end).map_err(|_| MutavError::MathOverflow)?
    } else {
        require!(ts > 0 && i64::from(ts) <= now, MutavError::InvalidParameter);
        // A backdated end would start the claims tail in the past (L-P1-1).
        require!(
            i64::from(ts) >= i64::from(g.registered_day) * SECONDS_PER_DAY,
            MutavError::EndBeforeRegistration
        );
        ts
    };

    let (end, moved) = earlier_end(g.liability_end_ts, new_end);
    g.liability_end_ts = end;
    if moved {
        g.end_reason = reason;
    }
    if rules & END_RETURNS_ASSET != 0 {
        g.flags |= G_FLAG_RETURNED;
    }
    g.status = if i64::from(end) > now {
        GUARANTEE_ENDING
    } else {
        GUARANTEE_ENDED
    };
    let claims_tail_until = g.tail_until(product)?;
    bump_mutation_seq(&mut ctx.accounts.state)?;

    let reserve = ctx.accounts.reserve_config.key();
    let g = &ctx.accounts.guarantee;
    emit_event!(
        ctx,
        LiabilityEnded {
            reserve,
            ts: now,
            agency_key,
            agency_seq,
            reason,
            liability_end_ts: end,
            claims_tail_until,
            returned: g.flags & G_FLAG_RETURNED != 0,
            status: g.status,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            agency_key,
            agency_seq,
            g,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::earlier_end;

    #[test]
    fn the_end_only_moves_earlier() {
        assert_eq!(earlier_end(0, 500), (500, true));
        assert_eq!(earlier_end(500, 400), (400, true));
        assert_eq!(earlier_end(500, 500), (500, false));
        assert_eq!(earlier_end(500, 600), (500, false));
    }
}
