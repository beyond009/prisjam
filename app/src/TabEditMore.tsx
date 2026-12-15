// The rest of the tab editor's controls, each a small panel off the toolbar: a bend drawn as a
// curve, tuplets, repeats and alternate endings, a bar's section name, the parts (rename, add a
// guitar or bass in a tuning, remove), and a new blank tab for the library.
import { ask } from "@tauri-apps/plugin-dialog";
import { useRef, useState, type ReactNode } from "react";
import { t } from "./i18n";
import { WHAMMY_DIP, type Beat, type Cursor, type Edit, type Grace, type GraceInto, type ScoreNote, type ScoreTrack, type Stroke, type Whammy } from "./score";
import { Popover } from "./ui";

/** A toolbar button with a panel under it. */
export function Panel({
  label,
  title,
  disabled,
  on,
  anchor,
  wide,
  children,
}: {
  label: ReactNode;
  title: string;
  disabled?: boolean;
  on?: boolean;
  anchor: string;
  wide?: boolean;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <span className={`tabedit-pop ${anchor}`}>
      <button
        className={`tabedit-key${wide ? " wide" : ""}${open || on ? " on" : ""}`}
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
        title={title}
        aria-label={title}
        aria-expanded={open}
      >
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

// ---------------------------------------------------------------- bends

type Point = { at: number; semitones: number };
// English text, translated where shown
const BENDS: [string, Point[] | null][] = [
  ["Half bend", [
    { at: 0, semitones: 0 },
    { at: 0.3, semitones: 1 },
    { at: 1, semitones: 1 },
  ]],
  ["Full bend", [
    { at: 0, semitones: 0 },
    { at: 0.3, semitones: 2 },
    { at: 1, semitones: 2 },
  ]],
  ["Bend and release", [
    { at: 0, semitones: 0 },
    { at: 0.25, semitones: 2 },
    { at: 0.6, semitones: 2 },
    { at: 1, semitones: 0 },
  ]],
  ["Pre-bend", [
    { at: 0, semitones: 2 },
    { at: 1, semitones: 2 },
  ]],
  ["Pre-bend and release", [
    { at: 0, semitones: 2 },
    { at: 0.5, semitones: 2 },
    { at: 1, semitones: 0 },
  ]],
  ["No bend", null],
];

const BW = 236;
const BH = 128;
const PAD = 14;
const px = (p: Point) => PAD + p.at * (BW - 2 * PAD);
const py = (p: Point) => BH - PAD - (p.semitones / 4) * (BH - 2 * PAD);
const snap = (v: number) => Math.round(v * 2) / 2;

/** The bend as a curve over the note's length, points dragged on a half-step grid. */
function BendCurve({ points, onChange, onDone }: { points: Point[]; onChange: (p: Point[]) => void; onDone: (p: Point[]) => void }) {
  const svg = useRef<SVGSVGElement>(null);
  const drag = useRef<number | null>(null);
  const live = useRef(points);
  live.current = points;
  const at = (e: { clientX: number; clientY: number }): Point => {
    const r = svg.current!.getBoundingClientRect();
    const x = ((e.clientX - r.left) / r.width) * BW;
    const y = ((e.clientY - r.top) / r.height) * BH;
    return {
      at: Math.round(Math.max(0, Math.min(1, (x - PAD) / (BW - 2 * PAD))) * 20) / 20,
      semitones: snap(Math.max(0, Math.min(4, ((BH - PAD - y) / (BH - 2 * PAD)) * 4))),
    };
  };
  const path = points.map((p, i) => `${i ? "L" : "M"}${px(p)} ${py(p)}`).join(" ");
  return (
    <svg
      ref={svg}
      className="bend-curve"
      viewBox={`0 0 ${BW} ${BH}`}
      width={BW}
      height={BH}
      onDoubleClick={(e) => {
        if ((e.target as Element).tagName === "circle") return;
        const p = at(e);
        const next = [...points, p].sort((a, b) => a.at - b.at);
        onChange(next);
        onDone(next);
      }}
      onPointerMove={(e) => {
        const i = drag.current;
        if (i === null) return;
        const p = at(e);
        const next = live.current.map((q, j) => (j === i ? { at: i === 0 ? 0 : i === live.current.length - 1 ? 1 : p.at, semitones: p.semitones } : q));
        onChange(next);
      }}
      onPointerUp={() => {
        if (drag.current !== null) onDone([...live.current].sort((a, b) => a.at - b.at));
        drag.current = null;
      }}
    >
      {[0.5, 1, 1.5, 2, 2.5, 3, 3.5, 4].map((s) => (
        <line key={s} className={Number.isInteger(s) ? "major" : ""} x1={PAD} x2={BW - PAD} y1={py({ at: 0, semitones: s })} y2={py({ at: 0, semitones: s })} />
      ))}
      <line className="axis" x1={PAD} x2={BW - PAD} y1={BH - PAD} y2={BH - PAD} />
      {[1, 2, 3, 4].map((s) => (
        <text key={s} x={2} y={py({ at: 0, semitones: s }) + 3}>
          {s === 1 ? "½" : s === 2 ? "1" : s === 3 ? "1½" : "2"}
        </text>
      ))}
      <path d={path} />
      {points.map((p, i) => (
        <circle
          key={i}
          cx={px(p)}
          cy={py(p)}
          r={6}
          onPointerDown={(e) => {
            e.currentTarget.ownerSVGElement?.setPointerCapture(e.pointerId);
            drag.current = i;
          }}
          onDoubleClick={() => {
            if (points.length <= 2 || i === 0 || i === points.length - 1) return;
            const next = points.filter((_, j) => j !== i);
            onChange(next);
            onDone(next);
          }}
        />
      ))}
    </svg>
  );
}

export function BendButton({ note, at, run }: { note: ScoreNote | undefined; at: Cursor | null; run: (e: Edit) => void }) {
  const [draft, setDraft] = useState<Point[] | null>(null);
  const points = draft ?? note?.bend?.points ?? BENDS[1][1]!;
  const send = (p: Point[] | null) => at && run({ op: "setBend", at, bend: p ? { points: p } : null });
  return (
    <Panel anchor="bend-anchor" label={t("Bend")} title={`${t("Bend")}: ${t("pick a shape or draw one")}`} disabled={!note} on={!!note?.bend}>
      {() => (
        <div className="tabedit-form bend-form">
          <span className="tabedit-form-title">{t("Bend")}</span>
          <div className="ts-common">
            {BENDS.map(([name, p]) => (
              <button
                type="button"
                key={name}
                onClick={() => {
                  setDraft(null);
                  send(p);
                }}
              >
                {t(name)}
              </button>
            ))}
          </div>
          <BendCurve points={points} onChange={setDraft} onDone={(p) => send(p)} />
          <span className="tabedit-note">{t("Drag the points; ½ is a half step. Double-click to add or remove a point.")}</span>
        </div>
      )}
    </Panel>
  );
}

// ---------------------------------------------------------------- grace notes

// English text, translated where shown
const INTO: [GraceInto, string][] = [
  ["none", "Struck again"],
  ["hammer", "Hammer-on / pull-off"],
  ["slide", "Slide"],
  ["bend", "Bend"],
];
const GRACE_VALUES: [number, string][] = [
  [16, "16th"],
  [32, "32nd"],
  [64, "64th"],
];

/** The grace note before a note: its fret, how it leads in, before or on the beat, how quick. */
export function GraceButton({ note, frets, at, run }: { note: ScoreNote | undefined; frets: number; at: Cursor | null; run: (e: Edit) => void }) {
  const g = note?.grace;
  const set = (p: Partial<Grace>) => {
    if (!at || !note) return;
    const fret = Math.max(0, Math.min(frets, p.fret ?? g?.fret ?? note.fret - 2));
    run({ op: "setGrace", at, grace: { value: 32, into: "none", ...g, ...p, fret } });
  };
  const near = note ? [-2, -1, 1, 2].map((d) => note.fret + d).filter((f) => f >= 0 && f <= frets) : [];
  return (
    <Panel anchor="grace-anchor" label={t("Grace")} title={t("Grace note: a quick note leading into this one")} disabled={!note} on={!!g}>
      {() => (
        <div className="tabedit-form">
          <span className="tabedit-form-title">{t("Grace note")}</span>
          <div className="tabedit-check">
            <span>{t("Fret")}</span>
            <div className="ts-common">
              {near.map((f) => (
                <button type="button" key={f} className={g?.fret === f && !g?.dead ? "on" : ""} onClick={() => set({ fret: f, dead: false })}>
                  {f}
                </button>
              ))}
              <button type="button" className={g?.dead ? "on" : ""} onClick={() => set({ dead: !g?.dead })} title={t("Dead note")}>
                x
              </button>
              <input
                className="grace-fret"
                type="number"
                min={0}
                max={frets}
                value={g?.fret ?? ""}
                placeholder={note ? String(Math.max(0, note.fret - 2)) : ""}
                aria-label={t("Grace note fret")}
                onChange={(e) => e.target.value !== "" && set({ fret: Number(e.target.value) })}
              />
            </div>
          </div>
          <label className="tabedit-check">
            <span>{t("Into the note")}</span>
            <select value={g?.into ?? "none"} onChange={(e) => set({ into: e.target.value as GraceInto })}>
              {INTO.map(([v, name]) => (
                <option key={v} value={v}>
                  {t(name)}
                </option>
              ))}
            </select>
          </label>
          <div className="tabedit-check">
            <span>{t("Length")}</span>
            <div className="ts-common">
              {GRACE_VALUES.map(([v, name]) => (
                <button type="button" key={v} className={(g?.value ?? 32) === v && g ? "on" : ""} onClick={() => set({ value: v })}>
                  {t(name)}
                </button>
              ))}
            </div>
          </div>
          <label className="tabedit-check">
            <input type="checkbox" checked={!!g?.onBeat} onChange={(e) => set({ onBeat: e.target.checked })} />
            {t("On the beat (takes the start of the note)")}
          </label>
          {g && (
            <div className="tabedit-form-row">
              <button type="button" className="quiet" onClick={() => at && run({ op: "setGrace", at, grace: null })}>
                {t("Remove")}
              </button>
            </div>
          )}
          {!g && <span className="tabedit-note">{t("Pick a fret to add one; it is played just before the beat.")}</span>}
        </div>
      )}
    </Panel>
  );
}

// ---------------------------------------------------------------- tuplets

/** How quickly a strum crosses the strings: the note value it takes. */
const STRUM_SPEEDS: [number, string][] = [
  [8, "Slow"],
  [16, "Medium"],
  [32, "Fast"],
];

/** The beat strummed down or up, and how quickly. */
export function StrumButton({ beat, at, run }: { beat: Beat | undefined; at: Cursor | null; run: (e: Edit) => void }) {
  const st = beat?.stroke;
  const can = !!beat?.notes?.length;
  const set = (stroke: Stroke | null) => at && run({ op: "setStroke", at, stroke });
  return (
    <Panel anchor="strum-anchor" label={st ? (st.up ? "↑ " : "↓ ") + t("Strum") : t("Strum")} title={`${t("Strum the chord down or up")}  (D U)`} disabled={!can} on={!!st}>
      {() => (
        <div className="tabedit-form">
          <span className="tabedit-form-title">{t("Strum")}</span>
          <div className="ts-common">
            <button type="button" className={st && !st.up ? "on" : ""} onClick={() => set({ up: false, value: st?.value ?? 16 })} title={t("From the lowest string up")}>
              ↓ {t("Down strum")}
            </button>
            <button type="button" className={st?.up ? "on" : ""} onClick={() => set({ up: true, value: st?.value ?? 16 })} title={t("From the highest string back")}>
              ↑ {t("Up strum")}
            </button>
          </div>
          <div className="tabedit-check">
            <span>{t("Speed")}</span>
            <div className="ts-common">
              {STRUM_SPEEDS.map(([v, name]) => (
                <button type="button" key={v} disabled={!st} className={st?.value === v ? "on" : ""} onClick={() => st && set({ ...st, value: v })}>
                  {t(name)}
                </button>
              ))}
            </div>
          </div>
          {st ? (
            <button type="button" className="quiet" onClick={() => set(null)}>
              {t("Strike all at once")}
            </button>
          ) : (
            <span className="tabedit-note">{t("Strummed notes are struck one string after another, not all at once.")}</span>
          )}
        </div>
      )}
    </Panel>
  );
}

// English text, translated where shown
const WHAMMIES: [string, Whammy][] = [
  ["Dip a half step", { points: [{ at: 0, semitones: 0 }, { at: 0.5, semitones: -1 }, { at: 1, semitones: 0 }] }],
  ["Dip a whole step", WHAMMY_DIP],
  ["Dive", { points: [{ at: 0, semitones: 0 }, { at: 1, semitones: -5 }] }],
  ["Dive and return", { points: [{ at: 0, semitones: 0 }, { at: 0.5, semitones: -5 }, { at: 1, semitones: 0 }] }],
  ["Pre-dive and release", { points: [{ at: 0, semitones: -2 }, { at: 1, semitones: 0 }] }],
  ["Pull up", { points: [{ at: 0, semitones: 0 }, { at: 0.5, semitones: 1 }, { at: 1, semitones: 1 }] }],
];
const sameCurve = (a: Whammy | undefined, b: Whammy) =>
  !!a && a.points.length === b.points.length && a.points.every((p, i) => Math.abs(p.at - b.points[i].at) < 0.01 && Math.abs(p.semitones - b.points[i].semitones) < 0.01);

/** The whammy bar over the beat: a dip, a dive, a pull up, or none. */
export function WhammyButton({ beat, at, run }: { beat: Beat | undefined; at: Cursor | null; run: (e: Edit) => void }) {
  const w = beat?.whammy;
  const can = !!beat?.notes?.length;
  const set = (whammy: Whammy | null) => at && run({ op: "setWhammy", at, whammy });
  return (
    <Panel anchor="whammy-anchor" label={t("Whammy")} title={`${t("Whammy bar")}  (W)`} disabled={!can} on={!!w}>
      {() => (
        <div className="tabedit-form">
          <span className="tabedit-form-title">{t("Whammy bar")}</span>
          <div className="ts-common whammy-list">
            {WHAMMIES.map(([name, p]) => (
              <button type="button" key={name} className={sameCurve(w, p) ? "on" : ""} onClick={() => set(p)}>
                {t(name)}
              </button>
            ))}
          </div>
          {w ? (
            <button type="button" className="quiet" onClick={() => set(null)}>
              {t("No whammy bar")}
            </button>
          ) : (
            <span className="tabedit-note">{t("The bar moves every note of the beat together, held notes too.")}</span>
          )}
        </div>
      )}
    </Panel>
  );
}

export function TupletButton({ beat, at, run }: { beat: Beat | undefined; at: Cursor | null; run: (e: Edit) => void }) {
  const tup = beat?.dur.tuplet;
  return (
    <Panel anchor="tuplet-anchor" label={tup ? String(tup[0]) : "3"} title={`${t("Tuplet")}  (/)`} disabled={!beat} on={!!tup}>
      {(close) => (
        <div className="tabedit-form">
          <span className="tabedit-form-title">{t("Split the beat into a tuplet")}</span>
          <div className="ts-common">
            {[3, 5, 6, 7, 9, 10, 11, 12, 13].map((n) => (
              <button
                type="button"
                key={n}
                disabled={!!tup || !!beat?.dur.dots}
                onClick={() => {
                  if (at) run({ op: "tuplet", at, n });
                  close();
                }}
              >
                {n}
              </button>
            ))}
          </div>
          {tup && beat && (
            <button
              type="button"
              className="quiet"
              onClick={() => {
                if (at) run({ op: "untuplet", at });
                close();
              }}
            >
              {t("Make it a plain note again")}
            </button>
          )}
          {!!beat?.dur.dots && <span className="tabedit-note">{t("A dotted note can't be split; take the dot off first.")}</span>}
        </div>
      )}
    </Panel>
  );
}

// ---------------------------------------------------------------- repeats and sections

type BarState = { repeatOpen?: boolean; repeatClose?: number; alternate?: number; section?: string };

export function RepeatButton({ bar, state, run }: { bar: number; state: BarState | undefined; run: (e: Edit) => void }) {
  const open = !!state?.repeatOpen;
  const close = state?.repeatClose ?? 0;
  const alt = state?.alternate ?? 0;
  const set = (p: { open?: boolean; close?: number; alternate?: number }) =>
    run({ op: "setRepeat", bar, open: p.open ?? open, close: p.close ?? close, alternate: p.alternate ?? alt });
  return (
    <Panel anchor="repeat-anchor" wide label={<>‖: {t("Repeat")}</>} title={t("Repeats at bar {n}", { n: bar + 1 })} disabled={!state} on={open || close > 0 || alt > 0}>
      {() => (
        <div className="tabedit-form">
          <span className="tabedit-form-title">{t("Repeats at bar {n}", { n: bar + 1 })}</span>
          <label className="tabedit-check">
            <input type="checkbox" checked={open} onChange={(e) => set({ open: e.target.checked })} />
            {t("A repeat starts here")}
          </label>
          <label className="tabedit-check">
            <span>{t("A repeat ends here")}</span>
            <select value={close} onChange={(e) => set({ close: Number(e.target.value) })}>
              <option value={0}>{t("No")}</option>
              {[2, 3, 4, 5, 6, 7, 8].map((n) => (
                <option key={n} value={n}>
                  {t("Played {n} times", { n })}
                </option>
              ))}
            </select>
          </label>
          <div className="tabedit-check">
            <span>{t("Ending")}</span>
            {[1, 2, 3, 4].map((n) => {
              const bit = 1 << (n - 1);
              return (
                <label key={n} className="tabedit-pass">
                  <input type="checkbox" checked={(alt & bit) !== 0} onChange={(e) => set({ alternate: e.target.checked ? alt | bit : alt & ~bit })} />
                  {n}.
                </label>
              );
            })}
          </div>
          <span className="tabedit-note">{t("An ending is the bars played only on the passes ticked.")}</span>
        </div>
      )}
    </Panel>
  );
}

const SECTION_NAMES = ["Intro", "Verse", "Pre-Chorus", "Chorus", "Bridge", "Solo", "Interlude", "Outro"];

export function SectionButton({ bar, state, run }: { bar: number; state: BarState | undefined; run: (e: Edit) => void }) {
  const [name, setName] = useState(state?.section ?? "");
  return (
    <Panel anchor="section-anchor" wide label={state?.section ? `§ ${state.section}` : `§ ${t("Section")}`} title={t("Section from bar {n}", { n: bar + 1 })} disabled={!state} on={!!state?.section}>
      {(close) => (
        <form
          className="tabedit-form"
          onSubmit={(e) => {
            e.preventDefault();
            run({ op: "setSection", bar, name: name.trim() || null });
            close();
          }}
        >
          <span className="tabedit-form-title">{t("Section from bar {n}", { n: bar + 1 })}</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Name, e.g. Verse")} aria-label={t("Section name")} autoFocus />
          <div className="ts-common">
            {SECTION_NAMES.map((n) => (
              <button type="button" key={n} className={n === name ? "on" : ""} onClick={() => setName(n)}>
                {n}
              </button>
            ))}
          </div>
          <div className="tabedit-form-row">
            {state?.section && (
              <button
                type="button"
                className="quiet"
                onClick={() => {
                  run({ op: "setSection", bar, name: null });
                  close();
                }}
              >
                {t("Remove")}
              </button>
            )}
            <button className="primary" type="submit">
              {t("Apply")}
            </button>
          </div>
        </form>
      )}
    </Panel>
  );
}

// ---------------------------------------------------------------- parts

// open-string MIDI pitches, highest first
export const TUNINGS: { id: string; name: string; bass: boolean; strings: number[] }[] = [
  { id: "std", name: "Guitar, standard (EADGBE)", bass: false, strings: [64, 59, 55, 50, 45, 40] },
  { id: "dropd", name: "Guitar, drop D (DADGBE)", bass: false, strings: [64, 59, 55, 50, 45, 38] },
  { id: "eb", name: "Guitar, half step down (E♭)", bass: false, strings: [63, 58, 54, 49, 44, 39] },
  { id: "seven", name: "Guitar, 7 strings (BEADGBE)", bass: false, strings: [64, 59, 55, 50, 45, 40, 35] },
  { id: "bass4", name: "Bass, 4 strings (EADG)", bass: true, strings: [43, 38, 33, 28] },
  { id: "bass5", name: "Bass, 5 strings (BEADG)", bass: true, strings: [43, 38, 33, 28, 23] },
];

export function PartsButton({ tracks, track, run }: { tracks: ScoreTrack[]; track: number; run: (e: Edit) => void }) {
  const tr = tracks[track];
  const [name, setName] = useState(tr?.name ?? "");
  const [tuning, setTuning] = useState("std");
  const [newName, setNewName] = useState("");
  return (
    <Panel anchor="parts-anchor" wide label={t("Manage…")} title={t("Rename, add or remove parts")}>
      {(close) => (
        <div className="tabedit-form parts-form">
          {tr && (
            <form
              className="tabedit-form-row grow"
              onSubmit={(e) => {
                e.preventDefault();
                if (name.trim()) run({ op: "renameTrack", track, name: name.trim() });
              }}
            >
              <input value={name} onChange={(e) => setName(e.target.value)} aria-label={t("Name of this part")} />
              <button type="submit" disabled={!name.trim() || name.trim() === tr.name}>
                {t("Rename")}
              </button>
            </form>
          )}
          <span className="tabedit-form-title">{t("Add a part")}</span>
          <select value={tuning} onChange={(e) => setTuning(e.target.value)} aria-label={t("Instrument and tuning")}>
            {TUNINGS.map((x) => (
              <option key={x.id} value={x.id}>
                {t(x.name)}
              </option>
            ))}
          </select>
          <form
            className="tabedit-form-row grow"
            onSubmit={(e) => {
              e.preventDefault();
              const tu = TUNINGS.find((x) => x.id === tuning)!;
              run({ op: "addTrack", name: newName.trim() || (tu.bass ? t("Bass") : t("Guitar")), instrument: tu.bass ? "bass" : "guitar", strings: tu.strings });
              setNewName("");
              close();
            }}
          >
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={t("Name (optional)")} aria-label={t("Name of the new part")} />
            <button className="primary" type="submit">
              {t("Add")}
            </button>
          </form>
          {tr && (
            <button
              className="quiet danger-text"
              disabled={tracks.length <= 1}
              onClick={async () => {
                const sure = await ask(t("{name} and all its notes are taken out of the tab. Undo brings it back.", { name: tr.name || t("This part") }), {
                  title: t("Remove this part?"),
                  kind: "warning",
                  okLabel: t("Remove"),
                  cancelLabel: t("Cancel"),
                });
                if (sure) {
                  run({ op: "removeTrack", track });
                  close();
                }
              }}
            >
              {t("Remove “{name}”", { name: tr.name || t("This part") })}
            </button>
          )}
        </div>
      )}
    </Panel>
  );
}

// ---------------------------------------------------------------- a new tab

export type NewTab = { title: string; artist: string; bass: boolean; tempo: number; num: number; den: number; bars: number };

export function NewTabForm({ onCreate, onCancel }: { onCreate: (n: NewTab) => void; onCancel: () => void }) {
  const [n, setN] = useState<NewTab>({ title: "", artist: "", bass: false, tempo: 120, num: 4, den: 4, bars: 16 });
  const set = (p: Partial<NewTab>) => setN((x) => ({ ...x, ...p }));
  return (
    <form
      className="tabedit-form newtab-form"
      onSubmit={(e) => {
        e.preventDefault();
        onCreate(n);
      }}
    >
      <span className="tabedit-form-title">{t("A new blank tab")}</span>
      <label>
        <span>{t("Title")}</span>
        <input value={n.title} onChange={(e) => set({ title: e.target.value })} placeholder={t("Untitled")} autoFocus />
      </label>
      <label>
        <span>{t("Artist")}</span>
        <input value={n.artist} onChange={(e) => set({ artist: e.target.value })} />
      </label>
      <div className="seg" role="radiogroup" aria-label={t("Instrument")}>
        {[false, true].map((b) => (
          <button type="button" key={String(b)} role="radio" aria-checked={n.bass === b} className={n.bass === b ? "on" : ""} onClick={() => set({ bass: b })}>
            {b ? t("Bass") : t("Guitar")}
          </button>
        ))}
      </div>
      <div className="newtab-row">
        <label>
          <span>BPM</span>
          <input type="number" min={20} max={400} value={n.tempo} onChange={(e) => set({ tempo: Math.max(20, Math.min(400, Number(e.target.value) || 120)) })} />
        </label>
        <label>
          <span>{t("Time signature")}</span>
          <select value={`${n.num}/${n.den}`} onChange={(e) => set({ num: Number(e.target.value.split("/")[0]), den: Number(e.target.value.split("/")[1]) })}>
            {["4/4", "3/4", "2/4", "6/8", "12/8", "5/4", "7/8"].map((s) => (
              <option key={s}>{s}</option>
            ))}
          </select>
        </label>
        <label>
          <span>{t("Bars")}</span>
          <input type="number" min={1} max={999} value={n.bars} onChange={(e) => set({ bars: Math.max(1, Math.min(999, Number(e.target.value) || 16)) })} />
        </label>
      </div>
      <div className="tabedit-form-row">
        <button type="button" className="quiet" onClick={onCancel}>
          {t("Cancel")}
        </button>
        <button className="primary" type="submit">
          {t("Create and edit")}
        </button>
      </div>
    </form>
  );
}
