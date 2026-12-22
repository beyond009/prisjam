// A guitar or bass stem as tablature, drawn in place of its waveform and edited in place: a line
// per string, the fret where each note is struck with its technique marks, a faint line while it
// rings, and the note values under the strings. Notes sit where they were played, as the score's
// bars are tied to the recording, so time follows the shared view. A click picks a note (or a
// spot between notes on the sixteenth grid) for the keyboard to edit (useScore).
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useThemeVersion } from "./theme";
import type { SubscribePosition } from "./useTransport";
import type { View } from "./view";
import { cssVar } from "./view";
import { barAt, barTicks, beatAt, placeBeats, SIXTEENTH, tickAt, timeAt, type Placed, type Score, type ScoreNote } from "./score";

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

/** A place in a track to edit: a string at a tick of a bar (on a beat, or between beats). */
export type Sel = { track: number; bar: number; tick: number; string: number };

const NAMES = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];

const GRACE_MARK: Record<string, string> = { hammer: "h", slide: "/", bend: "b" };

/** How a note is written on its string: the fret, and marks for its technique. */
function label(n: ScoreNote): string {
  let s = n.dead ? "x" : n.harmonic ? `<${n.fret}>` : n.ghost ? `(${n.fret})` : String(n.fret);
  // a grace note before it, as tab is written by hand: 3h5, 3/5, 3b5, or 3·5 struck again
  if (n.grace) s = (n.grace.dead ? "x" : String(n.grace.fret)) + (GRACE_MARK[n.grace.into ?? "none"] ?? "·") + s;
  if (n.bend) {
    const peak = Math.max(...n.bend.points.map((p) => p.semitones));
    s += peak === 1 ? "b½" : peak === 2 ? "b" : `b${peak / 2}`;
  }
  if (n.hammer) s += "h";
  if (n.slide === "shift" || n.slide === "legato" || n.slide === "outUp") s += "/";
  if (n.slide === "outDown") s += "\\";
  if (n.vibrato) s += "~";
  if (n.tremolo) s += "≡";
  return s;
}

type Props = {
  score: Score;
  track: number;
  placed: Placed[];
  view: View;
  onPosition: SubscribePosition;
  now: () => number;
  color: string;
  dim: boolean;
  sel: Sel | null;
  onSelect: (s: Sel) => void;
};

type VisibleTabNote = {
  start: number;
  end: number;
  x0: number;
  x1: number;
  sy: number;
  text: string;
  tw: number;
  dot: boolean;
  accent: boolean;
};

type StringLabel = { name: string; nw: number; sy: number };

type TabScene = {
  w: number;
  h: number;
  dpr: number;
  fontSize: number;
  small: number;
  color: string;
  dim: boolean;
  ground: string;
  bone: string;
  muted: string;
  visible: VisibleTabNote[];
  stringLabels: StringLabel[];
};

function sameIndices(a: number[], b: number[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function drawStringLabels(ctx: CanvasRenderingContext2D, labels: StringLabel[], dpr: number, ground: string, muted: string) {
  ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
  ctx.textBaseline = "middle";
  for (const l of labels) {
    ctx.globalAlpha = 0.85;
    ctx.fillStyle = ground;
    ctx.fillRect(2 * dpr, l.sy - 6 * dpr, l.nw + 4 * dpr, 12 * dpr);
    ctx.globalAlpha = 1;
    ctx.fillStyle = muted;
    ctx.fillText(l.name, 4 * dpr, l.sy);
  }
}

export const TabRoll = memo(function TabRoll({ score, track, placed, view, onPosition, now, color, dim, sel, onSelect }: Props) {
  const theme = useThemeVersion();
  const ref = useRef<HTMLCanvasElement>(null);
  const baseRef = useRef<HTMLCanvasElement | null>(null);
  const sceneRef = useRef<TabScene | null>(null);
  const activeRef = useRef<number[] | null>(null);
  const [size, setSize] = useState<[number, number]>([0, 0]);
  const tr = score.tracks[track];
  const n = tr?.strings.length ?? 6;

  // the second voice, drawn with the first: its notes only (the rhythm and the marks are the first's)
  const placed2 = useMemo(() => placeBeats(score, track, 2), [score, track]);
  // when each struck note stops ringing: the end of its beat, or of the last beat tied to it
  const ringEnd = useMemo(() => ringEnds(placed), [placed]);
  const ringEnd2 = useMemo(() => ringEnds(placed2), [placed2]);

  const geometry = (h: number, dpr: number) => {
    const top = 12 * dpr;
    const bottom = h - 26 * dpr;
    const gap = (bottom - top) / Math.max(1, n - 1);
    return { top, bottom, gap, y: (s: number) => top + (s - 1) * gap };
  };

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
        if (pos >= v.start && pos < v.end) active.push(i);
      }
    }
    if (!force && activeRef.current && sameIndices(active, activeRef.current)) return;
    activeRef.current = active;

    const ctx = canvas.getContext("2d")!;
    ctx.clearRect(0, 0, scene.w, scene.h);
    ctx.drawImage(base, 0, 0);
    if (!active.length) return;

    const { dpr, fontSize, small, color: col, ground, bone, muted, stringLabels } = scene;
    ctx.textBaseline = "middle";
    let nearLeft = false;
    for (const i of active) {
      const v = scene.visible[i];
      if (v.x0 < 28 * dpr) nearLeft = true;
      ctx.globalAlpha = 0.7;
      ctx.fillStyle = col;
      ctx.fillRect(v.x0, v.sy - dpr, Math.max(0, v.x1 - v.x0 - dpr), 2 * dpr);
      if (v.dot) {
        ctx.globalAlpha = 1;
        ctx.fillStyle = bone;
        ctx.beginPath();
        ctx.arc(v.x0 + dpr, v.sy, 1.5 * dpr, 0, Math.PI * 2);
        ctx.fill();
      } else {
        ctx.globalAlpha = 1;
        ctx.fillStyle = ground;
        ctx.fillRect(v.x0 - dpr, v.sy - fontSize / 2, v.tw + 2 * dpr, fontSize);
        ctx.fillStyle = bone;
        ctx.font = `600 ${fontSize}px system-ui, sans-serif`;
        ctx.fillText(v.text, v.x0, v.sy + dpr * 0.5);
        if (v.accent) {
          ctx.font = `${small}px system-ui, sans-serif`;
          ctx.fillText(">", v.x0, v.sy - fontSize * 0.85);
        }
      }
    }
    if (nearLeft) drawStringLabels(ctx, stringLabels, dpr, ground, muted);
    ctx.globalAlpha = 1;
  }, []);

  // Static layer: strings, marks, notes, edit cursor and string names rendered once per view/data/resize/theme change.
  useEffect(() => {
    const canvas = ref.current;
    const [w, h] = size;
    if (!canvas || !tr || w < 1 || h < 1) return;
    if (canvas.width !== w) canvas.width = w;
    if (canvas.height !== h) canvas.height = h;
    if (!baseRef.current) baseRef.current = document.createElement("canvas");
    const base = baseRef.current;
    if (base.width !== w) base.width = w;
    if (base.height !== h) base.height = h;

    const dpr = window.devicePixelRatio || 1;
    const ctx = base.getContext("2d")!;
    ctx.clearRect(0, 0, w, h);
    const { bottom, gap, y } = geometry(h, dpr);
    const x = (t: number) => ((t - view.start) / view.span) * w;
    const hair = Math.max(1, dpr * 0.5);
    const end = view.start + view.span;
    const ground = cssVar("--ground");
    const bone = cssVar("--bone");
    const muted = cssVar("--muted");
    const focus = cssVar("--focus");

    // the strings
    ctx.globalAlpha = 0.8;
    ctx.fillStyle = cssVar("--line");
    for (let s = 1; s <= n; s++) ctx.fillRect(0, y(s) - hair / 2, w, hair);
    ctx.textBaseline = "middle";

    const fontSize = Math.round(Math.min(12 * dpr, gap * 0.8));
    const small = Math.round(8.5 * dpr);
    // right edge of the last number per string, so crowded numbers become dots
    const taken = new Array<number>(n + 1).fill(-Infinity);
    const visible: VisibleTabNote[] = [];
    let pmFrom: number | null = null;
    const rhythmY = bottom + 9 * dpr;
    const first = Math.max(0, placed.findIndex((p) => p.end >= view.start));
    for (let i = first; i < placed.length; i++) {
      const p = placed[i];
      if (p.start > end) break;
      const x0 = x(p.start);
      const notes = p.b.notes ?? [];
      const pm = notes.some((q) => q.palmMute);
      // palm mute: "P.M." over the run of beats, a dashed line along it
      if (pm && pmFrom === null) pmFrom = x0;
      if (!pm && pmFrom !== null) {
        drawPm(ctx, pmFrom, x0, y(1) - 8 * dpr, small, muted, dpr);
        pmFrom = null;
      }
      // note value, under the strings
      ctx.globalAlpha = dim ? 0.3 : 0.65;
      ctx.fillStyle = muted;
      ctx.strokeStyle = muted;
      drawValue(ctx, p, x0, rhythmY, dpr, notes.length > 0, small);
      // a strum: an arrow beside the chord, the way the hand goes (down = from the low string)
      const struck = notes.filter((q) => !q.tie);
      if (p.b.stroke && struck.length) {
        const ys = struck.map((q) => y(q.string));
        ctx.globalAlpha = dim ? 0.3 : 0.8;
        drawStrum(ctx, x0 - 3 * dpr, Math.min(...ys) - fontSize / 2, Math.max(...ys) + fontSize / 2, p.b.stroke.up, dpr);
      }

      drawNotes(p, notes, ringEnd, i);
    }
    if (pmFrom !== null) drawPm(ctx, pmFrom, w, y(1) - 8 * dpr, small, muted, dpr);
    // the second voice's own crowding (its numbers come before the first's later ones)
    taken.fill(-Infinity);
    const first2 = Math.max(0, placed2.findIndex((p) => p.end >= view.start));
    for (let i = first2; i < placed2.length && placed2[i].start <= end; i++) drawNotes(placed2[i], placed2[i].b.notes ?? [], ringEnd2, i);

    // a beat's fret numbers, each with a bar as long as it rings; crowded ones become dots
    function drawNotes(p: Placed, notes: ScoreNote[], re: Map<string, number>, i: number) {
      const x0 = x(p.start);
      for (const note of notes) {
        if (note.tie) continue;
        const sy = y(note.string);
        const rEnd = re.get(`${i}:${note.string}`) ?? p.end;
        const x1 = x(rEnd);
        ctx.globalAlpha = dim ? 0.15 : 0.35;
        ctx.fillStyle = color;
        ctx.fillRect(x0, sy - dpr, Math.max(0, x1 - x0 - dpr), 2 * dpr);
        const text = label(note);
        ctx.font = `600 ${fontSize}px system-ui, sans-serif`;
        const tw = ctx.measureText(text).width;
        const dot = x0 < taken[note.string] + dpr;
        visible.push({ start: p.start, end: rEnd, x0, x1, sy, text, tw, dot, accent: !!note.accent });
        if (dot) {
          ctx.globalAlpha = dim ? 0.3 : 0.9;
          ctx.beginPath();
          ctx.arc(x0 + dpr, sy, 1.5 * dpr, 0, Math.PI * 2);
          ctx.fill();
          continue;
        }
        taken[note.string] = x0 + tw + 2 * dpr;
        ctx.globalAlpha = 1;
        ctx.fillStyle = ground;
        ctx.fillRect(x0 - dpr, sy - fontSize / 2, tw + 2 * dpr, fontSize);
        ctx.globalAlpha = dim ? 0.35 : 1;
        ctx.fillStyle = color;
        ctx.fillText(text, x0, sy + dpr * 0.5);
        if (note.accent) {
          ctx.font = `${small}px system-ui, sans-serif`;
          ctx.fillText(">", x0, sy - fontSize * 0.85);
        }
      }
    }

    // the edit cursor
    if (sel && sel.track === track && score.bars[sel.bar]?.times) {
      const cx = x(timeAt(score.bars[sel.bar], sel.tick));
      const cy = y(sel.string);
      const onBeat = beatAt(placed, sel.bar, sel.tick) >= 0;
      ctx.globalAlpha = 1;
      ctx.strokeStyle = focus;
      ctx.lineWidth = 1.5 * dpr;
      ctx.setLineDash(onBeat ? [] : [3 * dpr, 2 * dpr]);
      ctx.strokeRect(cx - 3 * dpr, cy - fontSize / 2 - 2 * dpr, Math.max(fontSize, 14 * dpr), fontSize + 4 * dpr);
      ctx.setLineDash([]);
      ctx.globalAlpha = 0.25;
      ctx.fillStyle = focus;
      ctx.fillRect(cx - hair / 2, 0, hair, h);
    }

    // string names on top, on a patch of background
    ctx.font = `${Math.round(9 * dpr)}px system-ui, sans-serif`;
    const stringLabels: StringLabel[] = [];
    for (let s = 1; s <= n; s++) {
      const name = NAMES[(tr.strings[s - 1] + (tr.capo ?? 0)) % 12];
      stringLabels.push({ name, nw: ctx.measureText(name).width, sy: y(s) });
    }
    drawStringLabels(ctx, stringLabels, dpr, ground, muted);
    ctx.globalAlpha = 1;

    sceneRef.current = { w, h, dpr, fontSize, small, color, dim, ground, bone, muted, visible, stringLabels };
    activeRef.current = null;
    composite(now(), true);
  }, [score, tr, track, placed, placed2, ringEnd, ringEnd2, view.start, view.span, color, dim, sel, n, theme, size, composite, now]);

  useEffect(() => onPosition((pos) => composite(pos)), [onPosition, composite]);

  const pick = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (e.button !== 0 || !tr) return;
    e.stopPropagation(); // not a scrub
    const r = e.currentTarget.getBoundingClientRect();
    const { y, gap } = geometry(r.height, 1);
    const fy = e.clientY - r.top;
    const string = Math.max(1, Math.min(n, Math.round((fy - y(1)) / gap) + 1));
    const t = view.start + ((e.clientX - r.left) / r.width) * view.span;
    // a beat whose start is within a few pixels, else the nearest sixteenth
    const px = (s: number) => ((s - view.start) / view.span) * r.width;
    let best: Placed | null = null;
    for (const p of placed) {
      if (Math.abs(px(p.start) - (e.clientX - r.left)) <= 7 && (!best || Math.abs(p.start - t) < Math.abs(best.start - t)))
        best = p;
    }
    if (best) return onSelect({ track, bar: best.bar, tick: best.tick, string });
    const bar = barAt(score, t);
    if (bar < 0) return;
    const mb = score.bars[bar];
    const tick = Math.min(barTicks(mb) - SIXTEENTH, Math.max(0, Math.round(tickAt(mb, t) / SIXTEENTH) * SIXTEENTH));
    onSelect({ track, bar, tick, string });
  };

  return <canvas className="wave note-roll tab-roll" ref={ref} onPointerDown={pick} />;
});

/** When each struck note of a list of beats stops ringing, by `index:string`: the end of its beat,
 * or of the last beat tied to it. */
function ringEnds(placed: Placed[]): Map<string, number> {
  const end = new Map<string, number>();
  const last = new Map<number, string>();
  placed.forEach((p, i) => {
    for (const note of p.b.notes ?? []) {
      if (note.tie) {
        const k = last.get(note.string);
        if (k) end.set(k, p.end);
      } else {
        const k = `${i}:${note.string}`;
        end.set(k, p.end);
        last.set(note.string, k);
      }
    }
  });
  return end;
}

/** A strum's arrow from `top` to `bottom` at `x`: pointing up for a down strum (low string first). */
function drawStrum(ctx: CanvasRenderingContext2D, x: number, top: number, bottom: number, up: boolean, dpr: number) {
  const tip = up ? bottom : top;
  const dir = up ? -1 : 1;
  ctx.lineWidth = dpr;
  ctx.beginPath();
  ctx.moveTo(x, top);
  ctx.lineTo(x, bottom);
  ctx.moveTo(x - 2.5 * dpr, tip + dir * 3.5 * dpr);
  ctx.lineTo(x, tip);
  ctx.lineTo(x + 2.5 * dpr, tip + dir * 3.5 * dpr);
  ctx.stroke();
}

function drawPm(ctx: CanvasRenderingContext2D, x0: number, x1: number, y: number, size: number, color: string, dpr: number) {
  ctx.globalAlpha = 0.8;
  ctx.fillStyle = color;
  ctx.strokeStyle = color;
  ctx.font = `${size}px system-ui, sans-serif`;
  ctx.fillText("P.M.", x0, y);
  const tw = ctx.measureText("P.M. ").width;
  if (x1 - x0 > tw + 4 * dpr) {
    ctx.lineWidth = dpr;
    ctx.setLineDash([2 * dpr, 2 * dpr]);
    ctx.beginPath();
    ctx.moveTo(x0 + tw, y);
    ctx.lineTo(x1 - 2 * dpr, y);
    ctx.stroke();
    ctx.setLineDash([]);
  }
}

/** A note value under the strings: a stem with flags for eighths and shorter, a dot, a "3";
 * a short dash for a rest. */
function drawValue(ctx: CanvasRenderingContext2D, p: Placed, x0: number, y: number, dpr: number, note: boolean, size: number) {
  const d = p.b.dur;
  const x = x0 + 2 * dpr;
  if (!note) {
    ctx.fillRect(x, y + 4 * dpr, 4 * dpr, 1.5 * dpr);
    return;
  }
  ctx.lineWidth = dpr;
  if (d.value >= 2) {
    ctx.beginPath();
    ctx.moveTo(x, y - 3 * dpr);
    ctx.lineTo(x, y + 8 * dpr);
    ctx.stroke();
  }
  if (d.value === 2) {
    // a half note: a short gap in the stem
    ctx.clearRect(x - dpr, y + 1 * dpr, 2 * dpr, 2 * dpr);
  }
  const flags = Math.max(0, Math.log2(d.value) - 2);
  for (let f = 0; f < flags; f++) ctx.fillRect(x, y + (8 - 2.5 * f) * dpr - dpr, 4 * dpr, 1.2 * dpr);
  if (d.dots) ctx.fillRect(x + 6 * dpr, y + 6 * dpr, 1.6 * dpr, 1.6 * dpr);
  if (d.tuplet) {
    ctx.font = `${Math.round(size * 0.85)}px system-ui, sans-serif`;
    ctx.fillText(String(d.tuplet[0]), x - 2 * dpr, y + 13 * dpr);
  }
}
