import type { Binary, Cell, Infinite } from "@/lib/api";

export const isBinary = (v: unknown): v is Binary => typeof v === "object" && v !== null && "$binary" in v;

export const isInfinite = (v: unknown): v is Infinite => typeof v === "object" && v !== null && "$real" in v;

/** How a binary value reads as text: `0x0AFF`, or only its size when it was too long to be sent. */
export const binaryText = (v: Binary): string => (v.$hex === undefined ? `<${v.$text ? "text" : "binary"} ${v.$binary} bytes>` : `0x${v.$hex}`);

/** A cell as plain text, without NULL handling. */
export const plainText = (v: Exclude<Cell, null>): string => (isBinary(v) ? binaryText(v) : isInfinite(v) ? v.$real : String(v));

/** Column types that hold bytes. PostgreSQL's bytea is not one: it travels as `\x…` text. */
const BYTES = /blob|binary|^bit\b|geometry/i;

const HEX = /^0x((?:[0-9a-f]{2})*)$/i;
const SIZE_ONLY = /^<(?:binary|text) (\d+) bytes>$/;
const CUT_TEXT = /^<text (\d+) bytes>$/;

/**
 * What was typed or pasted into a cell. In a column that holds bytes, or over a
 * binary value, `0x0AFF` means those bytes rather than six characters.
 */
export function fromText(text: string, dataType: string, original: Cell): string | Binary | Infinite {
  // Leaving an infinite number as it was shown keeps it a number.
  if (isInfinite(original) && text === original.$real) return original;
  // Over a cut text value, what is typed is text.
  const overBytes = isBinary(original) && !original.$text;
  // The label of a text value that was never sent is refused in any column.
  const cutText = CUT_TEXT.exec(text);
  if (cutText) return { $binary: Number(cutText[1]) };
  if (!BYTES.test(dataType) && !overBytes) return text;
  // A value that was copied without its bytes stays without them, so saving it is refused.
  const cut = SIZE_ONLY.exec(text);
  if (cut) return { $binary: Number(cut[1]) };
  const m = HEX.exec(text);
  return m ? { $binary: m[1].length / 2, $hex: m[1].toUpperCase() } : text;
}
