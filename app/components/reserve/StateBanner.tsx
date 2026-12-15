"use client";

/**
 * One strip on every /reserve tab while something is stopped (paused, frozen,
 * under-covered, queue fills halted) or the newest read failed: what is
 * stopped, and the chain time of the snapshot on screen. Renders nothing when
 * all is fine. The chain stores no "since" for a pause, so none is shown.
 *
 * `composes`: the page builds transactions (/operator, /admin, /capital).
 * There the strip shows only while a read is behind, and says the figures may
 * be out of date; those pages show the stop states themselves.
 */
import { fmtTime } from "@/lib/format";
import type { Behind } from "@/lib/client/use-poll";
import { reserveStatus, type ReserveView } from "@/lib/view";

export function StateBanner({ r, read, composes }: { r: Pick<ReserveView, "protocol" | "state" | "token" | "payments" | "now">; read?: Behind | null; composes?: boolean }) {
  const s = reserveStatus(r);
  const stopped = !s.fine && !composes;
  if (!stopped && !read) return null;
  const cause = read === "busy" ? "The chain is busy" : "The last read failed";
  return (
    <div role="status" className="bg-(--color-surface) font-body text-(--color-text) flex flex-col gap-1 border px-6 py-3 text-[13px]" style={stopped ? { borderColor: "var(--color-error)" } : undefined}>
      {stopped && <span>{s.text}</span>}
      <span className="text-(--color-text-2)">
        {!read
          ? `As of the snapshot of ${fmtTime(r.now)}.`
          : composes
            ? `${cause}: showing the last good read (reserve snapshot of ${fmtTime(r.now)}), retrying. Figures on this page may be out of date: wait for a current read before you sign or export.`
            : `${cause}: showing the snapshot of ${fmtTime(r.now)}, retrying.`}
      </span>
    </div>
  );
}
