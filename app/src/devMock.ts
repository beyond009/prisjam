// Browser-only preview: when the UI runs outside Tauri (plain `pnpm dev` in a browser), answer
// the commands with fake data so the interface can be designed without building Rust.
// Never active inside the app.
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { ScoreNote } from "./score";

const t3k = (toneId: number, title: string, creator: string, license: string) => ({ toneId, title, creator, creatorUrl: null, license, url: `https://www.tone3000.com/tones/${toneId}`, modelUrl: "", size: "standard", image: null });
const mockTones: { id: string; kind: string; name: string; file: string | null; gear: string | null; includesCab: boolean | null; from: unknown; added: number; builtin?: boolean }[] = [
  { id: "builtin/jc", kind: "amp", name: "Solid-State Clean", file: "x", gear: "amp", includesCab: false, from: null, added: 0, builtin: true },
  { id: "builtin/5153", kind: "amp", name: "Modern High Gain", file: "x", gear: "amp", includesCab: false, from: null, added: 0, builtin: true },
  { id: "builtin/mesa", kind: "ir", name: "4×12 Modern", file: "x", gear: "cab", includesCab: true, from: null, added: 0, builtin: true },
  { id: "t3k/11", kind: "amp", name: "Crunch Ch. Gain 6", file: "a.nam", gear: "amp", includesCab: false, from: { ...t3k(901, "British 800 Head", "tonehunter", "cc-by"), modelId: 11 }, added: 5 },
  { id: "t3k/12", kind: "amp", name: "Lead Ch. Gain 9", file: null, gear: "amp", includesCab: false, from: { ...t3k(901, "British 800 Head", "tonehunter", "cc-by"), modelId: 12 }, added: 4 },
  { id: "file/ab12", kind: "amp", name: "My Plexi DI", file: "b.nam", gear: null, includesCab: null, from: null, added: 3 },
  { id: "t3k/20", kind: "ir", name: "4x12 V30 SM57 Cap Edge", file: "c.wav", gear: "cab", includesCab: true, from: { ...t3k(950, "Oversized 4x12", "irlab", "t3k"), modelId: 20 }, added: 2 },
];
export function installDevMock() {
  mockWindows("main");
  const stems = ["drums", "bass", "other", "vocals", "guitar", "piano"];
  const RATE = 50;
  const peaks = (duration: number) =>
    stems.map((_, s) =>
      Array.from({ length: Math.ceil(duration * RATE) }, (_, i) => {
        const t = i / RATE;
        const beat = Math.abs(Math.sin(t * Math.PI * 2 * (s === 0 ? 2 : 0.5 + s * 0.17))) ** (s === 0 ? 8 : 1.5);
        const section = t > 12 && t < duration - 14 ? 1 : 0.25;
        const v = (0.15 + 0.85 * beat) * section * (0.5 + 0.12 * s) * (0.85 + 0.15 * Math.sin(i * 1.7));
        return Math.round(Math.min(1, v) * 255);
      }),
    );
  const tracks = [
    { id: "a", title: "Midnight Rehearsal", sourcePath: "", duration: 214, addedAt: 3, stems, stemModel: "htdemucs_6s" },
    { id: "b", title: "Blue Bossa (take 2)", sourcePath: "", duration: 187, addedAt: 2, stems: [] as string[], stemModel: null as string | null },
    { id: "c", title: "Practice loop in E", sourcePath: "", duration: 96, addedAt: 1, stems: [] as string[], stemModel: null as string | null },
  ];
  const analysis = (duration: number, bpm: number) => {
    const beats: number[] = [];
    for (let t = 0.42; t < duration; t += 60 / bpm) beats.push(Math.round(t * 50) / 50);
    return {
      version: 1,
      beats,
      downbeats: beats.filter((_, i) => i % 4 === 1), // one pickup beat
      bpm,
      beatsPerBar: 4,
      key: {
        tonic: 4,
        minor: true,
        name: "E minor",
        margin: 0.021,
        candidates: [
          { tonic: 4, minor: true, score: 0.83 },
          { tonic: 7, minor: false, score: 0.81 },
          { tonic: 11, minor: true, score: 0.62 },
        ],
        tuningCents: -14,
        source: "stems",
      },
      beatModel: "beat_this",
    };
  };
  // a bar per chord, in E minor, with the odd short passing chord as the recogniser gives them
  const chordsFor = (duration: number, bpm: number) => {
    const bar = (4 * 60) / bpm;
    const prog = ["E:min", "C:maj", "G:maj", "D:maj/3", "E:min7", "A:min7", "B:sus4(b7)", "B:7"];
    const spans = [{ start: 0, end: 0.42 + bar / 4, chord: "N" }];
    for (let t = spans[0].end, i = 0; t < duration; t += bar, i++) {
      spans.push({ start: t, end: Math.min(duration, t + bar), chord: prog[i % prog.length] });
      if (i % 5 === 3) spans.push({ start: Math.min(duration, t + bar), end: Math.min(duration, t + bar + 0.09), chord: "F#:dim" });
    }
    return { model: "chords_lvc", edited: false, spans: spans.filter((s) => s.end > s.start) };
  };
  const savedChords = new Map<string, unknown>([["a", chordsFor(214, 96)]]);
  // the tuning chosen per song; the mock "finds" half a step down
  const mockTuning = new Map<string, { down: number; drop: boolean }>();
  let playing = false;
  let position = 0;
  let current = tracks[0];

  const file = (name: string, size: number) => ({ name, size, sha256: "x" });
  const model = (id: string, title: string, mb: number, o: { shareable?: boolean; upstream?: boolean; required?: boolean; installed?: boolean; purpose: string; author: string; license: string }) => ({
    id,
    title,
    purpose: o.purpose,
    author: o.author,
    source: "https://example.org/" + id,
    license: o.license,
    licenseUrl: null,
    shareable: o.shareable ?? true,
    upstream: o.upstream ? { url: "https://huggingface.co/author/" + id, size: mb * 1e6, sha256: "x" } : null,
    required: o.required ?? false,
    files: [file(id + ".onnx", mb * 1e6), file(id + ".json", 200)],
    installed: o.installed ?? false,
    canDownload: (o.shareable ?? true) || !!o.upstream,
    size: mb * 1e6,
  });
  const models = [
    model("htdemucs_6s", "Stem splitter", 115, { required: true, purpose: "Splits a song into vocals, drums, bass, guitar, piano and everything else.", author: "Alexandre Défossez / Meta AI (Hybrid Transformer Demucs)", license: "MIT (the Demucs licence; no separate terms for the weights)" }),
    model("htdemucs_ft_bass", "Better bass", 174, { installed: true, purpose: "Redoes the bass with a model trained only on bass: less bleed from other instruments.", author: "Alexandre Défossez / Meta AI (htdemucs_ft)", license: "MIT (the Demucs licence; no separate terms for the weights)" }),
    model("guitar_becruily", "Better guitar", 51, { shareable: false, upstream: true, purpose: "Redoes the guitar with a model trained only on guitar: cleaner, fuller guitar.", author: "becruily (Mel-Band RoFormer)", license: "Free for non-commercial use (the author's comment); no licence file" }),
    model("guitar_lead", "Lead and rhythm guitar", 337, { shareable: false, upstream: true, purpose: "Splits the guitar into lead and rhythm parts.", author: "listra92 (Mel-Band RoFormer)", license: "OpenRAIL++ (as the author's Hugging Face repository states)" }),
    model("chords_lvc", "Chords", 9, { installed: true, purpose: "Works out the chords, including sevenths, suspended chords and inversions.", author: "Jiang, Chen, Li, Xia / Music X Lab (Large-Vocabulary Chord Recognition)", license: "MIT (code and the weights published in the repository)" }),
    model("basic_pitch", "Note finder", 0.23, { installed: true, purpose: "Writes out the notes of the guitar, bass and piano stems: shown as a piano roll or tablature, saved as MIDI or Guitar Pro.", author: "Bittner et al. / Spotify (Basic Pitch)", license: "Apache-2.0 (code and model)" }),
    model("adtof", "Drum finder", 1.8, { installed: true, purpose: "Writes out the drums stem: kick, snare, toms, hi-hat and cymbals, shown as hits in the drums lane, saved as MIDI or Guitar Pro.", author: "Zehren, Alunno, Bientinesi (ADTOF)", license: "CC BY-NC-SA 4.0 (non-commercial; adaptations under the same licence)" }),
    model("beat_this", "Beats and key", 88, { installed: true, purpose: "Finds the beats, bars, tempo and key, for the bar numbers, loops and count-in.", author: "Foscarin, Schlüter, Widmer / JKU Linz (Beat This!)", license: "MIT (code and published weights)" }),
  ];
  const cancelled = new Set<string>();
  // an NVIDIA card without the CUDA pack (the pack row shows on the Mac too, for checking the layout)
  const gpu = { nvidia: true, pack: "missing", size: 1_049_517_440, autoDevice: "direct-ml", failed: [] as string[], downloading: false };
  // made-up notes: a bar each of E, C, G, D, bass on the beat, guitar alternating notes and chords
  const mockNotes = (id: unknown) => {
    const tr = tracks.find((x) => x.id === id)!;
    const beat = 60 / 96;
    const roots = [40, 36, 43, 38]; // E C G D, a bar each
    const make = (fn: (bar: number, b: number, root: number) => number[], len: number) => {
      const notes: { start: number; end: number; pitch: number; amplitude: number }[] = [];
      for (let t = 0.42, i = 0; t < tr.duration - 1; t += beat, i++) {
        const bar = Math.floor(i / 4);
        for (const p of fn(bar, i % 4, roots[bar % 4]))
          notes.push({ start: t, end: t + beat * len, pitch: p, amplitude: 0.35 + 0.4 * ((i * 7) % 5) / 5 });
      }
      return { stamp: "mock", notes };
    };
    const stems: Record<string, ReturnType<typeof make>> = {};
    if (tr.stems.includes("bass")) stems.bass = make((_, b, r) => [r - 12 + (b === 3 ? 7 : 0)], 0.85);
    if (tr.stems.includes("guitar")) stems.guitar = make((_, b, r) => (b % 2 ? [r + 12, r + 19, r + 24] : [r + 7 + 12 * (b % 3)]), 0.45);
    if (tr.stems.includes("piano")) stems.piano = make((_, b, r) => (b === 0 ? [r + 24, r + 28, r + 31] : []), 3.6);
    // drums: eighth hi-hats, kick on 1 and 3, snare on 2 and 4, a crash every fourth bar
    if (tr.stems.includes("drums")) {
      const notes: { start: number; end: number; pitch: number; amplitude: number }[] = [];
      for (let t = 0.42, i = 0; t < tr.duration - 1; t += beat / 2, i++) {
        const hit = (pitch: number, amplitude: number) => notes.push({ start: t, end: t + 0.05, pitch, amplitude });
        hit(i % 32 === 0 ? 49 : 42, i % 2 ? 0.35 : 0.6);
        if (i % 8 === 0 || i % 8 === 4 || i % 16 === 13) hit(36, 0.8);
        if (i % 4 === 2) hit(38, 0.75);
      }
      stems.drums = { stamp: "mock", notes };
    }
    return { model: "basic_pitch/1", stems };
  };
  // the mock notes as a score: bars on the mock beats, notes on the nearest sixteenth (lowest
  // frets that fit), each held to the next (the real one is in Rust)
  type MockNote = { string: number; fret: number; [k: string]: unknown };
  type MockBeat = { dur: { value: number; dots?: number }; notes?: MockNote[]; stroke?: { up: boolean; value: number }; whammy?: unknown };
  const scores = new Map<string, ReturnType<typeof makeScore>>();
  const makeScore = (id: string) => {
    const an = analysis(tracks.find((t) => t.id === id)!.duration, 96);
    const down = an.downbeats;
    const bars = down.slice(0, -1).map((t0, m) => {
      const t1 = down[m + 1];
      return { num: 4, den: 4, times: [0, 1, 2, 3, 4].map((k) => t0 + ((t1 - t0) * k) / 4) };
    });
    const values: [number, { value: number; dots?: number }][] = [
      [16, { value: 1 }], [12, { value: 2, dots: 1 }], [8, { value: 2 }], [6, { value: 4, dots: 1 }],
      [4, { value: 4 }], [3, { value: 8, dots: 1 }], [2, { value: 8 }], [1, { value: 16 }],
    ];
    const fill = (n: number, notes?: MockNote[]): MockBeat[] => {
      const out: MockBeat[] = [];
      for (let left = n; left > 0; ) {
        const [len, dur] = values.find(([l]) => l <= left)!;
        out.push(out.length === 0 && notes ? { dur, notes } : { dur, notes: notes?.map((x) => ({ string: x.string, fret: x.fret, tie: true })) });
        left -= len;
      }
      return out;
    };
    const tracksOut = (["guitar", "bass"] as const).map((stem) => {
      const strings = stem === "bass" ? [43, 38, 33, 28] : [64, 59, 55, 50, 45, 40];
      const all = mockNotes(id).stems[stem]?.notes ?? [];
      const barsOut = bars.map((b) => {
        const t0 = b.times[0];
        const sixteenth = (b.times[4] - t0) / 16;
        const slots = new Map<number, MockNote[]>();
        for (const n of all) {
          const k = Math.round((n.start - t0) / sixteenth);
          if (k < 0 || k >= 16) continue;
          const at = slots.get(k) ?? [];
          const taken = new Set(at.map((x) => x.string));
          let best = -1;
          strings.forEach((open, i) => {
            const fret = n.pitch - open;
            if (fret >= 0 && fret <= 22 && !taken.has(i + 1) && (best < 0 || fret < n.pitch - strings[best - 1])) best = i + 1;
          });
          if (best > 0) at.push({ string: best, fret: n.pitch - strings[best - 1] });
          slots.set(k, at);
        }
        const starts = [...slots.keys()].sort((x, y) => x - y);
        const beats: MockBeat[] = starts.length && starts[0] > 0 ? fill(starts[0]) : [];
        starts.forEach((k, i) => beats.push(...fill((starts[i + 1] ?? 16) - k, slots.get(k)!.sort((x, y) => x.string - y.string))));
        return { beats: beats.length ? beats : fill(16) };
      });
      return { name: stem === "bass" ? "Bass" : "Guitar", instrument: stem, stem, strings, frets: 22, program: stem === "bass" ? 33 : 29, bars: barsOut };
    });
    return { title: "", artist: "", tempo: 96, bars, tracks: tracksOut };
  };
  const mockScore = (id: string) => {
    // a real score to look at: localStorage "prisjam.mockScore" holds its JSON (`prisjam score X --json`)
    const real = localStorage.getItem("prisjam.mockScore");
    if (!scores.has(id) && real) scores.set(id, JSON.parse(real));
    if (!scores.has(id)) scores.set(id, makeScore(id));
    return scores.get(id)!;
  };
  const mockTabs: Record<string, unknown>[] = [];
  const mockSounds = new Set<string>();
  mockIPC((cmd, args) => {
    const a = args as Record<string, unknown>;
    switch (cmd) {
      case "library_list":
        return tracks;
      case "player_load":
        current = tracks.find((t) => t.id === a.id) ?? tracks[0];
        return {
          trackId: current.id,
          stems: current.stems.length ? current.stems : ["mix"],
          duration: current.duration,
          peaks: current.stems.length ? peaks(current.duration) : [peaks(current.duration)[2]],
          peakRate: RATE,
        };
      case "prefs_get":
        return a.id === "a"
          ? { stems: { vocals: { gain: 1, mute: true, solo: false }, bass: { gain: 0.7, mute: false, solo: false } }, position: 42 }
          : { stems: {}, position: 0 };
      case "prefs_set":
        return;
      case "analysis_get":
        return a.id === "a" ? analysis(tracks[0].duration, 96) : null;
      case "analyze_track":
        return new Promise((ok) => setTimeout(() => ok(analysis(tracks.find((t) => t.id === a.id)!.duration, 128)), 1500));
      case "find_sections": {
        const dur = tracks.find((x) => x.id === a.id)!.duration;
        const plan = [0, 1, 0, 1, 2, 1, 1, 3];
        const step = dur / plan.length;
        return new Promise((ok) => setTimeout(() => ok(plan.map((label, i) => ({ start: i === 0 ? 0 : Math.round(i * step * 10) / 10, end: (i + 1) * step, label }))), 900));
      }
      case "chords_get":
        return savedChords.get(a.id as string) ?? null;
      case "analyze_chords":
        return new Promise((ok) =>
          setTimeout(() => {
            const t = tracks.find((x) => x.id === a.id)!;
            const c = chordsFor(t.duration, 128);
            savedChords.set(t.id, c);
            ok(c);
          }, 1200),
        );
      case "analyze_notes":
        return new Promise((ok) => setTimeout(() => ok(mockNotes(a.id)), 900));
      case "files_existing":
        return [];
      case "export_audio":
        return new Promise((ok) => setTimeout(() => ok(0), 700));
      case "notes_export_midi":
      case "notes_export_gp5":
        return null;
      case "tuning_get":
        return { detected: { down: 1, drop: false }, chosen: mockTuning.get(a.id as string) ?? null };
      case "tuning_set":
        if (a.tuning) mockTuning.set(a.id as string, a.tuning as { down: number; drop: boolean });
        else mockTuning.delete(a.id as string);
        return null;
      case "score_get":
      case "score_reset":
        return { score: mockScore(a.id as string), edited: false, canUndo: false, canRedo: false, cursor: null };
      case "tabedit_get":
      case "tabedit_undo":
      case "tabedit_redo":
      case "tabedit_revert":
        return { score: mockScore("a"), edited: cmd !== "tabedit_get", canUndo: cmd !== "tabedit_get", canRedo: false, cursor: null };
      case "tabedit_new":
        return { id: "new1", file: "new.gp5", title: (a.title as string) || "Untitled", artist: a.artist as string, kind: "gp5", tracks: ["Guitar"], bars: a.bars as number, addedAt: Date.now() / 1000 };
      case "tabedit_save_gp5":
        return null;
      case "tabedit_edit":
      case "score_edit": {
        const sc = mockScore(cmd === "tabedit_edit" ? "a" : (a.id as string));
        const e = a.edit as { op: string; at: { track: number; bar: number; beat: number; string: number }; fret?: number; effect?: string };
        const beat = sc.tracks[e.at.track]?.bars[e.at.bar]?.beats[e.at.beat];
        if (beat) {
          const notes = (beat.notes ?? []).filter((n) => n.string !== e.at.string);
          const old = (beat.notes ?? []).find((n) => n.string === e.at.string);
          if (e.op === "setFret") notes.push({ string: e.at.string, fret: e.fret! });
          if (e.op === "toggle" && old) notes.push({ ...old, [e.effect!]: !(old as Record<string, unknown>)[e.effect!] });
          else if (e.op === "setGrace" && old) notes.push({ ...old, grace: (a.edit as { grace?: ScoreNote["grace"] }).grace ?? undefined });
          else if (e.op !== "setFret" && e.op !== "remove" && old) notes.push(old);
          beat.notes = notes.sort((x, y) => x.string - y.string);
          if (e.op === "setStroke") beat.stroke = (a.edit as { stroke?: { up: boolean; value: number } | null }).stroke ?? undefined;
          if (e.op === "setWhammy") beat.whammy = (a.edit as { whammy?: unknown }).whammy ?? undefined;
        }
        // a new object each time, as the app sends
        return { score: structuredClone(sc), edited: true, canUndo: true, canRedo: false, cursor: e.at };
      }
      case "score_undo":
      case "score_redo":
        return { score: mockScore(a.id as string), edited: true, canUndo: false, canRedo: false, cursor: null };
      case "score_hear":
        return [];
      case "tabsite_search":
        return [
          { artist: "Some Band", song: "Mock song", path: "/en/tabs/some-band/mock-song" },
          { artist: "Some Band", song: "Mock song 2", path: "/en/tabs/some-band/mock-song-2" },
          { artist: "Another", song: "Mock song live", path: "/en/tabs/another/mock-song-live" },
        ];
      case "tabsite_details":
        return { fileType: String(a.path).endsWith("live") ? "gpx" : "gp5", size: "~41.2 kb", downloads: "1312", rating: "4.5/5 - 6 votes" };
      case "tabsite_import": {
        const hit = a.hit as { artist: string; song: string; path: string };
        const score = { ...mockScore(a.id as string), source: { site: "gprotab.net", url: "https://gprotab.net" + hit.path, artist: hit.artist, title: hit.song } };
        return { view: { score, edited: true, canUndo: true, canRedo: false, cursor: null }, tracks: 3, matched: 2, cost: 0.3 };
      }
      case "tabsite_open":
        return null;
      case "tabsite_home": {
        const mk = (artist: string, song: string) => ({ artist, song, path: `/en/tabs/${artist.toLowerCase().replace(/\W+/g, "-")}/${song.toLowerCase().replace(/\W+/g, "-")}` });
        return {
          popular: [mk("Beatles", "Let it be"), mk("Eagles", "Hotel california"), mk("Jerry C", "Canon rock"), mk("Led Zeppelin", "Kashmir"), mk("Metallica", "Enter sandman")],
          recent: [mk("Silphixia", "Noedels"), mk("Troy Stetina", "Monsterfunker")],
        };
      }
      case "tabsite_find":
        return { tabs: [{ artist: "Metallica", song: "One", path: "/en/tabs/metallica/one" }], artists: [{ name: "Metallica", path: "/en/tabs/metallica" }] };
      case "tabsite_letter": {
        const names = ["M2m", "M83", "Machine Head", "Madonna", "Manowar", "Marilyn Manson", "Maroon 5", "Mastodon", "Megadeth", "Metallica", "Mr. Big", "Muse", "My Chemical Romance"];
        return names.map((name, i) => ({ name, path: `/en/tabs/${name.toLowerCase().replace(/\W+/g, "-")}`, ...(i % 3 ? {} : { image: `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2"><rect width="2" height="2" fill="hsl(${i * 40} 25% 55%)"/></svg>`)}` }) }));
      }
      case "tabsite_artist":
        return [{ artist: "Metallica", song: "One", path: "/en/tabs/metallica/one" }, { artist: "Metallica", song: "Fade to black", path: "/en/tabs/metallica/fade-to-black" }];
      case "tablib_list":
        return mockTabs;
      case "tablib_download": {
        const hit = a.hit as { artist: string; song: string; path: string };
        const lt = { id: hit.path.replace(/\W+/g, "-"), file: "x.gp5", title: hit.song, artist: hit.artist, kind: "gp5", tracks: ["Guitar", "Bass"], bars: 120, addedAt: Date.now() / 1000, sitePath: hit.path, source: { site: "gprotab.net", url: "https://gprotab.net" + hit.path, artist: hit.artist, title: hit.song } };
        mockTabs.unshift(lt);
        return lt;
      }
      case "tablib_add_files": {
        // each file a tab of the mock score, named after the file
        const added = (a.paths as string[]).map((path) => {
          const name = path.split(/[\\/]/).pop() ?? "x.gp5";
          const lt = { id: `file-${name}`, file: name, title: name.replace(/\.\w+$/, ""), artist: "", kind: "gp5", tracks: ["Guitar"], bars: 64, addedAt: Date.now() / 1000 };
          mockTabs.unshift(lt);
          return lt;
        });
        return { added, failed: [] };
      }
      case "system_locales":
        return [...navigator.languages];
      case "tablib_score":
        return { ...mockScore("a"), title: "Mock tab" };
      case "tablib_load": {
        const sc = mockScore("a") as { tracks: { instrument: string }[]; drums?: unknown[] };
        const parts = [...sc.tracks, ...((sc.drums ?? []) as { instrument: string }[])];
        // the first part plays through a rig, so the rig drawer can be tried
        const voices = parts.map((x, i) =>
          x.instrument === "drums" ? { kind: "font", pack: "basic", bank: 128, preset: 0 } : i === 0 ? { kind: "rig", preset: "metal" } : { kind: "font", pack: "basic", bank: 0, preset: 27 },
        );
        // bars one after another at the score's tempo (repeats not written out)
        const full = sc as unknown as { tempo: number; bars: { num: number; den: number }[] };
        let at = 0;
        const timeline = full.bars.map((b, bar) => {
          const beat = (60 / (full.tempo || 120)) * (4 / b.den);
          const times = Array.from({ length: b.num + 1 }, (_, k) => at + k * beat);
          at = times[b.num];
          return { bar, times };
        });
        return { tracks: parts.map(() => "part"), voices, duration: Math.max(1, at), timeline };
      }
      case "tablib_voice":
        return null;
      case "tones_list":
        return mockTones;
      case "tones_fetch": {
        const id = (args as { id: string }).id;
        const x = mockTones.find((t) => t.id === id)!;
        x.file = "x.nam";
        return x;
      }
      case "tones_remove":
        mockTones.splice(mockTones.findIndex((t) => t.id === (args as { id: string }).id), 1);
        return null;
      case "tone3000_status":
        return { hasKey: false, ownKey: false, signedIn: false, picking: false };
      case "tone3000_set_key":
      case "tone3000_open":
      case "tone3000_cancel":
      case "tone3000_sign_out":
        return null;
      case "sounds_rigs": {
        const guitar = (pickup: string, attack: number) => ({ instrument: "electric", pickup, attack });
        const amp = (voicing: string, gain: number, t: number[], presence: number, master: number) => ({ type: "builtin", voicing, gain, bass: t[0], mid: t[1], treble: t[2], presence, master });
        const cab = (cabinet: string, mic: number) => ({ type: "builtin", cabinet, mic });
        const rig = (id: string, g: unknown, before: unknown[], a: unknown, c: unknown, after: unknown[], room: number) => ({ id, rig: { guitar: g, before, amp: a, cab: c, after, room, double: "auto" } });
        const clean = rig("electric-clean", guitar("neck", 0.55), [], amp("clean", 0.1, [0.55, 0.4, 0.6], 0.5, 0.4), cab("combo1x12", 0.3), [], 0.55);
        return [
          clean,
          { ...clean, id: "electric-crunch" },
          { ...clean, id: "electric-lead" },
          rig("clean-chorus", guitar("middle", 0.55), [{ on: true, type: "compressor", sustain: 0.45, level: 0.5 }], amp("clean", 0.12, [0.5, 0.45, 0.6], 0.55, 0.4), cab("combo1x12", 0.3), [{ on: true, type: "chorus", rate: 0.3, depth: 0.45, mix: 0.5 }, { on: true, type: "reverb", size: 0.5, decay: 0.4, mix: 0.2 }], 0.4),
          rig("blues-drive", guitar("neck", 0.65), [{ on: true, type: "overdrive", drive: 0.45, tone: 0.7, level: 0.6 }], amp("crunch", 0.35, [0.55, 0.6, 0.5], 0.5, 0.55), cab("combo1x12", 0.4), [{ on: true, type: "delay", timeMs: 340, sync: null, feedback: 0.25, mix: 0.18 }], 0.45),
          rig("metal", guitar("bridge", 0.8), [{ on: true, type: "gate", threshold: 0.45 }, { on: true, type: "boost", gain: 0.3, tone: 0.6 }], { type: "external", id: "builtin/5153", input: 0.5 }, { type: "ir", id: "builtin/mesa" }, [], 0.35),
        ];
      }
      case "sounds_models": {
        const m = (instrument: string, pickup: string, attack: number, drive: number, t: number[], cabinet: string, mic: number, room: number) => ({ instrument, pickup, attack, drive, bass: t[0], mid: t[1], treble: t[2], cabinet, mic, room });
        return [
          { id: "electric-clean", model: m("electric", "neck", 0.55, 0.08, [0.1, -0.2, 0.2], "combo1x12", 0.3, 0.55) },
          { id: "electric-crunch", model: m("electric", "bridge", 0.7, 0.55, [0.2, 0.1, 0.1], "closed4x12", 0.35, 0.45) },
          { id: "electric-lead", model: m("electric", "bridge", 0.7, 0.85, [0.1, 0.35, 0], "closed4x12", 0.45, 0.6) },
          { id: "bass-finger", model: m("bass", "neck", 0.25, 0.05, [0.2, 0, -0.1], "bass4x10", 0.3, 0.3) },
          { id: "bass-pick", model: m("bass", "bridge", 0.8, 0.12, [0.1, 0.1, 0.3], "bass4x10", 0.2, 0.3) },
        ];
      }
      case "sounds_catalog": {
        const e = (group: string, bank: number, preset: number, name: string, bytes: number, builtin = false) => {
          const installed = builtin || mockSounds.has(`${bank}:${preset}`);
          return { group, bank, preset, name, bytes, builtin, installed, pack: builtin ? "basic" : installed ? `gugs/${bank}-${preset}` : null };
        };
        return {
          online: true,
          sounds: [
            e("drums", 128, 0, "Standard 1", 0, true),
            e("drums", 128, 8, "Room", 3_100_000),
            e("drums", 128, 16, "Power", 3_240_000),
            e("drums", 128, 32, "Jazz", 2_960_000),
            e("drums", 128, 40, "Brush", 2_410_000),
            e("guitar", 0, 24, "Nylon Guitar", 812_000),
            e("guitar", 0, 25, "Steel Guitar", 0, true),
            e("guitar", 0, 27, "Clean Guitar", 0, true),
            e("guitar", 0, 29, "Overdrive Guitar", 905_000),
            e("guitar", 0, 30, "Distortion Guitar", 0, true),
            e("bass", 0, 33, "Finger Bass", 0, true),
            e("bass", 0, 34, "Pick Bass", 0, true),
            e("bass", 0, 35, "Fretless Bass", 402_000),
            e("bass", 0, 36, "Slap Bass 1", 518_000),
          ],
        };
      }
      case "sounds_download":
        return (async () => {
          for (let i = 0; i <= 40; i++) {
            await emit("sound-progress", { bank: a.bank, preset: a.preset, done: i * 25_000, total: 1_000_000 });
            await new Promise((r) => setTimeout(r, 60));
          }
          mockSounds.add(`${a.bank}:${a.preset}`);
          return null;
        })();
      case "sounds_remove":
        mockSounds.delete(`${a.bank}:${a.preset}`);
        return null;
      case "sounds_cancel":
      case "sounds_preview":
        return null;
      case "sounds_list":
        return [
          {
            id: "basic",
            builtin: true,
            presets: [
              { bank: 0, preset: 25, name: "Steel Guitar" },
              { bank: 0, preset: 27, name: "Clean Guitar" },
              { bank: 0, preset: 30, name: "Distortion Guitar" },
              { bank: 0, preset: 33, name: "Finger Bass" },
              { bank: 0, preset: 34, name: "Pick Bass" },
              { bank: 128, preset: 0, name: "Standard 1" },
            ],
          },
        ];
      case "tablib_remove":
      case "tablib_reveal":
        return null;
      case "print_page":
        window.print();
        return null;
      case "chords_set":
        savedChords.set(a.id as string, { model: "chords_lvc", edited: true, spans: a.spans });
        return null;
      case "models_list":
        return models;
      case "gpu_status":
        return { ...gpu };
      case "gpu_pack_download":
        return (async () => {
          cancelled.delete("cuda-pack");
          for (let i = 0; i <= 50; i++) {
            if (cancelled.has("cuda-pack")) throw "cancelled";
            await emit("model-progress", { id: "cuda-pack", done: (gpu.size * i) / 50, total: gpu.size });
            await new Promise((r) => setTimeout(r, 80));
          }
          gpu.pack = "installed";
          gpu.autoDevice = "cuda";
          return { ...gpu };
        })();
      case "gpu_pack_remove":
        gpu.pack = "missing";
        gpu.autoDevice = "direct-ml";
        return { ...gpu };
      case "model_download":
        return (async () => {
          const m = models.find((x) => x.id === a.id)!;
          cancelled.delete(m.id);
          for (let i = 0; i <= 50; i++) {
            if (cancelled.has(m.id)) throw "cancelled";
            await emit("model-progress", { id: m.id, done: (m.size * i) / 50, total: m.size });
            await new Promise((r) => setTimeout(r, 80));
          }
          m.installed = true;
          return models;
        })();
      case "separate_track":
        return (async () => {
          const t = tracks.find((x) => x.id === a.id)!;
          cancelled.delete(t.id);
          const send = (phase: string, done = 0, total = 0) => emit("separate-progress", { id: t.id, job: "stems", phase, done, total });
          await send("loading-model");
          await new Promise((r) => setTimeout(r, 1500));
          for (let i = 0; i <= 40; i++) {
            if (cancelled.has(t.id)) throw "cancelled";
            await send("separating", i, 40);
            await new Promise((r) => setTimeout(r, 120));
          }
          await send("writing");
          await new Promise((r) => setTimeout(r, 400));
          t.stems = stems;
          t.stemModel = "htdemucs_6s";
          return t;
        })();
      case "separate_cancel":
        cancelled.add(a.id as string);
        return;
      case "model_cancel":
        cancelled.add(a.id as string);
        return;
      case "model_remove":
        models.find((x) => x.id === a.id)!.installed = false;
        return models;
      case "player_status":
        if (playing) position = Math.min(current.duration, position + 0.05);
        return { position, duration: current.duration, playing, counting: 0, passes: 0 };
      case "player_play":
        playing = true;
        return;
      case "player_pause":
        playing = false;
        return;
      case "player_seek":
        position = a.seconds as number;
        return;
      case "plugin:app|version":
        // none, so no update check; set "prisjam.mockVersion" to try the notice
        return localStorage.getItem("prisjam.mockVersion");
      default:
        return null;
    }
  }, { shouldMockEvents: true });
}
