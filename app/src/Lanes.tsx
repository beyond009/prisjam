import { memo, useEffect, useRef, useState } from "react";
import { api, formatTick, type Analysis, type Loaded, type Note, type StemPref } from "./api";
import { fmtPrecise } from "./PracticeBar";
import { snap, type Loop, type Section } from "./practice";
import { ChordsRow, type ChordsStatus } from "./Chords";
import type { ChordSpan } from "./chordSymbols";
import { SectionsRow } from "./Sections";
import { NoteRoll, hasNotes } from "./Notes";
import { TabRoll, hasTab } from "./Tab";
import type { useScore } from "./useScore";
import { t, useLang } from "./i18n";
import { useThemeVersion } from "./theme";
import type { SubscribePosition } from "./useTransport";
import { cssVar, tickStep, zoomAt, clampView, type View } from "./view";

export type StemControl = StemPref;
export const DEFAULT_CONTROL: StemControl = { gain: 1, mute: false, solo: false };

// English names, translated by stemInfo. Stem colours come from the theme (--s-<stem> in styles.css), read when drawn.
const STEMS: Record<string, string> = {
  drums: "Drums",
  bass: "Bass",
  vocals: "Vocals",
  guitar: "Guitar",
  "guitar-lead": "Lead gtr",
  "guitar-rhythm": "Rhythm gtr",
  piano: "Piano",
  other: "Other",
  mix: "Full mix",
};
export const stemInfo = (name: string) => ({
  label: name in STEMS ? t(STEMS[name]) : name,
  color: cssVar(`--s-${name in STEMS ? name : "mix"}`),
});

export function gainText(g: number): string {
  if (g <= 0.001) return "off";
  const db = 20 * Math.log10(g);
  if (Math.abs(db) < 0.05) return "0 dB";
  return `${db > 0 ? "+" : "−"}${Math.abs(db).toFixed(1)} dB`;
}

type Props = {
  loaded: Loaded;
  /** Beat grid and bar numbers, once the song has been analysed. */
  analysis: Analysis | null;
  controls: StemControl[];
  position: number;
  onPosition: SubscribePosition;
  now: () => number;
  view: View;
  /** `manual` is true when the person scrolled or zoomed (stops auto-follow). */
  onView: (v: View, manual: boolean) => void;
  onControl: (index: number, c: StemControl) => void;
  onSeek: (seconds: number) => void;
  loop: Loop | null;
  /** While dragging, `final` is false: show it, but the player need not follow every step. */
  onLoop: (loop: Loop | null, final: boolean) => void;
  sections: Section[];
  onSections: (s: Section[]) => void;
  onAddSection: () => void;
  onFindSections: (() => void) | null;
  findingSections: boolean;
  chords: {
    spans: ChordSpan[] | null;
    edited: boolean;
    status: ChordsStatus;
    semitones: number;
    capo: number;
    onCapo: (fret: number) => void;
    onChange: (spans: ChordSpan[]) => void;
    onRedo: () => void;
    onOpenModels: () => void;
  };
  notes: {
    /** Per stem, once transcribed. */
    byStem: Record<string, Note[]>;
    status: "working" | "ready" | "no-model" | "failed";
    /** Stems showing their notes instead of the waveform. */
    shown: string[];
    /** Of those, the guitar and bass stems shown as tablature. */
    tabShown: string[];
    onToggle: (stem: string) => void;
    onOpenModels: () => void;
  };
};

type ScoreUi = ReturnType<typeof useScore>;

export function Lanes(props: Props & { score: ScoreUi }) {
  useThemeVersion(); // stem colours are read from the theme on each render
  useLang();
  const { loaded, analysis, controls, position, onPosition, now, view, onView, onControl, onSeek, loop, onLoop, sections } = props;
  const anySolo = controls.some((c) => c.solo);
  const rulerRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const playheadRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  const dur = loaded.duration;

  // latest values for the native wheel listener
  const live = useRef({ view, dur, onView, now, loop });
  live.current = { view, dur, onView, now, loop };

  useEffect(() => {
    const sync = (pos: number) => {
      const el = playheadRef.current;
      if (!el) return;
      const visible = pos >= view.start && pos <= view.start + view.span;
      el.style.display = visible ? "" : "none";
      if (visible) el.style.left = `${((pos - view.start) / view.span) * 100}%`;
    };
    sync(now());
    return onPosition(sync);
  }, [onPosition, now, view.start, view.span]);

  useEffect(() => {
    const el = rulerRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const timeAt = (clientX: number) => {
    const r = rulerRef.current!.getBoundingClientRect();
    const f = Math.max(0, Math.min(1, (clientX - r.left) / r.width));
    return view.start + f * view.span;
  };

  // Pinch or ctrl/cmd + wheel zooms around the pointer; sideways wheel or shift + wheel scrolls.
  // A native listener, because React's wheel listener is passive and cannot stop page zoom.
  useEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      const { view, dur, onView, now } = live.current;
      const r = rulerRef.current!.getBoundingClientRect();
      const overWaves = e.clientX >= r.left;
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault();
        const anchor = overWaves ? view.start + ((e.clientX - r.left) / r.width) * view.span : now();
        onView(zoomAt(view, Math.exp(e.deltaY * 0.01), anchor, dur), true);
      } else if (Math.abs(e.deltaX) > Math.abs(e.deltaY) || e.shiftKey) {
        e.preventDefault();
        const d = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
        onView(clampView({ start: view.start + (d / r.width) * view.span, span: view.span }, dur), true);
      }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  // The ruler: click to move the playhead, drag across it to make a loop, drag a loop edge to
  // adjust it. Times snap to the nearest beat unless Alt is held.
  const rulerDrag = useRef<{ mode: "pending" | "new" | "start" | "end"; t0: number; x0: number; loop: Loop | null } | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const snapT = (t: number, alt: boolean) => (alt ? t : snap(t, analysis, (10 / width) * view.span));

  const ruler = {
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      const edge = (e.target as HTMLElement).dataset.edge as "start" | "end" | undefined;
      rulerDrag.current = { mode: edge ?? "pending", t0: timeAt(e.clientX), x0: e.clientX, loop };
    },
    onPointerMove: (e: React.PointerEvent<HTMLElement>) => {
      setHover(timeAt(e.clientX));
      const d = rulerDrag.current;
      if (!d || !(e.buttons & 1)) return;
      const t = snapT(timeAt(e.clientX), e.altKey);
      if (d.mode === "pending" && Math.abs(e.clientX - d.x0) > 4) d.mode = "new";
      if (d.mode === "new") {
        const a = snapT(d.t0, e.altKey);
        if (Math.abs(t - a) > 0.05) onLoop({ start: Math.min(a, t), end: Math.max(a, t), on: true }, false);
      } else if ((d.mode === "start" || d.mode === "end") && d.loop) {
        const l = d.loop;
        const next = d.mode === "start" ? { ...l, start: Math.min(t, l.end - 0.1) } : { ...l, end: Math.max(t, l.start + 0.1) };
        onLoop({ ...next, on: true }, false);
      }
    },
    onPointerUp: (e: React.PointerEvent<HTMLElement>) => {
      const d = rulerDrag.current;
      rulerDrag.current = null;
      if (!d) return;
      if (d.mode === "pending") onSeek(timeAt(e.clientX));
      else if (live.current.loop) onLoop(live.current.loop, true);
    },
    onPointerLeave: () => setHover(null),
  };

  // press and drag on the waves to scrub
  const scrub = {
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      onSeek(timeAt(e.clientX));
    },
    onPointerMove: (e: React.PointerEvent<HTMLElement>) => {
      if (e.buttons & 1 && e.currentTarget.hasPointerCapture(e.pointerId)) onSeek(timeAt(e.clientX));
      else setHover(timeAt(e.clientX));
    },
    onPointerLeave: () => setHover(null),
  };

  const step = tickStep(view.span, width);
  const ticks: number[] = [];
  for (let t = Math.ceil(view.start / step) * step; t <= view.start + view.span + 1e-6; t += step) ticks.push(t);
  const at = (t: number) => `${((t - view.start) / view.span) * 100}%`;

  return (
    <div className={`timeline${analysis ? " has-bars" : ""}`} ref={rootRef}>
      <SectionsRow
        sections={sections}
        view={view}
        width={width}
        duration={dur}
        position={position}
        analysis={analysis}
        onSeek={onSeek}
        onLoop={(l) => onLoop(l, true)}
        onChange={props.onSections}
        onAdd={props.onAddSection}
        onFind={props.onFindSections}
        finding={props.findingSections}
      />
      <div className="ruler-row">
        <div className="ruler-corner" />
        <div className="ruler" ref={rulerRef} {...ruler} title={t("Click to move the playhead. Drag across to loop a passage.")}>
          {loop && loop.end > view.start && loop.start < view.start + view.span && (
            <div className={`ruler-loop${loop.on ? " on" : ""}`} style={{ left: at(loop.start), width: `${((loop.end - loop.start) / view.span) * 100}%` }}>
              <span className="loop-edge start" data-edge="start" title={t("Drag to move the loop start")} />
              <span className="loop-edge end" data-edge="end" title={t("Drag to move the loop end")} />
            </div>
          )}
          {hover !== null && (
            <span className="hover-time" style={{ left: at(hover) }}>
              {fmtPrecise(hover)}
            </span>
          )}
          {analysis && <BarNumbers analysis={analysis} view={view} width={width} />}
          {ticks.map((t) => (
            <span key={t.toFixed(3)} className="tick" style={{ left: at(t) }}>
              {((t - view.start) / view.span) * width < width - 38 && (
                <span className="tick-label">{formatTick(t, step)}</span>
              )}
            </span>
          ))}
        </div>
      </div>

      <ChordsRow
        {...props.chords}
        analysis={analysis}
        view={view}
        width={width}
        position={position}
        onSeek={onSeek}
        onLoop={(l) => onLoop(l, true)}
      />

      <div className="lanes" key={loaded.trackId}>
        {loaded.stems.map((name, i) => {
          const c = controls[i] ?? DEFAULT_CONTROL;
          const { label, color } = stemInfo(name);
          const audible = !c.mute && (!anySolo || c.solo);
          const key = i < 9 ? String(i + 1) : null;
          const nt = props.notes;
          const stemNotes = nt.byStem[name];
          const showNotes = !!stemNotes && nt.shown.includes(name);
          // the notes are in but not the drums': the drum finder is a download of its own
          const drumsMissing = name === "drums" && !stemNotes && nt.status === "ready";
          const asTab = showNotes && hasTab(name) && nt.tabShown.includes(name);
          const sc = props.score;
          const ti = sc.trackOf[name];
          const tab = asTab && sc.score && ti !== undefined ? sc.score : null;
          const hearing = sc.hear.includes(name);
          return (
            <div
              className={`lane${audible ? "" : " silent"}${showNotes ? " with-notes" : ""}`}
              key={name}
              style={{ ["--stem" as string]: color, ["--i" as string]: i }}
            >
              <div className="strip">
                <span className="stem-name">
                  {label}
                  {key && (
                    <kbd className="stem-key" title={t("{key} solos, Shift+{key} mutes", { key })}>
                      {key}
                    </kbd>
                  )}
                </span>
                <div className="toggles">
                  <button
                    className={`toggle mute${c.mute ? " on" : ""}`}
                    aria-pressed={c.mute}
                    aria-label={t("Mute {label}", { label })}
                    title={key ? t("Mute (Shift+{key})", { key }) : t("Mute")}
                    onClick={() => onControl(i, { ...c, mute: !c.mute })}
                  >
                    M
                  </button>
                  <button
                    className={`toggle solo${c.solo ? " on" : ""}`}
                    aria-pressed={c.solo}
                    aria-label={t("Solo {label}", { label })}
                    title={key ? t("Solo ({key})", { key }) : t("Solo")}
                    onClick={() => onControl(i, { ...c, solo: !c.solo })}
                  >
                    S
                  </button>
                  {hasNotes(name) && (
                    <button
                      className={`toggle notes${showNotes ? " on" : ""}${!stemNotes && nt.status === "working" ? " busy" : ""}`}
                      aria-pressed={showNotes}
                      aria-label={
                        !showNotes
                          ? t("Show the notes of {label}", { label })
                          : hasTab(name) && !asTab
                            ? t("Show the tablature of {label}", { label })
                            : t("Hide the notes of {label}", { label })
                      }
                      title={
                        stemNotes
                          ? !showNotes
                            ? t("Show the notes")
                            : hasTab(name) && !asTab
                              ? t("Show as tablature")
                              : t("Show the waveform")
                          : nt.status === "no-model"
                            ? t("The note finder isn't installed. Click to add it in Settings.")
                            : drumsMissing
                              ? t("The drum finder isn't installed. Click to add it in Settings.")
                            : nt.status === "failed"
                              ? t("Could not find the notes")
                              : t("Finding the notes…")
                      }
                      disabled={!stemNotes && nt.status !== "no-model" && !drumsMissing}
                      onClick={() => (stemNotes ? nt.onToggle(name) : nt.onOpenModels())}
                    >
                      ♪
                    </button>
                  )}
                  {tab && (
                    <button
                      className={`toggle hear${hearing ? " on" : ""}`}
                      aria-pressed={hearing}
                      aria-label={t("Hear the tablature of {label}", { label })}
                      title={
                        hearing ? t("Playing the tablature. Click to hear the recording.") : t("Hear the tablature instead of the recording")
                      }
                      onClick={() => sc.toggleHear(name)}
                    >
                      ♫
                    </button>
                  )}
                </div>
                <input
                  className="gain"
                  type="range"
                  min={0}
                  max={1.5}
                  step={0.01}
                  value={c.gain}
                  aria-label={t("{label} volume", { label })}
                  aria-valuetext={gainText(c.gain)}
                  title={t("Double-click to reset")}
                  onChange={(e) => onControl(i, { ...c, gain: Number(e.target.value) })}
                  onDoubleClick={() => onControl(i, { ...c, gain: 1 })}
                />
                <span className="gain-value">{Math.abs(c.gain - 1) < 0.005 ? "" : gainText(c.gain)}</span>
              </div>
              <div className="wave-cell" {...scrub}>
                {analysis && <BeatGrid analysis={analysis} view={view} width={width} />}
                {tab ? (
                  <>
                    <TabRoll
                      score={tab}
                      track={ti}
                      placed={sc.placed[name] ?? []}
                      view={view}
                      onPosition={onPosition}
                      now={now}
                      color={color}
                      dim={!audible}
                      sel={sc.sel}
                      onSelect={sc.select}
                    />
                    {(sc.sel?.track === ti || sc.view?.edited) && <TabTools score={sc} editing={sc.sel?.track === ti} />}
                  </>
                ) : showNotes ? (
                  <NoteRoll notes={stemNotes} view={view} onPosition={onPosition} now={now} color={color} dim={!audible} drums={name === "drums"} />
                ) : (
                  <Wave
                    peaks={loaded.peaks[i]}
                    rate={loaded.peakRate}
                    view={view}
                    color={color}
                    dim={!audible}
                    gain={c.gain}
                  />
                )}
              </div>
            </div>
          );
        })}
      </div>

      <div className="playhead-layer" aria-hidden="true">
        {loop && (
          <div
            className={`loop-band${loop.on ? " on" : ""}`}
            style={{ left: at(loop.start), width: `${((loop.end - loop.start) / view.span) * 100}%` }}
          />
        )}
        {hover !== null && <div className="hover-line" style={{ left: at(hover) }} />}
        <div className="playhead" ref={playheadRef} />
      </div>
    </div>
  );
}

type WaveProps = { peaks: number[]; rate: number; view: View; color: string; dim: boolean; gain: number };

const Wave = memo(function Wave({ peaks, rate, view, color, dim, gain }: WaveProps) {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const draw = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
      if (canvas.width !== w) canvas.width = w;
      if (canvas.height !== h) canvas.height = h;
      const ctx = canvas.getContext("2d")!;
      ctx.clearRect(0, 0, w, h);
      ctx.fillStyle = color;
      ctx.globalAlpha = dim ? 0.22 : 0.9;
      // rounded bars with air between them
      const bar = Math.max(2, Math.round(2.5 * dpr));
      const gap = Math.max(1, Math.round(1.5 * dpr));
      const round = typeof ctx.roundRect === "function";
      ctx.beginPath();
      const scale = Math.min(1.5, gain) / 1.5;
      const perPx = (view.span * rate) / w; // peak values per device pixel
      const first = view.start * rate;
      for (let x = 0; x < w; x += bar + gap) {
        const a = Math.floor(first + x * perPx);
        const b = Math.max(a + 1, Math.floor(first + (x + bar) * perPx));
        let p = 0;
        for (let k = Math.max(0, a); k < b && k < peaks.length; k++) p = Math.max(p, peaks[k]);
        // sqrt keeps quiet passages visible
        const amp = Math.max(bar, Math.sqrt(p / 255) * scale * (h * 0.88));
        if (round) ctx.roundRect(x, (h - amp) / 2, bar, amp, bar / 2);
        else ctx.rect(x, (h - amp) / 2, bar, amp);
      }
      ctx.fill();
    };
    draw();
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => ro.disconnect();
  }, [peaks, rate, view.start, view.span, color, dim, gain]);

  return <canvas className="wave" ref={ref} />;
});

// ---------- beat grid ----------

/** Bars as [start time, bar number]; beats before the first downbeat are a pickup (bar 0). */
function bars(a: Analysis): [number, number][] {
  return a.downbeats.map((t, i) => [t, i + 1]);
}

/** Label every bar, or every 2nd, 4th, ... so labels stay at least `minPx` apart. */
function barStride(a: Analysis, view: View, width: number, minPx: number): number {
  const n = a.downbeats.length;
  if (n < 2) return 1;
  const barSecs = (a.downbeats[n - 1] - a.downbeats[0]) / (n - 1);
  const px = (barSecs / view.span) * width;
  let stride = 1;
  while (px * stride < minPx && stride < 1024) stride *= 2;
  return stride;
}

const BarNumbers = memo(function BarNumbers({ analysis, view, width }: { analysis: Analysis; view: View; width: number }) {
  const stride = barStride(analysis, view, width, 30);
  const end = view.start + view.span;
  return (
    <>
      {bars(analysis)
        .filter(([t, n]) => t >= view.start && t <= end && (n - 1) % stride === 0)
        .map(([t, n]) => {
          const x = ((t - view.start) / view.span) * width;
          return (
            <span key={n} className="bar-no" style={{ left: `${(x / width) * 100}%` }}>
              {x < width - 24 && n}
            </span>
          );
        })}
    </>
  );
});

/** Bar lines (and beat lines when there is room) behind one lane's waveform. */
const BeatGrid = memo(function BeatGrid({ analysis, view, width }: { analysis: Analysis; view: View; width: number }) {
  const stride = barStride(analysis, view, width, 24);
  const end = view.start + view.span;
  const at = (t: number) => `${((t - view.start) / view.span) * 100}%`;
  const beatPx = analysis.bpm ? (60 / analysis.bpm / view.span) * width : 0;
  const down = new Set(analysis.downbeats);
  return (
    <div className="grid-layer" aria-hidden="true">
      {beatPx >= 12 &&
        analysis.beats
          .filter((t) => t >= view.start && t <= end && !down.has(t))
          .map((t) => <div key={`b${t}`} className="beat-line" style={{ left: at(t) }} />)}
      {bars(analysis)
        .filter(([t, n]) => t >= view.start && t <= end && (n - 1) % stride === 0)
        .map(([t, n]) => (
          <div key={`d${n}`} className="bar-line" style={{ left: at(t) }} />
        ))}
    </div>
  );
});

/** Over a tablature lane while it is edited: undo, redo, back to the transcription, and the keys. */
function TabTools({ score, editing }: { score: ScoreUi; editing: boolean }) {
  const v = score.view;
  return (
    <div className="tab-tools" onPointerDown={(e) => e.stopPropagation()}>
      {editing && (
        <span className="tab-keys">
          {t("0–9 fret · ← → note · ↑ ↓ string · + − . / note value · H P X B V S technique · ⌫ remove · Esc done")}
        </span>
      )}
      <button className="quiet" disabled={!v?.canUndo} onClick={score.undo} title={t("Undo (⌘Z)")}>
        ↶
      </button>
      <button className="quiet" disabled={!v?.canRedo} onClick={score.redo} title={t("Redo (⇧⌘Z)")}>
        ↷
      </button>
      {v?.score.source && !editing && (
        <button
          className="link tab-source"
          onClick={() => v.score.source && api.tabsiteOpen(v.score.source.url).catch(() => {})}
          title={t("Open the tab's page on {site}", { site: v.score.source.site })}
        >
          {t("Tab from {site}: {artist} – {title}", { site: v.score.source.site, artist: v.score.source.artist, title: v.score.source.title })}
        </button>
      )}
      {v?.edited && (
        <button className="quiet" onClick={score.reset} title={t("Drop your changes and write the tablature from the notes again")}>
          {t("Start over")}
        </button>
      )}
    </div>
  );
}
