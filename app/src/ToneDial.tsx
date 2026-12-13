// The tone panel of a modelled instrument: the guitar (pickup, how it's struck), the amp (drive and
// a three-band tone stack), the cabinet and its microphone, and the room. It starts from the
// part's preset; every change re-renders the part, so changes are sent once the hand rests.
import { useEffect, useState } from "react";
import { api, type ToneModel } from "./api";
import { t } from "./i18n";
import { KnobsIcon, Popover, Segmented } from "./ui";

let presets: Promise<{ id: string; model: ToneModel }[]> | null = null;
const presetList = () => (presets ??= api.soundsModels().catch(() => []));

type Props = {
  preset: string;
  tone: ToneModel | undefined;
  /** Distinguishes the button of this part from the others, for the popover. */
  anchorId: string;
  onChange: (tone: ToneModel | undefined) => void;
};

export function ToneDial({ preset, tone, anchorId, onChange }: Props) {
  /** Where the panel sits: beside the button, outside the parts panel (which scrolls and would clip it). */
  const [open, setOpen] = useState<{ top: number; right: number } | null>(null);
  const toggle = (e: React.MouseEvent<HTMLButtonElement>) => {
    if (open) return setOpen(null);
    const r = (e.currentTarget.closest(".score-parts") ?? e.currentTarget).getBoundingClientRect();
    const b = e.currentTarget.getBoundingClientRect();
    const h = 560;
    setOpen({ top: Math.max(12, Math.min(b.top - 40, window.innerHeight - h - 12)), right: window.innerWidth - r.left + 10 });
  };
  const [base, setBase] = useState<ToneModel | null>(null);
  useEffect(() => {
    presetList().then((all) => setBase(all.find((p) => p.id === preset)?.model ?? null));
  }, [preset]);
  const m = tone ?? base;
  const set = (patch: Partial<ToneModel>) => m && onChange({ ...m, ...patch });
  const slider = (key: "attack" | "drive" | "bass" | "mid" | "treble" | "mic" | "room", label: string, lo: string, hi: string, min = 0) =>
    m && (
      <label className="tone-row">
        <span className="tone-label">{label}</span>
        <input
          className="slider"
          type="range"
          min={min}
          max={1}
          step={0.01}
          value={m[key]}
          aria-label={label}
          onChange={(e) => set({ [key]: Number(e.target.value) })}
        />
        <span className="tone-ends">
          <span>{lo}</span>
          <span>{hi}</span>
        </span>
      </label>
    );
  const cls = `tone-anchor-${anchorId}`;
  return (
    <span className="chip-anchor tone-dial">
      <button className={`quiet tone-open ${cls}${tone ? " moved" : ""}`} onClick={toggle} aria-expanded={!!open} title={t("Adjust the tone")} aria-label={t("Adjust the tone")}>
        <KnobsIcon />
      </button>
      {open && m && (
        <Popover
          onClose={() => setOpen(null)}
          anchor={`.${cls}`}
          className="tone-panel"
          label={t("Tone")}
          style={{ position: "fixed", top: open.top, right: open.right, bottom: "auto", left: "auto" }}
        >
          <h4>{t("Guitar")}</h4>
          <div className="tone-row">
            <span className="tone-label">{t("Pickup position")}</span>
            <Segmented
              label={t("Pickup position")}
              value={m.pickup}
              options={[
                ["neck", t("At the neck")],
                ["middle", t("In the middle")],
                ["bridge", t("At the bridge")],
              ]}
              onChange={(pickup) => set({ pickup })}
            />
          </div>
          {slider("attack", t("Attack"), t("Fingers"), t("Hard pick"))}
          <h4>{t("Amp")}</h4>
          {slider("drive", t("Drive"), t("Clean"), t("Saturated"))}
          {slider("bass", t("Low"), "−", "+", -1)}
          {slider("mid", t("Mid"), "−", "+", -1)}
          {slider("treble", t("High"), "−", "+", -1)}
          <h4>{t("Cabinet")}</h4>
          <div className="tone-row">
            <span className="tone-label">{t("Speakers")}</span>
            <Segmented
              label={t("Speakers")}
              value={m.cabinet}
              options={
                m.instrument === "bass"
                  ? [
                      ["bass4x10", t("4×10 bass")],
                      ["closed4x12", t("4×12 closed")],
                    ]
                  : [
                      ["combo1x12", t("1×12 open")],
                      ["closed4x12", t("4×12 closed")],
                    ]
              }
              onChange={(cabinet) => set({ cabinet })}
            />
          </div>
          {slider("mic", t("Microphone"), t("Centre"), t("Edge"))}
          {slider("room", t("Room"), t("Dry"), t("Large"))}
          <div className="tone-foot">
            <button className="quiet" disabled={!tone} onClick={() => onChange(undefined)}>
              {t("Back to the preset")}
            </button>
            <span className="hint">{t("Each change takes a few seconds to be heard.")}</span>
          </div>
        </Popover>
      )}
    </span>
  );
}
