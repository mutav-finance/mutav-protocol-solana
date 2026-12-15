"use client";

/**
 * /reserve · Verify · Reviews: each published review as a dated row, linked
 * to its report. Leads with the plain status: the program is unaudited. The
 * rows are `lib/reviews.ts`, a copy of the index in `docs/reviews/`.
 */
import { Mono } from "@/components/Mono";
import { Section } from "@/components/Section";
import { Lead, Table } from "@/components/reserve/sections/shared";
import { REVIEWS, REVIEWS_URL } from "@/lib/reviews";

export function ReviewsSection() {
  return (
    <Section id="reviews" title="Reviews and audits" kicker="Who checked the code" subtitle="Every published review, with its date and report.">
      <div className="flex flex-col gap-4">
        <p className="bg-(--color-surface) m-0 border px-6 py-4">
          <Lead lead="The program is unaudited: no independent audit has been completed yet." className="text-sm">
            The reviews below are internal reviews, not independent audits. An independent audit is planned before mainnet; its auditor and date are not yet chosen.
          </Lead>
        </p>
        <Table label="Reviews" head={["Date", "Review", "Kind", "Status", "Report"]}>
          {REVIEWS.map((x) => (
            <tr key={x.file}>
              <td>
                <Mono dim>{x.date}</Mono>
              </td>
              <td>{x.title}</td>
              <td>Internal review</td>
              <td>{x.status}</td>
              <td>
                <a href={`${REVIEWS_URL}${x.file}`} target="_blank" rel="noopener noreferrer" className="font-mono ext-link" style={{ fontSize: 12 }}>
                  Read ↗
                </a>
              </td>
            </tr>
          ))}
        </Table>
        <p className="font-body text-(--color-text-3) m-0 text-xs leading-relaxed">
          Final: the review is closed. Historical: the report describes the code at the commit it reviewed, which later changed. Each report names the commit it covered; the current status of every finding is in the{" "}
          <a href={`${REVIEWS_URL}README.md`} target="_blank" rel="noopener noreferrer" className="ext-link">
            review index
          </a>
          .
        </p>
      </div>
    </Section>
  );
}
