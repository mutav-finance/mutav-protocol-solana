"use client";

/**
 * One strip on every /reserve tab while something is stopped (paused, frozen,
 * under-covered, queue fills halted) or the newest read failed: what is
 * stopped, and the chain time of the snapshot on screen. Renders nothing when
 * all is fine. The chain stores no "since" for a pause, so none is shown.
 */
import { fmtTime } from "@/lib/format";
import { reserveStatus, type ReserveView } from "@/lib/view";

export function StateBanner({ r, read }: { r: Pick<ReserveView, "protocol" | "state" | "token" | "payments" | "now">; read?: "busy" | "failed" }) {
  const s = reserveStatus(r);
  if (s.fine && !read) return null;
  return (
    <div role="status" className="bg-(--color-surface) font-body text-(--color-text) flex flex-col gap-1 border px-6 py-3 text-[13px]" style={s.fine ? undefined : { borderColor: "var(--color-error)" }}>
      {!s.fine && <span>{s.text}</span>}
      <span className="text-(--color-text-2)">
        {read ? `${read === "busy" ? "The chain is busy" : "The last read failed"}: showing the snapshot of ${fmtTime(r.now)}, retrying.` : `As of the snapshot of ${fmtTime(r.now)}.`}
      </span>
    </div>
  );
}
