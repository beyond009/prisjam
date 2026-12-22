// The score as a page: one track's tablature (or a drum part's staff) set in systems across the
// width, bar after bar like printed tab, with the rhythm under the strings, techniques over them, repeats, endings,
// sections and chord names. The playhead follows the recording; clicking picks a note to edit
// (the keyboard editing of useScore applies), and the page can be printed.
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { t, useLang } from "./i18n";
import { barAt, barTicks, SIXTEENTH, tickAt, ticks, type Beat, type MasterBar, type Score, type ScoreNote, type ScoreTrack } from "./score";
import type { Sel } from "./Tab";
import { partNames } from "./partNames";
import { ChordStrip } from "./ChordStrip";
import { guessKey, keyPlaces, stdTrack, type Clef, type StdNote, type StdTrack } from "./notation";
import type { SubscribePosition } from "./useTransport";

/** What a fretted part is shown as: standard notation over the tab, either alone. */
export type Notation = "both" | "staff" | "tab";

const S = 15; // between strings
const BELOW = 36; // under the bottom string: the rhythm
const GAP = 26; // between systems
const MARGIN = 8;
const CLEF = 24; // "TAB" at the start of a system
const TIMESIG = 16;
const REPEAT = 8;
const PAD_L = 8;
const PAD_R = 6;
const ANCHOR = 7; // a beat's notes sit this far into its slot
const LINE = 9; // between the lines of the drum staff
const HALF = LINE / 2; // a step on the drum staff
const DRUM_BELOW = 22; // under the drum staff: the pedal hi-hat and room
const DRUM_FEET = 34; // under it with a second voice: its stems and beams, down
const DRUM_STEMS = 30; // over the drum staff: stems and beams
const GRACE = 11; // room before a note for its grace note
const STRUM = 7; // room before a chord for its strum arrow
const WHAMMY = 20; // the row of whammy bar curves, their depths over them
const STAFF = 4 * LINE; // the five lines of standard notation
const HEAD = 4.4; // half a notehead's width
const ACC = 9; // room for a column of accidentals before a note

/** A drum note on the staff: steps down from the top line (F) and its notehead, by General MIDI
 * key. Positions as in common drum notation (and alphaTab's). */
type Head = "fill" | "x" | "ox" | "diamond" | "triangle";
const DRUM_PLACE: Record<number, [number, Head]> = {
  35: [8, "fill"], 36: [7, "fill"], // kicks
  37: [3, "x"], 38: [3, "fill"], 39: [3, "x"], 40: [3, "fill"], // snare: side stick, hit, clap, electric
  41: [5, "fill"], 43: [6, "fill"], 45: [5, "fill"], 47: [4, "fill"], 48: [2, "fill"], 50: [1, "fill"], // toms
  42: [-1, "x"], 44: [9, "x"], 46: [-1, "ox"], // hi-hat closed, pedal, open
  49: [-2, "x"], 57: [-2, "x"], 55: [-2, "x"], 52: [-3, "x"], // crashes, splash, china
  51: [0, "x"], 59: [0, "x"], 53: [0, "diamond"], // ride, ride bell
  54: [3, "triangle"], 56: [0, "triangle"], // tambourine, cowbell
};
const drumPlace = (key: number): [number, Head] => DRUM_PLACE[key] ?? [4, "fill"];
const isDrums = (tr: ScoreTrack) => tr.instrument === "drums";

const NAMES = ["C", "D♭", "D", "E♭", "E", "F", "G♭", "G", "A♭", "A", "B♭", "B"];
const stringName = (p: number) => NAMES[((p % 12) + 12) % 12];

/** Natural width of a beat's slot: longer notes get more room, but not in proportion. */
const slot = (tk: number) => 18 + 24 * Math.sqrt(tk / 960);

/** A beat laid out: `i` its index in its voice, `v` 2 for the second voice. */
type BeatBox = { i: number; tick: number; ticks: number; x: number; w: number; b: Beat; v?: 2 };
/** A bar laid out: `beats2` the second voice's beats (empty for most bars). */
type BarBox = { m: number; x: number; w: number; lead: number; timeSig: boolean; beats: BeatBox[]; beats2: BeatBox[]; stems?: Map<BeatBox, Stem> };
/** A beat's notes on the staff: the stem's way and its end (half spaces from the top line), and
 * each notehead moved to the other side of the stem (`dx`) when it would touch its neighbour. */
type Stem = { up: boolean; end: number; heads: { n: StdNote; dx: number }[] };
/** One part's staff in a system. `y` is where its block starts and `top` the room above the
 * strings, made of the rows it needs: sections and chord names, ending brackets, P.M. and let
 * ring, then bends and bar numbers. `head` for the first staff of the system, which carries the
 * sections, endings, tempo and bar numbers. */
type Staff = {
  ti: number;
  tr: ScoreTrack;
  y: number;
  top: number;
  h: number;
  /** The height of the strings (or the drum lines), and the room under them. */
  staff: number;
  below: number;
  bars: BarBox[];
  head: boolean;
  /** The part's name, beside the first bar, when several parts share the page. */
  label?: string;
  names: boolean;
  chords: boolean;
  alt: boolean;
  pm: boolean;
  ring: boolean;
  whammy: boolean;
  /** Standard notation: its spelled notes and its top line (from `y`). */
  std?: { sd: StdTrack; top: number };
  /** The tab is drawn (not for staff alone, nor for drums). */
  tab: boolean;
  /** The first and last line drawn, from `y`: what the playhead and the loop shade. */
  box: [number, number];
};
/** A line of bars: the staves of the parts shown, one under another, their bars and beats lined up. */
type System = { y: number; h: number; staves: Staff[] };
type Layout = { systems: System[]; height: number; where: Map<number, [number, number]> };
type Part = { ti: number; tr: ScoreTrack; label?: string; std?: StdTrack; tab: boolean };

/** Room at the start of a system for its clefs (and key signature). */
function clefRoom(parts: Part[]): number {
  return Math.max(CLEF, ...parts.map((p) => (p.std ? 34 + Math.abs(p.std.key) * 7 + (p.std.key ? 4 : 0) : CLEF)));
}

/** Stems for the notes of a bar of standard notation: one way for every beat of a beamed group
 * (away from the note farthest from the middle line), and a flat beam clear of every notehead. */
function stdStems(bar: BarBox, sd: StdTrack, mb: MasterBar): Map<BeatBox, Stem> {
  const out = new Map<BeatBox, Stem>();
  const notesOf = (b: BeatBox) => (b.v ? sd.bars2 : sd.bars)[bar.m]?.[b.i] ?? [];
  // with a second voice the first has its stems up and the second down, whatever the notes
  const two = bar.beats2.some((b) => notesOf(b).length);
  const groups: [BeatBox[], boolean | null][] = [];
  for (const [voice, way] of [[bar.beats, two ? true : null], [bar.beats2, false]] as const) {
    const beats = voice.filter((b) => b.i >= 0 && notesOf(b).length);
    const grouped = new Set<BeatBox>();
    const gs = beamGroups(voice.filter((b) => b.i >= 0), mb);
    gs.forEach((g) => g.forEach((b) => grouped.add(b)));
    for (const b of beats) if (!grouped.has(b)) gs.push([b]);
    groups.push(...gs.map((g): [BeatBox[], boolean | null] => [g, way]));
  }
  for (const [g, way] of groups) {
    const all = g.flatMap((b) => notesOf(b).map((n) => n.pos));
    if (!all.length) continue;
    const lo = Math.max(...all);
    const hi = Math.min(...all);
    const up = way ?? lo - 4 > 4 - hi;
    const levels = Math.max(...g.map((b) => LEVELS(b.b.dur.value)));
    const more = Math.max(0, levels - 2) * 2;
    // the beam slants with the notes nearest it, first to last, by at most one space; flat when
    // a note between them reaches past both (or one) ends
    const near = (b: BeatBox) => (up ? Math.min : Math.max)(...notesOf(b).map((n) => n.pos));
    const first = g[0];
    const last = g[g.length - 1];
    const d = g.length > 1 ? near(last) - near(first) : 0;
    const inner = g.slice(1, -1).map(near);
    const beyond = inner.some((p) => (up ? p < Math.min(near(first), near(last)) : p > Math.max(near(first), near(last))));
    const rise = d && !beyond ? Math.sign(d) * Math.min(2, Math.ceil(Math.abs(d) / 2)) : 0;
    const span = Math.max(1, last.x - first.x);
    const t = (b: BeatBox) => (b.x - first.x) / span;
    // the beam's height at the first beat: every stem at least 3½ spaces, and (one voice) the
    // beam reaching the middle line half way along
    const mid = way === null ? [4 - rise / 2] : [];
    const base = up
      ? Math.min(...mid, ...g.map((b) => near(b) - 7 - rise * t(b))) - more
      : Math.max(...mid, ...g.map((b) => near(b) + 7 - rise * t(b))) + more;
    for (const b of g) {
      const end = base + rise * t(b);
      const ns = notesOf(b);
      // seconds: the upper of two on neighbouring steps goes right of an up stem, the lower left of a down one
      const heads = ns.map((n) => ({ n, dx: 0 }));
      if (up) {
        for (let i = heads.length - 2; i >= 0; i--) if (heads[i + 1].n.pos - heads[i].n.pos === 1 && heads[i + 1].dx === 0) heads[i].dx = 2 * HEAD;
      } else {
        for (let i = 1; i < heads.length; i++) if (heads[i].n.pos - heads[i - 1].n.pos === 1 && heads[i - 1].dx === 0) heads[i].dx = -2 * HEAD;
      }
      out.set(b, { up, end, heads });
    }
  }
  return out;
}

/** Columns for a chord's accidentals, right to left, so that none touches another. */
function accColumns(ns: StdNote[]): Map<StdNote, number> {
  const cols: number[][] = [];
  const out = new Map<StdNote, number>();
  for (const n of ns) {
    if (n.acc === null) continue;
    let c = 0;
    while (cols[c]?.some((p) => Math.abs(p - n.pos) < 6)) c++;
    (cols[c] ??= []).push(n.pos);
    out.set(n, c);
  }
  return out;
}

function layout(score: Score, shown: Part[], width: number): Layout {
  const CLEF = clefRoom(shown);
  let y = 0;
  const W = Math.max(200, width - 2 * MARGIN);
  // natural sizes: the beats of every part shown, on the ticks where any of them starts a beat
  const nat = score.bars.map((mb, m) => {
    const prev = score.bars[m - 1];
    const timeSig = !prev || prev.num !== mb.num || prev.den !== mb.den;
    const len = barTicks(mb);
    const per = shown.map(({ tr }) => {
      const beats: BeatBox[] = [];
      let tick = 0;
      (tr.bars[m]?.beats ?? []).forEach((b, i) => {
        const tk = ticks(b.dur);
        beats.push({ i, tick, ticks: tk, x: 0, w: 0, b });
        tick += tk;
      });
      if (!beats.length) beats.push({ i: -1, tick: 0, ticks: len, x: 0, w: 0, b: { dur: { value: 1 }, notes: [] } as Beat });
      return beats;
    });
    // the second voices, spaced together with the first
    const per2 = shown.map(({ tr }) => {
      const beats: BeatBox[] = [];
      let tick = 0;
      (tr.bars[m]?.voice2 ?? []).forEach((b, i) => {
        const tk = ticks(b.dur);
        beats.push({ i, tick, ticks: tk, x: 0, w: 0, b, v: 2 });
        tick += tk;
      });
      return beats;
    });
    const all = per.map((bs, p) => [...bs, ...per2[p]]);
    const starts = [...new Set(all.flat().map((b) => b.tick))].sort((a, b) => a - b);
    const end = Math.max(len, ...all.flatMap((bs) => bs.map((b) => b.tick + b.ticks)));
    // a stretch between two starts gets the room the beats over it ask for, each its share
    const seg = starts.map((t0, j) => {
      const t1 = starts[j + 1] ?? end;
      let w = 0;
      for (const bs of all) {
        for (const b of bs) {
          if (b.tick <= t0 && t0 < b.tick + b.ticks) w = Math.max(w, (slot(b.ticks) * Math.min(t1, b.tick + b.ticks) - slot(b.ticks) * t0) / b.ticks);
        }
      }
      return w || slot(t1 - t0);
    });
    // room for grace notes and strums: from the stretch before, or before the first beat
    let graceLead = 0;
    starts.forEach((t0, j) => {
      let room = 0;
      all.forEach((bs, p) => {
        for (const b of bs) {
          if (b.tick !== t0) continue;
          const sd = (b.v ? shown[p].std?.bars2 : shown[p].std?.bars)?.[m]?.[b.i] ?? [];
          const cols = sd.length ? Math.max(0, ...accColumns(sd).values()) + (sd.some((n) => n.acc !== null) ? 1 : 0) : 0;
          room = Math.max(room, (b.b.notes?.some((n) => n.grace) ? GRACE + (shown[p].std ? 4 : 0) : 0) + (b.b.stroke && b.b.notes?.length ? STRUM : 0) + cols * ACC);
        }
      });
      if (!room) return;
      if (j > 0) seg[j - 1] += room;
      else graceLead = room;
    });
    const segX: number[] = [];
    let acc = 0;
    for (const w of seg) {
      segX.push(acc);
      acc += w;
    }
    const lead = (timeSig ? TIMESIG : 0) + (mb.repeatOpen ? REPEAT : 0) + graceLead;
    const content = acc;
    const fixed = lead + PAD_L + PAD_R + (mb.repeatClose ? REPEAT : 0);
    return { m, timeSig, per, per2, starts, segX, lead, content, fixed };
  });
  // systems: fill greedily, then stretch the beats to the width
  const systems: System[] = [];
  let row: typeof nat = [];
  let used = CLEF;
  const flush = (last: boolean) => {
    if (!row.length) return;
    const content = row.reduce((s, b) => s + b.content, 0);
    const fixed = CLEF + row.reduce((s, b) => s + b.fixed, 0);
    const fill = (fixed + content) / W;
    const k = last && fill < 0.7 ? 1 : Math.max(0.5, (W - fixed) / content);
    // each part's bars, at the same places
    const barsOf = shown.map(() => [] as BarBox[]);
    let x = MARGIN + CLEF;
    for (const r of row) {
      const base = r.lead + PAD_L;
      const at = (tick: number) => {
        const j = r.starts.findIndex((t0) => t0 >= tick);
        return j < 0 ? r.content : r.segX[j];
      };
      const w = base + r.content * k + PAD_R + (score.bars[r.m].repeatClose ? REPEAT : 0);
      const place = (b: BeatBox): BeatBox => {
        const x0 = at(b.tick);
        return { ...b, x: base + x0 * k, w: (at(b.tick + b.ticks) - x0) * k };
      };
      r.per.forEach((bs, p) => {
        barsOf[p].push({ m: r.m, x, w, lead: r.lead, timeSig: r.timeSig, beats: bs.map(place), beats2: r.per2[p].map(place) });
      });
      x += w;
    }
    const sy = y;
    const staves: Staff[] = shown.map((part, p) => {
      const bars = barsOf[p];
      const drums = isDrums(part.tr);
      const head = p === 0;
      const notes = bars.flatMap((b) => [...b.beats, ...b.beats2].flatMap((x) => x.b.notes ?? []));
      const names = head && (systems.length === 0 || bars.some((b) => !!score.bars[b.m].section));
      const chords = bars.some((b) => b.beats.some((x) => !!x.b.text));
      const alt = head && bars.some((b) => !!score.bars[b.m].alternate);
      const pm = notes.some((x) => x.palmMute);
      const ring = notes.some((x) => x.letRing);
      const whammy = !drums && bars.some((b) => b.beats.some((x) => !!x.b.whammy));
      const rows = (names ? 24 : 0) + (chords ? 15 : 0) + (alt ? 13 : 0);
      const tabRows = 22 + (pm ? 10 : 0) + (ring ? 10 : 0) + (whammy ? WHAMMY : 0);
      let top = rows + tabRows + (drums ? DRUM_STEMS - 10 : 0);
      let staff = drums ? 4 * LINE : (part.tr.strings.length - 1) * S;
      const feet = drums && bars.some((b) => b.beats2.some((x) => x.b.notes?.length));
      let below = drums ? (feet ? DRUM_FEET : DRUM_BELOW) : BELOW;
      let std: Staff["std"];
      let box: [number, number];
      const tab = !drums && part.tab;
      if (part.std && !drums) {
        // how far the notes and stems reach over and under the five lines
        let hi = 0;
        let lo = 8;
        for (const bar of bars) {
          bar.stems = stdStems(bar, part.std, score.bars[bar.m]);
          bar.stems.forEach((s, b) => {
            const ps = s.heads.map((h) => h.n.pos);
            hi = Math.min(hi, ...ps, ...(b.b.dur.value >= 2 ? [s.end] : []));
            lo = Math.max(lo, ...ps, ...(b.b.dur.value >= 2 ? [s.end] : []));
          });
        }
        const over = Math.max(24, -hi * HALF + 14);
        const under = Math.max(20, (lo - 8) * HALF + 14);
        std = { sd: part.std, top: rows + over };
        if (tab) {
          top = std.top + STAFF + under + tabRows - 8;
          below = 14;
          box = [std.top, top + staff];
        } else {
          top = std.top;
          staff = STAFF;
          below = under + (pm ? 12 : 0) + (ring ? 12 : 0);
          box = [top, top + staff];
        }
      } else box = [top, top + staff];
      const st: Staff = { ti: part.ti, tr: part.tr, y, top, h: top + staff + below, staff, below, bars, head, label: part.label, names, chords, alt, pm, ring, whammy, std, tab, box };
      y += st.h;
      return st;
    });
    y += GAP;
    systems.push({ y: sy, h: y - sy, staves });
    row = [];
    used = CLEF;
  };
  for (const r of nat) {
    const w = r.fixed + r.content;
    if (row.length && used + w > W) flush(false);
    // a time signature at the start of a system is shown anyway
    row.push(r);
    used += w;
  }
  flush(true);
  const where = new Map<number, [number, number]>();
  systems.forEach((s, si) => s.staves[0]?.bars.forEach((b, bi) => where.set(b.m, [si, bi])));
  return { systems, height: y, where };
}

/** The staff of a part in a system, if it is shown. */
const staffOf = (s: System, ti: number) => s.staves.find((x) => x.ti === ti);

/** x of a tick inside a laid-out bar (absolute). */
function xAt(bar: BarBox, tick: number): number {
  const beats = bar.beats;
  let k = beats.length - 1;
  for (let i = 0; i < beats.length; i++) {
    if (tick < beats[i].tick + beats[i].ticks) {
      k = i;
      break;
    }
  }
  const b = beats[k];
  const f = Math.max(0, Math.min(1, (tick - b.tick) / Math.max(1, b.ticks)));
  return bar.x + b.x + ANCHOR + f * b.w;
}

/** The tick nearest an x inside a bar: a beat's start when close to one, else on the sixteenth grid. */
function tickNear(bar: BarBox, x: number, len: number): number {
  for (const b of bar.beats) {
    if (Math.abs(bar.x + b.x + ANCHOR - x) <= 8 && b.i >= 0) return b.tick;
  }
  const beats = bar.beats;
  for (const b of beats) {
    const x0 = bar.x + b.x + ANCHOR;
    if (x < x0 + b.w || b === beats[beats.length - 1]) {
      const f = Math.max(0, (x - x0) / Math.max(1, b.w));
      const t = b.tick + f * b.ticks;
      return Math.max(0, Math.min(len - SIXTEENTH, Math.round(t / SIXTEENTH) * SIXTEENTH));
    }
  }
  return 0;
}

function fretText(n: ScoreNote): string {
  if (n.dead) return "x";
  if (n.harmonic) return `<${n.fret}>`;
  if (n.tie || n.ghost) return `(${n.fret})`;
  return String(n.fret);
}

/** A whammy bar's depth in tones, signed: "−½", "−2½", "+½". */
function whammyText(semitones: number): string {
  const tones = Math.round(Math.abs(semitones)) / 2;
  const whole = Math.floor(tones);
  const text = (whole ? String(whole) : "") + (tones - whole ? "½" : "");
  return (semitones < 0 ? "−" : "+") + (text || "0");
}

function bendText(peak: number): string {
  const tones = Math.round(peak * 2) / 4; // semitones → whole tones, to a quarter
  if (Math.abs(tones - 0.5) < 0.13) return "½";
  if (Math.abs(tones - 1) < 0.13) return "full";
  if (Math.abs(tones - 0.25) < 0.13) return "¼";
  return Number.isInteger(tones) ? String(tones) : `${Math.floor(tones)}½`;
}

type Props = {
  score: Score;
  track: number;
  onTrack: (i: number) => void;
  position: number;
  /** High-frequency playhead stream for smooth 60+ fps cursor motion without re-rendering the page. */
  onPosition?: SubscribePosition;
  now?: () => number;
  playing: boolean;
  sel: Sel | null;
  /** A place clicked; `extend` when Shift was held (to stretch a selection). */
  onSelect: (s: Sel, extend?: boolean) => void;
  /** Beats picked across, from one place to another (in order), shaded. */
  range?: { from: Sel; to: Sel } | null;
  /** Bars looped (first and last), shaded as the loop is on the song page. */
  loopBars?: [number, number] | null;
  onPrint: () => void;
  /** Per track, the controls shown beside its name in the parts panel (mute, solo…). */
  partControls?: (i: number) => React.ReactNode;
  /** Per track, its colour (that of its stem). */
  colorOf?: (i: number) => string;
  /** Per part, a short line under its name (or a control, such as its sound). */
  partNote?: (i: number) => React.ReactNode;
  /** When the score plays on its own (not over a recording): its bars as played, repeats
   * written out, with their beat times. */
  timeline?: { bar: number; times: number[] }[];
  /** Other parts shown on the page with the one picked, one staff under another. */
  shown?: number[];
  onShown?: (parts: number[]) => void;
};

export function ScorePage({ score, track, onTrack, position, onPosition, now, playing, sel, onSelect, range, loopBars, onPrint, timeline, partControls, colorOf, partNote, shown, onShown }: Props) {
  const wrap = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = wrap.current?.querySelector<HTMLElement>(".score-paper");
    if (!el) return;
    // the room inside the padding
    const inner = () => {
      const cs = getComputedStyle(el);
      return el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    };
    const ro = new ResizeObserver(() => setWidth(inner()));
    ro.observe(el);
    setWidth(inner());
    return () => ro.disconnect();
  }, []);
  // the parts: the fretted tracks, then the drums
  const parts = useMemo(() => [...score.tracks, ...(score.drums ?? [])], [score.tracks, score.drums]);
  const ti = Math.min(Math.max(0, track), parts.length - 1);
  const tr = parts[ti];
  const drums = !!tr && isDrums(tr);
  const names = useMemo(() => partNames(parts), [parts]);
  // the parts on the page, in order: the one picked and those shown with it
  const onPage = useMemo(() => [...new Set([ti, ...(shown ?? [])])].filter((i) => i >= 0 && i < parts.length).sort((a, b) => a - b), [ti, shown, parts.length]);
  const several = onPage.length > 1;
  const [notation, setNotationState] = useState<Notation>(() => (localStorage.getItem("prisjam.notation") as Notation) || "both");
  const setNotation = (n: Notation) => {
    localStorage.setItem("prisjam.notation", n);
    setNotationState(n);
  };
  // the panels beside and under the page, each folded away for more room
  const [partsHidden, setPartsHiddenState] = useState(() => localStorage.getItem("prisjam.partsHidden") === "1");
  const setPartsHidden = (h: boolean) => {
    localStorage.setItem("prisjam.partsHidden", h ? "1" : "0");
    setPartsHiddenState(h);
  };
  const [neckHidden, setNeckHiddenState] = useState(() => localStorage.getItem("prisjam.fretboardHidden") === "1");
  const setNeckHidden = (h: boolean) => {
    localStorage.setItem("prisjam.fretboardHidden", h ? "1" : "0");
    setNeckHiddenState(h);
  };
  const [zoom, setZoomState] = useState(() => Number(localStorage.getItem("prisjam.scoreZoom")) || 1);
  const setZoom = (z: number) => {
    const v = Math.round(Math.min(2, Math.max(0.6, z)) * 100) / 100;
    localStorage.setItem("prisjam.scoreZoom", String(v));
    setZoomState(v);
  };
  // the key every fretted part is written in, and each part's notes spelled in it
  const key = useMemo(() => guessKey(score.tracks), [score.tracks]);
  const stds = useMemo(() => (notation === "tab" ? null : parts.map((p) => (isDrums(p) ? undefined : stdTrack(p, key)))), [parts, key, notation]);
  const lay = useMemo(
    () =>
      tr && width
        ? layout(
            score,
            onPage.map((i) => ({ ti: i, tr: parts[i], label: several ? names[i] : undefined, std: stds?.[i], tab: notation !== "staff" })),
            width / zoom,
          )
        : null,
    [score, tr, width, onPage, parts, names, several, stds, notation, zoom],
  );
  const showWith = (i: number) => {
    if (!onShown) return;
    const others = onPage.filter((j) => j !== ti);
    if (i !== ti) onShown(others.includes(i) ? others.filter((j) => j !== i) : [...others, i]);
    else if (others.length) {
      // taking the picked part off the page: the next one shown is picked
      onShown(others.slice(1));
      onTrack(others[0]);
    }
  };

  // where the playhead is: bar, tick, and its system
  const anchored = score.bars.length > 0 && score.bars.every((b) => (b.times?.length ?? 0) === b.num + 1);
  const locate = (pos: number): [number, number] => {
    if (timeline) {
      const ti_ = timeline.findIndex((x) => x.times[0] <= pos && pos < x.times[x.times.length - 1]);
      return ti_ >= 0 && score.bars[timeline[ti_].bar] ? [timeline[ti_].bar, ti_] : [-1, -1];
    }
    return anchored ? [barAt(score, pos), -1] : [-1, -1];
  };
  const [liveBar, setLiveBar] = useState<[number, number] | null>(null);
  useEffect(() => {
    if (!onPosition) {
      setLiveBar(null);
      return;
    }
    const sync = (pos: number) => {
      const next = locate(pos);
      setLiveBar((prev) => (prev && prev[0] === next[0] && prev[1] === next[1] ? prev : next));
    };
    sync(now ? now() : position);
    return onPosition(sync);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onPosition, now, score, timeline, anchored]);
  const [m, tlIdx] = liveBar ?? locate(position);
  const playBar: MasterBar | undefined =
    m < 0
      ? undefined
      : timeline && tlIdx >= 0 && timeline[tlIdx]
        ? { ...score.bars[m], times: timeline[tlIdx].times }
        : score.bars[m];
  const at = lay && m >= 0 ? lay.where.get(m) : undefined;
  const sys = at ? at[0] : -1;

  // Only the lines near the window are drawn, a window's height above and below it; the rest
  // keep their room, empty, so a long song opens, zooms and changes notation quickly. Printing
  // draws them all.
  const [near, setNear] = useState<[number, number]>([0, 8]);
  const [printing, setPrinting] = useState(0);
  const layRef = useRef(lay);
  layRef.current = lay;
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const measure = useRef(() => {});
  measure.current = () => {
    const el = wrap.current;
    const l = layRef.current;
    const sheet = el?.querySelector<HTMLElement>(".score-page-sheet");
    if (!el || !l || !sheet) return;
    const z = zoomRef.current;
    // the window, in the sheet's own units
    const top = (el.getBoundingClientRect().top - sheet.getBoundingClientRect().top) / z;
    const h = el.clientHeight / z;
    const [lo, hi] = [top - h, top + 2 * h];
    let a = l.systems.findIndex((x) => x.y + x.h >= lo);
    if (a < 0) a = l.systems.length;
    let b = a;
    while (b + 1 < l.systems.length && l.systems[b + 1].y <= hi) b++;
    setNear((v) => (v[0] === a && v[1] === b ? v : [a, b]));
  };
  useLayoutEffect(() => measure.current(), [lay, zoom]);
  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    let raf = 0;
    const later = () => {
      if (!raf)
        raf = requestAnimationFrame(() => {
          raf = 0;
          measure.current();
        });
    };
    el.addEventListener("scroll", later, { passive: true });
    const ro = new ResizeObserver(later);
    ro.observe(el);
    return () => {
      el.removeEventListener("scroll", later);
      ro.disconnect();
      cancelAnimationFrame(raf);
    };
  }, []);
  // printing: every line, until the print is done (or, where the page hears nothing of it, the
  // first scroll or click after it)
  useEffect(() => {
    const before = () => flushSync(() => setPrinting(Date.now()));
    const after = () => setPrinting(0);
    window.addEventListener("beforeprint", before);
    window.addEventListener("afterprint", after);
    return () => {
      window.removeEventListener("beforeprint", before);
      window.removeEventListener("afterprint", after);
    };
  }, []);
  useEffect(() => {
    const el = wrap.current;
    if (!printing || !el) return;
    const done = () => {
      if (Date.now() - printing > 1500) setPrinting(0);
    };
    el.addEventListener("wheel", done, { passive: true });
    el.addEventListener("pointerdown", done);
    return () => {
      el.removeEventListener("wheel", done);
      el.removeEventListener("pointerdown", done);
    };
  }, [printing]);
  const print = () => {
    flushSync(() => setPrinting(Date.now()));
    onPrint();
  };

  // keep the playing system in view
  useEffect(() => {
    const el = wrap.current;
    if (!el || !lay || sys < 0 || !playing) return;
    const s = lay.systems[sys];
    const sheet = el.querySelector<HTMLElement>(".score-page-sheet");
    const top = s.y * zoom + (sheet ? sheet.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop : 0);
    if (top < el.scrollTop || top + s.h * zoom > el.scrollTop + el.clientHeight) {
      el.scrollTo({ top: Math.max(0, top - el.clientHeight * 0.25), behavior: "smooth" });
    }
  }, [sys, playing, lay, zoom]);

  const pick = (e: React.PointerEvent<SVGSVGElement>, si: number) => {
    if (!lay || !tr) return;
    const sys_ = lay.systems[si];
    const r = e.currentTarget.getBoundingClientRect();
    const x = (e.clientX - r.left) / zoom;
    const y = (e.clientY - r.top) / zoom + sys_.y;
    // the staff clicked: the one whose block holds the place
    const s = sys_.staves.find((st) => y < st.y + st.h) ?? sys_.staves[sys_.staves.length - 1];
    const bar = s.bars.find((b) => x >= b.x && x < b.x + b.w) ?? (x < s.bars[0].x ? s.bars[0] : undefined);
    if (!bar) return;
    const sy = y - s.y - s.top;
    const tick = tickNear(bar, x, barTicks(score.bars[bar.m]));
    let string = isDrums(s.tr) ? 1 : Math.max(1, Math.min(s.tr.strings.length, Math.round(sy / S) + 1));
    if (s.std && (!s.tab || y < s.y + s.std.top + STAFF + 20)) {
      // on the five lines: the string of the note nearest the place clicked, if the beat has notes
      const beat = bar.beats.find((b) => b.i >= 0 && b.tick === tick);
      const ns = beat ? (s.std.sd.bars[bar.m]?.[beat.i] ?? []) : [];
      const pos = (y - s.y - s.std.top) / HALF;
      const near = ns.reduce<StdNote | null>((a, n) => (!a || Math.abs(n.pos - pos) < Math.abs(a.pos - pos) ? n : a), null);
      string = near ? near.note.string : sel && sel.track === s.ti ? sel.string : 1;
    }
    if (s.ti !== ti) {
      // the part picked moves to the staff clicked; the one picked before stays on the page
      onShown?.(onPage.filter((j) => j !== s.ti));
      onTrack(s.ti);
    }
    onSelect({ track: s.ti, bar: bar.m, tick, string }, e.shiftKey);
  };

  // for the fretboard: the notes sounding now and the rest of their bar, or, stopped with a
  // place picked on the page, the notes there
  const picked = !playing && sel && sel.track === ti ? sel : null;
  const sounding = useMemo(() => {
    if (!tr || drums) return null;
    let bar_: number;
    let tick: number;
    if (picked) [bar_, tick] = [picked.bar, picked.tick];
    else if (m >= 0 && playBar) [bar_, tick] = [m, tickAt(playBar, position)];
    else return null;
    const m_ = bar_;
    // both voices: the beat of each that holds the tick
    const voices = [tr.bars[m_]?.beats ?? [], tr.bars[m_]?.voice2 ?? []];
    const now: ScoreNote[] = [];
    for (const beats of voices) {
      let at = 0;
      for (const b of beats) {
        const len = ticks(b.dur);
        if (tick >= at && tick < at + len) now.push(...(b.notes ?? []));
        at += len;
      }
    }
    const bar = voices.flat().flatMap((b) => b.notes ?? []);
    return { now, bar };
  }, [tr, drums, m, playBar, position, picked?.bar, picked?.tick]);

  return (
    <div className="score-view">
      <div className={`score-main${partsHidden ? " no-parts" : ""}`}>
        <div className="score-toolbar" role="toolbar" aria-label={t("Score")}>
          {!drums && (
            <div className="seg-ctl" role="radiogroup" aria-label={t("Notation")}>
              {(
                [
                  ["both", t("Staff + tab")],
                  ["staff", t("Staff")],
                  ["tab", t("Tab")],
                ] as [Notation, string][]
              ).map(([k, label]) => (
                <button key={k} role="radio" aria-checked={notation === k} className={notation === k ? "on" : ""} onClick={() => setNotation(k)}>
                  {label}
                </button>
              ))}
            </div>
          )}
          <div className="zoom-ctl" aria-label={t("Zoom")}>
            <button className="quiet icon" onClick={() => setZoom(zoom - 0.1)} disabled={zoom <= 0.6} title={t("Smaller")} aria-label={t("Smaller")}>
              −
            </button>
            <button className="quiet zoom-val" onClick={() => setZoom(1)} title={t("Back to 100%")}>
              {Math.round(zoom * 100)}%
            </button>
            <button className="quiet icon" onClick={() => setZoom(zoom + 0.1)} disabled={zoom >= 2} title={t("Larger")} aria-label={t("Larger")}>
              +
            </button>
          </div>
          <span className="score-toolbar-gap" />
          {tr && !drums && (
            <span className="score-tuning">
              {t("Tuning")} <b>{tr.strings.slice().reverse().map(stringName).join(" ")}</b>
              {tr.capo ? ` · ${t("capo {n}", { n: tr.capo })}` : ""}
            </span>
          )}
          <div className="seg-ctl panels">
            {!drums && (
              <button aria-pressed={!neckHidden} className={neckHidden ? "" : "on"} onClick={() => setNeckHidden(!neckHidden)} title={neckHidden ? t("Show the fretboard") : t("Hide the fretboard")}>
                {t("Fretboard")}
              </button>
            )}
            <button aria-pressed={!partsHidden} className={partsHidden ? "" : "on"} onClick={() => setPartsHidden(!partsHidden)} title={partsHidden ? t("Show the parts") : t("Hide the parts")}>
              {t("Parts")}
            </button>
          </div>
          <button className="quiet" onClick={print} title={t("Print the page, or save it as a PDF")}>
            {t("Print…")}
          </button>
        </div>
        <div className="score-page-body" ref={wrap}>
          <div className="score-paper">
          <div className="score-page-print-title">
            <h1>{score.title}</h1>
            {score.artist && <p>{score.artist}</p>}
            {tr && <p>{onPage.map((i) => names[i]).join(", ")}</p>}
            {score.source && <p className="source">{t("Tab from {site}: {artist} – {title}", { site: score.source.site, artist: score.source.artist, title: score.source.title })}</p>}
          </div>
          {tr && !drums && <ChordStrip track={tr} />}
          {lay && tr && (
            <div className="score-page-sheet" style={{ height: lay.height * zoom }}>
              {lay.systems.map((s, si) => {
                // a line far from the window keeps its room, empty
                const drawn = !!printing || (si >= near[0] && si <= near[1]);
                return (
                  <svg
                    key={si}
                    className={`score-system${playing && sys >= 0 && si !== sys ? " later" : ""}`}
                    width={width}
                    height={s.h * zoom}
                    viewBox={`0 ${s.y} ${width / zoom} ${s.h}`}
                    onPointerDown={(e) => pick(e, si)}
                  >
                    {drawn && several && (
                      // the staves of a line, held together on the left
                      <line
                        className="sp-brace"
                        x1={MARGIN - 4}
                        x2={MARGIN - 4}
                        y1={s.staves[0].y + s.staves[0].box[0]}
                        y2={s.staves[s.staves.length - 1].y + s.staves[s.staves.length - 1].box[1]}
                      />
                    )}
                    {drawn &&
                      s.staves.map((st) => (
                      <SystemView key={st.ti} s={st} score={score} tr={st.tr} staff={st.staff} width={width / zoom} first={si === 0} focus={several && st.ti === ti} />
                    ))}
                  </svg>
                );
              })}
              <Overlay lay={lay} playBar={playBar} position={position} onPosition={onPosition} now={now} m={m} sel={sel} range={range ?? null} loopBars={loopBars ?? null} width={width} zoom={zoom} />
            </div>
          )}
          </div>
        </div>
        <aside className="score-parts" hidden={partsHidden}>
          <h3>{t("Parts")}</h3>
          <div className="score-part-list" role="tablist" aria-label={t("Tracks")}>
            {parts.map((x, i) => (
              <div
                key={i}
                role="tab"
                tabIndex={0}
                aria-selected={i === ti}
                className={`score-part${i === ti ? " on" : ""}`}
                style={{ "--c": colorOf?.(i) ?? "var(--s-guitar)" } as React.CSSProperties}
                onClick={() => {
                  // a part picked from the list is shown alone
                  onShown?.([]);
                  onTrack(i);
                }}
                onKeyDown={(e) => {
                  if (e.key !== "Enter" && e.key !== " ") return;
                  onShown?.([]);
                  onTrack(i);
                }}
              >
                <i className="dot" />
                <div className="score-part-name">
                  <b title={x.name && x.name !== names[i] ? t("Called “{name}” in the file", { name: x.name }) : undefined}>{names[i]}</b>
                  <small onClick={(e) => e.stopPropagation()}>{partNote?.(i) ?? (isDrums(x) ? t("Drum kit") : x.strings.slice().reverse().map(stringName).join(" "))}</small>
                </div>
                {(partControls || onShown) && (
                  <div className="score-part-ctl" onClick={(e) => e.stopPropagation()}>
                    {onShown && parts.length > 1 && (
                      <button
                        className={`ms stack${onPage.includes(i) && several ? " on" : ""}`}
                        aria-pressed={onPage.includes(i) && several}
                        disabled={i === ti && !several}
                        title={onPage.includes(i) && several ? t("Take it off the page") : t("Show it on the page with the others")}
                        onClick={() => showWith(i)}
                      >
                        <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                          <path d="M1 1.5h10M1 4h10M1 8h10M1 10.5h10" />
                        </svg>
                      </button>
                    )}
                    {partControls?.(i)}
                  </div>
                )}
              </div>
            ))}
          </div>
        </aside>
      </div>
      {tr && !drums && !neckHidden && <Fretboard track={tr} now={sounding?.now ?? []} bar={sounding?.bar ?? []} color={colorOf?.(ti) ?? "var(--s-guitar)"} onHide={() => setNeckHidden(true)} />}
    </div>
  );
}

/** A neck with the notes sounding now (filled) and the rest of the bar (rings). */
function Fretboard({ track, now, bar, color, onHide }: { track: ScoreTrack; now: ScoreNote[]; bar: ScoreNote[]; color: string; onHide: () => void }) {
  useLang();
  const wrap = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  // a short window: strings closer together, so the page keeps its room
  const short = useMedia("(max-height: 860px)");
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const inner = () => {
      const cs = getComputedStyle(el);
      return el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    };
    const ro = new ResizeObserver(() => setW(inner()));
    ro.observe(el);
    setW(inner());
    return () => ro.disconnect();
  }, []);
  const n = track.strings.length;
  const frets = Math.min(24, Math.max(15, track.frets || 22));
  const shown = Math.min(frets, Math.max(15, ...bar.map((x) => x.fret + 1)));
  const gap = short ? 10 : 12;
  const x0 = 52;
  const y0 = short ? 9 : 12;
  const fw = Math.max(100, w - x0 - 4);
  const xOf = (f: number) => x0 + (fw * (f - 0.5)) / shown;
  const lineX = (k: number) => x0 + (fw * k) / shown;
  const yOf = (s: number) => y0 + (s - 1) * gap;
  const parts: React.ReactNode[] = [];
  for (let k = 0; k <= shown; k++) {
    parts.push(<line key={`f${k}`} className={k === 0 ? "fb-nut" : "fb-fret"} x1={lineX(k)} x2={lineX(k)} y1={y0} y2={yOf(n)} />);
  }
  for (let s = 1; s <= n; s++) {
    parts.push(<line key={`s${s}`} className="fb-string" x1={x0} x2={x0 + fw} y1={yOf(s)} y2={yOf(s)} style={{ strokeWidth: 0.7 + (s - 1) * 0.25 }} />);
    parts.push(
      <text key={`n${s}`} className="fb-label" x={x0 - 34} y={yOf(s) + 3.5} textAnchor="middle">
        {stringName(track.strings[s - 1])}
      </text>,
    );
  }
  const mid = y0 + ((n - 1) * gap) / 2;
  for (const k of [3, 5, 7, 9, 15, 17, 19, 21]) if (k <= shown) parts.push(<circle key={`d${k}`} className="fb-dot" cx={xOf(k)} cy={mid} r={3.2} />);
  if (12 <= shown) parts.push(<circle key="d12a" className="fb-dot" cx={xOf(12)} cy={mid - gap} r={3.2} />, <circle key="d12b" className="fb-dot" cx={xOf(12)} cy={mid + gap} r={3.2} />);
  for (const k of [3, 5, 7, 9, 12, 15, 17, 19, 21, 24]) {
    if (k <= shown) {
      parts.push(
        <text key={`l${k}`} className="fb-label" x={xOf(k)} y={yOf(n) + 15} textAnchor="middle">
          {k}
        </text>,
      );
    }
  }
  const at = (x: ScoreNote) => (x.fret === 0 ? x0 - 12 : xOf(x.fret));
  const key = (x: ScoreNote) => `${x.string}.${x.fret}`;
  const lit = new Set(now.filter((x) => !x.dead && !x.tie).map(key));
  const ringed = new Set<string>();
  for (const x of bar) {
    // a place played twice in the bar gets one ring
    if (x.dead || lit.has(key(x)) || ringed.has(key(x)) || x.fret > shown) continue;
    ringed.add(key(x));
    parts.push(<circle key={`r${key(x)}`} className="fb-ring" cx={at(x)} cy={yOf(x.string)} r={7} style={{ stroke: color }} />);
  }
  for (const x of now) {
    if (x.dead || x.fret > shown) continue;
    parts.push(
      <g key={`o${key(x)}`}>
        <circle cx={at(x)} cy={yOf(x.string)} r={8.5} style={{ fill: color }} />
        <text className="fb-on" x={at(x)} y={yOf(x.string) + 3.6} textAnchor="middle">
          {x.fret}
        </text>
      </g>,
    );
  }
  return (
    <div className="fretboard" ref={wrap}>
      <button className="fretboard-hide quiet icon" onClick={onHide} title={t("Hide the fretboard")} aria-label={t("Hide the fretboard")}>
        ×
      </button>
      {w > 0 && (
        <svg width={w} height={y0 + (n - 1) * gap + 22} aria-hidden="true">
          {parts}
        </svg>
      )}
    </div>
  );
}

/** The playhead and the picked note, over the page. */
function Overlay({
  lay,
  playBar,
  position,
  onPosition,
  now,
  m,
  sel,
  range,
  loopBars,
  width,
  zoom,
}: {
  lay: Layout;
  playBar?: MasterBar;
  position: number;
  onPosition?: SubscribePosition;
  now?: () => number;
  m: number;
  sel: Sel | null;
  range: { from: Sel; to: Sel } | null;
  loopBars: [number, number] | null;
  width: number;
  zoom: number;
}) {
  const headRef = useRef<SVGLineElement>(null);
  const parts: React.ReactNode[] = [];
  /** A bar of a system: its staves and where it is. */
  const place = (mb: number) => {
    const at = lay.where.get(mb);
    return at ? { s: lay.systems[at[0]], bi: at[1] } : null;
  };
  const playPlace = m >= 0 && playBar ? place(m) : null;
  const playFirstBar = playPlace?.s.staves[0]?.bars[playPlace.bi];

  useEffect(() => {
    if (!onPosition || !playBar || !playFirstBar) return;
    const sync = (pos: number) => {
      const el = headRef.current;
      if (!el) return;
      const x = xAt(playFirstBar, tickAt(playBar, pos));
      const sx = String(x);
      el.setAttribute("x1", sx);
      el.setAttribute("x2", sx);
    };
    sync(now ? now() : position);
    return onPosition(sync);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onPosition, now, playBar, playFirstBar]);
  if (loopBars) {
    for (let mb = loopBars[0]; mb <= loopBars[1]; mb++) {
      const p = place(mb);
      if (!p) continue;
      for (const st of p.s.staves) {
        const bar = st.bars[p.bi];
        parts.push(<rect key={`l${mb}.${st.ti}`} className="sp-loop" x={bar.x} y={st.y + st.box[0] - 9} width={bar.w} height={st.box[1] - st.box[0] + 18} />);
      }
    }
  }
  if (range) {
    for (let mb = range.from.bar; mb <= range.to.bar; mb++) {
      const p = place(mb);
      const st = p && staffOf(p.s, range.from.track);
      if (!p || !st) continue;
      const bar = st.bars[p.bi];
      const x0 = mb === range.from.bar ? xAt(bar, range.from.tick) - 10 : bar.x;
      const x1 = mb === range.to.bar ? xAt(bar, range.to.tick) + 10 : bar.x + bar.w;
      parts.push(<rect key={`r${mb}`} className="sp-range" x={x0} y={st.y + st.box[0] - 9} width={Math.max(4, x1 - x0)} height={st.box[1] - st.box[0] + 18} rx={3} />);
    }
  }
  if (m >= 0 && playBar) {
    const p = playPlace;
    if (p) {
      const first = p.s.staves[0];
      const last = p.s.staves[p.s.staves.length - 1];
      const x = xAt(first.bars[p.bi], tickAt(playBar, now ? now() : position));
      for (const st of p.s.staves) {
        const bar = st.bars[p.bi];
        parts.push(<rect key={`bar${st.ti}`} className="sp-now-bar" x={bar.x} y={st.y + st.box[0] - 6} width={bar.w} height={st.box[1] - st.box[0] + 12} />);
      }
      parts.push(<line key="head" ref={headRef} className="sp-playhead" x1={x} x2={x} y1={first.y + first.box[0] - 10} y2={last.y + last.box[1] + Math.min(last.below, 24) - 4} />);
    }
  }
  if (sel) {
    const p = place(sel.bar);
    const st = p && staffOf(p.s, sel.track);
    if (p && st) {
      const bar = st.bars[p.bi];
      const x = xAt(bar, sel.tick);
      const onBeat = bar.beats.some((b) => b.i >= 0 && Math.abs(b.tick - sel.tick) < 1);
      if (st.tab) {
        const y = st.y + st.top + (sel.string - 1) * S;
        parts.push(<rect key="sel" className={`sp-sel${onBeat ? "" : " off"}`} x={x - 9} y={y - 7.5} width={18} height={15} rx={3} />);
      }
      if (st.std) {
        // on the staff: the picked note's head, or the beat's place
        const beat = bar.beats.find((b) => b.i >= 0 && Math.abs(b.tick - sel.tick) < 1);
        const head = beat && bar.stems?.get(beat)?.heads.find((h) => h.n.note.string === sel.string);
        const sy = st.y + st.std.top;
        if (head) parts.push(<rect key="sels" className="sp-sel" x={x + head.dx - 8} y={sy + head.n.pos * HALF - 6.5} width={16} height={13} rx={6.5} />);
        else if (!st.tab) parts.push(<rect key="sels" className={`sp-sel${onBeat ? "" : " off"}`} x={x - 8} y={sy - 6} width={16} height={STAFF + 12} rx={3} />);
      }
    }
  }
  return (
    <svg className="score-overlay" width={width} height={lay.height * zoom} viewBox={`0 0 ${width / zoom} ${lay.height}`} aria-hidden="true">
      {parts}
    </svg>
  );
}

/** `focus` marks the part picked when several are shown. */
type SysProps = { s: Staff; score: Score; tr: ScoreTrack; staff: number; width: number; first: boolean; focus: boolean };

const SystemView = memo(function SystemView(props: SysProps) {
  if (isDrums(props.tr)) return <DrumSystem {...props} />;
  return (
    <>
      {props.s.std && <StdSystem {...props} />}
      {props.s.tab && <TabSystem {...props} />}
    </>
  );
});

const TabSystem = function TabSystem(props: SysProps) {
  const { s, score, tr, staff, width } = props;
  const n = tr.strings.length;
  const top = s.y + s.top;
  // rows over the strings, from the strings up
  const overY = top - 9;
  const pmY = top - 23;
  const ringY = pmY - (s.pm ? 10 : 0);
  const whammyY = ringY - (s.ring ? 10 : 0) - 5;
  const altY = s.y + (s.names ? 24 : 0) + (s.chords ? 15 : 0) + 4;
  const bottom = top + staff;
  const yOf = (str: number) => top + (str - 1) * S;
  const out: React.ReactNode[] = [];
  const x0 = MARGIN;
  const x1 = s.bars.length ? s.bars[s.bars.length - 1].x + s.bars[s.bars.length - 1].w : width - MARGIN;

  // strings and the TAB clef
  for (let k = 1; k <= n; k++) out.push(<line key={`s${k}`} className="sp-string" x1={x0} x2={x1} y1={yOf(k)} y2={yOf(k)} />);
  out.push(<line key="open" className="sp-barline" x1={x0} x2={x0} y1={top} y2={bottom} />);
  const clefY = top + staff / 2;
  ["T", "A", "B"].forEach((c, i) => (
    out.push(
      <text key={`c${i}`} className="sp-clef" x={x0 + 10} y={clefY + (i - 1) * Math.min(13, staff / 3)} dominantBaseline="central" textAnchor="middle">
        {c}
      </text>,
    )
  ));
  if (!s.std) out.push(...heading(props, x0, top));

  // every note of the system, for hammer-on and slide lines to the next note on the string
  type At = { x: number; bar: number; beat: string; n: ScoreNote };
  const byString = new Map<number, At[]>();

  s.bars.forEach((bar) => {
    const mb = score.bars[bar.m];
    const bx = bar.x;
    out.push(...barFrame(s, score, bar, props.first, x0, top, staff, altY, !s.std));

    // beats
    const pm: [number, number][] = [];
    const ring: [number, number][] = [];
    [...bar.beats, ...bar.beats2].forEach((b) => {
      const x = bx + b.x + ANCHOR;
      const bk = `${bar.m}.${b.v ? "v" : ""}${b.i}`;
      if (b.b.text && !s.std && !b.v) {
        out.push(
          <text key={`tx${bk}`} className="sp-chord" x={x} y={s.y + 14 + (s.names ? 24 : 0)} textAnchor="middle">
            {b.b.text}
          </text>,
        );
      }
      const wb = b.b.whammy;
      if (wb && b.b.notes?.length) {
        // the bar's curve over the beat, its deepest point in tones over its start
        const len = Math.max(12, b.w - 6);
        const wy = (st: number) => whammyY - Math.max(-6, Math.min(6, st * 1.5));
        const d = wb.points.map((p, k) => `${k ? "L" : "M"}${x + p.at * len} ${wy(p.semitones)}`).join(" ");
        const deepest = wb.points.reduce((m, p) => (Math.abs(p.semitones) > Math.abs(m) ? p.semitones : m), 0);
        out.push(
          <g key={`wb${bk}`} className="sp-whammy">
            <title>{t("Whammy bar")}</title>
            <line className="base" x1={x} x2={x + len} y1={whammyY} y2={whammyY} />
            <path d={d} />
            <text className="sp-tiny" x={x - 1} y={whammyY - 6}>
              {whammyText(deepest)}
            </text>
          </g>,
        );
      }
      const struck = (b.b.notes ?? []).filter((q) => !q.tie && q.string >= 1 && q.string <= n);
      if (b.b.stroke && struck.length) {
        // a strum: an arrow left of the chord the way the hand goes, up the staff for a down strum
        const ys = struck.map((q) => yOf(q.string));
        const top = Math.min(...ys) - 6;
        const bot = Math.max(...ys) + 6;
        const half = Math.max(...struck.map((q) => (5.4 * fretText(q).length + 3) / 2));
        const ax = x - half - 3 - (struck.some((q) => q.grace) ? GRACE : 0);
        const up = b.b.stroke.up;
        const tip = up ? bot : top;
        const d = up ? -1 : 1;
        out.push(
          <path key={`sk${bk}`} className="sp-strum" d={`M${ax} ${top} L${ax} ${bot} M${ax - 2.5} ${tip + d * 4} L${ax} ${tip} L${ax + 2.5} ${tip + d * 4}`}>
            <title>{up ? t("Up strum") : t("Down strum")}</title>
          </path>,
        );
      }
      for (const note of b.b.notes ?? []) {
        if (note.string < 1 || note.string > n) continue;
        const y = yOf(note.string);
        const txt = fretText(note);
        const w = 5.4 * txt.length + 3;
        out.push(<rect key={`nb${bk}.${note.string}`} className="sp-notebg" x={x - w / 2} y={y - 6} width={w} height={12} />);
        out.push(
          <text
            key={`n${bk}.${note.string}`}
            className={`sp-fret${note.tie ? " tie" : ""}${note.ghost ? " ghost" : ""}`}
            x={x}
            y={y}
            dominantBaseline="central"
            textAnchor="middle"
          >
            {txt}
          </text>,
        );
        if (note.grace) {
          // the grace note: small, just before, tied in by its slur or slide
          const g = note.grace;
          const gt = g.dead ? "x" : String(g.fret);
          const gx = x - w / 2 - 2 - 2.6 * gt.length;
          const gk = `${bk}.${note.string}`;
          out.push(
            <rect key={`gb${gk}`} className="sp-notebg" x={gx - 2.6 * gt.length - 1} y={y - 5} width={5.2 * gt.length + 2} height={10} />,
            <text key={`g${gk}`} className="sp-grace" x={gx} y={y} dominantBaseline="central" textAnchor="middle">
              {gt}
            </text>,
          );
          if (g.into === "hammer" || g.into === "bend")
            out.push(<path key={`gs${gk}`} className="sp-slur" d={`M${gx} ${y - 6} Q${(gx + x) / 2} ${y - 11} ${x - 1} ${y - 7}`} />);
          else if (g.into === "slide") {
            const up = note.fret >= g.fret;
            out.push(<line key={`gs${gk}`} className="sp-slide" x1={gx + 3} x2={x - w / 2} y1={y + (up ? 2 : -2)} y2={y + (up ? -2 : 2)} />);
          }
        }
        const list = byString.get(note.string) ?? [];
        list.push({ x, bar: bar.m, beat: bk, n: note });
        byString.set(note.string, list);
        // over the strings: bends, vibrato, accents
        const row = overY;
        if (note.bend) {
          const peak = Math.max(...note.bend.points.map((p) => p.semitones));
          const last = note.bend.points[note.bend.points.length - 1]?.semitones ?? peak;
          const fromY = y - 4;
          const toY = row + 1;
          out.push(
            <path key={`bd${bk}.${note.string}`} className="sp-bend" d={`M${x + 5} ${fromY} Q${x + 11} ${fromY} ${x + 11} ${toY + 4}`} />,
            <path key={`ba${bk}.${note.string}`} className="sp-arrow" d={`M${x + 8.5} ${toY + 5} L${x + 11} ${toY} L${x + 13.5} ${toY + 5} Z`} />,
            <text key={`bt${bk}.${note.string}`} className="sp-small" x={x + 11} y={toY - 3} textAnchor="middle">
              {bendText(peak) + (last < peak - 0.3 ? "↓" : "")}
            </text>,
          );
        }
        if (note.vibrato) {
          const len = Math.max(10, b.w - 6);
          let d = `M${x - 3} ${row}`;
          for (let k = 0; k * 6 < len; k++) d += ` q1.5 -3 3 0 q1.5 3 3 0`;
          out.push(<path key={`v${bk}.${note.string}`} className="sp-vibrato" d={d} />);
        }
        if (note.palmMute) pm.push([x, x + b.w]);
        if (note.letRing) ring.push([x, x + b.w]);
      }
      if (b.b.notes?.some((x) => x.accent) && !s.std) {
        out.push(
          <text key={`ac${bk}`} className="sp-small" x={x} y={overY - 2} textAnchor="middle">
            {">"}
          </text>,
        );
      }
      if (b.b.notes?.some((x) => x.staccato) && !s.std) out.push(<circle key={`st${bk}`} className="sp-dot" cx={x} cy={bottom + 3.5} r={1.3} />);
      // tremolo picking: slashes across the stem, one for eighths, two for 16ths, three for 32nds
      const trem = b.b.notes?.find((x) => x.tremolo)?.tremolo;
      if (trem && !s.std) {
        const k = trem >= 32 ? 3 : trem >= 16 ? 2 : 1;
        for (let j = 0; j < k; j++) {
          const ty = bottom + 13 + j * 4;
          out.push(<line key={`tr${bk}.${j}`} className="sp-tremolo" x1={x - 3.5} x2={x + 3.5} y1={ty + 1.5} y2={ty - 1.5} />);
        }
      }
    });
    out.push(...runs(`pm${bar.m}`, pm, "P.M.", pmY));
    out.push(...runs(`lr${bar.m}`, ring, "let ring", ringY));
    if (!s.std) out.push(...rhythm(`r${bar.m}`, bar, mb, { from: () => bottom + 7, end: () => bottom + 27, up: () => false, restY: bottom + 17, short: true }));
  });

  // hammer-ons and slides: to the next note on the same string in this system (the voices in
  // time order)
  byString.forEach((list) => list.sort((p, q) => p.x - q.x));
  byString.forEach((list, str) => {
    const y = yOf(str);
    list.forEach((a, k) => {
      const next = list[k + 1];
      const key = `${a.bar}.${a.beat}.${str}`;
      if (a.n.hammer) {
        const xEnd = next ? next.x : a.x + 22;
        const up = next ? next.n.fret >= a.n.fret : true;
        const mid = (a.x + xEnd) / 2;
        out.push(
          <path key={`h${key}`} className="sp-slur" d={`M${a.x + 3} ${y - 7} Q${mid} ${y - 15} ${xEnd - 3} ${y - 7}`} />,
          <text key={`ht${key}`} className="sp-tiny" x={mid} y={y - 14} textAnchor="middle">
            {up ? "h" : "p"}
          </text>,
        );
      }
      const sl = a.n.slide;
      if (sl === "shift" || sl === "legato") {
        const xEnd = next ? next.x - 7 : a.x + 18;
        const rising = next ? next.n.fret > a.n.fret : true;
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x + 7} x2={xEnd} y1={y + (rising ? 3 : -3)} y2={y + (rising ? -3 : 3)} />);
      } else if (sl === "outDown" || sl === "outUp") {
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x + 7} x2={a.x + 15} y1={y + (sl === "outUp" ? 3 : -3)} y2={y + (sl === "outUp" ? -3 : 3)} />);
      } else if (sl === "inFromBelow" || sl === "inFromAbove") {
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x - 15} x2={a.x - 7} y1={y + (sl === "inFromBelow" ? 3 : -3)} y2={y + (sl === "inFromBelow" ? -3 : 3)} />);
      }
    });
  });

  return <g>{out}</g>;
};

/** A fretted part in standard notation: five lines, the clef with an 8 under it and the key
 * signature at the start of the system, then each beat's noteheads (accidentals before them),
 * stems and beams, ties and the slurs of hammer-ons and pull-offs. */
function StdSystem(props: SysProps) {
  const { s, score, width } = props;
  const std = s.std!;
  const sd = std.sd;
  const top = s.y + std.top;
  const bottom = top + STAFF;
  const altY = s.y + (s.names ? 24 : 0) + (s.chords ? 15 : 0) + 4;
  const yOf = (pos: number) => top + pos * HALF;
  const out: React.ReactNode[] = [];
  const x0 = MARGIN;
  const x1 = s.bars.length ? s.bars[s.bars.length - 1].x + s.bars[s.bars.length - 1].w : width - MARGIN;
  for (let k = 0; k < 5; k++) out.push(<line key={`l${k}`} className="sp-line" x1={x0} x2={x1} y1={top + k * LINE} y2={top + k * LINE} />);
  out.push(<line key="open" className="sp-barline" x1={x0} x2={x0} y1={top} y2={bottom} />);
  out.push(clefGlyph("clef", sd.clef, x0 + 14, top));
  keyPlaces(sd.clef, sd.key).forEach((pos, i) => out.push(accGlyph(`k${i}`, sd.key > 0 ? 1 : -1, x0 + 32 + i * 7, yOf(pos))));
  out.push(...heading(props, x0, top));

  type At = { x: number; y: number; up: boolean; n: StdNote };
  const byString = new Map<number, At[]>();
  const pm: [number, number][] = [];
  const ring: [number, number][] = [];

  s.bars.forEach((bar) => {
    const mb = score.bars[bar.m];
    out.push(...barFrame(s, score, bar, props.first, x0, top, STAFF, altY, true));
    const stems = bar.stems ?? new Map<BeatBox, Stem>();
    const two = bar.beats2.some((b) => stems.has(b));
    [...bar.beats, ...bar.beats2].forEach((b) => {
      const x = bar.x + b.x + ANCHOR;
      const k = `${bar.m}.${b.v ? "v" : ""}${b.i}`;
      if (b.b.text && !b.v) {
        out.push(
          <text key={`tx${k}`} className="sp-chord" x={x} y={s.y + 14 + (s.names ? 24 : 0)} textAnchor="middle">
            {b.b.text}
          </text>,
        );
      }
      const st = stems.get(b);
      if (!st) return;
      const v = b.b.dur.value;
      const cols = accColumns(st.heads.map((h) => h.n));
      const left = Math.min(0, ...st.heads.map((h) => h.dx));
      for (const { n, dx } of st.heads) {
        const cx = x + dx;
        const cy = yOf(n.pos);
        const hk = `${k}.${n.note.string}`;
        // ledger lines, as wide as the heads beside the stem
        for (let l = -2; l >= n.pos; l -= 2) out.push(<line key={`${hk}la${l}`} className="sp-ledger" x1={cx - HEAD - 3} x2={cx + HEAD + 3} y1={yOf(l)} y2={yOf(l)} />);
        for (let l = 10; l <= n.pos; l += 2) out.push(<line key={`${hk}lb${l}`} className="sp-ledger" x1={cx - HEAD - 3} x2={cx + HEAD + 3} y1={yOf(l)} y2={yOf(l)} />);
        out.push(noteHead(`${hk}h`, cx, cy, v, n.note));
        if (n.acc !== null) out.push(accGlyph(`${hk}a`, n.acc, x + left - HEAD - 5 - (cols.get(n) ?? 0) * ACC, cy));
        if (b.b.dur.dots) {
          const dy = n.pos % 2 === 0 ? -HALF : 0; // a dot sits in a space
          const dxDot = Math.max(...st.heads.map((h) => h.dx)) + HEAD + 4;
          for (let d = 0; d < b.b.dur.dots; d++) out.push(<circle key={`${hk}d${d}`} className="sp-dot" cx={x + dxDot + d * 4} cy={cy + dy} r={1.5} />);
        }
        if (n.grace && n.note.grace) {
          // the grace note: small, before the accidentals, with a slashed stem
          const g = n.note.grace;
          const gx = x + left - HEAD - 7 - (cols.size ? (Math.max(...cols.values()) + 1) * ACC : 0);
          const gy = yOf(n.grace.pos);
          out.push(
            <g key={`${hk}g`} className="sp-gracenote">
              {g.dead ? (
                <path className="sp-head-x" d={`M${gx - 2.6} ${gy - 2.6} L${gx + 2.6} ${gy + 2.6} M${gx - 2.6} ${gy + 2.6} L${gx + 2.6} ${gy - 2.6}`} />
              ) : (
                <ellipse className="sp-nh" cx={gx} cy={gy} rx={3.1} ry={2.3} transform={`rotate(-20 ${gx} ${gy})`} />
              )}
              <line className="sp-stem" x1={gx + 2.9} x2={gx + 2.9} y1={gy} y2={gy - 17} />
              <line className="sp-stem" x1={gx} x2={gx + 6} y1={gy - 8} y2={gy - 13} />
              <path className="sp-slur" d={`M${gx + 1} ${gy + 4} Q${(gx + cx) / 2} ${Math.max(gy, cy) + 9} ${cx - 3} ${cy + 4}`} />
            </g>,
          );
        }
        const list = byString.get(n.note.string) ?? [];
        list.push({ x: cx, y: cy, up: st.up, n });
        byString.set(n.note.string, list);
      }
      // articulations on the side away from the stem
      const outer = st.up ? Math.max(...st.heads.map((h) => h.n.pos)) : Math.min(...st.heads.map((h) => h.n.pos));
      const side = st.up ? 1 : -1;
      let ay = yOf(outer) + side * 9;
      const clear = (y: number) => (side > 0 ? Math.max(y, bottom + 6) : Math.min(y, top - 6));
      if (b.b.notes?.some((q) => q.staccato)) {
        out.push(<circle key={`st${k}`} className="sp-dot" cx={x} cy={ay} r={1.4} />);
        ay += side * 7;
      }
      if (b.b.notes?.some((q) => q.accent)) {
        const y = clear(ay);
        out.push(<path key={`ac${k}`} className="sp-accent" d={`M${x - 4.5} ${y - 2.5} L${x + 4.5} ${y} L${x - 4.5} ${y + 2.5}`} />);
      }
      const trem = b.b.notes?.find((q) => q.tremolo)?.tremolo;
      if (trem && v >= 2) {
        const sx = x + (st.up ? HEAD - 0.6 : -HEAD + 0.6);
        const mid = (yOf(st.up ? Math.min(...st.heads.map((h) => h.n.pos)) : Math.max(...st.heads.map((h) => h.n.pos))) + yOf(st.end)) / 2;
        const n = trem >= 32 ? 3 : trem >= 16 ? 2 : 1;
        for (let j = 0; j < n; j++) {
          const ty = mid + (j - (n - 1) / 2) * 4.5;
          out.push(<line key={`tr${k}.${j}`} className="sp-tremolo" x1={sx - 4} x2={sx + 4} y1={ty + 1.5} y2={ty - 1.5} />);
        }
      }
      if (!s.tab) {
        if (b.b.notes?.some((q) => q.palmMute)) pm.push([x, x + b.w]);
        if (b.b.notes?.some((q) => q.letRing)) ring.push([x, x + b.w]);
      }
    });
    // the rhythm of each voice; with two, the first's rests go up a space and the second's down
    // to the lowest
    const voiceStems = (up: boolean, restY: number): Stems => ({
      from: (b) => {
        const st = stems.get(b);
        if (!st) return top + STAFF / 2;
        const ps = st.heads.map((h) => h.n.pos);
        return yOf(st.up ? Math.max(...ps) : Math.min(...ps));
      },
      end: (b) => yOf(stems.get(b)?.end ?? 4),
      up: (b) => stems.get(b)?.up ?? up,
      x: (b) => (stems.get(b)?.up ?? up ? HEAD - 0.6 : -HEAD + 0.6),
      restY,
      noDots: true,
    });
    out.push(...rhythm(`r${bar.m}`, bar, mb, voiceStems(true, top + STAFF / 2 - (two ? LINE : 0))));
    if (two) out.push(...rhythm(`r${bar.m}v`, { ...bar, beats: bar.beats2 }, mb, voiceStems(false, top + STAFF / 2 + 1.5 * LINE)));
  });
  if (!s.tab) {
    const below = top + STAFF + Math.max(20, s.below - (s.pm ? 12 : 0) - (s.ring ? 12 : 0)) - 6;
    out.push(...runs("pm", pm, "P.M.", below));
    out.push(...runs("lr", ring, "let ring", below + (s.pm ? 12 : 0)));
  }

  // ties to the same note before, and slurs from hammer-ons and pull-offs to the next note (the
  // voices in time order)
  byString.forEach((list) => list.sort((p, q) => p.x - q.x));
  byString.forEach((list) => {
    list.forEach((a, i) => {
      const prev = list[i - 1];
      const next = list[i + 1];
      const key = `${a.x}.${a.n.note.string}`;
      if (a.n.note.tie) {
        const fromX = prev && prev.n.pos === a.n.pos ? prev.x + HEAD + 1 : a.x - 20;
        const d = a.up ? 1 : -1;
        const y = a.y + d * 5;
        out.push(<path key={`tie${key}`} className="sp-tie" d={`M${fromX} ${y} Q${(fromX + a.x) / 2} ${y + d * 6} ${a.x - HEAD - 1} ${y}`} />);
      }
      if (a.n.note.hammer || a.n.note.slide === "legato") {
        const toX = next ? next.x : a.x + 22;
        const toY = next ? next.y : a.y;
        const y0 = Math.min(a.y, toY) - 7;
        out.push(<path key={`sl${key}`} className="sp-slur" d={`M${a.x + 1} ${a.y - 6} Q${(a.x + toX) / 2} ${y0 - 7} ${toX - 1} ${toY - 6}`} />);
      }
      const sl = a.n.note.slide;
      if ((sl === "shift" || sl === "legato") && next) {
        out.push(<line key={`sh${key}`} className="sp-slide" x1={a.x + HEAD + 3} x2={next.x - HEAD - 3} y1={a.y} y2={next.y} />);
      }
    });
  });
  return <g className="sp-std">{out}</g>;
}

/** A notehead: filled for quarters and shorter, open for halves and whole notes; a cross for a
 * dead note, a diamond for a harmonic, in brackets when a ghost. */
function noteHead(key: string, x: number, y: number, value: number, n: ScoreNote): React.ReactNode {
  let shape: React.ReactNode;
  if (n.dead) shape = <path className="sp-head-x" d={`M${x - 3.6} ${y - 3.6} L${x + 3.6} ${y + 3.6} M${x - 3.6} ${y + 3.6} L${x + 3.6} ${y - 3.6}`} />;
  else if (n.harmonic) shape = <path className={value >= 4 ? "sp-nh" : "sp-nh-o"} d={`M${x} ${y - 4.4} L${x + HEAD} ${y} L${x} ${y + 4.4} L${x - HEAD} ${y} Z`} />;
  else if (value <= 1) shape = <ellipse className="sp-nh-o whole" cx={x} cy={y} rx={HEAD + 0.8} ry={3.6} />;
  else shape = <ellipse className={value >= 4 ? "sp-nh" : "sp-nh-o"} cx={x} cy={y} rx={HEAD} ry={3.2} transform={`rotate(-22 ${x} ${y})`} />;
  return (
    <g key={key} className={n.ghost ? "ghost" : undefined}>
      {shape}
      {n.ghost && (
        <>
          <text className="sp-tiny" x={x - HEAD - 4} y={y} dominantBaseline="central" textAnchor="middle">
            (
          </text>
          <text className="sp-tiny" x={x + HEAD + 4} y={y} dominantBaseline="central" textAnchor="middle">
            )
          </text>
        </>
      )}
    </g>
  );
}

/** A sharp (1), flat (-1), natural (0), double sharp (2) or double flat (-2), centred at (x, y). */
function accGlyph(key: string, acc: number, x: number, y: number): React.ReactNode {
  if (acc === 1)
    return (
      <g key={key} className="sp-acc">
        <path d={`M${x - 1.6} ${y - 8} V${y + 7.5} M${x + 1.6} ${y - 7.5} V${y + 8}`} />
        <path className="thick" d={`M${x - 3.6} ${y - 1.8} L${x + 3.6} ${y - 4} M${x - 3.6} ${y + 4} L${x + 3.6} ${y + 1.8}`} />
      </g>
    );
  if (acc === -1 || acc === -2) {
    const one = (dx: number) => `M${x - 2.4 + dx} ${y - 10} V${y + 3.6} C${x + 3.6 + dx} ${y + 0.4} ${x + 3.6 + dx} ${y - 4.8} ${x - 2.4 + dx} ${y - 1.4}`;
    return (
      <g key={key} className="sp-acc">
        <path d={acc === -1 ? one(0) : one(-3) + one(3)} />
      </g>
    );
  }
  if (acc === 0)
    return (
      <g key={key} className="sp-acc">
        <path d={`M${x - 2} ${y - 7.5} V${y + 3.6} M${x + 2} ${y - 3.6} V${y + 7.5}`} />
        <path className="thick" d={`M${x - 2} ${y - 1.4} L${x + 2} ${y - 3} M${x - 2} ${y + 3} L${x + 2} ${y + 1.4}`} />
      </g>
    );
  return (
    <g key={key} className="sp-acc">
      <path className="thick" d={`M${x - 2.6} ${y - 2.6} L${x + 2.6} ${y + 2.6} M${x - 2.6} ${y + 2.6} L${x + 2.6} ${y - 2.6}`} />
    </g>
  );
}

/** The treble clef (its curl round the G line) or the bass clef (its dots round the F line), an
 * 8 under each: guitar and bass sound an octave below where they are written. `x` its middle. */
function clefGlyph(key: string, clef: Clef, x: number, top: number): React.ReactNode {
  if (clef === "treble8") {
    const g = top + 3 * LINE; // the G line
    const p = (dx: number, dy: number) => `${x + dx} ${g + dy}`;
    const d =
      `M${p(1.2, 1)} C${p(-4.2, 1.6)} ${p(-3.4, -7)} ${p(1.4, -7.2)} ` +
      `C${p(7.6, -7.4)} ${p(8.6, 3)} ${p(2.6, 6.6)} ` +
      `C${p(-4.4, 10)} ${p(-10, 3.4)} ${p(-7.8, -4)} ` +
      `C${p(-5.8, -10.6)} ${p(2.4, -15)} ${p(4.2, -22)} ` +
      `C${p(5.6, -27.6)} ${p(4.4, -33.6)} ${p(2, -33.6)} ` +
      `C${p(-1, -33.6)} ${p(-2.6, -27)} ${p(-1.6, -20)} ` +
      `L${p(2.6, 14)} ` +
      `C${p(3.2, 19)} ${p(-1.2, 21)} ${p(-4.4, 18)}`;
    return (
      <g key={key} className="sp-clefg">
        <path d={d} />
        <circle cx={x - 3} cy={g + 16.6} r={2.6} />
        <text className="sp-clef8" x={x} y={top + STAFF + 21} textAnchor="middle">
          8
        </text>
      </g>
    );
  }
  const f = top + LINE; // the F line
  return (
    <g key={key} className="sp-clefg">
      <circle cx={x - 5} cy={f + 0.6} r={3} />
      <path className="bass" d={`M${x - 7.6} ${f} C${x - 7.6} ${f - 8}, ${x + 8} ${f - 9}, ${x + 8} ${f + 2} C${x + 8} ${f + 12}, ${x} ${f + 20}, ${x - 8} ${f + 24}`} />
      <circle cx={x + 12} cy={f - HALF} r={1.5} />
      <circle cx={x + 12} cy={f + HALF} r={1.5} />
      <text className="sp-clef8" x={x} y={top + STAFF + 14} textAnchor="middle">
        8
      </text>
    </g>
  );
}

/** A drum part's system: five lines, each note at its drum's place with its notehead, stems up
 * to beams over the staff. */
function DrumSystem(props: SysProps) {
  const { s, score, staff, width } = props;
  const top = s.y + s.top;
  const bottom = top + staff;
  const altY = top - DRUM_STEMS - 14;
  const beamY = top - DRUM_STEMS + 8;
  const out: React.ReactNode[] = [];
  const x0 = MARGIN;
  const x1 = s.bars.length ? s.bars[s.bars.length - 1].x + s.bars[s.bars.length - 1].w : width - MARGIN;
  const yOf = (step: number) => top + step * HALF;
  for (let k = 0; k < 5; k++) out.push(<line key={`l${k}`} className="sp-string" x1={x0} x2={x1} y1={top + k * LINE} y2={top + k * LINE} />);
  out.push(<line key="open" className="sp-barline" x1={x0} x2={x0} y1={top} y2={bottom} />);
  // the percussion clef: two thick bars
  out.push(<rect key="c1" className="sp-perc" x={x0 + 7} y={top + LINE} width={3} height={2 * LINE} />, <rect key="c2" className="sp-perc" x={x0 + 13} y={top + LINE} width={3} height={2 * LINE} />);
  out.push(...heading(props, x0, top));
  s.bars.forEach((bar) => {
    const mb = score.bars[bar.m];
    out.push(...barFrame(s, score, bar, props.first, x0, top, staff, altY, true));
    // where each beat's stem starts: the lowest head (stems up), or in the second voice the
    // highest (stems down)
    const from = new Map<BeatBox, number>();
    const two = bar.beats2.some((b) => b.b.notes?.length);
    [...bar.beats, ...bar.beats2].forEach((b) => {
      const x = bar.x + b.x + ANCHOR;
      const bk = `${bar.m}.${b.v ? "v" : ""}${b.i}`;
      if (b.b.text && !b.v) {
        out.push(
          <text key={`tx${bk}`} className="sp-chord" x={x} y={s.y + 14 + (s.names ? 24 : 0)} textAnchor="middle">
            {b.b.text}
          </text>,
        );
      }
      const notes = b.b.notes ?? [];
      if (!notes.length) return;
      // noteheads left of the stem; two on neighbouring steps would overlap, so the upper goes right
      const steps = [...new Set(notes.map((n) => drumPlace(n.fret)[0]))].sort((p, q) => q - p);
      from.set(b, yOf(b.v ? steps[steps.length - 1] : steps[0]));
      const shifted = new Set<number>();
      steps.forEach((st, k) => {
        if (k > 0 && steps[k - 1] - st === 1 && !shifted.has(steps[k - 1])) shifted.add(st);
      });
      const drawn = new Set<number>();
      for (const n of notes) {
        const [step, head] = drumPlace(n.fret);
        if (drawn.has(step)) continue;
        drawn.add(step);
        const cx = x - 3.6 + (shifted.has(step) ? 7.2 : 0);
        const cy = yOf(step);
        const k = `n${bk}.${step}`;
        // ledger lines above and below the staff
        for (let l = -2; l >= step; l -= 2) out.push(<line key={`${k}la${l}`} className="sp-ledger" x1={cx - 6} x2={cx + 6} y1={yOf(l)} y2={yOf(l)} />);
        for (let l = 10; l <= step; l += 2) out.push(<line key={`${k}lb${l}`} className="sp-ledger" x1={cx - 6} x2={cx + 6} y1={yOf(l)} y2={yOf(l)} />);
        out.push(drumHead(k, head, cx, cy, n.ghost ?? false, b.b.dur.value <= 2));
        if (n.accent) {
          out.push(
            <text key={`${k}ac`} className="sp-small" x={x} y={b.v ? bottom + DRUM_FEET - 6 : beamY - 6} textAnchor="middle">
              {">"}
            </text>,
          );
        }
      }
    });
    out.push(...rhythm(`r${bar.m}`, bar, mb, { from: (b) => from.get(b) ?? bottom, end: () => beamY, up: () => true, restY: top + staff / 2 - (two ? LINE : 0) }));
    if (two) {
      const feetY = bottom + DRUM_FEET - 16;
      out.push(...rhythm(`r${bar.m}v`, { ...bar, beats: bar.beats2 }, mb, { from: (b) => from.get(b) ?? top, end: () => feetY, up: () => false, restY: bottom }));
    }
  });
  return <g>{out}</g>;
}

/** A drum notehead centred at (x, y): filled, a cross, a circled cross (open hi-hat), a diamond
 * or a triangle; ghost notes in brackets, half and whole notes open. */
function drumHead(key: string, head: Head, x: number, y: number, ghost: boolean, open: boolean): React.ReactNode {
  const r = 3.6;
  let shape: React.ReactNode;
  if (head === "x" || head === "ox") {
    shape = (
      <>
        <path className="sp-head-x" d={`M${x - r} ${y - r} L${x + r} ${y + r} M${x - r} ${y + r} L${x + r} ${y - r}`} />
        {head === "ox" && <circle className="sp-head-o" cx={x} cy={y} r={r + 1.6} />}
      </>
    );
  } else if (head === "diamond") {
    shape = <path className="sp-head" d={`M${x} ${y - r - 0.6} L${x + r + 0.6} ${y} L${x} ${y + r + 0.6} L${x - r - 0.6} ${y} Z`} />;
  } else if (head === "triangle") {
    shape = <path className="sp-head" d={`M${x} ${y - r} L${x + r} ${y + r - 0.6} L${x - r} ${y + r - 0.6} Z`} />;
  } else {
    shape = <ellipse className={open ? "sp-head-o" : "sp-head"} cx={x} cy={y} rx={r + 0.6} ry={r - 0.6} transform={`rotate(-20 ${x} ${y})`} />;
  }
  return (
    <g key={key} className={ghost ? "ghost" : undefined}>
      {shape}
      {ghost && (
        <>
          <text className="sp-tiny" x={x - r - 4} y={y} dominantBaseline="central" textAnchor="middle">
            (
          </text>
          <text className="sp-tiny" x={x + r + 4} y={y} dominantBaseline="central" textAnchor="middle">
            )
          </text>
        </>
      )}
    </g>
  );
}

/** The tempo over the first system, the first bar's number, and the part's name when several
 * share the page. */
function heading({ s, score, first, focus }: SysProps, x0: number, top: number): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  if (first && s.head) {
    out.push(
      <text key="tempo" className="sp-tempo" x={x0} y={s.y + 15}>
        {`♩ = ${Math.round(score.tempo)}`}
      </text>,
    );
  }
  const num = s.head && s.bars.length ? String(s.bars[0].m + 1) : "";
  if (num) {
    out.push(
      <text key="num" className="sp-barnum" x={x0 + 1} y={top - 6}>
        {num}
      </text>,
    );
  }
  if (s.label) {
    out.push(
      <text key="label" className={`sp-partname${focus ? " on" : ""}`} x={x0 + 1 + (num ? 6 * num.length + 6 : 0)} y={top - 6}>
        {s.label}
      </text>,
    );
  }
  return out;
}

/** A bar's lines, repeats, time signature, ending bracket and section label, for any staff
 * from `top`, `staff` high. */
function barFrame(s: Staff, score: Score, bar: BarBox, first: boolean, x0: number, top: number, staff: number, altY: number, furniture: boolean): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const mb = score.bars[bar.m];
  const bx = bar.x;
  const end = bx + bar.w;
  const bottom = top + staff;
  // bar lines and repeats
  if (mb.repeatClose) {
    out.push(<line key={`rc1${bar.m}`} className="sp-barline" x1={end - 4} x2={end - 4} y1={top} y2={bottom} />);
    out.push(<line key={`rc2${bar.m}`} className="sp-barline thick" x1={end - 1} x2={end - 1} y1={top} y2={bottom} />);
    out.push(...dots(`rcd${bar.m}`, end - 8, top, staff));
    if (mb.repeatClose > 2) {
      out.push(
        <text key={`rcn${bar.m}`} className="sp-small" x={end - 2} y={top - 6} textAnchor="end">
          {`×${mb.repeatClose}`}
        </text>,
      );
    }
  } else {
    out.push(<line key={`b${bar.m}`} className="sp-barline" x1={end} x2={end} y1={top} y2={bottom} />);
  }
  if (mb.repeatOpen) {
    out.push(<line key={`ro1${bar.m}`} className="sp-barline thick" x1={bx + 1} x2={bx + 1} y1={top} y2={bottom} />);
    out.push(<line key={`ro2${bar.m}`} className="sp-barline" x1={bx + 4} x2={bx + 4} y1={top} y2={bottom} />);
    out.push(...dots(`rod${bar.m}`, bx + 8, top, staff));
  }
  if (bar.timeSig) {
    const tx = bx + (mb.repeatOpen ? REPEAT : 0) + TIMESIG / 2 + 2;
    out.push(
      <text key={`tn${bar.m}`} className={`sp-timesig${staff === STAFF ? " std" : ""}`} x={tx} y={top + staff * (staff === STAFF ? 0.25 : 0.28)} dominantBaseline="central" textAnchor="middle">
        {mb.num}
      </text>,
      <text key={`td${bar.m}`} className={`sp-timesig${staff === STAFF ? " std" : ""}`} x={tx} y={top + staff * (staff === STAFF ? 0.75 : 0.72)} dominantBaseline="central" textAnchor="middle">
        {mb.den}
      </text>,
    );
  }
  // alternate ending (over the first staff)
  if (mb.alternate && s.alt && furniture) {
    const passes = [1, 2, 3, 4, 5, 6, 7, 8].filter((p) => (mb.alternate ?? 0) & (1 << (p - 1)));
    const prev = score.bars[bar.m - 1];
    const startsHere = !prev || prev.alternate !== mb.alternate;
    const y = altY;
    out.push(<path key={`alt${bar.m}`} className="sp-bracket" d={`M${bx + 2} ${startsHere ? y + 8 : y} V${y} H${end - 3}`} />);
    if (startsHere) {
      out.push(
        <text key={`altn${bar.m}`} className="sp-small" x={bx + 5} y={y + 9}>
          {passes.map((p) => `${p}.`).join(" ")}
        </text>,
      );
    }
  }
  // section
  if (mb.section && s.names && furniture) {
    const sx = first && bar.m === s.bars[0].m ? Math.max(bx, x0 + 60) : bx;
    const w = 14 + 7 * [...mb.section].length;
    out.push(
      <g key={`sec${bar.m}`} className="sp-section">
        <rect x={sx} y={s.y + 2} width={w} height={19} rx={3} />
        <text x={sx + 7} y={s.y + 15.5}>
          {mb.section}
        </text>
      </g>,
    );
  }

  return out;
}

function dots(key: string, x: number, top: number, staff: number): React.ReactNode[] {
  const mid = top + staff / 2;
  const d = staff < 40 ? HALF : S / 2;
  return [<circle key={`${key}a`} className="sp-dot" cx={x} cy={mid - d} r={1.6} />, <circle key={`${key}b`} className="sp-dot" cx={x} cy={mid + d} r={1.6} />];
}

/** "P.M." or "let ring" with a dashed line over consecutive beats. */
function runs(key: string, spans: [number, number][], label: string, y: number): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const merged: [number, number][] = [];
  for (const [a, b] of spans) {
    const last = merged[merged.length - 1];
    if (last && a <= last[1] + 2) last[1] = Math.max(last[1], b);
    else merged.push([a, b]);
  }
  merged.forEach(([a, b], k) => {
    const tw = label.length * 5 + 4;
    out.push(
      <text key={`${key}t${k}`} className="sp-tiny" x={a - 4} y={y + 3}>
        {label}
      </text>,
    );
    if (b - a > tw + 6) out.push(<line key={`${key}l${k}`} className="sp-dash" x1={a - 4 + tw} x2={b - 6} y1={y} y2={y} />);
  });
  return out;
}

const LEVELS = (value: number) => Math.max(0, Math.round(Math.log2(value / 4))); // 8 → 1 beam, 16 → 2…

/** Where the rhythm goes: under the strings for tab, stems up from the noteheads for drums,
 * either way from the noteheads on the five lines. */
type Stems = {
  /** Where a beat's stem starts. */
  from: (b: BeatBox) => number;
  /** Where its stem ends, at the beam (a straight line through a beamed group's stems). */
  end: (b: BeatBox) => number;
  up: (b: BeatBox) => boolean;
  /** The middle of a rest. */
  restY: number;
  /** The stem this far right of the beat's place (beside the notehead). */
  x?: (b: BeatBox) => number;
  /** Half notes with a short stem, as tab writes them. */
  short?: boolean;
  /** Dots drawn by the caller. */
  noDots?: boolean;
};

/** Beam groups: notes of an eighth or shorter within the same beat of the bar. */
function beamGroups(beats: BeatBox[], mb: MasterBar): BeatBox[][] {
  const compound = mb.den === 8 && mb.num % 3 === 0 && mb.num > 3;
  const group = compound ? (3 * 3840) / 8 : 960;
  const groups: BeatBox[][] = [];
  let cur: BeatBox[] = [];
  let curG = -1;
  for (const b of beats) {
    const g = Math.floor(b.tick / group);
    const beamable = (b.b.notes?.length ?? 0) > 0 && b.b.dur.value >= 8;
    if (!beamable || g !== curG) {
      if (cur.length) groups.push(cur);
      cur = [];
    }
    if (beamable) {
      cur.push(b);
      curG = g;
    } else curG = -1;
  }
  if (cur.length) groups.push(cur);
  return groups;
}

/** The beam over a group: its height at an x, through the first and last stems' ends. */
function beamLine(g: BeatBox[], xOf: (b: BeatBox) => number, end: (b: BeatBox) => number): (x: number) => number {
  const [a, z] = [g[0], g[g.length - 1]];
  const [xa, xz] = [xOf(a), xOf(z)];
  const [ya, yz] = [end(a), end(z)];
  return (x) => (xz === xa ? ya : ya + ((yz - ya) * (x - xa)) / (xz - xa));
}

/** Stems, beams, flags, dots, tuplets and rests. */
function rhythm(key: string, bar: BarBox, mb: MasterBar, st: Stems): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const beats = bar.beats.filter((b) => b.i >= 0);
  const xOf = (b: BeatBox) => bar.x + b.x + ANCHOR + (st.x?.(b) ?? 0);
  const isNote = (b: BeatBox) => (b.b.notes?.length ?? 0) > 0;
  const groups = beamGroups(beats, mb);
  const inGroup = new Map<BeatBox, BeatBox[]>();
  groups.forEach((g) => g.forEach((b) => inGroup.set(b, g)));

  for (const b of beats) {
    const x = xOf(b);
    const v = b.b.dur.value;
    const k = `${key}.${b.i}`;
    const end = st.end(b);
    const dir = st.up(b) ? -1 : 1;
    if (!isNote(b)) {
      // a bar's only rest, whole, sits in the middle of the bar
      const whole = beats.length === 1 && v === 1;
      out.push(rest(k, whole ? bar.x + bar.lead + (bar.w - bar.lead) / 2 : bar.x + b.x + ANCHOR, st.restY, v));
      continue;
    }
    if (v >= 2) {
      const top = st.from(b);
      out.push(<line key={`${k}s`} className="sp-stem" x1={x} x2={x} y1={top} y2={v === 2 && st.short ? (top + end) / 2 : end} />);
    }
    const g = inGroup.get(b);
    if (v >= 8 && (!g || g.length === 1)) {
      for (let l = 0; l < LEVELS(v); l++) out.push(<path key={`${k}f${l}`} className="sp-flag" d={`M${x} ${end - dir * l * 5} c1 ${-3 * dir} 7 ${-5 * dir} 6 ${-11 * dir}`} />);
    }
    if (b.b.dur.dots && !st.noDots) {
      const up = st.up(b);
      for (let d = 0; d < b.b.dur.dots; d++) out.push(<circle key={`${k}d${d}`} className="sp-dot" cx={x + 4 + d * 3.5} cy={up ? st.from(b) : v <= 2 && st.short ? (st.from(b) + end) / 2 + 2 : end - 3} r={1.2} />);
    }
  }
  // beams
  groups.forEach((g, gi) => {
    if (g.length < 2) return;
    const k = `${key}.g${gi}`;
    const dir = st.up(g[0]) ? -1 : 1;
    const beam = beamLine(g, xOf, st.end);
    out.push(<line key={`${k}p`} className="sp-beam" x1={xOf(g[0])} x2={xOf(g[g.length - 1])} y1={beam(xOf(g[0]))} y2={beam(xOf(g[g.length - 1]))} />);
    const maxL = Math.max(...g.map((b) => LEVELS(b.b.dur.value)));
    for (let l = 1; l < maxL; l++) {
      const y = (x: number) => beam(x) - dir * l * 4.5;
      g.forEach((b, i) => {
        if (LEVELS(b.b.dur.value) <= l) return;
        const next = g[i + 1];
        const prev = g[i - 1];
        if (next && LEVELS(next.b.dur.value) > l) {
          out.push(<line key={`${k}l${l}.${i}`} className="sp-beam" x1={xOf(b)} x2={xOf(next)} y1={y(xOf(b))} y2={y(xOf(next))} />);
        } else if (!(prev && LEVELS(prev.b.dur.value) > l)) {
          const x2 = xOf(b) + (next ? 1 : -1) * 6;
          out.push(<line key={`${k}l${l}.${i}`} className="sp-beam" x1={xOf(b)} x2={x2} y1={y(xOf(b))} y2={y(x2)} />);
        }
      });
    }
  });
  // tuplets: a number beyond the beams of each run of beats with the same tuplet
  let run: BeatBox[] = [];
  const flushRun = () => {
    if (run.length) {
      const tup = run[0].b.dur.tuplet!;
      const [a, z] = [run[0], run[run.length - 1]];
      const x = (xOf(a) + xOf(z)) / 2;
      // the side most stems point to
      const up = run.filter((b) => st.up(b)).length * 2 >= run.length;
      const dir = up ? -1 : 1;
      // beamed as one group: the number over the beam; otherwise a bracket beyond the stems
      const g = inGroup.get(a);
      const beamed = !!g && g.length === run.length && run.every((b) => inGroup.get(b) === g);
      if (beamed) {
        const beam = beamLine(g!, xOf, st.end);
        out.push(
          <text key={`${key}t${a.i}`} className="sp-tiny" x={x} y={beam(x) + (up ? -4 : 9)} textAnchor="middle">
            {tup[0]}
          </text>,
        );
      } else {
        // past each stem on that side, or past the notehead of one pointing away
        const ends = run.map((b) => (!isNote(b) ? st.restY + dir * 8 : b.b.dur.value >= 2 && st.up(b) === up ? st.end(b) : st.from(b) + dir * 5));
        const y = up ? Math.min(...ends) - 6 : Math.max(...ends) + 6;
        const [x0, x1] = [xOf(a) - 4, xOf(z) + 4];
        const gap = 5;
        out.push(
          <g key={`${key}t${a.i}`}>
            <path className="sp-tuplet" d={`M${x0} ${y - dir * 3}V${y}H${x - gap}M${x + gap} ${y}H${x1}V${y - dir * 3}`} />
            <text className="sp-tiny" x={x} y={y + 3} textAnchor="middle">
              {tup[0]}
            </text>
          </g>,
        );
      }
    }
    run = [];
  };
  for (const b of beats) {
    const tu = b.b.dur.tuplet;
    // a run lasts as long as its first beat's tuplet takes: three triplet eighths, then the next
    if (tu && run.length && run[0].b.dur.tuplet![0] === tu[0] && run.reduce((s, x) => s + x.ticks, 0) < (tu[1] * 3840) / run[0].b.dur.value - 1) run.push(b);
    else {
      flushRun();
      if (tu) run.push(b);
    }
  }
  flushRun();
  return out;
}

function rest(key: string, x: number, mid: number, value: number): React.ReactNode {
  if (value <= 1) return <rect key={key} className="sp-rest" x={x - 4} y={mid - 4} width={8} height={3} />;
  if (value === 2) return <rect key={key} className="sp-rest" x={x - 4} y={mid - 1} width={8} height={3} />;
  if (value === 4) return <path key={key} className="sp-rest-line" d={`M${x - 1} ${mid - 8} l3 4 l-3 3 l3 4 q-4 -1 -2 4`} />;
  const n = LEVELS(value);
  return (
    <g key={key}>
      <line className="sp-rest-line" x1={x + 3} y1={mid - 6} x2={x - 1} y2={mid + 7} />
      {Array.from({ length: n }, (_, i) => (
        <circle key={i} className="sp-rest" cx={x - 0.5 + i * 0.8} cy={mid - 5 + i * 4} r={1.6} />
      ))}
    </g>
  );
}

function useMedia(q: string): boolean {
  const [on, setOn] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const m = window.matchMedia(q);
    const f = () => setOn(m.matches);
    m.addEventListener("change", f);
    return () => m.removeEventListener("change", f);
  }, [q]);
  return on;
}
