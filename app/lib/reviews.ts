/**
 * The reviews whose reports are published in `docs/reviews/`, newest first,
 * for the Verify tab. Not chain data: a copy of the table in
 * `docs/reviews/README.md`, which a unit test compares row by row
 * (`lib/__tests__/reviews.test.ts`). Every one is an internal review; none is
 * an independent audit.
 */
export const REVIEWS_URL = "https://github.com/mutav-finance/mutav-protocol-solana/blob/main/docs/reviews/";

export type Review = {
  /** As the index gives it: a day, or a range of days. */
  date: string;
  title: string;
  /** The report, in `docs/reviews/`. */
  file: string;
  /** Final: closed. Historical: describes code that later changed. */
  status: "Final" | "Historical";
};

export const REVIEWS: Review[] = [
  { date: "2026-12-09", title: "Internal audit #5, the layout pass", file: "2026-12-internal-audit-5.md", status: "Final" },
  { date: "2026-12-06", title: "Internal audit #4, scale to 200,000 contracts", file: "2026-12-internal-audit-4-scale.md", status: "Historical" },
  { date: "2026-12-01", title: "Internal security audit #3", file: "2026-12-internal-audit-3.md", status: "Final" },
  { date: "2026-11-28", title: "Design review: adjust_cover", file: "2026-11-28-adjust-cover-design-review.md", status: "Final" },
  { date: "2026-10-29", title: "Internal security audit #2", file: "2026-10-internal-audit-2.md", status: "Historical" },
  { date: "2026-10-09 to 2026-10-10", title: "Pre-devnet adversarial review", file: "2026-10-pre-devnet-review.md", status: "Historical" },
];
