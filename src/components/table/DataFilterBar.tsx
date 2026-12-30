import type { ColumnInfo } from "@/lib/api";
import { formatCount } from "@/lib/grid/format";
import { ConditionInput } from "@/components/table/ConditionInput";
import { Button } from "@/components/common/ui";

interface Props {
  columns: ColumnInfo[];
  /** The condition in force, and the one being typed. */
  filter: string;
  filterDraft: string;
  onFilterDraft: (text: string) => void;
  filterError: string | null;
  /** Given while rows are slow to arrive. */
  onStop?: () => void;
  orderDraft: string;
  onOrderDraft: (text: string) => void;
  orderError: string | null;
  /** The ORDER BY text matches the sort in force. */
  orderApplied: boolean;
  /** Rows matching the filter. */
  /** Null while still being counted, or if it could not be. */
  total: number | null;
  counting: boolean;
  onRun: () => void;
  onClearFilter: () => void;
  onClearOrder: () => void;
}

/** The WHERE and ORDER BY boxes above the grid, with Run and Clear. */
export function DataFilterBar({ columns, filter, filterDraft, onFilterDraft, filterError, onStop, orderDraft, onOrderDraft, orderError, orderApplied, total, counting, onRun, onClearFilter, onClearOrder }: Props) {
  return (
    <div className="orderbar">
      <div className="order-field where-field">
        <span className="kw">WHERE</span>
        <ConditionInput
          value={filterDraft}
          onChange={onFilterDraft}
          onSubmit={onRun}
          onEscape={onClearFilter}
          columns={columns}
          label="Filter rows with a condition"
          placeholder="e.g. status = 'active' AND total > 100"
        />
      </div>
      <div className="order-field">
        <span className="kw">ORDER BY</span>
        <ConditionInput
          value={orderDraft}
          onChange={onOrderDraft}
          onSubmit={onRun}
          onEscape={onClearOrder}
          columns={columns}
          words={["ASC", "DESC"]}
          label="Order by"
          placeholder="Type a column, or click a column header"
        />
      </div>
      {onStop && (
        <Button type="button" onClick={onStop}>
          Stop
        </Button>
      )}
      <Button type="button" disabled={filterDraft.trim() === filter && !filterError && orderApplied} onClick={onRun}>
        Run
      </Button>
      <Button type="button" disabled={filterDraft === "" && filter === ""} onClick={onClearFilter}>
        Clear
      </Button>
      {filter && !filterError && <span className="dim filter-note">{total === null ? (counting ? "Counting matches…" : "") : `${formatCount(total)} ${total === 1 ? "row matches" : "rows match"}`}</span>}
      {(orderError ?? filterError) && <span className="filter-error" role="alert">{orderError ?? filterError}</span>}
    </div>
  );
}
