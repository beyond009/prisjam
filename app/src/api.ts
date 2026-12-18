// Typed wrappers over the Tauri commands in src-tauri/src/lib.rs.
import { invoke } from "@tauri-apps/api/core";
import type { ChordSpan, SongChords } from "./chordSymbols";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { t } from "./i18n";
import type { Edit, Score, ScoreSource, ScoreView } from "./score";

export type Track = {
  id: string;
  title: string;
  sourcePath: string;
  duration: number;
  addedAt: number;
  stems: string[];
  stemModel: string | null;
};

/** A transcribed note: seconds, MIDI number, mean activation 0..1. */
export type Note = { start: number; end: number; pitch: number; amplitude: number };
/** Notes per stem (guitar, bass, piano), from Basic Pitch. */
export type SongNotes = { model: string; stems: Record<string, { stamp: string; notes: Note[] }> };
/** A name at a time in the song: a section or a chord. */
export type Mark = { t: number; name: string };

/** How the band tuned: semitones down from standard, the lowest string a whole step lower still. */
export type Tuned = { down: number; drop: boolean };
/** The song's tuning as found from its notes, and as the user chose it (that wins). */
export type SongTuning = { detected: Tuned; chosen: Tuned | null };

/** peaks: per stem, `peakRate` values per second of audio, 0..255 on one scale across stems. */
/** Where models are downloaded from (Settings → Models). */
export type ModelSource = { kind: "auto" | "huggingface" | "mirror" } | { kind: "custom"; url: string };

export type Loaded = { trackId: string; stems: string[]; duration: number; peaks: number[][]; peakRate: number };
export type StemPref = { gain: number; mute: boolean; solo: boolean };
/** Saved per song: mixer settings by stem name, and where playback stopped. */
export type Prefs = { stems: Record<string, StemPref>; position: number; practice?: unknown };
export type Status = {
  position: number;
  duration: number;
  playing: boolean;
  /** count-in beats still to come (0: not counting in) */
  counting: number;
  /** times round the loop since it was set or playback was moved */
  passes: number;
};
export type MidiInput = { kind: "note" | "cc"; channel: number; number: number; value: number; port: string };
export type Progress = {
  id: string;
  /** "stems": the main split; "guitar": lead / rhythm from the guitar stem */
  job: "stems" | "guitar" | "bass" | "guitar-stem";
  phase: "queued" | "loading-model" | "separating" | "writing";
  done: number;
  total: number;
};
export type Device = "auto" | "cpu";
/** Where models actually run (infer::Device). */
export type RunDevice = "auto" | "cpu" | "coreml-gpu" | "coreml-ane" | "direct-ml" | "cuda";
/** The GPU, and the CUDA pack for NVIDIA cards on Windows (app/src-tauri/src/gpu_pack.rs). */
export type GpuStatus = {
  /** Windows with an NVIDIA driver: the CUDA pack can be offered */
  nvidia: boolean;
  pack: "missing" | "installed" | "outdated" | "removing";
  /** download size in bytes */
  size: number;
  /** where "auto" runs models now */
  autoDevice: RunDevice;
  /** accelerators that failed since Prisjam started: auto skips them until it restarts */
  failed: RunDevice[];
  downloading: boolean;
};
/** The CUDA pack's id in model-progress events and for cancelModel. */
export const CUDA_PACK = "cuda-pack";
export type ModelFile = { name: string; size: number; sha256: string };
/** A model the app can use (app/src-tauri/models.json) and whether it is installed. */
export type ModelStatus = {
  id: string;
  title: string;
  purpose: string;
  author: string;
  source: string;
  license: string;
  licenseUrl: string | null;
  /** its licence lets us offer it for download */
  shareable: boolean;
  /** not shareable, but the app fetches the weights from the author's own page */
  upstream: { url: string; size: number; sha256: string } | null;
  required: boolean;
  files: ModelFile[];
  installed: boolean;
  canDownload: boolean;
  size: number;
};
export type ModelProgress = { id: string; done: number; total: number };

export type TabHit = { artist: string; song: string; path: string };
export type TabDetails = { fileType: string; size: string; downloads: string; rating: string };
export type TabImported = { view: ScoreView; tracks: number; matched: number; cost: number };
export type TabArtist = { name: string; path: string; /** The artist's picture on the site, when it has one. */ image?: string };
/** How a part of a tab is played: the plucked-string synth, or a sound of a sound set. */
export type Voice =
  | { kind: "pluck" }
  | { kind: "font"; pack: string; bank: number; preset: number }
  /** A modelled instrument (strings, pickups, amp, cabinet); `tone` is the preset with its knobs moved. */
  | { kind: "model"; preset: string; tone?: ToneModel }
  /** A modelled instrument through a rig; `rig` is the preset as the player changed it. */
  | { kind: "rig"; preset: string; rig?: Rig };

/** A pedal on the board (crates/score rig.rs `Pedal`): on or bypassed, its kind and its knobs. */
export type Pedal = { on: boolean; type: EffectType } & Record<string, unknown>;
export type EffectType =
  | "compressor"
  | "gate"
  | "boost"
  | "overdrive"
  | "distortion"
  | "fuzz"
  | "wah"
  | "eq"
  | "chorus"
  | "flanger"
  | "phaser"
  | "tremolo"
  | "delay"
  | "reverb";
export type Division = "quarter" | "dottedEighth" | "eighth" | "eighthTriplet" | "sixteenth";
export type AmpVoicing = "clean" | "crunch" | "highGain" | "bass";
export type RigAmp =
  | { type: "builtin"; voicing: AmpVoicing; gain: number; bass: number; mid: number; treble: number; presence: number; master: number }
  | { type: "external"; id: string; input: number }
  | { type: "none" };
export type RigCab = { type: "builtin"; cabinet: ToneModel["cabinet"]; mic: number } | { type: "ir"; id: string } | { type: "none" };
/** Where a tone picked on TONE3000 came from (tones.rs `Origin`). */
export type ToneOrigin = {
  toneId: number;
  modelId: number;
  title: string;
  creator: string;
  creatorUrl: string | null;
  license: string | null;
  url: string | null;
  modelUrl: string;
  size: string | null;
  image: string | null;
};
/** An amp capture (.nam) or a cabinet impulse response a rig can borrow (tones.rs `Tone`). */
export type Tone = {
  id: string;
  kind: "amp" | "ir";
  name: string;
  /** None until a TONE3000 tone is downloaded. */
  file: string | null;
  gear: string | null;
  includesCab: boolean | null;
  from: ToneOrigin | null;
  added: number;
  /** Comes with Prisjam: always there, can't be removed. */
  builtin: boolean;
};
export type Tone3000Status = { hasKey: boolean; ownKey: boolean; signedIn: boolean; picking: boolean };
/** A guitar's rig (crates/score rig.rs `Rig`). */
export type Rig = {
  guitar: { instrument: ToneModel["instrument"]; pickup: ToneModel["pickup"]; attack: number };
  before: Pedal[];
  amp: RigAmp;
  cab: RigCab;
  after: Pedal[];
  room: number;
  double: "auto" | "on" | "off";
};
/** A modelled instrument's settings (crates/score model.rs `Model`). */
export type ToneModel = {
  instrument: "electric" | "bass";
  pickup: "neck" | "middle" | "bridge";
  attack: number;
  drive: number;
  bass: number;
  mid: number;
  treble: number;
  cabinet: "combo1x12" | "closed4x12" | "bass4x10";
  mic: number;
  room: number;
};
export type SoundPreset = { bank: number; preset: number; name: string };
export type SoundPack = { id: string; builtin: boolean; presets: SoundPreset[] };
export type SoundGroup = "drums" | "guitar" | "bass";
export type SoundEntry = {
  group: SoundGroup;
  bank: number;
  preset: number;
  name: string;
  /** Download size (0 when built in). */
  bytes: number;
  builtin: boolean;
  installed: boolean;
  /** Where it plays from, once it can. */
  pack: string | null;
};
export type SoundCatalog = { sounds: SoundEntry[]; online: boolean };
export type SoundProgress = { bank: number; preset: number; done: number; total: number };
export type TabHome = { popular: TabHit[]; recent: TabHit[] };
export type TabFound = { tabs: TabHit[]; artists: TabArtist[] };
/** A tab in the user's own collection. */
export type LocalTab = {
  id: string;
  file: string;
  title: string;
  artist: string;
  kind: string;
  tracks: string[];
  bars: number;
  addedAt: number;
  source?: ScoreSource;
  sitePath?: string;
  /** The user changed it (kept beside the file). */
  edited?: boolean;
};

export type KeyScore = { tonic: number; minor: boolean; score: number };
export type SongKey = {
  tonic: number;
  minor: boolean;
  /** "F# minor", "Bb major" (ASCII accidentals; see prettyKey) */
  name: string;
  /** score margin over the runner-up; near 0 means it is a toss-up */
  margin: number;
  candidates: KeyScore[];
  tuningCents: number;
  source: "stems" | "mix";
};
/** Beats and downbeats in seconds; downbeats are a subset of beats. */
export type Analysis = {
  version: number;
  beats: number[];
  downbeats: number[];
  bpm: number | null;
  beatsPerBar: number | null;
  key: SongKey | null;
  beatModel: string;
};

export const api = {
  list: () => invoke<Track[]>("library_list"),
  importFile: (path: string) => invoke<Track>("library_import", { path }),
  remove: (id: string) => invoke<void>("library_delete", { id }),
  separate: (id: string, device: Device) => invoke<Track>("separate_track", { id, device }),
  splitGuitar: (id: string, device: Device) => invoke<Track>("split_guitar", { id, device }),
  improveStem: (id: string, stem: "bass" | "guitar", device: Device) => invoke<Track>("improve_stem", { id, stem, device }),
  cancelSeparate: (id: string) => invoke<void>("separate_cancel", { id }),
  load: (id: string) => invoke<Loaded>("player_load", { id }),
  play: () => invoke<void>("player_play"),
  pause: () => invoke<void>("player_pause"),
  seek: (seconds: number) => invoke<void>("player_seek", { seconds }),
  setStem: (index: number, gain: number, mute: boolean, solo: boolean) =>
    invoke<void>("player_set_stem", { index, gain, mute, solo }),
  status: () => invoke<Status>("player_status"),
  tempoPitch: (speed: number, semitones: number) => invoke<void>("player_tempo_pitch", { speed, semitones }),
  setLoop: (start: number | null, end: number | null) => invoke<void>("player_loop", { start, end }),
  countIn: (bpm: number | null, beats: number) => invoke<void>("player_count_in", { bpm, beats }),
  onMidi: (cb: (m: MidiInput) => void): Promise<UnlistenFn> => listen<MidiInput>("midi-input", (e) => cb(e.payload)),
  analysis: (id: string) => invoke<Analysis | null>("analysis_get", { id }),
  analyze: (id: string) => invoke<Analysis>("analyze_track", { id }),
  chords: (id: string) => invoke<SongChords | null>("chords_get", { id }),
  analyzeChords: (id: string) => invoke<SongChords>("analyze_chords", { id }),
  /** Parts from repetition; `label`s count from 0 by first appearance. Needs the beats. */
  findSections: (id: string) => invoke<{ start: number; end: number; label: number }[]>("find_sections", { id }),
  saveChords: (id: string, spans: ChordSpan[]) => invoke<void>("chords_set", { id, spans }),
  /** Saved notes, transcribing any stem that is new or was split again (about 1 s per stem). */
  analyzeNotes: (id: string) => invoke<SongNotes>("analyze_notes", { id }),
  exportMidi: (id: string, stem: string, path: string) => invoke<void>("notes_export_midi", { id, stem, path }),
  /** The song's score: as the user edited it, or made from the notes (sections and chords as shown). */
  scoreGet: (id: string, sections: Mark[], chords: Mark[]) => invoke<ScoreView>("score_get", { id, sections, chords }),
  scoreEdit: (id: string, edit: Edit) => invoke<ScoreView>("score_edit", { id, edit }),
  scoreUndo: (id: string) => invoke<ScoreView>("score_undo", { id }),
  scoreRedo: (id: string) => invoke<ScoreView>("score_redo", { id }),
  scoreReset: (id: string, sections: Mark[], chords: Mark[]) => invoke<ScoreView>("score_reset", { id, sections, chords }),
  /** Plays these stems' tracks with the synth into the player; their indices there (muted). */
  /** Tabs on gprotab.net for a song name (or "artist - song"). */
  tabsiteSearch: (query: string) => invoke<TabHit[]>("tabsite_search", { query }),
  tabsiteDetails: (path: string) => invoke<TabDetails>("tabsite_details", { path }),
  /** Downloads a tab and makes it the song's score, laid onto the recording. */
  tabsiteImport: (id: string, hit: TabHit) => invoke<TabImported>("tabsite_import", { id, hit }),
  /** The system print dialog for the window (printing or saving the score page as a PDF). */
  printPage: () => invoke<void>("print_page"),
  openRelease: (url: string) => invoke<void>("open_release", { url }),
  /** A new GitHub issue in the browser, the template and environment filled in (and the error, if one). */
  reportBug: (error: string | null, zh: boolean, device: Device) => invoke<void>("report_bug", { error, zh, device }),
  tabsiteFind: (query: string) => invoke<TabFound>("tabsite_find", { query }),
  tabsiteHome: () => invoke<TabHome>("tabsite_home"),
  tabsiteArtist: (path: string) => invoke<TabHit[]>("tabsite_artist", { path }),
  /** Every artist under a letter of the site's index (a .. z, or 09). */
  tabsiteLetter: (letter: string) => invoke<TabArtist[]>("tabsite_letter", { letter }),
  tablibList: () => invoke<LocalTab[]>("tablib_list"),
  tablibDownload: (hit: TabHit) => invoke<LocalTab>("tablib_download", { hit }),
  tablibAddFiles: (paths: string[]) => invoke<{ added: LocalTab[]; failed: string[] }>("tablib_add_files", { paths }),
  tablibRemove: (id: string) => invoke<void>("tablib_remove", { id }),
  /** A tab of the user's own to edit: as they changed it, else as its file has it. */
  tabeditGet: (id: string) => invoke<ScoreView>("tabedit_get", { id }),
  tabeditEdit: (id: string, edit: Edit) => invoke<ScoreView>("tabedit_edit", { id, edit }),
  tabeditUndo: (id: string) => invoke<ScoreView>("tabedit_undo", { id }),
  tabeditRedo: (id: string) => invoke<ScoreView>("tabedit_redo", { id }),
  /** Back to the file (itself undoable). */
  tabeditRevert: (id: string) => invoke<ScoreView>("tabedit_revert", { id }),
  /** A blank tab in My tabs (a Guitar Pro 5 file), in standard tuning. */
  tabeditNew: (n: { title: string; artist: string; bass: boolean; tempo: number; num: number; den: number; bars: number }) => invoke<LocalTab>("tabedit_new", n),
  tabeditSaveGp5: (id: string, path: string) => invoke<void>("tabedit_save_gp5", { id, path }),
  tablibScore: (id: string) => invoke<Score>("tablib_score", { id }),
  tablibReveal: (id: string) => invoke<void>("tablib_reveal", { id }),
  /** Lays one of the user's tabs onto a song and makes it the song's score. */
  /** Puts a tab into the player, played by the synth; the song there must be loaded again after. */
  tablibLoad: (id: string, voices?: (Voice | null)[], names?: string[]) =>
    invoke<{ tracks: string[]; voices: Voice[]; duration: number; timeline: { bar: number; times: number[] }[] }>("tablib_load", {
      id,
      voices: voices ?? null,
      // the parts the voices were chosen for: they follow their parts when parts come and go
      names: names ?? null,
    }),
  /** Plays one part (fretted tracks, then drums) with another voice, without stopping. */
  tablibVoice: (id: string, part: number, voice: Voice) => invoke<void>("tablib_voice", { id, part, voice }),
  /** The sound sets that can play tabs now: the built-in one, then those downloaded. */
  soundsList: () => invoke<SoundPack[]>("sounds_list"),
  tablibUse: (id: string, song: string) => invoke<TabImported>("tablib_use", { id, song }),
  tabsiteOpen: (url: string) => invoke<void>("tabsite_open", { url }),
  scoreHear: (id: string, stems: string[]) => invoke<{ stem: string; index: number }[]>("score_hear", { id, stems }),
  tuningGet: (id: string) => invoke<SongTuning>("tuning_get", { id }),
  /** `null`: as found. */
  tuningSet: (id: string, tuning: Tuned | null) => invoke<void>("tuning_set", { id, tuning }),
  /** Guitar and bass stems as tablature, guitars first; sections and chords as shown. */
  /** Also puts the tab in the tab library (in place of one exported from the song before): the
   * tab there, or null if it couldn't go in. */
  exportGp5: (id: string, title: string, stems: string[], path: string, sections: Mark[], chords: Mark[]) =>
    invoke<LocalTab | null>("notes_export_gp5", { id, title, stems, path, sections, chords }),
  /** Writes each file from the stems at the given gains (WAV, or FLAC by extension); returns
   * how many dB the export was turned down so nothing clips. */
  exportAudio: (id: string, files: { path: string; gains: Record<string, number> }[]) =>
    invoke<number>("export_audio", { id, files }),
  filesExisting: (paths: string[]) => invoke<string[]>("files_existing", { paths }),
  prefsGet: (id: string) => invoke<Prefs>("prefs_get", { id }),
  prefsSet: (id: string, prefs: Prefs) => invoke<void>("prefs_set", { id, prefs }),
  models: () => invoke<ModelStatus[]>("models_list"),
  downloadModel: (id: string, source: ModelSource) => invoke<ModelStatus[]>("model_download", { id, source }),
  cancelModel: (id: string) => invoke<void>("model_cancel", { id }),
  importModel: (id: string, path: string) => invoke<ModelStatus[]>("model_import", { id, path }),
  removeModel: (id: string) => invoke<ModelStatus[]>("model_remove", { id }),
  soundsRigs: () => invoke<{ id: string; rig: Rig }[]>("sounds_rigs"),
  tonesList: () => invoke<Tone[]>("tones_list"),
  tonesImport: (paths: string[]) => invoke<Tone[]>("tones_import", { paths }),
  tonesRemove: (id: string) => invoke<void>("tones_remove", { id }),
  tonesFetch: (id: string) => invoke<Tone>("tones_fetch", { id }),
  tone3000Status: () => invoke<Tone3000Status>("tone3000_status"),
  tone3000SetKey: (key: string) => invoke<void>("tone3000_set_key", { key }),
  tone3000SignOut: () => invoke<void>("tone3000_sign_out"),
  tone3000Cancel: () => invoke<void>("tone3000_cancel"),
  tone3000Open: (url: string) => invoke<void>("tone3000_open", { url }),
  tone3000Pick: (cab: boolean, locale: string) => invoke<Tone[]>("tone3000_pick", { cab, locale }),
  soundsModels: () => invoke<{ id: string; model: ToneModel }[]>("sounds_models"),
  /** Every drum kit, guitar and bass: built in, downloaded or to download. */
  soundsCatalog: (source: ModelSource) => invoke<SoundCatalog>("sounds_catalog", { source }),
  soundsDownload: (bank: number, preset: number, source: ModelSource) => invoke<void>("sounds_download", { bank, preset, source }),
  soundsCancel: (bank: number, preset: number) => invoke<void>("sounds_cancel", { bank, preset }),
  soundsRemove: (bank: number, preset: number) => invoke<void>("sounds_remove", { bank, preset }),
  /** A few seconds of a sound, as WAV bytes. */
  soundsPreview: (pack: string, bank: number, preset: number) => invoke<ArrayBuffer>("sounds_preview", { pack, bank, preset }),
  onSoundProgress: (cb: (p: SoundProgress) => void): Promise<UnlistenFn> =>
    listen<SoundProgress>("sound-progress", (e) => cb(e.payload)),
  gpuStatus: () => invoke<GpuStatus>("gpu_status"),
  gpuPackDownload: (source: ModelSource) => invoke<GpuStatus>("gpu_pack_download", { source }),
  gpuPackRemove: () => invoke<GpuStatus>("gpu_pack_remove"),
  onModelProgress: (cb: (p: ModelProgress) => void): Promise<UnlistenFn> =>
    listen<ModelProgress>("model-progress", (e) => cb(e.payload)),
  onProgress: (cb: (p: Progress) => void): Promise<UnlistenFn> =>
    listen<Progress>("separate-progress", (e) => cb(e.payload)),
};

export function formatTime(s: number): string {
  if (!Number.isFinite(s) || s < 0) s = 0;
  const m = Math.floor(s / 60);
  const sec = Math.floor(s % 60);
  return `${m}:${sec.toString().padStart(2, "0")}`;
}

/** Ruler labels: 1:05, or 1:05.5 when ticks are closer than a second. */
export function formatTick(s: number, step: number): string {
  if (step >= 1) return formatTime(s);
  const m = Math.floor(s / 60);
  const sec = (s % 60).toFixed(1).padStart(4, "0");
  return `${m}:${sec}`;
}

export function errorText(e: unknown): string {
  const s = typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
  // a reason the backend says to the person: \u0001 and {text, args}, translated here
  if (s.startsWith("\u0001")) {
    try {
      const { text, args } = JSON.parse(s.slice(1)) as { text: string; args: Record<string, string> };
      return t(text, args);
    } catch {
      return s.slice(1);
    }
  }
  return s;
}

const SHARPS = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const FLATS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];

/** Same spelling rule as analyze::key_name: the relative major's signature decides. */
export function keyName(tonic: number, minor: boolean): string {
  const majorPc = minor ? (tonic + 3) % 12 : tonic;
  const flat = [1, 3, 5, 8, 10].includes(majorPc) || (minor && majorPc === 6);
  return `${(flat ? FLATS : SHARPS)[tonic % 12]} ${minor ? "minor" : "major"}`;
}

/** "F# minor" -> "F♯ minor" (in Chinese "F♯ 小调"); for display only. */
export function prettyKey(name: string): string {
  const m = name.match(/^(\S+) (major|minor)$/);
  const pretty = (tonic: string) => tonic.replace(/^([A-G])#/, "$1♯").replace(/^([A-G])b/, "$1♭");
  return m ? t(m[2] === "minor" ? "{tonic} minor" : "{tonic} major", { tonic: pretty(m[1]) }) : pretty(name);
}
