// The chords of a part as diagrams over its page: the shapes the file gives, or, for a chord
// named without one, the shape played under the name (the first fret on each string until the
// next chord or the bar's end; of all the times it's named, the one over the most strings). Each
// shape once, in the order the chords come.
import { useMemo, useState } from "react";
import { t } from "./i18n";
import type { ChordShape, ScoreTrack } from "./score";

/** A chord's name: a letter A-G and what may follow it, as "F#m7b5", "Asus4", "D/F#". */
const CHORD_NAME = /^[A-G](#|b|♯|♭)?[A-Za-z0-9+#b♯♭()°ø/-]{0,10}$/;

export type ChordUse = { name: string; shape: ChordShape; played: boolean };

/** The chords named over a part, with their shapes, each once. */
export function chordsOf(tr: ScoreTrack): ChordUse[] {
  const out: ChordUse[] = [];
  const seen = new Set<string>();
  /** Where each chord played (no diagram) is in `out`, by name. */
  const playedAt = new Map<string, number>();
  const sounded = (c: ChordShape) => c.frets.filter((f) => f >= 0).length;
  const n = tr.strings.length;
  for (const bar of tr.bars) {
    bar.beats.forEach((b, i) => {
      const name = b.text?.trim();
      if (!name || !CHORD_NAME.test(name)) return;
      let shape = b.chord && b.chord.frets.some((f) => f >= 0) ? b.chord : null;
      const played = !shape;
      if (!shape) {
        // the notes under the name, until the next one
        const frets: number[] = Array(n).fill(-1);
        for (let k = i; k < bar.beats.length; k++) {
          const x = bar.beats[k];
          if (k > i && x.text?.trim() && CHORD_NAME.test(x.text.trim())) break;
          for (const note of x.notes ?? []) {
            if (note.dead || note.string < 1 || note.string > n || frets[note.string - 1] >= 0) continue;
            frets[note.string - 1] = note.fret;
          }
        }
        const held = frets.filter((f) => f > 0);
        // a shape is two strings or more, under one hand
        if (frets.filter((f) => f >= 0).length < 2 || (held.length && Math.max(...held) - Math.min(...held) > 4)) return;
        shape = { frets };
      }
      if (played) {
        const k = playedAt.get(name);
        if (k === undefined) {
          playedAt.set(name, out.length);
          out.push({ name, shape, played });
        } else if (sounded(shape) > sounded(out[k].shape)) out[k] = { name, shape, played };
        return;
      }
      const key = `${name} ${shape.frets.join(",")}`;
      if (seen.has(key)) return;
      seen.add(key);
      out.push({ name, shape, played });
    });
  }
  return out;
}

const SX = 9; // between strings
const FY = 11; // between frets
const ROWS = 5;

/** One chord box: strings upright, the lowest on the left, the frets down from the nut. */
export function ChordBox({ name, shape, played }: ChordUse) {
  const frets = shape.frets;
  const n = frets.length;
  const held = frets.filter((f) => f > 0);
  const lo = held.length ? Math.min(...held) : 1;
  const hi = held.length ? Math.max(...held) : 1;
  const first = hi <= ROWS ? 1 : lo;
  const w = (n - 1) * SX;
  const x0 = 14;
  const y0 = 22;
  // left to right: the lowest string first
  const xOf = (s: number) => x0 + (n - s) * SX;
  const parts: React.ReactNode[] = [];
  for (let k = 0; k <= ROWS; k++) {
    parts.push(<line key={`f${k}`} className={k === 0 && first === 1 ? "cb-nut" : "cb-fret"} x1={x0} x2={x0 + w} y1={y0 + k * FY} y2={y0 + k * FY} />);
  }
  for (let s = 1; s <= n; s++) parts.push(<line key={`s${s}`} className="cb-string" x1={xOf(s)} x2={xOf(s)} y1={y0} y2={y0 + ROWS * FY} />);
  if (first > 1) {
    parts.push(
      <text key="first" className="cb-first" x={x0 - 4} y={y0 + FY / 2 + 3} textAnchor="end">
        {first}
      </text>,
    );
  }
  // a barre: the lowest fret held across strings, none open or left out between
  const at = frets.map((f, i) => (f === lo ? i + 1 : 0)).filter(Boolean);
  let barre: [number, number] | null = null;
  if (lo > 0 && at.length >= 3) {
    const [a, b] = [Math.min(...at), Math.max(...at)];
    if (frets.slice(a - 1, b).every((f) => f >= lo)) barre = [a, b];
  }
  if (barre) {
    const y = y0 + (lo - first + 0.5) * FY;
    parts.push(<line key="barre" className="cb-barre" x1={xOf(barre[1])} x2={xOf(barre[0])} y1={y} y2={y} />);
  }
  frets.forEach((f, i) => {
    const s = i + 1;
    const x = xOf(s);
    if (f < 0) {
      parts.push(<path key={`x${s}`} className="cb-mark" d={`M${x - 2.5} ${y0 - 8.5} l5 5 m0 -5 l-5 5`} />);
    } else if (f === 0) {
      parts.push(<circle key={`o${s}`} className="cb-open" cx={x} cy={y0 - 6} r={2.6} />);
    } else if (!(barre && f === lo && s >= barre[0] && s <= barre[1])) {
      parts.push(<circle key={`d${s}`} className="cb-dot" cx={x} cy={y0 + (f - first + 0.5) * FY} r={3.4} />);
    }
  });
  return (
    <figure className="chord-box" title={played ? t("{name}, as played on the page", { name }) : name}>
      <figcaption>{name}</figcaption>
      <svg width={x0 + w + 8} height={y0 + ROWS * FY + 4} aria-hidden="true">
        {parts}
      </svg>
    </figure>
  );
}

/** The chord boxes of a part in a row over its page, which can be put away. */
export function ChordStrip({ track }: { track: ScoreTrack }) {
  const [hidden, setHiddenState] = useState(() => localStorage.getItem("prisjam.chordsHidden") === "1");
  const setHidden = (h: boolean) => {
    localStorage.setItem("prisjam.chordsHidden", h ? "1" : "0");
    setHiddenState(h);
  };
  const chords = useMemo(() => chordsOf(track), [track]);
  if (!chords.length) return null;
  if (hidden) {
    return (
      <button className="chord-strip-show quiet" onClick={() => setHidden(false)}>
        {t("Show the chords ({n})", { n: chords.length })}
      </button>
    );
  }
  return (
    <div className="chord-strip-wrap">
      <div className="chord-strip" aria-label={t("Chords")}>
        {chords.map((c, i) => (
          <ChordBox key={i} {...c} />
        ))}
      </div>
      <button className="chord-strip-hide quiet icon" onClick={() => setHidden(true)} title={t("Hide the chords")} aria-label={t("Hide the chords")}>
        ×
      </button>
    </div>
  );
}
