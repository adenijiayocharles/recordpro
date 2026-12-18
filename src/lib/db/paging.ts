import { formatCount } from "@/lib/grid/format";
// Page arithmetic for MongoDB finds and console results. A page can come back shorter than asked
// for (large documents are cut off), so the next page starts after what really
// arrived, and earlier starts are remembered for going back.

export interface PageInfo {
  /** Documents skipped before this page. */
  skip: number;
  /** Documents on this page. */
  count: number;
  limit: number;
  /** All matching documents, or null if counting took too long. */
  matched: number | null;
  truncated: boolean;
}

export function hasNext({ skip, count, limit, matched, truncated }: PageInfo): boolean {
  if (count === 0) return false;
  if (truncated) return true;
  // Without a count, a full page means there may be more.
  return matched === null ? count >= limit : skip + count < matched;
}

export function rangeText({ skip, count, matched }: Pick<PageInfo, "skip" | "count" | "matched">): string {
  const total = matched === null ? "" : ` of ${formatCount(matched)}`;
  if (count === 0) return `0${total}`;
  return `${formatCount(skip + 1)}–${formatCount(skip + count)}${total}`;
}
