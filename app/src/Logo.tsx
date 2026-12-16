// The Prisjam mark and wordmark. The mark is the app icon without its tile: one waveform, the
// mix, comes in and leaves as six stems. The waveform takes the text colour, so it reads on
// either theme; the stems keep the icon's colours.
const WAVE =
  "170,512 186.9,520 202.3,538 216.2,550.3 230.1,546.1 242.4,524.1 254.7,488.9 267,450.9 279.3,423.5 290.1,417 302.4,434.2 314.8,473.9 327.1,525 339.4,572.2 351.7,601.6 364,605.6 376.4,585.3 388.7,549.8 401,512 413.3,484.2 425.6,472.9 438,477.7 450.3,491.7 462.6,505.4 478,512";
const STEMS: [number, string][] = [
  [292, "#d29a2e"],
  [732, "#4f86c2"],
  [380, "#3f9483"],
  [644, "#7b6fc0"],
  [468, "#c9708a"],
  [556, "#d4694a"],
];

/** The mark, `width` pixels wide. */
export function Mark({ width = 36 }: { width?: number }) {
  return (
    <svg className="logo-mark" width={width} height={(width * 504) / 724} viewBox="150 260 724 504" aria-hidden="true">
      <g fill="none" strokeWidth="42" strokeLinecap="round">
        {STEMS.map(([y, c]) => (
          <path key={y} d={`M478 512 C 600 512, 610 ${y}, 712 ${y} L 852 ${y}`} stroke={c} />
        ))}
      </g>
      <polyline
        points={WAVE}
        fill="none"
        stroke="currentColor"
        strokeWidth="46"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function Logo() {
  return (
    <span className="logo">
      <Mark />
      <span className="logo-word">Prisjam</span>
    </span>
  );
}
