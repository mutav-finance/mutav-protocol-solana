"use client";

/**
 * /admin "Money in & out": each flow into and out of the reserve, with the
 * settings that govern it and the admin's own actions on it. Operator and
 * Investor steps are one-line context rows (role, live total, link): they are
 * signed elsewhere, and their charts live on /reserve and /operator.
 */
import { useState, type ReactNode } from "react";
import Link from "next/link";
import { Section } from "@/components/Section";
import { Explorer } from "@/components/Explorer";
import { Mono } from "@/components/Mono";
import { RoleLine, RoleTag } from "@/components/RoleTag";
import { Grid, Note, TextField, useLive } from "@/components/demo/shared";
import { AdminAction, Cards, CrankAction, DataTable, ExternalTag, Facts, Sub, WhatThis, type Mode } from "@/components/admin/shared";
import { ConfigCard, bpsField, brsField } from "@/components/admin/ConfigCard";
import { capsError, MAX_FEE_TAKE_BPS } from "@/lib/admin";
import { ixLabel, MAX_APPROVALS_PER_PROPOSAL } from "@/lib/tx-kinds";
import { WalletSign } from "@/components/admin/WalletSign";
import { conversionNav, navBoundsAround } from "@mutav-finance/mutav-protocol-solana";
import { fmtBrs, fmtPct, fmtShares, fmtSharePrice, fmtTime, parseBrs } from "@/lib/format";
import { deadSeqsAtHead, depositHead, externalStopOf, redeemHead, type HeadStatus } from "@/lib/queue";
import { approvalReadyAt, claimCap, claimCapRefusal } from "@/lib/operator";
import { incomeSummary } from "@/lib/reserve-assets";
import type { Role } from "@/lib/roles";
import { capitalQueue, CLAIM_STAGE_LABEL, claimsTimeline, fmtPeriod, isUnpaid, withPause } from "@/lib/view";

const m = (x: ReactNode) => <Mono style={{ fontSize: 12 }}>{x}</Mono>;

/** One step signed outside /admin: who, what, a live figure, where it is done. */
function Context({ who, children, figure, href, linkLabel }: { who: Role | "external"; children: ReactNode; figure?: ReactNode; href?: string; linkLabel?: string }) {
  return (
    <div style={{ display: "grid", gridTemplateColumns: "minmax(150px, auto) minmax(0, 1fr) auto auto", gap: "6px 16px", alignItems: "center", padding: "8px 0", borderTop: "1px solid var(--color-border)" }} className="context-row">
      <span>{who === "external" ? <ExternalTag /> : <RoleTag role={who} />}</span>
      <span className="font-body" style={{ fontSize: 13, color: "var(--color-text-2)" }}>{children}</span>
      <span style={{ textAlign: "right" }}>{figure}</span>
      <span>{href && <Link href={href} className="ext-link font-mono" style={{ fontSize: 12 }}>{linkLabel ?? href}</Link>}</span>
    </div>
  );
}

const Contexts = ({ children }: { children: ReactNode }) => <div style={{ borderBottom: "1px solid var(--color-border)" }}>{children}</div>;

/**
 * The NAV range a fill proposal accepts (ADR 0023): the conversion NAV now ±
 * the tolerance. A proposal that executes after a larger move (the time lock
 * runs in between) is refused with NavOutOfBounds instead of filling at a
 * price the approvers never saw.
 */
function useNavBounds(id: string) {
  const { reserve } = useLive();
  const [tol, setTol] = useState("100");
  const bps = Number(tol);
  const ok = Number.isInteger(bps) && bps >= 0 && bps <= 10_000;
  const nav = conversionNav(reserve.state.sharesOutstanding, reserve.coverage.netAssets);
  const bounds = ok ? navBoundsAround(nav, bps) : null;
  const field = (
    <TextField
      id={id}
      label="Share-price tolerance (bps)"
      value={tol}
      onChange={setTol}
      numeric
      hint={bounds ? `fills only within ${fmtPct(bps)} of the share price now (${fmtSharePrice(nav)})` : "0–10000 bps"}
    />
  );
  return { bounds, field };
}

/** Why the head of a queue would not fill now, or that it would (PREVIEW). */
function HeadNote({ head }: { head: HeadStatus | null }) {
  if (!head) return <Note>Queue empty.</Note>;
  if (head.stuck.length === 0) return <Note tone="ok">Head seq {head.seq.toString()} would fill now (preview at the share price now; the program decides at execution).</Note>;
  return (
    <Note tone="warn">
      Head seq {head.seq.toString()} would not fill now (preview): {head.stuck.join("; ")}. Fills are whole and FIFO, so every request behind it waits.
    </Note>
  );
}

/**
 * The admin's park of the head request (ADR 0030: its cancel parks, nothing
 * moves) and the permissionless crank that then moves the head over it.
 */
function ParkAndAdvance({ side, mode, head }: { side: "deposit" | "redeem"; mode: Mode; head: HeadStatus | null }) {
  const { reserve, ledger } = useLive();
  const dead = deadSeqsAtHead(reserve.state, ledger, side);
  const escrow = side === "deposit" ? "BRS" : "shares";
  const collect = side === "deposit" ? "cancel_deposit" : "cancel_redeem";
  return (
    <>
      <AdminAction title="Set aside the first request" label={`park_${side}`} mode={mode} request={head ? { kind: side === "deposit" ? "park_deposit" : "park_redeem", seq: head.seq } : null}>
        <Facts
          now={m(head ? `head seq ${head.seq} · owner ${head.owner.slice(0, 8)}…` : "queue empty")}
          bound={m("pending requests only · moves nothing")}
          does={`${collect} signed by the admin parks the request (ADR 0030): it leaves the queue, its ${escrow} stay in escrow, owed to the owner, who alone collects them with ${collect}. For a head that cannot fill (a price limit, a de-listed owner).`}
        />
      </AdminAction>
      <CrankAction title="Advance the queue head" note={`advance_queue_head moves the ${side} head over parked, filled or closed requests, up to the first pending one. Anyone may send it; it moves no funds.`}>
        {m(`${dead} dead seq${dead === 1n ? "" : "s"} at the head (seq ${side === "deposit" ? reserve.state.depositHead : reserve.state.redeemHead})`)}
        <WalletSign label={ixLabel("advance_queue_head")} ix="advance_queue_head" variant="outline" request={dead > 0n ? { kind: "advance_queue_head", queue: side } : null} />
      </CrankAction>
    </>
  );
}

// ── In ──────────────────────────────────────────────────────────────────────

function Deposits({ mode }: { mode: Mode }) {
  const { reserve, ledger } = useLive();
  const q = capitalQueue(reserve.state, ledger);
  const c = reserve.config;
  const [count, setCount] = useState("8");
  const nb = useNavBounds("adm-dep-nav");
  const head = depositHead(withPause(reserve), reserve.state, reserve.coverage, ledger, null, externalStopOf(reserve));
  return (
    <Sub id="money-deposits" title="Capital deposits" badge={<RoleTag role="admin" prefix="filled by the" />}>
      <Contexts>
        <Context who="investor" figure={m(`${q.deposits.length} waiting · ${fmtBrs(reserve.state.pendingDepositsTotal)}`)} href="/capital">
          request_deposit escrows BRS in the FIFO queue (allowlisted wallets).
        </Context>
      </Contexts>
      <Cards>
        <AdminAction title="Fulfil deposits" label="fulfil_deposits" mode={mode} request={nb.bounds ? { kind: "fulfil_deposits", count: Math.min(8, Math.max(1, Number(count) || 1)), navBounds: nb.bounds } : null}>
          <Facts
            now={m(`${q.deposits.length} waiting · head seq ${reserve.state.depositHead}`)}
            bound={m(`max reserve ${fmtBrs(c.caps.maxTvl)} · up to 8 per call`)}
            does="Moves escrowed BRS into the reserve in FIFO order and mints shares at the share price. Allowed in under-coverage; refused while paused or while fulfilment is halted."
          />
          <Grid>
            <TextField id="adm-dep" label="Count" value={count} onChange={setCount} numeric />
            {nb.field}
          </Grid>
          <HeadNote head={head} />
          <Note>The server fills only up to the first request whose owner is off the current allowlist, and refuses when that request is the head: park it first.</Note>
        </AdminAction>
        <ParkAndAdvance side="deposit" mode={mode} head={head} />
        <ConfigCard
          title="Request sizes"
          mode={mode}
          fields={[brsField("minRequest", "Min request (BRS)", c.caps.minRequest), brsField("maxRequest", "Max request (BRS)", c.caps.maxRequest)]}
          build={(v) => {
            const caps: Record<string, bigint> = {};
            for (const k of ["minRequest", "maxRequest"]) if (v[k] !== undefined) caps[k] = v[k] as bigint;
            const bad = capsError({ ...c.caps, ...caps });
            return bad ?? { kind: "set_reserve_config", caps };
          }}
          bound="min request ≤ max request"
          does="Bound every request_deposit and request_redeem."
        />
      </Cards>
    </Sub>
  );
}

function Fees({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const s = reserve.state;
  return (
    <Sub id="money-fees" title="Guarantee fees" badge={<RoleTag role="operator" prefix="booked by the" />}>
      <Contexts>
        <Context who="operator" figure={m(`+${fmtBrs(s.feesInTotal)} · take ${fmtBrs(s.feeTakeTotal)}`)} href="/operator">
          contribute_fees books each fee invoice: the take goes to the treasury, the rest to the reserve, which raises the coverage ceiling (fees_in_total, fee_take_total).
        </Context>
      </Contexts>
      <Cards>
        <ConfigCard
          title="Fee take"
          mode={mode}
          fields={[bpsField("feeTakeBps", "Fee take (bps)", reserve.protocol.feeTakeBps, MAX_FEE_TAKE_BPS)]}
          build={(v) => ({ kind: "set_protocol_config", feeTakeBps: v.feeTakeBps as number })}
          bound={`≤ MAX_FEE_TAKE_BPS = ${MAX_FEE_TAKE_BPS} (30%)`}
          does="MUTAV's share of each guarantee fee. Issuer income goes 100% to the reserve."
        />
      </Cards>
    </Sub>
  );
}

function Income() {
  const { reserve, ledger } = useLive();
  const s = incomeSummary(reserve, ledger.income, 3);
  return (
    <Sub id="money-income" title="BRS issuer income" badge={<RoleTag role="operator" prefix="swept by the" />}>
      <Contexts>
        <Context who="external" figure={m(`${fmtBrs(s.inbox, 2)} in the inbox`)}>
          Nora pays the monthly revenue share in BRS to the income inbox <Explorer value={s.inboxAddress} />. Not yet counted: it counts toward nothing until swept.
        </Context>
        <Context who="operator" figure={m(`+${fmtBrs(s.sweptNet)} · take ${fmtBrs(s.sweptTake)}`)} href="/operator">
          sweep_income moves each statement from the inbox into the reserve, once per reference (income_total, income_take_total).
        </Context>
      </Contexts>
      {s.last.length > 0 && (
        <DataTable label="Last swept statements" head={["Statement", "Gross", "Take", "Net to reserve", "Swept", "Receipt"]}>
          {s.last.map((x) => (
            <tr key={x.address}>
              <td>{m(fmtPeriod(x.period))}</td>
              <td className="num">{m(fmtBrs(x.gross))}</td>
              <td className="num">{m(fmtBrs(x.take))}</td>
              <td className="num">{m(fmtBrs(x.net))}</td>
              <td>{m(x.blockTime !== null ? fmtTime(x.blockTime) : `slot ${x.slot}`)}</td>
              <td><Explorer value={x.address} /></td>
            </tr>
          ))}
        </DataTable>
      )}
    </Sub>
  );
}

const HEX32 = /^[0-9a-f]{64}$/;
const SKIM_NAMES = ["reserve", "pending_deposits", "claims"] as const;

/** A base58 transaction signature (64 bytes: at most 88 characters). */
const SIG = /^[1-9A-HJ-NP-Za-km-z]{64,88}$/;

/**
 * Unsolicited money and backstops (ADR 0024): what `skim` would move, the
 * `unsolicited` balance to book or return (30-day window, R$10 dust booked),
 * and MUTAV's backstop booking (founders' written decision first).
 */
function Unsolicited({ mode }: { mode: Mode }) {
  const { reserve } = useLive();
  const u = reserve.unsolicited;
  const [classify, setClassify] = useState("");
  const [book, setBook] = useState("");
  const [bookRef, setBookRef] = useState("");
  const [backstop, setBackstop] = useState("");
  const [backstopRef, setBackstopRef] = useState("");
  const [ret, setRet] = useState("");
  const [retSig, setRetSig] = useState("");
  const amt = (x: string) => {
    const v = parseBrs(x);
    return v !== null && v > 0n ? v : null;
  };
  const ref = (x: string) => (HEX32.test(x.trim().toLowerCase()) ? x.trim().toLowerCase() : null);
  const surplus = u ? [u.surplus.reserve, u.surplus.pendingDeposits, u.surplus.claims] : [0n, 0n, 0n];
  const c = amt(classify);
  const b = amt(book);
  const bs = amt(backstop);
  const r = amt(ret);
  return (
    <Sub id="money-unsolicited" title="Unsolicited money and backstops" badge={<RoleTag role="admin" prefix="booked or returned by the" />}>
      <Note>
        {m(`unsolicited: ${fmtBrs(u?.balance ?? 0n)} · inbox: ${fmtBrs(reserve.incomeInbox.amount)}`)} Outside NAV until booked. Return within 30 days to the original sender if asked (after screening); otherwise book it. Below R$10 is booked directly.
      </Note>
      <Cards>
        {SKIM_NAMES.map((name, i) => (
          <CrankAction key={name} title={`Skim ${name}`} note={`skim moves BRS sent straight to ${name} above its tracked total into unsolicited. Anyone may send it; it moves nothing out of the program.`}>
            {m(`${fmtBrs(surplus[i]!)} untracked`)}
            <WalletSign label={ixLabel("skim")} ix="skim" variant="outline" request={surplus[i]! > 0n ? { kind: "skim", account: i as 0 | 1 | 2 } : null} />
          </CrankAction>
        ))}
        <AdminAction title="Classify inbox money" label="classify_unsolicited" mode={mode} request={c ? { kind: "classify_unsolicited", amount: c } : null} note="Only after the operator swept every issuer statement of the period: issuer income is never classified.">
          <TextField id="adm-classify" label="Amount (BRS)" value={classify} onChange={setClassify} numeric />
        </AdminAction>
        <AdminAction title="Book unsolicited money" label="book_unsolicited" mode={mode} request={b && ref(bookRef) ? { kind: "book_unsolicited", amount: b, refHash: ref(bookRef)!, backstop: false } : null} note="Raises NAV for every holder; no shares, no fee take. Refused while only the locked minimum shares exist.">
          <Grid>
            <TextField id="adm-book-amount" label="Amount (BRS)" value={book} onChange={setBook} numeric />
            <TextField id="adm-book-ref" label="Ref hash (hex): sha256(&quot;mutav:unsolicited:&quot; ‖ base58 transfer signature)" value={bookRef} onChange={setBookRef} hint={bookRef && !ref(bookRef) ? "64 hex characters" : undefined} />
          </Grid>
        </AdminAction>
        <AdminAction title="Book a MUTAV backstop" label="book_unsolicited" mode={mode} request={bs && ref(backstopRef) ? { kind: "book_unsolicited", amount: bs, refHash: ref(backstopRef)!, backstop: true } : null} note="MUTAV money, no shares. Needs both founders' written decision first; the ref hash is sha256(&quot;mutav:backstop:&quot; ‖ hex sha256 of the record). Accepted during a wind-down too. Disclosed on the transparency page.">
          <Grid>
            <TextField id="adm-backstop-amount" label="Amount (BRS)" value={backstop} onChange={setBackstop} numeric />
            <TextField id="adm-backstop-ref" label="Ref hash (hex): sha256(&quot;mutav:backstop:&quot; ‖ hex sha256 of the decision record)" value={backstopRef} onChange={setBackstopRef} hint={backstopRef && !ref(backstopRef) ? "64 hex characters" : undefined} />
          </Grid>
        </AdminAction>
        <AdminAction
          title="Return unsolicited BRS"
          label="return_unsolicited"
          mode={mode}
          request={r && SIG.test(retSig.trim()) ? { kind: "return_unsolicited", source: "unsolicited", amount: r, transferSig: retSig.trim() } : null}
          note="Sends it to MUTAV's compliance account (General · Destinations; the program accepts no other), which screens the sender and refunds off-chain within 30 days. The server reads the original transfer and checks it brought at least the amount in, at most 30 days ago; ref_hash is sha256 of the signature. Shares, foreign tokens and SOL go through the same instruction, composed by hand."
        >
          <Grid>
            <TextField id="adm-ret-amount" label="Amount (BRS)" value={ret} onChange={setRet} numeric />
            <TextField id="adm-ret-sig" label="Signature of the original transfer" value={retSig} onChange={setRetSig} hint={retSig && !SIG.test(retSig.trim()) ? "a base58 transaction signature" : undefined} />
          </Grid>
        </AdminAction>
      </Cards>
    </Sub>
  );
}

// ── Out ─────────────────────────────────────────────────────────────────────

function Redemptions({ mode }: { mode: Mode }) {
  const { reserve, ledger } = useLive();
  const q = capitalQueue(reserve.state, ledger);
  const [count, setCount] = useState("8");
  const [maxAssets, setMaxAssets] = useState("");
  const nb = useNavBounds("adm-red-nav");
  const max = parseBrs(maxAssets);
  const head = redeemHead(withPause(reserve), reserve.state, reserve.coverage, ledger, max, reserve.external);
  return (
    <Sub id="money-redemptions" title="Redemptions" badge={<RoleTag role="admin" prefix="filled by the" />}>
      <Contexts>
        <Context who="investor" figure={m(`${q.redeems.length} waiting · ${fmtShares(reserve.state.pendingRedeemShares)} shares`)} href="/capital">
          request_redeem escrows shares in the FIFO queue; the owner later claims the BRS with claim_assets.
        </Context>
      </Contexts>
      <Cards>
        <AdminAction title="Fulfil redemptions" label="fulfil_redeems" mode={mode} request={nb.bounds ? { kind: "fulfil_redeems", count: Math.min(8, Math.max(1, Number(count) || 1)), maxAssets: max ?? (1n << 64n) - 1n, navBounds: nb.bounds } : null}>
          <Facts
            now={m(`${q.redeems.length} waiting · free capital ${fmtBrs(reserve.coverage.freeCapital)}`)}
            bound={m("each fill ≤ free capital · whole requests only · up to 8 per call")}
            does="Pays redemptions in FIFO order at the share price, from free capital only (the coverage gate). Frozen in under-coverage and while paused or halted; a head that does not fit stops the batch."
          />
          <Grid>
            <TextField id="adm-red" label="Count" value={count} onChange={setCount} numeric />
            <TextField id="adm-max" label="Max BRS (blank = no limit)" value={maxAssets} onChange={setMaxAssets} numeric />
            {nb.field}
          </Grid>
          <HeadNote head={head} />
        </AdminAction>
        <ParkAndAdvance side="redeem" mode={mode} head={head} />
      </Cards>
    </Sub>
  );
}

export function Claims({ mode }: { mode: Mode }) {
  const { reserve, ledger } = useLive();
  const c = reserve.config;
  const cap = claimCap(c, reserve.state, reserve.now);
  const overCap = claimsTimeline(ledger, c.caps.maxClaimPerCall).filter((x) => x.stage === "needs_approval" || x.stage === "approved");
  const waiting = overCap.filter((x) => x.stage === "needs_approval" && x.agencyKey !== null && x.agencySeq !== null).sort((a, b) => (a.filedAt < b.filedAt ? -1 : a.filedAt > b.filedAt ? 1 : 0));
  const batch = waiting.slice(0, MAX_APPROVALS_PER_PROPOSAL);
  const unpaid = claimsTimeline(ledger, c.caps.maxClaimPerCall).filter((x) => isUnpaid(x.stage));
  return (
    <Sub id="money-claims" title="Claim payments" badge={<RoleTag role="operator" prefix="paid by the" />}>
      <Contexts>
        <Context who="operator" figure={m(`−${fmtBrs(reserve.state.claimsPaidTotal)} · ${fmtBrs(cap.paid)} this window`)} href="/operator">
          pay_claim sends BRS to the payments account within the claim caps (claims_paid_total); never blocked by required coverage or pause.
        </Context>
        <Context who="anyone" href="/reserve/claims" linkLabel="/reserve/claims">
          The claims timeline (filed → paid → settled) is public.
        </Context>
      </Contexts>
      <Cards>
        <ConfigCard
          title="Claim-payment caps"
          mode={mode}
          fields={[brsField("maxClaimPerCall", "Max per call (BRS)", c.caps.maxClaimPerCall), brsField("maxClaimPerPeriod", "Max per 31 days (BRS)", c.caps.maxClaimPerPeriod)]}
          build={(v) => {
            const caps: Record<string, bigint> = {};
            for (const k of ["maxClaimPerCall", "maxClaimPerPeriod"]) if (v[k] !== undefined) caps[k] = v[k] as bigint;
            return { kind: "set_reserve_config", caps };
          }}
          bound="BRS amounts"
          does="Bound what the operator key can pay: per pay_claim and over any 31 days (a sliding window, ADR 0019). They bound a compromised key, not MUTAV's liability; a payment above the per-call one needs the admin's approve_claim below. An approved payment skips both caps but counts in the 31 days (ADR 0039), so a large claim needs no cap raise."
        />
      </Cards>
      {unpaid.length > 0 && (
        <Cards>
          {unpaid.map((x) => (
            <AdminAction
              key={`w-${x.filing}`}
              title={`Withdraw claim ${x.guaranteeId.slice(0, 8)}… · ${x.leg}`}
              label="withdraw_filing"
              mode={mode}
              request={x.agencyKey !== null && x.agencySeq !== null ? { kind: "withdraw_filing", agencyKey: x.agencyKey, agencySeq: x.agencySeq, filing: x.filing } : null}
            >
              <Facts
                now={m(`${CLAIM_STAGE_LABEL[x.stage]} · provision ${fmtBrs(x.provision)} · filed ${fmtTime(x.filedAt)}`)}
                bound={m("a filed, unpaid claim; at its provision and revision")}
                does="The reverse gear (ADR 0038 d5): releases exactly this claim's provision from the guarantee, its agency book and the reserve, and pays nothing. For a notice filed in error or withdrawn by the agency."
              />
            </AdminAction>
          ))}
        </Cards>
      )}
      {overCap.length === 0 ? (
        <Note>No filed claim above the operator&apos;s limit per payment ({fmtBrs(c.caps.maxClaimPerCall)}).</Note>
      ) : (
        <Cards>
          {batch.length > 1 && (
            <AdminAction
              title={`Approve the day's claims (${batch.length}${waiting.length > batch.length ? ` of ${waiting.length}` : ""})`}
              label="approve_claims"
              mode={mode}
              request={{ kind: "approve_claims", claims: batch.map((x) => ({ agencyKey: x.agencyKey!, agencySeq: x.agencySeq!, filing: x.filing })) }}
            >
              <Facts
                now={m(`${waiting.length} claim(s) wait for an approval · ${fmtBrs(batch.reduce((t, x) => t + x.provision, 0n))} in this proposal`)}
                bound={m(`at most ${MAX_APPROVALS_PER_PROPOSAL} approve_claim per proposal (the create transaction's size); each at its provision and revision`)}
                does="One Squads proposal with an approve_claim for each claim below, oldest first: the daily batch. verify-proposal lists every approval and the total. Propose again for the rest."
              />
            </AdminAction>
          )}
          {overCap.map((x) => {
            // The same preview as /operator's pay_claim bound: waiting only while the approval is over the cap and not ready yet.
            const readyAt = approvalReadyAt(x.approvedAt, reserve.protocol.configDelaySecs);
            const notReady = claimCapRefusal(cap, x.provision, x.approvedAmount, readyAt, reserve.now) === "ApprovalNotReady";
            return (
              <AdminAction
                key={x.filing}
                title={`Approve claim ${x.guaranteeId.slice(0, 8)}… · ${x.leg}`}
                label="approve_claim"
                mode={mode}
                request={(x.stage === "needs_approval" || (notReady && readyAt === null)) && x.agencyKey !== null && x.agencySeq !== null ? { kind: "approve_claim", agencyKey: x.agencyKey, agencySeq: x.agencySeq, filing: x.filing } : null}
              >
                <Facts
                  now={m(`${CLAIM_STAGE_LABEL[x.stage]} · provision ${fmtBrs(x.provision)} · filed ${fmtTime(x.filedAt)}`)}
                  bound={m(`amount = the provision · its revision · ${fmtBrs(cap.remaining)} left of ${fmtBrs(cap.perPeriod)} in the last 31 days`)}
                  does="Approves the exact amount this claim pays above the operator's limit per payment (ADR 0021); the operator then sends pay_claim. The admin approves the amount, not the merits. The approved payment skips the 31-day cap but is booked in it (ADR 0039): no cap raise is needed, and it leaves less room for the operator's own payments. If it does not fit, it pays after the config delay, and the pauser or a guardian may veto it."
                />
                {notReady &&
                  (readyAt === null ? (
                    <Note tone="warn">Over the 31-day cap, and this approval carries no approval time (it was made before ADR 0039): it cannot pay until it is approved again. The new approval pays after the config delay.</Note>
                  ) : (
                    <Note tone="dim">Over the 31-day cap: pays from {fmtTime(readyAt)} (the config delay, ADR 0039). The pauser or a guardian may veto the approval until then.</Note>
                  ))}
                <Note><Explorer value={x.filing} /></Note>
              </AdminAction>
            );
          })}
        </Cards>
      )}
    </Sub>
  );
}

// ── Section ─────────────────────────────────────────────────────────────────

const Divider = ({ children }: { children: string }) => (
  <p className="font-mono" style={{ fontSize: 11, letterSpacing: "0.08em", textTransform: "uppercase", color: "var(--color-text-3)", margin: "28px 0 0", borderBottom: "1px solid var(--color-border)", paddingBottom: 6 }}>{children}</p>
);

export function Money({ mode }: { mode: Mode }) {
  return (
    <Section
      id="money"
      kicker="Flows"
      title="Money in & out"
      roles={<RoleLine items={[{ role: "admin", prefix: "queue filled and settings set by the" }, { role: "operator", prefix: "fees, income and claims by the" }, { role: "investor", prefix: "requests by the" }]} />}
    >
      <WhatThis>Each flow into and out of the reserve, with the settings that govern it. Steps signed by the Operator or a capital provider are context, linked to where they happen; full charts are on <Link href="/reserve/capital" className="ext-link">/reserve/capital</Link>.</WhatThis>
      <Divider>In</Divider>
      <Deposits mode={mode} />
      <Fees mode={mode} />
      <Income />
      <Unsolicited mode={mode} />
      <Divider>Out</Divider>
      <Redemptions mode={mode} />
      <Claims mode={mode} />
    </Section>
  );
}
