// The score as crates/score keeps it (see score::Score), the edits src-tauri applies to it, and
// where its beats fall in the song.

export type Duration = { value: number; dots?: number; tuplet?: [number, number] };
export type Slide = "shift" | "legato" | "inFromBelow" | "inFromAbove" | "outDown" | "outUp";
export type ScoreNote = {
  string: number;
  fret: number;
  /** MIDI velocity when the file marks a dynamic (forte, 95, otherwise). */
  velocity?: number;
  tie?: boolean;
  dead?: boolean;
  ghost?: boolean;
  accent?: boolean;
  palmMute?: boolean;
  letRing?: boolean;
  staccato?: boolean;
  vibrato?: boolean;
  hammer?: boolean;
  slide?: Slide;
  bend?: { points: { at: number; semitones: number }[] };
  harmonic?: string;
  /** A quick note on the same string leading into this one. */
  grace?: Grace;
  /** Tremolo picking: the note value of each stroke (8, 16 or 32). */
  tremolo?: number;
};
export type GraceInto = "none" | "slide" | "bend" | "hammer";
export type Grace = { fret: number; dead?: boolean; onBeat?: boolean; /** 16, 32 or 64 */ value: number; into?: GraceInto };
/** A strum: down from the lowest string, or up; `value` the note value it takes (4 … 128). */
export type Stroke = { up: boolean; value: number };
export type BendPoint = { at: number; semitones: number };
/** The whammy bar over a beat: every note of it bent together, in semitones (down below zero). */
export type Whammy = { points: BendPoint[] };
/** The bar dipped a whole step and let back, the commonest use. */
export const WHAMMY_DIP: Whammy = { points: [{ at: 0, semitones: 0 }, { at: 0.5, semitones: -2 }, { at: 1, semitones: 0 }] };
/** A chord diagram: the fret held on each string from string 1 (the highest); -1 not played. */
export type ChordShape = { frets: number[] };
export type Beat = { dur: Duration; notes?: ScoreNote[]; text?: string; stroke?: Stroke; whammy?: Whammy; chord?: ChordShape };
export type MasterBar = {
  num: number;
  den: number;
  /** Where the bar's beats start in the recording, then where it ends (seconds). */
  times?: number[];
  tempo?: number;
  section?: string;
  repeatOpen?: boolean;
  /** Times the passage is played, on the bar that closes a repeat. */
  repeatClose?: number;
  /** Bits of the passes this bar is played on, in an alternate ending (bit 0: first time). */
  alternate?: number;
  tripletFeel?: boolean;
};
export type ScoreTrack = {
  name: string;
  /** For drums, a note's `fret` is its General MIDI percussion key (36 kick, 38 snare…). */
  instrument: "guitar" | "bass" | "drums";
  stem?: string;
  /** Open-string MIDI pitches, string 1 (the highest) first. */
  strings: number[];
  frets: number;
  capo?: number;
  program: number;
  /** Per bar, its beats; `voice2`, a second voice over the same bar (in fingerstyle often the
   * bass), when the file has one. Edits change the first voice only. */
  bars: { beats: Beat[]; voice2?: Beat[] }[];
};
/** Where a score fetched from a tab site came from: shown with it. */
export type ScoreSource = { site: string; url: string; artist: string; title: string };
export type Score = {
  title: string;
  artist: string;
  tempo: number;
  bars: MasterBar[];
  tracks: ScoreTrack[];
  /** Drum tracks, apart from the fretted ones. */
  drums?: ScoreTrack[];
  source?: ScoreSource;
};

export type Cursor = { track: number; bar: number; beat: number; string: number };
export type Effect =
  | "tie"
  | "dead"
  | "ghost"
  | "accent"
  | "palmMute"
  | "letRing"
  | "staccato"
  | "vibrato"
  | "hammer"
  | "slide"
  | "bend"
  | "harmonic"
  | "tremolo";
export type Edit =
  | { op: "setFret"; at: Cursor; fret: number }
  | { op: "put"; at: Cursor; tick: number; fret: number }
  | { op: "remove"; at: Cursor }
  | { op: "clear"; at: Cursor }
  | { op: "setDuration"; at: Cursor; dur: Duration }
  | { op: "split"; at: Cursor }
  | { op: "moveString"; at: Cursor; by: number }
  | { op: "toggle"; at: Cursor; effect: Effect }
  | { op: "setText"; at: Cursor; text: string }
  | { op: "setTuning"; track: number; strings: number[]; capo: number }
  | { op: "setBend"; at: Cursor; bend: { points: { at: number; semitones: number }[] } | null }
  | { op: "setGrace"; at: Cursor; grace: Grace | null }
  | { op: "setStroke"; at: Cursor; stroke: Stroke | null }
  | { op: "setWhammy"; at: Cursor; whammy: Whammy | null }
  | { op: "tuplet"; at: Cursor; n: number }
  | { op: "untuplet"; at: Cursor }
  | { op: "setRepeat"; bar: number; open: boolean; close: number; alternate: number }
  | { op: "setSection"; bar: number; name: string | null }
  | { op: "addTrack"; name: string; instrument: "guitar" | "bass"; strings: number[] }
  | { op: "removeTrack"; track: number }
  | { op: "renameTrack"; track: number; name: string }
  | { op: "insertBars"; at: number; count: number }
  | { op: "deleteBars"; from: number; count: number }
  | { op: "setTimeSignature"; bar: number; num: number; den: number }
  | { op: "setTempo"; bar: number; tempo: number | null }
  | { op: "clearRange"; range: Range }
  | { op: "transpose"; range: Range; semitones: number }
  | { op: "paste"; at: Cursor; clip: Clip };
/** A beat of a bar. */
export type Spot = { bar: number; beat: number };
/** Beats of a track, both ends included. */
export type Range = { track: number; from: Spot; to: Spot };
/** Copied beats, bar lines dropped. */
export type Clip = { beats: Beat[] };
export type ScoreView = { score: Score; edited: boolean; canUndo: boolean; canRedo: boolean; cursor: Cursor | null };

export const WHOLE = 3840;
export const SIXTEENTH = WHOLE / 16;

export function ticks(d: Duration): number {
  const base = WHOLE / Math.max(1, d.value);
  const dotted = !d.dots ? base : d.dots === 1 ? (base * 3) / 2 : (base * 7) / 4;
  return d.tuplet ? (dotted * d.tuplet[1]) / d.tuplet[0] : dotted;
}

export const barTicks = (b: MasterBar) => (b.num * WHOLE) / b.den;

/** Time of a tick inside a bar, straight between its beats; NaN for a bar with no times. */
export function timeAt(bar: MasterBar, tick: number): number {
  const t = bar.times;
  if (!t || t.length < 2) return NaN;
  const x = tick / (WHOLE / bar.den);
  const k = Math.min(Math.max(0, Math.floor(x)), t.length - 2);
  return t[k] + (x - k) * (t[k + 1] - t[k]);
}

/** The tick inside a bar at a time in it. */
export function tickAt(bar: MasterBar, time: number): number {
  const t = bar.times!;
  const bt = WHOLE / bar.den;
  for (let k = 0; k < t.length - 1; k++) {
    if (time < t[k + 1] || k === t.length - 2) {
      const f = (time - t[k]) / Math.max(1e-6, t[k + 1] - t[k]);
      return Math.max(0, Math.min(barTicks(bar) - 1, (k + f) * bt));
    }
  }
  return 0;
}

/** The bar a time falls in (by its recorded times), or -1. */
export function barAt(score: Score, time: number): number {
  const bars = score.bars;
  let lo = 0;
  let hi = bars.length - 1;
  if (!bars.length || !bars[0].times || time < bars[0].times[0]) return -1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (bars[mid].times![0] <= time) lo = mid;
    else hi = mid - 1;
  }
  const t = bars[lo].times!;
  return time <= t[t.length - 1] ? lo : -1;
}

/** A beat of a track with its place: bar, index, tick in the bar and times. */
export type Placed = { bar: number; beat: number; tick: number; start: number; end: number; b: Beat };

/** Every beat of a track, in order, placed in the recording: of its first voice (the one edits
 * change), or of its second. */
export function placeBeats(score: Score, track: number, voice: 1 | 2 = 1): Placed[] {
  const out: Placed[] = [];
  const tr = score.tracks[track];
  if (!tr) return out;
  score.bars.forEach((mb, m) => {
    if (!mb.times) return;
    let tick = 0;
    const len = barTicks(mb);
    ((voice === 1 ? tr.bars[m]?.beats : tr.bars[m]?.voice2) ?? []).forEach((b, i) => {
      const t0 = Math.min(tick, len);
      tick += ticks(b.dur);
      out.push({ bar: m, beat: i, tick: t0, start: timeAt(mb, t0), end: timeAt(mb, Math.min(tick, len)), b });
    });
  });
  return out;
}

/** The index (in `placeBeats` order) of the beat starting at a tick of a bar, or -1. */
export function beatAt(placed: Placed[], bar: number, tick: number): number {
  return placed.findIndex((p) => p.bar === bar && Math.abs(p.tick - tick) < 1);
}

/** The next longer (+1) or shorter (-1) plain note value, dots and tuplets kept. */
export function stepValue(d: Duration, dir: 1 | -1): Duration | null {
  const value = dir > 0 ? d.value / 2 : d.value * 2;
  if (value < 1 || value > 64) return null;
  return { ...d, value };
}
