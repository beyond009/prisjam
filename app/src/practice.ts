// Practice state for one song (loop, sections, speed, pitch, count-in, speed trainer), saved in
// the song's prefs, plus helpers for snapping times to the beat grid.
import type { Analysis } from "./api";
import { relabel, t } from "./i18n";

export type Loop = { start: number; end: number; on: boolean };
export type Section = { t: number; label: string };
export type Trainer = { on: boolean; from: number; to: number; step: number; every: number };

export type Practice = {
  loop: Loop | null;
  /** Section starts, sorted by time. Each section runs to the next one (or the song's end). */
  sections: Section[];
  /** Sections were found automatically once (so emptying them by hand doesn't bring them back). */
  sectionsFound: boolean;
  /** 1 = as recorded */
  speed: number;
  semitones: number;
  /** Fret of the capo: chords are shown as the shapes to play above it. 0 = none. */
  capo: number;
  countIn: { on: boolean; bars: number };
  trainer: Trainer;
};

export const DEFAULT_PRACTICE: Practice = {
  loop: null,
  sections: [],
  sectionsFound: false,
  speed: 1,
  semitones: 0,
  capo: 0,
  countIn: { on: false, bars: 1 },
  trainer: { on: false, from: 0.7, to: 1, step: 0.05, every: 2 },
};

export const SPEED_MIN = 0.25;
export const SPEED_MAX = 1.5;
export const SPEED_PRESETS = [0.5, 0.6, 0.7, 0.8, 0.9, 1];
/** English; shown and saved translated (t). */
export const SECTION_NAMES = ["Intro", "Verse", "Pre-chorus", "Chorus", "Bridge", "Solo", "Breakdown", "Outro"];

/** A section's name in the language now when the app gave it (found sections, "Part A"; the
 * names offered, "Chorus 2"), whichever language it was saved in; a name typed stays as it is. */
export function sectionName(label: string): string {
  const part = /^(?:Part|段落)\s*([A-Z]\d*)$/.exec(label);
  if (part) return t("Part {letter}", { letter: part[1] });
  const num = /^(.*?)(\s+\d+)?$/.exec(label)!;
  const named = relabel(num[1], SECTION_NAMES);
  return named ? named + (num[2] ?? "") : label;
}

/** The sections, the names the app gave in the language now; the same array when none changes. */
export function localSections(sections: Section[]): Section[] {
  const out = sections.map((s) => {
    const label = sectionName(s.label);
    return label === s.label ? s : { ...s, label };
  });
  return out.some((s, i) => s !== sections[i]) ? out : sections;
}

/** Whatever was saved (possibly by an older version), made whole. */
export function readPractice(raw: unknown): Practice {
  const p = (raw && typeof raw === "object" ? raw : {}) as Partial<Practice>;
  const num = (v: unknown, d: number) => (typeof v === "number" && Number.isFinite(v) ? v : d);
  const loop =
    p.loop && num(p.loop.end, 0) > num(p.loop.start, 0)
      ? { start: p.loop.start, end: p.loop.end, on: !!p.loop.on }
      : null;
  return {
    loop,
    sectionsFound: !!p.sectionsFound,
    sections: Array.isArray(p.sections)
      ? p.sections
          .filter((s) => s && typeof s.t === "number" && typeof s.label === "string")
          .sort((a, b) => a.t - b.t)
      : [],
    speed: clampSpeed(num(p.speed, 1)),
    semitones: Math.max(-12, Math.min(12, Math.round(num(p.semitones, 0)))),
    capo: Math.max(0, Math.min(9, Math.round(num(p.capo, 0)))),
    countIn: { on: !!p.countIn?.on, bars: Math.max(1, Math.min(4, Math.round(num(p.countIn?.bars, 1)))) },
    trainer: { ...DEFAULT_PRACTICE.trainer, ...(p.trainer ?? {}) },
  };
}

export const clampSpeed = (s: number) => Math.round(Math.max(SPEED_MIN, Math.min(SPEED_MAX, s)) * 100) / 100;

export const percent = (s: number) => `${Math.round(s * 100)}%`;

export function semitoneText(n: number): string {
  if (n === 0) return t("Original key");
  const a = Math.abs(n);
  return t(`${n > 0 ? "+" : "−"}{n} ${a === 1 ? "semitone" : "semitones"}`, { n: a });
}

/** The nearest beat (or downbeat) to `t`, if one is within `within` seconds; else `t`. */
export function snap(t: number, a: Analysis | null, within: number, downbeatsOnly = false): number {
  const grid = a ? (downbeatsOnly ? a.downbeats : a.beats) : [];
  if (!grid.length) return t;
  let lo = 0;
  let hi = grid.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (grid[mid] < t) lo = mid + 1;
    else hi = mid;
  }
  const near = [grid[lo], grid[lo - 1]].filter((x) => x !== undefined);
  const best = near.reduce((b, x) => (Math.abs(x - t) < Math.abs(b - t) ? x : b), near[0]);
  return Math.abs(best - t) <= within ? best : t;
}

/** The section that contains `t`: index into `sections`, or -1 before the first one. */
export function sectionAt(sections: Section[], t: number): number {
  let i = -1;
  sections.forEach((s, k) => {
    if (s.t <= t + 1e-3) i = k;
  });
  return i;
}

export function sectionRange(sections: Section[], i: number, duration: number): [number, number] {
  return [sections[i].t, sections[i + 1]?.t ?? duration];
}

/** "Section 3" style default name that is not taken yet. */
export function nextSectionName(sections: Section[]): string {
  for (let n = sections.length + 1; ; n++) {
    const name = t("Section {n}", { n });
    if (!sections.some((s) => s.label === name)) return name;
  }
}

/** Bar and beat (1-based) at `t`, e.g. [17, 2]; null before the first downbeat or without beats. */
export function barBeat(a: Analysis | null, t: number): [number, number] | null {
  if (!a || !a.downbeats.length || t < a.downbeats[0] - 0.05) return null;
  const bar = sectionAt(a.downbeats.map((d) => ({ t: d, label: "" })), t);
  const start = a.downbeats[bar];
  const beat = a.beats.filter((b) => b >= start - 1e-3 && b <= t + 0.05).length;
  return [bar + 1, Math.max(1, beat)];
}

// ---------- foot pedal / MIDI bindings ----------

export type PedalAction = "togglePlay" | "restart" | "prevSection" | "nextSection" | "toggleLoop" | "slower" | "faster";

/** English labels; translate with t() where shown. */
export const PEDAL_ACTIONS: [PedalAction, string][] = [
  ["togglePlay", "Play or pause"],
  ["restart", "Back to the loop or section start"],
  ["prevSection", "Previous section"],
  ["nextSection", "Next section"],
  ["toggleLoop", "Loop on or off"],
  ["slower", "Slower"],
  ["faster", "Faster"],
];

export type Binding = { type: "key"; code: string } | { type: "midi"; kind: "note" | "cc"; channel: number; number: number };

/** Page-turner pedals send Page Down / Page Up. */
export const DEFAULT_BINDINGS: Partial<Record<PedalAction, Binding>> = {
  togglePlay: { type: "key", code: "PageDown" },
  restart: { type: "key", code: "PageUp" },
};

export function bindingText(b: Binding | undefined): string {
  if (!b) return t("Not set");
  if (b.type === "key") return b.code.replace(/^Key/, "").replace(/^Digit/, "").replace(/([a-z])([A-Z])/g, "$1 $2");
  const kind = b.kind === "cc" ? "CC" : t("note");
  return b.channel ? t("MIDI {kind} {n}, channel {ch}", { kind, n: b.number, ch: b.channel + 1 }) : t("MIDI {kind} {n}", { kind, n: b.number });
}

export const sameBinding = (a: Binding, b: Binding) =>
  a.type === "key" && b.type === "key"
    ? a.code === b.code
    : a.type === "midi" && b.type === "midi" && a.kind === b.kind && a.channel === b.channel && a.number === b.number;
