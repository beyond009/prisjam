// The song's score in the UI: fetched from src-tauri (made from the notes, or as the user left
// it), edited from the keyboard at a cursor picked in a tablature lane, with undo and redo, and
// heard through the synth in place of a stem.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errorText, type Mark } from "./api";
import type { StemControl } from "./Lanes";
import { barTicks, placeBeats, SIXTEENTH, ticks, timeAt, type Cursor, type Edit, type Effect, type Placed, type ScoreView } from "./score";
import type { Sel } from "./Tab";

/** Stems heard through the synth instead of the recording, remembered across songs. */
const HEAR_KEY = "prisjam.hearTab";
function loadHear(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(HEAR_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

const EFFECT_KEYS: Record<string, Effect> = {
  h: "hammer",
  p: "palmMute",
  x: "dead",
  b: "bend",
  v: "vibrato",
  s: "slide",
  r: "letRing",
  g: "ghost",
  a: "accent",
  t: "tie",
  n: "harmonic",
  k: "staccato",
};

type Options = {
  /** The song in the player, once loaded. */
  id: string | null;
  /** The player's load (stems are reset with each one). */
  loaded: unknown;
  stems: string[];
  controls: StemControl[];
  /** Anything that should make an unedited score again: the notes, the analysis. */
  basis: unknown[];
  /** Stems whose lane shows tablature. */
  shown: string[];
  /** The track shown as a page, when the page is open. */
  page: number | null;
  marks: () => { sections: Mark[]; chords: Mark[] };
  playing: boolean;
  seek: (t: number) => void;
  setError: (msg: string) => void;
};

export function useScore(o: Options) {
  const [state, setState] = useState<{ id: string; v: ScoreView } | null>(null);
  const [sel, setSel] = useState<Sel | null>(null);
  const [hear, setHear] = useState<string[]>(loadHear);
  const [synth, setSynth] = useState<{ of: unknown; idx: Record<string, number> }>({ of: null, idx: {} });
  const live = useRef(o);
  live.current = o;
  const view = state && state.id === o.id ? state.v : null;
  const score = view?.score ?? null;

  // fetch: on a new song, new notes or beats, or when tablature is first shown
  const basisKey = o.basis;
  useEffect(() => {
    const { id, shown, page, marks } = live.current;
    if (!id || (!shown.length && page === null)) return;
    let stale = false;
    const m = marks();
    api.scoreGet(id, m.sections, m.chords).then(
      (v) => !stale && setState({ id, v }),
      (e) => console.warn("score", errorText(e)),
    );
    return () => {
      stale = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [o.id, o.shown.length > 0 || o.page !== null, ...basisKey]);

  useEffect(() => setSel(null), [o.id]);
  // the cursor goes when its lane stops showing tablature (and the page doesn't show its track)
  const selStem = sel && score ? score.tracks[sel.track]?.stem : undefined;
  const selShown = (!!selStem && o.shown.includes(selStem)) || (!!sel && o.page === sel.track);
  useEffect(() => {
    if (sel && !selShown) setSel(null);
  }, [sel, selShown]);

  const placed = useMemo(() => {
    const out: Record<string, Placed[]> = {};
    score?.tracks.forEach((t, i) => {
      if (t.stem) out[t.stem] = placeBeats(score, i);
    });
    return out;
  }, [score]);
  const trackOf = useMemo(() => {
    const out: Record<string, number> = {};
    score?.tracks.forEach((t, i) => t.stem && (out[t.stem] = i));
    return out;
  }, [score]);

  /** The beat index at a tick of a bar of a track, or -1. */
  const beatIndex = useCallback(
    (s: Sel) => {
      const beats = score?.tracks[s.track]?.bars[s.bar]?.beats ?? [];
      let tick = 0;
      for (let i = 0; i < beats.length; i++) {
        if (Math.abs(tick - s.tick) < 1) return i;
        tick += ticks(beats[i].dur);
      }
      return -1;
    },
    [score],
  );

  const select = useCallback(
    (s: Sel) => {
      setSel(s);
      const bar = score?.bars[s.bar];
      if (bar && !live.current.playing) live.current.seek(timeAt(bar, s.tick));
    },
    [score],
  );

  const run = useCallback(
    (edit: Edit) => {
      const id = live.current.id;
      if (!id) return;
      api.scoreEdit(id, edit).then(
        (v) => {
          setState({ id, v });
          if (v.cursor) setSel((s) => (s ? { ...s, string: v.cursor!.string } : s));
        },
        (e) => live.current.setError(errorText(e)),
      );
    },
    [],
  );
  const history = useCallback((redo: boolean) => {
    const id = live.current.id;
    if (!id) return;
    (redo ? api.scoreRedo(id) : api.scoreUndo(id)).then(
      (v) => setState({ id, v }),
      (e) => console.warn(errorText(e)),
    );
  }, []);
  const reset = useCallback(() => {
    const id = live.current.id;
    if (!id) return;
    const m = live.current.marks();
    api.scoreReset(id, m.sections, m.chords).then(
      (v) => setState({ id, v }),
      (e) => live.current.setError(errorText(e)),
    );
  }, []);

  // ---------- keyboard, while a place in a tablature lane is picked ----------
  const typed = useRef<{ key: string; fret: number; at: number } | null>(null);
  const keys = useRef({ sel, score, placed, beatIndex, run, history, select });
  keys.current = { sel, score, placed, beatIndex, run, history, select };
  useEffect(() => {
    if (!sel) return;
    const onKey = (e: KeyboardEvent) => {
      const { sel, score, placed, beatIndex, run, history, select } = keys.current;
      if (!sel || !score) return;
      const el = e.target as HTMLElement;
      if (["TEXTAREA", "SELECT", "INPUT"].includes(el.tagName)) return;
      const track = score.tracks[sel.track];
      if (!track) return;
      const mod = e.metaKey || e.ctrlKey;
      const beat = beatIndex(sel);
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
        const by = key === "ArrowUp" ? -1 : 1;
        if (e.altKey && beat >= 0) return run({ op: "moveString", at, by });
        return setSel({ ...sel, string: Math.max(1, Math.min(track.strings.length, sel.string + by)) });
      }
      if (key === "ArrowLeft" || key === "ArrowRight") {
        done();
        const dir = key === "ArrowLeft" ? -1 : 1;
        if (e.shiftKey) {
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
        const list = placed[track.stem ?? ""] ?? [];
        const here = list.findIndex((p) => p.bar > sel.bar || (p.bar === sel.bar && p.tick >= sel.tick - 0.5));
        const onIt = here >= 0 && list[here].bar === sel.bar && Math.abs(list[here].tick - sel.tick) < 1;
        const to = dir > 0 ? (here < 0 ? -1 : onIt ? here + 1 : here) : here < 0 ? list.length - 1 : here - 1;
        const p = list[to];
        if (p) select({ ...sel, bar: p.bar, tick: p.tick });
        return;
      }
      if (key === "Backspace" || key === "Delete") {
        done();
        if (beat >= 0) run(e.shiftKey ? { op: "clear", at } : { op: "remove", at });
        return;
      }
      if (beat < 0) return;
      const b = track.bars[sel.bar].beats[beat];
      if (key === "=" || key === "+" || key === "-") {
        done();
        const value = key === "-" ? b.dur.value * 2 : b.dur.value / 2;
        if (value >= 1 && value <= 64) run({ op: "setDuration", at, dur: { ...b.dur, value } });
        return;
      }
      if (key === ".") {
        done();
        return run({ op: "setDuration", at, dur: { ...b.dur, dots: b.dur.dots ? 0 : 1 } });
      }
      if (key === "/") {
        done();
        return run({ op: "setDuration", at, dur: { ...b.dur, tuplet: b.dur.tuplet ? undefined : [3, 2] } });
      }
      if (key === ";") {
        done();
        return run({ op: "split", at });
      }
      const effect = EFFECT_KEYS[key];
      if (effect && !e.altKey) {
        done();
        if ((b.notes ?? []).some((n) => n.string === sel.string)) run({ op: "toggle", at, effect });
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [sel]);

  // ---------- hearing the score ----------
  const toggleHear = useCallback((stem: string) => {
    setHear((h) => {
      const next = h.includes(stem) ? h.filter((s) => s !== stem) : [...h, stem];
      localStorage.setItem(HEAR_KEY, JSON.stringify(next));
      return next;
    });
  }, []);
  const heard = useMemo(() => hear.filter((s) => trackOf[s] !== undefined && o.stems.includes(s)), [hear, trackOf, o.stems]);
  const heardKey = heard.join("|");
  // the synth stems, played again a moment after each change to the score
  useEffect(() => {
    const id = o.id;
    if (!id || !score || !heardKey || !o.loaded) return;
    const of = o.loaded;
    const timer = setTimeout(() => {
      api.scoreHear(id, heardKey.split("|")).then(
        (list) =>
          setSynth((s) => ({
            of,
            idx: { ...(s.of === of ? s.idx : {}), ...Object.fromEntries(list.map((h) => [h.stem, h.index])) },
          })),
        (e) => live.current.setError(errorText(e)),
      );
    }, 250);
    return () => clearTimeout(timer);
  }, [o.id, o.loaded, score, heardKey]);
  // the mixer: a heard stem's recording is muted and its synth plays at its settings
  const idx = synth.of === o.loaded ? synth.idx : {};
  const idxKey = JSON.stringify(idx);
  useEffect(() => {
    const ix: Record<string, number> = JSON.parse(idxKey);
    o.stems.forEach((stem, i) => {
      const c = o.controls[i];
      const s = ix[stem];
      if (!c || s === undefined) return;
      const on = heard.includes(stem);
      api.setStem(i, c.gain, c.mute || on, c.solo).catch(() => {});
      api.setStem(s, c.gain, c.mute || !on, c.solo).catch(() => {});
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idxKey, heardKey, o.controls, o.stems]);

  /** Takes a score that came from elsewhere (an imported tab). */
  const adopt = useCallback((id: string, v: ScoreView) => {
    setSel(null);
    setState({ id, v });
  }, []);

  return {
    view,
    score,
    adopt,
    placed,
    trackOf,
    sel,
    select,
    undo: () => history(false),
    redo: () => history(true),
    reset,
    hear: heard,
    toggleHear,
  };
}
