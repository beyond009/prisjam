// Editing a tab of the user's own in the tab library's player, the way Guitar Pro does: click a
// place on the page, type frets, and change the beat's duration and the note's effects from the
// keyboard (editKeys) or the toolbar. The tab's file is never changed: edits are kept beside it
// (src-tauri tabedit.rs), with undo, going back to the file, and saving a copy as Guitar Pro 5.
import { ask, save } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errorText } from "./api";
import { beatIndex, cursorAt, useEditKeys } from "./editKeys";
import { t } from "./i18n";
import { placeBeats, type Duration, type Edit, type Effect, type Placed, type Score, type ScoreNote, type ScoreView } from "./score";
import type { Sel } from "./Tab";
import { RedoIcon, UndoIcon } from "./ui";

type Options = {
  /** The tab in the player. */
  id: string | null;
  /** The score changed (an edit, undo, going back): the track it changed, when it says. */
  onScore: (score: Score, track: number | null) => void;
  onError: (msg: string) => void;
};

export function useTabEdit({ id, onScore, onError }: Options) {
  const [on, setOn] = useState(false);
  const [view, setView] = useState<ScoreView | null>(null);
  const [sel, setSel] = useState<Sel | null>(null);
  const live = useRef({ id, onScore, onError, sel });
  live.current = { id, onScore, onError, sel };

  useEffect(() => {
    setOn(false);
    setView(null);
    setSel(null);
  }, [id]);

  const take = useCallback((v: ScoreView, track: number | null) => {
    setView(v);
    live.current.onScore(v.score, track);
    if (v.cursor) setSel((s) => (s ? { ...s, string: v.cursor!.string } : s));
  }, []);
  const failed = useCallback((e: unknown) => live.current.onError(errorText(e)), []);

  const start = useCallback(() => {
    const id = live.current.id;
    if (!id) return;
    api.tabeditGet(id).then((v) => {
      setView(v);
      setOn(true);
    }, failed);
  }, [failed]);
  const stop = useCallback(() => {
    setOn(false);
    setSel(null);
  }, []);
  const run = useCallback(
    (edit: Edit) => {
      const id = live.current.id;
      if (!id) return;
      api.tabeditEdit(id, edit).then((v) => take(v, v.cursor?.track ?? edit.at.track), failed);
    },
    [take, failed],
  );
  const history = useCallback(
    (redo: boolean) => {
      const id = live.current.id;
      if (!id) return;
      (redo ? api.tabeditRedo(id) : api.tabeditUndo(id)).then((v) => take(v, null), failed);
    },
    [take, failed],
  );
  const revert = useCallback(async () => {
    const id = live.current.id;
    if (!id) return;
    const sure = await ask(t("Your changes to this tab are put aside and it plays as its file has it. Undo brings them back."), {
      title: t("Go back to the file?"),
      kind: "warning",
      okLabel: t("Go back to the file"),
      cancelLabel: t("Cancel"),
    });
    if (sure) api.tabeditRevert(id).then((v) => take(v, null), failed);
  }, [take, failed]);
  const saveAs = useCallback(
    async (name: string) => {
      const id = live.current.id;
      if (!id) return;
      const path = await save({ defaultPath: `${name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "tab"}.gp5`, filters: [{ name: "Guitar Pro 5", extensions: ["gp5"] }] });
      if (path) api.tabeditSaveGp5(id, path).catch(failed);
    },
    [failed],
  );

  const score = on ? (view?.score ?? null) : null;
  const placed = useMemo(() => (score ? score.tracks.map((_, i) => placeBeats(score, i)) : []), [score]);
  const select = useCallback((s: Sel) => setSel(s), []);
  useEditKeys({ sel: on ? sel : null, setSel, select, score, placedOf: (ti) => placed[ti] ?? ([] as Placed[]), run, history });

  return { on, view, score, sel: on ? sel : null, select, start, stop, run, history, revert, saveAs };
}

export type TabEdit = ReturnType<typeof useTabEdit>;

// ---------------------------------------------------------------- the toolbar

const VALUES: [number, string][] = [
  [1, "Whole"],
  [2, "Half"],
  [4, "Quarter"],
  [8, "Eighth"],
  [16, "Sixteenth"],
  [32, "Thirty-second"],
];

/** A note value drawn: open head for whole and half, a stem from the half, a flag per halving
 * past the quarter. (The music symbols in fonts are missing on many systems.) */
function NoteGlyph({ value }: { value: number }) {
  const open = value <= 2;
  const flags = Math.max(0, Math.log2(value) - 2);
  return (
    <svg viewBox="0 0 14 20" width="13" height="19" aria-hidden="true">
      <ellipse cx="5.2" cy="15.6" rx="3.9" ry="2.8" transform="rotate(-22 5.2 15.6)" fill={open ? "none" : "currentColor"} stroke="currentColor" strokeWidth={open ? 1.5 : 0} />
      {value >= 2 && <line x1="8.6" y1="14.6" x2="8.6" y2="2" stroke="currentColor" strokeWidth="1.4" />}
      {Array.from({ length: flags }, (_, i) => (
        <path key={i} d={`M8.6 ${2 + i * 3.6} q4.6 2.6 3.6 7.2`} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      ))}
    </svg>
  );
}

// English text, translated where shown; the key that does the same
const EFFECTS: [Effect, string, string, string][] = [
  ["hammer", "H", "Hammer-on / pull-off", "H"],
  ["slide", "S", "Slide", "S"],
  ["bend", "B", "Bend", "B"],
  ["vibrato", "~", "Vibrato", "V"],
  ["palmMute", "P.M.", "Palm mute", "P"],
  ["letRing", "L.R.", "Let ring", "R"],
  ["dead", "✕", "Dead note", "X"],
  ["ghost", "( )", "Ghost note", "G"],
  ["accent", ">", "Accent", "A"],
  ["staccato", "·", "Staccato", "K"],
  ["harmonic", "◇", "Harmonic", "N"],
  ["tie", "⌒", "Tie", "T"],
];

const hasEffect = (n: ScoreNote | undefined, e: Effect) => !!n && (e === "bend" ? !!n.bend : e === "slide" ? !!n.slide : e === "harmonic" ? !!n.harmonic : !!n[e]);

export function TabEditBar({ ed, title }: { ed: TabEdit; title: string }) {
  const { score, sel, view } = ed;
  const beat = score && sel ? beatIndex(score, sel) : -1;
  const b = score && sel && beat >= 0 ? score.tracks[sel.track]?.bars[sel.bar]?.beats[beat] : undefined;
  const note = b?.notes?.find((n) => n.string === sel?.string);
  const at = score && sel ? cursorAt(score, sel) : null;
  const dur = (d: Duration) => at && b && ed.run({ op: "setDuration", at, dur: d });
  const drums = !!sel && !!score && sel.track >= score.tracks.length;
  return (
    <div className="tabedit-bar" role="toolbar" aria-label={t("Editing")}>
      <div className="tabedit-group">
        <button className="quiet icon" disabled={!view?.canUndo} onClick={() => ed.history(false)} title={t("Undo (⌘Z)")} aria-label={t("Undo")}>
          <UndoIcon />
        </button>
        <button className="quiet icon" disabled={!view?.canRedo} onClick={() => ed.history(true)} title={t("Redo (⇧⌘Z)")} aria-label={t("Redo")}>
          <RedoIcon />
        </button>
      </div>
      <div className="tabedit-group" role="group" aria-label={t("Duration")}>
        {VALUES.map(([v, name]) => (
          <button
            key={v}
            className={`tabedit-key note${b?.dur.value === v ? " on" : ""}`}
            disabled={!b}
            aria-pressed={b?.dur.value === v}
            title={`${t(name)}  (+ / −)`}
            onClick={() => b && dur({ ...b.dur, value: v })}
          >
            <NoteGlyph value={v} />
          </button>
        ))}
        <button className={`tabedit-key${b?.dur.dots ? " on" : ""}`} disabled={!b} aria-pressed={!!b?.dur.dots} title={`${t("Dotted")}  (.)`} onClick={() => b && dur({ ...b.dur, dots: b.dur.dots ? 0 : 1 })}>
          •
        </button>
        <button className={`tabedit-key${b?.dur.tuplet ? " on" : ""}`} disabled={!b} aria-pressed={!!b?.dur.tuplet} title={`${t("Triplet")}  (/)`} onClick={() => b && dur({ ...b.dur, tuplet: b.dur.tuplet ? undefined : [3, 2] })}>
          3
        </button>
      </div>
      <div className="tabedit-group" role="group" aria-label={t("Effects")}>
        {EFFECTS.map(([e, mark, name, key]) => (
          <button
            key={e}
            className={`tabedit-key fx${hasEffect(note, e) ? " on" : ""}`}
            disabled={!note}
            aria-pressed={hasEffect(note, e)}
            title={`${t(name)}  (${key})`}
            onClick={() => at && ed.run({ op: "toggle", at, effect: e })}
          >
            {mark}
          </button>
        ))}
      </div>
      <span className="tabedit-hint">
        {drums
          ? t("Drum parts can't be edited yet.")
          : !sel
            ? t("Click a place on the tab, then type a fret.")
            : note
              ? t("String {s}, fret {f}. Type a fret, ↑↓ for the string, Delete to remove.", { s: sel.string, f: note.fret })
              : t("String {s}. Type a fret to put a note here.", { s: sel.string })}
      </span>
      <div className="tabedit-group end">
        <button className="quiet" disabled={!view?.edited} onClick={() => ed.revert()}>
          {t("Go back to the file")}
        </button>
        <button className="quiet" onClick={() => ed.saveAs(title)}>
          {t("Save as Guitar Pro…")}
        </button>
        <button className="primary" onClick={ed.stop}>
          {t("Done")}
        </button>
      </div>
    </div>
  );
}
