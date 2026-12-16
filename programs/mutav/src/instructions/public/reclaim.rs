//! Record reclaim (ADR 0036 §6; plan §3.5): `close_claim_filing`,
//! `close_guarantee_account` and `withdraw_excess_rent`. Permissionless: no
//! caller account is read, every lamport goes to `ProtocolConfig.rent_collector`,
//! so the caller earns nothing and a crank can be neither paid nor
//! redirected. Reclaim ships off (`close_delay_secs == 0`, plan R5).
//!
//! `close_claim_filing` takes no `notice_ref_hash` argument: the filing's
//! seeds use its stored hash, so about ten filing closes of one guarantee fit
//! in one legacy transaction (audit #4 L-3).

use anchor_lang::{prelude::*, Discriminator};

use crate::{
    constants::*,
    errors::MutavError,
    events::{ClaimFilingFinalized, GuaranteeFinalized, RentWithdrawn},
    hashing::{filing_hash, fold_history, state_hash, FILING_RECORD_LEN, GUARANTEE_RECORD_LEN},
    instructions::operator::{adjust_cover::bump_mutation_seq, guarantee_state},
    state::{
        AgencyBook, ClaimFiling, ExternalSlot, Guarantee, IncomeReceipt, OperatorKey, Product,
        ProtocolConfig, ReserveConfig, VaultState,
    },
};

/// The shared reclaim gate RG (plan §3.5) minus the rent collector, which
/// each context checks on `protocol` (set, `RentCollectorNotSet`, before the
/// writable `rent_collector` account is checked): reclaim on, guarantee
/// `CLOSED` for longer than `close_delay_secs`. Returns `closed_at +
/// close_delay`.
fn reclaim_gate(r: &ReserveConfig, g: &Guarantee, now: i64) -> Result<i64> {
    require!(
        r.close_delay_secs != 0 && r.disabled_ops & DISABLED_OP_RECLAIM == 0,
        MutavError::ReclaimDisabled
    );
    require!(g.status == GUARANTEE_CLOSED, MutavError::GuaranteeNotClosed);
    let delay_end = (g.closed_at as i64)
        .checked_add(r.close_delay_secs)
        .ok_or(MutavError::MathOverflow)?;
    require!(now > delay_end, MutavError::CloseDelayNotElapsed);
    Ok(delay_end)
}

/// Folds `account`'s final hash into the reserve's closed-history root.
fn fold(state: &mut VaultState, account: &Pubkey, final_state_hash: &[u8; 32]) -> Result<()> {
    state.closed_history_root = fold_history(&state.closed_history_root, account, final_state_hash);
    state.closed_history_count = state
        .closed_history_count
        .checked_add(1)
        .ok_or(MutavError::MathOverflow)?;
    bump_mutation_seq(state)
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct CloseClaimFiling<'info> {
    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.rent_collector != Pubkey::default() @ MutavError::RentCollectorNotSet,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        has_one = protocol,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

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
        mut,
        close = rent_collector,
        seeds = [
            FILING_SEED,
            reserve_config.key().as_ref(),
            agency_key.as_ref(),
            &agency_seq.to_le_bytes(),
            claim_filing.notice_ref_hash.as_ref(),
        ],
        bump = claim_filing.bump,
        has_one = guarantee,
        constraint = claim_filing.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub claim_filing: Box<Account<'info, ClaimFiling>>,

    /// CHECK: `ProtocolConfig.rent_collector`; only receives lamports.
    #[account(mut, address = protocol.rent_collector)]
    pub rent_collector: UncheckedAccount<'info>,
}

pub fn handle_close_claim_filing(
    ctx: Context<CloseClaimFiling>,
    agency_key: [u8; 16],
    agency_seq: u32,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let r = &ctx.accounts.reserve_config;
    let delay_end = reclaim_gate(r, &ctx.accounts.guarantee, now)?;
    let x = &ctx.accounts.claim_filing;
    let closable = match x.status {
        CLAIM_SETTLED | CLAIM_WITHDRAWN => true,
        CLAIM_PAID => {
            now > delay_end
                .checked_add(r.settle_grace_secs)
                .ok_or(MutavError::MathOverflow)?
        }
        _ => false,
    };
    require!(closable, MutavError::FilingNotClosable);

    let reserve = r.key();
    let notice_ref_hash = x.notice_ref_hash;
    let mut record = [0u8; FILING_RECORD_LEN];
    x.serialize(&mut record.as_mut_slice())?;
    let final_state_hash =
        filing_hash(&reserve, &agency_key, agency_seq, &notice_ref_hash, &record);

    let g = &mut ctx.accounts.guarantee;
    g.live_filings = g
        .live_filings
        .checked_sub(1)
        .ok_or(MutavError::MathOverflow)?;
    let state = &mut ctx.accounts.state;
    fold(state, &x.key(), &final_state_hash)?;

    emit_event!(
        ctx,
        ClaimFilingFinalized {
            reserve,
            agency_key,
            agency_seq,
            notice_ref_hash,
            record,
            final_state_hash,
            closed_history_root: state.closed_history_root,
            closed_history_count: state.closed_history_count,
        }
    );
    emit_event!(
        ctx,
        guarantee_state(
            reserve,
            agency_key,
            agency_seq,
            &ctx.accounts.guarantee,
            &ctx.accounts.book,
            ctx.accounts.state.mutation_seq,
        )?
    );
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(agency_key: [u8; 16], agency_seq: u32)]
pub struct CloseGuaranteeAccount<'info> {
    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.rent_collector != Pubkey::default() @ MutavError::RentCollectorNotSet,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    #[account(
        seeds = [SEGMENT_SEED, &reserve_config.reserve_index.to_le_bytes()],
        bump = reserve_config.bump,
        has_one = protocol,
        constraint = reserve_config.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub reserve_config: Box<Account<'info, ReserveConfig>>,

    #[account(
        mut,
        seeds = [STATE_SEED, reserve_config.key().as_ref()],
        bump = state.bump,
        constraint = state.is_supported() @ MutavError::UnsupportedVersion,
    )]
    pub state: Box<Account<'info, VaultState>>,

    #[account(
        mut,
        close = rent_collector,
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

    /// CHECK: `ProtocolConfig.rent_collector`; only receives lamports.
    #[account(mut, address = protocol.rent_collector)]
    pub rent_collector: UncheckedAccount<'info>,
}

pub fn handle_close_guarantee_account(
    ctx: Context<CloseGuaranteeAccount>,
    agency_key: [u8; 16],
    agency_seq: u32,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let g = &ctx.accounts.guarantee;
    reclaim_gate(&ctx.accounts.reserve_config, g, now)?;
    require!(g.live_filings == 0, MutavError::LiveFilings);
    require!(
        g.flags & G_FLAG_PENDING_ADJ == 0,
        MutavError::AdjustmentPending
    );
    // Extension accounts do not exist in v1; one would have to close first.
    require!(g.extensions == 0, MutavError::InvalidParameter);

    let reserve = ctx.accounts.reserve_config.key();
    let mut record = [0u8; GUARANTEE_RECORD_LEN];
    g.serialize(&mut record.as_mut_slice())?;
    let final_state_hash = state_hash(&reserve, &agency_key, agency_seq, &record);
    let state = &mut ctx.accounts.state;
    fold(state, &g.key(), &final_state_hash)?;

    emit_event!(
        ctx,
        GuaranteeFinalized {
            reserve,
            agency_key,
            agency_seq,
            record,
            final_state_hash,
            closed_history_root: state.closed_history_root,
            closed_history_count: state.closed_history_count,
        }
    );
    Ok(())
}

/// Accounts whose excess rent belongs to the protocol. Requests and
/// `PendingAdjustment` are not here: their rent belongs to their payer.
const EXCESS_RENT_DISCRIMINATORS: [&[u8]; 10] = [
    ProtocolConfig::DISCRIMINATOR,
    ReserveConfig::DISCRIMINATOR,
    VaultState::DISCRIMINATOR,
    Product::DISCRIMINATOR,
    AgencyBook::DISCRIMINATOR,
    IncomeReceipt::DISCRIMINATOR,
    Guarantee::DISCRIMINATOR,
    ClaimFiling::DISCRIMINATOR,
    ExternalSlot::DISCRIMINATOR,
    OperatorKey::DISCRIMINATOR,
];

#[event_cpi]
#[derive(Accounts)]
pub struct WithdrawExcessRent<'info> {
    #[account(
        seeds = [PROTOCOL_SEED],
        bump = protocol.bump,
        constraint = protocol.is_supported() @ MutavError::UnsupportedVersion,
        constraint = protocol.rent_collector != Pubkey::default() @ MutavError::RentCollectorNotSet,
    )]
    pub protocol: Box<Account<'info, ProtocolConfig>>,

    /// CHECK: `ProtocolConfig.rent_collector`; only receives lamports.
    #[account(mut, address = protocol.rent_collector)]
    pub rent_collector: UncheckedAccount<'info>,

    /// CHECK: owner and discriminator checked in the handler.
    #[account(mut, owner = crate::ID @ MutavError::InvalidParameter)]
    pub target: UncheckedAccount<'info>,
}

pub fn handle_withdraw_excess_rent(ctx: Context<WithdrawExcessRent>) -> Result<()> {
    let target = ctx.accounts.target.to_account_info();
    let len = target.data_len();
    {
        let data = target.try_borrow_data()?;
        require!(
            len >= 8 && EXCESS_RENT_DISCRIMINATORS.contains(&&data[..8]),
            MutavError::InvalidParameter
        );
    }
    let excess = target
        .lamports()
        .checked_sub(Rent::get()?.minimum_balance(len))
        .filter(|e| *e > 0)
        .ok_or(MutavError::InvalidParameter)?;
    target.sub_lamports(excess)?;
    ctx.accounts.rent_collector.add_lamports(excess)?;
    // Not sequenced: the target may be the `ProtocolConfig` itself, which
    // cannot also be passed writable as the log (ADR 0036 decision 14a).
    crate::events::emit_event(
        &ctx.accounts.event_authority,
        &RentWithdrawn {
            account: target.key(),
            amount: excess,
        },
    )?;
    Ok(())
}
