"use client";

/**
 * Building blocks shared by the /admin sections: proposal-export cards,
 * tables, sub-area headings. /admin is read-only: nothing here asks a wallet
 * to sign for the admin (#152; founder decision 2026-12-06): `WalletSign`
 * signs role-key and permissionless actions, and admin ones on localnet only.
 */
import { createContext, useContext, useState, type ReactNode } from "react";
import { pendingSetConfigText } from "@/lib/config-diff";
import { RoleTag } from "@/components/RoleTag";
import { StatusBadge } from "@/components/StatusBadge";
import { Button } from "@/components/ui/button";
import { Note } from "@/components/demo/shared";
import { postJson } from "@/lib/client/api";
import { CREATE_PREVIEW_RULE, VERIFY_COMMAND, VERIFY_PROPOSAL_DOC_URL } from "@/lib/squads-link";
import { ixLabel, type AdminTx, type TxKind, type TxRequest } from "@/lib/tx-kinds";
import { WalletSign } from "@/components/admin/WalletSign";

/** How admin actions are sent: exported for the Squads app, or (localnet only, admin a plain key) signed directly. */
export type Mode = { via: "squads" | "direct"; label: string } | null;

/** What POST /api/squads returns: the vault transaction to import into the Squads app and a draft intent. */
export type SquadsExport = { vaultTransaction: string; index: bigint; intent: { cluster: string; multisig: string; index: number } & Record<string, unknown> };

/** The `verify-proposal` command for an exported proposal, with the intent path the docs prescribe. */
export function verifyCommand(e: SquadsExport): string {
  const { cluster, multisig, index } = e.intent;
  return `${VERIFY_COMMAND} --cluster ${cluster} --rpc <your RPC URL> --multisig ${multisig} --index ${index} --intent governance/intents/${cluster}/${multisig.slice(0, 8)}/${index}.json`;
}

function Copyable({ label, value, rows }: { label: string; value: string; rows: number }) {
  const [copied, setCopied] = useState(false);
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
        <span className="font-mono" style={{ fontSize: 11, letterSpacing: "0.06em", textTransform: "uppercase", color: "var(--color-text-3)" }}>{label}</span>
        <Button size="sm" variant="outline" onClick={() => void navigator.clipboard.writeText(value).then(() => setCopied(true))}>{copied ? "Copied" : "Copy"}</Button>
      </div>
      <textarea readOnly aria-label={label} value={value} rows={rows} className="font-mono" style={{ fontSize: 11, width: "100%", resize: "vertical", border: "1px solid var(--color-border)", background: "transparent", color: "var(--color-text-2)", padding: 8 }} />
    </div>
  );
}

/** An exported proposal: what to import into the Squads app, the draft intent and the check to run. */
export function ExportView({ e }: { e: SquadsExport }) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10, marginTop: 8 }}>
      <Note>
        Proposal #{e.index.toString()} if nobody creates another first. 1. Commit the intent below to{" "}
        <span className="font-mono">governance/intents/{e.intent.cluster}/{e.intent.multisig.slice(0, 8)}/{e.intent.index}.json</span> and merge it in a reviewed PR. 2. One member imports the
        vault transaction into the Squads app and creates the proposal, without approving it: {CREATE_PREVIEW_RULE} 3. Every member runs the command below on their own machine and approves in the Squads app only on MATCH.{" "}
        <a href={VERIFY_PROPOSAL_DOC_URL} target="_blank" rel="noopener noreferrer" className="ext-link">How to verify a proposal</a>
      </Note>
      <Copyable label="Vault transaction message (base58, legacy, for Squads TX Builder)" value={e.vaultTransaction} rows={3} />
      <Copyable label="Intent (draft for verify-proposal)" value={JSON.stringify(e.intent, null, 2)} rows={10} />
      <Copyable label="Check before approving" value={verifyCommand(e)} rows={2} />
    </div>
  );
}

/** Export one admin action for the Squads app; no wallet, no signature. */
function ExportButton({ label, ix, request }: { label: string; ix: string; request: AdminTx | TxRequest | null | (() => Promise<AdminTx | null>) }) {
  const [out, setOut] = useState<SquadsExport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    setError(null);
    setOut(null);
    try {
      const req = typeof request === "function" ? await request() : request;
      if (req) setOut(await postJson<SquadsExport>("/api/squads", { request: req }));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div>
      <Button disabled={busy || request === null} onClick={() => void run()}>
        {label} <span className="font-mono" style={{ fontSize: 11, opacity: 0.7 }}>{ix}</span>
      </Button>
      {error && <Note tone="error">{error}</Note>}
      {out && <ExportView e={out} />}
    </div>
  );
}

/**
 * The index of a live Squads proposal that already writes set_config, or null.
 * set_config writes every field, so a second proposal would undo the first.
 */
export const PendingSetConfig = createContext<bigint | null>(null);

/** One admin action: a Squads proposal export (the vault transaction to import into the Squads app), or direct signing on localnet. */
export function AdminAction({ title, children, mode, request, label, note }: { title: string; children?: ReactNode; mode: Mode; request: AdminTx | TxRequest | null | (() => Promise<AdminTx | null>); label: string; note?: ReactNode }) {
  const pending = useContext(PendingSetConfig);
  const blocked = pending !== null && mode?.via === "squads" && request !== null && typeof request !== "function" && (request.kind === "set_reserve_config" || request.kind === "set_protocol_config");
  return (
    <article style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <h3 style={{ fontSize: 15, margin: 0, display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap", justifyContent: "space-between" }}>
        {title} <RoleTag role="admin" />
      </h3>
      {note && <Note>{note}</Note>}
      {children}
      {blocked && <Note tone="warn">{pendingSetConfigText(pending!)}.</Note>}
      {mode?.via === "squads" ? (
        <ExportButton label={`Export for Squads: ${ixLabel(label)}`} ix={label} request={blocked ? null : request} />
      ) : mode?.via === "direct" ? (
        <WalletSign label={`Sign directly: ${ixLabel(label)}`} ix={label as TxKind} request={request} variant="outline" />
      ) : (
        <Note tone="warn">No Squads multisig is configured as the admin, so no proposal can be exported.</Note>
      )}
    </article>
  );
}

export function KV({ rows }: { rows: [ReactNode, ReactNode][] }) {
  return (
    <div className="table-wrap">
      <table className="data-table">
        <tbody>
          {rows.map(([k, v], i) => (
            <tr key={i}>
              <td className="font-body" style={{ fontSize: 13, width: "40%" }}>{k}</td>
              <td>{v}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** A config label with its meaning underneath, for fields whose name alone does not say what they do. */
export function Meaning({ label, children }: { label: ReactNode; children: ReactNode }) {
  return (
    <span style={{ display: "flex", flexDirection: "column", gap: 3 }}>
      {label}
      <span className="font-body" style={{ fontSize: 11, color: "var(--color-text-3)", lineHeight: 1.45 }}>{children}</span>
    </span>
  );
}

/** A sub-area inside an /admin section, with its own anchor. */
export function Sub({ id, title, badge, children }: { id: string; title: string; badge?: ReactNode; children: ReactNode }) {
  return (
    <div id={id} style={{ display: "flex", flexDirection: "column", gap: 14, paddingTop: 24, scrollMarginTop: 112 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
        <h3 style={{ fontSize: 17, margin: 0 }}>{title}</h3>
        {badge}
      </div>
      {children}
    </div>
  );
}

/** The one-line "what this is" under a section heading. */
export function WhatThis({ children }: { children: ReactNode }) {
  return <p className="font-body" style={{ fontSize: 14, color: "var(--color-text-2)", margin: 0, maxWidth: 860, lineHeight: 1.6 }}>{children}</p>;
}

/** A control's on-chain value, the bound the program enforces, and what it does. */
export function Facts({ now, bound, does }: { now: ReactNode; bound: ReactNode; does: ReactNode }) {
  const row = (k: string, v: ReactNode) => (
    <div style={{ display: "grid", gridTemplateColumns: "104px minmax(0, 1fr)", gap: 10, padding: "6px 0", borderTop: "1px solid var(--color-border)" }}>
      <dt className="font-mono" style={{ fontSize: 10, letterSpacing: "0.06em", textTransform: "uppercase", color: "var(--color-text-3)", paddingTop: 2 }}>{k}</dt>
      <dd style={{ margin: 0, minWidth: 0, overflowWrap: "anywhere" }}>{v}</dd>
    </div>
  );
  return (
    <dl style={{ margin: "4px 0 0", borderBottom: "1px solid var(--color-border)" }}>
      {row("On-chain now", now)}
      {row("Program bound", bound)}
      {row("What it does", <span className="font-body" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--color-text-2)" }}>{does}</span>)}
    </dl>
  );
}

export function DataTable({ label, head, children }: { label: string; head: string[]; children: ReactNode }) {
  return (
    <div className="table-wrap">
      <table className="data-table" aria-label={label}>
        <thead>
          <tr>{head.map((h) => <th key={h}>{h}</th>)}</tr>
        </thead>
        <tbody>{children}</tbody>
      </table>
    </div>
  );
}

/** A grid of action cards. */
export const Cards = ({ children }: { children: ReactNode }) => (
  // align-items start: a card keeps its own height instead of stretching to a taller neighbour.
  <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(min(360px, 100%), 1fr))", gap: 16, alignItems: "start" }}>{children}</div>
);

export const LIVE = <StatusBadge color="var(--color-success)" label="LIVE · ON-CHAIN" />;
export const PLANNED = <StatusBadge color="var(--color-text-3)" label="PLANNED · NOT IN THIS PROGRAM BINARY" />;

/** Nora, the BRS issuer: outside the program's roles. */
export function ExternalTag({ label = "Nora · external" }: { label?: string }) {
  return (
    <span className="font-mono" style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11, letterSpacing: "0.06em", textTransform: "uppercase", color: "var(--color-text)" }}>
      <span aria-hidden="true" style={{ width: 8, height: 8, border: "1px dashed var(--color-text-3)", display: "inline-block" }} />
      {label}
    </span>
  );
}

/** A pauser-key card (pauser key, a guardian or admin, no time lock): pause, revoke_operator. The connected wallet signs it (#152 follow-up, Julia 2026-12-10). */
export function PauserAction({ title, note, children }: { title: string; note: ReactNode; children?: ReactNode }) {
  return (
    <article style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <h3 style={{ fontSize: 15, margin: 0, display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap", justifyContent: "space-between" }}>
        {title} <RoleTag role="admin" prefix="pauser key, a guardian or" />
      </h3>
      <Note>{note}</Note>
      {children}
    </article>
  );
}

/** A permissionless crank shown on /admin (any connected wallet signs it, no proposal): advance_queue_head. */
export function CrankAction({ title, note, children }: { title: string; note: ReactNode; children?: ReactNode }) {
  return (
    <article style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <h3 style={{ fontSize: 15, margin: 0, display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap", justifyContent: "space-between" }}>
        {title} <RoleTag role="anyone" />
      </h3>
      <Note>{note}</Note>
      {children}
    </article>
  );
}
