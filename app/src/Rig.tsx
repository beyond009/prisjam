// The rig: a part's modelled sound drawn as the gear it models, the way players know it. The
// guitar's control plate (pickup selector, how hard it's picked), the amp head (drive and a
// three-band tone stack, its pilot lamp glowing with the drive), the cabinet (its speakers behind
// the grille, a microphone you slide between the cone's centre and its edge) and the room. It
// opens as a drawer over the score, with the part still playing, so changes are heard in place.
import { useEffect, useRef, useState, type CSSProperties, type PointerEvent as RPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { ToneModel } from "./api";
import { t } from "./i18n";
import { CloseIcon } from "./ui";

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
  onChange,
}: {
  label: string;
  value: number;
  min?: number;
  max?: number;
  /** The preset's value, for double-click. */
  home?: number;
  size?: number;
  onChange: (v: number) => void;
}) {
  const drag = useRef<{ y: number; v: number } | null>(null);
  const [active, setActive] = useState(false);
  const span = max - min;
  const frac = (value - min) / span;
  const angle = -135 + frac * 270;
  const bipolar = min < 0;
  // shown as on the gear: 0–10, or −5…+5 for a centred control
  const shown = bipolar ? ((value / max) * 5).toFixed(1) : (frac * 10).toFixed(1);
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
function Cabinet({ m, set }: { m: ToneModel; set: (p: Partial<ToneModel>) => void }) {
  const cone = useRef<HTMLDivElement>(null);
  const drag = useRef(false);
  const four = m.cabinet !== "combo1x12";
  const place = (x: number) => {
    const r = cone.current?.getBoundingClientRect();
    if (!r) return;
    set({ mic: Math.round(clamp((x - (r.left + r.width / 2)) / (r.width / 2), 0, 1) * 100) / 100 });
  };
  const options: [ToneModel["cabinet"], string][] =
    m.instrument === "bass"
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
      <div className={`cab-box${four ? " four" : ""}${m.cabinet === "bass4x10" ? " ten" : ""}`}>
        <div className="cab-grille">
          {(four ? [0, 1, 2, 3] : [0]).map((k) => (
            <div key={k} className="speaker" ref={k === (four ? 1 : 0) ? cone : undefined}>
              <span className="dust-cap" />
            </div>
          ))}
        </div>
        <div
          className="mic"
          style={{ ["--mic" as string]: m.mic } as CSSProperties}
          role="slider"
          tabIndex={0}
          aria-label={t("Microphone")}
          aria-valuemin={0}
          aria-valuemax={1}
          aria-valuenow={m.mic}
          aria-valuetext={m.mic < 0.33 ? t("Centre") : m.mic > 0.66 ? t("Edge") : t("Between")}
          title={t("Drag the microphone between the speaker's centre and its edge")}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = true;
          }}
          onPointerMove={(e) => drag.current && place(e.clientX)}
          onPointerUp={() => (drag.current = false)}
          onKeyDown={(e) => {
            if (e.key === "ArrowRight") set({ mic: clamp(m.mic + 0.05, 0, 1) });
            else if (e.key === "ArrowLeft") set({ mic: clamp(m.mic - 0.05, 0, 1) });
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
          <button key={v} role="radio" aria-checked={m.cabinet === v} className={m.cabinet === v ? "on" : ""} onClick={() => set({ cabinet: v })}>
            {name}
          </button>
        ))}
      </div>
      <span className="unit-caption">
        {t("Microphone")}: {m.mic < 0.33 ? t("Centre") : m.mic > 0.66 ? t("Edge") : t("Between")}
      </span>
    </div>
  );
}

const Cable = () => <span className="rig-cable" aria-hidden="true" />;

type Props = {
  /** The part's name and sound, for the drawer's title. */
  title: ReactNode;
  model: ToneModel;
  /** The preset's settings, for double-click and "Back to the preset". */
  preset: ToneModel | null;
  moved: boolean;
  onChange: (m: ToneModel | undefined) => void;
  onClose: () => void;
};

export function RigDrawer({ title, model: m, preset, moved, onChange, onClose }: Props) {
  const set = (p: Partial<ToneModel>) => onChange({ ...m, ...p });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  const bass = m.instrument === "bass";
  return createPortal(
    <section className="rig-drawer" role="dialog" aria-label={t("Rig")}>
      <header className="rig-head">
        <h3>{title}</h3>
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
            <PickupSwitch value={m.pickup} onChange={(pickup) => set({ pickup })} />
            <Knob label={t("Attack")} value={m.attack} home={preset?.attack} size={58} onChange={(attack) => set({ attack })} />
          </div>
          <span className="unit-caption">{bass ? t("Bass") : t("Guitar")}</span>
        </div>
        <Cable />
        <div className="rig-unit rig-amp">
          <div className="amp-head">
            <div className="amp-panel">
              <span className="amp-badge">Prisjam</span>
              <span className="lamp" style={{ ["--glow" as string]: 0.35 + m.drive * 0.65 } as CSSProperties} aria-hidden="true" />
              <div className="amp-knobs">
                <Knob label={t("Drive")} value={m.drive} home={preset?.drive} size={70} onChange={(drive) => set({ drive })} />
                <Knob label={t("Low")} value={m.bass} min={-1} home={preset?.bass} size={70} onChange={(bass) => set({ bass })} />
                <Knob label={t("Mid")} value={m.mid} min={-1} home={preset?.mid} size={70} onChange={(mid) => set({ mid })} />
                <Knob label={t("High")} value={m.treble} min={-1} home={preset?.treble} size={70} onChange={(treble) => set({ treble })} />
              </div>
            </div>
          </div>
          <span className="unit-caption">{t("Amp")}</span>
        </div>
        <Cable />
        <Cabinet m={m} set={set} />
        <Cable />
        <div className="rig-unit rig-room">
          <div className="room-box">
            <Knob label={t("Size")} value={m.room} home={preset?.room} size={62} onChange={(room) => set({ room })} />
          </div>
          <span className="unit-caption">{t("Room")}</span>
        </div>
      </div>
    </section>,
    document.body,
  );
}
