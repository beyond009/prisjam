// The practice controls in the transport: loop, speed (with the speed trainer), pitch, count-in.
// Each is a compact button showing its current value; clicking opens its panel.
import { useState } from "react";
import { keyName, prettyKey, type Analysis } from "./api";
import {
  SPEED_MAX,
  SPEED_MIN,
  SPEED_PRESETS,
  barBeat,
  clampSpeed,
  percent,
  semitoneText,
  type Practice,
  type Trainer,
} from "./practice";
import { t, t as tr, tn, useLang } from "./i18n";
import { LoopIcon, MetronomeIcon, MinusIcon, PitchIcon, PlusIcon, Popover, SpeedIcon } from "./ui";

type Panel = "loop" | "speed" | "pitch" | "count" | null;

type Props = {
  practice: Practice;
  onChange: (p: Practice) => void;
  analysis: Analysis | null;
  passes: number;
  onToggleLoop: () => void;
  onNudgeLoop: (edge: "start" | "end", dir: -1 | 1) => void;
  onClearLoop: () => void;
  onLoopHere: () => void;
};

export function fmtPrecise(s: number): string {
  const m = Math.floor(s / 60);
  return `${m}:${(s % 60).toFixed(1).padStart(4, "0")}`;
}

function where(t: number, a: Analysis | null): string {
  const bb = barBeat(a, t);
  return bb ? (bb[1] > 1 ? tr("bar {bar}, beat {beat}", { bar: bb[0], beat: bb[1] }) : tr("bar {bar}", { bar: bb[0] })) : fmtPrecise(t);
}

export function PracticeBar({ practice, onChange, analysis, passes, onToggleLoop, onNudgeLoop, onClearLoop, onLoopHere }: Props) {
  useLang();
  const [open, setOpen] = useState<Panel>(null);
  const toggle = (p: Panel) => setOpen((o) => (o === p ? null : p));
  const close = () => setOpen(null);
  const set = (patch: Partial<Practice>) => onChange({ ...practice, ...patch });
  const { loop, speed, semitones, countIn, trainer } = practice;
  const bpm = analysis?.bpm ?? null;
  const key = analysis?.key ?? null;
  const shifted = key && semitones ? prettyKey(keyName((key.tonic + semitones + 120) % 12, key.minor)) : null;

  return (
    <div className="practice" role="group" aria-label={t("Practice")}>
      {/* loop: the icon switches it on and off, the range opens the panel */}
      <div className={`chip split${loop?.on ? " on" : ""}`}>
        <button
          className="chip-part"
          onClick={loop ? onToggleLoop : () => toggle("loop")}
          aria-pressed={!!loop?.on}
          title={loop ? (loop.on ? t("Stop looping (L)") : t("Loop again (L)")) : t("Set a loop")}
          aria-label={loop?.on ? t("Stop looping") : t("Loop")}
        >
          <LoopIcon />
        </button>
        <button className="chip-part loop-anchor" onClick={() => toggle("loop")} aria-expanded={open === "loop"}>
          {loop ? (
            <>
              {fmtPrecise(loop.start)} – {fmtPrecise(loop.end)}
              {loop.on && passes > 0 && <span className="chip-badge">×{passes + 1}</span>}
            </>
          ) : (
            <span className="chip-label">{t("Loop")}</span>
          )}
        </button>
        {open === "loop" && (
          <Popover onClose={close} anchor=".loop-anchor" className="practice-panel" label={t("Loop")}>
            {loop ? (
              <>
                <h3>{t("Loop")}</h3>
                {(["start", "end"] as const).map((edge) => (
                  <div className="nudge-row" key={edge}>
                    <span className="nudge-label">{edge === "start" ? t("Starts") : t("Ends")}</span>
                    <button className="icon" onClick={() => onNudgeLoop(edge, -1)} aria-label={edge === "start" ? t("Move start earlier") : t("Move end earlier")}>
                      <MinusIcon />
                    </button>
                    <span className="nudge-value">
                      <b>{fmtPrecise(loop[edge])}</b>
                      {analysis && <small>{where(loop[edge], analysis)}</small>}
                    </span>
                    <button className="icon" onClick={() => onNudgeLoop(edge, 1)} aria-label={edge === "start" ? t("Move start later") : t("Move end later")}>
                      <PlusIcon />
                    </button>
                  </div>
                ))}
                <p className="hint">
                  {analysis?.beats.length ? t("The buttons move by one beat. ") : ""}
                  {t("Drag the loop's edges in the ruler to adjust it. Hold Alt to place them off the beat.")}
                </p>
                <div className="panel-actions">
                  <button onClick={onToggleLoop}>{loop.on ? t("Stop looping") : t("Loop again")}</button>
                  <button
                    className="quiet"
                    onClick={() => {
                      onClearLoop();
                      close();
                    }}
                  >
                    {t("Clear loop")}
                  </button>
                </div>
              </>
            ) : (
              <>
                <h3>{t("Loop a passage")}</h3>
                <p className="hint">
                  {tn(
                    "Drag across the ruler above the waves. Or press {i} where the loop should start and {o} where it should end. Double-click a section to loop all of it.",
                    { i: <kbd>I</kbd>, o: <kbd>O</kbd> },
                  )}
                </p>
                <div className="panel-actions">
                  <button
                    onClick={() => {
                      onLoopHere();
                      close();
                    }}
                  >
                    {analysis?.downbeats.length ? t("Loop the next 4 bars") : t("Loop the next 8 seconds")}
                  </button>
                </div>
              </>
            )}
          </Popover>
        )}
      </div>

      <div className="chip-anchor">
        <button
          className={`chip speed-anchor${speed !== 1 || trainer.on ? " on" : ""}`}
          onClick={() => toggle("speed")}
          aria-expanded={open === "speed"}
          title={t("Speed (, and . change it)")}
        >
          <SpeedIcon />
          <span className="chip-label">{t("Speed")}</span> {percent(speed)}
          {trainer.on && <span className="chip-badge" title={t("Speeding up as you loop")}>↗</span>}
        </button>
        {open === "speed" && (
          <Popover onClose={close} anchor=".speed-anchor" className="practice-panel" label={t("Speed")}>
            <div className="big-stepper">
              <button className="icon" onClick={() => set({ speed: clampSpeed(speed - 0.05) })} aria-label={t("Slower")} disabled={speed <= SPEED_MIN}>
                <MinusIcon />
              </button>
              <output>{percent(speed)}</output>
              <button className="icon" onClick={() => set({ speed: clampSpeed(speed + 0.05) })} aria-label={t("Faster")} disabled={speed >= SPEED_MAX}>
                <PlusIcon />
              </button>
            </div>
            <input
              className="slider"
              type="range"
              min={SPEED_MIN}
              max={SPEED_MAX}
              step={0.01}
              value={speed}
              aria-label={t("Speed")}
              aria-valuetext={percent(speed)}
              onChange={(e) => set({ speed: clampSpeed(Number(e.target.value)) })}
            />
            <div className="presets">
              {SPEED_PRESETS.map((s) => (
                <button key={s} className={`quiet${Math.abs(s - speed) < 0.001 ? " current" : ""}`} onClick={() => set({ speed: s })}>
                  {percent(s)}
                </button>
              ))}
            </div>
            <p className="hint">{t("The pitch stays the same at any speed.")}</p>

            <SpeedTrainer
              trainer={trainer}
              speed={speed}
              passes={passes}
              looping={!!loop?.on}
              onChange={(trainer, speed) => set(speed === undefined ? { trainer } : { trainer, speed })}
            />
            {speed !== 1 && (
              <div className="panel-actions">
                <button className="quiet" onClick={() => set({ speed: 1, trainer: { ...trainer, on: false } })}>
                  {t("Back to 100%")}
                </button>
              </div>
            )}
          </Popover>
        )}
      </div>

      <div className="chip-anchor">
        <button
          className={`chip pitch-anchor${semitones ? " on" : ""}`}
          onClick={() => toggle("pitch")}
          aria-expanded={open === "pitch"}
          title={t("Pitch (↑ and ↓ change it)")}
        >
          <PitchIcon />
          <span className="chip-label">{t("Pitch")}</span> {semitones > 0 ? `+${semitones}` : semitones < 0 ? `−${-semitones}` : "0"}
        </button>
        {open === "pitch" && (
          <Popover onClose={close} anchor=".pitch-anchor" className="practice-panel" label={t("Pitch")}>
            <div className="big-stepper">
              <button className="icon" onClick={() => set({ semitones: Math.max(-12, semitones - 1) })} aria-label={t("Down a semitone")} disabled={semitones <= -12}>
                <MinusIcon />
              </button>
              <output>{semitoneText(semitones)}</output>
              <button className="icon" onClick={() => set({ semitones: Math.min(12, semitones + 1) })} aria-label={t("Up a semitone")} disabled={semitones >= 12}>
                <PlusIcon />
              </button>
            </div>
            {key && (
              <p className="hint">
                {shifted ? (
                  <>{tn("The song is in {key}. You now hear it in {now}.", { key: prettyKey(key.name), now: <b>{shifted}</b> })}</>
                ) : (
                  <>{t("The song is in {key}.", { key: prettyKey(key.name) })}</>
                )}
              </p>
            )}
            <p className="hint">
              {t(
                "Down one semitone matches a guitar tuned to E♭. Use it when the recording is tuned differently from your instrument, or to fit a singer's range.",
              )}
            </p>
            {semitones !== 0 && (
              <div className="panel-actions">
                <button className="quiet" onClick={() => set({ semitones: 0 })}>
                  {t("Back to the original key")}
                </button>
              </div>
            )}
          </Popover>
        )}
      </div>

      <div className="chip-anchor">
        <button
          className={`chip count-anchor${countIn.on ? " on" : ""}`}
          onClick={() => toggle("count")}
          aria-expanded={open === "count"}
          title={t("Count-in (C turns it on or off)")}
        >
          <MetronomeIcon />
          <span className="chip-label">{t("Count-in")}</span> {countIn.on ? t(countIn.bars > 1 ? "{n} bars" : "{n} bar", { n: countIn.bars }) : t("off")}
        </button>
        {open === "count" && (
          <Popover onClose={close} anchor=".count-anchor" className="practice-panel" label={t("Count-in")}>
            <h3>{t("Count-in")}</h3>
            {bpm ? (
              <>
                <label className="check">
                  <input type="checkbox" checked={countIn.on} onChange={(e) => set({ countIn: { ...countIn, on: e.target.checked } })} />
                  <span>
                    <b>{t("Count me in before playing")}</b>
                    <br />
                    {t(
                      "Clicks at the song's tempo, {bpm} BPM at this speed. With a loop on, it counts in before every pass, so you have time to get ready.",
                      { bpm: Math.round(bpm * speed) },
                    )}
                  </span>
                </label>
                <div className="presets">
                  {[1, 2].map((b) => (
                    <button
                      key={b}
                      className={`quiet${countIn.bars === b ? " current" : ""}`}
                      onClick={() => set({ countIn: { on: true, bars: b } })}
                    >
                      {t(b > 1 ? "{n} bars" : "{n} bar", { n: b })}
                    </button>
                  ))}
                </div>
              </>
            ) : (
              <p className="hint">{t("The count-in needs the song's tempo. It becomes available once the beats have been found.")}</p>
            )}
          </Popover>
        )}
      </div>
    </div>
  );
}

/** The speed trainer's settings, in a speed panel: from what speed, up to what, by how much, how
 * often. `onChange` gets the speed to jump to as well when the trainer starts or its start moves. */
export function SpeedTrainer({
  trainer,
  speed,
  passes,
  looping,
  onChange,
}: {
  trainer: Trainer;
  speed: number;
  passes: number;
  looping: boolean;
  onChange: (trainer: Trainer, speed?: number) => void;
}) {
  return (
      <div className="panel-section">
        <label className="check">
          <input
            type="checkbox"
            checked={trainer.on}
            onChange={(e) =>
              e.target.checked ? onChange({ ...trainer, on: true }, trainer.from) : onChange({ ...trainer, on: false })
            }
          />
          <span>
            <b>{t("Speed up as I loop")}</b>
            <br />
            {t("Start slow and get a little faster every few passes.")}
          </span>
        </label>
        {trainer.on && (
          <div className="trainer">
            <label>
              {t("From")}
              <select value={trainer.from} onChange={(e) => onChange({ ...trainer, from: Number(e.target.value) }, Number(e.target.value))}>
                {[0.4, 0.5, 0.6, 0.7, 0.8, 0.9].map((v) => (
                  <option key={v} value={v}>
                    {percent(v)}
                  </option>
                ))}
              </select>
            </label>
            <label>
              {t("up to")}
              <select value={trainer.to} onChange={(e) => onChange({ ...trainer, to: Number(e.target.value) })}>
                {[0.8, 0.9, 1, 1.1, 1.2].map((v) => (
                  <option key={v} value={v}>
                    {percent(v)}
                  </option>
                ))}
              </select>
            </label>
            <label>
              {t("adding")}
              <select value={trainer.step} onChange={(e) => onChange({ ...trainer, step: Number(e.target.value) })}>
                {[0.02, 0.05, 0.1].map((v) => (
                  <option key={v} value={v}>
                    {percent(v)}
                  </option>
                ))}
              </select>
            </label>
            <label>
              {t("every")}
              <select value={trainer.every} onChange={(e) => onChange({ ...trainer, every: Number(e.target.value) })}>
                {[1, 2, 3, 4, 5].map((v) => (
                  <option key={v} value={v}>
                    {t(v === 1 ? "{n} pass" : "{n} passes", { n: v })}
                  </option>
                ))}
              </select>
            </label>
            <p className="hint">
              {!looping
                ? t("Set a loop to start. Each time round counts as a pass.")
                : speed >= trainer.to
                  ? t("Reached {speed}.", { speed: percent(trainer.to) })
                  : t("Pass {n} at {speed}. Next step after {left} more.", {
                      n: passes + 1,
                      speed: percent(speed),
                      left: trainer.every - (passes % trainer.every),
                    })}
            </p>
          </div>
        )}
      </div>
  );
}
