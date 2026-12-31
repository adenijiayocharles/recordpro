import { useEffect, useLayoutEffect, useMemo, useRef, useState, useImperativeHandle, type Ref } from "react";
import { acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab, insertNewline } from "@codemirror/commands";
import { MySQL, PostgreSQL, SQLite, sql, type SQLDialect } from "@codemirror/lang-sql";
import { HighlightStyle, bracketMatching, indentOnInput, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { lintGutter, setDiagnostics, type Diagnostic } from "@codemirror/lint";
import { highlightSelectionMatches } from "@codemirror/search";
import { Compartment, EditorState, Prec, RangeSetBuilder } from "@codemirror/state";
import {
  EditorView,
  drawSelection,
  Decoration,
  ViewPlugin,
  highlightActiveLineGutter,
  highlightWhitespace,
  keymap,
  lineNumbers,
  placeholder,
} from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import type { Driver, QueryError, Schema } from "@/lib/api";
import { defaultSchema } from "@/lib/db/defaultSchema";
import { splitStatements, statementAt } from "@/lib/db/sql";
import { formatSql } from "@/lib/db/formatSql";
import { copyText } from "@/lib/app/clipboard";
import { ContextMenu, type MenuItem } from "@/components/common/ContextMenu";
import { useSettings, type Settings } from "@/lib/app/settings";
import { bindingFor, show } from "@/lib/app/keymap";

/** An error to underline: where it starts is relative to the statement that ran. */
export interface EditorError {
  /** Offset in the document where that statement began. */
  statementFrom: number;
  position: number | null;
  message: string;
  hint: string | null;
}

interface Props {
  initialDoc: string;
  driver: Driver;
  schema: Schema;
  error: EditorError | null;
  onChange: (doc: string) => void;
  /** The database's own syntax check of each statement, without running it. */
  onCheck: (statements: string[]) => Promise<(QueryError | null)[]>;
  /** Run this text; `from` is where it starts in the document. */
  onRun: (text: string, from: number) => void;
  /** Filled in once the editor exists. */
  handle?: Ref<EditorHandle>;
  /** For text that is not run as a script, such as a routine: no Execute or Format. */
  plain?: boolean;
  readOnly?: boolean;
}

// MongoDB and Redis never open a SQL editor; their entries only complete the type.
const DIALECTS: Record<Driver, SQLDialect> = { sqlite: SQLite, postgres: PostgreSQL, mysql: MySQL, mongodb: SQLite, redis: SQLite };

// Colours from the design's Main and Completion screens.
const theme = EditorView.theme(
  {
    "&": { height: "100%", backgroundColor: "var(--bg)", color: "var(--text)", fontSize: "var(--editor-size, 13px)" },
    "&.cm-focused": { outline: "none" },
    ".cm-scroller": { fontFamily: "var(--editor-font, var(--font-mono))", lineHeight: "var(--editor-line, 22px)" },
    ".cm-content": { caretColor: "var(--accent)", padding: "8px 0" },
    ".cm-cursor": { borderLeftColor: "var(--accent)" },
    // Translucent, so a selection drawn behind the line still shows through it.
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--k-1a2030) 55%, transparent)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--k-1a2030)", color: "var(--text-3)" },
    ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--k-5c6370)", border: "none", minWidth: "48px" },
    ".cm-lineNumbers .cm-gutterElement": { padding: "0 12px 0 8px" },
    // CodeMirror's own dark-theme rule is more specific and uses a colour that barely shows, so this one has to insist.
    ".cm-selectionLayer .cm-selectionBackground": { background: "var(--k-264f78) !important" },
    "::selection": { background: "var(--k-264f78)" },
    ".cm-matchingBracket": { backgroundColor: "var(--k-2a3550)", outline: "none" },
    ".cm-placeholder": { color: "var(--null)" },
    ".cm-tooltip": { border: "1px solid var(--line-2)", backgroundColor: "var(--k-1b1f27)", color: "var(--text)" },
    ".cm-tooltip.cm-tooltip-autocomplete": { fontFamily: "var(--font-mono)", minWidth: "300px" },
    // The same selector as CodeMirror's own, which sets the list's padding to 0, so this wins; the space keeps the rows off the border.
            ".cm-tooltip.cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", maxHeight: "260px", padding: "0" },
    ".cm-tooltip-autocomplete ul li": { height: "26px", lineHeight: "26px", padding: "0 6px", borderRadius: "4px" },
    ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: "var(--k-1f2a3d)", color: "var(--text)" },
    ".cm-completionDetail": { color: "var(--muted)", fontStyle: "normal", marginLeft: "auto", paddingLeft: "16px" },
    ".cm-completionMatchedText": { textDecoration: "none", color: "var(--accent)", fontWeight: "600" },
    ".cm-diagnostic-error": { borderLeft: "3px solid var(--error)" },
    ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 28%, transparent)", borderRadius: "2px" },
    ".cm-tooltip-lint": { border: "1px solid var(--k-5a2a33)" },
    ".cm-diagnostic": { padding: "6px 10px", fontFamily: "var(--font-ui)", fontSize: "12px" },
    ".cm-lintRange-error": {
      backgroundImage: "none",
      textDecoration: "underline wavy var(--error)",
      textUnderlineOffset: "3px",
    },
  },
  { dark: true },
);

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.operatorKeyword, t.modifier], color: "var(--k-bb9af7)" },
  { tag: [t.function(t.variableName), t.standard(t.name), t.standard(t.variableName)], color: "var(--k-7dcfff)" },
  { tag: [t.string, t.special(t.string)], color: "var(--k-9ece6a)" },
  { tag: [t.number, t.bool, t.null], color: "var(--k-ff9e64)" },
  { tag: [t.comment, t.lineComment, t.blockComment], color: "var(--k-7d8491)", fontStyle: "italic" },
  { tag: [t.typeName, t.className], color: "var(--k-e0af68)" },
  { tag: [t.operator, t.punctuation], color: "var(--text-3)" },
]);

/** Table and column names for completion, plain and schema-qualified. */
export function completionSchema(schema: Schema): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  const first = defaultSchema(schema);
  for (const s of schema.schemas) {
    for (const tb of s.tables) {
      const cols = tb.columns.map((c) => c.name);
      out[`${s.name}.${tb.name}`] = cols;
      if (s === first) out[tb.name] = cols;
    }
  }
  return out;
}

/** Where a word starting at `pos` ends, so an error underlines the token it names. */
function wordEnd(text: string, pos: number): number {
  const m = /^[\w$]+|^"[^"]*"|^`[^`]*`|^./u.exec(text.slice(pos));
  return pos + (m ? m[0].length : 1);
}

/** The Run and Format shortcuts, which Settings can change. */
type Cmd = { current: (v: EditorView) => boolean };
function editorKeymap(keys: Settings["keys"], run: Cmd, runAll: Cmd, format: Cmd) {
  return Prec.highest(
    keymap.of([
      { key: bindingFor("run", keys), run: (v) => run.current(v) },
      { key: bindingFor("runAll", keys), run: (v) => runAll.current(v) },
      { key: bindingFor("format", keys), run: (v) => format.current(v) },
    ]),
  );
}

/** Show a short message on the line the caret is on, in the same place errors appear. */
function notify(v: EditorView, message: string) {
  const at = Math.min(v.state.selection.main.head, v.state.doc.length);
  v.dispatch(setDiagnostics(v.state, [{ from: at, to: Math.min(at + 1, v.state.doc.length), severity: "warning", message }]));
}

const activeLineMark = Decoration.line({ class: "cm-activeLine" });

/**
 * Highlights the caret's line, but only while nothing is selected. CodeMirror's
 * own version follows the selection's end, so selecting a whole line lit the
 * line below it and hid the selection.
 */
const activeLine = ViewPlugin.fromClass(
  class {
    decorations;
    constructor(view: EditorView) {
      this.decorations = this.build(view);
    }
    update(u: { docChanged: boolean; selectionSet: boolean; view: EditorView }) {
      if (u.docChanged || u.selectionSet) this.decorations = this.build(u.view);
    }
    build(view: EditorView) {
      const b = new RangeSetBuilder<Decoration>();
      let last = -1;
      for (const r of view.state.selection.ranges) {
        if (!r.empty) continue;
        const line = view.lineBlockAt(r.head);
        if (line.from > last) {
          b.add(line.from, line.from, activeLineMark);
          last = line.from;
        }
      }
      return b.finish();
    }
  },
  { decorations: (v) => v.decorations },
);

/** The parts of the editor a person can change in Settings. */
function prefsExtension(p: Settings) {
  return [
    p.lineNumbers ? [lineNumbers(), highlightActiveLineGutter()] : [],
    p.highlightLine ? activeLine : [],
    p.wrapLines ? EditorView.lineWrapping : [],
    p.closeBrackets ? closeBrackets() : [],
    p.showWhitespace ? highlightWhitespace() : [],
    p.autoIndent ? indentOnInput() : Prec.high(keymap.of([{ key: "Enter", run: insertNewline }])),
    indentUnit.of(p.indentWith === "tabs" ? "\t" : " ".repeat(p.indentSize)),
    EditorState.tabSize.of(p.indentSize),
    autocompletion({ icons: false, activateOnTyping: p.suggest, activateOnTypingDelay: p.completionDelay, defaultKeymap: false }),
    Prec.highest(
      keymap.of([
        ...completionKeymap.filter((k) => k.key !== "Enter" || p.acceptWith !== "tab"),
        ...(p.acceptWith === "enter" ? [] : [{ key: "Tab", run: acceptCompletion }]),
      ]),
    ),
    p.ruler > 0
      ? EditorView.theme({
          ".cm-content": {
            backgroundImage: `linear-gradient(to right, transparent calc(6px + ${p.ruler}ch), var(--line-2) calc(6px + ${p.ruler}ch), var(--line-2) calc(7px + ${p.ruler}ch), transparent calc(7px + ${p.ruler}ch))`,
          },
        })
      : [],
    p.cursor === "line"
      ? []
      : EditorView.theme({
          ".cm-cursor, .cm-dropCursor": p.cursor === "block" ? { borderLeft: "none", width: "0.6em", backgroundColor: "var(--accent)", opacity: 0.55 } : { borderLeft: "none", width: "0.6em", borderBottom: "2px solid var(--accent)" },
        }),
  ];
}

/** What the console's own buttons can ask the editor. */
export interface EditorHandle {
  /** What the run shortcut would run now, or null for an empty editor. */
  current: () => { text: string; from: number } | null;
}

export function SqlEditor({ initialDoc, driver, schema, error, onChange, onCheck, onRun, handle, plain = false, readOnly = false }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const language = useRef(new Compartment());
  const prefs = useRef(new Compartment());
  const runKey = useRef(new Compartment());
  const hereRef = useRef<EditorHandle["current"]>(() => null);
  useImperativeHandle(handle, () => ({ current: () => hereRef.current() }), []);
  const runHereRef = useRef<(v: EditorView) => boolean>(() => false);
  const runMenuRef = useRef<(v: EditorView) => boolean>(() => false);
  const runAllRef = useRef<(v: EditorView) => boolean>(() => false);
  const checkRef = useRef(onCheck);
  const scheduleRef = useRef<(v: EditorView) => void>(() => undefined);
  /** True while a run's error is on screen; a check never covers it. */
  const runErrorShown = useRef(false);
  const driverRef = useRef(driver);
  const formatRef = useRef<(v: EditorView) => boolean>(() => false);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[]; close: () => void } | null>(null);
  const settings = useSettings();
  const settingsRef = useRef(settings);
  const runRef = useRef(onRun);
  const changeRef = useRef(onChange);
  // Kept current after each render, ahead of the effects below that read them.
  useLayoutEffect(() => {
    settingsRef.current = settings;
    driverRef.current = driver;
    runRef.current = onRun;
    checkRef.current = onCheck;
    changeRef.current = onChange;
  });

  const languageExt = useMemo(
    () =>
      sql({
        dialect: DIALECTS[driver],
        schema: completionSchema(schema),
        defaultSchema: defaultSchema(schema)?.name,
        upperCaseKeywords: settings.keywordCase === "upper",
      }),
    [driver, schema, settings.keywordCase],
  );

  useEffect(() => {
    // The menu's Execute always takes what is selected; the shortcut follows the setting.
    const statementHere = (v: EditorView, explicit = false) => {
      const { from, to } = v.state.selection.main;
      const doc = v.state.doc.toString();
      if (from !== to && (explicit || settingsRef.current.runSelection)) return { text: doc.slice(from, to), from };
      const span = statementAt(doc, from);
      return span ? { text: doc.slice(span.from, span.to), from: span.from } : null;
    };
    const runHere = (v: EditorView, explicit = false) => {
      const here = statementHere(v, explicit);
      if (here) runRef.current(here.text, here.from);
      return true;
    };
    runHereRef.current = (v) => runHere(v);
    runMenuRef.current = (v) => runHere(v, true);
    runAllRef.current = (v) => {
      const doc = v.state.doc.toString();
      if (doc.trim()) runRef.current(doc, 0);
      return true;
    };

    // Syntax errors while typing: a moment after the last key press, the database
    // parses each statement that has not been checked yet. Answers are kept by
    // statement text, so an edit only sends the statements it changed.
    const cache = new Map<string, QueryError | null>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let version = 0;
    const MAX_DOC = 200_000;
    const live = async (v: EditorView, mine: number) => {
      const doc = v.state.doc.toString();
      const spans = (doc.length > MAX_DOC ? [] : splitStatements(doc).slice(0, 50)).map((sp) => ({ ...sp, text: doc.slice(sp.from, sp.to) }));
      const fresh = [...new Set(spans.map((sp) => sp.text).filter((t) => !cache.has(t)))];
      if (fresh.length) {
        let answers: (QueryError | null)[];
        try {
          answers = await checkRef.current(fresh);
        } catch {
          return; // a check that cannot be made shows nothing
        }
        if (mine !== version || view.current !== v) return; // typing went on
        if (cache.size > 300) cache.clear();
        fresh.forEach((t, i) => cache.set(t, answers[i] ?? null));
      }
      if (runErrorShown.current) return;
      const diagnostics: Diagnostic[] = [];
      for (const sp of spans) {
        const e = cache.get(sp.text);
        if (!e) continue;
        const at = sp.from + Math.min(e.position ?? 0, sp.text.length);
        diagnostics.push({
          from: at,
          to: Math.min(doc.length, Math.max(wordEnd(doc, at), at + 1)),
          severity: "error",
          message: e.hint ? `${e.message}\n${e.hint}` : e.message,
        });
      }
      v.dispatch(setDiagnostics(v.state, diagnostics));
    };
    scheduleRef.current = (v) => {
      clearTimeout(timer);
      const mine = ++version;
      if (!settingsRef.current.liveCheck) return;
      timer = setTimeout(() => void live(v, mine), 600);
    };
    formatRef.current = (v) => {
      if (plain) return true;
      const { from, to } = v.state.selection.main;
      const whole = from === to;
      const [a, b] = whole ? [0, v.state.doc.length] : [from, to];
      const text = v.state.sliceDoc(a, b);
      if (!text.trim()) return true;
      const s = settingsRef.current;
      formatSql(text, { driver: driverRef.current, upper: s.keywordCase === "upper", indent: s.indentWith === "tabs" ? "tab" : s.indentSize })
        .then((out) => {
          // The text moved on while formatting: leave it alone.
          if (v.state.sliceDoc(a, b) !== text || out === text) return;
          const caret = whole ? Math.min(from, out.length) : a + out.length;
          v.dispatch({ changes: { from: a, to: b, insert: out }, selection: whole ? { anchor: caret } : { anchor: a, head: a + out.length }, userEvent: "input.format", scrollIntoView: true });
        })
        .catch((e) => notify(v, e instanceof Error ? e.message : "Could not format this SQL"));
      return true;
    };
    const menuItems = (v: EditorView, selected: boolean, blank: boolean): MenuItem[] => {
    const sel = () => v.state.sliceDoc(v.state.selection.main.from, v.state.selection.main.to);
    const items: MenuItem[] = [
      { label: selected ? "Execute selection" : "Execute", disabled: blank, hint: blank ? "Write a statement first" : undefined, onSelect: () => runMenuRef.current(v) },
      ...(splitStatements(v.state.doc.toString()).length > 1
        ? [{ label: "Execute all", hint: show(bindingFor("runAll", settingsRef.current.keys)), onSelect: () => runAllRef.current(v) } as MenuItem]
        : []),
      { separator: true },
      {
        label: "Cut",
        disabled: !selected,
        onSelect: () => {
          void copyText(sel()).then((ok) => (ok ? v.dispatch(v.state.replaceSelection("")) : notify(v, "The clipboard is not available")));
        },
      },
      { label: "Copy", disabled: !selected, onSelect: () => void copyText(sel()).then((ok) => ok || notify(v, "The clipboard is not available")) },
      {
        label: "Paste",
        onSelect: () => {
          navigator.clipboard
            ?.readText()
            .then((text) => v.dispatch({ ...v.state.replaceSelection(text), scrollIntoView: true, userEvent: "input.paste" }))
            .catch(() => notify(v, "Paste was blocked. Use the paste shortcut instead."));
        },
      },
      { label: "Select all", onSelect: () => v.dispatch({ selection: { anchor: 0, head: v.state.doc.length } }) },
      { separator: true },
      { label: selected ? "Format selection" : "Format SQL", disabled: blank, onSelect: () => formatRef.current(v) },
    ];
    if (!plain) return items;
    // From Cut up to Select all: what a text box offers.
    return items.slice(items.findIndex((i) => "label" in i && i.label === "Cut"), -2);
  };
    const state = EditorState.create({
      doc: initialDoc,
      extensions: [
        prefs.current.of(prefsExtension(settingsRef.current)),
        drawSelection(),
        history(),
        bracketMatching(),
        highlightSelectionMatches(),
        lintGutter(),
        EditorView.domEventHandlers({
          contextmenu: (e, v) => {
            e.preventDefault();
            const { from, to } = v.state.selection.main;
            const items = menuItems(v, from !== to, !v.state.doc.toString().trim());
            setMenu({ x: e.clientX, y: e.clientY, items, close: () => (setMenu(null), v.focus()) });
            return true;
          },
        }),
        language.current.of(languageExt),
        syntaxHighlighting(highlight),
        placeholder(plain ? "" : `Write SQL here. ${show(bindingFor("run", settingsRef.current.keys))} runs the statement under the cursor.`),
        EditorState.readOnly.of(readOnly),
        theme,
        runKey.current.of(editorKeymap(settingsRef.current.keys, runHereRef, runAllRef, formatRef)),
        keymap.of([...closeBracketsKeymap, ...historyKeymap, indentWithTab, ...defaultKeymap]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) {
            changeRef.current(u.state.doc.toString());
            // Positions in an old run error no longer mean anything once text moves.
            // Marks from a check move with the text until the next check replaces them.
            if (runErrorShown.current) {
              runErrorShown.current = false;
              u.view.dispatch(setDiagnostics(u.state, []));
            }
            scheduleRef.current(u.view);
          }
        }),
      ],
    });
    const v = new EditorView({ state, parent: host.current! });
    view.current = v;
    scheduleRef.current(v);
    hereRef.current = () => statementHere(v);
    return () => {
      hereRef.current = () => null;
      clearTimeout(timer);
      version++;
      v.destroy();
      view.current = null;
    };
    // The editor is created once per tab; later changes go through compartments.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const v = view.current;
    if (!v) return;
    v.dispatch({ effects: [prefs.current.reconfigure(prefsExtension(settings)), runKey.current.reconfigure(editorKeymap(settings.keys, runHereRef, runAllRef, formatRef))] });
    // Turning the check off takes its marks away; turning it on checks now.
    if (!settings.liveCheck && !runErrorShown.current) v.dispatch(setDiagnostics(v.state, []));
    scheduleRef.current(v);
  }, [settings]);

  useEffect(() => {
    view.current?.dispatch({ effects: language.current.reconfigure(languageExt) });
  }, [languageExt]);

  useEffect(() => {
    const v = view.current;
    if (!v) return;
    let diagnostics: Diagnostic[] = [];
    if (error) {
      const doc = v.state.doc.toString();
      const at = error.position == null ? null : Math.min(error.statementFrom + error.position, doc.length);
      const from = at ?? error.statementFrom;
      const to = at == null ? Math.min(doc.length, from + 1) : Math.max(wordEnd(doc, at), Math.min(doc.length, at + 1));
      diagnostics = [
        {
          from: Math.min(from, doc.length),
          to: Math.max(Math.min(to, doc.length), Math.min(from + 1, doc.length)),
          severity: "error",
          message: error.hint ? `${error.message}\n${error.hint}` : error.message,
        },
      ];
    }
    runErrorShown.current = diagnostics.length > 0;
    v.dispatch({ effects: diagnostics.length ? EditorView.scrollIntoView(diagnostics[0].from, { y: "nearest", yMargin: 24 }) : [] });
    v.dispatch(setDiagnostics(v.state, diagnostics));
    // With no run error, show the marks from checking again (answers are kept, so this is quick).
    if (!diagnostics.length) scheduleRef.current(v);
  }, [error]);

  return (
    <>
      <div className="sql-editor" ref={host} />
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menu.items}
          onClose={menu.close}
        />
      )}
    </>
  );
}
