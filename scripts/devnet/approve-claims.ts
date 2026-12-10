/**
 * The daily `approve_claim` batch (ADR 0021; Julia 2026-12-08: the 60-day
 * cooldown after a cover move stays, approvals go out once a day): every
 * claim that needs the admin's approval, packed `MAX_APPROVALS_PER_PROPOSAL`
 * to a Squads vault transaction, one unsigned proposal payload per batch.
 *
 *   bun scripts/devnet/approve-claims.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] \
 *     --claims <claims.json> --out <proposal> # writes <proposal>-1.json, <proposal>-2.json, …
 *
 * `claims.json`: `[{ "agencyKey": "<32 hex>", "agencySeq": 3, "filing": "<address>" }, …]`
 * (the filing does not store its seeds; the operator's ledger has them).
 * Each approval is re-read from the chain: the amount is the filing's
 * provision, the revision its revision. Signs nothing; members check each
 * proposal with `bun run verify-proposal`, which lists every approval.
 *
 * Size, not compute, sets the batch: four approvals bring the member's
 * create transaction to 1,161 of 1,232 bytes (tests/tests/compute.rs
 * `approve_claim_batch_capacity`). No address lookup table: verify-proposal
 * refuses a vault message that loads one.
 */
import { readFileSync } from 'node:fs';
import { address, createNoopSigner, type Address, type Instruction, type TransactionSigner } from '@solana/kit';
import {
  fetchGuarantee,
  fetchMaybeClaimFiling,
  fetchReserveConfig,
  filingPda,
  findReserveAddresses,
  getApproveClaimInstruction,
  guaranteePda,
  type ClaimFiling,
} from '../../clients/js/src';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import { MAX_APPROVALS_PER_PROPOSAL, SQUADS_APPROVE_BATCH_COMPUTE_UNIT_LIMIT } from './lib/compute';
import { loadConfig, type DeployConfig } from './lib/config';
import { toPayload, writePayload, type ProposalPayload } from './lib/proposal';
import { rpcFor } from './lib/rpc';
import { assertAdminIsVault } from './init';

/** Mirror of the program's `CLAIM_FILED`. */
const CLAIM_FILED = 0;
/** Mirror of the program's `COVER_ADJUST_CLAIM_COOLDOWN_SECS` (60 days, ADR 0032 rule 4b). */
export const COVER_ADJUST_CLAIM_COOLDOWN_SECS = 60 * 86_400;

export type ClaimRef = { agencyKey: string; agencySeq: number; filing: Address };
/** A claim to approve, with what the chain says about it. */
export type ApprovalInput = ClaimRef & { data: ClaimFiling; coverAdjustedAt: number };

const key16 = (hex: string) => {
  if (!/^[0-9a-f]{32}$/i.test(hex)) throw new Error(`agencyKey must be 32 hex characters, got "${hex}"`);
  return Uint8Array.from(Buffer.from(hex, 'hex'));
};

export function parseClaims(json: string): ClaimRef[] {
  const xs = JSON.parse(json);
  if (!Array.isArray(xs) || xs.length === 0) throw new Error('claims must be a non-empty array');
  return xs.map((x, i) => {
    if (!Number.isInteger(x?.agencySeq) || x.agencySeq < 0 || x.agencySeq > 0xffff_ffff) throw new Error(`claims[${i}].agencySeq must be a u32`);
    key16(x.agencyKey);
    return { agencyKey: String(x.agencyKey).toLowerCase(), agencySeq: x.agencySeq, filing: address(x.filing) };
  });
}

/**
 * One `approve_claim` per claim, in order: the filing must be the PDA of its
 * guarantee and notice, filed and unpaid, not already approved for its
 * provision, and need the approval (above `maxClaimPerCall`, or filed within
 * the cooldown after its cover moved). Throws on the first that does not.
 */
export async function composeApproveClaims(cfg: DeployConfig, admin: TransactionSigner, maxClaimPerCall: bigint, claims: ApprovalInput[]): Promise<Instruction[]> {
  const o = { programAddress: cfg.programId };
  const a = await findReserveAddresses(cfg.reserveIndex, o);
  const seen = new Set<string>();
  const out: Instruction[] = [];
  for (const c of claims) {
    if (seen.has(c.filing)) throw new Error(`filing ${c.filing} is listed twice`);
    seen.add(c.filing);
    const agencyKey = key16(c.agencyKey);
    const f = c.data;
    const guarantee = await guaranteePda(a.config, agencyKey, c.agencySeq, o);
    if (f.guarantee !== guarantee) throw new Error(`filing ${c.filing} belongs to guarantee ${f.guarantee}, not ${guarantee}`);
    const noticeRefHash = Uint8Array.from(f.noticeRefHash);
    if ((await filingPda({ reserveConfig: a.config, agencyKey, agencySeq: c.agencySeq, noticeRefHash }, o)) !== c.filing) {
      throw new Error(`${c.filing} is not the claim filing PDA of its guarantee and notice`);
    }
    if (f.status !== CLAIM_FILED) throw new Error(`filing ${c.filing}: only a filed, unpaid claim takes an approval`);
    if (f.approvedAmount === f.provision) throw new Error(`filing ${c.filing} is already approved for its provision`);
    const inCooldown = c.coverAdjustedAt !== 0 && f.filedAt < c.coverAdjustedAt + COVER_ADJUST_CLAIM_COOLDOWN_SECS;
    if (f.provision <= maxClaimPerCall && !inCooldown) throw new Error(`filing ${c.filing} is within the per-call cap and outside the cover cooldown: pay_claim pays it without an approval`);
    out.push(
      getApproveClaimInstruction(
        {
          admin,
          protocol: a.protocol,
          reserveConfig: a.config,
          state: a.state,
          guarantee,
          claimFiling: c.filing,
          eventAuthority: a.eventAuthority,
          program: cfg.programId,
          agencyKey,
          agencySeq: c.agencySeq,
          noticeRefHash,
          amount: f.provision,
          expectedRevision: f.revision,
        },
        o,
      ),
    );
  }
  return out;
}

/** The approvals in proposals of at most `MAX_APPROVALS_PER_PROPOSAL`. */
export function batchPayloads(cfg: DeployConfig, ixs: Instruction[]): ProposalPayload[] {
  const out: ProposalPayload[] = [];
  const n = Math.ceil(ixs.length / MAX_APPROVALS_PER_PROPOSAL);
  for (let i = 0; i < n; i++) {
    const chunk = ixs.slice(i * MAX_APPROVALS_PER_PROPOSAL, (i + 1) * MAX_APPROVALS_PER_PROPOSAL);
    out.push(
      toPayload(
        {
          title: `MUTAV: approve_claim ×${chunk.length} (batch ${i + 1} of ${n})`,
          cluster: cfg.cluster,
          multisig: cfg.squads.multisig,
          vaultIndex: cfg.squads.vaultIndex,
          vault: cfg.admin,
          executeComputeUnitLimit: SQUADS_APPROVE_BATCH_COMPUTE_UNIT_LIMIT,
        },
        chunk,
      ),
    );
  }
  return out;
}

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  await assertAdminIsVault(cfg);
  const rpc = rpcFor(guarded.url);
  const refs = parseClaims(readFileSync(req(args, 'claims'), 'utf8'));
  const o = { programAddress: cfg.programId };
  const reserve = await fetchReserveConfig(rpc, (await findReserveAddresses(cfg.reserveIndex, o)).config);
  const claims: ApprovalInput[] = [];
  for (const r of refs) {
    const f = await fetchMaybeClaimFiling(rpc, r.filing);
    if (!f.exists) throw new Error(`no claim filing at ${r.filing}`);
    const g = await fetchGuarantee(rpc, f.data.guarantee);
    claims.push({ ...r, data: f.data, coverAdjustedAt: g.data.coverAdjustedAt });
  }
  const ixs = await composeApproveClaims(cfg, createNoopSigner(cfg.admin), reserve.data.caps.maxClaimPerCall, claims);
  const out = req(args, 'out').replace(/\.json$/, '');
  batchPayloads(cfg, ixs).forEach((p, i) => writePayload(`${out}-${i + 1}.json`, p));
}

if (import.meta.main) await main(parseArgs());
