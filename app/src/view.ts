// The visible stretch of the song in the timeline: `span` seconds starting at `start`.
export type View = { start: number; span: number };

/** Closest zoom: this many seconds across the timeline. */
export const MIN_SPAN = 4;

export function fit(duration: number): View {
  return { start: 0, span: Math.max(duration, 0.001) };
}

export function clampView(v: View, duration: number): View {
  const span = Math.min(Math.max(v.span, Math.min(MIN_SPAN, duration)), Math.max(duration, 0.001));
  const start = Math.min(Math.max(v.start, 0), Math.max(0, duration - span));
  return { start, span };
}

/** Zoom by `factor` (<1 zooms in) keeping the song time `anchor` under the same spot on screen. */
export function zoomAt(v: View, factor: number, anchor: number, duration: number): View {
  const span = v.span * factor;
  return clampView({ start: anchor - (anchor - v.start) * (span / v.span), span }, duration);
}

/** Bring `t` into view: page forward or back so it sits near the left edge. */
export function reveal(v: View, t: number, duration: number): View {
  if (t >= v.start && t <= v.start + v.span * 0.96) return v;
  const next = clampView({ start: t - v.span * 0.04, span: v.span }, duration);
  return next.start === v.start && next.span === v.span ? v : next;
}

export const isZoomed = (v: View, duration: number) => v.span < duration - 0.01;

const STEPS = [0.1, 0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300];

/** Ruler spacing: the finest step that leaves at least `minPx` between labels. */
export function tickStep(span: number, widthPx: number, minPx = 76): number {
  return STEPS.find((s) => (s / span) * widthPx >= minPx) ?? STEPS[STEPS.length - 1];
}

/** A theme colour from styles.css, for canvas drawing. */
export const cssVar = (name: string, fallback = "#c9c4b4") =>
  getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
