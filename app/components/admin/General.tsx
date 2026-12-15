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
import { MIN_COVERAGE_RATIO_BPS, operatorReadyAt } from "@mutav-finance/mutav-protocol-solana";
import { usePoll } from "@/lib/client/use-poll";
import type { InvestorView } from "@/lib/server/investor";
import { Section } from "@/components/Section";
import { Explorer } from "@/components/Explorer";
import { Mono } from "@/components/Mono";
import { RoleLine, RoleTag } from "@/components/RoleTag";
import { Grid, Note, TextField, useLive } from "@/components/demo/shared";
import { AdminAction, Cards, Facts, KV, Meaning, PauserAction, Sub, WhatThis, type Mode } from "@/components/admin/shared";
import { ConfigCard, brsField, bpsField } from "@/components/admin/ConfigCard";
import { StatusBadge } from "@/components/StatusBadge";
import { UNSET_ADDRESS } from "@/lib/reserve-assets";
import { SquadsPanel, type SquadsResp } from "@/components/admin/Squads";
import { VERIFY_COMMAND, VERIFY_PROPOSAL_DOC } from "@/lib/squads-link";
import { rolesError } from "@/lib/admin";
import { fmtBrs, fmtPct, fmtTime, parseBrs } from "@/lib/format";
import { ixLabel } from "@/lib/tx-kinds";
import { WalletSign } from "@/components/admin/WalletSign";
import { ACCOUNT_ROLES } from "@/lib/roles";
import { operatorDay } from "@/lib/operator";
import { paymentsAlerts, type PendingConfigRow } from "@/lib/view";
import { ProductRules } from "@/components/reserve/ProductRules";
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
  const paused = reserve.protocol.paused !== 0;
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
        <RoleTag role="admin" prefix="pauser key, a guardian or" /> can <Mono>pause</Mono> and <Mono>revoke_operator</Mono> at once, signing from the connected wallet, without the multisig or its time lock.{" "}
        <RoleTag role="admin" /> alone can <Mono>unpause</Mono> and <Mono>clear_fulfil_halt</Mono>, through a Squads proposal. Claim payments are never paused.
      </p>
      <Cards>
        <PauserAction title="Pause" note="Stops capital flows and new guarantees. Fees, income sweeps and claim payments stay open.">
          <WalletSign label={ixLabel("pause")} ix="pause" request={{ kind: "pause" }} variant="destructive-outline" disabled={paused} />
        </PauserAction>
        <AdminAction title="Unpause" label="unpause" mode={mode} request={paused ? { kind: "unpause" } : null} note={paused ? "Reopens what pause stopped." : "The reserve is not paused."} />
        <PauserAction title="Revoke operator" note={revoked ? "The operator role is already revoked: propose a new key below; it accepts with accept_role." : "Clears the operator key if it is compromised: every operator instruction fails until a key the admin proposes accepts the role."}>
          <WalletSign label={ixLabel("revoke_operator")} ix="revoke_operator" request={{ kind: "revoke_operator" }} variant="destructive-outline" disabled={revoked} />
        </PauserAction>
        <VetoAdjustment />
        <AdminAction title="Reopen queue fills" label="clear_fulfil_halt" mode={mode} request={halted ? { kind: "clear_fulfil_halt" } : null} note={halted ? "The share-price guard halted both queues. Reopening resets the share-price baseline (ADR 0015)." : "Queue fills are open."} />
        <ConfigCard
          title="Share-price guard"
          mode={mode}
          fields={[bpsField("maxNavMoveBps", "Max share-price move per refresh (bps)", reserve.config.caps.maxNavMoveBps, 10_000)]}
          build={(v) => ({ kind: "set_reserve_config", maxNavMoveBps: v.maxNavMoveBps as number })}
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
 * from the connected wallet. The admin multisig is not on the list (ADR 0020).
 */
function VetoAdjustment() {
  const [key, setKey] = useState("");
  const [seq, setSeq] = useState("");
  const ok = /^[0-9a-fA-F]{32}$/.test(key.trim()) && /^\d+$/.test(seq.trim());
  return (
    <article style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <h3 style={{ fontSize: 15, margin: 0 }}>Veto a cover adjustment</h3>
      <Note>
        The pauser key or a guardian (the operator too) cancels a pending <Mono>adjust_cover</Mono> before its delay ends. The governance watch lists each pending one with its agency key and seq. Runbook: docs/security/incident-response.md, &quot;Veto a cover adjustment&quot;.
      </Note>
      <WalletSign label={ixLabel("cancel_cover_adjustment")} ix="cancel_cover_adjustment" request={ok ? { kind: "cancel_cover_adjustment", agencyKey: key.trim().toLowerCase(), agencySeq: Number(seq.trim()) } : null} variant="destructive-outline" disabled={!ok} outside={<>From its own machine: <Mono>bun run cancel-cover-adjustment</Mono>.</>}>
        <Grid>
          <TextField id="adm-veto-key" label="Agency key (32 hex)" value={key} onChange={setKey} />
          <TextField id="adm-veto-seq" label="Agency seq" value={seq} onChange={setSeq} />
        </Grid>
      </WalletSign>
    </article>
  );
}

// ── Watch ───────────────────────────────────────────────────────────────────

/**
 * Early detection: what the operator key did in the last 24 hours, read from
 * the accounts, and red flags on the payments account every claim payment
 * lands in. The pauser key or a guardian acts on either at once (pause, revoke_operator).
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
        [<RoleKey key="a" label="Admin (Squads vault)" a={ACCOUNT_ROLES.admin} />, <Explorer key="a" value={reserve.protocol.admin} full />],
        [<RoleKey key="o" label="Operator" a={ACCOUNT_ROLES.operator} />, c.operator === UNSET_ADDRESS ? m("revoked") : <Explorer key="o" value={c.operator} full />],
        [<RoleKey key="p" label="Pauser" a={ACCOUNT_ROLES.pauser} />, <Explorer key="p" value={reserve.protocol.pauser} full />],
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
        bpsField("coverageRatioBps", "Coverage ratio c (bps)", c.coverageRatioBps, 10_000, Math.max(MIN_COVERAGE_RATIO_BPS, reserve.protocol.minCoverageRatioBps)),
        brsField("maxTvl", "Max reserve (BRS)", c.caps.maxTvl),
        brsField("maxCoverPerGuarantee", "Max cover per guarantee (BRS)", c.caps.maxCoverPerGuarantee),
      ]}
      build={(v) => {
        const caps: Record<string, bigint> = {};
        for (const k of ["maxTvl", "maxCoverPerGuarantee"]) if (v[k] !== undefined) caps[k] = v[k] as bigint;
        return { kind: "set_reserve_config", coverageRatioBps: v.coverageRatioBps as number | undefined, caps };
      }}
      bound={`c ≥ the protocol floor ${fmtPct(reserve.protocol.minCoverageRatioBps)} (ADR 0016, ADR 0033)`}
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

// ── ADR 0038: pending config changes and agency exposure limits ─────────────

/** A pending param, readable: `MaxTvl 5000000000`, `agency 0b0b… limit 1000`. */
function paramText(x: PendingConfigRow["data"]["params"][number]): string {
  const json = (v: unknown) => JSON.stringify(v, (_, y) => (typeof y === "bigint" ? y.toString() : y));
  if (x.__kind === "AgencyExposureLimit") return `agency ${bytesToHex(new Uint8Array(x.agencyKey))} exposure limit → ${x.limit === 0n ? "off" : fmtBrs(x.limit)}`;
  // Role params take a vetoer away (audit #5 NEW-P2-1).
  // The removed key may not veto its own removal; the others may.
  const k = (a: string) => (a === "11111111111111111111111111111111" ? "empty" : a);
  if (x.__kind === "Guardian") return `guardian slot ${x.slot} ${k(x.old)} → ${k(x.key)} (not vetoable by ${k(x.old)})`;
  if (x.__kind === "RevokePauser") return `pauser ${x.old} → empty (revoked; not vetoable by it)`;
  // The external holdings slot (ADR 0043): a raise of its posted value, its bounds, a lower markdown.
  if (x.__kind === "ExternalGain") return `external value +${fmtBrs(x.amount)} on attestation ${bytesToHex(new Uint8Array(x.attestationHash))} (deposit fills wait while it is pending)`;
  if (x.__kind === "ExternalBounds") return `external slot bounds → ${json(x.fields[0])}`;
  if (x.__kind === "ExternalMarkdown") return `external slot markdown ${x.from} → ${x.to} bps`;
  const [inner] = x.fields as unknown as [{ __kind: string; fields: unknown[] }];
  return `${x.__kind.toLowerCase()} ${inner.__kind} → ${json(inner.fields[0])}`;
}

/**
 * Loosenings under delay (ADR 0038 d7): set_reserve_config and
 * set_protocol_config propose them (propose_config_change) when a change
 * raises a risk limit. Anyone applies one once ready, until it expires; the
 * admin vetoes it with a proposal, the pauser or a guardian directly.
 */
function PendingConfigs({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const rows = reserve.pendingConfigs ?? [];
  const delay = reserve.protocol.configDelaySecs;
  if (rows.length === 0) {
    return <Note>No config change is pending. A change that raises a risk limit (a higher cap, a lower c, an agency limit raised or cleared) is proposed with propose_config_change and waits {m(`${delay} s`)} before anyone can apply it; tightening applies at once.</Note>;
  }
  return (
    <>
      {rows.map((p) => {
        const now = reserve.now;
        const ready = now >= p.data.readyAt && now <= p.data.expiresAt;
        const expired = now > p.data.expiresAt;
        return (
          <AdminAction key={p.address} title={`Pending ${p.scope} config change`} label="cancel_config_change" mode={mode} request={{ kind: "cancel_config_change", target: p.scope }}>
            <Facts
              now={m(p.data.params.map(paramText).join(" · "))}
              bound={m(`ready ${fmtTime(p.data.readyAt)} · expires ${fmtTime(p.data.expiresAt)}`)}
              does="Raises a risk limit once applied. Until then the admin, the pauser or a guardian can veto it (cancel_config_change); its rent goes back to the wallet that proposed it."
            />
            {expired && <Note tone="warn">Expired: it can no longer be applied. Veto it to clear the slot, then propose it again if still wanted.</Note>}
            <WalletSign label={ixLabel("activate_config_change")} ix="activate_config_change" request={ready ? { kind: "activate_config_change", target: p.scope } : null} disabled={!ready} />
            <WalletSign label={ixLabel("veto_config_change")} ix="veto_config_change" request={{ kind: "veto_config_change", target: p.scope }} variant="destructive-outline" />
            <Note tone="dim">Apply: any wallet, once ready. Veto: the pauser key or a guardian signs directly; the admin proposes the veto (below).</Note>
          </AdminAction>
        );
      })}
    </>
  );
}

/** One agency's exposure limit (ADR 0038 d3): the most its remaining cover may reach with new cover. */
function ExposureLimits({ mode }: { mode: Mode }) {
  const { ledger } = useLive();
  const [agency, setAgency] = useState("");
  const [limit, setLimit] = useState("");
  const key = agency.trim().toLowerCase();
  const book = ledger.books.find((b) => bytesToHex(new Uint8Array(b.data.agencyKey)) === key);
  const value = limit.trim() === "" ? null : limit.trim() === "0" ? 0n : parseBrs(limit);
  let bad: string | null = null;
  if (key && !/^[0-9a-f]{32}$/.test(key)) bad = "32 hex characters";
  else if (key && !book) bad = "no book for this agency in this reserve";
  const old = book?.data.exposureLimit ?? 0n;
  const loosens = value !== null && old !== 0n && (value === 0n || value > old);
  const limited = ledger.books.filter((b) => b.data.exposureLimit > 0n);
  return (
    <AdminAction
      title="Agency exposure limit"
      label={loosens ? "propose_config_change" : "set_agency_exposure_limit"}
      mode={mode}
      request={book && !bad && value !== null && value !== old ? { kind: "set_agency_exposure_limit", agencyKey: key, limit: value } : null}
    >
      <Facts
        now={m(limited.length ? limited.map((b) => `${bytesToHex(new Uint8Array(b.data.agencyKey)).slice(0, 8)}… ${fmtBrs(b.data.remainingCoverSum)} of ${fmtBrs(b.data.exposureLimit)}`).join(" · ") : "no agency has a limit")}
        bound={m("a first or lower limit applies at once; a raise or 0 (off) waits the config delay")}
        does="Caps one agency's remaining cover: register_guarantee and cover raises past it are refused. Below the current exposure it stops new cover for the agency and touches nothing existing."
      />
      {book && <Note>{m(`now: ${fmtBrs(book.data.remainingCoverSum)} remaining cover, limit ${old === 0n ? "off" : fmtBrs(old)}${loosens ? " · this raises it: proposed under delay" : ""}`)}</Note>}
      <Grid>
        <TextField id="adm-exposure-agency" label="Agency key (hex)" value={agency} onChange={setAgency} hint={bad ?? undefined} />
        <TextField id="adm-exposure-limit" label="Limit (BRS, 0 = off)" value={limit} onChange={setLimit} numeric hint={limit && value === null ? "a BRS amount" : undefined} />
      </Grid>
    </AdminAction>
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
  const [pauser, setPauser] = useState<string>(reserve.protocol.pauser);
  const req = { kind: "set_roles" as const, operator: operator.trim(), pauser: pauser.trim() };
  const bad = rolesError(req, reserve.protocol.admin);
  return (
    <AdminAction title="Operator and pauser keys" label="propose_role" mode={mode} request={bad ? null : req}>
      <Facts now={<><Explorer value={reserve.config.operator} /> · <Explorer value={reserve.protocol.pauser} /></>} bound={m("set, distinct from the admin and from each other")} does="Proposes a new operator key (for example after revoke_operator) or a new pauser key; each new key signs its accept itself. The pauser accepts within 72 hours (ADR 0020); the operator only after the config delay, then within 72 hours (ADR 0040). revoke_operator stays immediate." />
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
 * signs accept_role itself, from its own connected wallet, within 72 hours. The admin
 * can cancel a pending handover through a proposal.
 */
function Handovers({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const c = reserve.config;
  const p = reserve.protocol;
  const rows = [
    // ADR 0040: the new operator accepts from the config delay after the proposal.
    { role: 1 as const, name: "operator", key: c.pendingOperator, readyAt: operatorReadyAt(c.pendingOperatorExpiresAt), expiresAt: c.pendingOperatorExpiresAt },
    { role: 2 as const, name: "pauser", key: p.pendingPauser, readyAt: 0n, expiresAt: p.pendingPauserExpiresAt },
    // ADR 0034 decision 7: the new admin accepts from 24 h after the proposal.
    { role: 3 as const, name: "admin", key: p.pendingAdmin, readyAt: p.pendingAdminReadyAt, expiresAt: p.pendingAdminExpiresAt },
  ].filter((r) => r.key !== UNSET_ADDRESS);
  return (
    <div id="general-handovers" style={{ display: "flex", flexDirection: "column", gap: 10, scrollMarginTop: 112 }}>
      <h3 style={{ fontSize: 15, margin: 0 }}>Pending handovers</h3>
      {rows.length === 0 ? (
        <Note>No role handover is pending. The admin proposes one with the operator and pauser keys card; the proposed key then accepts it, signing accept_role from its own connected wallet.</Note>
      ) : (
        <Cards>
          {rows.map((r) => {
            const expired = reserve.now > r.expiresAt;
            const early = reserve.now < r.readyAt;
            return (
              <article key={r.role} style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
                <h3 style={{ fontSize: 15, margin: 0 }}>New {r.name} key</h3>
                <Facts
                  now={<Explorer value={r.key} />}
                  bound={m(expired ? `expired ${fmtTime(r.expiresAt)}` : r.readyAt > 0n ? `accept from ${fmtTime(r.readyAt)} until ${fmtTime(r.expiresAt)}` : `accept by ${fmtTime(r.expiresAt)}`)}
                  does={
                    r.role === 3
                      ? "The new admin signs accept_admin itself, from 24 hours after the proposal (ADR 0034). The pauser or a guardian may veto it before then. A Squads vault accepts through its own proposal, in the Squads app. The pauser or a guardian vetoes here from its own wallet (veto_admin); the admin cancels with a proposal."
                      : r.role === 1
                        ? "The proposed key signs accept_operator from its own wallet, from the config delay after the proposal (ADR 0040), then within 72 hours. The program checks the new operator owns neither money account. The admin cancels with a proposal; the pauser's or a guardian's direct veto is not in this console yet."
                        : "The proposed key signs accept_role from its own wallet."
                  }
                />
                {early && <Note tone="dim">Not yet: the {r.role === 3 ? "24-hour" : "config-delay"} wait ends {fmtTime(r.readyAt)}.</Note>}
                {expired && <Note tone="warn">Expired: the admin cancels it and proposes again.</Note>}
                <WalletSign
                  label={`Accept the ${r.name} role`}
                  ix={r.role === 3 ? "accept_admin" : "accept_role"}
                  request={!expired && !early ? (r.role === 3 ? { kind: "accept_admin" } : { kind: "accept_role", role: r.role }) : null}
                  outside={r.role === 1 ? <>The proposed operator accepts on /operator.</> : null}
                />
                {r.role === 3 && !expired && <WalletSign label={ixLabel("veto_admin")} ix="veto_admin" request={{ kind: "veto_admin" }} variant="destructive-outline" />}
                <AdminAction title={`Cancel the ${r.name} handover`} label="cancel_pending" mode={mode} request={{ kind: "cancel_pending", role: r.role }} />
              </article>
            );
          })}
        </Cards>
      )}
    </div>
  );
}

/** The new-admin proposal (ADR 0034 decision 7): accepted by the new key from 24 h later, within 72 h. */
function AdminHandoverControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const [key, setKey] = useState("");
  const k = key.trim();
  let bad: string | null = null;
  try {
    if (k) toAddress(k);
  } catch {
    bad = "not an address";
  }
  if (!bad && k === reserve.protocol.admin) bad = "already the admin";
  return (
    <AdminAction title="Admin handover" label="propose_admin" mode={mode} request={k && !bad ? { kind: "propose_admin", key: k } : null}>
      <Facts now={<Explorer value={reserve.protocol.admin} />} bound={m("accepted 24 h to 96 h after the proposal")} does="Proposes the next protocol admin. The new key signs accept_admin itself once 24 hours have passed; the pauser or a guardian can veto before that." />
      <Grid>
        <TextField id="adm-new-admin" label="New admin" value={key} onChange={setKey} hint={bad ?? undefined} />
      </Grid>
    </AdminAction>
  );
}

type DestinationRow = { kind: 1 | 2 | 3 | 4; name: string; current: string; pending: string; readyAt: bigint; expiresAt: bigint; other: string | null; does: string };

/**
 * Destinations (ADR 0034 §7): the payments and treasury accounts of this
 * reserve and the protocol's rent collector. The admin proposes; after the
 * delay anyone activates it, before it expires 72 h after ready; the pauser
 * or a guardian vetoes it, signing directly.
 */
function Destinations({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const c = reserve.config;
  const p = reserve.protocol;
  const rows: DestinationRow[] = [
    { kind: 1, name: "Payments account", current: c.paymentsAccount, pending: c.pendingPaymentsAccount, readyAt: c.pendingPaymentsAt, expiresAt: c.pendingPaymentsExpiresAt, other: c.treasuryAccount, does: "Where pay_claim sends BRS. The program checks the mint and the owners on-chain (spec §2.1)." },
    { kind: 2, name: "Treasury account", current: c.treasuryAccount, pending: c.pendingTreasuryAccount, readyAt: c.pendingTreasuryAt, expiresAt: c.pendingTreasuryExpiresAt, other: c.paymentsAccount, does: "Receives MUTAV's take of each guarantee fee. Outside the reserve." },
    { kind: 3, name: "Rent collector", current: p.rentCollector, pending: p.pendingRentCollector, readyAt: p.pendingRentCollectorAt, expiresAt: p.pendingRentCollectorExpiresAt, other: null, does: "Receives the rent of closed records when reclaim is on (ADR 0036 §6). Protocol-wide." },
    { kind: 4, name: "Compliance account", current: p.complianceAccount, pending: p.pendingComplianceAccount, readyAt: p.pendingComplianceAt, expiresAt: p.pendingComplianceExpiresAt, other: null, does: "MUTAV's wallet for unsolicited money: return_unsolicited pays only here (or its token account); MUTAV screens and refunds off-chain (audit #5 R5T-2). Must be a wallet (system account; a Squads vault qualifies) that has never been an operator key, and never this reserve's vault authority. Protocol-wide." },
  ];
  return (
    <>
      {rows.map((d) => (
        <DestinationCard key={d.kind} d={d} mode={mode} now={reserve.now} />
      ))}
    </>
  );
}

function DestinationCard({ d, mode, now }: { d: DestinationRow; mode: Mode; now: bigint }) {
  const [acct, setAcct] = useState("");
  const a = acct.trim();
  let bad: string | null = null;
  try {
    if (a) toAddress(a);
  } catch {
    bad = "not an address";
  }
  if (!bad && a && a === d.current) bad = "already the account";
  if (!bad && a && a === d.other) bad = "must differ from the other money account";
  const pending = d.readyAt !== 0n;
  const ready = pending && now >= d.readyAt && now <= d.expiresAt;
  const expired = pending && now > d.expiresAt;
  return (
    <AdminAction title={d.name} label="propose_destination" mode={mode} request={a && !bad ? { kind: "propose_destination", destination: d.kind, account: a } : null}>
      <Facts now={<Explorer value={d.current} />} bound={m("proposed, then a delay, then anyone activates it within 72 h")} does={d.does} />
      {pending && (
        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          <KV
            rows={[
              ["Pending", <Explorer key="p" value={d.pending} full />],
              ["Ready at", m(fmtTime(d.readyAt))],
              ["Expires at", m(fmtTime(d.expiresAt))],
            ]}
          />
          {expired && <Note tone="warn">Expired: propose it again.</Note>}
          <WalletSign label={ixLabel("activate_destination")} ix="activate_destination" request={ready ? { kind: "activate_destination", destination: d.kind } : null} disabled={!ready} />
          <WalletSign label={ixLabel("cancel_destination")} ix="cancel_destination" request={!expired ? { kind: "cancel_destination", destination: d.kind } : null} variant="destructive-outline" disabled={expired} />
          <Note tone="dim">Activate: any wallet, once ready. Veto: the pauser key or a guardian, signing directly; the admin vetoes by proposing again.</Note>
        </div>
      )}
      <Grid>
        <TextField id={`adm-dest-${d.kind}`} label={`New ${d.name.toLowerCase()}`} value={acct} onChange={setAcct} hint={bad ?? undefined} />
      </Grid>
    </AdminAction>
  );
}

/** Protocol-wide settings (ADR 0033): the floors every reserve keeps. */
function ProtocolControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const p = reserve.protocol;
  return (
    <ConfigCard
      title="Protocol floors"
      mode={mode}
      fields={[
        bpsField("minCoverageRatioBps", "Coverage ratio floor (bps)", p.minCoverageRatioBps, 10_000, MIN_COVERAGE_RATIO_BPS),
        bpsField("maxCoverAdjustBpsCeiling", "Cover adjustment ceiling (bps)", p.maxCoverAdjustBpsCeiling, 10_000),
      ]}
      build={(v) => ({ kind: "set_protocol_config", minCoverageRatioBps: v.minCoverageRatioBps as number | undefined, maxCoverAdjustBpsCeiling: v.maxCoverAdjustBpsCeiling as number | undefined })}
      bound={`floor ≥ ${fmtPct(MIN_COVERAGE_RATIO_BPS)}`}
      does="set_protocol_config: every reserve's coverage ratio stays at or above the floor, and its cover adjustment cap at or below the ceiling. The fee take sits with guarantee fees (Money in & out)."
    />
  );
}

const PRODUCT_STATUS = ["DRAFT", "ACTIVE", "RETIRED"];

/** Products (ADR 0035): each version's status and rules, and the admin's activate, retire and new-version proposals. */
function ProductsControl({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  if (reserve.products.length === 0) return <Note>No product this reserve accepts is on-chain.</Note>;
  return (
    <>
      {reserve.products.map(({ address, data: p }) => {
        const newer = reserve.products.some((x) => x.data.productId === p.productId && x.data.productVersion > p.productVersion);
        return (
          <article key={address} style={{ border: "1px solid var(--color-border)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
            <h3 style={{ fontSize: 15, margin: 0 }}>
              Product {p.productId} v{p.productVersion} · {PRODUCT_STATUS[p.status] ?? p.status}
            </h3>
            <ProductRules p={p} />
            {p.status === 0 && <AdminAction title="Activate" label="activate_product" mode={mode} request={{ kind: "activate_product", productId: p.productId, version: p.productVersion }} />}
            {p.status === 1 && <AdminAction title="Retire" label="retire_product" mode={mode} request={{ kind: "retire_product", productId: p.productId, version: p.productVersion }} note="No new guarantee may use it; existing ones keep it." />}
            {!newer && <AdminAction title={`New version v${p.productVersion + 1}`} label="create_product" mode={mode} request={{ kind: "create_product", productId: p.productId, version: p.productVersion + 1 }} note="Copies these rules into a DRAFT version; activate it with a second proposal." />}
          </article>
        );
      })}
    </>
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

export function General({ mode, sq, sqError }: { mode: Mode; sq: SquadsResp | null; sqError: Error | null }) {
  return (
    <Section id="general" kicker="Governance" title="General controls" roles={<RoleLine items={[{ role: "admin", prefix: "written only by the" }]}>The pauser key and the guardians can also pause and revoke the operator.</RoleLine>}>
      <WhatThis>The settings that cut across every flow: the stop switches, who holds each role, how much cover the reserve backs, and who may hold shares. Per-flow settings sit with their flow; asset settings sit under Allocation.</WhatThis>
      <Emergency mode={mode} />
      <Watch />
      <Sub id="general-roles" title="Roles & multisig">
        <Note>

          Every admin change on this page is a Squads vault-transaction proposal. This page exports it (the vault transaction and a draft intent); one member creates it by importing the export into the Squads app, members approve it there (the creator too), and any member executes it once the threshold is met and the time lock has passed. Members reject a proposal while it is Active, or vote to cancel it once Approved; a live config change blocks the next export until it runs or is rejected or cancelled.{" "}
          {`Every member checks it on their own machine with ${VERIFY_COMMAND} (${VERIFY_PROPOSAL_DOC}) before approving; this page shows each proposal decoded, read-only, as a cross-check. Confirm a config diff still holds before executing.`}{" "}
          This page holds no key and never asks a wallet to sign an admin action; the pauser, guardians and anyone sign their own actions from the connected wallet.
        </Note>
        <SquadsPanel sq={sq} error={sqError} />
        <div className="grid-2">
          <RolesTable />
          <RolesControl mode={mode} />
        </div>
        <Handovers mode={mode} />
        <Cards>
          <AdminHandoverControl mode={mode} />
        </Cards>
      </Sub>
      <Sub id="general-coverage" title="Coverage & reserve limits">
        <div className="grid-2">
          <CoverageTable />
          <CoverageControl mode={mode} />
        </div>
        <Cards>
          <ProtocolControl mode={mode} />
          <ExposureLimits mode={mode} />
        </Cards>
        <Cards>
          <PendingConfigs mode={mode} />
        </Cards>
      </Sub>
      <Sub id="general-products" title="Products">
        <Cards>
          <ProductsControl mode={mode} />
        </Cards>
      </Sub>
      <Sub id="general-accounts" title="Allowlist & accounts">
        <AccountsTable />
        <Cards>
          <AllowlistControl mode={mode} />
          <Destinations mode={mode} />
        </Cards>
      </Sub>
    </Section>
  );
}
