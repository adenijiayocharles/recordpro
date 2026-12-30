/** Stroke icon paths. The database, gear and driver shapes are the design's own drawings. */
export const PATHS = {
  database:
    "M4 5c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3zM4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
  gear: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
  search: "M18 11a7 7 0 1 1-14 0 7 7 0 0 1 14 0zM20 20l-4-4",
  plus: "M12 5v14M5 12h14",
  trash: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
  undo: "M9 14 4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3",
  close: "M6 6l12 12M18 6 6 18",
  check: "m5 12 5 5 9-10",
  chevron: "M9 6l6 6-6 6",
  chevronLeft: "M15 6l-6 6 6 6",
  prev: "M15 6l-6 6 6 6",
  next: "M9 6l6 6-6 6",
  reload: "M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5",
  sortUp: "m7 14 5-5 5 5",
  sortDown: "m7 10 5 5 5-5",
  diagram: "M4 4h6v6H4zM14 14h6v6h-6zM10 7h2a2 2 0 0 1 2 2v5",
  compare: "M8 3 4 7l4 4M4 7h13M16 21l4-4-4-4M20 17H7",
  history: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2",
  table: "M3 4h18v16H3zM3 10h18M3 15h18M9 10v10",
  view: "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
  file: "M14 3H6v18h12V7zM14 3v4h4M9 13h6M9 17h4",
  layers: "M3 7l9-4 9 4-9 4zM3 12l9 4 9-4M3 17l9 4 9-4",
  sqlite:
    "M14 3H6v18h12V7zM14 3v4h4M9 13c0-.8 1.3-1.5 3-1.5s3 .7 3 1.5v4c0 .8-1.3 1.5-3 1.5s-3-.7-3-1.5zM9 13c0 .8 1.3 1.5 3 1.5s3-.7 3-1.5",
  columnar: "M5 20V9M10 20V4M15 20v-8M20 20V7M3 20h18",
  document:
    "M8 3H7a2 2 0 0 0-2 2v4l-2 3 2 3v4a2 2 0 0 0 2 2h1M16 3h1a2 2 0 0 1 2 2v4l2 3-2 3v4a2 2 0 0 1-2 2h-1",
  folder: "M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  key: "M14 3a6 6 0 1 1-4.2 10.2L4 19v2H2v-3l6.8-6.8A6 6 0 0 1 14 3zM16 8h.01",
  console: "M4 17l6-6-6-6M12 19h8",
  play: "M7 4l12 8-12 8z",
  edit: "M4 20h4L19 9l-4-4L4 16zM13 7l4 4",
  openRef: "M7 17 17 7M8 7h9v9",
  disconnect: "M9 5v4M15 5v4M7 9h10v3a5 5 0 0 1-10 0zM12 17v4",
} as const;

interface IconProps {
  d: string;
  size?: number;
  color?: string;
  width?: number;
}

export function Icon({ d, size = 16, color = "currentColor", width = 2 }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke={color}
      strokeWidth={width}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      style={{ flex: "none" }}
    >
      <path d={d} />
    </svg>
  );
}
