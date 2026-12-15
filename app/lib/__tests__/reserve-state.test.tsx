import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { StateBanner } from "@/components/reserve/StateBanner";
import { reserveStatus, type TokenFacts } from "../view";
import { protocol, state } from "./fixtures";

const token = (reserveFrozen = false): TokenFacts => ({ mint: "m", mintOwner: null, freezeAuthority: null, supply: null, reserveFrozen });
const r = (over: { paused?: number; frozen?: boolean; mode?: number; fulfilHalted?: boolean; paymentsFrozen?: boolean } = {}) => ({
  protocol: protocol({ paused: over.paused ?? 0 }),
  state: state({ mode: over.mode ?? 0, fulfilHalted: over.fulfilHalted ?? false }),
  token: token(over.frozen),
  payments: { exists: true, owner: "o", mint: "m", delegate: null, closeAuthority: null, frozen: over.paymentsFrozen ?? false, expectedOwner: null },
  now: 1_797_343_400n,
});

describe("reserveStatus", () => {
  it("reads as fine when nothing is stopped", () => {
    expect(reserveStatus(r())).toEqual({ text: "Nothing paused: guarantees and queue fills run normally.", fine: true });
  });
  it("lists what a pause, under-coverage or a halt stops, and keeps claim payments open", () => {
    expect(reserveStatus(r({ paused: 1 })).text).toBe("Stopped: new guarantees, deposits, redemptions (paused). Claim payments are not stopped.");
    expect(reserveStatus(r({ mode: 1 })).text).toBe("Stopped: new guarantees, redemptions (under-covered). Open: deposits. Claim payments are not stopped.");
    expect(reserveStatus(r({ fulfilHalted: true })).text).toBe("Stopped: new deposits, redemptions (queue fills halted). Open: guarantees. Claim payments are not stopped.");
  });
  it("says a frozen reserve account stops claim payments too, paused or not", () => {
    const frozen = "Nothing can leave the frozen reserve token account, claim payments included.";
    expect(reserveStatus(r({ frozen: true }))).toEqual({ text: `Stopped: new guarantees, deposits, redemptions (reserve token account frozen by the BRS issuer). ${frozen}`, fine: false });
    expect(reserveStatus(r({ frozen: true, paused: 1 })).text).toBe(`Stopped: new guarantees, deposits, redemptions (reserve token account frozen by the BRS issuer; paused). ${frozen}`);
  });
  it("says a frozen payments account stops claim payments, and nothing else", () => {
    const stopped = "Claim payments are stopped: the payments account is frozen and cannot receive them.";
    expect(reserveStatus(r({ paymentsFrozen: true }))).toEqual({ text: stopped, fine: false });
    expect(reserveStatus(r({ paymentsFrozen: true, paused: 1 })).text).toBe(`Stopped: new guarantees, deposits, redemptions (paused). ${stopped}`);
  });
});

describe("<StateBanner>", () => {
  const text = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<[^>]+>/g, " ");
  it("renders nothing while all is fine and the read is current", () => {
    expect(renderToStaticMarkup(<StateBanner r={r()} />)).toBe("");
  });
  it("shows paused with the snapshot's chain time", () => {
    const t = text(<StateBanner r={r({ paused: 1 })} />);
    expect(t).toContain("Stopped: new guarantees, deposits, redemptions (paused).");
    expect(t).toContain("As of the snapshot of 2026-12-15 14:03:20 UTC.");
  });
  it("says a failed read shows a snapshot, even when nothing is stopped", () => {
    expect(text(<StateBanner r={r()} read="failed" />)).toContain("The last read failed: showing the snapshot of 2026-12-15 14:03:20 UTC, retrying.");
    expect(text(<StateBanner r={r()} read="busy" />)).toContain("The chain is busy: showing the snapshot of");
  });
  it("on a page that builds transactions, shows what is stopped too, and says the figures may be out of date when a read is behind", () => {
    expect(renderToStaticMarkup(<StateBanner r={r()} composes />)).toBe("");
    expect(text(<StateBanner r={r({ paused: 1 })} composes />)).toContain("Stopped: new guarantees, deposits, redemptions (paused).");
    expect(text(<StateBanner r={r({ frozen: true })} composes />)).toContain("Nothing can leave the frozen reserve token account, claim payments included.");
    const t = text(<StateBanner r={r({ paymentsFrozen: true })} read="failed" composes />);
    expect(t).toContain("Claim payments are stopped: the payments account is frozen and cannot receive them.");
    expect(t).toContain("The last read failed: showing the last good read (reserve snapshot of 2026-12-15 14:03:20 UTC), retrying.");
    expect(t).toContain("Figures on this page may be out of date: wait for a current read before you sign or export.");
  });
});
