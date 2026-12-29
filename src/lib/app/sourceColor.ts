import type { ConnectionConfig } from "@/lib/api";

/** The colours a data source can be given, each one a theme colour so it reads on every theme. */
export const SOURCE_COLORS = [
  { id: "red", label: "Red", value: "var(--k-f7768e)" },
  { id: "orange", label: "Orange", value: "var(--k-ff9e64)" },
  { id: "yellow", label: "Yellow", value: "var(--k-e0af68)" },
  { id: "green", label: "Green", value: "var(--k-9ece6a)" },
  { id: "blue", label: "Blue", value: "var(--k-7aa2f7)" },
  { id: "purple", label: "Purple", value: "var(--k-bb9af7)" },
];

/** Undefined for none, and for anything a hand-edited file might hold. */
export const sourceColor = (config: ConnectionConfig | undefined) => SOURCE_COLORS.find((c) => c.id === config?.advanced.color)?.value;

/** Washes a row, tab or chip in the colour: `.tinted` in styles.css reads the variable. */
export const tint = (color: string | undefined) => ({
  className: color ? " tinted" : "",
  style: color ? ({ "--source": color } as React.CSSProperties) : undefined,
});
