// Chords: reading the recogniser's Harte-style names ("A:min7/b3"), writing them the way
// musicians do ("Am7/C") in the key's spelling, moved by the pitch shift and the capo, reading
// what someone types ("Am7", "G/B", "N.C."), and tidying the recogniser's output for display.
import type { Analysis } from "./api";

/** One chord span as stored with the song (chords.json); `chord` is Harte-style, "N" = none. */
export type ChordSpan = { start: number; end: number; chord: string };
export type SongChords = { model: string; edited: boolean; spans: ChordSpan[] };

/** null = no chord */
export type Chord = { root: number; quality: string; bass: number | null } | null;

const PC: Record<string, number> = {
  C: 0, "B#": 0, "C#": 1, Db: 1, D: 2, "D#": 3, Eb: 3, E: 4, Fb: 4, F: 5, "E#": 5, "F#": 6, Gb: 6,
  G: 7, "G#": 8, Ab: 8, A: 9, "A#": 10, Bb: 10, B: 11, Cb: 11,
};
const SHARPS = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const FLATS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
/** Spelling when the key is unknown: the commonest name for each pitch. */
const NEUTRAL = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const DEGREES = ["1", "b2", "2", "b3", "3", "4", "b5", "5", "b6", "6", "b7", "7"];
const DEGREE_PC: Record<string, number> = { ...Object.fromEntries(DEGREES.map((d, i) => [d, i])), "#5": 8, bb7: 9, "9": 2, b9: 1, "#4": 6, "#9": 3, "11": 5, "13": 9 };

/** Harte quality → how it is written after the root. */
const SUFFIX: [string, string][] = [
  ["maj", ""], ["min", "m"], ["7", "7"], ["maj7", "maj7"], ["min7", "m7"], ["dim", "dim"], ["aug", "aug"],
  ["sus2", "sus2"], ["sus4", "sus4"], ["sus4(b7)", "7sus4"], ["dim7", "dim7"], ["hdim7", "m7b5"],
  ["9", "9"], ["maj9", "maj9"], ["min9", "m9"], ["11", "11"], ["13", "13"], ["maj6", "6"], ["min6", "m6"],
  ["minmaj7", "m(maj7)"],
];
const QUALITY_TO_SUFFIX = new Map(SUFFIX);
/** What people type after the root → Harte quality. */
const TYPED: Record<string, string> = {
  ...Object.fromEntries(SUFFIX.map(([q, s]) => [s.toLowerCase(), q])),
  "": "maj", maj: "maj", major: "maj", m: "min", min: "min", minor: "min", "-": "min",
  m7: "min7", "-7": "min7", min7: "min7", maj7: "maj7", "Δ": "maj7", "Δ7": "maj7", ma7: "maj7",
  "ø": "hdim7", "ø7": "hdim7", "m7b5": "hdim7", "°": "dim", "°7": "dim7", "o": "dim", "o7": "dim7",
  "+": "aug", sus: "sus4", "7sus": "sus4(b7)", "7sus4": "sus4(b7)", "6": "maj6", "m6": "min6",
  "add9": "maj", "5": "maj", mmaj7: "minmaj7", "m(maj7)": "minmaj7",
};

export function parseHarte(name: string): Chord {
  if (!name || name === "N" || name === "X") return null;
  const [head, bassDeg] = name.split("/");
  const [rootName, quality = "maj"] = head.split(":");
  const root = PC[rootName];
  if (root === undefined) return null;
  const bass = bassDeg && DEGREE_PC[bassDeg] !== undefined ? (root + DEGREE_PC[bassDeg]) % 12 : null;
  return { root, quality, bass: bass === root ? null : bass };
}

export function toHarte(c: Chord): string {
  if (!c) return "N";
  const bass = c.bass === null || c.bass === c.root ? "" : `/${DEGREES[(c.bass - c.root + 12) % 12]}`;
  return `${NEUTRAL[c.root]}:${c.quality}${bass}`;
}

export type Spelling = "sharps" | "flats" | "neutral";

/** Sharps or flats, by the key signature of `key` moved `shift` semitones (as api.keyName). */
export function spellingFor(key: { tonic: number; minor: boolean } | null | undefined, shift: number): Spelling {
  if (!key) return "neutral";
  const tonic = (((key.tonic + shift) % 12) + 12) % 12;
  const majorPc = key.minor ? (tonic + 3) % 12 : tonic;
  return [1, 3, 5, 8, 10].includes(majorPc) || (key.minor && majorPc === 6) ? "flats" : "sharps";
}

const names = (s: Spelling) => (s === "sharps" ? SHARPS : s === "flats" ? FLATS : NEUTRAL);

/** "Am7/C", moved `shift` semitones; "N.C." for no chord. ASCII accidentals (see pretty). */
export function chordName(c: Chord, shift: number, spelling: Spelling): string {
  if (!c) return "N.C.";
  const n = names(spelling);
  const at = (pc: number) => n[(((pc + shift) % 12) + 12) % 12];
  const suffix = QUALITY_TO_SUFFIX.get(c.quality) ?? `(${c.quality})`;
  return at(c.root) + suffix + (c.bass !== null && c.bass !== c.root ? `/${at(c.bass)}` : "");
}

/** "F#m7" → "F♯m7" (for display only). */
export const pretty = (s: string) => s.replace(/([A-G])#/g, "$1♯").replace(/([A-G])b/g, "$1♭"); // suffixes have no capitals

/** What someone typed ("Am7", "G/B", "bbmaj7", "N.C."), as shown (moved `shift`), back to a
 * chord as recorded. `undefined` when it can't be read. */
export function parseTyped(text: string, shift: number): Chord | undefined {
  const s = text.trim().replace(/♯/g, "#").replace(/♭/g, "b");
  if (/^(n\.?c\.?|n|none|-)$/i.test(s)) return null;
  const m = /^([A-Ga-g])([#b]?)([^/]*?)(?:\/([A-Ga-g][#b]?))?$/.exec(s);
  if (!m) return undefined;
  const root = PC[m[1].toUpperCase() + m[2]];
  const q = TYPED[m[3]] ?? TYPED[m[3].toLowerCase()];
  if (root === undefined || q === undefined) return undefined;
  const bassName = m[4] ? m[4][0].toUpperCase() + m[4].slice(1) : null;
  const bass = bassName ? PC[bassName] : null;
  if (bass === undefined) return undefined;
  const back = (pc: number) => (((pc - shift) % 12) + 12) % 12;
  return { root: back(root), quality: q, bass: bass === null || bass === root ? null : back(bass) };
}

/** Chords that belong to the key (as recorded), for quick picking: I ii iii IV V vi vii° or
 * i ii° III iv V v VI VII. */
export function keyChords(key: { tonic: number; minor: boolean } | null | undefined): Chord[] {
  if (!key) return [];
  const steps: [number, string][] = key.minor
    ? [[0, "min"], [2, "dim"], [3, "maj"], [5, "min"], [7, "maj"], [7, "min"], [8, "maj"], [10, "maj"]]
    : [[0, "maj"], [2, "min"], [4, "min"], [5, "maj"], [7, "maj"], [9, "min"], [11, "dim"], [7, "7"]];
  return steps.map(([i, quality]) => ({ root: (key.tonic + i) % 12, quality, bass: null }));
}

/** The recogniser's spans tidied for reading: with `fold`, flickers shorter than 0.3 s (or half a
 * beat) folded into the chord before them; boundaries within 0.12 s of a beat moved onto it; and
 * neighbours with the same chord joined. Chords someone corrected are tidied without folding, so
 * a short passing chord they put in stays. */
export function tidy(spans: ChordSpan[], analysis: Analysis | null, fold = true): ChordSpan[] {
  const beats = analysis?.beats ?? [];
  let minDur = fold ? 0.3 : 0;
  if (fold && beats.length > 2) minDur = Math.max(minDur, 0.5 * ((beats[beats.length - 1] - beats[0]) / (beats.length - 1)));
  const out: ChordSpan[] = [];
  for (const s of spans) {
    const last = out[out.length - 1];
    if (last && (last.chord === s.chord || s.end - s.start < minDur)) last.end = s.end;
    else if (s.end - s.start <= 0) continue;
    else out.push({ ...s });
  }
  // a short first span can't fold backwards: fold it forwards
  if (out.length > 1 && out[0].end - out[0].start < minDur) {
    out[1].start = out[0].start;
    out.shift();
  }
  if (beats.length) {
    for (let i = 1; i < out.length; i++) {
      const b = nearest(beats, out[i].start);
      if (Math.abs(b - out[i].start) < 0.12 && b > out[i - 1].start && b < out[i].end) {
        out[i].start = b;
        out[i - 1].end = b;
      }
    }
  }
  const joined: ChordSpan[] = [];
  for (const s of out) {
    const last = joined[joined.length - 1];
    if (last && last.chord === s.chord) last.end = s.end;
    else joined.push(s);
  }
  return joined;
}

function nearest(sorted: number[], t: number): number {
  let lo = 0;
  let hi = sorted.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (sorted[mid] < t) lo = mid;
    else hi = mid;
  }
  return Math.abs(sorted[lo] - t) <= Math.abs(sorted[hi] - t) ? sorted[lo] : sorted[hi];
}

export function spanAt(spans: ChordSpan[], t: number): number {
  let lo = 0;
  let hi = spans.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (t < spans[mid].start) hi = mid - 1;
    else if (t >= spans[mid].end) lo = mid + 1;
    else return mid;
  }
  return -1;
}

export const CAPO_MAX = 9;
