// The song's score in the UI: fetched from src-tauri (made from the notes, or as the user left
// it), edited from the keyboard at a cursor picked in a tablature lane, with undo and redo, and
// heard through the synth in place of a stem.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errorText, type Mark } from "./api";
import type { StemControl } from "./Lanes";
import { useEditKeys } from "./editKeys";
import { placeBeats, timeAt, type Edit, type Placed, type ScoreView } from "./score";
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
  useEditKeys({ sel, setSel, select, score, placedOf: (ti) => placed[score?.tracks[ti]?.stem ?? ""] ?? [], run, history });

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
