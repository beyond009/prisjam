import { memo, useEffect, useRef } from "react";
import type { Loaded } from "./api";
import { useThemeVersion } from "./theme";
import type { Loop, Section } from "./practice";
import type { SubscribePosition } from "./useTransport";
import { clampView, cssVar, isZoomed, type View } from "./view";
import { t } from "./i18n";

type Props = {
  loaded: Loaded;
  position: number;
  onPosition: SubscribePosition;
  now: () => number;
  view: View;
  onSeek: (seconds: number) => void;
  onView: (v: View, manual: boolean) => void;
  loop: Loop | null;
  sections: Section[];
};

/**
 * The whole song at a glance, under the timeline: click or drag to move the playhead.
 * When zoomed in, the visible stretch is outlined and can be dragged.
 */
export function Overview({ loaded, position, onPosition, now, view, onSeek, onView, loop, sections }: Props) {
  const dur = loaded.duration || 1;
  const zoomed = isZoomed(view, dur);
  const drag = useRef<{ mode: "seek" | "window"; offset: number } | null>(null);
  const playedRef = useRef<HTMLDivElement>(null);
  const headRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const sync = (pos: number) => {
      const p = `${(pos / dur) * 100}%`;
      if (playedRef.current) playedRef.current.style.width = p;
      if (headRef.current) headRef.current.style.left = p;
    };
    sync(now());
    return onPosition(sync);
  }, [onPosition, now, dur]);

  const timeAt = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * dur;
  };

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const t = timeAt(e);
    const onWindow = zoomed && t >= view.start && t <= view.start + view.span;
    if (onWindow) {
      drag.current = { mode: "window", offset: t - view.start };
    } else {
      drag.current = { mode: "seek", offset: 0 };
      onSeek(t);
      if (zoomed) onView(clampView({ start: t - view.span * 0.04, span: view.span }, dur), false);
    }
  };
  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d || !(e.buttons & 1)) return;
    const t = timeAt(e);
    if (d.mode === "window") onView(clampView({ start: t - d.offset, span: view.span }, dur), true);
    else onSeek(t);
  };
  const onPointerUp = () => (drag.current = null);

  const pct = (t: number) => `${(t / dur) * 100}%`;

  return (
    <div
      className={`overview${zoomed ? " zoomed" : ""}`}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      role="slider"
      aria-label={t("Song position")}
      aria-valuemin={0}
      aria-valuemax={Math.round(dur)}
      aria-valuenow={Math.round(position)}
    >
      <Summary peaks={loaded.peaks} />
      <div className="overview-played" ref={playedRef} />
      {loop && (
        <div
          className={`overview-loop${loop.on ? " on" : ""}`}
          style={{ left: pct(loop.start), width: pct(loop.end - loop.start) }}
        />
      )}
      {sections.map((s) => (
        <div key={s.t} className="overview-section" style={{ left: pct(s.t) }} title={s.label} />
      ))}
      {zoomed && <div className="overview-window" style={{ left: pct(view.start), width: pct(view.span) }} />}
      <div className="overview-head" ref={headRef} />
    </div>
  );
}

/** Loudest stem at each moment, so the shape reads as the song. */
const Summary = memo(function Summary({ peaks }: { peaks: number[][] }) {
  const theme = useThemeVersion();
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const draw = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext("2d")!;
      const n = Math.max(...peaks.map((p) => p.length), 1);
      ctx.fillStyle = cssVar("--bone");
      ctx.globalAlpha = 0.22;
      for (let x = 0; x < w; x += dpr) {
        const a = Math.floor((x / w) * n);
        const b = Math.max(a + 1, Math.floor(((x + dpr) / w) * n));
        let p = 0;
        for (const s of peaks) for (let k = a; k < b && k < s.length; k++) p = Math.max(p, s[k]);
        const amp = Math.max(dpr, Math.sqrt(p / 255) * h * 0.9);
        ctx.fillRect(x, (h - amp) / 2, dpr, amp);
      }
    };
    draw();
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => ro.disconnect();
  }, [peaks, theme]);
  return <canvas className="overview-wave" ref={ref} />;
});
