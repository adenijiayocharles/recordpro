/**
 * A decorative picture for the bottom of the Welcome screen: a table of rows, the tables it links to,
 * and a chart of the result. Drawn with the theme's own colours (classes in styles.css), so it follows
 * every theme. It carries no information, so assistive technology skips it.
 */
const ROWS = [
  { chip: "int", w: [52, 86, 40] },
  { chip: "money", w: [64, 70, 52], hot: true },
  { chip: "text", w: [44, 94, 34] },
  { chip: "enum", w: [58, 62, 46] },
  { chip: "time", w: [48, 80, 38] },
];
const BARS = [34, 52, 44, 70, 58, 84, 76];

export function WelcomeArt() {
  return (
    <svg className="welcome-art" viewBox="0 0 880 230" role="presentation" aria-hidden="true" focusable="false">
      {/* The links between the three parts, behind them. */}
      <g className="art-link">
        <path d="M312 92 C 352 92, 352 60, 392 60" />
        <path d="M312 120 C 352 120, 352 128, 392 128" />
        <path d="M312 148 C 352 148, 352 196, 392 196" />
        <path d="M514 60 C 540 60, 540 118, 568 118" />
        <path d="M514 128 C 540 128, 540 118, 568 118" />
        <path d="M514 196 C 540 196, 540 130, 568 130" />
        <path d="M444 82 V 104 M 444 150 V 176" />
      </g>

      {/* The table. */}
      <g transform="translate(24 28)">
        <rect className="art-card" x="0" y="0" width="288" height="176" rx="10" />
        <rect className="art-head" x="1" y="1" width="286" height="30" rx="9" />
        <rect className="art-bar strong" x="38" y="12" width="40" height="7" rx="3.5" />
        <rect className="art-bar strong" x="112" y="12" width="52" height="7" rx="3.5" />
        <rect className="art-bar strong" x="200" y="12" width="36" height="7" rx="3.5" />
        {ROWS.map((r, i) => (
          <g key={r.chip} transform={`translate(0 ${38 + i * 26})`}>
            {r.hot && <rect className="art-hot" x="1" y="-4" width="286" height="24" />}
            <rect className={"art-chip " + r.chip} x="14" y="2" width="14" height="12" rx="3" />
            <rect className="art-bar" x="38" y="5" width={r.w[0]} height="6" rx="3" />
            <rect className="art-bar" x="112" y="5" width={r.w[1]} height="6" rx="3" />
            <rect className="art-bar" x="212" y="5" width={r.w[2]} height="6" rx="3" />
          </g>
        ))}
      </g>

      {/* The tables it links to. */}
      {[28, 96, 164].map((y, i) => (
        <g key={y} transform={`translate(392 ${y})`}>
          <rect className="art-card" x="0" y="0" width="122" height="64" rx="8" />
          <rect className="art-head" x="1" y="1" width="120" height="20" rx="7" />
          <rect className="art-bar strong" x="12" y="7" width={44 + i * 8} height="6" rx="3" />
          <rect className="art-bar" x="12" y="30" width="70" height="5" rx="2.5" />
          <rect className="art-bar" x="12" y="43" width={50 - i * 6} height="5" rx="2.5" />
          <circle className="art-dot" cx="0" cy="32" r="4" />
          <circle className="art-dot" cx="122" cy="32" r="4" />
        </g>
      ))}

      {/* The chart. */}
      <g transform="translate(568 28)">
        <rect className="art-card" x="0" y="0" width="288" height="176" rx="10" />
        <rect className="art-bar strong" x="18" y="18" width="70" height="7" rx="3.5" />
        <rect className="art-bar" x="18" y="32" width="46" height="5" rx="2.5" />
        {BARS.map((h, i) => (
          <rect key={i} className={"art-col" + (i === 5 ? " on" : "")} x={22 + i * 36} y={160 - h * 1.5} width="22" height={h * 1.5} rx="4" />
        ))}
        <path className="art-trend" d="M33 124 L69 108 L105 114 L141 82 L177 92 L213 62 L249 70" />
        {[
          [33, 124],
          [69, 108],
          [105, 114],
          [141, 82],
          [177, 92],
          [213, 62],
          [249, 70],
        ].map(([x, y]) => (
          <circle key={x} className="art-dot" cx={x} cy={y} r="3.5" />
        ))}
      </g>
    </svg>
  );
}
