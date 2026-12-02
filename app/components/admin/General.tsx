"use client";

/**
 * /admin "General controls": the cross-cutting settings. The emergency strip
 * (pause, revoke_operator, clear_fulfil_halt), roles and the Squads multisig
 * (explained once), coverage ratio and reserve limits, the allowlist and the
 * accounts. Per-flow settings live in Money in & out; asset settings in
 * Allocation.
 */
import { useState, type ReactNode } from "react";
import { address as toAddress } from "@solana/kit";
import { MIN_COVERAGE_RATIO_BPS } from "@mutav-finance/mutav-protocol-solana";
import { usePoll } from "@/lib/client/use-poll";
import type { InvestorView } from "@/lib/server/investor";
import { Section } from "@/components/Section";
import { Explorer } from "@/components/Explorer";
import { Mono } from "@/components/Mono";
import { RoleLine, RoleTag } from "@/components/RoleTag";
import { Action, Grid, Note, TextField, useLive } from "@/components/demo/shared";
import { AdminAction, Cards, Facts, KV, Meaning, PauserAction, Sub, WhatThis, type Mode } from "@/components/admin/shared";
import { ConfigCard, brsField, bpsField } from "@/components/admin/ConfigCard";
import { StatusBadge } from "@/components/StatusBadge";
import { UNSET_ADDRESS } from "@/lib/reserve-assets";
import { SquadsPanel, type SquadsResp } from "@/components/admin/Squads";
import { IN_APP_APPROVAL } from "@/lib/flags";
import { VERIFY_COMMAND, VERIFY_PROPOSAL_DOC } from "@/lib/squads-link";
import { rolesError } from "@/lib/admin";
import { fmtBrs, fmtPct, fmtTime } from "@/lib/format";
import { ixLabel } from "@/lib/tx-kinds";
import { useWallet } from "@/components/WalletProvider";
import { ACCOUNT_ROLES } from "@/lib/roles";
import { operatorDay } from "@/lib/operator";
import { paymentsAlerts } from "@/lib/view";
import { bytesToHex } from "@/lib/serde";

const m = (x: ReactNode) => <Mono style={{ fontSize: 12 }}>{x}</Mono>;

function RoleKey({ label, a }: { label: string; a: (typeof ACCOUNT_ROLES)[keyof typeof ACCOUNT_ROLES] }) {
  return (
    <span style={{ display: "flex", flexDirection: "column", gap: 4 }}>
      {label}
      {a.role && <RoleTag role={a.role} suffix={<span style={{ color: "var(--color-text-3)", textTransform: "none", letterSpacing: 0 }}>· {a.note}</span>} />}
    </span>
  );
}

// ── Emergency ───────────────────────────────────────────────────────────────

/** The reserve's stop switches: state now, and who can flip each one (verified against the signer constraints). */
function Emergency({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const paused = reserve.config.paused;
  const halted = reserve.state.fulfilHalted;
  const revoked = reserve.config.operator === UNSET_ADDRESS;
  const flag = (bad: boolean, on: string, off: string) => <StatusBadge bordered color={bad ? "var(--color-error)" : "var(--color-success)"} label={bad ? on : off} />;
  return (
    <div id="general-emergency" role="region" aria-label="Emergency" style={{ border: "1px solid var(--color-error)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 12, marginTop: 20, scrollMarginTop: 112 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
        <h3 style={{ fontSize: 17, margin: 0 }}>Emergency</h3>
        {flag(paused, "PAUSED", "NOT PAUSED")}
        {flag(halted, "QUEUE FILLS HALTED", "QUEUE FILLS OPEN")}
        {flag(revoked, "OPERATOR REVOKED", "OPERATOR ACTIVE")}
      </div>
      <p className="font-body" style={{ fontSize: 13, color: "var(--color-text-2)", margin: 0, lineHeight: 1.6 }}>
        <RoleTag role="admin" prefix="pauser key or" /> can <Mono>pause</Mono> and <Mono>revoke_operator</Mono> at once, signing directly, without the multisig or its time lock.{" "}
        <RoleTag role="admin" /> alone can <Mono>unpause</Mono> and <Mono>clear_fulfil_halt</Mono>, through a Squads proposal. Claim payments are never paused.
      </p>
      <Cards>
        <PauserAction title="Pause" note="Stops capital flows and new guarantees. Fees, income sweeps and claim payments stay open.">
          <Action label={ixLabel("pause")} ix="pause" request={{ kind: "pause" }} variant="destructive-outline" disabled={paused} />
        </PauserAction>
        <AdminAction title="Unpause" label="unpause" mode={mode} request={paused ? { kind: "unpause" } : null} note={paused ? "Reopens what pause stopped." : "The reserve is not paused."} />
        <PauserAction title="Revoke operator" note={revoked ? "The operator role is already revoked: propose a new key below; it accepts with accept_role." : "Clears the operator key if it is compromised: every operator instruction fails until a key the admin proposes accepts the role."}>
          <Action label={ixLabel("revoke_operator")} ix="revoke_operator" request={{ kind: "revoke_operator" }} variant="destructive-outline" disabled={revoked} />
        </PauserAction>
        <VetoAdjustment />
        <AdminAction title="Reopen queue fills" label="clear_fulfil_halt" mode={mode} request={halted ? { kind: "clear_fulfil_halt" } : null} note={halted ? "The share-price guard halted both queues. Reopening resets the share-price baseline (ADR 0015)." : "Queue fills are open."} />
        <ConfigCard
          title="Share-price guard"
          mode={mode}
          fields={[bpsField("maxNavMoveBps", "Max share-price move per refresh (bps)", reserve.config.caps.maxNavMoveBps, 10_000)]}
          build={(v) => ({ kind: "set_config", maxNavMoveBps: v.maxNavMoveBps as number })}
          bound="0–10000 bps"
          does="If the share price moves more than this in one refresh (net of fees and swept income), refresh sets fulfil_halted and both capital queues stop until clear_fulfil_halt. Lower it for the real pilot; the devnet example uses 100%."
        />
      </Cards>
    </div>
  );
}

/**
 * The veto of a pending cover adjustment (ADR 0032; audit #3 NEW-R3-6,
 * A-R3-11): the pauser or a guardian signs `cancel_cover_adjustment`
 * directly. The admin multisig is not on the list (ADR 0020).
 */
function VetoAdjustment() {
  const [id, setId] = useState("");
  const ok = /^[0-9a-fA-F]{64}$/.test(id.trim());
  return (
    <article style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <h3 style={{ fontSize: 15, margin: 0 }}>Veto a cover adjustment</h3>
      <Note>
        The pauser key or a guardian (the operator too) cancels a pending <Mono>adjust_cover</Mono> before its 48-hour delay ends. The governance watch lists each pending one with its id. Runbook: docs/security/incident-response.md, &quot;Veto a cover adjustment&quot;.
      </Note>
      <TextField id="adm-veto-id" label="Guarantee id (64 hex)" value={id} onChange={setId} />
      <Action label={ixLabel("cancel_cover_adjustment")} ix="cancel_cover_adjustment" request={ok ? { kind: "cancel_cover_adjustment", id: id.trim() } : null} variant="destructive-outline" disabled={!ok} />
    </article>
  );
}

// ── Watch ───────────────────────────────────────────────────────────────────

/**
 * Early detection: what the operator key did in the last 24 hours, read from
 * the accounts, and red flags on the payments account every claim payment
 * lands in. The pauser key acts on either at once (pause, revoke_operator).
 */
function Watch() {
  const { reserve, ledger } = useLive();
  const day = operatorDay(ledger, reserve.now);
  const alerts = paymentsAlerts(reserve.payments, reserve.config);
  const p = reserve.payments;
  return (
    <Sub id="general-watch" title="Watch · last 24 hours">
      <div className="grid-2">
        <KV
          rows={[
            [<Meaning key="r" label="Guarantees registered">register_guarantee by the operator key</Meaning>, m(`${day.registered.count} · ${fmtBrs(day.registered.cover)} cover`)],
            [<Meaning key="c" label="Guarantees closed">close_guarantee</Meaning>, m(String(day.closed.count))],
            [<Meaning key="f" label="Claims filed">file_claim (provisions)</Meaning>, m(`${day.filed.count} · ${fmtBrs(day.filed.amount)}`)],
            [<Meaning key="p" label="Claims paid">pay_claim, bounded by the claim caps</Meaning>, m(`${day.paid.count} · ${fmtBrs(day.paid.amount)} of ${fmtBrs(reserve.config.caps.maxClaimPerPeriod)} per 31 days`)],
            [<Meaning key="g" label="Guarantee fees booked">contribute_fees</Meaning>, m(`${day.fees.count} · ${fmtBrs(day.fees.amount)}`)],
          ]}
        />
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          <StatusBadge bordered color={alerts.length ? "var(--color-error)" : "var(--color-success)"} label={alerts.length ? "PAYMENTS ACCOUNT · CHECK" : "PAYMENTS ACCOUNT · OK"} />
          {alerts.map((a) => <Note key={a} tone="error">The payments account: {a}.</Note>)}
          {p?.exists && (
            <Mono style={{ fontSize: 11, color: "var(--color-text-3)", wordBreak: "break-all" }}>
              owner {p.owner}{p.expectedOwner ? " (checked against PAYMENTS_OWNER)" : " · set PAYMENTS_OWNER on the server to alert when it changes"}
            </Mono>
          )}
          <Note>Read from the accounts&apos; own timestamps on every refresh. A burst of registrations or payments, or a red flag here, is the cue to pause or revoke the operator above.</Note>
        </div>
      </div>
    </Sub>
  );
}

// ── Roles & multisig ────────────────────────────────────────────────────────

function RolesTable() {
  const { reserve } = useLive();
  const c = reserve.config;
  return (
    <KV
      rows={[
        [<RoleKey key="a" label="Admin (Squads vault)" a={ACCOUNT_ROLES.admin} />, <Explorer key="a" value={c.admin} full />],
        [<RoleKey key="o" label="Operator" a={ACCOUNT_ROLES.operator} />, c.operator === UNSET_ADDRESS ? m("revoked") : <Explorer key="o" value={c.operator} full />],
        [<RoleKey key="p" label="Pauser" a={ACCOUNT_ROLES.pauser} />, <Explorer key="p" value={c.pauser} full />],
        [<RoleKey key="c" label="MUTAV capital wallet" a={ACCOUNT_ROLES.capital} />, <Explorer key="c" value={c.mutavCapitalWallet} full />],
      ]}
    />
  );
}

// ── Coverage & reserve limits ───────────────────────────────────────────────

function CoverageControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const c = reserve.config;
  return (
    <ConfigCard
      title="Coverage ratio and reserve limits"
      mode={mode}
      fields={[
        bpsField("coverageRatioBps", "Coverage ratio c (bps)", c.coverageRatioBps, 10_000, MIN_COVERAGE_RATIO_BPS),
        brsField("maxTvl", "Max reserve (BRS)", c.caps.maxTvl),
        brsField("maxCoverPerGuarantee", "Max cover per guarantee (BRS)", c.caps.maxCoverPerGuarantee),
      ]}
      build={(v) => {
        const caps: Record<string, bigint> = {};
        for (const k of ["maxTvl", "maxCoverPerGuarantee"]) if (v[k] !== undefined) caps[k] = v[k] as bigint;
        return { kind: "set_config", coverageRatioBps: v.coverageRatioBps as number | undefined, caps };
      }}
      bound={`c ≥ ${fmtPct(MIN_COVERAGE_RATIO_BPS)} (ADR 0016)`}
      does="c sizes the reserve against the book: coverage required = c × remaining cover (never below open provisions). The limits bound the reserve and each guarantee."
    />
  );
}

function CoverageTable() {
  const { reserve } = useLive();
  const c = reserve.config;
  return (
    <KV
      rows={[
        [<Meaning key="c" label="Coverage ratio c">Share of remaining cover the reserve must hold in stable assets (≥ 10%, ADR 0016).</Meaning>, m(fmtPct(c.coverageRatioBps))],
        [<Meaning key="t" label="Max reserve (TVL)">fulfil_deposits stops at this size.</Meaning>, m(fmtBrs(c.caps.maxTvl))],
        [<Meaning key="g" label="Max cover per guarantee">register_guarantee refuses a larger lease.</Meaning>, m(fmtBrs(c.caps.maxCoverPerGuarantee))],
        ["Feature flags", m(`0x${c.featureFlags.toString(16)}${c.featureFlags === 0n ? " (none: pilot)" : ""}`)],
      ]}
    />
  );
}

// ── Allowlist & accounts ────────────────────────────────────────────────────

function AccountsTable() {
  const { reserve } = useLive();
  const c = reserve.config;
  return (
    <KV
      rows={[
        [<Meaning key="r" label="Allowlist root">Merkle root of the wallets allowed to request deposits (holders can always redeem).</Meaning>, m(`${bytesToHex(Uint8Array.from(c.investorAllowlistRoot)).slice(0, 24)}…`)],
        [<Meaning key="t" label="Treasury account">Receives MUTAV&apos;s take of each guarantee fee (issuer income has no take). Outside the reserve.</Meaning>, <Explorer key="t" value={c.treasuryAccount} full />],
        [<Meaning key="p" label="Payments account">Receives every pay_claim; MUTAV forwards it to the agency by PIX (recorded on-chain), and the agency pays the landlord.</Meaning>, <Explorer key="p" value={c.paymentsAccount} full />],
        [<Meaning key="m" label="BRS mint">The reserve asset (issued by Nora). Fixed at initialize.</Meaning>, <Explorer key="m" value={c.reserveMint} full />],
        ["Share mint", <Explorer key="s" value={c.shareMint} full />],
      ]}
    />
  );
}

function RolesControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const [operator, setOperator] = useState<string>(reserve.config.operator);
  const [pauser, setPauser] = useState<string>(reserve.config.pauser);
  const req = { kind: "set_roles" as const, operator: operator.trim(), pauser: pauser.trim() };
  const bad = rolesError(req, reserve.config.admin);
  return (
    <AdminAction title="Operator and pauser keys" label="propose_role" mode={mode} request={bad ? null : req}>
      <Facts now={<><Explorer value={reserve.config.operator} /> · <Explorer value={reserve.config.pauser} /></>} bound={m("set, distinct from the admin and from each other")} does="Proposes a new operator key (for example after revoke_operator) or a new pauser key; each new key signs accept_role within 72 hours (ADR 0020)." />
      <Grid>
        <TextField id="adm-operator" label="Operator" value={operator} onChange={setOperator} />
        <TextField id="adm-pauser" label="Pauser" value={pauser} onChange={setPauser} />
      </Grid>
      {bad && <Note tone="warn">{bad}</Note>}
    </AdminAction>
  );
}

/**
 * Two-step role handover (ADR 0020): the admin proposes a key; that key
 * signs accept_role itself, from its own wallet, within 72 hours. The admin
 * can cancel a pending handover through a proposal.
 */
function Handovers({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const { address } = useWallet();
  const c = reserve.config;
  const rows = [
    { role: 1 as const, name: "operator", key: c.pendingOperator, expiresAt: c.pendingOperatorExpiresAt },
    { role: 2 as const, name: "pauser", key: c.pendingPauser, expiresAt: c.pendingPauserExpiresAt },
    { role: 3 as const, name: "admin", key: c.pendingAdmin, expiresAt: c.pendingAdminExpiresAt },
  ].filter((r) => r.key !== UNSET_ADDRESS);
  return (
    <div id="general-handovers" style={{ display: "flex", flexDirection: "column", gap: 10, scrollMarginTop: 112 }}>
      <h3 style={{ fontSize: 15, margin: 0 }}>Pending handovers</h3>
      {rows.length === 0 ? (
        <Note>No role handover is pending. The admin proposes one with the operator and pauser keys card; the proposed key then accepts it here, signing from its own wallet.</Note>
      ) : (
        <Cards>
          {rows.map((r) => {
            const expired = reserve.now > r.expiresAt;
            const mine = address === r.key;
            return (
              <article key={r.role} style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
                <h3 style={{ fontSize: 15, margin: 0 }}>New {r.name} key</h3>
                <Facts
                  now={<Explorer value={r.key} />}
                  bound={m(expired ? `expired ${fmtTime(r.expiresAt)}` : `accept by ${fmtTime(r.expiresAt)}`)}
                  does={r.role === 3 ? "The admin handover is accepted by the new admin itself (a Squads vault): outside this app." : `The proposed key signs accept_role(${r.role}) from its own wallet. ${r.role === 1 ? "The program checks the new operator owns neither money account." : ""}`}
                />
                {r.role !== 3 && (
                  <>
                    {!mine && <Note tone="dim">Connect the proposed key&apos;s wallet to accept.</Note>}
                    {expired && <Note tone="warn">Expired: the admin cancels it and proposes again.</Note>}
                    <Action label={`Accept the ${r.name} role`} ix="accept_role" request={mine && !expired ? { kind: "accept_role", role: r.role } : null} />
                  </>
                )}
                <AdminAction title={`Cancel the ${r.name} handover`} label="cancel_pending" mode={mode} request={{ kind: "cancel_pending", role: r.role }} />
              </article>
            );
          })}
        </Cards>
      )}
    </div>
  );
}

function PaymentsControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const [acct, setAcct] = useState("");
  const a = acct.trim();
  let bad: string | null = null;
  try {
    if (a) toAddress(a);
  } catch {
    bad = "not an address";
  }
  if (!bad && a === reserve.config.treasuryAccount) bad = "must differ from the treasury account";
  return (
    <AdminAction title="Payments account" label="set_payments_account" mode={mode} request={a && !bad ? { kind: "set_payments_account", paymentsAccount: a } : null}>
      <Facts now={<Explorer value={reserve.config.paymentsAccount} />} bound={m("a BRS token account; not the treasury; not owned by the capital wallet or the vault authority")} does="Where pay_claim sends BRS. The program checks the mint and the owners on-chain (spec §2.1)." />
      <Grid>
        <TextField id="adm-payments" label="New payments token account" value={acct} onChange={setAcct} hint={bad ?? undefined} />
      </Grid>
    </AdminAction>
  );
}

function AllowlistControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  // A9: the root is composed on the server from its public ALLOWLIST, the
  // list the investor proofs come from; the browser never sends the owners.
  const inv = usePoll<InvestorView>("/api/investor", 30_000);
  const onChain = bytesToHex(Uint8Array.from(reserve.config.investorAllowlistRoot));
  const list = inv.data?.allowlist ?? null;
  const inSync = list?.listRoot !== null && list?.listRoot === onChain;
  return (
    <AdminAction title="Capital allowlist" label="set_allowlist_root" mode={mode} request={list?.listRoot && !inSync ? { kind: "set_allowlist_root" } : null}>
      <Facts
        now={m(`${onChain.slice(0, 24)}…`)}
        bound={m("the root of the server's ALLOWLIST")}
        does="Proposes the Merkle root of the server's public ALLOWLIST (the same list request proofs are built from). To add or remove a wallet, change ALLOWLIST and redeploy, then propose its root here. KYC is off-chain."
      />
      {inv.error && !inv.data ? (
        <Note tone="warn">Cannot read the server&apos;s ALLOWLIST: {inv.error.message}</Note>
      ) : !list ? (
        <Note>Reading the server&apos;s ALLOWLIST…</Note>
      ) : (
        <>
          <Mono style={{ fontSize: 11, color: "var(--color-text-3)", wordBreak: "break-all" }}>
            ALLOWLIST ({list.owners.length} wallet{list.owners.length === 1 ? "" : "s"}): {list.owners.join(", ") || "empty"}
          </Mono>
          <Mono style={{ fontSize: 11, color: "var(--color-text-3)", wordBreak: "break-all" }}>its root {list.listRoot ? `${list.listRoot.slice(0, 24)}…` : "—"}</Mono>
          <Note tone={inSync ? "ok" : "warn"}>
            {list.listRoot === null ? "ALLOWLIST is empty on the server: nothing to propose." : inSync ? "The on-chain root matches ALLOWLIST: nothing to propose." : "The on-chain root differs from ALLOWLIST: propose its root."}
          </Note>
        </>
      )}
    </AdminAction>
  );
}

// ── Section ─────────────────────────────────────────────────────────────────

export function General({ mode, sq, sqError, onSquadsDone }: { mode: Mode; sq: SquadsResp | null; sqError: Error | null; onSquadsDone: () => void }) {
  return (
    <Section id="general" kicker="Governance" title="General controls" roles={<RoleLine items={[{ role: "admin", prefix: "written only by the" }]}>The pauser key can also pause and revoke the operator.</RoleLine>}>
      <WhatThis>The settings that cut across every flow: the stop switches, who holds each role, how much cover the reserve backs, and who may hold shares. Per-flow settings sit with their flow; asset settings sit under Allocation.</WhatThis>
      <Emergency mode={mode} />
      <Watch />
      <Sub id="general-roles" title="Roles & multisig">
        <Note>
          Every admin change on this page is a Squads vault-transaction proposal: one member creates it here, members approve it (the creator too, outside localnet), and any member executes it once the threshold is met and the time lock has passed. Members reject a proposal while it is Active, or vote to cancel it once Approved; a live set_config blocks the next one until it runs or is rejected or cancelled.{" "}
          {IN_APP_APPROVAL
            ? "On localnet, approve, reject, cancel and execute below; execute refuses a set_config whose fields moved on-chain since it was proposed."
            : `Every member, the creator included, approves, rejects, cancels and executes in the Squads client, after checking it on their own machine with ${VERIFY_COMMAND} (${VERIFY_PROPOSAL_DOC}); this page shows each proposal decoded, read-only, as a cross-check. When you create one here, your wallet must show only vault_transaction_create and proposal_create: refuse to sign anything else. The Squads app does not run this app's stale-carry check: confirm a set_config diff still holds before executing.`}{" "}
          This page holds no key.
        </Note>
        <SquadsPanel sq={sq} error={sqError} onDone={onSquadsDone} />
        <div className="grid-2">
          <RolesTable />
          <RolesControl mode={mode} />
        </div>
        <Handovers mode={mode} />
      </Sub>
      <Sub id="general-coverage" title="Coverage & reserve limits">
        <div className="grid-2">
          <CoverageTable />
          <CoverageControl mode={mode} />
        </div>
      </Sub>
      <Sub id="general-accounts" title="Allowlist & accounts">
        <AccountsTable />
        <Cards>
          <AllowlistControl mode={mode} />
          <PaymentsControl mode={mode} />
        </Cards>
      </Sub>
    </Section>
  );
}
