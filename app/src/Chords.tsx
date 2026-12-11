// The chords strip under the ruler: what the recogniser heard (or what the person corrected it
// to), written as the shapes to play: moved by the pitch shift and the capo, and spelt in sharps
// or flats by the key. Click a chord to change it, double-click to loop it.
import { useMemo, useRef, useState } from "react";
import type { Analysis } from "./api";
import {
  CAPO_MAX,
  chordName,
  keyChords,
  parseHarte,
  parseTyped,
  pretty,
  spanAt,
  spellingFor,
  tidy,
  toHarte,
  type Chord,
  type ChordSpan,
} from "./chordSymbols";
import { t, useLang } from "./i18n";
import { snap, type Loop } from "./practice";
import { Popover } from "./ui";
import type { View } from "./view";

/** Where the song's chords are at: shown, being worked out, or waiting for the model. */
export type ChordsStatus = "ready" | "working" | "no-model" | "failed";

type Props = {
  /** As saved; null before they are known. */
  spans: ChordSpan[] | null;
  edited: boolean;
  status: ChordsStatus;
  analysis: Analysis | null;
  view: View;
  width: number;
  position: number;
  semitones: number;
  capo: number;
  onCapo: (fret: number) => void;
  onChange: (spans: ChordSpan[]) => void;
  onRedo: () => void;
  onOpenModels: () => void;
  onSeek: (t: number) => void;
  onLoop: (loop: Loop) => void;
};

export function ChordsRow(props: Props) {
  useLang();
  const { spans, edited, status, analysis, view, width, position, semitones, capo } = props;
  const [menu, setMenu] = useState<number | null>(null);
  const [cornerMenu, setCornerMenu] = useState(false);

  const shown = useMemo(() => (spans ? tidy(spans, analysis, !edited) : []), [spans, analysis, edited]);
  // the shapes to play: what sounds after the pitch shift, less the capo
  const shift = semitones - capo;
  const spelling = spellingFor(analysis?.key, shift);
  const name = (c: Chord) => chordName(c, shift, spelling);
  const current = spanAt(shown, position);
  const end = view.start + view.span;
  const pct = (x: number) => `${((x - view.start) / view.span) * 100}%`;
  // zoomed out so far that most chords are slivers: say so instead of drawing noise
  const visible = shown.filter((s) => s.end > view.start && s.start < end && s.chord !== "N");
  const widths = visible.map((s) => ((s.end - s.start) / view.span) * width).sort((a, b) => a - b);
  const dense = widths.length > 8 && widths[widths.length >> 1] < 22;

  const save = (next: ChordSpan[]) => props.onChange(tidy(next, analysis, false));

  return (
    <div className="chords-row">
      <div className="chords-corner">
        <span>{t("Chords")}</span>
        <button
          className={`quiet small capo${capo ? " on" : ""}`}
          onClick={() => setCornerMenu((o) => !o)}
          title={t("Capo and chord options")}
          aria-expanded={cornerMenu}
        >
          {capo ? t("Capo {n}", { n: capo }) : t("Capo")}
        </button>
        {cornerMenu && (
          <Popover onClose={() => setCornerMenu(false)} anchor=".chords-corner .capo" className="chords-options" label={t("Chord options")}>
            <div className="chords-options-group">
              <b>{t("Capo")}</b>
              <div className="name-chips capo-frets" role="radiogroup" aria-label={t("Capo fret")}>
                {Array.from({ length: CAPO_MAX + 1 }, (_, f) => (
                  <button
                    key={f}
                    role="radio"
                    aria-checked={capo === f}
                    className={`quiet${capo === f ? " picked" : ""}`}
                    onClick={() => props.onCapo(f)}
                  >
                    {f === 0 ? t("No capo") : f}
                  </button>
                ))}
              </div>
              <span className="chords-hint">
                {capo
                  ? t("Chords show the shapes to play with the capo on fret {n}.", { n: capo })
                  : t("Put on a capo and the chords show the shapes to play above it.")}
              </span>
            </div>
            {status !== "no-model" && (
              <div className="panel-actions">
                <button
                  className="quiet"
                  disabled={status === "working"}
                  onClick={() => {
                    props.onRedo();
                    setCornerMenu(false);
                  }}
                >
                  {t("Work out the chords again")}
                </button>
              </div>
            )}
            {edited && status !== "no-model" && <span className="chords-hint">{t("This replaces your corrections.")}</span>}
          </Popover>
        )}
      </div>
      <div className={`chords-track${dense ? " dense" : ""}`}>
        {dense && <span className="chords-empty zoom-hint">{t("Zoom in to read the chords")}</span>}
        {status === "no-model" && (
          <span className="chords-empty">
            {t("Add the Chords model to see the chords.")}
            <button className="link" onClick={props.onOpenModels}>
              {t("Open Models")}
            </button>
          </span>
        )}
        {status === "working" && !spans && <span className="chords-empty working">{t("Working out the chords…")}</span>}
        {status === "failed" && !spans && <span className="chords-empty">{t("The chords could not be worked out.")}</span>}
        {shown.map((s, i) => {
          if (s.end < view.start || s.start > end) return null;
          const c = parseHarte(s.chord);
          const left = Math.max(s.start, view.start);
          const px = ((Math.min(s.end, end) - left) / view.span) * width;
          const label = pretty(name(c));
          return (
            <div
              key={`${s.start}-${i}`}
              className={`chord${i === current ? " current" : ""}${menu === i ? " editing" : ""}${c ? "" : " none"}`}
              style={{ left: pct(left), width: `${(px / width) * 100}%` }}
            >
              <button
                className="chord-body"
                title={t("{chord}. Click to change, double-click to loop.", { chord: label })}
                aria-label={label}
                onClick={() => setMenu(menu === i ? null : i)}
                onDoubleClick={() => {
                  setMenu(null);
                  props.onLoop({ start: s.start, end: s.end, on: true });
                }}
              >
                {!dense && px >= (c ? 18 : 38) && s.start >= view.start - 0.01 && <ChordLabel text={label} />}
              </button>
              {menu === i && (
                <ChordEditor
                  span={s}
                  index={i}
                  spans={shown}
                  name={name}
                  shift={shift}
                  keyChords={keyChords(analysis?.key)}
                  position={position}
                  analysis={analysis}
                  alignEnd={(left - view.start) / view.span > 0.62}
                  onSave={(next) => {
                    save(next);
                    setMenu(null);
                  }}
                  onSeek={props.onSeek}
                  onClose={() => setMenu(null)}
                />
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** "F♯m7/C♯": the root large, the rest a little smaller. */
function ChordLabel({ text }: { text: string }) {
  const m = /^([A-G][♯♭]?)(.*)$/.exec(text);
  if (!m) return <span className="chord-name">{text}</span>;
  return (
    <span className="chord-name">
      {m[1]}
      {m[2] && <span className="chord-q">{m[2]}</span>}
    </span>
  );
}

type EditorProps = {
  span: ChordSpan;
  index: number;
  spans: ChordSpan[];
  name: (c: Chord) => string;
  shift: number;
  keyChords: Chord[];
  position: number;
  analysis: Analysis | null;
  alignEnd: boolean;
  onSave: (spans: ChordSpan[]) => void;
  onSeek: (t: number) => void;
  onClose: () => void;
};

function ChordEditor({ span, index, spans, name, shift, keyChords, position, analysis, alignEnd, onSave, onSeek, onClose }: EditorProps) {
  const now = name(parseHarte(span.chord));
  const [text, setText] = useState(now);
  const [bad, setBad] = useState(false);
  // from the playhead on, rather than the whole chord: when the playhead sits inside it
  const cut = snap(position, analysis, 0.3);
  const canCut = cut > span.start + 0.15 && cut < span.end - 0.15;
  const [fromHere, setFromHere] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  const apply = (c: Chord) => {
    const chord = toHarte(c);
    const next = spans.slice();
    if (fromHere && canCut) {
      next.splice(index, 1, { ...span, end: cut }, { start: cut, end: span.end, chord });
    } else {
      next[index] = { ...span, chord };
    }
    onSave(next);
  };

  const remove = () => {
    const next = spans.slice();
    if (index > 0) next[index - 1] = { ...next[index - 1], end: span.end };
    else if (next[1]) next[1] = { ...next[1], start: span.start };
    else return onSave([{ ...span, chord: "N" }]);
    next.splice(index, 1);
    onSave(next);
  };

  const chips = [...keyChords, null].filter((c, i, all) => all.findIndex((d) => toHarte(d) === toHarte(c)) === i);

  return (
    <Popover onClose={onClose} anchor=".chord.editing .chord-body" className={`chord-menu${alignEnd ? " end" : ""}`} label={t("Chord {chord}", { chord: pretty(now) })}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const c = parseTyped(text, shift);
          if (c === undefined) {
            setBad(true);
            input.current?.focus();
            return;
          }
          apply(c);
        }}
      >
        <input
          ref={input}
          className={`text chord-input${bad ? " bad" : ""}`}
          value={text}
          autoFocus
          spellCheck={false}
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => {
            setText(e.target.value);
            setBad(false);
          }}
          aria-label={t("Chord name")}
          aria-invalid={bad}
        />
        {bad && <span className="chords-hint bad">{t("Type a chord such as Am7, G/B, Bbmaj7 or N.C.")}</span>}
      </form>
      {chips.length > 1 && (
        <div className="name-chips chord-chips">
          {chips.map((c) => (
            <button key={toHarte(c)} className={`quiet${toHarte(c) === span.chord ? " picked" : ""}`} onClick={() => apply(c)}>
              {pretty(name(c))}
            </button>
          ))}
        </div>
      )}
      {canCut && (
        <label className="chord-from">
          <input type="checkbox" checked={fromHere} onChange={(e) => setFromHere(e.target.checked)} />
          {t("Change it only from the playhead on")}
        </label>
      )}
      <div className="panel-actions">
        <button
          className="quiet"
          onClick={() => {
            onSeek(span.start);
            onClose();
          }}
        >
          {t("Play from here")}
        </button>
        <button className="quiet danger" onClick={remove}>
          {index > 0 ? t("Remove (the chord before carries on)") : t("Remove")}
        </button>
      </div>
    </Popover>
  );
}
