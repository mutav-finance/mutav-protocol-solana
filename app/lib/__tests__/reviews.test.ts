import { describe, expect, it } from "vitest";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { REVIEWS } from "../reviews";

const DOCS = join(__dirname, "..", "..", "..", "docs", "reviews");

/** The index rows that link a report: date, link text, file and the first word of the status. */
const indexed = readFileSync(join(DOCS, "README.md"), "utf8")
  .split("\n")
  .flatMap((line) => {
    const m = /^\| ([^|]+?) \| \[([^\]]+)\]\(([^)]+)\)[^|]*\|[^|]*\| (\w+)/.exec(line);
    return m ? [{ date: m[1], title: m[2]!.replaceAll("`", ""), file: m[3], status: m[4] }] : [];
  });

describe("the reviews listed on Verify", () => {
  it("match the table in docs/reviews/README.md, row by row", () => {
    expect(indexed.length).toBeGreaterThan(0);
    expect(REVIEWS).toEqual(indexed);
  });

  it("link only reports that exist", () => {
    for (const r of REVIEWS) expect(existsSync(join(DOCS, r.file)), r.file).toBe(true);
  });
});
