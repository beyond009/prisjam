// The rig: a part's modelled sound drawn as the gear it models, the way players know it. The
// guitar's control plate (pickup selector, how hard it's picked), the pedals before the amp, the
// amp head (its voicing, gain, a three-band tone stack, presence and master, a pilot lamp glowing
// with the gain), the cabinet (speakers behind the grille, a microphone slid between the cone's
// centre and its edge), the pedals in the amp's effects loop, and the room. Pedals are added from
// a menu, switched on and off by their footswitch, dragged to reorder (across the amp too) and
// taken off. It opens as a drawer over the score with the part still playing.
import { useEffect, useRef, useState, type CSSProperties, type PointerEvent as RPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { AmpVoicing, Division, EffectType, Pedal, Rig, RigAmp, RigCab, Tone, ToneModel } from "./api";
import { t } from "./i18n";
import { licenseName, openTone3000, toneName, toneSource, TonePicker, useTone } from "./Tones";
import { CloseIcon, PlusIcon } from "./ui";

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** A rotary knob: drag up or down (Shift for fine), scroll, or use the arrow keys; double-click
 * puts it back where the preset had it. */
export function Knob({
  label,
  value,
  min = 0,
  max = 1,
  home,
  size = 58,
  display,
  onChange,
}: {
  label: string;
  value: number;
  min?: number;
  max?: number;
  /** The preset's value, for double-click. */
  home?: number;
  size?: number;
  /** What the readout shows, in place of the 0–10 scale. */
  display?: string;
  onChange: (v: number) => void;
}) {
  const drag = useRef<{ y: number; v: number } | null>(null);
  const [active, setActive] = useState(false);
  const span = max - min;
  const frac = (value - min) / span;
  const angle = -135 + frac * 270;
  const bipolar = min < 0;
  // shown as on the gear: 0–10, or −5…+5 for a centred control
  const shown = display ?? (bipolar ? (max > 1 ? `${value > 0 ? "+" : ""}${value.toFixed(1)} dB` : ((value / max) * 5).toFixed(1)) : (frac * 10).toFixed(1));
  const set = (v: number) => onChange(Math.round(clamp(v, min, max) * 1000) / 1000);
  const down = (e: RPointerEvent<HTMLDivElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { y: e.clientY, v: value };
    setActive(true);
  };
  const move = (e: RPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    set(d.v + ((d.y - e.clientY) / (e.shiftKey ? 600 : 160)) * span);
  };
  const up = () => {
    drag.current = null;
    setActive(false);
  };
  const ticks = Array.from({ length: 11 }, (_, i) => -135 + i * 27);
  return (
    <div className={`knob${active ? " active" : ""}`} style={{ ["--size" as string]: `${size}px` }}>
      <div
        className="knob-body"
        role="slider"
        tabIndex={0}
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={shown}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
        onDoubleClick={() => home !== undefined && set(home)}
        onWheel={(e) => set(value - Math.sign(e.deltaY) * span * 0.02)}
        onKeyDown={(e) => {
          const step = e.key === "PageUp" || e.key === "PageDown" ? 0.1 : 0.02;
          if (e.key === "ArrowUp" || e.key === "ArrowRight" || e.key === "PageUp") set(value + span * step);
          else if (e.key === "ArrowDown" || e.key === "ArrowLeft" || e.key === "PageDown") set(value - span * step);
          else if (e.key === "Home") set(min);
          else if (e.key === "End") set(max);
          else return;
          e.preventDefault();
        }}
      >
        <svg viewBox="0 0 100 100" aria-hidden="true">
          {ticks.map((a, i) => (
            <line
              key={i}
              className={`tick${bipolar && i === 5 ? " centre" : ""}`}
              x1="50"
              y1="3"
              x2="50"
              y2={i % 5 === 0 ? 11 : 8}
              transform={`rotate(${a} 50 50)`}
            />
          ))}
          <circle className="skirt" cx="50" cy="50" r="35" />
          <circle className="cap" cx="50" cy="50" r="27" />
          <g transform={`rotate(${angle} 50 50)`}>
            <line className="pointer" x1="50" y1="50" x2="50" y2="19" />
          </g>
        </svg>
        <output className="knob-value">{shown}</output>
      </div>
      <span className="knob-label">{label}</span>
    </div>
  );
}

/** The guitar's three-way pickup selector, a lever thrown between neck, middle and bridge. */
function PickupSwitch({ value, onChange }: { value: ToneModel["pickup"]; onChange: (p: ToneModel["pickup"]) => void }) {
  const opts: [ToneModel["pickup"], string][] = [
    ["neck", t("At the neck")],
    ["middle", t("In the middle")],
    ["bridge", t("At the bridge")],
  ];
  const i = opts.findIndex(([v]) => v === value);
  return (
    <div className="pickup-switch" role="radiogroup" aria-label={t("Pickup position")}>
      <svg viewBox="0 0 80 64" aria-hidden="true">
        <rect className="slot" x="22" y="40" width="36" height="8" rx="4" />
        <g style={{ transform: `rotate(${(i - 1) * 32}deg)`, transformOrigin: "40px 46px" }} className="lever">
          <line x1="40" y1="46" x2="40" y2="12" />
          <circle cx="40" cy="12" r="6.5" />
        </g>
        <circle className="hub" cx="40" cy="46" r="5" />
      </svg>
      <div className="pickup-labels">
        {opts.map(([v, name]) => (
          <button key={v} role="radio" aria-checked={v === value} className={v === value ? "on" : ""} onClick={() => onChange(v)}>
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}


/** The cabinet: speakers behind the grille, and the microphone, slid between centre and edge. */
/** The switch under the amp and the cabinet: Prisjam's own, a borrowed one, none. */
function Source<T extends string>({ value, options, label, onChange }: { value: T; options: [T, string][]; label: string; onChange: (v: T) => void }) {
  return (
    <div className="rig-source" role="radiogroup" aria-label={label}>
      {options.map(([v, name]) => (
        <button key={v} role="radio" aria-checked={value === v} className={value === v ? "on" : ""} onClick={() => onChange(v)}>
          {name}
        </button>
      ))}
    </div>
  );
}

/** A borrowed amp or cabinet: its name, where it came from, its licence. */
function Borrowed({ id, kind, empty }: { id: string; kind: "amp" | "ir"; empty: string }) {
  const tone = useTone(id);
  if (!tone) return <span className="borrowed-name missing">{empty}</span>;
  return (
    <>
      <span className="borrowed-name" title={toneName(tone)}>
        {toneName(tone)}
      </span>
      <span className="borrowed-from">
        {tone.from?.url ? (
          <button className="link" onClick={() => openTone3000(tone.from!.url!)} title={t("Open on TONE3000")}>
            {toneSource(tone)}
          </button>
        ) : (
          toneSource(tone)
        )}
        {tone.from?.license ? <small>{licenseName(tone.from.license)}</small> : null}
      </span>
      {kind === "amp" && tone.includesCab && <span className="borrowed-note">{t("Cabinet included")}</span>}
    </>
  );
}

const BUILTIN_CAB = (bass: boolean): RigCab => ({ type: "builtin", cabinet: bass ? "bass4x10" : "closed4x12", mic: 0.4 });

function Cabinet({ cab, bass, home, onChange }: { cab: RigCab; bass: boolean; home?: RigCab; onChange: (c: RigCab) => void }) {
  const cone = useRef<HTMLDivElement>(null);
  const drag = useRef(false);
  const last = useRef<RigCab | null>(null);
  const [picking, setPicking] = useState(false);
  const pickBtn = useRef<HTMLButtonElement>(null);
  const anchor = useRef<HTMLSpanElement>(null);
  if (cab.type === "builtin") last.current = cab;
  const source = (
    <span ref={anchor}>
    <Source
      label={t("Cabinet")}
      value={cab.type}
      options={[
        ["builtin", "Prisjam"],
        ["ir", "IR"],
        ["none", t("None")],
      ]}
      onChange={(v) => {
        if (v === "builtin") onChange(last.current ?? (home?.type === "builtin" ? home : BUILTIN_CAB(bass)));
        else if (v === "none") onChange({ type: "none" });
        else setPicking(true);
      }}
    />
    </span>
  );
  const picker = picking && (
    <TonePicker
      kind="ir"
      current={cab.type === "ir" ? cab.id : undefined}
      opener={pickBtn.current ?? anchor.current}
      onPick={(tone: Tone) => {
        setPicking(false);
        onChange({ type: "ir", id: tone.id });
      }}
      onClose={() => setPicking(false)}
    />
  );
  if (cab.type !== "builtin")
    return (
      <div className="rig-unit rig-cab">
        <div className={`cab-box empty${cab.type === "ir" ? " borrowed" : ""}`}>
          {cab.type === "ir" ? (
            <>
              <span className="borrowed-badge">IR</span>
              <Borrowed id={cab.id} kind="ir" empty={t("Impulse response")} />
            </>
          ) : (
            <span>{t("No cabinet")}</span>
          )}
          <button ref={pickBtn} className="borrowed-change" onClick={() => setPicking((p) => !p)} aria-expanded={picking}>
            {cab.type === "ir" ? t("Change…") : t("Choose an IR…")}
          </button>
        </div>
        {source}
        {picker}
      </div>
    );
  const set = (p: Partial<{ cabinet: ToneModel["cabinet"]; mic: number }>) => onChange({ ...cab, ...p });
  const four = cab.cabinet !== "combo1x12";
  const place = (x: number) => {
    const r = cone.current?.getBoundingClientRect();
    if (!r) return;
    set({ mic: Math.round(clamp((x - (r.left + r.width / 2)) / (r.width / 2), 0, 1) * 100) / 100 });
  };
  const where = cab.mic < 0.33 ? t("Centre") : cab.mic > 0.66 ? t("Edge") : t("Between");
  const options: [ToneModel["cabinet"], string][] = bass
    ? [
        ["bass4x10", t("4×10 bass")],
        ["closed4x12", t("4×12 closed")],
      ]
    : [
        ["combo1x12", t("1×12 open")],
        ["closed4x12", t("4×12 closed")],
      ];
  return (
    <div className="rig-unit rig-cab">
      <div className={`cab-box${four ? " four" : ""}${cab.cabinet === "bass4x10" ? " ten" : ""}`}>
        <div className="cab-grille">
          {(four ? [0, 1, 2, 3] : [0]).map((k) => (
            <div key={k} className="speaker" ref={k === (four ? 1 : 0) ? cone : undefined}>
              <span className="dust-cap" />
            </div>
          ))}
        </div>
        <div
          className="mic"
          style={{ ["--mic" as string]: cab.mic } as CSSProperties}
          role="slider"
          tabIndex={0}
          aria-label={t("Microphone")}
          aria-valuemin={0}
          aria-valuemax={1}
          aria-valuenow={cab.mic}
          aria-valuetext={where}
          title={t("Drag the microphone between the speaker's centre and its edge")}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = true;
          }}
          onPointerMove={(e) => drag.current && place(e.clientX)}
          onPointerUp={() => (drag.current = false)}
          onKeyDown={(e) => {
            if (e.key === "ArrowRight") set({ mic: clamp(cab.mic + 0.05, 0, 1) });
            else if (e.key === "ArrowLeft") set({ mic: clamp(cab.mic - 0.05, 0, 1) });
            else return;
            e.preventDefault();
          }}
        >
          <span className="mic-head" />
          <span className="mic-body" />
        </div>
      </div>
      <div className="cab-switch" role="radiogroup" aria-label={t("Speakers")}>
        {options.map(([v, name]) => (
          <button key={v} role="radio" aria-checked={cab.cabinet === v} className={cab.cabinet === v ? "on" : ""} onClick={() => set({ cabinet: v })}>
            {name}
          </button>
        ))}
      </div>
      <span className="unit-caption">
        {t("Microphone")}: {where}
      </span>
      {source}
      {picker}
    </div>
  );
}

/* ---------------------------------------------------------------- pedals */

type KnobSpec = { key: string; label: string; min?: number; max?: number };
type EffectSpec = {
  name: string;
  /** The enclosure's paint. */
  paint: string;
  /** Light silkscreen on a dark enclosure, dark on a light one. */
  light?: boolean;
  knobs: KnobSpec[];
  /** A new one's settings. */
  init: Record<string, unknown>;
  /** Where a new one goes: drives and filters before the amp, time effects in its loop. */
  after?: boolean;
};

// English text, translated where shown
export const EFFECTS: Record<EffectType, EffectSpec> = {
  compressor: { name: "Compressor", paint: "#2f5f80", knobs: [k("sustain", "Sustain"), k("level", "Level")], init: { sustain: 0.5, level: 0.5 } },
  gate: { name: "Noise gate", paint: "#3a3a3c", knobs: [k("threshold", "Threshold")], init: { threshold: 0.4 } },
  boost: { name: "Boost", paint: "#d9d2bf", light: true, knobs: [k("gain", "Gain"), k("tone", "Tone")], init: { gain: 0.4, tone: 0.5 } },
  overdrive: { name: "Overdrive", paint: "#4b7a47", knobs: [k("drive", "Drive"), k("tone", "Tone"), k("level", "Level")], init: { drive: 0.5, tone: 0.5, level: 0.55 } },
  distortion: { name: "Distortion", paint: "#c2652a", knobs: [k("drive", "Drive"), k("tone", "Tone"), k("level", "Level")], init: { drive: 0.6, tone: 0.5, level: 0.5 } },
  fuzz: { name: "Fuzz", paint: "#7e3434", knobs: [k("fuzz", "Fuzz"), k("tone", "Tone"), k("level", "Level")], init: { fuzz: 0.7, tone: 0.5, level: 0.5 } },
  wah: { name: "Wah", paint: "#242424", knobs: [k("position", "Pedal")], init: { position: 0.5 } },
  eq: {
    name: "EQ",
    paint: "#b9bec4",
    light: true,
    knobs: [k("bass", "Low", -12, 12), k("mid", "Mid", -12, 12), k("treble", "High", -12, 12)],
    init: { bass: 0, mid: 0, treble: 0 },
  },
  chorus: { name: "Chorus pedal", paint: "#4f86a3", knobs: [k("rate", "Rate"), k("depth", "Depth"), k("mix", "Blend")], init: { rate: 0.3, depth: 0.5, mix: 0.5 }, after: true },
  flanger: {
    name: "Flanger",
    paint: "#5f4f86",
    knobs: [k("rate", "Rate"), k("depth", "Depth"), k("feedback", "Feedback", -1, 1), k("mix", "Blend")],
    init: { rate: 0.25, depth: 0.6, feedback: 0.4, mix: 0.5 },
    after: true,
  },
  phaser: { name: "Phaser", paint: "#c4842a", knobs: [k("rate", "Rate"), k("depth", "Depth"), k("feedback", "Feedback")], init: { rate: 0.3, depth: 0.6, feedback: 0.4 }, after: true },
  tremolo: { name: "Tremolo", paint: "#6e6048", knobs: [k("rate", "Rate"), k("depth", "Depth")], init: { rate: 0.4, depth: 0.5 }, after: true },
  delay: {
    name: "Delay",
    paint: "#2f5e54",
    knobs: [k("timeMs", "Time", 10, 2000), k("feedback", "Repeats"), k("mix", "Blend")],
    init: { timeMs: 360, sync: null, feedback: 0.3, mix: 0.25 },
    after: true,
  },
  reverb: { name: "Reverb", paint: "#4d5384", knobs: [k("size", "Size"), k("decay", "Decay"), k("mix", "Blend")], init: { size: 0.5, decay: 0.5, mix: 0.3 }, after: true },
};
function k(key: string, label: string, min?: number, max?: number): KnobSpec {
  return { key, label, min, max };
}

const GROUPS: [string, EffectType[]][] = [
  ["Dynamics", ["compressor", "gate", "boost"]],
  ["Drive", ["overdrive", "distortion", "fuzz"]],
  ["Filter", ["wah", "eq"]],
  ["Modulation", ["chorus", "flanger", "phaser", "tremolo"]],
  ["Ambience", ["delay", "reverb"]],
];

const DIVISIONS: [Division, string][] = [
  ["quarter", "♩"],
  ["dottedEighth", "♪."],
  ["eighth", "♪"],
  ["eighthTriplet", "♪³"],
  ["sixteenth", "♬"],
];

/** The delay's time knob turns on a curve, fine at short times: 10 ms .. 2 s. */
const msToKnob = (ms: number) => Math.log(ms / 10) / Math.log(200);
const knobToMs = (v: number) => Math.round(10 * Math.pow(200, v));

/** One pedal: its paint, its knobs, a status LED and a footswitch. */
function PedalBox({
  pedal,
  onChange,
  onRemove,
  dragProps,
}: {
  pedal: Pedal;
  onChange: (p: Pedal) => void;
  onRemove: () => void;
  dragProps: { onPointerDown: (e: RPointerEvent<HTMLDivElement>) => void; lifted: { dx: number; dy: number } | null };
}) {
  const spec = EFFECTS[pedal.type];
  const num = (key: string) => Number(pedal[key] ?? 0);
  const big = spec.knobs.length >= 4;
  return (
    <div className="rig-unit rig-pedal-unit">
      <div
        className={`pedal${pedal.on ? " on" : ""}${spec.light ? " light" : ""}${big ? " wide" : ""}${dragProps.lifted ? " lifted" : ""}`}
        style={
          {
            ["--paint" as string]: spec.paint,
            ...(dragProps.lifted ? { ["--dx" as string]: `${dragProps.lifted.dx}px`, ["--dy" as string]: `${dragProps.lifted.dy}px` } : {}),
          } as CSSProperties
        }
        onPointerDown={dragProps.onPointerDown}
        title={t("Drag to move it along the chain")}
      >
        <button className="pedal-remove" onClick={onRemove} aria-label={t("Take off {name}", { name: t(spec.name) })} title={t("Take it off the board")}>
          ×
        </button>
        <div className="pedal-knobs">
          {spec.knobs.map((kn) =>
            kn.key === "timeMs" ? (
              pedal.sync ? (
                <div key="sync" className="knob sync-pick">
                  <select
                    value={String(pedal.sync)}
                    onChange={(e) => onChange({ ...pedal, sync: e.target.value || null })}
                    aria-label={t("Time")}
                  >
                    {DIVISIONS.map(([d, mark]) => (
                      <option key={d} value={d}>
                        {mark}
                      </option>
                    ))}
                  </select>
                  <span className="knob-label">{t("Time")}</span>
                </div>
              ) : (
                <Knob
                  key={kn.key}
                  label={t(kn.label)}
                  value={msToKnob(num("timeMs"))}
                  size={40}
                  display={`${num("timeMs")} ms`}
                  onChange={(v) => onChange({ ...pedal, timeMs: knobToMs(v) })}
                />
              )
            ) : (
              <Knob
                key={kn.key}
                label={t(kn.label)}
                value={num(kn.key)}
                min={kn.min ?? 0}
                max={kn.max ?? 1}
                home={kn.min !== undefined && kn.min < 0 ? 0 : undefined}
                size={40}
                onChange={(v) => onChange({ ...pedal, [kn.key]: v })}
              />
            ),
          )}
        </div>
        {pedal.type === "delay" && (
          <button className={`pedal-tap${pedal.sync ? " on" : ""}`} onClick={() => onChange({ ...pedal, sync: pedal.sync ? null : "eighth" })} title={t("Follow the tempo")}>
            {t("Tempo")}
          </button>
        )}
        <span className="pedal-led" aria-hidden="true" />
        <span className="pedal-name">{t(spec.name)}</span>
        <button
          className="footswitch"
          role="switch"
          aria-checked={pedal.on}
          aria-label={t("{name} on", { name: t(spec.name) })}
          onClick={() => onChange({ ...pedal, on: !pedal.on })}
        />
      </div>
    </div>
  );
}

/** "+": a menu of pedals to put on the board. */
function AddPedal({ onAdd }: { onAdd: (type: EffectType) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const down = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", down);
    return () => window.removeEventListener("pointerdown", down);
  }, [open]);
  return (
    <div className="add-pedal" ref={ref}>
      <button className="add-pedal-btn" onClick={() => setOpen((o) => !o)} aria-expanded={open} aria-label={t("Add a pedal")} title={t("Add a pedal")}>
        <PlusIcon />
      </button>
      {open && (
        <div className="add-pedal-menu" role="menu">
          {GROUPS.map(([g, types]) => (
            <div key={g} className="add-pedal-group">
              <span>{t(g)}</span>
              {types.map((ty) => (
                <button
                  key={ty}
                  role="menuitem"
                  style={{ ["--paint" as string]: EFFECTS[ty].paint } as CSSProperties}
                  onClick={() => {
                    onAdd(ty);
                    setOpen(false);
                  }}
                >
                  <i />
                  {t(EFFECTS[ty].name)}
                </button>
              ))}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/* ---------------------------------------------------------------- amp */

const VOICINGS: [AmpVoicing, string][] = [
  ["clean", "Clean"],
  ["crunch", "Crunch"],
  ["highGain", "High gain"],
  ["bass", "Bass amp"],
];

const BUILTIN_AMP = (bass: boolean): RigAmp => ({
  type: "builtin",
  voicing: bass ? "bass" : "crunch",
  gain: 0.5,
  bass: 0.5,
  mid: 0.5,
  treble: 0.5,
  presence: 0.5,
  master: 0.5,
});

function AmpHead({
  amp,
  home,
  bass,
  onChange,
  onCapture,
}: {
  amp: RigAmp;
  home?: RigAmp;
  bass: boolean;
  onChange: (a: RigAmp) => void;
  /** A capture was chosen (the rig may drop its cabinet: the capture can have one). */
  onCapture: (tone: Tone) => void;
}) {
  const last = useRef<RigAmp | null>(null);
  const [picking, setPicking] = useState(false);
  const pickBtn = useRef<HTMLButtonElement>(null);
  const anchor = useRef<HTMLSpanElement>(null);
  if (amp.type === "builtin") last.current = amp;
  const source = (
    <span ref={anchor}>
      <Source
        label={t("Amp")}
        value={amp.type}
        options={[
          ["builtin", "Prisjam"],
          ["external", t("NAM capture")],
          ["none", t("None")],
        ]}
        onChange={(v) => {
          if (v === "builtin") onChange(last.current ?? (home?.type === "builtin" ? home : BUILTIN_AMP(bass)));
          else if (v === "none") onChange({ type: "none" });
          else setPicking(true);
        }}
      />
    </span>
  );
  const picker = picking && (
    <TonePicker
      kind="amp"
      current={amp.type === "external" ? amp.id : undefined}
      opener={pickBtn.current ?? anchor.current}
      onPick={(tone) => {
        setPicking(false);
        onCapture(tone);
      }}
      onClose={() => setPicking(false)}
    />
  );
  if (amp.type === "external")
    return (
      <div className="rig-unit rig-amp">
        <div className="amp-head capture">
          <div className="capture-panel">
            <span className="borrowed-badge">NAM</span>
            <div className="capture-text">
              <Borrowed id={amp.id} kind="amp" empty={t("This capture is no longer in your tones")} />
            </div>
            <span className="lamp" style={{ ["--glow" as string]: 0.35 + amp.input * 0.65 } as CSSProperties} aria-hidden="true" />
            <div className="capture-controls">
              <Knob label={t("Input")} value={amp.input} home={0.5} size={56} onChange={(input) => onChange({ ...amp, input })} />
              <button ref={pickBtn} className="borrowed-change" onClick={() => setPicking((p) => !p)} aria-expanded={picking}>
                {t("Change…")}
              </button>
            </div>
          </div>
        </div>
        {source}
        {picker}
      </div>
    );
  if (amp.type !== "builtin")
    return (
      <div className="rig-unit rig-amp">
        <div className="amp-head empty">{t("No amp")}</div>
        {source}
        {picker}
      </div>
    );
  const h = home?.type === "builtin" ? home : undefined;
  const set = (p: Partial<typeof amp>) => onChange({ ...amp, ...p });
  const knob = (key: "gain" | "bass" | "mid" | "treble" | "presence" | "master", label: string) => (
    <Knob label={label} value={amp[key]} home={h?.[key]} size={56} onChange={(v) => set({ [key]: v })} />
  );
  return (
    <div className="rig-unit rig-amp">
      <div className={`amp-head voicing-${amp.voicing}`}>
        <div className="amp-panel">
          <span className="amp-badge">Prisjam</span>
          <div className="voicing" role="radiogroup" aria-label={t("Voicing")}>
            {VOICINGS.map(([v, name]) => (
              <button key={v} role="radio" aria-checked={amp.voicing === v} className={amp.voicing === v ? "on" : ""} onClick={() => set({ voicing: v })}>
                {t(name)}
              </button>
            ))}
          </div>
          <span className="lamp" style={{ ["--glow" as string]: 0.35 + amp.gain * 0.65 } as CSSProperties} aria-hidden="true" />
          <div className="amp-knobs">
            {knob("gain", t("Gain"))}
            {knob("bass", t("Low"))}
            {knob("mid", t("Mid"))}
            {knob("treble", t("High"))}
            {knob("presence", t("Presence"))}
            {knob("master", t("Master"))}
          </div>
        </div>
      </div>
      {source}
      {picker}
    </div>
  );
}

const Cable = () => <span className="rig-cable" aria-hidden="true" />;

/* ---------------------------------------------------------------- the drawer */

type Props = {
  /** The part's name and sound, for the drawer's title. */
  title: ReactNode;
  rig: Rig;
  /** The preset's rig, for double-click and "Back to the preset". */
  preset: Rig | null;
  moved: boolean;
  onChange: (r: Rig | undefined) => void;
  onClose: () => void;
};

type Where = { list: "before" | "after"; i: number };

export function RigDrawer({ title, rig, preset, moved, onChange, onClose }: Props) {
  const set = (p: Partial<Rig>) => onChange({ ...rig, ...p });
  const [drop, setDrop] = useState<Where | null>(null);
  // a pedal picked up and carried along the chain (pointer events: the window takes HTML
  // drag-and-drop for dropped files, so a drag would arrive there as a file that isn't one)
  const [lift, setLift] = useState<{ from: Where; dx: number; dy: number } | null>(null);
  const liftDrop = useRef<Where | null>(null);
  liftDrop.current = drop;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  const bass = rig.guitar.instrument === "bass";
  const g = rig.guitar;
  const setGuitar = (p: Partial<Rig["guitar"]>) => set({ guitar: { ...g, ...p } });

  const move = (from: Where, to: Where) => {
    const lists = { before: [...rig.before], after: [...rig.after] };
    const [p] = lists[from.list].splice(from.i, 1);
    let i = to.i;
    if (from.list === to.list && from.i < to.i) i -= 1;
    lists[to.list].splice(i, 0, p);
    set(lists);
  };
  /** Picks a pedal up once the pointer has moved a little (a press on a knob, a switch or a
   * button is theirs); the gap nearest the pointer takes it. */
  const pickUp = (from: Where) => (e: RPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || (e.target as Element).closest("button, input, select, .knob, .sync-pick")) return;
    const x0 = e.clientX;
    const y0 = e.clientY;
    let lifted = false;
    const nearest = (x: number, y: number): Where | null => {
      let best: { at: Where; d: number } | null = null;
      for (const g of document.querySelectorAll<HTMLElement>(".rig-drawer .pedal-gap[data-list]")) {
        const r = g.getBoundingClientRect();
        const d = Math.hypot(x - (r.left + r.width / 2), y - (r.top + r.height / 2));
        if (!best || d < best.d) best = { at: { list: g.dataset.list as Where["list"], i: Number(g.dataset.i) }, d };
      }
      return best && best.d < 220 ? best.at : null;
    };
    const moveTo = (ev: PointerEvent) => {
      const dx = ev.clientX - x0;
      const dy = ev.clientY - y0;
      if (!lifted && Math.hypot(dx, dy) < 6) return;
      lifted = true;
      setLift({ from, dx, dy });
      setDrop(nearest(ev.clientX, ev.clientY));
    };
    const end = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", moveTo);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      if (lifted) {
        const to = ev.type === "pointerup" ? liftDrop.current : null;
        if (to && !(to.list === from.list && (to.i === from.i || to.i === from.i + 1))) move(from, to);
      }
      setLift(null);
      setDrop(null);
    };
    window.addEventListener("pointermove", moveTo);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  };
  /** A gap between pedals that takes a dragged pedal. */
  const gap = (at: Where, children?: ReactNode) => (
    <span
      className={`pedal-gap${drop && drop.list === at.list && drop.i === at.i ? " over" : ""}`}
      data-list={at.list}
      data-i={at.i}
    >
      {children ?? <Cable />}
    </span>
  );
  const board = (list: "before" | "after") => (
    <>
      {rig[list].map((p, i) => (
        <span key={`${list}-${i}`} className="pedal-slot">
          {gap({ list, i })}
          <PedalBox
            pedal={p}
            onChange={(np) => set({ [list]: rig[list].map((x, j) => (j === i ? np : x)) })}
            onRemove={() => set({ [list]: rig[list].filter((_, j) => j !== i) })}
            dragProps={{
              onPointerDown: pickUp({ list, i }),
              lifted: lift && lift.from.list === list && lift.from.i === i ? lift : null,
            }}
          />
        </span>
      ))}
      {gap({ list, i: rig[list].length })}
    </>
  );
  const add = (type: EffectType) => {
    const spec = EFFECTS[type];
    const p = { on: true, type, ...spec.init } as Pedal;
    if (spec.after) set({ after: [...rig.after, p] });
    else set({ before: [...rig.before, p] });
  };

  return createPortal(
    <section className={`rig-drawer${lift ? " dragging" : ""}`} role="dialog" aria-label={t("Rig")}>
      <header className="rig-head">
        <h3>{title}</h3>
        <AddPedalHead onAdd={add} />
        <span className="hint">{t("Drag a knob up or down. Double-click to put it back. Each change takes a few seconds to be heard.")}</span>
        <button className="quiet" disabled={!moved} onClick={() => onChange(undefined)}>
          {t("Back to the preset")}
        </button>
        <button className="quiet icon" onClick={onClose} aria-label={t("Close")} title={t("Close (Esc)")}>
          <CloseIcon />
        </button>
      </header>
      <div className="rig-chain">
        <div className={`rig-unit rig-guitar${bass ? " bass" : ""}`}>
          <div className="control-plate">
            <PickupSwitch value={g.pickup} onChange={(pickup) => setGuitar({ pickup })} />
            <Knob label={t("Attack")} value={g.attack} home={preset?.guitar.attack} size={54} onChange={(attack) => setGuitar({ attack })} />
          </div>
          <span className="unit-caption">{bass ? t("Bass") : t("Guitar")}</span>
        </div>
        {board("before")}
        <AmpHead
          amp={rig.amp}
          home={preset?.amp}
          bass={bass}
          onChange={(amp) => set({ amp })}
          onCapture={(tone) => {
            const input = rig.amp.type === "external" ? rig.amp.input : 0.5;
            const amp: RigAmp = { type: "external", id: tone.id, input };
            // a capture with its cabinet in it plays without ours; one without gets one back
            if (tone.includesCab) set({ amp, cab: { type: "none" } });
            else if (rig.cab.type === "none" && tone.includesCab === false) set({ amp, cab: preset?.cab.type === "builtin" ? preset.cab : BUILTIN_CAB(bass) });
            else set({ amp });
          }}
        />
        <Cable />
        <Cabinet cab={rig.cab} bass={bass} home={preset?.cab} onChange={(cab) => set({ cab })} />
        {board("after")}
        <div className="rig-unit rig-room">
          <div className="room-box">
            <Knob label={t("Size")} value={rig.room} home={preset?.room} size={56} onChange={(room) => set({ room })} />
            <div className="double" role="radiogroup" aria-label={t("Double-tracked")}>
              {(
                [
                  ["auto", t("Auto")],
                  ["on", t("On")],
                  ["off", t("Off")],
                ] as [Rig["double"], string][]
              ).map(([v, name]) => (
                <button key={v} role="radio" aria-checked={rig.double === v} className={rig.double === v ? "on" : ""} onClick={() => set({ double: v })}>
                  {name}
                </button>
              ))}
            </div>
            <span className="knob-label">{t("Double-tracked")}</span>
          </div>
          <span className="unit-caption">{t("Room")}</span>
        </div>
      </div>
    </section>,
    document.body,
  );
}

/** The header's "Add a pedal", with a label. */
function AddPedalHead({ onAdd }: { onAdd: (type: EffectType) => void }) {
  return (
    <span className="rig-add">
      <AddPedal onAdd={onAdd} />
      <span>{t("Add a pedal")}</span>
    </span>
  );
}
