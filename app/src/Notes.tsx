// Transcribed notes of one stem as a piano roll, drawn in place of its waveform.
// Notes come from Basic Pitch on the separated stem (analyze_notes); time follows the shared view.
import { memo, useEffect, useRef } from "react";
import type { Note } from "./api";
import type { View } from "./view";
import { cssVar } from "./view";
import { t } from "./i18n";

/** Stems that get notes (as note_settings in src-tauri/src/lib.rs, and the drums: hits whose
 * pitch is the General MIDI drum key). */
export const NOTE_STEMS = ["guitar", "guitar-lead", "guitar-rhythm", "bass", "piano", "drums"];
export const hasNotes = (stem: string) => NOTE_STEMS.includes(stem);

const NAMES = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];
/** MIDI 60 -> "C4". */
export const noteName = (midi: number) => `${NAMES[midi % 12]}${Math.floor(midi / 12) - 1}`;

/** Stems whose notes are on show, remembered across songs. */
const SHOWN_KEY = "prisjam.noteLanes";
export function loadShown(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(SHOWN_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}
export const saveShown = (stems: string[]) => localStorage.setItem(SHOWN_KEY, JSON.stringify(stems));

type Props = { notes: Note[]; view: View; position: number; color: string; dim: boolean; drums?: boolean };

/** Rows of the drum roll, top to bottom, with the General MIDI keys each holds. */
const DRUM_ROWS: { name: string; keys: number[] }[] = [
  { name: "Cymbals", keys: [49, 51, 52, 53, 55, 57, 59] },
  { name: "Hi-hat", keys: [42, 44, 46] },
  { name: "Toms", keys: [41, 43, 45, 47, 48, 50] },
  { name: "Snare", keys: [37, 38, 39, 40] },
  { name: "Kick", keys: [35, 36] },
];
const drumRow = (key: number) => {
  const r = DRUM_ROWS.findIndex((row) => row.keys.includes(key));
  return r < 0 ? 0 : r;
};

/** Pitch range to draw: the stem's notes with a little air, at least an octave. */
function pitchRange(notes: Note[]): [number, number] {
  if (!notes.length) return [48, 72];
  let lo = 127;
  let hi = 0;
  for (const n of notes) {
    lo = Math.min(lo, n.pitch);
    hi = Math.max(hi, n.pitch);
  }
  lo -= 1;
  hi += 1;
  if (hi - lo < 12) {
    const mid = (hi + lo) / 2;
    lo = Math.floor(mid - 6);
    hi = lo + 12;
  }
  return [lo, hi];
}

/** Drum hits as marks on one row per part of the kit, brighter for harder hits. */
function drawDrums(
  ctx: CanvasRenderingContext2D,
  notes: Note[],
  view: View,
  position: number,
  color: string,
  dim: boolean,
  w: number,
  h: number,
  dpr: number,
) {
  const rowH = h / DRUM_ROWS.length;
  const x = (t: number) => ((t - view.start) / view.span) * w;
  ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
  ctx.textBaseline = "middle";
  const line = cssVar("--line");
  const muted = cssVar("--muted");
  DRUM_ROWS.forEach((_, r) => {
    ctx.globalAlpha = 0.5;
    ctx.fillStyle = line;
    if (r > 0) ctx.fillRect(0, r * rowH, w, Math.max(1, dpr * 0.5));
  });
  const end = view.start + view.span;
  // a mark a little wider than a hairline, wider when zoomed in, never wider than 30 ms
  const mw = Math.max(2 * dpr, Math.min(x(view.start + 0.03) - x(view.start), 6 * dpr));
  const mh = Math.max(2 * dpr, rowH * 0.6);
  for (const n of notes) {
    if (n.start < view.start - 0.05 || n.start > end) continue;
    const r = drumRow(n.pitch);
    const x0 = x(n.start) - mw / 2;
    const near = Math.abs(position - n.start) < 0.06;
    ctx.globalAlpha = dim ? 0.22 : near ? 1 : 0.35 + 0.65 * Math.min(1, n.amplitude * 1.3);
    ctx.fillStyle = near && !dim ? cssVar("--bone") : color;
    ctx.fillRect(x0, (r + 0.5) * rowH - mh / 2, mw, mh);
  }
  // the row names on top, on a patch of the background so the hits don't hide them
  if (rowH > 12 * dpr) {
    const ground = cssVar("--ground");
    const pad = 3 * dpr;
    DRUM_ROWS.forEach((row, r) => {
      const label = t(row.name);
      const tw = ctx.measureText(label).width;
      const lh = Math.min(rowH - dpr, 14 * dpr);
      ctx.globalAlpha = 0.85;
      ctx.fillStyle = ground;
      ctx.fillRect(2 * dpr, (r + 0.5) * rowH - lh / 2, tw + 2 * pad, lh);
      ctx.globalAlpha = 0.9;
      ctx.fillStyle = muted;
      ctx.fillText(label, 2 * dpr + pad, (r + 0.5) * rowH);
    });
  }
  ctx.globalAlpha = 1;
}

export const NoteRoll = memo(function NoteRoll({ notes, view, position, color, dim, drums }: Props) {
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
      if (drums) {
        drawDrums(ctx, notes, view, position, color, dim, w, h, dpr);
        return;
      }
      const [lo, hi] = pitchRange(notes);
      const rows = hi - lo + 1;
      const rowH = h / rows;
      const x = (t: number) => ((t - view.start) / view.span) * w;
      const y = (p: number) => (hi - p) * rowH;

      // a faint line and a label at every C, so the octave can be read
      const line = cssVar("--line");
      const muted = cssVar("--muted");
      ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
      ctx.textBaseline = "middle";
      for (let p = lo; p <= hi; p++) {
        if (p % 12 !== 0) continue;
        ctx.fillStyle = line;
        ctx.globalAlpha = 0.7;
        ctx.fillRect(0, y(p) + rowH - Math.max(1, dpr * 0.5), w, Math.max(1, dpr * 0.5));
        if (rowH * 12 > 28 * dpr) {
          ctx.globalAlpha = 0.8;
          ctx.fillStyle = muted;
          ctx.fillText(noteName(p), 4 * dpr, y(p) + rowH / 2);
        }
      }

      const end = view.start + view.span;
      const gap = Math.min(1 * dpr, rowH * 0.15);
      const round = typeof ctx.roundRect === "function";
      const labels: [string, number, number][] = [];
      for (const n of notes) {
        if (n.end < view.start || n.start > end) continue;
        const x0 = x(n.start);
        const nw = Math.max(2 * dpr, x(n.end) - x0 - gap);
        const sounding = position >= n.start && position < n.end;
        ctx.globalAlpha = dim ? 0.22 : sounding ? 1 : 0.42 + 0.5 * Math.min(1, n.amplitude * 1.4);
        ctx.fillStyle = color;
        ctx.beginPath();
        const ry = y(n.pitch) + gap / 2;
        const rh = Math.max(1.5 * dpr, rowH - gap);
        if (round) ctx.roundRect(x0, ry, nw, rh, Math.min(3 * dpr, rh / 2));
        else ctx.rect(x0, ry, nw, rh);
        ctx.fill();
        if (sounding && !dim) {
          ctx.globalAlpha = 0.9;
          ctx.strokeStyle = cssVar("--bone");
          ctx.lineWidth = dpr;
          ctx.stroke();
        }
        if (nw > 26 * dpr && rh > 10 * dpr) labels.push([noteName(n.pitch), x0 + 3 * dpr, ry + rh / 2]);
      }
      // note names once zoomed in far enough to fit them
      if (labels.length && !dim) {
        ctx.globalAlpha = 0.85;
        ctx.fillStyle = cssVar("--ground");
        for (const [s, lx, ly] of labels) ctx.fillText(s, lx, ly);
      }
      ctx.globalAlpha = 1;
    };
    draw();
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => ro.disconnect();
  }, [notes, view.start, view.span, position, color, dim, drums]);

  return <canvas className="wave note-roll" ref={ref} />;
});
