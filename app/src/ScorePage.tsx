// The score as a page: one track's tablature (or a drum part's staff) set in systems across the
// width, bar after bar like printed tab, with the rhythm under the strings, techniques over them, repeats, endings,
// sections and chord names. The playhead follows the recording; clicking picks a note to edit
// (the keyboard editing of useScore applies), and the page can be printed.
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { t, useLang } from "./i18n";
import { barAt, barTicks, SIXTEENTH, tickAt, ticks, type Beat, type MasterBar, type Score, type ScoreNote, type ScoreTrack } from "./score";
import type { Sel } from "./Tab";
import { partNames } from "./partNames";
import { ChordStrip } from "./ChordStrip";

const S = 15; // between strings
const BELOW = 36; // under the bottom string: the rhythm
const GAP = 26; // between systems
const MARGIN = 8;
const CLEF = 24; // "TAB" at the start of a system
const TIMESIG = 16;
const REPEAT = 8;
const PAD_L = 8;
const PAD_R = 6;
const ANCHOR = 7; // a beat's notes sit this far into its slot
const LINE = 9; // between the lines of the drum staff
const HALF = LINE / 2; // a step on the drum staff
const DRUM_BELOW = 22; // under the drum staff: the pedal hi-hat and room
const DRUM_STEMS = 30; // over the drum staff: stems and beams
const GRACE = 11; // room before a note for its grace note
const STRUM = 7; // room before a chord for its strum arrow
const WHAMMY = 20; // the row of whammy bar curves, their depths over them

/** A drum note on the staff: steps down from the top line (F) and its notehead, by General MIDI
 * key. Positions as in common drum notation (and alphaTab's). */
type Head = "fill" | "x" | "ox" | "diamond" | "triangle";
const DRUM_PLACE: Record<number, [number, Head]> = {
  35: [8, "fill"], 36: [7, "fill"], // kicks
  37: [3, "x"], 38: [3, "fill"], 39: [3, "x"], 40: [3, "fill"], // snare: side stick, hit, clap, electric
  41: [5, "fill"], 43: [6, "fill"], 45: [5, "fill"], 47: [4, "fill"], 48: [2, "fill"], 50: [1, "fill"], // toms
  42: [-1, "x"], 44: [9, "x"], 46: [-1, "ox"], // hi-hat closed, pedal, open
  49: [-2, "x"], 57: [-2, "x"], 55: [-2, "x"], 52: [-3, "x"], // crashes, splash, china
  51: [0, "x"], 59: [0, "x"], 53: [0, "diamond"], // ride, ride bell
  54: [3, "triangle"], 56: [0, "triangle"], // tambourine, cowbell
};
const drumPlace = (key: number): [number, Head] => DRUM_PLACE[key] ?? [4, "fill"];
const isDrums = (tr: ScoreTrack) => tr.instrument === "drums";

const NAMES = ["C", "D♭", "D", "E♭", "E", "F", "G♭", "G", "A♭", "A", "B♭", "B"];
const stringName = (p: number) => NAMES[((p % 12) + 12) % 12];

/** Natural width of a beat's slot: longer notes get more room, but not in proportion. */
const slot = (tk: number) => 18 + 24 * Math.sqrt(tk / 960);

type BeatBox = { i: number; tick: number; ticks: number; x: number; w: number; b: Beat };
type BarBox = { m: number; x: number; w: number; lead: number; timeSig: boolean; beats: BeatBox[] };
/** One part's staff in a system. `y` is where its block starts and `top` the room above the
 * strings, made of the rows it needs: sections and chord names, ending brackets, P.M. and let
 * ring, then bends and bar numbers. `head` for the first staff of the system, which carries the
 * sections, endings, tempo and bar numbers. */
type Staff = {
  ti: number;
  tr: ScoreTrack;
  y: number;
  top: number;
  h: number;
  /** The height of the strings (or the drum lines), and the room under them. */
  staff: number;
  below: number;
  bars: BarBox[];
  head: boolean;
  /** The part's name, beside the first bar, when several parts share the page. */
  label?: string;
  names: boolean;
  chords: boolean;
  alt: boolean;
  pm: boolean;
  ring: boolean;
  whammy: boolean;
};
/** A line of bars: the staves of the parts shown, one under another, their bars and beats lined up. */
type System = { y: number; h: number; staves: Staff[] };
type Layout = { systems: System[]; height: number; where: Map<number, [number, number]> };
type Part = { ti: number; tr: ScoreTrack; label?: string };

function layout(score: Score, shown: Part[], width: number): Layout {
  let y = 0;
  const W = Math.max(200, width - 2 * MARGIN);
  // natural sizes: the beats of every part shown, on the ticks where any of them starts a beat
  const nat = score.bars.map((mb, m) => {
    const prev = score.bars[m - 1];
    const timeSig = !prev || prev.num !== mb.num || prev.den !== mb.den;
    const len = barTicks(mb);
    const per = shown.map(({ tr }) => {
      const beats: BeatBox[] = [];
      let tick = 0;
      (tr.bars[m]?.beats ?? []).forEach((b, i) => {
        const tk = ticks(b.dur);
        beats.push({ i, tick, ticks: tk, x: 0, w: 0, b });
        tick += tk;
      });
      if (!beats.length) beats.push({ i: -1, tick: 0, ticks: len, x: 0, w: 0, b: { dur: { value: 1 }, notes: [] } as Beat });
      return beats;
    });
    const starts = [...new Set(per.flat().map((b) => b.tick))].sort((a, b) => a - b);
    const end = Math.max(len, ...per.map((bs) => bs[bs.length - 1].tick + bs[bs.length - 1].ticks));
    // a stretch between two starts gets the room the beats over it ask for, each its share
    const seg = starts.map((t0, j) => {
      const t1 = starts[j + 1] ?? end;
      let w = 0;
      for (const bs of per) {
        for (const b of bs) {
          if (b.tick <= t0 && t0 < b.tick + b.ticks) w = Math.max(w, (slot(b.ticks) * Math.min(t1, b.tick + b.ticks) - slot(b.ticks) * t0) / b.ticks);
        }
      }
      return w || slot(t1 - t0);
    });
    // room for grace notes and strums: from the stretch before, or before the first beat
    let graceLead = 0;
    starts.forEach((t0, j) => {
      let room = 0;
      for (const bs of per) {
        const b = bs.find((x) => x.tick === t0);
        if (b) room = Math.max(room, (b.b.notes?.some((n) => n.grace) ? GRACE : 0) + (b.b.stroke && b.b.notes?.length ? STRUM : 0));
      }
      if (!room) return;
      if (j > 0) seg[j - 1] += room;
      else graceLead = room;
    });
    const segX: number[] = [];
    let acc = 0;
    for (const w of seg) {
      segX.push(acc);
      acc += w;
    }
    const lead = (timeSig ? TIMESIG : 0) + (mb.repeatOpen ? REPEAT : 0) + graceLead;
    const content = acc;
    const fixed = lead + PAD_L + PAD_R + (mb.repeatClose ? REPEAT : 0);
    return { m, timeSig, per, starts, segX, lead, content, fixed };
  });
  // systems: fill greedily, then stretch the beats to the width
  const systems: System[] = [];
  let row: typeof nat = [];
  let used = CLEF;
  const flush = (last: boolean) => {
    if (!row.length) return;
    const content = row.reduce((s, b) => s + b.content, 0);
    const fixed = CLEF + row.reduce((s, b) => s + b.fixed, 0);
    const fill = (fixed + content) / W;
    const k = last && fill < 0.7 ? 1 : Math.max(0.5, (W - fixed) / content);
    // each part's bars, at the same places
    const barsOf = shown.map(() => [] as BarBox[]);
    let x = MARGIN + CLEF;
    for (const r of row) {
      const base = r.lead + PAD_L;
      const at = (tick: number) => {
        const j = r.starts.findIndex((t0) => t0 >= tick);
        return j < 0 ? r.content : r.segX[j];
      };
      const w = base + r.content * k + PAD_R + (score.bars[r.m].repeatClose ? REPEAT : 0);
      r.per.forEach((bs, p) => {
        const beats = bs.map((b) => {
          const x0 = at(b.tick);
          return { ...b, x: base + x0 * k, w: (at(b.tick + b.ticks) - x0) * k };
        });
        barsOf[p].push({ m: r.m, x, w, lead: r.lead, timeSig: r.timeSig, beats });
      });
      x += w;
    }
    const sy = y;
    const staves: Staff[] = shown.map((part, p) => {
      const bars = barsOf[p];
      const drums = isDrums(part.tr);
      const head = p === 0;
      const notes = bars.flatMap((b) => b.beats.flatMap((x) => x.b.notes ?? []));
      const names = head && (systems.length === 0 || bars.some((b) => !!score.bars[b.m].section));
      const chords = bars.some((b) => b.beats.some((x) => !!x.b.text));
      const alt = head && bars.some((b) => !!score.bars[b.m].alternate);
      const pm = notes.some((x) => x.palmMute);
      const ring = notes.some((x) => x.letRing);
      const whammy = !drums && bars.some((b) => b.beats.some((x) => !!x.b.whammy));
      const top =
        22 + (names ? 24 : 0) + (chords ? 15 : 0) + (alt ? 13 : 0) + (pm ? 10 : 0) + (ring ? 10 : 0) + (whammy ? WHAMMY : 0) + (drums ? DRUM_STEMS - 10 : 0);
      const staff = drums ? 4 * LINE : (part.tr.strings.length - 1) * S;
      const below = drums ? DRUM_BELOW : BELOW;
      const st: Staff = { ti: part.ti, tr: part.tr, y, top, h: top + staff + below, staff, below, bars, head, label: part.label, names, chords, alt, pm, ring, whammy };
      y += st.h;
      return st;
    });
    y += GAP;
    systems.push({ y: sy, h: y - sy, staves });
    row = [];
    used = CLEF;
  };
  for (const r of nat) {
    const w = r.fixed + r.content;
    if (row.length && used + w > W) flush(false);
    // a time signature at the start of a system is shown anyway
    row.push(r);
    used += w;
  }
  flush(true);
  const where = new Map<number, [number, number]>();
  systems.forEach((s, si) => s.staves[0]?.bars.forEach((b, bi) => where.set(b.m, [si, bi])));
  return { systems, height: y, where };
}

/** The staff of a part in a system, if it is shown. */
const staffOf = (s: System, ti: number) => s.staves.find((x) => x.ti === ti);

/** x of a tick inside a laid-out bar (absolute). */
function xAt(bar: BarBox, tick: number): number {
  const beats = bar.beats;
  let k = beats.length - 1;
  for (let i = 0; i < beats.length; i++) {
    if (tick < beats[i].tick + beats[i].ticks) {
      k = i;
      break;
    }
  }
  const b = beats[k];
  const f = Math.max(0, Math.min(1, (tick - b.tick) / Math.max(1, b.ticks)));
  return bar.x + b.x + ANCHOR + f * b.w;
}

/** The tick nearest an x inside a bar: a beat's start when close to one, else on the sixteenth grid. */
function tickNear(bar: BarBox, x: number, len: number): number {
  for (const b of bar.beats) {
    if (Math.abs(bar.x + b.x + ANCHOR - x) <= 8 && b.i >= 0) return b.tick;
  }
  const beats = bar.beats;
  for (const b of beats) {
    const x0 = bar.x + b.x + ANCHOR;
    if (x < x0 + b.w || b === beats[beats.length - 1]) {
      const f = Math.max(0, (x - x0) / Math.max(1, b.w));
      const t = b.tick + f * b.ticks;
      return Math.max(0, Math.min(len - SIXTEENTH, Math.round(t / SIXTEENTH) * SIXTEENTH));
    }
  }
  return 0;
}

function fretText(n: ScoreNote): string {
  if (n.dead) return "x";
  if (n.harmonic) return `<${n.fret}>`;
  if (n.tie || n.ghost) return `(${n.fret})`;
  return String(n.fret);
}

/** A whammy bar's depth in tones, signed: "−½", "−2½", "+½". */
function whammyText(semitones: number): string {
  const tones = Math.round(Math.abs(semitones)) / 2;
  const whole = Math.floor(tones);
  const text = (whole ? String(whole) : "") + (tones - whole ? "½" : "");
  return (semitones < 0 ? "−" : "+") + (text || "0");
}

function bendText(peak: number): string {
  const tones = Math.round(peak * 2) / 4; // semitones → whole tones, to a quarter
  if (Math.abs(tones - 0.5) < 0.13) return "½";
  if (Math.abs(tones - 1) < 0.13) return "full";
  if (Math.abs(tones - 0.25) < 0.13) return "¼";
  return Number.isInteger(tones) ? String(tones) : `${Math.floor(tones)}½`;
}

type Props = {
  score: Score;
  track: number;
  onTrack: (i: number) => void;
  position: number;
  playing: boolean;
  sel: Sel | null;
  /** A place clicked; `extend` when Shift was held (to stretch a selection). */
  onSelect: (s: Sel, extend?: boolean) => void;
  /** Beats picked across, from one place to another (in order), shaded. */
  range?: { from: Sel; to: Sel } | null;
  /** Bars looped (first and last), shaded as the loop is on the song page. */
  loopBars?: [number, number] | null;
  onPrint: () => void;
  /** Per track, the controls shown beside its name in the parts panel (mute, solo…). */
  partControls?: (i: number) => React.ReactNode;
  /** Per track, its colour (that of its stem). */
  colorOf?: (i: number) => string;
  /** Per part, a short line under its name (or a control, such as its sound). */
  partNote?: (i: number) => React.ReactNode;
  /** When the score plays on its own (not over a recording): its bars as played, repeats
   * written out, with their beat times. */
  timeline?: { bar: number; times: number[] }[];
  /** Other parts shown on the page with the one picked, one staff under another. */
  shown?: number[];
  onShown?: (parts: number[]) => void;
};

export function ScorePage({ score, track, onTrack, position, playing, sel, onSelect, range, loopBars, onPrint, timeline, partControls, colorOf, partNote, shown, onShown }: Props) {
  const wrap = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    // the room inside the padding
    const inner = () => {
      const cs = getComputedStyle(el);
      return el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    };
    const ro = new ResizeObserver(() => setWidth(inner()));
    ro.observe(el);
    setWidth(inner());
    return () => ro.disconnect();
  }, []);
  // the parts: the fretted tracks, then the drums
  const parts = useMemo(() => [...score.tracks, ...(score.drums ?? [])], [score.tracks, score.drums]);
  const ti = Math.min(Math.max(0, track), parts.length - 1);
  const tr = parts[ti];
  const drums = !!tr && isDrums(tr);
  const names = useMemo(() => partNames(parts), [parts]);
  // the parts on the page, in order: the one picked and those shown with it
  const onPage = useMemo(() => [...new Set([ti, ...(shown ?? [])])].filter((i) => i >= 0 && i < parts.length).sort((a, b) => a - b), [ti, shown, parts.length]);
  const several = onPage.length > 1;
  const lay = useMemo(
    () => (tr && width ? layout(score, onPage.map((i) => ({ ti: i, tr: parts[i], label: several ? names[i] : undefined })), width) : null),
    [score, tr, width, onPage, parts, names, several],
  );
  const showWith = (i: number) => {
    if (!onShown) return;
    const others = onPage.filter((j) => j !== ti);
    if (i !== ti) onShown(others.includes(i) ? others.filter((j) => j !== i) : [...others, i]);
    else if (others.length) {
      // taking the picked part off the page: the next one shown is picked
      onShown(others.slice(1));
      onTrack(others[0]);
    }
  };

  // where the playhead is: bar, tick, and its system
  const anchored = score.bars.length > 0 && score.bars.every((b) => (b.times?.length ?? 0) === b.num + 1);
  let m = -1;
  let playBar: MasterBar | undefined;
  if (timeline) {
    const p = timeline.find((x) => x.times[0] <= position && position < x.times[x.times.length - 1]);
    if (p && score.bars[p.bar]) {
      m = p.bar;
      playBar = { ...score.bars[p.bar], times: p.times };
    }
  } else if (anchored) {
    m = barAt(score, position);
    playBar = m >= 0 ? score.bars[m] : undefined;
  }
  const at = lay && m >= 0 ? lay.where.get(m) : undefined;
  const sys = at ? at[0] : -1;
  // keep the playing system in view
  useEffect(() => {
    const el = wrap.current;
    if (!el || !lay || sys < 0 || !playing) return;
    const s = lay.systems[sys];
    const top = s.y;
    if (top < el.scrollTop || top + s.h > el.scrollTop + el.clientHeight) {
      el.scrollTo({ top: Math.max(0, top - el.clientHeight * 0.25), behavior: "smooth" });
    }
  }, [sys, playing, lay]);

  const pick = (e: React.PointerEvent<SVGSVGElement>, si: number) => {
    if (!lay || !tr) return;
    const sys_ = lay.systems[si];
    const r = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top + sys_.y;
    // the staff clicked: the one whose block holds the place
    const s = sys_.staves.find((st) => y < st.y + st.h) ?? sys_.staves[sys_.staves.length - 1];
    const bar = s.bars.find((b) => x >= b.x && x < b.x + b.w) ?? (x < s.bars[0].x ? s.bars[0] : undefined);
    if (!bar) return;
    const sy = y - s.y - s.top;
    const string = isDrums(s.tr) ? 1 : Math.max(1, Math.min(s.tr.strings.length, Math.round(sy / S) + 1));
    if (s.ti !== ti) {
      // the part picked moves to the staff clicked; the one picked before stays on the page
      onShown?.(onPage.filter((j) => j !== s.ti));
      onTrack(s.ti);
    }
    onSelect({ track: s.ti, bar: bar.m, tick: tickNear(bar, x, barTicks(score.bars[bar.m])), string }, e.shiftKey);
  };

  // for the fretboard: the notes sounding now and the rest of their bar, or, stopped with a
  // place picked on the page, the notes there
  const picked = !playing && sel && sel.track === ti ? sel : null;
  const sounding = useMemo(() => {
    if (!tr || drums) return null;
    let bar_: number;
    let tick: number;
    if (picked) [bar_, tick] = [picked.bar, picked.tick];
    else if (m >= 0 && playBar) [bar_, tick] = [m, tickAt(playBar, position)];
    else return null;
    const m_ = bar_;
    let now: ScoreNote[] = [];
    let at = 0;
    for (const b of tr.bars[m_]?.beats ?? []) {
      const len = ticks(b.dur);
      if (tick >= at && tick < at + len) now = b.notes ?? [];
      at += len;
    }
    const bar = (tr.bars[m_]?.beats ?? []).flatMap((b) => b.notes ?? []);
    return { now, bar };
  }, [tr, drums, m, playBar, position, picked?.bar, picked?.tick]);

  return (
    <div className="score-view">
      <div className="score-main">
        <div className="score-page-body" ref={wrap}>
          <div className="score-page-print-title">
            <h1>{score.title}</h1>
            {score.artist && <p>{score.artist}</p>}
            {tr && <p>{onPage.map((i) => names[i]).join(", ")}</p>}
            {score.source && <p className="source">{t("Tab from {site}: {artist} – {title}", { site: score.source.site, artist: score.source.artist, title: score.source.title })}</p>}
          </div>
          {tr && !drums && <ChordStrip track={tr} />}
          {lay && tr && (
            <div className="score-page-sheet" style={{ height: lay.height }}>
              {lay.systems.map((s, si) => {
                return (
                  <svg
                    key={si}
                    className={`score-system${playing && sys >= 0 && si !== sys ? " later" : ""}`}
                    width={width}
                    height={s.h}
                    viewBox={`0 ${s.y} ${width} ${s.h}`}
                    onPointerDown={(e) => pick(e, si)}
                  >
                    {several && (
                      // the staves of a line, held together on the left
                      <line
                        className="sp-brace"
                        x1={MARGIN - 4}
                        x2={MARGIN - 4}
                        y1={s.staves[0].y + s.staves[0].top}
                        y2={s.staves[s.staves.length - 1].y + s.staves[s.staves.length - 1].top + s.staves[s.staves.length - 1].staff}
                      />
                    )}
                    {s.staves.map((st) => (
                      <SystemView key={st.ti} s={st} score={score} tr={st.tr} staff={st.staff} width={width} first={si === 0} focus={several && st.ti === ti} />
                    ))}
                  </svg>
                );
              })}
              <Overlay lay={lay} playBar={playBar} position={position} m={m} sel={sel} range={range ?? null} loopBars={loopBars ?? null} width={width} />
            </div>
          )}
        </div>
        <aside className="score-parts">
          <h3>{t("Parts")}</h3>
          <div className="score-part-list" role="tablist" aria-label={t("Tracks")}>
            {parts.map((x, i) => (
              <div
                key={i}
                role="tab"
                tabIndex={0}
                aria-selected={i === ti}
                className={`score-part${i === ti ? " on" : ""}`}
                style={{ "--c": colorOf?.(i) ?? "var(--s-guitar)" } as React.CSSProperties}
                onClick={() => {
                  // a part picked from the list is shown alone
                  onShown?.([]);
                  onTrack(i);
                }}
                onKeyDown={(e) => {
                  if (e.key !== "Enter" && e.key !== " ") return;
                  onShown?.([]);
                  onTrack(i);
                }}
              >
                <i className="dot" />
                <div className="score-part-name">
                  <b title={x.name && x.name !== names[i] ? t("Called “{name}” in the file", { name: x.name }) : undefined}>{names[i]}</b>
                  <small onClick={(e) => e.stopPropagation()}>{partNote?.(i) ?? (isDrums(x) ? t("Drum kit") : x.strings.slice().reverse().map(stringName).join(" "))}</small>
                </div>
                {(partControls || onShown) && (
                  <div className="score-part-ctl" onClick={(e) => e.stopPropagation()}>
                    {onShown && parts.length > 1 && (
                      <button
                        className={`ms stack${onPage.includes(i) && several ? " on" : ""}`}
                        aria-pressed={onPage.includes(i) && several}
                        disabled={i === ti && !several}
                        title={onPage.includes(i) && several ? t("Take it off the page") : t("Show it on the page with the others")}
                        onClick={() => showWith(i)}
                      >
                        <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                          <path d="M1 1.5h10M1 4h10M1 8h10M1 10.5h10" />
                        </svg>
                      </button>
                    )}
                    {partControls?.(i)}
                  </div>
                )}
              </div>
            ))}
          </div>
          <div className="score-parts-foot">
            {tr && !drums && (
              <p className="score-tuning">
                {t("Tuning")} <b>{tr.strings.slice().reverse().map(stringName).join(" ")}</b>
                {tr.capo ? ` · ${t("capo {n}", { n: tr.capo })}` : ""}
              </p>
            )}
            <button className="quiet" onClick={onPrint} title={t("Print the page, or save it as a PDF")}>
              {t("Print…")}
            </button>
          </div>
        </aside>
      </div>
      {tr && !drums && <Fretboard track={tr} now={sounding?.now ?? []} bar={sounding?.bar ?? []} color={colorOf?.(ti) ?? "var(--s-guitar)"} />}
    </div>
  );
}

/** A neck with the notes sounding now (filled) and the rest of the bar (rings). */
function Fretboard({ track, now, bar, color }: { track: ScoreTrack; now: ScoreNote[]; bar: ScoreNote[]; color: string }) {
  useLang();
  const wrap = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  const [hidden, setHiddenState] = useState(() => localStorage.getItem("prisjam.fretboardHidden") === "1");
  const setHidden = (h: boolean) => {
    localStorage.setItem("prisjam.fretboardHidden", h ? "1" : "0");
    setHiddenState(h);
  };
  // a short window: strings closer together, so the page keeps its room
  const short = useMedia("(max-height: 860px)");
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const inner = () => {
      const cs = getComputedStyle(el);
      return el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    };
    const ro = new ResizeObserver(() => setW(inner()));
    ro.observe(el);
    setW(inner());
    return () => ro.disconnect();
  }, [hidden]);
  if (hidden) {
    return (
      <button className="fretboard-show quiet" onClick={() => setHidden(false)}>
        {t("Show the fretboard")}
      </button>
    );
  }
  const n = track.strings.length;
  const frets = Math.min(24, Math.max(15, track.frets || 22));
  const shown = Math.min(frets, Math.max(15, ...bar.map((x) => x.fret + 1)));
  const gap = short ? 10 : 12;
  const x0 = 52;
  const y0 = short ? 9 : 12;
  const fw = Math.max(100, w - x0 - 4);
  const xOf = (f: number) => x0 + (fw * (f - 0.5)) / shown;
  const lineX = (k: number) => x0 + (fw * k) / shown;
  const yOf = (s: number) => y0 + (s - 1) * gap;
  const parts: React.ReactNode[] = [];
  for (let k = 0; k <= shown; k++) {
    parts.push(<line key={`f${k}`} className={k === 0 ? "fb-nut" : "fb-fret"} x1={lineX(k)} x2={lineX(k)} y1={y0} y2={yOf(n)} />);
  }
  for (let s = 1; s <= n; s++) {
    parts.push(<line key={`s${s}`} className="fb-string" x1={x0} x2={x0 + fw} y1={yOf(s)} y2={yOf(s)} style={{ strokeWidth: 0.7 + (s - 1) * 0.25 }} />);
    parts.push(
      <text key={`n${s}`} className="fb-label" x={x0 - 34} y={yOf(s) + 3.5} textAnchor="middle">
        {stringName(track.strings[s - 1])}
      </text>,
    );
  }
  const mid = y0 + ((n - 1) * gap) / 2;
  for (const k of [3, 5, 7, 9, 15, 17, 19, 21]) if (k <= shown) parts.push(<circle key={`d${k}`} className="fb-dot" cx={xOf(k)} cy={mid} r={3.2} />);
  if (12 <= shown) parts.push(<circle key="d12a" className="fb-dot" cx={xOf(12)} cy={mid - gap} r={3.2} />, <circle key="d12b" className="fb-dot" cx={xOf(12)} cy={mid + gap} r={3.2} />);
  for (const k of [3, 5, 7, 9, 12, 15, 17, 19, 21, 24]) {
    if (k <= shown) {
      parts.push(
        <text key={`l${k}`} className="fb-label" x={xOf(k)} y={yOf(n) + 15} textAnchor="middle">
          {k}
        </text>,
      );
    }
  }
  const at = (x: ScoreNote) => (x.fret === 0 ? x0 - 12 : xOf(x.fret));
  const key = (x: ScoreNote) => `${x.string}.${x.fret}`;
  const lit = new Set(now.filter((x) => !x.dead && !x.tie).map(key));
  for (const x of bar) {
    if (x.dead || lit.has(key(x)) || x.fret > shown) continue;
    parts.push(<circle key={`r${key(x)}`} className="fb-ring" cx={at(x)} cy={yOf(x.string)} r={7} style={{ stroke: color }} />);
  }
  for (const x of now) {
    if (x.dead || x.fret > shown) continue;
    parts.push(
      <g key={`o${key(x)}`}>
        <circle cx={at(x)} cy={yOf(x.string)} r={8.5} style={{ fill: color }} />
        <text className="fb-on" x={at(x)} y={yOf(x.string) + 3.6} textAnchor="middle">
          {x.fret}
        </text>
      </g>,
    );
  }
  return (
    <div className="fretboard" ref={wrap}>
      <button className="fretboard-hide quiet icon" onClick={() => setHidden(true)} title={t("Hide the fretboard")} aria-label={t("Hide the fretboard")}>
        ×
      </button>
      {w > 0 && (
        <svg width={w} height={y0 + (n - 1) * gap + 22} aria-hidden="true">
          {parts}
        </svg>
      )}
    </div>
  );
}

/** The playhead and the picked note, over the page. */
function Overlay({
  lay,
  playBar,
  position,
  m,
  sel,
  range,
  loopBars,
  width,
}: {
  lay: Layout;
  playBar?: MasterBar;
  position: number;
  m: number;
  sel: Sel | null;
  range: { from: Sel; to: Sel } | null;
  loopBars: [number, number] | null;
  width: number;
}) {
  const parts: React.ReactNode[] = [];
  /** A bar of a system: its staves and where it is. */
  const place = (mb: number) => {
    const at = lay.where.get(mb);
    return at ? { s: lay.systems[at[0]], bi: at[1] } : null;
  };
  if (loopBars) {
    for (let mb = loopBars[0]; mb <= loopBars[1]; mb++) {
      const p = place(mb);
      if (!p) continue;
      for (const st of p.s.staves) {
        const bar = st.bars[p.bi];
        parts.push(<rect key={`l${mb}.${st.ti}`} className="sp-loop" x={bar.x} y={st.y + st.top - 9} width={bar.w} height={st.staff + 18} />);
      }
    }
  }
  if (range) {
    for (let mb = range.from.bar; mb <= range.to.bar; mb++) {
      const p = place(mb);
      const st = p && staffOf(p.s, range.from.track);
      if (!p || !st) continue;
      const bar = st.bars[p.bi];
      const x0 = mb === range.from.bar ? xAt(bar, range.from.tick) - 10 : bar.x;
      const x1 = mb === range.to.bar ? xAt(bar, range.to.tick) + 10 : bar.x + bar.w;
      parts.push(<rect key={`r${mb}`} className="sp-range" x={x0} y={st.y + st.top - 9} width={Math.max(4, x1 - x0)} height={st.staff + 18} rx={3} />);
    }
  }
  if (m >= 0 && playBar) {
    const p = place(m);
    if (p) {
      const first = p.s.staves[0];
      const last = p.s.staves[p.s.staves.length - 1];
      const x = xAt(first.bars[p.bi], tickAt(playBar, position));
      for (const st of p.s.staves) {
        const bar = st.bars[p.bi];
        parts.push(<rect key={`bar${st.ti}`} className="sp-now-bar" x={bar.x} y={st.y + st.top - 6} width={bar.w} height={st.staff + 12} />);
      }
      parts.push(<line key="head" className="sp-playhead" x1={x} x2={x} y1={first.y + first.top - 10} y2={last.y + last.top + last.staff + last.below - 4} />);
    }
  }
  if (sel) {
    const p = place(sel.bar);
    const st = p && staffOf(p.s, sel.track);
    if (p && st) {
      const bar = st.bars[p.bi];
      const x = xAt(bar, sel.tick);
      const onBeat = bar.beats.some((b) => b.i >= 0 && Math.abs(b.tick - sel.tick) < 1);
      const y = st.y + st.top + (sel.string - 1) * S;
      parts.push(<rect key="sel" className={`sp-sel${onBeat ? "" : " off"}`} x={x - 9} y={y - 7.5} width={18} height={15} rx={3} />);
    }
  }
  return (
    <svg className="score-overlay" width={width} height={lay.height} aria-hidden="true">
      {parts}
    </svg>
  );
}

/** `focus` marks the part picked when several are shown. */
type SysProps = { s: Staff; score: Score; tr: ScoreTrack; staff: number; width: number; first: boolean; focus: boolean };

const SystemView = memo(function SystemView(props: SysProps) {
  return isDrums(props.tr) ? <DrumSystem {...props} /> : <TabSystem {...props} />;
});

const TabSystem = function TabSystem(props: SysProps) {
  const { s, score, tr, staff, width } = props;
  const n = tr.strings.length;
  const top = s.y + s.top;
  // rows over the strings, from the strings up
  const overY = top - 9;
  const pmY = top - 23;
  const ringY = pmY - (s.pm ? 10 : 0);
  const whammyY = ringY - (s.ring ? 10 : 0) - 5;
  const altY = top - 20 - (s.pm ? 10 : 0) - (s.ring ? 10 : 0) - (s.whammy ? WHAMMY : 0) - 11;
  const bottom = top + staff;
  const yOf = (str: number) => top + (str - 1) * S;
  const out: React.ReactNode[] = [];
  const x0 = MARGIN;
  const x1 = s.bars.length ? s.bars[s.bars.length - 1].x + s.bars[s.bars.length - 1].w : width - MARGIN;

  // strings and the TAB clef
  for (let k = 1; k <= n; k++) out.push(<line key={`s${k}`} className="sp-string" x1={x0} x2={x1} y1={yOf(k)} y2={yOf(k)} />);
  out.push(<line key="open" className="sp-barline" x1={x0} x2={x0} y1={top} y2={bottom} />);
  const clefY = top + staff / 2;
  ["T", "A", "B"].forEach((c, i) => (
    out.push(
      <text key={`c${i}`} className="sp-clef" x={x0 + 10} y={clefY + (i - 1) * Math.min(13, staff / 3)} dominantBaseline="central" textAnchor="middle">
        {c}
      </text>,
    )
  ));
  out.push(...heading(props, x0, top));

  // every note of the system, for hammer-on and slide lines to the next note on the string
  type At = { x: number; bar: number; beat: number; n: ScoreNote };
  const byString = new Map<number, At[]>();

  s.bars.forEach((bar) => {
    const mb = score.bars[bar.m];
    const bx = bar.x;
    out.push(...barFrame(s, score, bar, props.first, x0, top, staff, altY));

    // beats
    const pm: [number, number][] = [];
    const ring: [number, number][] = [];
    bar.beats.forEach((b) => {
      const x = bx + b.x + ANCHOR;
      if (b.b.text) {
        out.push(
          <text key={`tx${bar.m}.${b.i}`} className="sp-chord" x={x} y={s.y + 14 + (s.names ? 24 : 0)} textAnchor="middle">
            {b.b.text}
          </text>,
        );
      }
      const wb = b.b.whammy;
      if (wb && b.b.notes?.length) {
        // the bar's curve over the beat, its deepest point in tones over its start
        const len = Math.max(12, b.w - 6);
        const wy = (st: number) => whammyY - Math.max(-6, Math.min(6, st * 1.5));
        const d = wb.points.map((p, k) => `${k ? "L" : "M"}${x + p.at * len} ${wy(p.semitones)}`).join(" ");
        const deepest = wb.points.reduce((m, p) => (Math.abs(p.semitones) > Math.abs(m) ? p.semitones : m), 0);
        out.push(
          <g key={`wb${bar.m}.${b.i}`} className="sp-whammy">
            <title>{t("Whammy bar")}</title>
            <line className="base" x1={x} x2={x + len} y1={whammyY} y2={whammyY} />
            <path d={d} />
            <text className="sp-tiny" x={x - 1} y={whammyY - 6}>
              {whammyText(deepest)}
            </text>
          </g>,
        );
      }
      const struck = (b.b.notes ?? []).filter((q) => !q.tie && q.string >= 1 && q.string <= n);
      if (b.b.stroke && struck.length) {
        // a strum: an arrow left of the chord the way the hand goes, up the staff for a down strum
        const ys = struck.map((q) => yOf(q.string));
        const top = Math.min(...ys) - 6;
        const bot = Math.max(...ys) + 6;
        const half = Math.max(...struck.map((q) => (5.4 * fretText(q).length + 3) / 2));
        const ax = x - half - 3 - (struck.some((q) => q.grace) ? GRACE : 0);
        const up = b.b.stroke.up;
        const tip = up ? bot : top;
        const d = up ? -1 : 1;
        out.push(
          <path key={`sk${bar.m}.${b.i}`} className="sp-strum" d={`M${ax} ${top} L${ax} ${bot} M${ax - 2.5} ${tip + d * 4} L${ax} ${tip} L${ax + 2.5} ${tip + d * 4}`}>
            <title>{up ? t("Up strum") : t("Down strum")}</title>
          </path>,
        );
      }
      for (const note of b.b.notes ?? []) {
        if (note.string < 1 || note.string > n) continue;
        const y = yOf(note.string);
        const txt = fretText(note);
        const w = 5.4 * txt.length + 3;
        out.push(<rect key={`nb${bar.m}.${b.i}.${note.string}`} className="sp-notebg" x={x - w / 2} y={y - 6} width={w} height={12} />);
        out.push(
          <text
            key={`n${bar.m}.${b.i}.${note.string}`}
            className={`sp-fret${note.tie ? " tie" : ""}${note.ghost ? " ghost" : ""}`}
            x={x}
            y={y}
            dominantBaseline="central"
            textAnchor="middle"
          >
            {txt}
          </text>,
        );
        if (note.grace) {
          // the grace note: small, just before, tied in by its slur or slide
          const g = note.grace;
          const gt = g.dead ? "x" : String(g.fret);
          const gx = x - w / 2 - 2 - 2.6 * gt.length;
          const gk = `${bar.m}.${b.i}.${note.string}`;
          out.push(
            <rect key={`gb${gk}`} className="sp-notebg" x={gx - 2.6 * gt.length - 1} y={y - 5} width={5.2 * gt.length + 2} height={10} />,
            <text key={`g${gk}`} className="sp-grace" x={gx} y={y} dominantBaseline="central" textAnchor="middle">
              {gt}
            </text>,
          );
          if (g.into === "hammer" || g.into === "bend")
            out.push(<path key={`gs${gk}`} className="sp-slur" d={`M${gx} ${y - 6} Q${(gx + x) / 2} ${y - 11} ${x - 1} ${y - 7}`} />);
          else if (g.into === "slide") {
            const up = note.fret >= g.fret;
            out.push(<line key={`gs${gk}`} className="sp-slide" x1={gx + 3} x2={x - w / 2} y1={y + (up ? 2 : -2)} y2={y + (up ? -2 : 2)} />);
          }
        }
        const list = byString.get(note.string) ?? [];
        list.push({ x, bar: bar.m, beat: b.i, n: note });
        byString.set(note.string, list);
        // over the strings: bends, vibrato, accents
        const row = overY;
        if (note.bend) {
          const peak = Math.max(...note.bend.points.map((p) => p.semitones));
          const last = note.bend.points[note.bend.points.length - 1]?.semitones ?? peak;
          const fromY = y - 4;
          const toY = row + 1;
          out.push(
            <path key={`bd${bar.m}.${b.i}.${note.string}`} className="sp-bend" d={`M${x + 5} ${fromY} Q${x + 11} ${fromY} ${x + 11} ${toY + 4}`} />,
            <path key={`ba${bar.m}.${b.i}.${note.string}`} className="sp-arrow" d={`M${x + 8.5} ${toY + 5} L${x + 11} ${toY} L${x + 13.5} ${toY + 5} Z`} />,
            <text key={`bt${bar.m}.${b.i}.${note.string}`} className="sp-small" x={x + 11} y={toY - 3} textAnchor="middle">
              {bendText(peak) + (last < peak - 0.3 ? "↓" : "")}
            </text>,
          );
        }
        if (note.vibrato) {
          const len = Math.max(10, b.w - 6);
          let d = `M${x - 3} ${row}`;
          for (let k = 0; k * 6 < len; k++) d += ` q1.5 -3 3 0 q1.5 3 3 0`;
          out.push(<path key={`v${bar.m}.${b.i}.${note.string}`} className="sp-vibrato" d={d} />);
        }
        if (note.palmMute) pm.push([x, x + b.w]);
        if (note.letRing) ring.push([x, x + b.w]);
      }
      if (b.b.notes?.some((x) => x.accent)) {
        out.push(
          <text key={`ac${bar.m}.${b.i}`} className="sp-small" x={x} y={overY - 2} textAnchor="middle">
            {">"}
          </text>,
        );
      }
      if (b.b.notes?.some((x) => x.staccato)) out.push(<circle key={`st${bar.m}.${b.i}`} className="sp-dot" cx={x} cy={bottom + 3.5} r={1.3} />);
      // tremolo picking: slashes across the stem, one for eighths, two for 16ths, three for 32nds
      const trem = b.b.notes?.find((x) => x.tremolo)?.tremolo;
      if (trem) {
        const k = trem >= 32 ? 3 : trem >= 16 ? 2 : 1;
        for (let j = 0; j < k; j++) {
          const ty = bottom + 13 + j * 4;
          out.push(<line key={`tr${bar.m}.${b.i}.${j}`} className="sp-tremolo" x1={x - 3.5} x2={x + 3.5} y1={ty + 1.5} y2={ty - 1.5} />);
        }
      }
    });
    out.push(...runs(`pm${bar.m}`, pm, "P.M.", pmY));
    out.push(...runs(`lr${bar.m}`, ring, "let ring", ringY));
    out.push(...rhythm(`r${bar.m}`, bar, mb, { from: () => bottom + 7, end: bottom + 27, up: false, restY: bottom + 17 }));
  });

  // hammer-ons and slides: to the next note on the same string in this system
  byString.forEach((list, str) => {
    const y = yOf(str);
    list.forEach((a, k) => {
      const next = list[k + 1];
      const key = `${a.bar}.${a.beat}.${str}`;
      if (a.n.hammer) {
        const xEnd = next ? next.x : a.x + 22;
        const up = next ? next.n.fret >= a.n.fret : true;
        const mid = (a.x + xEnd) / 2;
        out.push(
          <path key={`h${key}`} className="sp-slur" d={`M${a.x + 3} ${y - 7} Q${mid} ${y - 15} ${xEnd - 3} ${y - 7}`} />,
          <text key={`ht${key}`} className="sp-tiny" x={mid} y={y - 14} textAnchor="middle">
            {up ? "h" : "p"}
          </text>,
        );
      }
      const sl = a.n.slide;
      if (sl === "shift" || sl === "legato") {
        const xEnd = next ? next.x - 7 : a.x + 18;
        const rising = next ? next.n.fret > a.n.fret : true;
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x + 7} x2={xEnd} y1={y + (rising ? 3 : -3)} y2={y + (rising ? -3 : 3)} />);
      } else if (sl === "outDown" || sl === "outUp") {
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x + 7} x2={a.x + 15} y1={y + (sl === "outUp" ? 3 : -3)} y2={y + (sl === "outUp" ? -3 : 3)} />);
      } else if (sl === "inFromBelow" || sl === "inFromAbove") {
        out.push(<line key={`sl${key}`} className="sp-slide" x1={a.x - 15} x2={a.x - 7} y1={y + (sl === "inFromBelow" ? 3 : -3)} y2={y + (sl === "inFromBelow" ? -3 : 3)} />);
      }
    });
  });

  return <g>{out}</g>;
};

/** A drum part's system: five lines, each note at its drum's place with its notehead, stems up
 * to beams over the staff. */
function DrumSystem(props: SysProps) {
  const { s, score, staff, width } = props;
  const top = s.y + s.top;
  const bottom = top + staff;
  const altY = top - DRUM_STEMS - 14;
  const beamY = top - DRUM_STEMS + 8;
  const out: React.ReactNode[] = [];
  const x0 = MARGIN;
  const x1 = s.bars.length ? s.bars[s.bars.length - 1].x + s.bars[s.bars.length - 1].w : width - MARGIN;
  const yOf = (step: number) => top + step * HALF;
  for (let k = 0; k < 5; k++) out.push(<line key={`l${k}`} className="sp-string" x1={x0} x2={x1} y1={top + k * LINE} y2={top + k * LINE} />);
  out.push(<line key="open" className="sp-barline" x1={x0} x2={x0} y1={top} y2={bottom} />);
  // the percussion clef: two thick bars
  out.push(<rect key="c1" className="sp-perc" x={x0 + 7} y={top + LINE} width={3} height={2 * LINE} />, <rect key="c2" className="sp-perc" x={x0 + 13} y={top + LINE} width={3} height={2 * LINE} />);
  out.push(...heading(props, x0, top));
  s.bars.forEach((bar) => {
    const mb = score.bars[bar.m];
    out.push(...barFrame(s, score, bar, props.first, x0, top, staff, altY));
    const lowest = new Map<BeatBox, number>();
    bar.beats.forEach((b) => {
      const x = bar.x + b.x + ANCHOR;
      if (b.b.text) {
        out.push(
          <text key={`tx${bar.m}.${b.i}`} className="sp-chord" x={x} y={s.y + 14 + (s.names ? 24 : 0)} textAnchor="middle">
            {b.b.text}
          </text>,
        );
      }
      const notes = b.b.notes ?? [];
      if (!notes.length) return;
      // noteheads left of the stem; two on neighbouring steps would overlap, so the upper goes right
      const steps = [...new Set(notes.map((n) => drumPlace(n.fret)[0]))].sort((p, q) => q - p);
      lowest.set(b, yOf(steps[0]));
      const shifted = new Set<number>();
      steps.forEach((st, k) => {
        if (k > 0 && steps[k - 1] - st === 1 && !shifted.has(steps[k - 1])) shifted.add(st);
      });
      const drawn = new Set<number>();
      for (const n of notes) {
        const [step, head] = drumPlace(n.fret);
        if (drawn.has(step)) continue;
        drawn.add(step);
        const cx = x - 3.6 + (shifted.has(step) ? 7.2 : 0);
        const cy = yOf(step);
        const k = `n${bar.m}.${b.i}.${step}`;
        // ledger lines above and below the staff
        for (let l = -2; l >= step; l -= 2) out.push(<line key={`${k}la${l}`} className="sp-ledger" x1={cx - 6} x2={cx + 6} y1={yOf(l)} y2={yOf(l)} />);
        for (let l = 10; l <= step; l += 2) out.push(<line key={`${k}lb${l}`} className="sp-ledger" x1={cx - 6} x2={cx + 6} y1={yOf(l)} y2={yOf(l)} />);
        out.push(drumHead(k, head, cx, cy, n.ghost ?? false, b.b.dur.value <= 2));
        if (n.accent) {
          out.push(
            <text key={`${k}ac`} className="sp-small" x={x} y={beamY - 6} textAnchor="middle">
              {">"}
            </text>,
          );
        }
      }
    });
    out.push(...rhythm(`r${bar.m}`, bar, mb, { from: (b) => lowest.get(b) ?? bottom, end: beamY, up: true, restY: top + staff / 2 }));
  });
  return <g>{out}</g>;
}

/** A drum notehead centred at (x, y): filled, a cross, a circled cross (open hi-hat), a diamond
 * or a triangle; ghost notes in brackets, half and whole notes open. */
function drumHead(key: string, head: Head, x: number, y: number, ghost: boolean, open: boolean): React.ReactNode {
  const r = 3.6;
  let shape: React.ReactNode;
  if (head === "x" || head === "ox") {
    shape = (
      <>
        <path className="sp-head-x" d={`M${x - r} ${y - r} L${x + r} ${y + r} M${x - r} ${y + r} L${x + r} ${y - r}`} />
        {head === "ox" && <circle className="sp-head-o" cx={x} cy={y} r={r + 1.6} />}
      </>
    );
  } else if (head === "diamond") {
    shape = <path className="sp-head" d={`M${x} ${y - r - 0.6} L${x + r + 0.6} ${y} L${x} ${y + r + 0.6} L${x - r - 0.6} ${y} Z`} />;
  } else if (head === "triangle") {
    shape = <path className="sp-head" d={`M${x} ${y - r} L${x + r} ${y + r - 0.6} L${x - r} ${y + r - 0.6} Z`} />;
  } else {
    shape = <ellipse className={open ? "sp-head-o" : "sp-head"} cx={x} cy={y} rx={r + 0.6} ry={r - 0.6} transform={`rotate(-20 ${x} ${y})`} />;
  }
  return (
    <g key={key} className={ghost ? "ghost" : undefined}>
      {shape}
      {ghost && (
        <>
          <text className="sp-tiny" x={x - r - 4} y={y} dominantBaseline="central" textAnchor="middle">
            (
          </text>
          <text className="sp-tiny" x={x + r + 4} y={y} dominantBaseline="central" textAnchor="middle">
            )
          </text>
        </>
      )}
    </g>
  );
}

/** The tempo over the first system, the first bar's number, and the part's name when several
 * share the page. */
function heading({ s, score, first, focus }: SysProps, x0: number, top: number): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  if (first && s.head) {
    out.push(
      <text key="tempo" className="sp-tempo" x={x0} y={s.y + 15}>
        {`♩ = ${Math.round(score.tempo)}`}
      </text>,
    );
  }
  const num = s.head && s.bars.length ? String(s.bars[0].m + 1) : "";
  if (num) {
    out.push(
      <text key="num" className="sp-barnum" x={x0 + 1} y={top - 6}>
        {num}
      </text>,
    );
  }
  if (s.label) {
    out.push(
      <text key="label" className={`sp-partname${focus ? " on" : ""}`} x={x0 + 1 + (num ? 6 * num.length + 6 : 0)} y={top - 6}>
        {s.label}
      </text>,
    );
  }
  return out;
}

/** A bar's lines, repeats, time signature, ending bracket and section label, for any staff
 * from `top`, `staff` high. */
function barFrame(s: Staff, score: Score, bar: BarBox, first: boolean, x0: number, top: number, staff: number, altY: number): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const mb = score.bars[bar.m];
  const bx = bar.x;
  const end = bx + bar.w;
  const bottom = top + staff;
  // bar lines and repeats
  if (mb.repeatClose) {
    out.push(<line key={`rc1${bar.m}`} className="sp-barline" x1={end - 4} x2={end - 4} y1={top} y2={bottom} />);
    out.push(<line key={`rc2${bar.m}`} className="sp-barline thick" x1={end - 1} x2={end - 1} y1={top} y2={bottom} />);
    out.push(...dots(`rcd${bar.m}`, end - 8, top, staff));
    if (mb.repeatClose > 2) {
      out.push(
        <text key={`rcn${bar.m}`} className="sp-small" x={end - 2} y={top - 6} textAnchor="end">
          {`×${mb.repeatClose}`}
        </text>,
      );
    }
  } else {
    out.push(<line key={`b${bar.m}`} className="sp-barline" x1={end} x2={end} y1={top} y2={bottom} />);
  }
  if (mb.repeatOpen) {
    out.push(<line key={`ro1${bar.m}`} className="sp-barline thick" x1={bx + 1} x2={bx + 1} y1={top} y2={bottom} />);
    out.push(<line key={`ro2${bar.m}`} className="sp-barline" x1={bx + 4} x2={bx + 4} y1={top} y2={bottom} />);
    out.push(...dots(`rod${bar.m}`, bx + 8, top, staff));
  }
  if (bar.timeSig) {
    const tx = bx + (mb.repeatOpen ? REPEAT : 0) + TIMESIG / 2 + 2;
    out.push(
      <text key={`tn${bar.m}`} className="sp-timesig" x={tx} y={top + staff * 0.28} dominantBaseline="central" textAnchor="middle">
        {mb.num}
      </text>,
      <text key={`td${bar.m}`} className="sp-timesig" x={tx} y={top + staff * 0.72} dominantBaseline="central" textAnchor="middle">
        {mb.den}
      </text>,
    );
  }
  // alternate ending (over the first staff)
  if (mb.alternate && s.alt) {
    const passes = [1, 2, 3, 4, 5, 6, 7, 8].filter((p) => (mb.alternate ?? 0) & (1 << (p - 1)));
    const prev = score.bars[bar.m - 1];
    const startsHere = !prev || prev.alternate !== mb.alternate;
    const y = altY;
    out.push(<path key={`alt${bar.m}`} className="sp-bracket" d={`M${bx + 2} ${startsHere ? y + 8 : y} V${y} H${end - 3}`} />);
    if (startsHere) {
      out.push(
        <text key={`altn${bar.m}`} className="sp-small" x={bx + 5} y={y + 9}>
          {passes.map((p) => `${p}.`).join(" ")}
        </text>,
      );
    }
  }
  // section
  if (mb.section && s.names) {
    const sx = first && bar.m === s.bars[0].m ? Math.max(bx, x0 + 60) : bx;
    const w = 14 + 7 * [...mb.section].length;
    out.push(
      <g key={`sec${bar.m}`} className="sp-section">
        <rect x={sx} y={s.y + 2} width={w} height={19} rx={3} />
        <text x={sx + 7} y={s.y + 15.5}>
          {mb.section}
        </text>
      </g>,
    );
  }

  return out;
}

function dots(key: string, x: number, top: number, staff: number): React.ReactNode[] {
  const mid = top + staff / 2;
  const d = staff < 40 ? HALF : S / 2;
  return [<circle key={`${key}a`} className="sp-dot" cx={x} cy={mid - d} r={1.6} />, <circle key={`${key}b`} className="sp-dot" cx={x} cy={mid + d} r={1.6} />];
}

/** "P.M." or "let ring" with a dashed line over consecutive beats. */
function runs(key: string, spans: [number, number][], label: string, y: number): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const merged: [number, number][] = [];
  for (const [a, b] of spans) {
    const last = merged[merged.length - 1];
    if (last && a <= last[1] + 2) last[1] = Math.max(last[1], b);
    else merged.push([a, b]);
  }
  merged.forEach(([a, b], k) => {
    const tw = label.length * 5 + 4;
    out.push(
      <text key={`${key}t${k}`} className="sp-tiny" x={a - 4} y={y + 3}>
        {label}
      </text>,
    );
    if (b - a > tw + 6) out.push(<line key={`${key}l${k}`} className="sp-dash" x1={a - 4 + tw} x2={b - 6} y1={y} y2={y} />);
  });
  return out;
}

const LEVELS = (value: number) => Math.max(0, Math.round(Math.log2(value / 4))); // 8 → 1 beam, 16 → 2…

/** Where the rhythm goes: under the strings for tab, stems up from the noteheads for drums. */
type Stems = {
  /** Where a beat's stem starts. */
  from: (b: BeatBox) => number;
  /** Where every stem ends, at the beams. */
  end: number;
  up: boolean;
  /** The middle of a rest. */
  restY: number;
};

/** Stems, beams, flags, dots, tuplets and rests. */
function rhythm(key: string, bar: BarBox, mb: MasterBar, st: Stems): React.ReactNode[] {
  const out: React.ReactNode[] = [];
  const { end } = st;
  const dir = st.up ? -1 : 1; // the way the stems go
  const compound = mb.den === 8 && mb.num % 3 === 0 && mb.num > 3;
  const group = compound ? (3 * 3840) / 8 : 960;
  const beats = bar.beats.filter((b) => b.i >= 0);
  const xOf = (b: BeatBox) => bar.x + b.x + ANCHOR;
  const isNote = (b: BeatBox) => (b.b.notes?.length ?? 0) > 0;

  // beam groups: notes of an eighth or shorter within the same beat of the bar
  const groups: BeatBox[][] = [];
  let cur: BeatBox[] = [];
  let curG = -1;
  for (const b of beats) {
    const g = Math.floor(b.tick / group);
    const beamable = isNote(b) && b.b.dur.value >= 8;
    if (!beamable || g !== curG) {
      if (cur.length) groups.push(cur);
      cur = [];
    }
    if (beamable) {
      cur.push(b);
      curG = g;
    } else curG = -1;
  }
  if (cur.length) groups.push(cur);
  const inGroup = new Map<BeatBox, BeatBox[]>();
  groups.forEach((g) => g.forEach((b) => inGroup.set(b, g)));

  for (const b of beats) {
    const x = xOf(b);
    const v = b.b.dur.value;
    const k = `${key}.${b.i}`;
    if (!isNote(b)) {
      out.push(rest(k, x, st.restY, v));
      continue;
    }
    if (v >= 2) {
      const top = st.from(b);
      out.push(<line key={`${k}s`} className="sp-stem" x1={x} x2={x} y1={top} y2={v === 2 && !st.up ? (top + end) / 2 : end} />);
    }
    const g = inGroup.get(b);
    if (v >= 8 && (!g || g.length === 1)) {
      for (let l = 0; l < LEVELS(v); l++) out.push(<path key={`${k}f${l}`} className="sp-flag" d={`M${x} ${end - dir * l * 4} q4 ${-2 * dir} 6 ${-7 * dir}`} />);
    }
    if (b.b.dur.dots) {
      for (let d = 0; d < b.b.dur.dots; d++) out.push(<circle key={`${k}d${d}`} className="sp-dot" cx={x + 4 + d * 3.5} cy={st.up ? st.from(b) : v <= 2 ? (st.from(b) + end) / 2 + 2 : end - 3} r={1.2} />);
    }
  }
  // beams
  groups.forEach((g, gi) => {
    if (g.length < 2) return;
    const k = `${key}.g${gi}`;
    out.push(<line key={`${k}p`} className="sp-beam" x1={xOf(g[0])} x2={xOf(g[g.length - 1])} y1={end} y2={end} />);
    const maxL = Math.max(...g.map((b) => LEVELS(b.b.dur.value)));
    for (let l = 1; l < maxL; l++) {
      const y = end - dir * l * 4;
      g.forEach((b, i) => {
        if (LEVELS(b.b.dur.value) <= l) return;
        const next = g[i + 1];
        const prev = g[i - 1];
        if (next && LEVELS(next.b.dur.value) > l) {
          out.push(<line key={`${k}l${l}.${i}`} className="sp-beam" x1={xOf(b)} x2={xOf(next)} y1={y} y2={y} />);
        } else if (!(prev && LEVELS(prev.b.dur.value) > l)) {
          const dir = next ? 1 : -1;
          out.push(<line key={`${k}l${l}.${i}`} className="sp-beam" x1={xOf(b)} x2={xOf(b) + dir * 6} y1={y} y2={y} />);
        }
      });
    }
  });
  // tuplets: a number under each run of beats with the same tuplet
  let run: BeatBox[] = [];
  const flushRun = () => {
    if (run.length) {
      const tup = run[0].b.dur.tuplet!;
      const x = (xOf(run[0]) + xOf(run[run.length - 1])) / 2;
      out.push(
        <text key={`${key}t${run[0].i}`} className="sp-tiny" x={x} y={st.up ? end - 4 : end + 9} textAnchor="middle">
          {tup[0]}
        </text>,
      );
    }
    run = [];
  };
  for (const b of beats) {
    const tu = b.b.dur.tuplet;
    if (tu && run.length && run[0].b.dur.tuplet![0] === tu[0] && run.reduce((s, x) => s + x.ticks, 0) < (tu[1] * 3840) / b.b.dur.value - 1) run.push(b);
    else {
      flushRun();
      if (tu) run.push(b);
    }
  }
  flushRun();
  return out;
}

function rest(key: string, x: number, mid: number, value: number): React.ReactNode {
  if (value <= 1) return <rect key={key} className="sp-rest" x={x - 4} y={mid - 4} width={8} height={3} />;
  if (value === 2) return <rect key={key} className="sp-rest" x={x - 4} y={mid - 1} width={8} height={3} />;
  if (value === 4) return <path key={key} className="sp-rest-line" d={`M${x - 1} ${mid - 8} l3 4 l-3 3 l3 4 q-4 -1 -2 4`} />;
  const n = LEVELS(value);
  return (
    <g key={key}>
      <line className="sp-rest-line" x1={x + 3} y1={mid - 6} x2={x - 1} y2={mid + 7} />
      {Array.from({ length: n }, (_, i) => (
        <circle key={i} className="sp-rest" cx={x - 0.5 + i * 0.8} cy={mid - 5 + i * 4} r={1.6} />
      ))}
    </g>
  );
}

function useMedia(q: string): boolean {
  const [on, setOn] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const m = window.matchMedia(q);
    const f = () => setOn(m.matches);
    m.addEventListener("change", f);
    return () => m.removeEventListener("change", f);
  }, [q]);
  return on;
}
