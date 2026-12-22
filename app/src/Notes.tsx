// Transcribed notes of one stem as a piano roll, drawn in place of its waveform.
// Notes come from Basic Pitch on the separated stem (analyze_notes); time follows the shared view.
import { memo, useCallback, useEffect, useRef, useState } from "react";
import type { Note } from "./api";
import { useThemeVersion } from "./theme";
import type { SubscribePosition } from "./useTransport";
import type { View } from "./view";
import { cssVar } from "./view";
import { t, useLang } from "./i18n";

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

type Props = { notes: Note[]; view: View; onPosition: SubscribePosition; now: () => number; color: string; dim: boolean; drums?: boolean };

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

type VisibleNote = {
  start: number;
  end: number;
  x0: number;
  nw: number;
  ry: number;
  rh: number;
  label: string | null;
};

type DrumLabel = { text: string; tw: number; y: number; lh: number };

type NoteScene = {
  w: number;
  h: number;
  dpr: number;
  drums: boolean;
  color: string;
  dim: boolean;
  bone: string;
  ground: string;
  muted: string;
  visible: VisibleNote[];
  drumLabels: DrumLabel[];
};

function sameIndices(a: number[], b: number[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function drawDrumLabels(ctx: CanvasRenderingContext2D, labels: DrumLabel[], dpr: number, ground: string, muted: string) {
  if (!labels.length) return;
  const pad = 3 * dpr;
  ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
  ctx.textBaseline = "middle";
  for (const l of labels) {
    ctx.globalAlpha = 0.85;
    ctx.fillStyle = ground;
    ctx.fillRect(2 * dpr, l.y - l.lh / 2, l.tw + 2 * pad, l.lh);
    ctx.globalAlpha = 0.9;
    ctx.fillStyle = muted;
    ctx.fillText(l.text, 2 * dpr + pad, l.y);
  }
}

export const NoteRoll = memo(function NoteRoll({ notes, view, onPosition, now, color, dim, drums }: Props) {
  const theme = useThemeVersion();
  const lang = useLang();
  const ref = useRef<HTMLCanvasElement>(null);
  const baseRef = useRef<HTMLCanvasElement | null>(null);
  const sceneRef = useRef<NoteScene | null>(null);
  const activeRef = useRef<number[] | null>(null);
  const [size, setSize] = useState<[number, number]>([0, 0]);

  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const measure = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      setSize((prev) => (prev[0] === w && prev[1] === h ? prev : [w, h]));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(canvas);
    return () => ro.disconnect();
  }, []);

  const composite = useCallback((pos: number, force = false) => {
    const canvas = ref.current;
    const base = baseRef.current;
    const scene = sceneRef.current;
    if (!canvas || !base || !scene) return;
    const active: number[] = [];
    if (!scene.dim) {
      for (let i = 0; i < scene.visible.length; i++) {
        const v = scene.visible[i];
        const hit = scene.drums ? Math.abs(pos - v.start) < 0.06 : pos >= v.start && pos < v.end;
        if (hit) active.push(i);
      }
    }
    if (!force && activeRef.current && sameIndices(active, activeRef.current)) return;
    activeRef.current = active;

    const ctx = canvas.getContext("2d")!;
    ctx.clearRect(0, 0, scene.w, scene.h);
    ctx.drawImage(base, 0, 0);
    if (!active.length) return;

    const { dpr, color: col, bone, ground, muted } = scene;
    if (scene.drums) {
      let nearLeft = false;
      ctx.globalAlpha = 1;
      ctx.fillStyle = bone;
      for (const i of active) {
        const v = scene.visible[i];
        if (v.x0 < 56 * dpr) nearLeft = true;
        ctx.fillRect(v.x0, v.ry, v.nw, v.rh);
      }
      if (nearLeft) drawDrumLabels(ctx, scene.drumLabels, dpr, ground, muted);
      ctx.globalAlpha = 1;
      return;
    }

    const round = typeof ctx.roundRect === "function";
    ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
    ctx.textBaseline = "middle";
    for (const i of active) {
      const v = scene.visible[i];
      ctx.globalAlpha = 1;
      ctx.fillStyle = col;
      ctx.beginPath();
      if (round) ctx.roundRect(v.x0, v.ry, v.nw, v.rh, Math.min(3 * dpr, v.rh / 2));
      else ctx.rect(v.x0, v.ry, v.nw, v.rh);
      ctx.fill();
      ctx.globalAlpha = 0.9;
      ctx.strokeStyle = bone;
      ctx.lineWidth = dpr;
      ctx.stroke();
      if (v.label) {
        ctx.globalAlpha = 0.85;
        ctx.fillStyle = ground;
        ctx.fillText(v.label, v.x0 + 3 * dpr, v.ry + v.rh / 2);
      }
    }
    ctx.globalAlpha = 1;
  }, []);

  // Static layer: rendered into an offscreen canvas only on view/data/resize/theme change.
  useEffect(() => {
    const canvas = ref.current;
    const [w, h] = size;
    if (!canvas || w < 1 || h < 1) return;
    if (canvas.width !== w) canvas.width = w;
    if (canvas.height !== h) canvas.height = h;
    if (!baseRef.current) baseRef.current = document.createElement("canvas");
    const base = baseRef.current;
    if (base.width !== w) base.width = w;
    if (base.height !== h) base.height = h;

    const dpr = window.devicePixelRatio || 1;
    const ctx = base.getContext("2d")!;
    ctx.clearRect(0, 0, w, h);
    const x = (tm: number) => ((tm - view.start) / view.span) * w;
    const line = cssVar("--line");
    const muted = cssVar("--muted");
    const bone = cssVar("--bone");
    const ground = cssVar("--ground");
    const visible: VisibleNote[] = [];
    const drumLabels: DrumLabel[] = [];

    if (drums) {
      const rowH = h / DRUM_ROWS.length;
      ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
      ctx.textBaseline = "middle";
      DRUM_ROWS.forEach((_, r) => {
        ctx.globalAlpha = 0.5;
        ctx.fillStyle = line;
        if (r > 0) ctx.fillRect(0, r * rowH, w, Math.max(1, dpr * 0.5));
      });
      const end = view.start + view.span;
      // a mark a little wider than a hairline, wider when zoomed in, never wider than 30 ms
      const mw = Math.max(2 * dpr, Math.min(x(view.start + 0.03) - x(view.start), 6 * dpr));
      const mh = Math.max(2 * dpr, rowH * 0.6);
      ctx.fillStyle = color;
      for (const n of notes) {
        if (n.start < view.start - 0.05 || n.start > end) continue;
        const r = drumRow(n.pitch);
        const x0 = x(n.start) - mw / 2;
        const ry = (r + 0.5) * rowH - mh / 2;
        visible.push({ start: n.start, end: n.end, x0, nw: mw, ry, rh: mh, label: null });
        ctx.globalAlpha = dim ? 0.22 : 0.35 + 0.65 * Math.min(1, n.amplitude * 1.3);
        ctx.fillRect(x0, ry, mw, mh);
      }
      if (rowH > 12 * dpr) {
        const lh = Math.min(rowH - dpr, 14 * dpr);
        DRUM_ROWS.forEach((row, r) => {
          const text = t(row.name);
          drumLabels.push({ text, tw: ctx.measureText(text).width, y: (r + 0.5) * rowH, lh });
        });
        drawDrumLabels(ctx, drumLabels, dpr, ground, muted);
      }
      ctx.globalAlpha = 1;
    } else {
      const [lo, hi] = pitchRange(notes);
      const rows = hi - lo + 1;
      const rowH = h / rows;
      const y = (p: number) => (hi - p) * rowH;

      // a faint line and a label at every C, so the octave can be read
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
        const ry = y(n.pitch) + gap / 2;
        const rh = Math.max(1.5 * dpr, rowH - gap);
        const label = nw > 26 * dpr && rh > 10 * dpr ? noteName(n.pitch) : null;
        visible.push({ start: n.start, end: n.end, x0, nw, ry, rh, label });
        ctx.globalAlpha = dim ? 0.22 : 0.42 + 0.5 * Math.min(1, n.amplitude * 1.4);
        ctx.fillStyle = color;
        ctx.beginPath();
        if (round) ctx.roundRect(x0, ry, nw, rh, Math.min(3 * dpr, rh / 2));
        else ctx.rect(x0, ry, nw, rh);
        ctx.fill();
        if (label) labels.push([label, x0 + 3 * dpr, ry + rh / 2]);
      }
      // note names once zoomed in far enough to fit them
      if (labels.length && !dim) {
        ctx.globalAlpha = 0.85;
        ctx.fillStyle = ground;
        for (const [s, lx, ly] of labels) ctx.fillText(s, lx, ly);
      }
      ctx.globalAlpha = 1;
    }

    sceneRef.current = { w, h, dpr, drums: !!drums, color, dim, bone, ground, muted, visible, drumLabels };
    activeRef.current = null;
    composite(now(), true);
  }, [notes, view.start, view.span, color, dim, drums, theme, lang, size, composite, now]);

  useEffect(() => onPosition((pos) => composite(pos)), [onPosition, composite]);

  return <canvas className="wave note-roll" ref={ref} />;
});
