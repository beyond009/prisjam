// A guitar or bass stem as tablature, drawn in place of its waveform: a line per string, the fret
// where each note starts, a faint line while it rings. Strings and frets come from notes_tab
// (src-tauri), with the notes on the song's beat grid; time follows the shared view.
import { memo, useEffect, useRef } from "react";
import type { StemTab } from "./api";
import type { View } from "./view";
import { cssVar } from "./view";

/** Stems that can be shown as tablature (as tab_settings in src-tauri/src/lib.rs). */
export const TAB_STEMS = ["guitar", "guitar-lead", "guitar-rhythm", "bass"];
export const hasTab = (stem: string) => TAB_STEMS.includes(stem);

/** Stems shown as tablature rather than a piano roll, remembered across songs. */
const TAB_KEY = "prisjam.tabLanes";
export function loadTabShown(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(TAB_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}
export const saveTabShown = (stems: string[]) => localStorage.setItem(TAB_KEY, JSON.stringify(stems));

const NAMES = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];

type Props = { tab: StemTab; view: View; position: number; color: string; dim: boolean };

export const TabRoll = memo(function TabRoll({ tab, view, position, color, dim }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const draw = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      if (canvas.width !== w) canvas.width = w;
      if (canvas.height !== h) canvas.height = h;
      const ctx = canvas.getContext("2d")!;
      ctx.clearRect(0, 0, w, h);
      const strings = tab.tuning.strings;
      const n = strings.length;
      const pad = 12 * dpr;
      const gap = (h - 2 * pad) / Math.max(1, n - 1);
      const y = (s: number) => pad + (s - 1) * gap;
      const x = (t: number) => ((t - view.start) / view.span) * w;
      const hair = Math.max(1, dpr * 0.5);

      // the strings, named at the left
      ctx.globalAlpha = 0.8;
      ctx.fillStyle = cssVar("--line");
      for (let s = 1; s <= n; s++) ctx.fillRect(0, y(s) - hair / 2, w, hair);
      ctx.textBaseline = "middle";

      const end = view.start + view.span;
      const size = Math.round(Math.min(12 * dpr, gap * 0.8));
      ctx.font = `600 ${size}px system-ui, sans-serif`;
      const ground = cssVar("--ground");
      const bone = cssVar("--bone");
      // right edge of the last number per string, so crowded numbers become dots
      const taken = new Array<number>(n + 1).fill(-Infinity);
      for (const note of tab.notes) {
        if (note.end < view.start || note.start > end) continue;
        const x0 = x(note.start);
        const x1 = x(note.end);
        const sy = y(note.string);
        const sounding = position >= note.start && position < note.end;
        // ringing
        ctx.globalAlpha = dim ? 0.15 : sounding ? 0.7 : 0.35;
        ctx.fillStyle = color;
        ctx.fillRect(x0, sy - dpr, Math.max(0, x1 - x0 - dpr), 2 * dpr);
        // the fret
        const label = String(note.fret);
        const tw = ctx.measureText(label).width;
        if (x0 < taken[note.string] + dpr) {
          ctx.globalAlpha = dim ? 0.3 : 0.9;
          ctx.beginPath();
          ctx.arc(x0 + dpr, sy, 1.5 * dpr, 0, Math.PI * 2);
          ctx.fill();
          continue;
        }
        taken[note.string] = x0 + tw + 2 * dpr;
        ctx.globalAlpha = 1;
        ctx.fillStyle = ground;
        ctx.fillRect(x0 - dpr, sy - size / 2, tw + 2 * dpr, size);
        ctx.globalAlpha = dim ? 0.35 : 1;
        ctx.fillStyle = sounding ? bone : color;
        ctx.fillText(label, x0, sy + dpr * 0.5);
      }
      // string names on top, on a patch of background
      ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
      for (let s = 1; s <= n; s++) {
        const name = NAMES[strings[s - 1] % 12];
        const nw = ctx.measureText(name).width;
        ctx.globalAlpha = 0.85;
        ctx.fillStyle = ground;
        ctx.fillRect(2 * dpr, y(s) - 6 * dpr, nw + 4 * dpr, 12 * dpr);
        ctx.globalAlpha = 1;
        ctx.fillStyle = cssVar("--muted");
        ctx.fillText(name, 4 * dpr, y(s));
      }
      ctx.globalAlpha = 1;
    };
    draw();
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => ro.disconnect();
  }, [tab, view.start, view.span, position, color, dim]);

  return <canvas className="wave note-roll" ref={ref} />;
});
