// Standard notation for a fretted part: its notes spelled in a key (letter, sharp or flat,
// octave), the accidentals a bar needs, and where they sit on a five-line staff. Guitar and bass
// are written an octave above how they sound (the treble and bass clefs with an 8 under them), as
// is usual for both.
import { ticks, type Beat, type ScoreNote, type ScoreTrack } from "./score";

export type Clef = "treble8" | "bass8";
/** A note on the staff. `pos`: half spaces down from the top line (0 the top line, 8 the bottom
 * one, below zero above the staff). `acc`: the accidental printed before it (2 double sharp, 1
 * sharp, 0 natural, -1 flat, -2 double flat), or null for none. */
export type StdNote = { pos: number; acc: number | null; note: ScoreNote; grace?: { pos: number } };
/** Per bar, per beat of the track, the notes of the beat, top to bottom; `bars2` the same for
 * the second voice (empty bars where there is none). */
export type StdTrack = { clef: Clef; key: number; bars: StdNote[][][]; bars2: StdNote[][][] };

// letters C D E F G A B: their natural pitch classes
const NATURAL = [0, 2, 4, 5, 7, 9, 11];
const SHARPS = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B, as letter indices
const FLATS = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F

/** Each letter's alteration in a key of `fifths` (sharps above zero, flats below). */
function keyAlter(fifths: number): number[] {
  const alter = [0, 0, 0, 0, 0, 0, 0];
  for (let i = 0; i < Math.abs(fifths); i++) alter[(fifths > 0 ? SHARPS : FLATS)[i]] = fifths > 0 ? 1 : -1;
  return alter;
}

/** The key whose major scale holds most of the notes, by how long they sound (sharps or flats
 * up to six; fewer when it is close). The same for every fretted part, so they read alike. */
export function guessKey(tracks: ScoreTrack[]): number {
  const hist = new Array(12).fill(0);
  for (const tr of tracks) {
    if (tr.instrument === "drums") continue;
    for (const bar of tr.bars) {
      for (const b of bar.beats) {
        const len = ticks(b.dur);
        for (const n of b.notes ?? []) {
          if (n.dead || n.tie || n.string < 1 || n.string > tr.strings.length) continue;
          hist[(sounding(tr, n) % 12 + 12) % 12] += len;
        }
      }
    }
  }
  const total = hist.reduce((s, x) => s + x, 0);
  if (!total) return 0;
  let best = 0;
  let bestScore = -Infinity;
  for (let k = -6; k <= 6; k++) {
    const alter = keyAlter(k);
    const inScale = NATURAL.map((p, i) => (p + alter[i] + 12) % 12);
    const score = inScale.reduce((s, pc) => s + hist[pc], 0) / total - Math.abs(k) * 0.004;
    if (score > bestScore) [best, bestScore] = [k, score];
  }
  return best;
}

export const sounding = (tr: ScoreTrack, n: ScoreNote) => tr.strings[n.string - 1] + (tr.capo ?? 0) + n.fret;

/** A pitch's letter (0 C … 6 B) and alteration in a key. */
function spell(midi: number, fifths: number): [number, number] {
  const pc = ((midi % 12) + 12) % 12;
  const alter = keyAlter(fifths);
  for (let l = 0; l < 7; l++) if ((NATURAL[l] + alter[l] + 12) % 12 === pc) return [l, alter[l]];
  const white = NATURAL.indexOf(pc);
  if (white >= 0) return [white, 0];
  // a black key outside the key: sharps in sharp keys, flats in flat ones; in C the commoner of each
  const sharp = fifths > 0 || (fifths === 0 && pc !== 3 && pc !== 10);
  return sharp ? [NATURAL.indexOf(pc - 1), 1] : [NATURAL.indexOf((pc + 1) % 12), -1];
}

/** The diatonic step of a written pitch (C4 = 28). */
function step(midi: number, fifths: number): [number, number, number] {
  const [l, a] = spell(midi, fifths);
  const oct = Math.floor((midi - a) / 12) - 1;
  return [oct * 7 + l, l, a];
}

/** The step of the top line: F5 in the treble clef, A3 in the bass. */
const TOP: Record<Clef, number> = { treble8: 5 * 7 + 3, bass8: 3 * 7 + 5 };

export function stdTrack(tr: ScoreTrack, fifths: number): StdTrack {
  const clef: Clef = tr.instrument === "bass" ? "bass8" : "treble8";
  const top = TOP[clef];
  const keyA = keyAlter(fifths);
  const bars: StdNote[][][] = [];
  const bars2: StdNote[][][] = [];
  for (const bar of tr.bars) {
    // what each step is altered by so far in the bar: the key's, until an accidental changes it
    const now = new Map<number, number>();
    const spell1 = (b: Beat): StdNote[] =>
      (b.notes ?? [])
        .filter((n) => n.string >= 1 && n.string <= tr.strings.length)
        .map((n): StdNote => {
          const written = sounding(tr, n) + 12;
          const [st, l, a] = step(written, fifths);
          // a dead note has no pitch to alter: no accidental, and it changes none after it
          const was = now.get(st) ?? keyA[l];
          if (!n.dead) now.set(st, a);
          const out: StdNote = { pos: top - st, acc: a !== was && !n.tie && !n.dead ? a : null, note: n };
          if (n.grace) out.grace = { pos: top - step(written - n.fret + n.grace.fret, fifths)[0] };
          return out;
        })
        .sort((p, q) => p.pos - q.pos);
    // both voices in time order, the first before the second on the same tick: an accidental in
    // one holds for the other too
    const v1: StdNote[][] = [];
    const v2: StdNote[][] = [];
    const order: [number, 1 | 2, number, Beat][] = [];
    for (const [v, beats] of [[1, bar.beats], [2, bar.voice2 ?? []]] as const) {
      let tick = 0;
      beats.forEach((b, i) => {
        order.push([tick, v, i, b]);
        tick += ticks(b.dur);
      });
    }
    order.sort((p, q) => p[0] - q[0] || p[1] - q[1]);
    for (const [, v, i, b] of order) (v === 1 ? v1 : v2)[i] = spell1(b);
    bars.push(v1);
    bars2.push(v2);
  }
  return { clef, key: fifths, bars, bars2 };
}

/** Where the key signature's sharps or flats go, in half spaces from the top line. */
export function keyPlaces(clef: Clef, fifths: number): number[] {
  const treble = fifths > 0 ? [0, 3, -1, 2, 5, 1, 4] : [4, 1, 5, 2, 6, 3, 7];
  const shift = clef === "bass8" ? 2 : 0;
  return treble.slice(0, Math.abs(fifths)).map((p) => p + shift);
}
