import { useEffect, useLayoutEffect, useRef } from "react";
import { autocompletion, completionKeymap, type Completion, type CompletionContext } from "@codemirror/autocomplete";
import { EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap, placeholder as placeholderExt } from "@codemirror/view";
import type { ColumnInfo } from "@/lib/api";

const WORDS = ["AND", "OR", "NOT", "IN", "LIKE", "ILIKE", "BETWEEN", "IS NULL", "IS NOT NULL", "TRUE", "FALSE", "NULL", "EXISTS", "CASE", "WHEN", "THEN", "ELSE", "END", "LOWER(", "UPPER(", "LENGTH(", "COALESCE(", "ABS(", "COUNT("];

interface Props {
  value: string;
  onChange: (text: string) => void;
  /** Enter, with no suggestion open. */
  onSubmit: () => void;
  /** Escape, with no suggestion open. */
  onEscape: () => void;
  /** The table's columns, offered as suggestions. */
  columns: ColumnInfo[];
  placeholder: string;
  label: string;
  /** Words offered besides the column names. */
  words?: string[];
}

/**
 * A one-line SQL condition box that suggests the table's column names and common
 * keywords while you type. Enter runs it; with a suggestion open, Enter picks it.
 */
export function ConditionInput({ value, onChange, onSubmit, onEscape, columns, placeholder, label, words = WORDS }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const live = useRef({ onChange, onSubmit, onEscape, columns, words });
  useLayoutEffect(() => {
    live.current = { onChange, onSubmit, onEscape, columns, words };
  });

  useEffect(() => {
    if (!host.current) return;
    const source = (ctx: CompletionContext) => {
      const word = ctx.matchBefore(/[\w$.]*/);
      if (!word || (word.from === word.to && !ctx.explicit)) return null;
      const cols: Completion[] = live.current.columns.map((c) => ({
        label: c.name,
        type: "property",
        detail: c.data_type.toLowerCase(),
        // Names that are not plain words are quoted so they still work in a condition.
        apply: /^[A-Za-z_][\w$]*$/.test(c.name) ? c.name : `"${c.name.replace(/"/g, '""')}"`,
        boost: 2,
      }));
      const extra: Completion[] = live.current.words.map((w) => ({ label: w, type: "keyword" }));
      return { from: word.from, options: [...cols, ...extra], validFor: /^[\w$.]*$/ };
    };
    const v = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: value,
        extensions: [
          // One line only: a pasted newline becomes a space.
          EditorState.transactionFilter.of((tr) => {
            if (!tr.docChanged || tr.newDoc.lines <= 1) return tr;
            const text = tr.newDoc.toString().replace(/\r?\n/g, " ");
            return { changes: { from: 0, to: tr.startState.doc.length, insert: text }, selection: { anchor: Math.min(tr.newSelection.main.head, text.length) } };
          }),
          autocompletion({ override: [source], icons: false, defaultKeymap: false }),
          Prec.highest(
            keymap.of([
              ...completionKeymap,
              { key: "Enter", run: () => (live.current.onSubmit(), true) },
              { key: "Escape", run: () => (live.current.onEscape(), true) },
            ]),
          ),
          placeholderExt(placeholder),
          EditorView.contentAttributes.of({ "aria-label": label, spellcheck: "false" }),
          EditorView.updateListener.of((u) => u.docChanged && live.current.onChange(u.state.doc.toString())),
          EditorView.theme({
            "&": { backgroundColor: "transparent", fontSize: "12px" },
            "&.cm-focused": { outline: "none" },
            ".cm-scroller": { fontFamily: "var(--font-mono)", overflow: "hidden", lineHeight: "calc(var(--control-h) - 2px)" },
            ".cm-content": { padding: "0", caretColor: "var(--text)" },
            ".cm-line": { padding: "0" },
            ".cm-placeholder": { color: "var(--null)" },
            // The suggestion list, in the app's dark colours rather than the editor's white default.
            ".cm-tooltip": { border: "1px solid var(--line-2)", backgroundColor: "var(--k-1b1f27)", color: "var(--text)" },
            ".cm-tooltip.cm-tooltip-autocomplete": { fontFamily: "var(--font-mono)", minWidth: "260px" },
            // The same selector as CodeMirror's own, which sets the list's padding to 0, so this wins; the space keeps the rows off the border.
            ".cm-tooltip.cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", maxHeight: "240px", padding: "4px" },
            ".cm-tooltip-autocomplete ul li": { height: "26px", lineHeight: "26px", padding: "0 10px", borderRadius: "4px" },
            ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: "var(--k-1f2a3d)", color: "var(--text)" },
            ".cm-completionDetail": { color: "var(--muted)", fontStyle: "normal", marginLeft: "auto", paddingLeft: "16px" },
            ".cm-completionMatchedText": { textDecoration: "none", color: "var(--accent)", fontWeight: "600" },
          }),
        ],
      }),
    });
    view.current = v;
    return () => v.destroy();
    // The editor is made once; later values reach it through the effect below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A change from outside (Clear, a reset) replaces the text.
  useEffect(() => {
    const v = view.current;
    if (v && v.state.doc.toString() !== value) v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: value } });
  }, [value]);

  return <div className="condition-input" ref={host} />;
}
