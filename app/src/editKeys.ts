// Editing tablature from the keyboard at a picked place (a track, bar, tick and string): frets
// typed as digits, arrows to move, durations, effects by letter, undo and redo. Shared by the
// song's lanes and page (useScore) and the tab library's player. The keys are Guitar Pro 8's
// (guitar-pro.com/docs/gp8/appendix/shortcuts), so someone who writes tabs there finds them here.
import { useEffect, useRef } from "react";
import { barTicks, SIXTEENTH, ticks, WHAMMY_DIP, type Cursor, type Edit, type Effect, type Placed, type Score } from "./score";
import type { Sel } from "./Tab";

/** Effect keys as Guitar Pro has them, by the character typed (letters in lower case). */
export const EFFECT_KEYS: Record<string, Effect> = {
  h: "hammer",
  s: "slide",
  b: "bend",
  v: "vibrato",
  p: "palmMute",
  i: "letRing",
  x: "dead",
  o: "ghost",
  ";": "accent",
  ":": "accent", // Guitar Pro's heavy accent; there is one kind here
  "!": "staccato",
  y: "harmonic",
  '"': "tremolo",
  l: "tie",
};

/** The beat index at a tick of a bar of a track, or -1. */
export function beatIndex(score: Score | null, s: Sel): number {
  const beats = score?.tracks[s.track]?.bars[s.bar]?.beats ?? [];
  let tick = 0;
  for (let i = 0; i < beats.length; i++) {
    if (Math.abs(tick - s.tick) < 1) return i;
    tick += ticks(beats[i].dur);
  }
  return -1;
}

/** Where an edit applies for a picked place. */
export const cursorAt = (score: Score | null, sel: Sel): Cursor => ({ track: sel.track, bar: sel.bar, beat: Math.max(0, beatIndex(score, sel)), string: sel.string });

export type EditKeys = {
  sel: Sel | null;
  setSel: (s: Sel | null) => void;
  select: (s: Sel) => void;
  score: Score | null;
  /** A track's beats in order, for moving note to note. */
  placedOf: (track: number) => Placed[];
  run: (e: Edit) => void;
  history: (redo: boolean) => void;
  /** Keys handled first (copy and paste, a range…): true when it took the key. */
  before?: (e: KeyboardEvent) => boolean;
  /** Pick from where the picking started to here (Shift with an arrow); without it Shift steps by
   * a sixteenth, as Alt does. */
  extend?: (s: Sel) => void;
};

export function useEditKeys(o: EditKeys) {
  const typed = useRef<{ key: string; fret: number; at: number } | null>(null);
  const keys = useRef(o);
  keys.current = o;
  useEffect(() => {
    if (!o.sel) return;
    const onKey = (e: KeyboardEvent) => {
      const { sel, setSel, score, placedOf, run, history, select, before, extend } = keys.current;
      if (!sel || !score) return;
      const el = e.target as HTMLElement;
      if (["TEXTAREA", "SELECT", "INPUT"].includes(el.tagName)) return;
      if (before?.(e)) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      const track = score.tracks[sel.track];
      if (!track) return;
      const mod = e.metaKey || e.ctrlKey;
      const beat = beatIndex(score, sel);
      const at: Cursor = { track: sel.track, bar: sel.bar, beat: Math.max(0, beat), string: sel.string };
      const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
      const done = () => {
        e.preventDefault();
        e.stopPropagation();
      };

      if (mod && key === "z") {
        done();
        return history(e.shiftKey);
      }
      if (mod && key === "y") {
        done();
        return history(true);
      }
      // the bar before or after, the first or last bar
      if (mod && !e.altKey && !e.shiftKey && (key === "ArrowLeft" || key === "ArrowRight" || key === "Home" || key === "End")) {
        done();
        const last = score.bars.length - 1;
        const bar = key === "Home" ? 0 : key === "End" ? last : Math.max(0, Math.min(last, sel.bar + (key === "ArrowLeft" ? -1 : 1)));
        return select({ ...sel, bar, tick: 0 });
      }
      // the whammy bar dipped a whole step and let back; again: none (⌥V, Ctrl+Alt+V on Windows)
      if (e.altKey && !e.shiftKey && e.code === "KeyV") {
        done();
        const b = beat >= 0 ? track.bars[sel.bar].beats[beat] : null;
        if (b?.notes?.length) run({ op: "setWhammy", at, whammy: b.whammy ? null : WHAMMY_DIP });
        return;
      }
      // brushed down or up; the same again: struck all at once
      if (mod && !e.altKey && !e.shiftKey && (key === "d" || key === "u")) {
        done();
        const b = beat >= 0 ? track.bars[sel.bar].beats[beat] : null;
        const up = key === "u";
        if (b?.notes?.length) run({ op: "setStroke", at, stroke: b.stroke?.up === up ? null : { up, value: b.stroke?.value ?? 16 } });
        return;
      }
      if (mod) return;
      if (key === "Escape") {
        done();
        return setSel(null);
      }
      if (/^[0-9]$/.test(key) && !e.altKey) {
        done();
        const now = Date.now();
        const here = `${sel.track}:${sel.bar}:${sel.tick}:${sel.string}`;
        let fret = Number(key);
        const t = typed.current;
        if (t && t.key === here && now - t.at < 900 && t.fret * 10 + fret <= track.frets) fret = t.fret * 10 + fret;
        typed.current = { key: here, fret, at: now };
        return run(beat >= 0 ? { op: "setFret", at, fret } : { op: "put", at, tick: sel.tick, fret });
      }
      if (key === "ArrowUp" || key === "ArrowDown") {
        done();
        if (e.altKey && e.shiftKey) return; // transposing, where there is a range to (TabEdit)
        const by = key === "ArrowUp" ? -1 : 1;
        if (e.altKey && !e.shiftKey && beat >= 0) return run({ op: "moveString", at, by });
        return setSel({ ...sel, string: Math.max(1, Math.min(track.strings.length, sel.string + by)) });
      }
      if (key === "ArrowLeft" || key === "ArrowRight") {
        done();
        const dir = key === "ArrowLeft" ? -1 : 1;
        if (e.altKey || (e.shiftKey && !extend)) {
          // a sixteenth at a time, across bar lines
          let bar = sel.bar;
          let tick = sel.tick + dir * SIXTEENTH;
          if (tick < 0 && bar > 0) {
            bar -= 1;
            tick = barTicks(score.bars[bar]) - SIXTEENTH;
          } else if (tick >= barTicks(score.bars[bar]) && bar < score.bars.length - 1) {
            bar += 1;
            tick = 0;
          }
          return select({ ...sel, bar, tick: Math.max(0, Math.min(barTicks(score.bars[bar]) - 1, tick)) });
        }
        const list = placedOf(sel.track);
        const here = list.findIndex((p) => p.bar > sel.bar || (p.bar === sel.bar && p.tick >= sel.tick - 0.5));
        const onIt = here >= 0 && list[here].bar === sel.bar && Math.abs(list[here].tick - sel.tick) < 1;
        const to = dir > 0 ? (here < 0 ? -1 : onIt ? here + 1 : here) : here < 0 ? list.length - 1 : here - 1;
        const p = list[to];
        if (p) (e.shiftKey && extend ? extend : select)({ ...sel, bar: p.bar, tick: p.tick });
        return;
      }
      if (key === "Home") {
        done();
        return select({ ...sel, tick: 0 });
      }
      if (key === "End") {
        done();
        return select({ ...sel, bar: score.bars.length - 1, tick: 0 });
      }
      if (key === "Backspace" || key === "Delete") {
        done();
        if (beat >= 0) run(e.shiftKey ? { op: "clear", at } : { op: "remove", at });
        return;
      }
      if (beat < 0) return;
      const b = track.bars[sel.bar].beats[beat];
      // Guitar Pro's way round: + shorter, − longer
      if (key === "=" || key === "+" || key === "-" || key === "_") {
        done();
        const value = key === "-" || key === "_" ? b.dur.value * 2 : b.dur.value / 2;
        if (value >= 1 && value <= 64) run({ op: "setDuration", at, dur: { ...b.dur, value } });
        return;
      }
      if (key === ".") {
        done();
        return run({ op: "setDuration", at, dur: { ...b.dur, dots: b.dur.dots ? 0 : 1 } });
      }
      if (key === "/") {
        done();
        // the whole group goes back to its plain beat; a plain beat splits in three
        if (b.dur.tuplet) return run({ op: "untuplet", at });
        if (!b.dur.dots) run({ op: "tuplet", at, n: 3 });
        return;
      }
      // Guitar Pro has no key for this; "," sits by "." (dotted)
      if (key === ",") {
        done();
        return run({ op: "split", at });
      }
      // a rest: the beat kept, its notes gone
      if (key === "r" && !e.altKey) {
        done();
        if (b.notes?.length) run({ op: "clear", at });
        return;
      }
      const effect = EFFECT_KEYS[key];
      if (effect && !e.altKey) {
        done();
        if ((b.notes ?? []).some((n) => n.string === sel.string)) run({ op: "toggle", at, effect });
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [o.sel]);
}
