// Editing a tab of the user's own in the tab library's player, the way Guitar Pro does: click a
// place on the page, type frets, and change the beat's duration and the note's effects from the
// keyboard (editKeys) or the toolbar. The tab's file is never changed: edits are kept beside it
// (src-tauri tabedit.rs), with undo, going back to the file, and saving a copy as Guitar Pro 5.
import { ask, save } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errorText } from "./api";
import { beatIndex, cursorAt, useEditKeys } from "./editKeys";
import { t } from "./i18n";
import { placeBeats, ticks, type Beat, type Clip, type Duration, type Edit, type Effect, type Placed, type Range, type Score, type ScoreNote, type ScoreView, type Spot } from "./score";
import type { Sel } from "./Tab";
import { BendButton, GraceButton, Panel, PartsButton, RepeatButton, SectionButton, StrumButton, TupletButton, WhammyButton } from "./TabEditMore";
import { Popover, RedoIcon, UndoIcon } from "./ui";

type Options = {
  /** The tab in the player. */
  id: string | null;
  /** The score changed (an edit, undo, going back): the track it changed, when it says, and
   * whether its length may have changed (bars, time signatures, tempo: everything plays again). */
  onScore: (score: Score, track: number | null, relayout: boolean, focus?: number, edited?: boolean) => void;
  onError: (msg: string) => void;
};

/** Copied beats, kept across tabs while the app runs. */
let clipboard: Clip | null = null;

/** The beat a place falls in: the last one starting at or before it. */
function spotAt(score: Score, s: Sel): Spot {
  const beats = score.tracks[s.track]?.bars[s.bar]?.beats ?? [];
  let tick = 0;
  let beat = 0;
  for (let i = 0; i < beats.length; i++) {
    if (tick > s.tick + 0.5) break;
    beat = i;
    tick += ticks(beats[i].dur);
  }
  return { bar: s.bar, beat };
}

/** Two places in order. */
const ordered = (a: Sel, b: Sel): [Sel, Sel] => (a.bar < b.bar || (a.bar === b.bar && a.tick <= b.tick) ? [a, b] : [b, a]);

export function useTabEdit({ id, onScore, onError }: Options) {
  const [on, setOn] = useState(false);
  const [view, setView] = useState<ScoreView | null>(null);
  const [sel, setSel] = useState<Sel | null>(null);
  /** Where a Shift-click selection started. */
  const [anchor, setAnchor] = useState<Sel | null>(null);
  const [hasClip, setHasClip] = useState(!!clipboard);
  /** Moving a part down failed (a note below the lowest string): offer tuning it down instead. */
  const [offerTune, setOfferTune] = useState<{ track: number; by: number } | null>(null);
  const live = useRef({ id, onScore, onError, sel, bars: 0 });
  live.current = { id, onScore, onError, sel, bars: view?.score.bars.length ?? 0 };

  useEffect(() => {
    setOn(false);
    setView(null);
    setSel(null);
    setAnchor(null);
  }, [id]);

  const take = useCallback((v: ScoreView, track: number | null, relayout = false, focus?: number) => {
    setView(v);
    setOfferTune(null);
    live.current.onScore(v.score, track, relayout, focus, v.edited);
    // the place stays on the score as it is now
    const last = v.score.bars.length - 1;
    const keep = (s: Sel | null) => (s ? { ...s, bar: Math.min(s.bar, last), ...(v.cursor && !relayout ? { string: v.cursor.string } : {}) } : s);
    setSel(keep);
    setAnchor((a) => (relayout ? null : keep(a)));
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
    setAnchor(null);
  }, []);
  const run = useCallback(
    (edit: Edit) => {
      const id = live.current.id;
      if (!id) return;
      const relayout = ["insertBars", "deleteBars", "setTimeSignature", "setTempo", "setRepeat", "addTrack", "removeTrack"].includes(edit.op);
      const track = "at" in edit && typeof edit.at === "object" ? edit.at.track : "range" in edit ? edit.range.track : "track" in edit ? edit.track : null;
      api.tabeditEdit(id, edit).then((v) => {
        // a part added: show it; removed: no place on it is left
        if (edit.op === "removeTrack") {
          setSel(null);
          setAnchor(null);
        }
        take(v, v.cursor?.track ?? track, relayout || (edit.op === "paste" && v.score.bars.length !== live.current.bars), edit.op === "addTrack" ? v.cursor?.track : undefined);
      }, failed);
    },
    [take, failed],
  );
  const history = useCallback(
    (redo: boolean) => {
      const id = live.current.id;
      if (!id) return;
      (redo ? api.tabeditRedo(id) : api.tabeditUndo(id)).then((v) => take(v, null, true), failed);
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
    if (sure) api.tabeditRevert(id).then((v) => take(v, null, true), failed);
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
  const select = useCallback((s: Sel, extend = false) => {
    setSel((cur) => {
      if (extend && cur && cur.track === s.track) setAnchor((a) => a ?? cur);
      else setAnchor(null);
      return s;
    });
  }, []);
  const moveTo = useCallback((s: Sel) => {
    setAnchor(null);
    setSel(s);
  }, []);

  /** The beats picked across, in order; with none, the picked place's bar. */
  const span = anchor && sel && anchor.track === sel.track && (anchor.bar !== sel.bar || Math.abs(anchor.tick - sel.tick) > 0.5) ? ordered(anchor, sel) : null;
  const range = useMemo((): Range | null => {
    if (!score || !sel) return null;
    if (span) return { track: sel.track, from: spotAt(score, span[0]), to: spotAt(score, span[1]) };
    const n = score.tracks[sel.track]?.bars[sel.bar]?.beats.length ?? 0;
    return n ? { track: sel.track, from: { bar: sel.bar, beat: 0 }, to: { bar: sel.bar, beat: n - 1 } } : null;
  }, [score, sel, span]);
  /** The bars the selection covers. */
  const bars = sel ? (span ? [span[0].bar, span[1].bar] : [sel.bar, sel.bar]) : null;

  const copy = useCallback(() => {
    if (!score || !range) return false;
    const tr = score.tracks[range.track];
    const beats: Beat[] = [];
    for (let b = range.from.bar; b <= range.to.bar; b++) {
      const list = tr.bars[b]?.beats ?? [];
      const lo = b === range.from.bar ? range.from.beat : 0;
      const hi = b === range.to.bar ? range.to.beat : list.length - 1;
      beats.push(...list.slice(lo, hi + 1));
    }
    clipboard = { beats: structuredClone(beats) };
    setHasClip(true);
    return true;
  }, [score, range]);
  const cut = useCallback(() => {
    if (copy() && range) run({ op: "clearRange", range });
  }, [copy, range, run]);
  const paste = useCallback(() => {
    if (!score || !sel || !clipboard) return;
    const sp = spotAt(score, span ? span[0] : sel);
    run({ op: "paste", at: { track: sel.track, bar: sp.bar, beat: sp.beat, string: sel.string }, clip: clipboard });
  }, [score, sel, span, run]);
  const clear = useCallback(() => range && run({ op: "clearRange", range }), [range, run]);
  const transpose = useCallback(
    (semitones: number, only?: Range) => {
      const id = live.current.id;
      const r = only ?? range;
      if (!id || !r) return;
      api.tabeditEdit(id, { op: "transpose", range: r, semitones }).then(
        (v) => take(v, r.track),
        (e) => {
          live.current.onError(errorText(e));
          if (semitones < 0) setOfferTune({ track: r.track, by: semitones });
        },
      );
    },
    [range, take],
  );
  /** The whole part down by retuning its strings, frets kept: how players drop a song. */
  const tuneDown = useCallback(() => {
    const tr = offerTune && score?.tracks[offerTune.track];
    if (!offerTune || !tr) return;
    run({ op: "setTuning", track: offerTune.track, strings: tr.strings.map((p) => p + offerTune.by), capo: tr.capo ?? 0 });
    setOfferTune(null);
  }, [offerTune, score, run]);
  const insertBars = useCallback((after: boolean) => bars && run({ op: "insertBars", at: after ? bars[1] + 1 : bars[0], count: 1 }), [bars, run]);
  const deleteBars = useCallback(() => bars && run({ op: "deleteBars", from: bars[0], count: bars[1] - bars[0] + 1 }), [bars, run]);

  useEditKeys({
    sel: on ? sel : null,
    setSel,
    select: moveTo,
    score,
    placedOf: (ti) => placed[ti] ?? ([] as Placed[]),
    run,
    history,
    extend: (s) => select(s, true),
    before: (e) => {
      const mod = e.metaKey || e.ctrlKey;
      const k = e.key.toLowerCase();
      if (mod && k === "c") return copy();
      if (mod && k === "x") return cut(), true;
      if (mod && k === "v") return paste(), true;
      if (mod && k === "a" && score && sel) {
        // the whole track
        const last = score.bars.length - 1;
        setAnchor({ ...sel, bar: 0, tick: 0 });
        setSel({ ...sel, bar: last, tick: 1e9 });
        return true;
      }
      if (span && (e.key === "Delete" || e.key === "Backspace")) return clear(), true;
      if (span && e.key === "Escape") return setAnchor(null), true;
      // a semitone up or down, as Guitar Pro: the picked beats, or the one picked
      if (!mod && e.altKey && e.shiftKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && score && sel) {
        const one = { track: sel.track, from: spotAt(score, sel), to: spotAt(score, sel) };
        return transpose(e.key === "ArrowUp" ? 1 : -1, span ? undefined : one), true;
      }
      return false;
    },
  });

  return {
    on,
    view,
    score,
    sel: on ? sel : null,
    span: on && span ? { from: span[0], to: span[1] } : null,
    bars,
    hasClip,
    offerTune,
    tuneDown,
    dismissTune: () => setOfferTune(null),
    select,
    start,
    stop,
    run,
    history,
    revert,
    saveAs,
    copy,
    cut,
    paste,
    clear,
    transpose,
    insertBars,
    deleteBars,
  };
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

// English text, translated where shown: the button's word, the full name, the key that does the same
const EFFECTS: [Effect, string, string, string][] = [
  ["hammer", "Hammer", "Hammer-on / pull-off", "H"],
  ["slide", "Slide", "Slide", "S"],
  ["bend", "Bend", "Bend", "B"],
  ["vibrato", "Vibrato", "Vibrato", "V"],
  ["palmMute", "P.M.", "Palm mute", "P"],
  ["letRing", "Ring", "Let ring", "I"],
  ["dead", "Dead", "Dead note", "X"],
  ["ghost", "Ghost", "Ghost note", "O"],
  ["accent", "Accent", "Accent", ";"],
  ["staccato", "Staccato", "Staccato", "!"],
  ["harmonic", "Harmonic", "Harmonic", "Y"],
  ["tremolo", "Trem.", "Tremolo picking", '"'],
  ["tie", "Tie", "Tie", "L"],
];

const hasEffect = (n: ScoreNote | undefined, e: Effect) => !!n && (e === "bend" ? !!n.bend : e === "slide" ? !!n.slide : e === "harmonic" ? !!n.harmonic : !!n[e]);

/** A small form in a popover: a time signature or a tempo for the bar picked. */
function BarSetting({
  label,
  title,
  disabled,
  anchor,
  children,
}: {
  label: ReactNode;
  title: string;
  disabled: boolean;
  anchor: string;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <span className={`tabedit-pop ${anchor}`}>
      <button className={`tabedit-key wide${open ? " on" : ""}`} disabled={disabled} onClick={() => setOpen((o) => !o)} title={title} aria-expanded={open}>
        {label}
      </button>
      {open && (
        <Popover onClose={() => setOpen(false)} anchor={`.${anchor}`} className="tabedit-panel" label={title}>
          {children(() => setOpen(false))}
        </Popover>
      )}
    </span>
  );
}

function TimeSignature({ ed, bar }: { ed: TabEdit; bar: number }) {
  const mb = ed.score?.bars[bar];
  const [num, setNum] = useState(mb?.num ?? 4);
  const [den, setDen] = useState(mb?.den ?? 4);
  return (
    <BarSetting
      anchor="ts-anchor"
      disabled={!mb}
      title={t("Time signature from bar {n}", { n: bar + 1 })}
      label={
        <span className="ts-glyph">
          <b>{mb?.num ?? 4}</b>
          <b>{mb?.den ?? 4}</b>
        </span>
      }
    >
      {(close) => (
        <form
          className="tabedit-form"
          onSubmit={(e) => {
            e.preventDefault();
            ed.run({ op: "setTimeSignature", bar, num, den });
            close();
          }}
        >
          <span className="tabedit-form-title">{t("Time signature from bar {n}", { n: bar + 1 })}</span>
          <div className="ts-pick">
            <input type="number" min={1} max={32} value={num} onChange={(e) => setNum(Math.max(1, Math.min(32, Number(e.target.value) || 1)))} aria-label={t("Beats in a bar")} autoFocus />
            <span>/</span>
            <select value={den} onChange={(e) => setDen(Number(e.target.value))} aria-label={t("Beat value")}>
              {[1, 2, 4, 8, 16, 32].map((d) => (
                <option key={d} value={d}>
                  {d}
                </option>
              ))}
            </select>
          </div>
          <div className="ts-common">
            {[
              [4, 4],
              [3, 4],
              [2, 4],
              [6, 8],
              [12, 8],
              [5, 4],
            ].map(([n, d]) => (
              <button
                type="button"
                key={`${n}/${d}`}
                className={n === num && d === den ? "on" : ""}
                onClick={() => {
                  setNum(n);
                  setDen(d);
                }}
              >
                {n}/{d}
              </button>
            ))}
          </div>
          <button className="primary" type="submit">
            {t("Apply")}
          </button>
        </form>
      )}
    </BarSetting>
  );
}

function Tempo({ ed, bar }: { ed: TabEdit; bar: number }) {
  const score = ed.score;
  // the tempo in force at the bar
  let now = score?.tempo ?? 120;
  for (let i = 1; i <= bar; i++) if (score?.bars[i]?.tempo) now = score.bars[i].tempo!;
  const own = bar > 0 && !!score?.bars[bar]?.tempo;
  const [bpm, setBpm] = useState(Math.round(now));
  return (
    <BarSetting anchor="tempo-anchor" disabled={!score} title={t("Tempo from bar {n}", { n: bar + 1 })} label={<>♩ = {Math.round(now)}</>}>
      {(close) => (
        <form
          className="tabedit-form"
          onSubmit={(e) => {
            e.preventDefault();
            ed.run({ op: "setTempo", bar, tempo: bpm });
            close();
          }}
        >
          <span className="tabedit-form-title">{bar === 0 ? t("Tempo of the whole tab") : t("Tempo from bar {n}", { n: bar + 1 })}</span>
          <div className="ts-pick">
            <input type="number" min={20} max={400} value={bpm} onChange={(e) => setBpm(Math.max(20, Math.min(400, Number(e.target.value) || 20)))} aria-label="BPM" autoFocus />
            <span>BPM</span>
          </div>
          <div className="tabedit-form-row">
            {own && (
              <button
                type="button"
                className="quiet"
                onClick={() => {
                  ed.run({ op: "setTempo", bar, tempo: null });
                  close();
                }}
              >
                {t("Remove this change")}
              </button>
            )}
            <button className="primary" type="submit">
              {t("Apply")}
            </button>
          </div>
        </form>
      )}
    </BarSetting>
  );
}

/** A group of the toolbar, named above its buttons. */
const Group = ({ label, children, className }: { label?: string; children: ReactNode; className?: string }) => (
  <div className={`tabedit-group${className ? ` ${className}` : ""}`} role="group" aria-label={label}>
    {label && <span className="tabedit-caption">{label}</span>}
    <div className="tabedit-keys">{children}</div>
  </div>
);

// English text, translated where shown
// The keys are Guitar Pro 8's, where it has one. English text, translated where shown.
const SHORTCUTS: [string, [string, string][]][] = [
  [
    "Notes",
    [
      ["0–9", "Type a fret (two digits quickly for 10 and up)"],
      ["↑ ↓", "Move to another string"],
      ["⌥↑ ⌥↓", "Move the note to another string"],
      ["← →", "Previous or next note"],
      ["⌥← ⌥→", "A sixteenth at a time"],
      ["⌘← ⌘→", "Previous or next bar"],
      ["Home End", "Start of the bar, last bar"],
      ["⌫", "Remove the note (⇧ the whole beat)"],
      ["R", "Make the beat a rest"],
    ],
  ],
  [
    "Rhythm",
    [
      ["+ −", "Shorter or longer"],
      [".", "Dotted"],
      ["/", "Triplet, or back to a plain note"],
      [",", "Split the beat in two"],
    ],
  ],
  [
    "Techniques",
    [
      ["H S B V", "Hammer-on, slide, bend, vibrato"],
      ["P I X O", "Palm mute, let ring, dead note, ghost note"],
      ['; ! Y L', "Accent, staccato, harmonic, tie"],
      ['"', "Tremolo picking"],
      ["⌘D ⌘U", "Strum down or up"],
      ["⌥V", "Whammy bar dip"],
    ],
  ],
  [
    "Picking and history",
    [
      ["⇧← ⇧→  ⇧ click", "Pick a range"],
      ["⌘A", "Pick the whole part"],
      ["⌘C ⌘X ⌘V", "Copy, cut, paste"],
      ["⌥⇧↑ ⌥⇧↓", "Transpose a semitone"],
      ["⌘Z ⇧⌘Z", "Undo, redo"],
      ["Esc", "Let go"],
    ],
  ],
];

/** "?": every key, in one sheet. Also opened with the ? key while editing. */
function ShortcutSheet() {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (e.key === "?" && !el.closest("input, textarea, select")) {
        e.preventDefault();
        setOpen((o) => !o);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <span className="tabedit-pop keys-anchor">
      <button className={`quiet icon tabedit-help${open ? " on" : ""}`} onClick={() => setOpen((o) => !o)} title={t("Keyboard shortcuts (?)")} aria-label={t("Keyboard shortcuts")} aria-expanded={open}>
        ?
      </button>
      {open && (
        <Popover onClose={() => setOpen(false)} anchor=".keys-anchor" className="tabedit-panel keys-panel" label={t("Keyboard shortcuts")}>
          <div className="keys-sheet">
            {SHORTCUTS.map(([group, rows]) => (
              <section key={group}>
                <h4>{t(group)}</h4>
                <dl>
                  {rows.map(([k, what]) => (
                    <div key={k + what}>
                      <dt>
                        <kbd>{k}</kbd>
                      </dt>
                      <dd>{t(what)}</dd>
                    </div>
                  ))}
                </dl>
              </section>
            ))}
          </div>
        </Popover>
      )}
    </span>
  );
}

const DUR_NAMES: Record<number, string> = { 1: "Whole", 2: "Half", 4: "Quarter", 8: "Eighth", 16: "Sixteenth", 32: "Thirty-second", 64: "Sixty-fourth" };

/** Under the score while editing: where the cursor is, what's there, and what to do next. */
export function TabEditStatus({ ed }: { ed: TabEdit }) {
  if (!ed.on) return null;
  const { score, sel } = ed;
  const drums = !!sel && !!score && sel.track >= score.tracks.length;
  const beat = score && sel ? beatIndex(score, sel) : -1;
  const b = score && sel && beat >= 0 ? score.tracks[sel.track]?.bars[sel.bar]?.beats[beat] : undefined;
  const note = b?.notes?.find((n) => n.string === sel?.string);
  const where = sel && score && !drums
    ? [
        score.tracks[sel.track]?.name,
        t("Bar {n}", { n: sel.bar + 1 }),
        t("String {s}", { s: sel.string }),
        note ? t("Fret {f}", { f: note.fret }) : null,
        b ? t(DUR_NAMES[b.dur.value] ?? "") + (b.dur.dots ? ` ${t("dotted")}` : "") + (b.dur.tuplet ? ` ${b.dur.tuplet[0]}:${b.dur.tuplet[1]}` : "") : null,
      ].filter(Boolean)
    : [];
  return (
    <div className="tabedit-status" role="status">
      {where.length > 0 && (
        <span className="tabedit-where">
          {where.map((w, i) => (
            <span key={i}>{w}</span>
          ))}
        </span>
      )}
      <span className="tabedit-hint">
        {drums
          ? t("Drum parts can't be edited yet.")
          : ed.span
            ? t("A range is picked: copy, cut, clear or transpose it. Esc lets go.")
            : !sel
              ? t("Click a place on the tab and type a fret. Shift-click to pick a range.")
              : note
                ? t("Type a fret to change it, ↑↓ for the string, Delete to remove.")
                : t("Type a fret to put a note here.")}
      </span>
      <span className="tabedit-hint quiet-hint">{t("Press ? for every key")}</span>
    </div>
  );
}

/** `track`: the part on screen, the one "Manage…" renames or removes. */
export function TabEditBar({ ed, title, track }: { ed: TabEdit; title: string; track: number }) {
  const { score, sel, view } = ed;
  const beat = score && sel ? beatIndex(score, sel) : -1;
  const b = score && sel && beat >= 0 ? score.tracks[sel.track]?.bars[sel.bar]?.beats[beat] : undefined;
  const note = b?.notes?.find((n) => n.string === sel?.string);
  const at = score && sel ? cursorAt(score, sel) : null;
  const dur = (d: Duration) => at && b && ed.run({ op: "setDuration", at, dur: d });
  const drums = !!sel && !!score && sel.track >= score.tracks.length;
  const bar = ed.bars?.[0] ?? 0;
  const nBars = ed.bars ? ed.bars[1] - ed.bars[0] + 1 : 0;
  const can = !!sel && !drums;
  return (
    <div className="tabedit-bar" role="toolbar" aria-label={t("Editing")}>
      <div className="tabedit-row">
        <Group>
          <button className="quiet icon" disabled={!view?.canUndo} onClick={() => ed.history(false)} title={t("Undo (⌘Z)")} aria-label={t("Undo")}>
            <UndoIcon />
          </button>
          <button className="quiet icon" disabled={!view?.canRedo} onClick={() => ed.history(true)} title={t("Redo (⇧⌘Z)")} aria-label={t("Redo")}>
            <RedoIcon />
          </button>
        </Group>
        <Group label={t("Duration")}>
          {VALUES.map(([v, name]) => (
            <button
              key={v}
              className={`tabedit-key note${b?.dur.value === v ? " on" : ""}`}
              disabled={!b}
              aria-pressed={b?.dur.value === v}
              aria-label={t(name)}
              title={`${t(name)}  (+ / −)`}
              onClick={() => b && dur({ ...b.dur, value: v })}
            >
              <NoteGlyph value={v} />
            </button>
          ))}
          <button className={`tabedit-key${b?.dur.dots ? " on" : ""}`} disabled={!b} aria-pressed={!!b?.dur.dots} aria-label={t("Dotted")} title={`${t("Dotted")}  (.)`} onClick={() => b && dur({ ...b.dur, dots: b.dur.dots ? 0 : 1 })}>
            •
          </button>
          <TupletButton beat={b} at={at} run={ed.run} />
        </Group>
        <Group label={t("Techniques")} className="fx-group">
          {EFFECTS.map(([e, word, name, key]) =>
            e === "bend" ? (
              <BendButton key={e} note={note} at={at} run={ed.run} />
            ) : (
              <button
                key={e}
                className={`tabedit-key fx${hasEffect(note, e) ? " on" : ""}`}
                disabled={!note}
                aria-pressed={hasEffect(note, e)}
                title={`${t(name)}  (${key})`}
                onClick={() => at && ed.run({ op: "toggle", at, effect: e })}
              >
                {t(word)}
              </button>
            ),
          )}
          <GraceButton note={note} frets={(sel && score?.tracks[sel.track]?.frets) || 24} at={at} run={ed.run} />
          <StrumButton beat={b} at={at} run={ed.run} />
          <WhammyButton beat={b} at={at} run={ed.run} />
        </Group>
        <div className="tabedit-group end">
          <ShortcutSheet />
          <Panel anchor="more-anchor" label="⋯" title={t("More")}>
            {(close) => (
              <div className="tabedit-menu" role="menu">
                <button
                  role="menuitem"
                  onClick={() => {
                    close();
                    ed.saveAs(title);
                  }}
                >
                  {t("Save as Guitar Pro…")}
                </button>
                <button
                  role="menuitem"
                  disabled={!view?.edited}
                  onClick={() => {
                    close();
                    ed.revert();
                  }}
                >
                  {t("Go back to the file")}
                </button>
              </div>
            )}
          </Panel>
          <button className="primary" onClick={ed.stop}>
            {t("Done")}
          </button>
        </div>
      </div>
      <div className="tabedit-row">
        <Group label={nBars > 1 ? t("Bars {a}–{b}", { a: bar + 1, b: bar + nBars }) : sel ? t("Bar {n}", { n: bar + 1 }) : t("Bars")}>
          <button className="tabedit-key wide" disabled={!can} onClick={() => ed.insertBars(false)} title={t("Insert a bar before")}>
            {t("+ Bar before")}
          </button>
          <button className="tabedit-key wide" disabled={!can} onClick={() => ed.insertBars(true)} title={t("Insert a bar after")}>
            {t("+ Bar after")}
          </button>
          <button className="tabedit-key wide" disabled={!can || (ed.score?.bars.length ?? 0) <= nBars} onClick={ed.deleteBars} title={t("Delete the bars picked")}>
            {nBars > 1 ? t("Delete {n} bars", { n: nBars }) : t("Delete bar")}
          </button>
          <span className="tabedit-sep" />
          {can ? <TimeSignature key={`ts${bar}-${ed.score?.bars[bar]?.num}/${ed.score?.bars[bar]?.den}`} ed={ed} bar={bar} /> : <button className="tabedit-key wide" disabled>4/4</button>}
          {can ? <Tempo key={`tp${bar}-${ed.score?.bars[bar]?.tempo}-${ed.score?.tempo}`} ed={ed} bar={bar} /> : <button className="tabedit-key wide" disabled>♩</button>}
          <RepeatButton key={`rp${bar}`} bar={bar} state={can ? ed.score?.bars[bar] : undefined} run={ed.run} />
          <SectionButton key={`sc${bar}-${ed.score?.bars[bar]?.section ?? ""}`} bar={bar} state={can ? ed.score?.bars[bar] : undefined} run={ed.run} />
        </Group>
        <Group label={ed.span ? t("Range picked") : t("Bar picked")}>
          <button className="tabedit-key wide" disabled={!can} onClick={() => ed.copy()} title={t("Copy (⌘C)")}>
            {t("Copy")}
          </button>
          <button className="tabedit-key wide" disabled={!can} onClick={ed.cut} title={t("Cut (⌘X)")}>
            {t("Cut")}
          </button>
          <button className="tabedit-key wide" disabled={!can || !ed.hasClip} onClick={ed.paste} title={t("Paste (⌘V)")}>
            {t("Paste")}
          </button>
          <button className="tabedit-key wide" disabled={!can} onClick={ed.clear} title={t("Clear the notes picked, keeping the rhythm as rests")}>
            {t("Clear")}
          </button>
          <span className="tabedit-sep" />
          <button className="tabedit-key wide" disabled={!can} onClick={() => ed.transpose(-1)} title={t("Down a semitone (⌥↓ with a range)")}>
            {t("Semitone down")}
          </button>
          <button className="tabedit-key wide" disabled={!can} onClick={() => ed.transpose(1)} title={t("Up a semitone (⌥↑ with a range)")}>
            {t("Semitone up")}
          </button>
        </Group>
        <Group label={t("Parts")}>
          <PartsButton key={`pt${track}-${ed.score?.tracks.length}-${ed.score?.tracks[track]?.name}`} tracks={ed.score?.tracks ?? []} track={track} run={ed.run} />
        </Group>
        {ed.offerTune && (
          <span className="tabedit-offer">
            <button className="primary" onClick={ed.tuneDown}>
              {t("Tune the whole part down {n}", { n: -ed.offerTune.by })}
            </button>
            <button className="quiet icon" onClick={ed.dismissTune} aria-label={t("Close")}>
              ×
            </button>
          </span>
        )}
      </div>
    </div>
  );
}
