// The tab library: a page of its own for finding tabs on gprotab.net (its most popular and most
// recent, any search, an artist's whole list) and keeping your own: downloaded or added from
// disk, looked at as a page, printed, or laid onto a song. Where each tab came from is shown.
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errorText, type LocalTab, type SoundPack, type SoundPreset, type TabArtist, type TabDetails, type TabHit, type TabHome, type TabImported, type Rig, type Voice } from "./api";
import type { Sounds } from "./Sounds";
import { IS_MAC, t } from "./i18n";
import { TabCover } from "./TabCover";
import { ToneDial } from "./ToneDial";
import { TabEditBar, TabEditStatus, useTabEdit } from "./TabEdit";
import { NewTabForm, type NewTab } from "./TabEditMore";
import type { Score } from "./score";
import { ScorePage } from "./ScorePage";
import { clampSpeed, DEFAULT_PRACTICE, SPEED_MAX, SPEED_MIN, SPEED_PRESETS, type Trainer } from "./practice";
import { SpeedTrainer } from "./PracticeBar";
import { LoopIcon, MetronomeIcon, MinusIcon, PauseIcon, PencilIcon, PlayIcon, PlusIcon, Popover, RestartIcon, SearchIcon, SpeedIcon } from "./ui";
import { Ribbon, type RibbonItem } from "./Ribbon";
import { isGeneric } from "./partNames";
import { useTransport } from "./useTransport";

const SITE_URL = "https://gprotab.net/";
const GP_EXTS = ["gp3", "gp4", "gp5", "gpx", "gp"];
const readable = (type: string) => /^gp[345x]?$/.test(type);

/** What the page showed, kept while the app runs so coming back to it is instant. */
const kept = new Map<string, unknown>();
function useKept<T>(key: string, init: T) {
  const [v, setV] = useState<T>(() => (kept.has(key) ? (kept.get(key) as T) : init));
  useEffect(() => {
    kept.set(key, v);
  }, [key, v]);
  return [v, setV] as const;
}

type Tab = "popular" | "recent" | "artists" | "mine" | "found" | "artist";

/** The pages of the site's artist index: names starting with a digit, then a .. z. */
const LETTERS = ["09", ..."abcdefghijklmnopqrstuvwxyz"];
const NOTE_NAMES = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];
const noteName = (p: number) => NOTE_NAMES[((p % 12) + 12) % 12];
/** Common tunings by open strings (highest first), named. English text, translated where shown. */
const TUNING_NAMES: [string, string][] = [
  ["64,59,55,50,45,40", "Standard"],
  ["64,59,55,50,45,38", "Drop D"],
  ["63,58,54,49,44,39", "Half step down"],
  ["62,57,53,48,43,38", "Whole step down"],
  ["62,57,53,48,43,36", "Drop C"],
  ["43,38,33,28", "Standard"],
  ["43,38,33,26", "Drop D"],
];
const letterOf = (name: string) => {
  const c = name.trim().toLowerCase()[0] ?? "";
  return /[0-9]/.test(c) ? "09" : /[a-z]/.test(c) ? c : null;
};
const letterLabel = (l: string) => (l === "09" ? "0–9" : l.toUpperCase());
type Song = { id: string; title: string };

type Props = {
  songs: Song[];
  /** The song a tab went into, with what happened. */
  onUsed: (song: string, r: TabImported) => void;
  onError: (msg: string) => void;
  /** Frees the player for a tab (the song in it is paused and let go). */
  takePlayer: () => Promise<void>;
  /** The sound library, and where to get more sounds. */
  sounds: Sounds;
  onManageSounds: () => void;
};

/** The sounds a guitar or bass part can use: General MIDI's guitars and basses. */
const fretted = (p: { bank: number; preset: number }) => p.bank === 0 && p.preset >= 24 && p.preset <= 39;
// pack ids hold "/", so the parts of a choice are kept apart by "|"
// a model voice from before rigs plays as the rig of the same preset
const voiceKey = (v: Voice) => (v.kind === "pluck" ? "pluck" : v.kind === "model" || v.kind === "rig" ? `rig|${v.preset}` : `${v.pack}|${v.bank}|${v.preset}`);
function keyVoice(k: string): Voice {
  if (k === "pluck") return { kind: "pluck" };
  if (k.startsWith("rig|")) return { kind: "rig", preset: k.slice(4) };
  const [pack, bank, preset] = k.split("|");
  return { kind: "font", pack, bank: Number(bank), preset: Number(preset) };
}

/** Rows standing in for a list that's on its way. */
function Skeleton() {
  return (
    <div className="tablib-skeleton" aria-hidden="true">
      {Array.from({ length: 8 }, (_, i) => (
        <div key={i} className="tablib-row skel" style={{ ["--w" as string]: `${45 + ((i * 37) % 40)}%` }}>
          <span className="tab-cover row" />
          <span className="tablib-main">
            <span className="bar" />
            <span className="bar short" />
          </span>
        </div>
      ))}
    </div>
  );
}

/** Speed, as on the song page: a chip that opens a stepper, a slider and the usual steps. */
type TrainerProps = { trainer: Trainer; passes: number; looping: boolean; onTrainer: (t: Trainer, speed?: number) => void };

function SpeedChip({ speed, disabled, onChange, trainer, passes, looping, onTrainer }: { speed: number; disabled: boolean; onChange: (v: number) => void } & TrainerProps) {
  const [open, setOpen] = useState(false);
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  return (
    <div className="chip-anchor">
      <button
        className={`chip tab-speed-anchor${speed !== 1 || trainer.on ? " on" : ""}`}
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title={t("Speed (, and . change it)")}
      >
        <SpeedIcon />
        <span className="chip-label">{t("Speed")}</span> {pct(speed)}
        {trainer.on && <span className="chip-badge" title={t("Speeding up as you loop")}>↗</span>}
      </button>
      {open && (
        <Popover onClose={() => setOpen(false)} anchor=".tab-speed-anchor" className="practice-panel" label={t("Speed")}>
          <div className="big-stepper">
            <button className="icon" onClick={() => onChange(speed - 0.05)} aria-label={t("Slower")} disabled={speed <= SPEED_MIN}>
              <MinusIcon />
            </button>
            <output>{pct(speed)}</output>
            <button className="icon" onClick={() => onChange(speed + 0.05)} aria-label={t("Faster")} disabled={speed >= SPEED_MAX}>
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
            aria-valuetext={pct(speed)}
            onChange={(e) => onChange(Number(e.target.value))}
          />
          <div className="presets">
            {SPEED_PRESETS.map((v) => (
              <button key={v} className={`quiet${Math.abs(v - speed) < 0.001 ? " current" : ""}`} onClick={() => onChange(v)}>
                {pct(v)}
              </button>
            ))}
          </div>
          <p className="hint">{t("The pitch stays the same at any speed.")}</p>
          <SpeedTrainer trainer={trainer} speed={speed} passes={passes} looping={looping} onChange={onTrainer} />
        </Popover>
      )}
    </div>
  );
}

/** The modelled rigs, by preset id (crates/score rig.rs), for guitars and for basses. */
const MODELS: { id: string; name: string; bass: boolean }[] = [
  { id: "electric-clean", name: "Electric, clean", bass: false },
  { id: "clean-chorus", name: "Clean with chorus", bass: false },
  { id: "electric-crunch", name: "Electric, crunch", bass: false },
  { id: "blues-drive", name: "Blues drive", bass: false },
  { id: "electric-lead", name: "Electric, lead", bass: false },
  { id: "fuzz-lead", name: "Fuzz lead", bass: false },
  { id: "metal", name: "Metal", bass: false },
  { id: "ambient", name: "Ambient", bass: false },
  { id: "southern-rhythm", name: "Southern rock, rhythm", bass: false },
  { id: "southern-lead", name: "Southern rock, lead", bass: false },
  { id: "bass-finger", name: "Bass, fingers", bass: true },
  { id: "bass-pick", name: "Bass, pick", bass: true },
  { id: "bass-drive", name: "Bass, driven", bass: true },
];

/** How a part sounds: the synth, a built-in sound or a downloaded one; the last choice opens the
 * sound library. */
function VoicePicker({
  voice,
  drums,
  bass,
  packs,
  onPick,
  onMore,
  dial,
}: {
  voice: Voice;
  drums: boolean;
  bass: boolean;
  packs: SoundPack[];
  onPick: (v: Voice) => void;
  onMore: () => void;
  /** The tone panel's button, beside the menu, for a modelled sound. */
  dial?: ReactNode;
}) {
  const fits = (x: { bank: number; preset: number }) => (drums ? x.bank === 128 : fretted(x));
  const builtin = packs.filter((p) => p.builtin).flatMap((p) => p.presets.filter(fits).map((x) => ({ p, x })));
  const downloaded = packs.filter((p) => !p.builtin).flatMap((p) => p.presets.filter(fits).map((x) => ({ p, x })));
  const opt = ({ p, x }: { p: SoundPack; x: SoundPreset }) => (
    <option key={`${p.id}|${x.bank}|${x.preset}`} value={`${p.id}|${x.bank}|${x.preset}`}>
      {x.name}
    </option>
  );
  return (
    <span className="voice-row">
    <select
      className="voice"
      value={voiceKey(voice)}
      title={t("Sound")}
      aria-label={t("Sound")}
      onChange={(e) => {
        if (e.target.value === "more") onMore();
        else onPick(keyVoice(e.target.value));
      }}
    >
      {!drums && (
        <optgroup label={t("Rig")}>
          {MODELS.filter((m) => m.bass === bass).map((m) => (
            <option key={m.id} value={`rig|${m.id}`}>
              {t(m.name)}
            </option>
          ))}
          <option value="pluck">{t("Plucked strings (synth)")}</option>
        </optgroup>
      )}
      <optgroup label={t("Sampled")}>{builtin.map(opt)}</optgroup>
      {downloaded.length > 0 && <optgroup label={t("Downloaded")}>{downloaded.map(opt)}</optgroup>}
      <option value="more">{drums ? t("More drum kits…") : t("More sounds…")}</option>
    </select>
      {dial}
    </span>
  );
}

/** The sounds chosen for a tab's parts, with the names of the parts they were chosen for, kept
 * between visits. Only the parts whose sound was chosen keep one (null for the others): a part
 * nobody touched follows the default as it changes. */
const VOICES_KEY = "prisjam.tabVoices";
type SavedVoices = { voices: (Voice | null)[]; names?: string[]; v?: 2 };
/** The rig presets parts were given before sampled sounds became the default (v0.1.4). */
const OLD_DEFAULTS = ["electric-clean", "electric-crunch", "electric-lead", "bass-finger", "bass-pick"];
function savedVoices(id: string): SavedVoices {
  try {
    const v = (JSON.parse(localStorage.getItem(VOICES_KEY) ?? "{}") as Record<string, Voice[] | SavedVoices>)[id];
    const s: SavedVoices = Array.isArray(v) ? { voices: v } : (v ?? { voices: [] });
    if (s.v === 2) return s;
    // saved before only the chosen parts were kept: every part's voice was, the defaults of
    // then too. A default rig preset with its knobs untouched, or the built-in kit, wasn't chosen.
    const chosen = s.voices.map((x) =>
      !x || (x.kind === "rig" && !x.rig && OLD_DEFAULTS.includes(x.preset)) || (x.kind === "font" && x.pack === "basic" && x.bank === 128 && x.preset === 0) ? null : x,
    );
    return { voices: chosen, names: s.names, v: 2 };
  } catch {
    return { voices: [] };
  }
}
/** The saved choices lined up with the parts as they are now: by place while the parts are the
 * same, else by name. */
function choicesFor(s: SavedVoices, names: string[]): (Voice | null)[] {
  const same = !s.names || (s.names.length === names.length && s.names.every((n, j) => n === names[j]));
  if (same) return names.map((_, j) => s.voices[j] ?? null);
  const used = new Set<number>();
  return names.map((n) => {
    const j = s.names!.findIndex((m, k) => m === n && !used.has(k));
    if (j < 0) return null;
    used.add(j);
    return s.voices[j] ?? null;
  });
}
function storeVoices(id: string, s: SavedVoices) {
  try {
    const all = JSON.parse(localStorage.getItem(VOICES_KEY) ?? "{}") as Record<string, SavedVoices>;
    if (s.voices.some((x) => x)) all[id] = s;
    else delete all[id];
    localStorage.setItem(VOICES_KEY, JSON.stringify(all));
  } catch {
    /* storage full or off: the choice lasts this visit */
  }
}
/** A part's sound chosen: kept for next time, the other parts' choices as they were. */
function saveChoice(id: string, part: number, voice: Voice, names: string[]) {
  const voices = choicesFor(savedVoices(id), names);
  voices[part] = voice;
  storeVoices(id, { voices, names, v: 2 });
}

export function TabLibrary({ songs, onUsed, onError, takePlayer, sounds, onManageSounds }: Props) {
  const [tab, setTab] = useKept<Tab>("tab", "popular");
  const [home, setHome] = useKept<TabHome | null>("home", null);
  const [homeFailed, setHomeFailed] = useState<string | null>(null);
  const [mine, setMine] = useKept<LocalTab[]>("mine", []);
  const [query, setQuery] = useKept("query", "");
  const [found, setFound] = useKept<{ q: string; tabs: TabHit[]; artists: TabArtist[] } | null>("found", null);
  const [searching, setSearching] = useState(false);
  const [artist, setArtist] = useKept<{ a: TabArtist; tabs: TabHit[] | null } | null>("artist", null);
  /** The artist index: the letter shown (none: the front page's artists), what each letter holds. */
  const [letter, setLetter] = useKept<string | null>("letter", null);
  const [byLetter, setByLetter] = useKept<Record<string, TabArtist[] | { failed: string }>>("byLetter", {});
  const [artistQuery, setArtistQuery] = useKept("artistQuery", "");
  const [picked, setPicked] = useKept<TabHit | null>("picked", null);
  const [pickedMine, setPickedMine] = useKept<string | null>("pickedMine", null);
  const [details, setDetails] = useKept<Record<string, TabDetails | "failed">>("details", {});
  const [busy, setBusy] = useState<string | null>(null);
  const [filter, setFilter] = useKept("filter", "");
  const [viewing, setViewing] = useState<{ tab: LocalTab; score: Score; track: number } | null>(null);
  /** The tab in the player: its bars as played. */
  const [played, setPlayed] = useState<{ id: string; timeline: { bar: number; times: number[] }[]; tracks: string[] } | null>(null);
  /** How each part sounds (fretted tracks, then drums), and the sound sets to choose from. */
  const [voices, setVoices] = useState<Voice[]>([]);
  const toneTimers = useRef<number[]>([]);
  const [packs, setPacks] = useState<SoundPack[]>([]);
  useEffect(() => {
    api.soundsList().then(setPacks, () => {});
  }, [sounds.rev]);
  const [muted, setMuted] = useState<boolean[]>([]);
  const [speed, setSpeedValue] = useState(1);
  const [soloed, setSoloed] = useState<number | null>(null);
  /** A loop: a section from the ribbon, or bars picked on the page (`bars`, first and last). */
  const [loop, setLoop] = useState<{ start: number; end: number; on: boolean; bars?: [number, number] } | null>(null);
  /** The bar last clicked while playing along: Shift-click another to loop from one to the other. */
  const loopFrom = useRef<number | null>(null);
  /** A bar or more counted in before playing, as on the song page. */
  const [countIn, setCountInState] = useState<{ on: boolean; bars: number }>(() => {
    try {
      return { on: false, bars: 1, ...JSON.parse(localStorage.getItem("prisjam.tabCountIn") ?? "{}") };
    } catch {
      return { on: false, bars: 1 };
    }
  });
  const setCountIn = (c: { on: boolean; bars: number }) => {
    localStorage.setItem("prisjam.tabCountIn", JSON.stringify(c));
    setCountInState(c);
  };
  /** A click on every beat while the tab plays: the player's last stem, after the parts. */
  const [metronome, setMetronomeState] = useState(() => localStorage.getItem("prisjam.tabMetronome") === "1");
  const setMetronome = (on: boolean) => {
    localStorage.setItem("prisjam.tabMetronome", on ? "1" : "0");
    setMetronomeState(on);
  };
  useEffect(() => {
    if (!played) return;
    // heard with a soloed part too
    api.setStem(played.tracks.length, 0.8, !metronome, metronome && soloed !== null).catch(() => {});
  }, [played, metronome, soloed]);
  /** Other parts shown on the page with the one picked, kept per tab. */
  const viewingId = viewing?.tab.id;
  const [shown, setShownState] = useState<number[]>([]);
  useEffect(() => {
    if (!viewingId) return;
    try {
      const v = JSON.parse(localStorage.getItem(`prisjam.tabShown.${viewingId}`) ?? "[]");
      setShownState(Array.isArray(v) ? v.filter((x) => Number.isInteger(x)) : []);
    } catch {
      setShownState([]);
    }
  }, [viewingId]);
  const setShown = (parts: number[]) => {
    if (viewingId) localStorage.setItem(`prisjam.tabShown.${viewingId}`, JSON.stringify(parts));
    setShownState(parts);
  };
  /** Faster every few passes round a loop, as on the song page. */
  const [trainer, setTrainerState] = useState<Trainer>(() => {
    try {
      return { ...DEFAULT_PRACTICE.trainer, ...JSON.parse(localStorage.getItem("prisjam.tabTrainer") ?? "{}") };
    } catch {
      return DEFAULT_PRACTICE.trainer;
    }
  });
  const setTrainer = (tr: Trainer) => {
    localStorage.setItem("prisjam.tabTrainer", JSON.stringify(tr));
    setTrainerState(tr);
  };
  const countTempo = viewing?.score.tempo ?? 0;
  const countBeats = viewing?.score.bars[0]?.num ?? 4;
  useEffect(() => {
    if (!played) return;
    api.countIn(countIn.on && countTempo > 0 ? countTempo : null, countIn.bars * countBeats).catch(() => {});
  }, [played, countIn.on, countIn.bars, countTempo, countBeats]);
  const transport = useTransport(!!played && !!viewing);
  /** Editing the open tab; each change plays again, part by part, once the hand rests. */
  const redraw = useRef<{ timer?: number; parts: Set<number> }>({ parts: new Set() });
  const live = useRef({ played, voices, reload: () => {} });
  live.current = {
    played,
    voices,
    reload: () => {
      const id = played?.id;
      if (!id) return;
      const at = transport.position;
      const was = transport.status.playing;
      // the parts keep their sounds through an edit
      const kept = live.current.voices.length ? { voices: live.current.voices, names: played?.tracks } : savedVoices(id);
      api.tablibLoad(id, kept.voices, kept.names).then(
        (l) => {
          transport.reset(l.duration);
          transport.setSpeed(speed);
          api.tempoPitch(speed, 0).catch(() => {});
          setVoices(l.voices);
          // the choices kept for next time follow the parts as they are now
          const saved = savedVoices(id);
          if (saved.voices.some((x) => x)) storeVoices(id, { voices: choicesFor(saved, l.tracks), names: l.tracks, v: 2 });
          setMuted((m) => l.tracks.map((_, i) => m[i] ?? false));
          setPlayed({ id, timeline: l.timeline, tracks: l.tracks });
          transport.seek(Math.min(at, Math.max(0, l.duration - 0.5)));
          if (was) transport.toggle();
        },
        (e) => onError(errorText(e)),
      );
    },
  };
  const ed = useTabEdit({
    id: viewing?.tab.id ?? null,
    onScore: (score, track, relayout, focus, edited = true) => {
      const parts = score.tracks.length + (score.drums?.length ?? 0);
      setViewing((v) => (v ? { ...v, score, track: focus ?? Math.min(v.track, parts - 1) } : v));
      setMine((m) => m.map((x) => (x.id === viewing?.tab.id ? { ...x, edited } : x)));
      const r = redraw.current;
      if (relayout) {
        // the length may have changed: the whole tab plays again, from about where it was
        window.clearTimeout(r.timer);
        r.parts.clear();
        r.timer = window.setTimeout(() => live.current.reload(), 500);
        return;
      }
      if (track === null) score.tracks.forEach((_, i) => r.parts.add(i));
      else r.parts.add(track);
      window.clearTimeout(r.timer);
      r.timer = window.setTimeout(() => {
        const { played, voices } = live.current;
        if (!played) return;
        r.parts.forEach((i) => voices[i] && api.tablibVoice(played.id, i, voices[i]).catch((e) => onError(errorText(e))));
        r.parts.clear();
      }, 700);
    },
    onError,
  });
  const [useOn, setUseOn] = useKept<string>("useOn", "");

  const loadMine = () => api.tablibList().then(setMine, (e) => onError(errorText(e)));
  useEffect(() => {
    loadMine();
    api.tabsiteHome().then(setHome, (e) => setHomeFailed(errorText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const local = useMemo(() => new Map(mine.filter((m) => m.sitePath).map((m) => [m.sitePath!, m])), [mine]);

  const search = () => {
    const q = query.trim();
    if (!q || searching) return;
    setSearching(true);
    setTab("found");
    setPicked(null);
    api.tabsiteFind(q).then(
      (r) => {
        setFound({ q, ...r });
        setSearching(false);
      },
      (e) => {
        setSearching(false);
        setFound({ q, tabs: [], artists: [] });
        onError(errorText(e));
      },
    );
  };

  const openArtist = (a: TabArtist) => {
    setArtist({ a, tabs: null });
    setTab("artist");
    setPicked(null);
    api.tabsiteArtist(a.path).then(
      (tabs) => setArtist((cur) => (cur && cur.a.path === a.path ? { a, tabs } : cur)),
      (e) => {
        setArtist((cur) => (cur && cur.a.path === a.path ? { a, tabs: [] } : cur));
        onError(errorText(e));
      },
    );
  };
  const loadLetter = (l: string) => {
    const have = byLetter[l];
    if (have && Array.isArray(have)) return;
    setByLetter((m) => {
      const { [l]: _, ...rest } = m;
      return rest;
    });
    api.tabsiteLetter(l).then(
      (list) => setByLetter((m) => ({ ...m, [l]: list })),
      (e) => setByLetter((m) => ({ ...m, [l]: { failed: errorText(e) } })),
    );
  };
  const showLetter = (l: string | null) => {
    setLetter(l);
    setArtistQuery("");
    if (l) loadLetter(l);
  };
  const artistOf = (h: TabHit): TabArtist => ({ name: h.artist, path: h.path.split("/").slice(0, 4).join("/") });

  const pick = (h: TabHit) => {
    setPicked(h);
    if (details[h.path]) return;
    api.tabsiteDetails(h.path).then(
      (d) => setDetails((m) => ({ ...m, [h.path]: d })),
      () => setDetails((m) => ({ ...m, [h.path]: "failed" })),
    );
  };

  const download = (h: TabHit) => {
    setBusy(h.path);
    return api.tablibDownload(h).then(
      (lt) => {
        setBusy(null);
        setMine((m) => [lt, ...m.filter((x) => x.id !== lt.id)]);
        return lt;
      },
      (e) => {
        setBusy(null);
        onError(errorText(e));
        return null;
      },
    );
  };

  const view = (lt: LocalTab) => {
    setRecent((r) => [lt.id, ...r.filter((x) => x !== lt.id)].slice(0, 12));
    setBusy(lt.id);
    api.tablibScore(lt.id).then(
      (score) => {
        setBusy(null);
        setViewing({ tab: lt, score, track: 0 });
        setPlayed(null);
        setSpeedValue(1);
        takePlayer()
          .then(() => {
            const kept = savedVoices(lt.id);
            return api.tablibLoad(lt.id, kept.voices, kept.names);
          })
          .then((l) => {
            transport.reset(l.duration);
            transport.setSpeed(1);
            setMuted(l.tracks.map(() => false));
            setSoloed(null);
            setLoop(null);
            setVoices(l.voices);
            setPlayed({ id: lt.id, timeline: l.timeline, tracks: l.tracks });
          })
          .catch((e) => onError(errorText(e)));
      },
      (e) => {
        setBusy(null);
        onError(errorText(e));
      },
    );
  };

  const useTab = (lt: LocalTab, song: string) => {
    if (!song) return;
    setBusy(lt.id);
    api.tablibUse(lt.id, song).then(
      (r) => {
        setBusy(null);
        onUsed(song, r);
      },
      (e) => {
        setBusy(null);
        onError(errorText(e));
      },
    );
  };

  const [newTab, setNewTab] = useState(false);
  /** Tabs opened lately, newest first (ids). */
  const [recent, setRecentState] = useState<string[]>(() => {
    try {
      const v = JSON.parse(localStorage.getItem("prisjam.recentTabs") ?? "[]");
      return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
    } catch {
      return [];
    }
  });
  const setRecent = (f: (r: string[]) => string[]) =>
    setRecentState((r) => {
      const next = f(r);
      localStorage.setItem("prisjam.recentTabs", JSON.stringify(next));
      return next;
    });
  /** A tab just made blank: opened, and edited once it's open. */
  const editWhenOpen = useRef<string | null>(null);
  const createTab = (n: NewTab) => {
    setNewTab(false);
    api.tabeditNew(n).then(
      (lt) => {
        setMine((m) => [lt, ...m.filter((x) => x.id !== lt.id)]);
        editWhenOpen.current = lt.id;
        view(lt);
      },
      (e) => onError(errorText(e)),
    );
  };
  const addFiles = async () => {
    const picked = await open({ multiple: true, filters: [{ name: t("Guitar Pro files"), extensions: GP_EXTS }] });
    const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (!paths.length) return;
    api.tablibAddFiles(paths).then(
      (r) => {
        loadMine();
        setTab("mine");
        if (r.added[0]) setPickedMine(r.added[0].id);
        if (r.failed.length) onError(r.failed.join("\n"));
      },
      (e) => onError(errorText(e)),
    );
  };

  const remove = (lt: LocalTab) => {
    api.tablibRemove(lt.id).then(() => {
      setMine((m) => m.filter((x) => x.id !== lt.id));
      setPickedMine(null);
    }, (e) => onError(errorText(e)));
  };

  const changeSpeed = (v: number) => {
    const s = clampSpeed(v);
    setSpeedValue(s);
    transport.setSpeed(s);
    api.tempoPitch(s, 0).catch(() => {});
  };
  // the speed trainer: a step faster every few passes round the loop
  const passes = transport.status.passes;
  const lastPasses = useRef(0);
  useEffect(() => {
    const prev = lastPasses.current;
    lastPasses.current = passes;
    if (!trainer.on || !loop?.on || passes <= prev || passes % trainer.every !== 0 || speed >= trainer.to) return;
    changeSpeed(Math.min(trainer.to, speed + trainer.step));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [passes]);
  /** Where each bar starts, in seconds, as played. */
  const barStarts = (played?.timeline ?? []).map((x) => x.times[0]).sort((a, b) => a - b);
  const seekBar = (step: number) => {
    const now = transport.position;
    // a little slack so "back" from just past a bar line goes to the bar before
    const i = barStarts.findIndex((t0) => t0 > now + 0.05) - 1;
    const here = i < 0 ? (barStarts.length ? barStarts.length - 1 : 0) : i;
    const atStart = barStarts[here] !== undefined && now - barStarts[here] < 0.3;
    const target = step < 0 ? (atStart ? here - 1 : here) : here + 1;
    const t0 = barStarts[Math.max(0, Math.min(barStarts.length - 1, target))];
    if (t0 !== undefined) transport.seek(t0);
  };
  const clicking = () => setMetronome(!metronome);
  const keys = useRef({ changeSpeed, seekBar, speed, toggle: transport.toggle, seek: transport.seek, playing: transport.status.playing, picking: !!ed.sel, clicking });
  keys.current = { changeSpeed, seekBar, speed, toggle: transport.toggle, seek: transport.seek, playing: transport.status.playing, picking: !!ed.sel, clicking };

  // while a tab is open: space plays, arrows step bars, Home goes back, , and . change speed, K clicks
  useEffect(() => {
    if (!viewing || !played) return;
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (e.altKey || el.closest("input, select, textarea, [role=dialog]")) return;
      const k = keys.current;
      const mod = e.metaKey || e.ctrlKey;
      // while a place on the tab is picked, the other keys edit it
      if (k.picking && e.code !== "Space") return;
      // ⇧Space (Ctrl+Space on Windows, as Guitar Pro): from the beginning
      if (e.code === "Space" && (e.shiftKey || e.ctrlKey) && !e.metaKey) {
        k.seek(0);
        if (!k.playing) k.toggle();
      } else if (mod && e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      else if (e.code === "Space") k.toggle();
      // ← → and, as Guitar Pro's rewind and fast forward, ⌘← ⌘→
      else if (e.key === "ArrowLeft") k.seekBar(-1);
      else if (e.key === "ArrowRight") k.seekBar(1);
      else if (e.key === "Home") k.seek(0);
      else if (e.key === ",") k.changeSpeed(k.speed - 0.05);
      else if (e.key === ".") k.changeSpeed(k.speed + 0.05);
      else if (e.key === "k" || e.key === "K") k.clicking();
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [viewing, played]);

  const close = () => {
    if (transport.status.playing) transport.pause();
    if (loop) api.setLoop(null, null).catch(() => {});
    setLoop(null);
    setViewing(null);
  };

  // hooks stay above the player's early return
  useEffect(() => {
    if (viewing && editWhenOpen.current === viewing.tab.id && !ed.on) {
      editWhenOpen.current = null;
      ed.start();
    }
  }, [viewing, ed]);
  // typing a name goes to its letter; otherwise the letter picked
  const queryLetter = letterOf(artistQuery);
  const shownLetter = artistQuery.trim() && queryLetter ? queryLetter : letter;
  useEffect(() => {
    if (tab === "artists" && shownLetter) loadLetter(shownLetter);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab, shownLetter]);
  const frontArtists = useMemo(() => {
    const seen = new Map<string, TabArtist>();
    for (const h of [...(home?.popular ?? []), ...(home?.recent ?? [])]) {
      const a = artistOf(h);
      if (!seen.has(a.path)) seen.set(a.path, a);
    }
    return [...seen.values()];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [home]);
  if (viewing) {
    const tl = played?.timeline;
    const seekBar = (bar: number, tick: number) => {
      const p = tl?.find((x) => x.bar === bar);
      if (!p) return;
      const mb = viewing.score.bars[bar];
      const beat = tick / (3840 / mb.den);
      const k = Math.min(p.times.length - 2, Math.floor(beat));
      transport.seek(p.times[k] + (beat - k) * (p.times[k + 1] - p.times[k]));
    };
    /** Loops bars `a` to `b` (either order), as first played; the playhead goes to the start. */
    const loopBars = (a: number, b: number) => {
      const [from, to] = a <= b ? [a, b] : [b, a];
      const i = tl?.findIndex((x) => x.bar === from) ?? -1;
      if (!tl || i < 0) return;
      const j = tl.findIndex((x, k) => k >= i && x.bar === to);
      const last = tl[j < 0 ? i : j];
      const start = tl[i].times[0];
      const end = last.times[last.times.length - 1];
      setLoop({ start, end, on: true, bars: [from, to] });
      api.setLoop(start, end).catch(() => {});
      transport.seek(start);
    };
    const fmt = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
    const dur = transport.status.duration;
    // sections as they play, repeats written out
    const ribbon: RibbonItem[] = [];
    for (const p of tl ?? []) {
      const name = viewing.score.bars[p.bar]?.section;
      if (name) ribbon.push({ label: name, start: p.times[0], end: dur });
    }
    ribbon.forEach((r, i) => (r.end = ribbon[i + 1]?.start ?? Math.max(r.start, dur - 2)));
    const playBar = tl?.find((x) => x.times[0] <= transport.position && transport.position < x.times[x.times.length - 1]);
    const src = viewing.tab.source;
    return (
      <div className="tab-view">
        <header className="head">
          <div className="head-text">
            <button className="link back" onClick={close}>
              ‹ {t("Tabs")}
            </button>
            <div className="title-row">
              <h1>{viewing.tab.title}</h1>
              <p className="facts">
                {viewing.tab.artist && <span>{viewing.tab.artist}</span>}
                <span>
                  <b>{Math.round(viewing.score.tempo)}</b> BPM
                </span>
                {viewing.score.bars[0] && (
                  <span>
                    <b>
                      {viewing.score.bars[0].num}/{viewing.score.bars[0].den}
                    </b>
                  </span>
                )}
                {src && (
                  <button className="link" onClick={() => api.tabsiteOpen(src.url).catch(() => {})}>
                    {t("From {site}", { site: src.site })}
                  </button>
                )}
                {(() => {
                  // the part shown: its tuning (named when it's a common one) and capo
                  const tr = viewing.score.tracks[viewing.track];
                  if (!tr) return null;
                  const notes = tr.strings.slice().reverse().map(noteName).join(" ");
                  const named = TUNING_NAMES.find((x) => x[0] === tr.strings.join(","))?.[1];
                  return (
                    <>
                      <span title={t("Tuning of {part}", { part: tr.name || t("Part {n}", { n: viewing.track + 1 }) })}>
                        {t("Tuning")} <b>{named ? t(named) : notes}</b>
                        {named && <small className="facts-sub">{notes}</small>}
                      </span>
                      {!!tr.capo && (
                        <span>
                          <b>{t("Capo {n}", { n: tr.capo })}</b>
                        </span>
                      )}
                    </>
                  );
                })()}
                {(ed.view?.edited ?? viewing.tab.edited ?? mine.find((m) => m.id === viewing.tab.id)?.edited) && <span className="tag">{t("Edited")}</span>}
              </p>
            </div>
          </div>
          {!ed.on && (
            <div className="head-actions">
              <button onClick={ed.start} title={t("Change notes, durations and effects; the file itself is kept")}>
                <PencilIcon />
                {t("Edit")}
              </button>
            </div>
          )}
        </header>
        {ed.on && <TabEditBar ed={ed} title={viewing.tab.title} track={viewing.track} />}
        {/* while editing, sections are set from the toolbar: the page gets the room */}
        {!ed.on && <Ribbon
          items={ribbon}
          duration={dur}
          position={transport.position}
          loop={loop}
          onPick={(it) => {
            const on = !(loop?.on && Math.abs(loop.start - it.start) < 0.05);
            const l = { start: it.start, end: it.end, on };
            setLoop(on ? l : null);
            api.setLoop(on ? it.start : null, on ? it.end : null).catch(() => {});
            if (on) transport.seek(it.start);
          }}
        />}
        <ScorePage
          score={viewing.score}
          track={viewing.track}
          onTrack={(i) => setViewing((v) => (v ? { ...v, track: i } : v))}
          shown={shown}
          onShown={setShown}
          position={played ? transport.position : -1}
          onPosition={played ? transport.onPosition : undefined}
          now={played ? transport.now : undefined}
          playing={transport.status.playing}
          sel={ed.sel}
          range={ed.span}
          loopBars={!ed.on && loop?.on ? (loop.bars ?? null) : null}
          onSelect={(s, extend) => {
            // a drum part can't be edited yet: clicking it only moves the playhead
            if (ed.on && s.track < viewing.score.tracks.length) ed.select(s, extend);
            // playing along, Shift-click loops the bars from the one clicked before
            if (!ed.on && extend && loopFrom.current !== null) {
              loopBars(loopFrom.current, s.bar);
              return;
            }
            if (!ed.on) loopFrom.current = s.bar;
            if (!transport.status.playing || !ed.on) seekBar(s.bar, s.tick);
          }}
          onPrint={() => api.printPage().catch((e) => onError(errorText(e)))}
          timeline={tl}
          colorOf={(i) => `var(--s-${i >= viewing.score.tracks.length ? "drums" : viewing.score.tracks[i]?.instrument === "bass" ? "bass" : "guitar"})`}
          partNote={(i) =>
            played && voices[i] ? (
              <VoicePicker
                voice={voices[i]}
                drums={i >= viewing.score.tracks.length}
                bass={viewing.score.tracks[i]?.instrument === "bass"}
                packs={packs}
                onMore={onManageSounds}
                onPick={(v) => {
                  const before = voices;
                  const next = voices.map((x, j) => (j === i ? v : x));
                  setVoices(next);
                  saveChoice(played.id, i, v, played.tracks);
                  api.tablibVoice(played.id, i, v).catch((e) => {
                    setVoices(before);
                    onError(errorText(e));
                  });
                }}
                dial={
                  voices[i].kind === "rig" || voices[i].kind === "model" ? (
                    <ToneDial
                      preset={(voices[i] as { preset: string }).preset}
                      rig={(voices[i] as { rig?: Rig }).rig}
                      title={
                        <>
                          {viewing.score.tracks[i]?.name || t("Part {n}", { n: i + 1 })}
                          <small>{t(MODELS.find((x) => x.id === (voices[i] as { preset: string }).preset)?.name ?? "")}</small>
                        </>
                      }
                      onChange={(rig) => {
                        const v: Voice = { kind: "rig", preset: (voices[i] as { preset: string }).preset, ...(rig ? { rig } : {}) };
                        setVoices((all) => {
                          saveChoice(played.id, i, v, played.tracks);
                          return all.map((x, j) => (j === i ? v : x));
                        });
                        // every change re-renders the part: send it once the hand rests
                        window.clearTimeout(toneTimers.current[i]);
                        toneTimers.current[i] = window.setTimeout(() => api.tablibVoice(played.id, i, v).catch((e) => onError(errorText(e))), 450);
                      }}
                    />
                  ) : null
                }
              />
            ) : undefined
          }
          partControls={(i) =>
            played ? (
              <>
                <button
                  className={`ms${muted[i] ? " on mute" : ""}`}
                  aria-pressed={!!muted[i]}
                  title={t("Mute")}
                  onClick={() => {
                    const m = muted.map((x, j) => (j === i ? !x : x));
                    setMuted(m);
                    api.setStem(i, 1, m[i], soloed === i).catch(() => {});
                  }}
                >
                  M
                </button>
                <button
                  className={`ms${soloed === i ? " on" : ""}`}
                  aria-pressed={soloed === i}
                  title={t("Solo")}
                  onClick={() => {
                    const next = soloed === i ? null : i;
                    setSoloed(next);
                    played.tracks.forEach((_, j) => api.setStem(j, 1, !!muted[j], next === j).catch(() => {}));
                  }}
                >
                  S
                </button>
              </>
            ) : null
          }
        />
        <TabEditStatus ed={ed} />
        <footer className="transport">
          <div className="transport-left">
            <button className="quiet icon restart" disabled={!played} onClick={() => transport.seek(0)} aria-label={t("Back to the start")} title={t("Back to the start (Home)")}>
              <RestartIcon />
            </button>
            <button className="play" disabled={!played} onClick={() => transport.toggle()} aria-label={transport.status.playing ? t("Pause") : t("Play")} title={t("Play (Space)")}>
              {transport.status.playing ? <PauseIcon /> : <PlayIcon />}
            </button>
            <div className="clock">
              <span className="clock-time">
                <strong>{fmt(transport.position)}</strong> / {fmt(dur)}
              </span>
              <span className="clock-where">{!played ? t("Getting the sound ready…") : playBar ? t("Bar {n}", { n: playBar.bar + 1 }) : ""}</span>
            </div>
          </div>
          <div className="practice tab-practice">
            <SpeedChip
              speed={speed}
              disabled={!played}
              onChange={changeSpeed}
              trainer={trainer}
              passes={passes}
              looping={!!loop?.on}
              onTrainer={(tr, s) => {
                setTrainer(tr);
                if (s !== undefined) changeSpeed(s);
              }}
            />
            {!loop?.on && (
              <button
                className="chip"
                disabled={!played || !playBar}
                onClick={() => playBar && loopBars(playBar.bar, playBar.bar)}
                title={t("Loop this bar. To loop several, click the first bar on the page, then Shift-click the last.")}
              >
                <LoopIcon />
                <span className="chip-label">{t("Loop")}</span>
              </button>
            )}
            <button
              className={`chip${countIn.on ? " on" : ""}`}
              disabled={!played}
              onClick={() => setCountIn({ ...countIn, on: !countIn.on })}
              onContextMenu={(e) => {
                e.preventDefault();
                setCountIn({ on: true, bars: countIn.bars >= 2 ? 1 : 2 });
              }}
              aria-pressed={countIn.on}
              title={t("Count in before playing (right-click: one bar or two)")}
            >
              <MetronomeIcon />
              <span className="chip-label">{t("Count-in")}</span> {countIn.on ? t(countIn.bars > 1 ? "{n} bars" : "{n} bar", { n: countIn.bars }) : t("off")}
            </button>
            <button
              className={`chip${metronome ? " on" : ""}`}
              disabled={!played}
              onClick={() => setMetronome(!metronome)}
              aria-pressed={metronome}
              title={t("A click on every beat while the tab plays (K)")}
            >
              <MetronomeIcon />
              <span className="chip-label">{t("Metronome")}</span> {metronome ? t("on") : t("off")}
            </button>
            {loop?.on && (
              <button
                className="chip on"
                onClick={() => {
                  setLoop(null);
                  api.setLoop(null, null).catch(() => {});
                }}
                title={t("Stop looping")}
              >
                <LoopIcon />
                {loop.bars
                  ? loop.bars[0] === loop.bars[1]
                    ? t("Bar {n}", { n: loop.bars[0] + 1 })
                    : t("Bars {a}–{b}", { a: loop.bars[0] + 1, b: loop.bars[1] + 1 })
                  : (ribbon.find((r) => Math.abs(r.start - loop.start) < 0.05)?.label ?? t("Loop"))}
                <span className="chip-x" aria-hidden="true">
                  ×
                </span>
              </button>
            )}
          </div>
        </footer>
      </div>
    );
  }

  /** The right side with nothing picked: tabs to go back to, and ways to add your own. */
  const homePanel = (site: boolean) => {
    const byId = new Map(mine.map((m) => [m.id, m]));
    const opened = recent.map((id) => byId.get(id)).filter((m): m is LocalTab => !!m);
    const added = [...mine].sort((a, b) => b.addedAt - a.addedAt).filter((m) => !opened.includes(m));
    const list = [...opened, ...added].slice(0, 6);
    const edited = mine.filter((m) => m.edited).length;
    return (
      <aside className="tablib-detail tablib-home">
        {list.length > 0 ? (
          <>
            <h3>{opened.length ? t("Pick up where you left off") : t("Your latest tabs")}</h3>
            <div className="tablib-home-list">
              {list.map((m) => (
                <button key={m.id} className="tablib-home-row" onClick={() => view(m)} disabled={busy === m.id} title={t("Open")}>
                  <TabCover title={m.title} artist={m.artist} size="row" />
                  <span className="tablib-main">
                    <span className="tablib-song">{m.title}</span>
                    <span className="tablib-artist">
                      {m.artist || t("Unknown artist")}
                      {m.edited && <span className="tag small">{t("Edited")}</span>}
                    </span>
                  </span>
                </button>
              ))}
            </div>
            {site && mine.length > list.length && (
              <button className="link" onClick={() => setTab("mine")}>
                {t("All {n} of your tabs", { n: mine.length })}
              </button>
            )}
          </>
        ) : (
          <>
            <h3>{t("Nothing picked yet")}</h3>
            <p className="tablib-home-note">{site ? t("Pick a tab on the left to see where it's from and download it.") : t("Pick a tab to see its parts and open it.")}</p>
          </>
        )}
        <div className="tablib-home-tip">
          <p>
            {site
              ? t("Tabs you download are kept in My tabs, ready offline. You can edit them; the file stays as it was.")
              : edited
                ? t("{n} of your tabs have changes of yours; their files are untouched.", { n: edited })
                : t("Open a tab and press Edit to change notes, rhythm and techniques.")}
          </p>
          <div className="tablib-actions">
            <button onClick={() => setNewTab(true)}>
              <PencilIcon /> {t("New tab")}
            </button>
            <button className="quiet" onClick={addFiles}>
              <PlusIcon /> {t("Add from files…")}
            </button>
          </div>
        </div>
      </aside>
    );
  };

  const hits: TabHit[] =
    tab === "popular" ? (home?.popular ?? []) : tab === "recent" ? (home?.recent ?? []) : tab === "found" ? (found?.tabs ?? []) : tab === "artist" ? (artist?.tabs ?? []) : [];
  const shownMine = mine.filter((m) => {
    const f = filter.trim().toLowerCase();
    return !f || `${m.title} ${m.artist}`.toLowerCase().includes(f);
  });
  const d = picked ? details[picked.path] : undefined;
  const info = d && d !== "failed" ? d : null;
  const pickedLocal = picked ? local.get(picked.path) : undefined;
  const mineTab = mine.find((m) => m.id === pickedMine) ?? null;

  const letterList = shownLetter ? byLetter[shownLetter] : undefined;
  const aq = artistQuery.trim().toLowerCase();
  const shownArtists: TabArtist[] = !shownLetter
    ? frontArtists
    : Array.isArray(letterList)
      ? letterList.filter((a) => !aq || a.name.toLowerCase().includes(aq))
      : [];
  const artistCard = (a: TabArtist) => (
    <button key={a.path} className="tablib-artist-card" onClick={() => openArtist(a)} title={t("More by {artist}", { artist: a.name })}>
      {/* the initial underneath; the picture, where the site has one, over it (and gone if it fails) */}
      <span className="tablib-artist-photo" aria-hidden="true">
        {a.name.trim()[0]?.toUpperCase()}
        {a.image && <img src={a.image} alt="" loading="lazy" draggable={false} onError={(e) => e.currentTarget.remove()} />}
      </span>
      <span className="tablib-artist-name">{a.name}</span>
    </button>
  );
  const artistIndex = (
    <section className="tablib-index" aria-label={t("Artists by letter")}>
      <div className="tablib-index-head">
        <input
          type="search"
          value={artistQuery}
          onChange={(e) => setArtistQuery(e.target.value)}
          placeholder={t("Find an artist")}
          aria-label={t("Find an artist")}
        />
        <nav className="tablib-letters" aria-label={t("Artists by letter")}>
          {LETTERS.map((l) => (
            <button key={l} className={shownLetter === l ? "on" : ""} aria-pressed={shownLetter === l} onClick={() => showLetter(shownLetter === l ? null : l)}>
              {letterLabel(l)}
            </button>
          ))}
        </nav>
      </div>
      <div className="tablib-index-label">
        <span className="tablib-label">{shownLetter ? t("Artists under {letter}", { letter: letterLabel(shownLetter) }) : t("Artists on the front page")}</span>
        {Array.isArray(letterList) && shownLetter && <span className="tablib-index-count">{t("{n} artists", { n: shownArtists.length })}</span>}
      </div>
      <div className="tablib-artist-grid">
        {!shownLetter && !home && !homeFailed && <p className="note">{t("Loading…")}</p>}
        {!shownLetter && homeFailed && <p className="note">{homeFailed}</p>}
        {shownLetter && letterList === undefined && <p className="note">{t("Loading…")}</p>}
        {shownLetter && letterList && !Array.isArray(letterList) && (
          <p className="note">
            {t("Couldn't load the artists: {error}", { error: letterList.failed })}{" "}
            <button className="link" onClick={() => loadLetter(shownLetter)}>
              {t("Try again")}
            </button>
          </p>
        )}
        {shownLetter && Array.isArray(letterList) && aq && !shownArtists.length && (
          <p className="note">{t("No artist under {letter} matches “{q}”.", { letter: letterLabel(shownLetter), q: artistQuery.trim() })}</p>
        )}
        {shownArtists.map(artistCard)}
      </div>
      {!shownLetter && <p className="hint tablib-index-hint">{t("Pick a letter to see every artist under it, or type a name.")}</p>}
    </section>
  );

  const siteList = (
    <div className={`tablib-list${tab === "popular" ? " ranked" : ""}`} role="listbox" aria-label={t("Tabs")}>
      {tab === "found" && found && found.artists.length > 0 && (
        <div className="tablib-artists">
          <span className="tablib-label">{t("Artists")}</span>
          {found.artists.map((a) => (
            <button key={a.path} className="chip" onClick={() => openArtist(a)}>
              {a.name}
            </button>
          ))}
        </div>
      )}
      {tab === "found" && found && <div className="tablib-label">{found.tabs.length ? t("Songs called “{q}”", { q: found.q }) : null}</div>}
      {(tab === "popular" || tab === "recent") && !home && homeFailed && <p className="note">{homeFailed}</p>}
      {tab === "found" && searching && <p className="note">{t("Searching…")}</p>}
      {tab === "found" && !searching && found && !found.tabs.length && !found.artists.length && (
        <p className="note">{t("Nothing found. Try the song's name alone, or the artist's name.")}</p>
      )}
      {tab === "artist" && artist && artist.tabs === null && <p className="note">{t("Loading…")}</p>}
      {(tab === "popular" || tab === "recent") && !home && !homeFailed && <Skeleton />}
      {hits.map((h) => {
        const lt = local.get(h.path);
        const go = () => {
          if (lt) view(lt);
          else if (busy !== h.path) download(h).then((x) => x && view(x));
        };
        return (
          <div
            key={h.path}
            role="option"
            aria-selected={picked?.path === h.path}
            className={`tablib-row${picked?.path === h.path ? " on" : ""}`}
            onClick={() => pick(h)}
            onDoubleClick={go}
            title={t("Double-click to open")}
          >
            <TabCover title={h.song} artist={h.artist} size="row" />
            <span className="tablib-main">
              <span className="tablib-song">{h.song}</span>
              {tab !== "artist" ? (
                <button
                  className="link tablib-artist"
                  onClick={(e) => {
                    e.stopPropagation();
                    openArtist(artistOf(h));
                  }}
                >
                  {h.artist}
                </button>
              ) : (
                <span className="tablib-artist">{h.artist}</span>
              )}
            </span>
            <span className="tablib-state">{busy === h.path ? t("Downloading…") : lt ? <span className="tag">{t("Downloaded")}</span> : null}</span>
            <button
              className="quiet row-go"
              disabled={busy === h.path}
              onClick={(e) => {
                e.stopPropagation();
                go();
              }}
            >
              {lt ? t("Open") : t("Download and open")}
            </button>
          </div>
        );
      })}
    </div>
  );

  const rating = info?.rating ? /([\d.]+)\s*\/\s*5(?:\D+(\d+))?/.exec(info.rating) : null;
  const siteDetail = picked && (
    <aside className="tablib-detail" key={picked.path}>
      <TabCover title={picked.song} artist={picked.artist} size="large" />
      <div className="tablib-title">
        <h2>{picked.song}</h2>
        {tab !== "artist" ? (
          <button className="link tablib-by" onClick={() => openArtist(artistOf(picked))} title={t("More by {artist}", { artist: picked.artist })}>
            {picked.artist}
          </button>
        ) : (
          <span className="tablib-by">{picked.artist}</span>
        )}
      </div>
      <dl className={`tab-stats${d === undefined ? " loading" : ""}`}>
        <div>
          <dt>{t("Format")}</dt>
          <dd>{info?.fileType ? info.fileType.toUpperCase() : "–"}</dd>
        </div>
        <div>
          <dt>{t("Size")}</dt>
          <dd>{info?.size || "–"}</dd>
        </div>
        <div>
          <dt>{t("Downloads")}</dt>
          <dd>{info?.downloads || "–"}</dd>
        </div>
        <div>
          <dt>{t("Rating")}</dt>
          <dd>
            {rating ? (
              <>
                <span className="star" aria-hidden="true">
                  ★
                </span>{" "}
                {rating[1]}
                {rating[2] && <small> {t("{n} votes", { n: rating[2] })}</small>}
              </>
            ) : (
              info?.rating || "–"
            )}
          </dd>
        </div>
      </dl>
      {d === "failed" && <p className="hint">{t("Couldn't look up this tab's details. It can still be downloaded.")}</p>}
      {info && info.fileType && !readable(info.fileType) && <p className="hint bad">{t("This one isn't a Guitar Pro file, so it can't be read. Pick another.")}</p>}
      <div className="tablib-actions">
        {pickedLocal ? (
          <button className="primary" disabled={busy === pickedLocal.id} onClick={() => view(pickedLocal)}>
            {t("Open")}
          </button>
        ) : (
          <button
            className="primary"
            disabled={busy === picked.path || (!!info && !!info.fileType && !readable(info.fileType))}
            onClick={() => download(picked).then((lt) => lt && view(lt))}
          >
            {busy === picked.path ? t("Downloading…") : t("Download and open")}
          </button>
        )}
        {!pickedLocal && (
          <button disabled={busy === picked.path} onClick={() => download(picked)}>
            {t("Download")}
          </button>
        )}
      </div>
      <p className="tablib-source">
        {pickedLocal ? t("In your tabs.") + " " : ""}
        {t("Source:")}{" "}
        <button className="link" onClick={() => api.tabsiteOpen(SITE_URL + picked.path.replace(/^\//, "")).catch(() => {})}>
          gprotab.net
        </button>
      </p>
    </aside>
  );

  const partsText = (m: LocalTab) => (m.tracks.length ? t("{n} parts", { n: m.tracks.length }) : "");
  const mineList = (
    <div className="tablib-list">
      {mine.length > 0 && (
        <div className="tablib-filter">
          <input type="search" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t("Filter your tabs")} aria-label={t("Filter your tabs")} />
        </div>
      )}
      {!mine.length && (
        <div className="tablib-invite">
          <TabCover title="Prisjam" artist="Prisjam" size="large" />
          <h3>{t("Your tabs live here")}</h3>
          <p>{t("Tabs you download from the library or add from Guitar Pro files on your computer are kept here, ready to play offline.")}</p>
          <div className="tablib-actions">
            <button className="primary" onClick={() => setTab("popular")}>
              {t("Browse popular tabs")}
            </button>
            <button onClick={addFiles}>
              <PlusIcon /> {t("Add from files…")}
            </button>
          </div>
        </div>
      )}
      {mine.length > 0 && !shownMine.length && <p className="note">{t("No tabs match “{q}”.", { q: filter.trim() })}</p>}
      {shownMine.map((m) => (
        <div
          key={m.id}
          role="option"
          aria-selected={pickedMine === m.id}
          className={`tablib-row${pickedMine === m.id ? " on" : ""}`}
          onClick={() => setPickedMine(m.id)}
          onDoubleClick={() => view(m)}
          title={t("Double-click to open")}
        >
          <TabCover title={m.title} artist={m.artist} size="row" />
          <span className="tablib-main">
            <span className="tablib-song">{m.title}</span>
            <span className="tablib-artist">{m.artist || t("Unknown artist")}</span>
          </span>
          <span className="tablib-state">
            {m.kind.toUpperCase()}
            {m.tracks.length > 0 && <> · {partsText(m)}</>}
          </span>
          <button
            className="quiet row-go"
            disabled={busy === m.id}
            onClick={(e) => {
              e.stopPropagation();
              view(m);
            }}
          >
            {t("Open")}
          </button>
        </div>
      ))}
    </div>
  );

  const mineDetail = mineTab && (
    <aside className="tablib-detail" key={mineTab.id}>
      <TabCover title={mineTab.title} artist={mineTab.artist} size="large" />
      <div className="tablib-title">
        <h2>{mineTab.title}</h2>
        <span className="tablib-by">{mineTab.artist || t("Unknown artist")}</span>
      </div>
      <dl className="tab-stats">
        <div>
          <dt>{t("Format")}</dt>
          <dd>{mineTab.kind.toUpperCase()}</dd>
        </div>
        <div>
          <dt>{t("Length")}</dt>
          <dd>{t("{n} bars", { n: mineTab.bars })}</dd>
        </div>
        <div>
          <dt>{t("Parts")}</dt>
          <dd>{mineTab.tracks.length || "–"}</dd>
        </div>
        <div>
          <dt>{t("Added")}</dt>
          <dd>{new Date(mineTab.addedAt * 1000).toLocaleDateString()}</dd>
        </div>
      </dl>
      {mineTab.tracks.length > 0 && !mineTab.tracks.every(isGeneric) && (
        <ul className="tablib-parts" aria-label={t("Parts")}>
          {mineTab.tracks.map((name, i) => (
            <li key={i}>{name}</li>
          ))}
        </ul>
      )}
      <div className="tablib-actions">
        <button className="primary" disabled={busy === mineTab.id} onClick={() => view(mineTab)}>
          {t("Open")}
        </button>
        <button className="quiet" onClick={() => api.tablibReveal(mineTab.id).catch((e) => onError(errorText(e)))}>
          {IS_MAC ? t("Show in Finder") : t("Show in folder")}
        </button>
        <button className="quiet danger" onClick={() => remove(mineTab)}>
          {t("Remove")}
        </button>
      </div>
      <p className="tablib-source">
        {mineTab.source ? (
          <>
            {t("Source:")}{" "}
            <button className="link" onClick={() => mineTab.source && api.tabsiteOpen(mineTab.source.url).catch(() => {})}>
              {mineTab.source.site}
            </button>
            {t(", shared by its users for personal study.")}
          </>
        ) : (
          t("Added from your computer.")
        )}
      </p>
      <div className="tablib-use">
        <span className="tablib-label">{t("Use with a song")}</span>
        <div className="tablib-use-row">
          <select value={useOn} onChange={(e) => setUseOn(e.target.value)} aria-label={t("Song")}>
            <option value="">{t("Choose a song…")}</option>
            {songs.map((s) => (
              <option key={s.id} value={s.id}>
                {s.title}
              </option>
            ))}
          </select>
          <button disabled={!useOn || busy === mineTab.id} onClick={() => useTab(mineTab, useOn)}>
            {busy === mineTab.id ? t("Lining it up…") : t("Line it up")}
          </button>
        </div>
        <p className="note">{t("The tab is lined up with the recording and shown in the song's guitar and bass lanes. The song's guitar or bass notes are needed.")}</p>
      </div>
    </aside>
  );

  return (
    <div className="tablib">
      <header className="tablib-head">
        <h1>{t("Tabs")}</h1>
        <form
          className="tablib-search"
          onSubmit={(e) => {
            e.preventDefault();
            search();
          }}
        >
          <SearchIcon />
          <input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("Search songs or artists on gprotab.net")} aria-label={t("Search")} />
          <button type="submit" disabled={!query.trim() || searching}>
            {t("Search")}
          </button>
        </form>
        <button className="quiet" onClick={addFiles}>
          <PlusIcon /> {t("Add from files…")}
        </button>
        <span className="tabedit-pop newtab-anchor">
          <button className="quiet" onClick={() => setNewTab((o) => !o)} aria-expanded={newTab}>
            <PencilIcon /> {t("New tab")}
          </button>
          {newTab && (
            <Popover onClose={() => setNewTab(false)} anchor=".newtab-anchor" className="tabedit-panel newtab-panel" label={t("A new blank tab")}>
              <NewTabForm onCreate={createTab} onCancel={() => setNewTab(false)} />
            </Popover>
          )}
        </span>
      </header>
      <nav className="tablib-tabs" role="tablist">
        {(
          [
            ["popular", t("Popular")],
            ["recent", t("New")],
            ["artists", t("Artists")],
            ...(found ? [["found", t("Search: {q}", { q: found.q })]] : []),
            ...(artist ? [["artist", artist.a.name]] : []),
            ["mine", t("My tabs ({n})", { n: mine.length })],
          ] as [Tab, string][]
        ).map(([k, label]) => (
          <button key={k} role="tab" aria-selected={tab === k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {label}
          </button>
        ))}
      </nav>
      <div className={`tablib-body${(tab === "mine" && !mine.length) || tab === "artists" ? " solo" : ""}`}>
        {tab === "artists" ? artistIndex : tab === "mine" ? mineList : siteList}
        {tab === "artists"
          ? null
          : tab === "mine"
          ? mine.length > 0 && (mineDetail || homePanel(false))
          : (picked && hits.some((h) => h.path === picked.path) ? siteDetail : null) || homePanel(true)}
      </div>
      <footer className="tablib-credit">
        {t("Tabs are shared by the users of")}{" "}
        <button className="link" onClick={() => api.tabsiteOpen(SITE_URL).catch(() => {})}>
          gprotab.net
        </button>{" "}
        {t("for personal study. The source stays with the tab.")}
      </footer>
    </div>
  );
}
