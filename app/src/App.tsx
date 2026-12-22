import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ask, open } from "@tauri-apps/plugin-dialog";
import {
  api,
  errorText,
  formatTime,
  keyName,
  prettyKey,
  type Analysis,
  type Loaded,
  type MidiInput,
  type Prefs,
  type Progress,
  type SongNotes,
  type Track,
} from "./api";
import { hasNotes, loadShown, saveShown } from "./Notes";
import { hasTab, loadTabShown, saveTabShown } from "./Tab";
import { TabSearch } from "./TabSearch";
import { ScorePage } from "./ScorePage";
import { TabLibrary } from "./TabLibrary";
import { Ribbon } from "./Ribbon";
import { useScore } from "./useScore";
import { chordName, parseHarte, spellingFor, tidy, type ChordSpan, type SongChords } from "./chordSymbols";
import { DEFAULT_CONTROL, Lanes, stemInfo, type StemControl } from "./Lanes";
import { ExportSheet, type NotesStatus } from "./Export";
import { Logo, Mark } from "./Logo";
import { Overview } from "./Overview";
import { PracticeBar } from "./PracticeBar";
import {
  DEFAULT_PRACTICE,
  barBeat,
  clampSpeed,
  nextSectionName,
  readPractice,
  localSections,
  sameBinding,
  sectionAt,
  sectionRange,
  snap,
  type Binding,
  type Loop,
  type PedalAction,
  type Practice,
} from "./practice";
import { DEFAULT_SETTINGS, modelSource, SettingsSheet, type Settings, type SettingsTab } from "./Settings";
import { NeedsModelBanner, splitterMissing, useModels } from "./Models";
import { useSounds } from "./Sounds";
import { CloseIcon, ExportIcon, FeedbackIcon, GearIcon, MinusIcon, MoreIcon, PauseIcon, PlayIcon, PlusIcon, Popover, SearchIcon, Sheet, SongsIcon, TabsIcon, FoldIcon, SparkleIcon, SplitIcon, StemBars, TrashIcon } from "./ui";
import { keys as keyNames, lang, t, tn, useLang } from "./i18n";
import { useTransport } from "./useTransport";
import { Notices } from "./Notices";
import { MIN_SPAN, fit, isZoomed, reveal, zoomAt, type View } from "./view";

const AUDIO_EXTS = ["mp3", "wav", "flac", "m4a", "aac", "ogg", "aif", "aiff", "mp4"];
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

const SETTINGS_KEY = "prisjam.settings";
const SELECTED_KEY = "prisjam.selected";

function loadSettings(): Settings {
  try {
    return { ...DEFAULT_SETTINGS, ...JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "{}") };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

export default function App() {
  const uiLang = useLang();
  const [tracks, setTracks] = useState<Track[]>([]);
  const [selected, setSelected] = useState<string | null>(() => localStorage.getItem(SELECTED_KEY));
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [controls, setControls] = useState<StemControl[]>([]);
  const [progress, setProgress] = useState<Record<string, Progress>>({});
  const [pending, setPending] = useState<string[]>([]); // files being added
  const [dragging, setDragging] = useState(false);
  const [settings, setSettings] = useState<Settings>(loadSettings);
  const [showSettings, setShowSettings] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab | undefined>(undefined);
  /** A new issue on GitHub in the browser; nothing is sent until the person submits it there. */
  const reportBug = (message: string | null) => api.reportBug(message, lang() === "zh", settings.device).catch((e) => setError(errorText(e)));
  const openSettings = useCallback((tab?: SettingsTab) => {
    setSettingsTab(tab);
    setShowSettings(true);
  }, []);
  const [showKeys, setShowKeys] = useState(false);
  const [showMenu, setShowMenu] = useState(false);
  const [showExport, setShowExport] = useState(false);
  const [showTabSearch, setShowTabSearch] = useState(false);
  /** The track shown as a page of tablature, or null for the stems. */
  const [page, setPage] = useState<number | null>(null);
  /** The songs (the player) or the tab library. */
  const [mode, setMode] = useState<"songs" | "tabs">("songs");
  /** The song list folded away, for more room to practise. */
  const [listHidden, setListHiddenState] = useState(() => localStorage.getItem("prisjam.listHidden") === "1");
  /** A narrow window: the song list opens over the page as a drawer, closed until asked for. */
  const narrow = useNarrow();
  const [drawer, setDrawer] = useState(false);
  useEffect(() => setDrawer(false), [narrow]);
  /** On the score page the list has its own state, folded unless asked for: the page takes the room. */
  const [listHiddenScore, setListHiddenScoreState] = useState(() => localStorage.getItem("prisjam.listHiddenScore") !== "0");
  const onScore = page !== null && mode === "songs";
  const onScoreRef = useRef(onScore);
  onScoreRef.current = onScore;
  const storeListHidden = (h: boolean) => {
    if (onScoreRef.current) {
      localStorage.setItem("prisjam.listHiddenScore", h ? "1" : "0");
      setListHiddenScoreState(h);
    } else {
      localStorage.setItem("prisjam.listHidden", h ? "1" : "0");
      setListHiddenState(h);
    }
  };
  const setListHidden = (h: boolean) => {
    if (narrow) return setDrawer(!h);
    storeListHidden(h);
  };
  const listGone = narrow ? !drawer : onScore ? listHiddenScore : listHidden;
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const models = useModels(setError, setToast, () => modelSource(settingsRef.current));
  const sounds = useSounds(setError, setToast, () => modelSource(settingsRef.current));
  const hasBeats = models.has("beat_this");
  const [view, setView] = useState<View>({ start: 0, span: 1 });
  const [analysis, setAnalysis] = useState<{ id: string; a: Analysis } | null>(null);
  const hasChordModel = models.has("chords_lvc");
  const hasNoteModel = models.has("basic_pitch");
  const [notes, setNotes] = useState<{ id: string; n: SongNotes | null; working: boolean; failed: boolean } | null>(null);
  const [notesShown, setNotesShown] = useState<string[]>(loadShown);
  const [tabShown, setTabShown] = useState<string[]>(loadTabShown);
  const [chords, setChords] = useState<{ id: string; c: SongChords | null; working: boolean; failed: boolean } | null>(null);
  const [analyzing, setAnalyzing] = useState<string | null>(null);
  const [practice, setPractice] = useState<Practice>(DEFAULT_PRACTICE);
  const [midi, setMidi] = useState<{ n: number; m: MidiInput } | null>(null);

  const { status, position, onPosition, seek: seekTo, play, pause, now, reset, setSpeed, setLimit } = useTransport(!!loaded);
  const follow = useRef(true);

  const track = useMemo(() => tracks.find((t) => t.id === selected) ?? null, [tracks, selected]);
  /** With no song open the list is the page: kept open beside it, however narrow. */
  const docked = narrow && !track && tracks.length > 0;
  const running = selected ? progress[selected] : undefined;
  const ready = !!loaded && loaded.trackId === selected;
  const dur = loaded?.duration ?? 0;

  useEffect(() => localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings)), [settings]);
  useEffect(() => {
    if (selected) localStorage.setItem(SELECTED_KEY, selected);
    else localStorage.removeItem(SELECTED_KEY);
  }, [selected]);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 5000);
    return () => clearTimeout(t);
  }, [toast]);

  const refresh = useCallback(async () => {
    const list = await api.list();
    setTracks(list);
    return list;
  }, []);

  useEffect(() => {
    refresh()
      .then((list) => setSelected((s) => (s && list.some((t) => t.id === s) ? s : null)))
      .catch((e) => setError(errorText(e)));
    const un = api.onProgress((p) => setProgress((all) => (all[p.id] ? { ...all, [p.id]: p } : all)));
    return () => void un.then((f) => f());
  }, [refresh]);

  // ---------- saved per-song settings ----------

  const live = useRef({ loaded, controls, practice });
  live.current = { loaded, controls, practice };
  const lastSaved = useRef("");
  const switching = useRef(false); // the player already holds the next song; don't save it under the old one

  const saveNow = useCallback(async () => {
    const { loaded, controls, practice } = live.current;
    if (!loaded || switching.current) return;
    const stems: Prefs["stems"] = {};
    loaded.stems.forEach((n, i) => (stems[n] = controls[i] ?? DEFAULT_CONTROL));
    const prefs: Prefs = { stems, position: Math.round(now() * 10) / 10, practice };
    const json = JSON.stringify(prefs);
    if (json === lastSaved.current) return;
    lastSaved.current = json;
    await api.prefsSet(loaded.trackId, prefs).catch(() => {});
  }, [now]);

  useEffect(() => {
    const t = setInterval(saveNow, 2000);
    window.addEventListener("beforeunload", saveNow);
    return () => {
      clearInterval(t);
      window.removeEventListener("beforeunload", saveNow);
    };
  }, [saveNow]);

  // ---------- loading a song ----------

  const loadToken = useRef(0);
  /** The tab library has the player: the song goes back in when the songs are shown again. */
  const playerTaken = useRef(false);
  const loadTrack = useCallback(
    async (id: string) => {
      const token = ++loadToken.current;
      await saveNow();
      try {
        const [l, prefs] = await Promise.all([
          api.load(id),
          api.prefsGet(id).catch((): Prefs => ({ stems: {}, position: 0 })),
        ]);
        if (token !== loadToken.current) return; // another song was picked meanwhile
        switching.current = true;
        const cs = l.stems.map((n) => prefs.stems[n] ?? DEFAULT_CONTROL);
        await Promise.all(
          cs.map((c, i) => (c.gain !== 1 || c.mute || c.solo ? api.setStem(i, c.gain, c.mute, c.solo) : null)),
        );
        reset(l.duration);
        const resume = prefs.position > 0.5 && prefs.position < l.duration - 1 ? prefs.position : 0;
        if (resume) await seekTo(resume);
        follow.current = true;
        setView(reveal(fit(l.duration), resume, l.duration));
        const read = readPractice(prefs.practice);
        const pr = { ...read, sections: localSections(read.sections) };
        setControls(cs);
        setPractice(pr);
        setLoaded(l);
        live.current = { loaded: l, controls: cs, practice: pr };
        lastSaved.current = "";
      } catch (e) {
        if (token !== loadToken.current) return;
        setLoaded(null);
        setError(errorText(e));
      } finally {
        if (token === loadToken.current) switching.current = false;
      }
    },
    [saveNow, reset, seekTo],
  );

  useEffect(() => {
    if (selected) loadTrack(selected);
    else setLoaded(null);
  }, [selected, loadTrack]);
  useEffect(() => {
    if (mode === "songs" && playerTaken.current) {
      playerTaken.current = false;
      if (selected) loadTrack(selected);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode]);

  // ---------- beats, tempo and key ----------

  // Analyse a song the first time it is opened (a few seconds), and again once it has stems,
  // because the key reads better without the drums. One run per song at a time.
  const analyses = useRef(new Map<string, Promise<Analysis>>());
  const loadedId = loaded?.trackId;
  const hasDrums = !!track?.stems.includes("drums");
  useEffect(() => {
    if (!loadedId || loadedId !== selected) return;
    const id = loadedId;
    let stale = false;
    (async () => {
      const saved = await api.analysis(id).catch(() => null);
      if (stale) return;
      setAnalysis(saved ? { id, a: saved } : null);
      if (!hasBeats) return; // the beats model isn't installed: nothing to work it out with
      if (saved && !(hasDrums && saved.key?.source === "mix")) return;
      let job = analyses.current.get(id);
      if (!job) {
        job = api.analyze(id);
        analyses.current.set(id, job);
        job.finally(() => analyses.current.delete(id)).catch(() => {});
      }
      setAnalyzing(id);
      try {
        const a = await job;
        if (!stale) setAnalysis({ id, a });
      } catch (e) {
        if (!stale) setError(t("Could not find the beats and key: {msg}", { msg: errorText(e) }));
      } finally {
        if (!stale) setAnalyzing(null);
      }
    })();
    return () => {
      stale = true;
      setAnalyzing(null);
    };
  }, [loadedId, selected, hasDrums, hasBeats]);

  const songAnalysis = analysis && analysis.id === selected ? analysis.a : null;

  // Chords: the saved ones, else worked out from the full mix (a few seconds, no stems needed).
  // Corrections are saved as they are made; working them out again replaces them.
  const chordJobs = useRef(new Map<string, Promise<SongChords>>());
  const workOutChords = useCallback((id: string, isStale: () => boolean) => {
    let job = chordJobs.current.get(id);
    if (!job) {
      job = api.analyzeChords(id);
      chordJobs.current.set(id, job);
      job.finally(() => chordJobs.current.delete(id)).catch(() => {});
    }
    setChords((c) => ({ id, c: c?.id === id ? c.c : null, working: true, failed: false }));
    job.then(
      (c) => !isStale() && setChords({ id, c, working: false, failed: false }),
      (e) => {
        if (isStale()) return;
        setChords((c) => ({ id, c: c?.id === id ? c.c : null, working: false, failed: true }));
        setError(t("Could not work out the chords: {msg}", { msg: errorText(e) }));
      },
    );
  }, []);
  useEffect(() => {
    if (!loadedId || loadedId !== selected) return;
    const id = loadedId;
    let stale = false;
    (async () => {
      const saved = await api.chords(id).catch(() => null);
      if (stale) return;
      setChords({ id, c: saved, working: false, failed: false });
      if (!saved && hasChordModel) workOutChords(id, () => stale);
    })();
    return () => {
      stale = true;
    };
  }, [loadedId, selected, hasChordModel, workOutChords]);
  const songChords = chords && chords.id === selected ? chords : null;
  const saveChords = useCallback((id: string, spans: ChordSpan[]) => {
    setChords((c) => ({ id, c: { model: c?.c?.model ?? "chords_lvc", edited: true, spans }, working: false, failed: false }));
    api.saveChords(id, spans).catch((e) => setError(t("Could not save the chords: {msg}", { msg: errorText(e) })));
  }, []);

  // Notes: per stem (guitar, bass, piano), worked out after splitting, about a second a stem.
  // Asking again is cheap: the backend redoes only stems whose audio changed (split again,
  // better bass/guitar), so this runs whenever the loaded stems change.
  const loadedStems = loaded?.stems.join("|") ?? "";
  useEffect(() => {
    if (!loadedId || loadedId !== selected || !loadedStems.split("|").some(hasNotes)) {
      setNotes(null);
      return;
    }
    const id = loadedId;
    let stale = false;
    setNotes((n) => ({ id, n: n?.id === id ? n.n : null, working: true, failed: false }));
    api.analyzeNotes(id).then(
      (n) => !stale && setNotes({ id, n, working: false, failed: false }),
      (e) => {
        if (stale) return;
        setNotes((n) => ({ id, n: n?.id === id ? n.n : null, working: false, failed: true }));
        // without the model, the lane offers to install it instead
        if (hasNoteModel) setError(t("Could not find the notes: {msg}", { msg: errorText(e) }));
      },
    );
    return () => {
      stale = true;
    };
  }, [loadedId, selected, loadedStems, hasNoteModel]);
  const songNotes = notes && notes.id === selected ? notes : null;
  // waveform -> notes -> (guitar and bass) tablature -> waveform
  const toggleNotes = useCallback(
    (stem: string) => {
      const shown = notesShown.includes(stem);
      const asTab = tabShown.includes(stem);
      const nextShown = !shown ? [...notesShown, stem] : hasTab(stem) && !asTab ? notesShown : notesShown.filter((s) => s !== stem);
      const nextTab = shown && hasTab(stem) && !asTab ? [...tabShown, stem] : tabShown.filter((s) => s !== stem);
      saveShown(nextShown);
      saveTabShown(nextTab);
      setNotesShown(nextShown);
      setTabShown(nextTab);
    },
    [notesShown, tabShown],
  );

  // bumped when the song's tuning is changed: a score made from the notes is made again
  const [tuningRev, setTuningRev] = useState(0);
  // The score: tablature of the guitar and bass stems, edited in their lanes and heard by synth.
  const scoreUi = useScore({
    id: ready ? (loaded?.trackId ?? null) : null,
    loaded,
    stems: loaded?.stems ?? [],
    controls,
    basis: [songNotes?.n, songAnalysis, tuningRev],
    shown: tabShown.filter((s) => notesShown.includes(s)),
    page,
    marks: () => gp5Marks(),
    playing: status.playing,
    seek: (s: number) => seek(s),
    setError,
  });
  /** The stem a part of the score page plays in: a track's own, and "drums" for the drum parts. */
  const partStem = (i: number): string | undefined => {
    const sc = scoreUi.score;
    if (!sc) return undefined;
    return i < sc.tracks.length ? sc.tracks[i]?.stem : "drums";
  };
  /** The page of tablature on or off; it opens on the first track whose lane shows tablature. */
  const togglePage = () => {
    if (!ready) return;
    setPage((p) => {
      if (p !== null) return null;
      const tracks = scoreUi.score?.tracks ?? [];
      const i = tracks.findIndex((x) => !!x.stem && tabShown.includes(x.stem) && notesShown.includes(x.stem));
      return Math.max(0, i);
    });
  };
  /** Lanes of these stems show tablature (an imported tab's). */
  const showTabsOf = useCallback(
    (stems: string[]) => {
      const nextShown = [...new Set([...notesShown, ...stems])];
      const nextTab = [...new Set([...tabShown, ...stems])];
      saveShown(nextShown);
      saveTabShown(nextTab);
      setNotesShown(nextShown);
      setTabShown(nextTab);
    },
    [notesShown, tabShown],
  );
  // ---------- practice: keep the player in step ----------

  const bpm = songAnalysis?.bpm ?? null;
  const beatsPerBar = songAnalysis?.beatsPerBar ?? 4;

  useEffect(() => {
    if (!loaded) return;
    api.tempoPitch(practice.speed, practice.semitones).catch((e) => setError(errorText(e)));
    setSpeed(practice.speed);
  }, [loaded, practice.speed, practice.semitones, setSpeed]);

  const loopKey = practice.loop?.on ? `${practice.loop.start}:${practice.loop.end}` : "";
  useEffect(() => {
    if (!loaded) return;
    const l = live.current.practice.loop;
    api.setLoop(l?.on ? l.start : null, l?.on ? l.end : null).catch((e) => setError(errorText(e)));
    setLimit(l?.on ? l.end : null);
  }, [loaded, loopKey, setLimit]);

  useEffect(() => {
    if (!loaded) return;
    const on = practice.countIn.on && !!bpm;
    api.countIn(on ? bpm : null, practice.countIn.bars * beatsPerBar).catch((e) => setError(errorText(e)));
  }, [loaded, practice.countIn.on, practice.countIn.bars, bpm, beatsPerBar]);

  // the speed trainer: a step faster every few passes round the loop
  const lastPasses = useRef(0);
  useEffect(() => {
    const prev = lastPasses.current;
    lastPasses.current = status.passes;
    const tr = practice.trainer;
    if (!tr.on || !practice.loop?.on || status.passes <= prev || status.passes % tr.every !== 0) return;
    if (practice.speed >= tr.to) return;
    const speed = clampSpeed(Math.min(tr.to, practice.speed + tr.step));
    setPractice((p) => ({ ...p, speed }));
    setToast(t("Speeding up to {pct}%.", { pct: Math.round(speed * 100) }));
  }, [status.passes, practice.trainer, practice.loop?.on, practice.speed]);

  // ---------- separation ----------

  const selectedRef = useRef(selected);
  selectedRef.current = selected;

  const runJob = useCallback(
    async (id: string, job: Progress["job"]) => {
      setError(null);
      setProgress((all) => ({ ...all, [id]: { id, job, phase: "queued", done: 0, total: 0 } }));
      const started = performance.now();
      try {
        const song = await (job === "stems"
          ? api.separate(id, settings.device)
          : job === "guitar"
            ? api.splitGuitar(id, settings.device)
            : api.improveStem(id, job === "bass" ? "bass" : "guitar", settings.device));
        if (selectedRef.current === id) await saveNow();
        await refresh();
        if (selectedRef.current === id) await loadTrack(id);
        const secs = Math.round((performance.now() - started) / 1000);
        setToast(
          job === "stems"
            ? t("{title}: split into {n} stems in {secs} s.", { title: song.title, n: song.stems.length, secs })
            : job === "guitar"
              ? t("{title}: guitar split into lead and rhythm in {secs} s.", { title: song.title, secs })
              : t(job === "bass" ? "{title}: bass redone in {secs} s." : "{title}: guitar redone in {secs} s.", { title: song.title, secs }),
        );
      } catch (e) {
        const msg = errorText(e);
        const what = { stems: "Splitting", guitar: "Splitting the guitar", bass: "Redoing the bass", "guitar-stem": "Redoing the guitar" }[job];
        if (!msg.includes("cancelled")) setError(t("{what} failed: {msg}", { what: t(what), msg }));
      } finally {
        setProgress(({ [id]: _, ...rest }) => rest);
      }
    },
    [settings.device, refresh, loadTrack, saveNow],
  );
  const separate = useCallback((id: string) => runJob(id, "stems"), [runJob]);

  // ---------- adding songs ----------

  const importPaths = useCallback(
    async (paths: string[]) => {
      setError(null);
      setPending((p) => [...p, ...paths]);
      for (const path of paths) {
        try {
          const t = await api.importFile(path);
          await refresh();
          setSelected(t.id);
          if (settings.autoSplit) separate(t.id);
        } catch (e) {
          setError(t("Could not add {name}: {msg}", { name: fileName(path), msg: errorText(e) }));
        } finally {
          setPending((p) => {
            const i = p.indexOf(path);
            return i < 0 ? p : [...p.slice(0, i), ...p.slice(i + 1)];
          });
        }
      }
    },
    [refresh, separate, settings.autoSplit],
  );

  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      // something dragged inside the window, not files from outside
      if (e.payload.type === "enter" && e.payload.paths.length === 0) return;
      if (e.payload.type === "enter") setDragging(true);
      else if (e.payload.type === "leave") setDragging(false);
      else if (e.payload.type === "drop") {
        setDragging(false);
        if (e.payload.paths.length === 0) return;
        const audio = e.payload.paths.filter((p) => AUDIO_EXTS.includes(p.split(".").pop()?.toLowerCase() ?? ""));
        if (audio.length) importPaths(audio);
        else setError(t("That isn't an audio file. Drop an mp3, wav, flac, m4a or ogg file."));
      }
    });
    return () => void un.then((f) => f());
  }, [importPaths]);

  const addSongs = useCallback(async () => {
    const picked = await open({ multiple: true, filters: [{ name: t("Audio"), extensions: AUDIO_EXTS }] });
    if (picked) importPaths(Array.isArray(picked) ? picked : [picked]);
  }, [importPaths]);

  const removeTrack = async () => {
    if (!track) return;
    const ok = await ask(
      t('"{title}" and its stems will be deleted from your library. The original file stays where it is.', { title: track.title }),
      { title: t("Remove song?"), kind: "warning", okLabel: t("Remove"), cancelLabel: t("Keep") },
    );
    if (!ok) return;
    try {
      await api.remove(track.id);
      setSelected(null);
      setLoaded(null);
    } catch (e) {
      setError(t("Could not remove {title}: {msg}", { title: track.title, msg: errorText(e) }));
    }
    await refresh().catch(() => {});
  };

  // ---------- playback ----------

  const setControl = useCallback((i: number, c: StemControl) => {
    setControls((all) => all.map((x, j) => (j === i ? c : x)));
    api.setStem(i, c.gain, c.mute, c.solo).catch((e) => setError(errorText(e)));
  }, []);

  const seek = useCallback(
    (s: number) => {
      follow.current = true;
      setView((v) => reveal(v, s, dur));
      seekTo(s);
    },
    [seekTo, dur],
  );

  const changeView = useCallback((v: View, manual: boolean) => {
    if (manual) follow.current = false;
    setView(v);
  }, []);

  const togglePlay = useCallback(async () => {
    if (!loaded) return;
    follow.current = true;
    if (status.playing) {
      await pause();
      saveNow();
    } else await play();
  }, [loaded, status.playing, play, pause, saveNow]);

  // keep the playhead on screen while playing, unless the person has scrolled away
  useEffect(() => {
    if (!status.playing || !dur) return;
    return onPosition((pos) => {
      if (follow.current) setView((v) => reveal(v, pos, dur));
    });
  }, [status.playing, dur, onPosition]);

  const zoom = useCallback(
    (factor: number) => {
      if (!dur) return;
      follow.current = true;
      setView((v) => zoomAt(v, factor, now(), dur));
    },
    [dur, now],
  );

  const showWhole = useCallback(() => {
    follow.current = true;
    if (dur) setView(fit(dur));
  }, [dur]);

  // ---------- practice actions ----------

  const updatePractice = useCallback((patch: Partial<Practice>) => setPractice((p) => ({ ...p, ...patch })), []);
  // the section names the app gave follow the language when it changes (and are saved so)
  useEffect(() => {
    setPractice((p) => {
      const sections = localSections(p.sections);
      return sections === p.sections ? p : { ...p, sections };
    });
  }, [uiLang]);

  /** Sets the loop. Once it is final and on, a playhead outside it jumps to its start. */
  const setLoop = useCallback(
    (l: Loop | null, final = true) => {
      updatePractice({ loop: l });
      if (final && l?.on) {
        const t = now();
        if (t < l.start - 0.01 || t >= l.end) seek(l.start);
      }
    },
    [updatePractice, now, seek],
  );

  const loopHere = useCallback(() => {
    if (!dur) return;
    const t = now();
    const down = songAnalysis?.downbeats ?? [];
    let l: Loop;
    if (down.length > 4) {
      let i = 0;
      while (i + 1 < down.length && down[i + 1] <= t + 0.05) i++;
      l = { start: down[i], end: down[i + 4] ?? dur, on: true };
    } else l = { start: t, end: Math.min(dur, t + 8), on: true };
    setLoop(l);
  }, [dur, now, songAnalysis, setLoop]);

  const toggleLoop = useCallback(() => {
    const l = live.current.practice.loop;
    if (!l) return loopHere();
    setLoop({ ...l, on: !l.on });
  }, [loopHere, setLoop]);

  /** I and O: put the loop start or end at the playhead (on the nearest beat). */
  const loopPoint = useCallback(
    (edge: "start" | "end") => {
      if (!dur) return;
      const at = snap(now(), songAnalysis, 0.15);
      const l = live.current.practice.loop;
      let next: Loop;
      if (!l) next = edge === "start" ? { start: at, end: Math.min(dur, at + 8), on: true } : { start: Math.max(0, at - 8), end: at, on: true };
      else if (edge === "start") next = at < l.end - 0.1 ? { ...l, start: at, on: true } : { start: at, end: Math.min(dur, at + (l.end - l.start)), on: true };
      else next = at > l.start + 0.1 ? { ...l, end: at, on: true } : { start: Math.max(0, at - (l.end - l.start)), end: at, on: true };
      updatePractice({ loop: next });
      setToast(edge === "start" ? t("Loop starts at {time}.", { time: formatTime(next.start) }) : t("Loop ends at {time}.", { time: formatTime(next.end) }));
    },
    [dur, now, songAnalysis, updatePractice],
  );

  const nudgeLoop = useCallback(
    (edge: "start" | "end", dir: -1 | 1) => {
      const l = live.current.practice.loop;
      if (!l) return;
      const beats = songAnalysis?.beats ?? [];
      let t: number;
      if (beats.length) {
        const i = beats.reduce((best, b, k) => (Math.abs(b - l[edge]) < Math.abs(beats[best] - l[edge]) ? k : best), 0);
        const exact = Math.abs(beats[i] - l[edge]) < 0.02;
        t = beats[exact ? i + dir : dir > 0 ? (beats[i] > l[edge] ? i : i + 1) : beats[i] < l[edge] ? i : i - 1] ?? l[edge];
      } else t = l[edge] + dir * 0.1;
      t = Math.max(0, Math.min(dur, t));
      const next = { ...l, [edge]: t };
      if (next.end - next.start >= 0.1) setLoop(next);
    },
    [songAnalysis, dur, setLoop],
  );

  const addSection = useCallback(() => {
    if (!dur) return;
    const at = snap(now(), songAnalysis, 0.25);
    const ss = live.current.practice.sections;
    if (ss.some((x) => Math.abs(x.t - at) < 0.3)) return;
    const label = nextSectionName(ss);
    updatePractice({ sections: [...ss, { t: at, label }].sort((a, b) => a.t - b.t) });
    setToast(t('Marked "{label}" at {time}. Right-click it to rename.', { label, time: formatTime(at) }));
  }, [dur, now, songAnalysis, updatePractice]);

  // Sections from the music: once, by themselves, when a song has beats and no sections yet;
  // again on request (replacing what is there, after asking).
  const [findingSections, setFindingSections] = useState<string | null>(null);
  const findSections = useCallback(
    async (id: string, auto: boolean) => {
      setFindingSections(id);
      try {
        const parts = await api.findSections(id);
        const current = live.current;
        if (current.loaded?.trackId !== id) return;
        if (auto && current.practice.sections.length) return; // marked by hand meanwhile
        const letter = (n: number) => (n < 26 ? String.fromCharCode(65 + n) : String(n + 1));
        const sections = parts.map((p) => ({ t: p.start, label: t("Part {letter}", { letter: letter(p.label) }) }));
        updatePractice({ sections, sectionsFound: true });
        if (!auto) setToast(t("Found {n} sections. Right-click one to rename it.", { n: sections.length }));
      } catch (e) {
        if (!auto) setError(t("Could not find the sections: {error}", { error: errorText(e) }));
        else if (live.current.loaded?.trackId === id) updatePractice({ sectionsFound: true });
      } finally {
        setFindingSections((f) => (f === id ? null : f));
      }
    },
    [updatePractice],
  );
  useEffect(() => {
    if (!loaded || !songAnalysis || loaded.trackId !== selected) return;
    if (practice.sections.length || practice.sectionsFound) return;
    findSections(loaded.trackId, true);
    // only when the song, its beats or the flag change: not on every section edit
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded?.trackId, songAnalysis, practice.sectionsFound]);
  const findSectionsAgain = useCallback(async () => {
    const id = live.current.loaded?.trackId;
    if (!id) return;
    if (live.current.practice.sections.length) {
      const ok = await ask(t("Find the sections from the music? This replaces the sections marked now."), {
        title: t("Find sections"),
        kind: "warning",
        okLabel: t("Find sections"),
        cancelLabel: t("Keep mine"),
      });
      if (!ok) return;
    }
    findSections(id, false);
  }, [findSections]);

  const jumpSection = useCallback(
    (dir: -1 | 1) => {
      const ss = live.current.practice.sections;
      const t = now();
      if (dir < 0) {
        // like a CD player: back to this section's start, or the one before if just past it
        const before = ss.filter((x) => x.t < t - 0.75);
        seek(before.length ? before[before.length - 1].t : 0);
      } else {
        const after = ss.find((x) => x.t > t + 0.05);
        if (after) seek(after.t);
      }
    },
    [now, seek],
  );

  /** Enter: back to where this passage starts (loop, else section, else song). */
  const restart = useCallback(() => {
    const p = live.current.practice;
    if (p.loop?.on) return seek(p.loop.start);
    const i = sectionAt(p.sections, now());
    seek(i >= 0 ? sectionRange(p.sections, i, dur)[0] : 0);
  }, [seek, now, dur]);

  const changeSpeed = useCallback(
    (d: number) => setPractice((p) => ({ ...p, speed: clampSpeed(p.speed + d), trainer: { ...p.trainer, on: false } })),
    [],
  );
  const changePitch = useCallback((d: number) => setPractice((p) => ({ ...p, semitones: Math.max(-12, Math.min(12, p.semitones + d)) })), []);
  const toggleCountIn = useCallback(() => {
    if (!bpm) return setToast(t("The count-in needs the song's tempo, which is still being worked out."));
    setPractice((p) => ({ ...p, countIn: { ...p.countIn, on: !p.countIn.on } }));
  }, [bpm]);

  const runAction = useCallback(
    (a: PedalAction) => {
      switch (a) {
        case "togglePlay":
          return togglePlay();
        case "restart":
          return restart();
        case "prevSection":
          return jumpSection(-1);
        case "nextSection":
          return jumpSection(1);
        case "toggleLoop":
          return toggleLoop();
        case "slower":
          return changeSpeed(-0.05);
        case "faster":
          return changeSpeed(0.05);
      }
    },
    [togglePlay, restart, jumpSection, toggleLoop, changeSpeed],
  );

  const boundAction = (b: Binding): PedalAction | undefined =>
    (Object.entries(settings.bindings) as [PedalAction, Binding][]).find(([, x]) => x && sameBinding(x, b))?.[0];

  // ---------- keyboard and pedals ----------

  const notesStatus: NotesStatus = !songNotes || songNotes.working
                    ? "working"
                    : songNotes.failed
                      ? hasNoteModel
                        ? "failed"
                        : "no-model"
                      : "ready";
  // sections and chords as shown, chords at the recording's pitch
  const gp5Marks = () => {
    const spelling = spellingFor(songAnalysis?.key, 0);
    const spans = songChords?.c ? tidy(songChords.c.spans, songAnalysis, !songChords.c.edited) : [];
    const chords = spans
      .map((s) => ({ t: s.start, c: parseHarte(s.chord) }))
      .filter((s) => s.c)
      .map((s) => ({ t: s.t, name: chordName(s.c, 0, spelling) }));
    const sections = practice.sections.map((s) => ({ t: s.t, name: s.label }));
    return { sections, chords };
  };
  const canExport = !!track && track.stems.length > 0 && ready && !running;
  const openExport = () => canExport && setShowExport(true);
  const narrowRef = useRef(narrow);
  narrowRef.current = narrow;
  const listGoneRef = useRef(listGone);
  listGoneRef.current = listGone;
  const toggleList = () => {
    setMode("songs");
    if (narrowRef.current) return setDrawer((d) => !d);
    storeListHidden(!listGoneRef.current);
  };
  const keys = useRef({ mode, playing: status.playing, togglePage, openExport, togglePlay, seek, zoom, showWhole, setControl, controls, dur, addSongs, now, restart, toggleLoop, loopPoint, addSection, jumpSection, changeSpeed, changePitch, toggleCountIn, runAction, boundAction, showSettings, toggleList, showExport });
  keys.current = { mode, playing: status.playing, togglePage, openExport, togglePlay, seek, zoom, showWhole, setControl, controls, dur, addSongs, now, restart, toggleLoop, loopPoint, addSection, jumpSection, changeSpeed, changePitch, toggleCountIn, runAction, boundAction, showSettings, toggleList, showExport };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const k = keys.current;
      const el = e.target as HTMLElement;
      const isSlider = el.tagName === "INPUT" && (el as HTMLInputElement).type === "range";
      if (["TEXTAREA", "SELECT"].includes(el.tagName) || (el.tagName === "INPUT" && !isSlider)) return;
      const mod = e.metaKey || e.ctrlKey;

      if (mod && e.key.toLowerCase() === "o") {
        e.preventDefault();
        k.addSongs();
        return;
      }
      if (mod && e.key === "\\" && !k.showSettings) {
        e.preventDefault();
        k.toggleList();
        return;
      }
      if (mod && e.key.toLowerCase() === "e" && !k.showSettings) {
        e.preventDefault();
        k.openExport();
        return;
      }
      // a sheet over the song takes the keys: Space there presses its own buttons
      if (mod || e.altKey || k.showSettings || k.showExport || k.mode === "tabs") return;

      const pedal = k.boundAction({ type: "key", code: e.code });
      if (pedal && k.dur) {
        e.preventDefault();
        if (!e.repeat) k.runAction(pedal);
        return;
      }

      const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
      if (e.code === "Space" && e.shiftKey && k.dur) {
        // from the beginning, as Guitar Pro
        e.preventDefault();
        k.seek(0);
        if (!k.playing) k.togglePlay();
      } else if (e.code === "Space") {
        e.preventDefault(); // never "click" the focused button
        k.togglePlay();
      } else if (key === "?") {
        setShowKeys((s) => !s);
      } else if (key === "Escape") {
        setShowKeys(false);
        setShowMenu(false);
        setDrawer(false);
      } else if (!k.dur) {
        return;
      } else if (!isSlider && (key === "ArrowLeft" || key === "ArrowRight")) {
        e.preventDefault();
        const step = (e.shiftKey ? 1 : 5) * (key === "ArrowLeft" ? -1 : 1);
        k.seek(Math.max(0, Math.min(k.dur, k.now() + step)));
      } else if (!isSlider && (key === "ArrowUp" || key === "ArrowDown")) {
        e.preventDefault();
        k.changePitch(key === "ArrowUp" ? 1 : -1);
      } else if (key === "Enter") {
        e.preventDefault();
        k.restart();
      } else if (key === "Home") {
        e.preventDefault();
        k.seek(0);
      } else if (key === "=" || key === "+") {
        k.zoom(0.5);
      } else if (key === "-" || key === "_") {
        k.zoom(2);
      } else if (key === "f") {
        k.showWhole();
      } else if (key === "l" || key === "F9") {
        k.toggleLoop();
      } else if (key === "i" || key === "o") {
        k.loopPoint(key === "i" ? "start" : "end");
      } else if (key === "m") {
        k.addSection();
      } else if (key === "[" || key === "]") {
        k.jumpSection(key === "[" ? -1 : 1);
      } else if (key === "," || key === "." || key === "<" || key === ">") {
        k.changeSpeed(key === "," || key === "<" ? -0.05 : 0.05);
      } else if (key === "c") {
        k.toggleCountIn();
      } else if (key === "t") {
        k.togglePage();
      } else if (key === "0") {
        k.controls.forEach((c, i) => c.solo && k.setControl(i, { ...c, solo: false }));
      } else {
        const digit = /^Digit([1-9])$/.exec(e.code);
        const i = digit ? Number(digit[1]) - 1 : -1;
        const c = k.controls[i];
        if (!c) return;
        e.preventDefault();
        k.setControl(i, e.shiftKey ? { ...c, mute: !c.mute } : { ...c, solo: !c.solo });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // MIDI pedals: a note-on, or a controller going past half way (a sustain pedal pressed)
  useEffect(() => {
    let n = 0;
    const down = new Map<string, boolean>();
    const un = api.onMidi((m) => {
      setMidi({ n: ++n, m });
      const id = `${m.channel}:${m.number}`;
      if (m.kind === "cc") {
        const was = down.get(id) ?? false;
        down.set(id, m.value >= 64);
        if (was || m.value < 64) return;
      }
      const k = keys.current;
      if (k.showSettings || k.showExport || !k.dur) return; // learning happens there
      const a = k.boundAction({ type: "midi", kind: m.kind, channel: m.channel, number: m.number });
      if (a) k.runAction(a);
    });
    return () => void un.then((f) => f());
  }, []);

  const openModels = useCallback(() => openSettings("models"), [openSettings]);
  const handleSections = useCallback((sections: Practice["sections"]) => updatePractice({ sections }), [updatePractice]);
  const handleCapo = useCallback((capo: number) => updatePractice({ capo }), [updatePractice]);
  const notesByStem = useMemo(
    () => Object.fromEntries(Object.entries(songNotes?.n?.stems ?? {}).map(([k, v]) => [k, v.notes])),
    [songNotes?.n],
  );
  const chordsProp = useMemo(
    () => ({
      spans: songChords?.c?.spans ?? null,
      edited: !!songChords?.c?.edited,
      status: (songChords?.working
        ? "working"
        : songChords?.c
          ? "ready"
          : !hasChordModel
            ? "no-model"
            : songChords?.failed
              ? "failed"
              : "working") as "ready" | "working" | "no-model" | "failed",
      semitones: practice.semitones,
      capo: practice.capo,
      onCapo: handleCapo,
      onChange: (spans: ChordSpan[]) => loadedId && saveChords(loadedId, spans),
      onRedo: () => loadedId && workOutChords(loadedId, () => live.current.loaded?.trackId !== loadedId),
      onOpenModels: openModels,
    }),
    [songChords, hasChordModel, practice.semitones, practice.capo, handleCapo, loadedId, saveChords, workOutChords, openModels],
  );
  const notesProp = useMemo(
    () => ({
      byStem: notesByStem,
      status: notesStatus,
      shown: notesShown,
      tabShown,
      onToggle: toggleNotes,
      onOpenModels: openModels,
    }),
    [notesByStem, notesStatus, notesShown, tabShown, toggleNotes, openModels],
  );

  // ---------- render ----------

  const zoomed = dur ? isZoomed(view, dur) : false;
  const sectionIdx = sectionAt(practice.sections, position);
  const currentSection = sectionIdx >= 0 ? practice.sections[sectionIdx].label : null;
  const atMaxZoom = dur ? view.span <= Math.min(MIN_SPAN, dur) + 0.01 : true;

  return (
    <div className={`shell${mode === "tabs" || (listGone && !docked) ? " no-list" : ""}${narrow && !docked ? " narrow" : ""}${onScore && track ? " on-score" : ""}`}>
      <nav className="rail" aria-label={t("Sections of the app")}>
        <div className="rail-logo">
          <Logo />
        </div>
        <button
          className={mode === "songs" ? "on" : ""}
          aria-current={mode === "songs"}
          onClick={() => (mode === "songs" ? setListHidden(!listGone) : setMode("songs"))}
          title={mode === "songs" ? (listGone ? t("Show the song list (⌘\\)") : t("Hide the song list (⌘\\)")) : undefined}
        >
          <SongsIcon />
          <span>{t("Songs")}</span>
        </button>
        <button className={mode === "tabs" ? "on" : ""} aria-current={mode === "tabs"} onClick={() => setMode("tabs")}>
          <TabsIcon />
          <span>{t("Tabs")}</span>
        </button>
        <div className="rail-spacer" />
        <button onClick={() => reportBug(null)} title={t("Opens a new issue on GitHub, with your Prisjam version and system filled in")}>
          <FeedbackIcon />
          <span>{t("Feedback")}</span>
        </button>
        <button
          onClick={() => openSettings(splitterMissing(models) ? "models" : undefined)}
          title={splitterMissing(models) ? t("The stem splitter isn't downloaded yet") : undefined}
        >
          {splitterMissing(models) && <span className="rail-dot" aria-label={t("The stem splitter isn't downloaded yet")} />}
          <GearIcon />
          <span>{t("Settings")}</span>
        </button>
      </nav>
      {narrow && drawer && !docked && mode !== "tabs" && <div className="drawer-scrim" onClick={() => setDrawer(false)} />}
      <aside className="library" hidden={mode === "tabs" || (listGone && !docked)}>
        <header className="library-head">
          <h2>{t("Songs")}</h2>
          <button className="add" onClick={addSongs} title={t("Add songs (⌘O)")}>
            <PlusIcon /> {t("Add")}
          </button>
          <button className="quiet icon fold" onClick={() => setListHidden(true)} aria-label={t("Hide the song list")} title={t("Hide the song list (⌘\\)")}>
            <FoldIcon />
          </button>
        </header>
        <nav aria-label={t("Songs")}>
          {pending.map((p, i) => (
            <div key={`${p}-${i}`} className="song adding" aria-busy="true">
              <span className="song-title">{fileName(p).replace(/\.[^.]+$/, "")}</span>
              <span className="song-meta">{t("Reading audio…")}</span>
            </div>
          ))}
          {tracks.map((song) => {
            const p = progress[song.id];
            return (
              <button
                key={song.id}
                className={`song${song.id === selected && mode === "songs" ? " current" : ""}`}
                aria-current={song.id === selected && mode === "songs"}
                onClick={() => {
                  setSelected(song.id);
                  setMode("songs");
                  setDrawer(false);
                }}
              >
                <span className="song-title" title={song.title}>
                  {song.title}
                </span>
                <span className="song-meta">
                  {formatTime(song.duration)}
                  <span>{p ? phaseShort(p) : song.stems.length ? t("{n} stems", { n: song.stems.length }) : t("Full mix")}</span>
                </span>
                {p && <MiniBar p={p} />}
              </button>
            );
          })}
        </nav>
        {tracks.length === 0 && pending.length === 0 && <p className="note">{t("Your songs will appear here.")}</p>}
      </aside>

      <main className="stage">
        {mode !== "tabs" && <NeedsModelBanner models={models} needed={!track || track.stems.length === 0} onOpenSettings={() => openSettings("models")} />}
        {error && (
          <div className="error" role="alert">
            <span>{error}</span>
            <button onClick={() => reportBug(error)} title={t("Opens a new issue on GitHub with this message, your Prisjam version and system filled in")}>
              {t("Report")}
            </button>
            <button onClick={() => setError(null)}>{t("Dismiss")}</button>
          </div>
        )}

        {mode === "tabs" ? (
          <TabLibrary
            sounds={sounds}
            onManageSounds={() => openSettings("sounds")}
            songs={tracks.map((x) => ({ id: x.id, title: x.title }))}
            onUsed={(song, r) => {
              setSelected(song);
              setMode("songs");
              scoreUi.adopt(song, r.view);
              showTabsOf(r.view.score.tracks.flatMap((x) => (x.stem ? [x.stem] : [])));
              setToast(
                r.matched > 0
                  ? t("The tab is in the song: {matched} of its {tracks} parts matched the stems.", { matched: r.matched, tracks: r.tracks })
                  : t("The tab is in the song; none of its parts clearly matched a stem."),
              );
            }}
            onError={setError}
            takePlayer={async () => {
              if (status.playing) await pause();
              await saveNow();
              playerTaken.current = true;
              loadToken.current++;
              setLoaded(null);
            }}
          />
        ) : !track ? (
          <div className="empty">
            <div className="drop-zone">
              <Mark width={96} />
              <h1>{t("Drop a song to start practising")}</h1>
              <p>
                {t(
                  "Drag an audio file onto this window, or choose one. Prisjam splits it into drums, bass, vocals, guitar, piano and the rest, so you can mute your own part and play along.",
                )}
              </p>
              <div className="empty-actions">
                <button className="primary big" onClick={addSongs}>
                  {t("Choose a song")}
                </button>
                <span className="hint">
                  {tn("or press {key}", { key: <kbd>{keyNames("⌘O")}</kbd> })}
                </span>
              </div>
            </div>
          </div>
        ) : (
          <>
            <section className="head">
              <div className="head-text">
                <div className="title-row">
                  {page !== null && (
                    // the score is a place gone into from the stems: the way back, before the title
                    <button className="quiet back-to-stems" onClick={() => setPage(null)} title={t("Back to the stems (T)")}>
                      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
                        <path d="M8.5 2.5 4 7l4.5 4.5" />
                      </svg>
                      {t("Stems")}
                    </button>
                  )}
                  <h1>{track.title}</h1>
                  {songAnalysis ? (
                    <SongFacts a={songAnalysis} semitones={practice.semitones} speed={practice.speed} />
                  ) : analyzing === track.id ? (
                    <p className="facts pending">{t("Finding the key and tempo…")}</p>
                  ) : null}
                </div>
                {running ? (
                  <p className="sub">
                    <SepStatus key={track.id} p={running} />
                  </p>
                ) : !track.stems.length ? (
                  <p className="sub">{t("Not split yet. You are hearing the full mix.")}</p>
                ) : null}
              </div>
              <div className="actions">
                {running && <button onClick={() => api.cancelSeparate(track.id)}>{t("Stop")}</button>}
                {page === null && (
                  <button className="open-score" disabled={!ready} onClick={() => togglePage()} title={t("Read the song as a score (T)")}>
                    <svg width="15" height="15" viewBox="0 0 15 15" aria-hidden="true">
                      <path d="M1.5 3.5h12M1.5 6h12M1.5 8.5h12M1.5 11h12" />
                      <circle cx="5" cy="8.5" r="1.6" />
                      <path d="M6.6 8.5V2.6" />
                    </svg>
                    {t("Read the score")}
                  </button>
                )}
                <div className="menu-anchor">
                  <button
                    className="quiet icon menu-button"
                    aria-label={t("More actions")}
                    aria-expanded={showMenu}
                    onClick={() => setShowMenu((m) => !m)}
                  >
                    <MoreIcon />
                  </button>
                  {showMenu && (
                    <Popover onClose={() => setShowMenu(false)} anchor=".menu-button" className="menu">
                      {track.stems.length > 0 && !running && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            separate(track.id);
                          }}
                        >
                          <SplitIcon />
                          {t("Split again")}
                        </button>
                      )}
                      {track.stems.includes("bass") && !track.stemModel?.includes("ft_bass") && models.has("htdemucs_ft_bass") && !running && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            runJob(track.id, "bass");
                          }}
                        >
                          <SparkleIcon />
                          {t("Redo the bass with the better model")}
                        </button>
                      )}
                      {track.stems.includes("guitar") && !track.stemModel?.includes("guitar_becruily") && models.has("guitar_becruily") && !running && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            runJob(track.id, "guitar-stem");
                          }}
                        >
                          <SparkleIcon />
                          {t("Redo the guitar with the better model")}
                        </button>
                      )}
                      {track.stems.includes("guitar") && models.has("guitar_lead") && !running && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            runJob(track.id, "guitar");
                          }}
                        >
                          <SplitIcon />
                          {track.stems.includes("guitar-lead") ? t("Split guitar again") : t("Split guitar into lead and rhythm")}
                        </button>
                      )}
                      {ready && loaded?.trackId === track.id && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            setShowTabSearch(true);
                          }}
                        >
                          <SearchIcon />
                          {t("Find a tab online…")}
                        </button>
                      )}
                      {canExport && (
                        <button
                          className="quiet"
                          onClick={() => {
                            setShowMenu(false);
                            setShowExport(true);
                          }}
                        >
                          <ExportIcon />
                          {t("Export…")}
                        </button>
                      )}
                      <button
                        className="quiet danger"
                        disabled={!!running}
                        onClick={() => {
                          setShowMenu(false);
                          removeTrack();
                        }}
                      >
                        <TrashIcon />
                        {t("Remove from library")}
                      </button>
                    </Popover>
                  )}
                </div>
              </div>
            </section>

            {ready && loaded && page !== null ? (
              scoreUi.score && scoreUi.score.tracks.length > 0 ? (
                <>
                  <Ribbon
                    items={practice.sections.map((s, i) => {
                      const [start, end] = sectionRange(practice.sections, i, dur);
                      return { label: s.label, start, end };
                    })}
                    duration={dur}
                    position={position}
                    loop={practice.loop}
                    onPick={(it) => {
                      const l = practice.loop;
                      if (l?.on && Math.abs(l.start - it.start) < 0.05 && Math.abs(l.end - it.end) < 0.05) setLoop({ ...l, on: false });
                      else setLoop({ start: it.start, end: it.end, on: true });
                    }}
                  />
                  <ScorePage
                    score={scoreUi.score}
                    track={page}
                    onTrack={setPage}
                    position={position}
                    onPosition={onPosition}
                    now={now}
                    playing={status.playing}
                    sel={scoreUi.sel}
                    onSelect={(s) => {
                      // a drum part can't be edited: clicking it only moves the playhead
                      if (s.track < (scoreUi.score?.tracks.length ?? 0)) scoreUi.select(s);
                      const times = scoreUi.score?.bars[s.bar]?.times;
                      const mb = scoreUi.score?.bars[s.bar];
                      if (times && mb && times.length === mb.num + 1) {
                        const beat = s.tick / (3840 / mb.den);
                        const k = Math.min(times.length - 2, Math.floor(beat));
                        seek(times[k] + (beat - k) * (times[k + 1] - times[k]));
                      }
                    }}
                    onPrint={() => api.printPage().catch((e) => setError(errorText(e)))}
                    colorOf={(i) => `var(--s-${partStem(i) ?? "guitar"})`}
                    partNote={(i) => {
                      const stem = partStem(i);
                      return stem ? t("Heard from the {stem} stem", { stem: stemInfo(stem).label }) : t("Not matched to a stem");
                    }}
                    partControls={(i) => {
                      const stem = partStem(i);
                      const k = stem ? loaded.stems.indexOf(stem) : -1;
                      if (k < 0) return null;
                      const c = controls[k] ?? DEFAULT_CONTROL;
                      return (
                        <>
                          <button className={`ms${c.mute ? " on mute" : ""}`} aria-pressed={c.mute} onClick={() => setControl(k, { ...c, mute: !c.mute })} title={t("Mute")}>
                            M
                          </button>
                          <button className={`ms${c.solo ? " on" : ""}`} aria-pressed={c.solo} onClick={() => setControl(k, { ...c, solo: !c.solo })} title={t("Solo")}>
                            S
                          </button>
                        </>
                      );
                    }}
                  />
                </>
              ) : (
                <div className="score-empty">
                  <h2>{t("No tablature for this song yet")}</h2>
                  <p>{t("Find a tab on gprotab.net and it is lined up with the recording, or let Prisjam work out the guitar and bass notes and write the tab itself.")}</p>
                  <div className="score-empty-actions">
                    <button className="primary" onClick={() => setShowTabSearch(true)}>
                      <SearchIcon /> {t("Find a tab")}
                    </button>
                    <button onClick={() => setMode("tabs")}>{t("Open the tab library")}</button>
                    {track.stems.some(hasTab) && (
                      <button className="quiet" onClick={() => setPage(null)}>
                        {t("Show the notes in the stems")}
                      </button>
                    )}
                  </div>
                </div>
              )
            ) : ready && loaded ? (
              <Lanes
                loaded={loaded}
                analysis={songAnalysis}
                controls={controls}
                position={position}
                onPosition={onPosition}
                now={now}
                view={view}
                onView={changeView}
                onControl={setControl}
                onSeek={seek}
                loop={practice.loop}
                onLoop={setLoop}
                sections={practice.sections}
                onSections={handleSections}
                onAddSection={addSection}
                onFindSections={songAnalysis ? findSectionsAgain : null}
                findingSections={findingSections === loaded.trackId}
                chords={chordsProp}
                score={scoreUi}
                notes={notesProp}
              />
            ) : (
              <LoadingLanes stems={track.stems.length ? track.stems : ["mix"]} />
            )}

            <div className="overview-row" hidden={page !== null}>
              <div className="overview-corner">
                <div className="zoom" role="group" aria-label={t("Zoom")}>
                  <button
                    className="quiet icon"
                    onClick={() => (zoomed && view.span * 2 >= dur ? showWhole() : zoom(2))}
                    disabled={!ready || !zoomed}
                    title={t("Zoom out (−). F shows the whole song.")}
                    aria-label={t("Zoom out")}
                  >
                    <MinusIcon />
                  </button>
                  <button className="quiet icon" onClick={() => zoom(0.5)} disabled={!ready || atMaxZoom} title={t("Zoom in (+)")} aria-label={t("Zoom in")}>
                    <PlusIcon />
                  </button>
                </div>
              </div>
              {ready && loaded ? (
                <Overview
                  loaded={loaded}
                  position={position}
                  onPosition={onPosition}
                  now={now}
                  view={view}
                  onSeek={seek}
                  onView={changeView}
                  loop={practice.loop}
                  sections={practice.sections}
                />
              ) : (
                <div className="overview" />
              )}
            </div>

            {!track.stems.length && (
              <StemsToCome
                progress={running?.job === "stems" ? running : undefined}
                onSplit={() => separate(track.id)}
                needsModel={!models.has("htdemucs_6s")}
              />
            )}

            <footer className="transport">
              <div className="transport-left">
                <button
                  className="play"
                  onClick={togglePlay}
                  aria-label={status.playing ? t("Pause") : t("Play")}
                  title={status.playing ? t("Pause (Space)") : t("Play (Space)")}
                  disabled={!ready}
                >
                  {status.playing ? <PauseIcon /> : <PlayIcon />}
                </button>
                <Clock position={position} duration={dur} analysis={songAnalysis} sectionName={currentSection} />
              </div>
              <PracticeBar
                practice={practice}
                onChange={setPractice}
                analysis={songAnalysis}
                passes={status.passes}
                onToggleLoop={toggleLoop}
                onNudgeLoop={nudgeLoop}
                onClearLoop={() => setLoop(null)}
                onLoopHere={loopHere}
              />
              <button className="quiet icon help" onClick={() => setShowKeys(true)} title={t("Keyboard shortcuts (?)")} aria-label={t("Keyboard shortcuts")}>
                ?
              </button>
            </footer>
            {status.counting > 0 && (
              <div className="count-in" role="status" aria-live="assertive" key={status.counting}>
                {status.counting}
              </div>
            )}
          </>
        )}

        {toast && (
          <div className="toast" role="status">
            {toast}
          </div>
        )}
      </main>

      <Notices />
      {showKeys && <ShortcutSheet onClose={() => setShowKeys(false)} />}
      {showExport && track && loaded && loaded.trackId === track.id && (
        <ExportSheet
          id={track.id}
          title={track.title}
          stems={loaded.stems}
          controls={controls}
          notes={{ stems: Object.keys(songNotes?.n?.stems ?? {}), status: notesStatus }}
          marks={gp5Marks}
          onOpenModels={() => {
            setShowExport(false);
            openSettings("models");
          }}
          onClose={() => setShowExport(false)}
          onTuningChange={() => setTuningRev((r) => r + 1)}
          ownTuning={!!scoreUi.view?.edited}
          onDone={setToast}
          onError={setError}
        />
      )}
      {showTabSearch && track && loaded && loaded.trackId === track.id && (
        <TabSearch
          id={track.id}
          title={track.title}
          blocked={
            !track.stems.some(hasTab)
              ? t("Split the song first, then show the notes of its guitar or bass: they're needed to line the tab up with the recording.")
              : !Object.keys(songNotes?.n?.stems ?? {}).some(hasTab)
                ? t("Show the notes of a guitar or bass stem first (♪ on its lane): they're needed to line the tab up with the recording.")
                : null
          }
          onImported={(r) => {
            scoreUi.adopt(track.id, r.view);
            showTabsOf(r.view.score.tracks.flatMap((x) => (x.stem && loaded.stems.includes(x.stem) ? [x.stem] : [])));
          }}
          onClose={() => setShowTabSearch(false)}
        />
      )}
      {showSettings && (
        <SettingsSheet
          settings={settings}
          onChange={setSettings}
          midi={midi}
          models={models}
          sounds={sounds}
          initialTab={settingsTab}
          onError={setError}
          onClose={() => setShowSettings(false)}
        />
      )}

      {dragging && (
        <div className="drop">
          <div className="drop-card">
            <StemBars />
            <p>{t("Drop to add to your library")}</p>
          </div>
        </div>
      )}
    </div>
  );
}

// ---------- key, tempo, meter ----------

/** Below this margin the runner-up key is about as likely: show both. */
const TOSS_UP = 0.03;

function SongFacts({ a, semitones, speed }: { a: Analysis; semitones: number; speed: number }) {
  const k = a.key;
  const runnerUp = k?.candidates[1];
  const tossUp = !!k && !!runnerUp && k.margin < TOSS_UP;
  const keyTitle = k
    ? [
        k.source === "stems" ? t("Read from the song without drums.") : t("Read from the full mix; splitting into stems makes it more reliable."),
        t("Next most likely: {keys}.", {
          keys: k.candidates
            .slice(1, 3)
            .map((c) => prettyKey(keyName(c.tonic, c.minor)))
            .join(t(", ")),
        }),
        Math.abs(k.tuningCents) >= 10
          ? t(k.tuningCents < 0 ? "The recording is tuned {n} cents flat of A440." : "The recording is tuned {n} cents sharp of A440.", {
              n: Math.abs(Math.round(k.tuningCents)),
            })
          : "",
      ]
        .filter(Boolean)
        .join(" ")
    : "";
  return (
    <p className="facts">
      {k && (
        <span className="fact" title={keyTitle}>
          <b>{prettyKey(k.name)}</b>
          {tossUp && <span className="or">{t(" or {key}", { key: prettyKey(keyName(runnerUp.tonic, runnerUp.minor)) })}</span>}
        </span>
      )}
      {k && semitones !== 0 && (
        <span className="fact practising" title={t(semitones > 0 ? "Transposed up {n} semitones" : "Transposed down {n} semitones", { n: Math.abs(semitones) })}>
          {t("now")} <b>{prettyKey(keyName((k.tonic + semitones + 120) % 12, k.minor))}</b>
        </span>
      )}
      {a.bpm !== null && (
        <span className="fact" title={t("{bpm} beats per minute (median of {n} beats)", { bpm: a.bpm.toFixed(1), n: a.beats.length })}>
          <b>{Math.round(a.bpm)}</b> BPM
        </span>
      )}
      {a.bpm !== null && speed !== 1 && (
        <span className="fact practising" title={t("Playing at {pct}% speed", { pct: Math.round(speed * 100) })}>
          {t("now")} <b>{Math.round(a.bpm * speed)}</b> BPM
        </span>
      )}
      {a.beatsPerBar !== null && (
        <span className="fact" title={t("{n} beats in most bars", { n: a.beatsPerBar })}>
          <b>{a.beatsPerBar}/4</b>
        </span>
      )}
    </p>
  );
}

// ---------- separation progress ----------

function phaseShort(p: Progress): string {
  switch (p.phase) {
    case "queued":
      return t("Waiting");
    case "loading-model":
      return t("Starting");
    case "separating": {
      const what = t({ stems: "Splitting", guitar: "Guitar", bass: "Bass", "guitar-stem": "Guitar" }[p.job]);
      return p.total ? `${what} ${Math.round((p.done / p.total) * 100)}%` : what;
    }
    case "writing":
      return t("Saving");
  }
}

function MiniBar({ p }: { p: Progress }) {
  const determinate = (p.phase === "separating" && p.total > 0) || p.phase === "writing";
  const frac = p.phase === "writing" ? 1 : p.total ? p.done / p.total : 0;
  return (
    <span className={`mini-bar${determinate ? "" : " indeterminate"}`} aria-hidden="true">
      <span style={determinate ? { transform: `scaleX(${frac})` } : undefined} />
    </span>
  );
}

/** Progress in words, with an estimate once a few sections have gone through. */
function SepStatus({ p }: { p: Progress }) {
  const first = useRef<{ at: number; done: number } | null>(null);
  if (p.phase === "separating" && !first.current) first.current = { at: performance.now(), done: p.done };
  let text: string;
  switch (p.phase) {
    case "queued":
      text = t("Waiting for the song before it to finish.");
      break;
    case "loading-model":
      text =
        p.job !== "stems"
          ? t(
              p.job === "bass"
                ? "Getting the bass model ready. The very first time on this computer takes a while."
                : "Getting the guitar model ready. The very first time on this computer takes a while.",
            )
          : t("Getting the separation model ready. The very first time on this computer takes about half a minute.");
      break;
    case "writing":
      text = t("Saving stems.");
      break;
    case "separating": {
      const f = first.current!;
      const done = p.done - f.done;
      const pct = p.total ? Math.round((p.done / p.total) * 100) : 0;
      const left = done >= 2 && p.total ? Math.ceil((((performance.now() - f.at) / done) * (p.total - p.done)) / 1000) : null;
      const what = t({
        stems: "Splitting into stems",
        guitar: "Splitting the guitar into lead and rhythm",
        bass: "Redoing the bass with the better model",
        "guitar-stem": "Redoing the guitar with the better model",
      }[p.job]);
      text =
        left === null
          ? t("{what}: {pct}%.", { what, pct })
          : left >= 90
            ? t("{what}: {pct}%, about {n} min left.", { what, pct, n: Math.round(left / 60) })
            : t("{what}: {pct}%, about {n} s left.", { what, pct, n: left });
    }
  }
  return (
    <span className="sep-status" role="status">
      <MiniBar p={p} />
      {text}
    </span>
  );
}

// ---------- loading placeholder ----------

/** Under a song that isn't split yet: the lanes it will get, filling in as it splits. */
function StemsToCome({ progress, onSplit, needsModel }: { progress?: Progress; onSplit: () => void; needsModel: boolean }) {
  const pct =
    progress?.phase === "separating" && progress.total ? (progress.done / progress.total) * 100 : progress?.phase === "writing" ? 100 : 0;
  const waiting = !!progress && progress.phase !== "separating" && progress.phase !== "writing";
  return (
    <section className={`to-come${progress ? " busy" : ""}`} aria-label={t("Stems after splitting")}>
      <div className="to-come-lanes" style={{ ["--pct" as string]: `${pct}%` }}>
        {["drums", "bass", "vocals", "guitar", "piano", "other"].map((s, i) => (
          <div className={`ghost${waiting ? " waiting" : ""}`} key={s} style={{ ["--stem" as string]: stemInfo(s).color, ["--i" as string]: i }}>
            <span className="stem-name">{stemInfo(s).label}</span>
            <span className="ghost-wave">
              <span className="ghost-fill" />
            </span>
          </div>
        ))}
      </div>
      {!progress && (
        <div className="to-come-cta">
          <p>{needsModel ? t("Download the stem splitter above, then split the song to mute or solo each part.") : t("Split the song to mute or solo each part.")}</p>
          <button className="primary" onClick={onSplit} disabled={needsModel}>
            <SplitIcon />
            {t("Split into stems")}
          </button>
        </div>
      )}
    </section>
  );
}

function LoadingLanes({ stems }: { stems: string[] }) {
  return (
    <div className="timeline loading" aria-busy="true" aria-label={t("Loading audio")}>
      <div className="ruler-row">
        <div className="ruler-corner" />
        <div className="ruler" />
      </div>
      <div className="lanes">
        {stems.map((s) => (
          <div className="lane" key={s} style={{ ["--stem" as string]: stemInfo(s).color }}>
            <div className="strip">
              <span className="stem-name">{stemInfo(s).label}</span>
            </div>
            <div className="wave-cell">
              <div className="wave-placeholder" />
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

// ---------- clock ----------

function Clock({ position, duration, analysis, sectionName }: { position: number; duration: number; analysis: Analysis | null; sectionName: string | null }) {
  const bb = barBeat(analysis, position);
  return (
    <div className="clock" aria-label={t("Position")}>
      <span className="clock-time">
        <strong>{formatTime(position)}</strong> / {formatTime(duration)}
      </span>
      <span className="clock-where">
        {bb ? (
          <>
            {tn("Bar {bar}, beat {beat}", { bar: <b>{bb[0]}</b>, beat: <b>{bb[1]}</b> })}
          </>
        ) : analysis ? (
          t("Pickup")
        ) : (
          "\u00a0"
        )}
        {sectionName && <span className="clock-section">{sectionName}</span>}
      </span>
    </div>
  );
}

// ---------- shortcuts ----------

/** English; translated when shown. */
const SHORTCUTS: [string, [string, string][]][] = [
  [
    "Playing",
    [
      ["Space", "Play or pause"],
      ["⇧Space", "Play from the beginning"],
      ["Enter", "Back to the start of the loop or section"],
      ["← →", "Back or forward 5 seconds (with Shift, 1 second)"],
      ["Home", "Back to the start of the song"],
    ],
  ],
  [
    "Practising",
    [
      ["L  F9", "Loop on or off"],
      ["I  O", "Loop starts here, loop ends here"],
      ["M", "Mark a section at the playhead"],
      ["[  ]", "Previous or next section"],
      [",  .", "Slower or faster by 5%"],
      ["↑ ↓", "Pitch up or down a semitone"],
      ["C", "Count-in on or off"],
    ],
  ],
  [
    "Stems and view",
    [
      ["1 – 9", "Solo a stem (with Shift, mute it)"],
      ["0", "Clear all solos"],
      ["+  −", "Zoom in or out"],
      ["F", "Show the whole song"],
      ["T", "Tablature as a page, or back to the stems"],
      ["⌘O", "Add songs"],
      ["⌘E", "Export audio, tablature or MIDI"],
    ],
  ],
  [
    "Editing tablature (click a note first)",
    [
      ["0 – 9", "Fret (two digits quickly for 10 and up)"],
      ["← →", "Previous or next note (with Shift, a sixteenth)"],
      ["↑ ↓", "String above or below (with Alt, move the note there)"],
      ["+  −", "Longer or shorter note value"],
      [".  /", "Dotted, triplet"],
      ["H P X B V S", "Hammer-on, palm mute, dead note, bend, vibrato, slide"],
      ["I O L R", "Let ring, ghost note, tie, rest"],
      ["⌫", "Remove the note"],
      ["⌘Z", "Undo (with Shift, redo)"],
    ],
  ],
];

function ShortcutSheet({ onClose }: { onClose: () => void }) {
  return (
    <Sheet label={t("Keyboard shortcuts")} onClose={onClose} wide>
      <header className="sheet-head">
        <h2>{t("Keyboard shortcuts")}</h2>
        <button className="quiet icon close" onClick={onClose} aria-label={t("Close")} title={t("Close (Esc)")}>
          <CloseIcon />
        </button>
      </header>
      <div className="shortcut-groups">
        {SHORTCUTS.map(([group, rows]) => (
          <section key={group}>
            <h3>{t(group)}</h3>
            <dl>
              {rows.map(([k, v]) => (
                <div key={k}>
                  <dt>
                    <kbd>{t(k)}</kbd>
                  </dt>
                  <dd>{t(v)}</dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
      <p className="note">
        {t(
          "Drag across the ruler to loop a passage; loop edges and section marks snap to the beat unless you hold Alt. Pinch, or hold ⌘ and scroll, over the waves to zoom. A foot pedal can be set up in Settings.",
        )}
      </p>
    </Sheet>
  );
}

/** True while the window is too narrow to keep the song list open beside the page. */
function useNarrow(): boolean {
  const q = "(max-width: 1199px)";
  const [narrow, setNarrow] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const m = window.matchMedia(q);
    const on = () => setNarrow(m.matches);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, []);
  return narrow;
}
