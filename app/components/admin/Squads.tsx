"use client";

/**
 * The Squads v4 multisig behind the Reserve Admin: its status, time lock,
 * every live proposal and the last finished ones, each decoded with every
 * argument open and red flags marked (A3, A-R3-3, NEW-R3-2). Read-only on
 * every cluster: members create, approve, reject, cancel and execute in the
 * Squads app, after `bun run verify-proposal` prints MATCH (NEW-R3-1;
 * founder decisions 2026-10-29 and 2026-12-06, #152).
 */
import { useEffect, useState } from "react";
import { ReadError } from "@/components/Section";
import { Explorer } from "@/components/Explorer";
import { Mono } from "@/components/Mono";
import { StatusBadge } from "@/components/StatusBadge";
import { Note } from "@/components/demo/shared";
import { CLUSTER } from "@/lib/client/env";
import type { Cluster } from "@/lib/cluster";
import { squadsApproval, VERIFY_BEFORE_APPROVING, VERIFY_PROPOSAL_DOC_URL } from "@/lib/squads-link";
import { fmtDuration, fmtTime } from "@/lib/format";
import { EMPTY_VAULT_TRANSACTION, SQUADS_CONFIG_CHANGE, squadsPermissions, UNKNOWN_TRANSACTION_ACCOUNT, type DecodedInstruction } from "@/lib/proposal-decode";

export type ProposalView = {
  index: bigint;
  transaction: string;
  proposal: string;
  status: string;
  statusAt: bigint | null;
  approvals: string[];
  rejections: string[];
  cancellations: string[];
  stale: boolean;
  executable: boolean;
  executableAt: bigint | null;
  instructions: string[];
  /** Every instruction decoded: arguments, checks against the chain now, red flags. */
  decoded: DecodedInstruction[];
  /** Program ids of foreign (non-MUTAV, non-Compute Budget) instructions. */
  foreign: string[];
};
export type SquadsResp =
  | { configured: false; admin: string; cluster: string }
  | {
      configured: true;
      adminIsVault: boolean;
      now: bigint;
      multisig: { address: string; vault: string; threshold: number; timeLock: number; members: { key: string; permissions: number }[]; transactionIndex: bigint; proposals: ProposalView[] };
    };

function useNow(serverNow: bigint | null) {
  const [offset] = useState(() => (serverNow === null ? 0n : serverNow - BigInt(Math.floor(Date.now() / 1000))));
  const [now, setNow] = useState(() => BigInt(Math.floor(Date.now() / 1000)) + offset);
  useEffect(() => {
    const t = setInterval(() => setNow(BigInt(Math.floor(Date.now() / 1000)) + offset), 1000);
    return () => clearInterval(t);
  }, [offset]);
  return now;
}

const isConfigChange = (p: ProposalView) => p.decoded.some((d) => d.name === SQUADS_CONFIG_CHANGE);
/** The transaction account itself is a red flag: unknown, or a vault transaction with no instruction. */
const isUnreadable = (p: ProposalView) => p.decoded.some((d) => d.name === UNKNOWN_TRANSACTION_ACCOUNT || d.name === EMPTY_VAULT_TRANSACTION);
const flagLabel = (p: ProposalView) => (isConfigChange(p) ? "SQUADS CONFIG CHANGE" : isUnreadable(p) ? "UNREADABLE PROPOSAL" : "FOREIGN INSTRUCTION");

function DetailList({ items, warn = false }: { items: DecodedInstruction["details"]; warn?: boolean }) {
  return (
    <ul className="font-mono" style={{ margin: "2px 0 0", paddingLeft: 14, fontSize: 11, color: warn ? "var(--color-error)" : "var(--color-text-2)", listStyle: "square", overflowWrap: "anywhere" }}>
      {items.map((x, j) => (
        <li key={j}>
          {x.label}: {x.value}
        </li>
      ))}
    </ul>
  );
}

/** What the vault transaction will do: each instruction, its decoded arguments and red flags (A3). */
function ProposalInstructions({ p }: { p: ProposalView }) {
  if (p.decoded.length === 0) return <Mono style={{ fontSize: 12 }}>{p.instructions.join(", ") || "—"}</Mono>;
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      {p.foreign.length > 0 && <StatusBadge bordered color="var(--color-error)" label={flagLabel(p)} />}
      <ol aria-label={`instructions in proposal ${p.index}`} style={{ margin: 0, paddingLeft: 16, display: "flex", flexDirection: "column", gap: 4 }}>
        {p.decoded.map((d, k) => (
          <li key={k}>
            {d.program === "foreign" ? (
              <Mono style={{ fontSize: 12, color: "var(--color-error)" }}>{d.name} · program {d.programId}</Mono>
            ) : (
              <Mono style={{ fontSize: 12 }}>{d.name}</Mono>
            )}
            {/* Every argument stays open; red flags first (A-R3-3). */}
            {d.details.some((x) => x.warn) && <DetailList items={d.details.filter((x) => x.warn)} warn />}
            {d.details.some((x) => !x.warn) && <DetailList items={d.details.filter((x) => !x.warn)} />}
          </li>
        ))}
      </ol>
    </div>
  );
}

const statusText = (p: ProposalView, left: bigint | null) =>
  p.status === "Approved" ? (left !== null && left <= 0n ? "Executable" : "Approved · time lock") : p.stale && (p.status === "Active" || p.status === "Draft") ? `${p.status} · stale` : p.status;

/** Where and how members approve: the Squads app, after `bun run verify-proposal`. */
function ApproveElsewhere({ p, multisig, cluster }: { p: ProposalView; multisig: string; cluster: Cluster }) {
  const link = squadsApproval(cluster, multisig, p.index);
  const open = p.status === "Active" || p.status === "Approved" || p.status === "Draft";
  if (!link || !open) return <Mono dim>—</Mono>;
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
      <a href={link.href} target="_blank" rel="noopener noreferrer" className="font-mono ext-link" style={{ fontSize: 12 }}>
        {link.label} ↗
      </a>
      <Mono style={{ fontSize: 11, color: "var(--color-text-3)" }}>{link.steps}</Mono>
      <Mono style={{ fontSize: 11, color: "var(--color-error)" }}>{VERIFY_BEFORE_APPROVING}</Mono>
      <a href={VERIFY_PROPOSAL_DOC_URL} target="_blank" rel="noopener noreferrer" className="font-mono ext-link" style={{ fontSize: 11 }}>
        How to verify a proposal ↗
      </a>
    </div>
  );
}

function ProposalRow({ p, threshold, now, multisig, cluster }: { p: ProposalView; threshold: number; now: bigint; multisig: string; cluster: Cluster }) {
  const left = p.executableAt !== null ? p.executableAt - now : null;
  const status = statusText(p, left);
  return (
    <tr>
      <td className="num"><Mono>#{p.index.toString()}</Mono></td>
      <td style={{ whiteSpace: "normal" }}>
        <ProposalInstructions p={p} />
      </td>
      <td><Mono style={{ color: status === "Executed" ? "var(--color-success)" : status === "Executable" ? "var(--color-accent)" : "var(--color-text-2)" }}>{status}</Mono></td>
      <td className="num">
        <Mono>{p.approvals.length}/{threshold}</Mono>
        {p.rejections.length > 0 && <Mono dim> · {p.rejections.length} rejected</Mono>}
        {p.cancellations.length > 0 && <Mono dim> · {p.cancellations.length} to cancel</Mono>}
      </td>
      <td><Mono dim>{left === null ? "—" : left > 0n ? `${fmtDuration(left)} left` : `since ${fmtTime(p.executableAt!)}`}</Mono></td>
      <td style={{ whiteSpace: "normal" }}>
        {isUnreadable(p) && (
          <Mono style={{ display: "block", marginBottom: 6, fontSize: 11, color: "var(--color-error)" }}>
            Unreadable proposal: its transaction account could not be read as a vault transaction with instructions. Do not approve it.
          </Mono>
        )}
        {p.foreign.length > 0 && !isConfigChange(p) && !isUnreadable(p) && (
          <Mono style={{ display: "block", marginBottom: 6, fontSize: 11, color: "var(--color-error)" }}>
            Foreign instruction ({p.foreign.join(", ")}): the vault would sign it. Approve only if you know what it does.
          </Mono>
        )}
        {isConfigChange(p) && (
          <Mono style={{ display: "block", marginBottom: 6, fontSize: 11, color: "var(--color-error)" }}>
            Squads config change: it changes the multisig itself. Every action and argument is listed in red.
          </Mono>
        )}
        <ApproveElsewhere p={p} multisig={multisig} cluster={cluster} />
      </td>
      <td><Explorer value={p.proposal} /></td>
    </tr>
  );
}

export function SquadsPanel({ sq, error, cluster = CLUSTER }: { sq: SquadsResp | null; error: Error | null; cluster?: Cluster }) {
  const now = useNow(sq && sq.configured ? sq.now : null);
  if (error && !sq) return <ReadError error={error} />;
  if (!sq) return <Note>Reading the multisig…</Note>;
  if (!sq.configured) {
    return (
      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <StatusBadge bordered color="var(--color-copper)" label="NO SQUADS MULTISIG CONFIGURED" />
        <Note>
          SQUADS_MULTISIG is not set, so no proposal can be exported. Set it to the multisig whose vault is VaultConfig.admin (<Explorer value={sq.admin} />).
        </Note>
      </div>
    );
  }
  const ms = sq.multisig;
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      <div style={{ display: "flex", gap: 10, flexWrap: "wrap", alignItems: "center" }}>
        <StatusBadge bordered color={sq.adminIsVault ? "var(--color-success)" : "var(--color-error)"} label={sq.adminIsVault ? "ADMIN = SQUADS VAULT" : "ADMIN IS NOT THIS VAULT"} />
        <Mono style={{ fontSize: 12, color: "var(--color-text-2)" }}>
          threshold {ms.threshold} of {ms.members.length} · time lock {fmtDuration(BigInt(ms.timeLock))} · multisig <Explorer value={ms.address} /> · vault <Explorer value={ms.vault} />
        </Mono>
      </div>
      <Mono style={{ fontSize: 11, color: "var(--color-text-3)", overflowWrap: "anywhere" }}>
        members: {ms.members.map((m) => `${m.key} (${squadsPermissions(m.permissions)})`).join(" · ") || "none"}
      </Mono>
      <Note>
        Read-only: this page never asks a wallet to sign a proposal. Members create a proposal by importing its export into the Squads app, then approve, reject, cancel and execute there. {VERIFY_BEFORE_APPROVING}{" "}
        <a href={VERIFY_PROPOSAL_DOC_URL} target="_blank" rel="noopener noreferrer" className="ext-link">How to verify a proposal</a>. Before executing a set_config, confirm its diff still holds: a field another proposal changed since would be overwritten.
      </Note>
      {ms.proposals.length === 0 ? (
        <Note>No live proposal, and none finished recently.</Note>
      ) : (
        <div className="table-wrap">
          <table className="data-table" aria-label="Squads proposals">
            <thead>
              <tr>
                <th className="num">#</th>
                <th>Instructions</th>
                <th>Status</th>
                <th className="num">Approvals</th>
                <th>Time lock</th>
                <th>Approve in Squads</th>
                <th>Proposal</th>
              </tr>
            </thead>
            <tbody>
              {ms.proposals.map((p) => (
                <ProposalRow key={p.index.toString()} p={p} threshold={ms.threshold} now={now} multisig={ms.address} cluster={cluster} />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

