// "Export": stems or the mix as it plays (WAV or FLAC), tablature (Guitar Pro 5) in the song's
// tuning (as found, or as chosen here), or notes (MIDI).
import { useEffect, useState } from "react";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { join } from "@tauri-apps/api/path";
import { api, errorText, type Mark, type SongTuning, type Tuned } from "./api";
import { stemInfo, type StemControl } from "./Lanes";
import { hasTab } from "./Tab";

/** Stems that go into a Guitar Pro file: the tablature ones and the drums. */
const inScore = (s: string) => hasTab(s) || s === "drums";
import { t, useLang } from "./i18n";
import { CloseIcon, Segmented, Sheet } from "./ui";

type Format = "wav" | "flac";
type What = "stems" | "mix" | "gp5" | "midi";
const FORMAT_KEY = "prisjam.exportFormat";
const loadFormat = (): Format => (localStorage.getItem(FORMAT_KEY) === "flac" ? "flac" : "wav");

const fileName = (s: string) => s.replace(/[\\/:*?"<>|]/g, "_");

/** Each stem's gain as the player has it: 0 when muted, or when another stem is soloed. */
export function heardGains(stems: string[], controls: StemControl[]): Record<string, number> {
  const anySolo = controls.some((c) => c.solo);
  const gains: Record<string, number> = {};
  stems.forEach((n, i) => {
    const c = controls[i];
    if (c && !c.mute && (!anySolo || c.solo) && c.gain > 0) gains[n] = c.gain;
  });
  return gains;
}

export type NotesStatus = "ready" | "working" | "no-model" | "failed";

type Props = {
  id: string;
  title: string;
  stems: string[];
  controls: StemControl[];
  /** Stems whose notes have been found, and how finding them is going. */
  notes: { stems: string[]; status: NotesStatus };
  /** Sections and chord names as shown, for the Guitar Pro file. */
  marks: () => { sections: Mark[]; chords: Mark[] };
  onOpenModels: () => void;
  onClose: () => void;
  onDone: (message: string) => void;
  onError: (message: string) => void;
  /** The song's tuning was changed here: tablature shown elsewhere is out of date. */
  onTuningChange: () => void;
  /** The song's score was edited or came from a tab: it keeps its own tuning. */
  ownTuning?: boolean;
};

/** Tunings offered, most common first (names as `Tuned::name` in src-tauri, for people). */
const TUNINGS: Tuned[] = [
  { down: 0, drop: false },
  { down: 1, drop: false },
  { down: 2, drop: false },
  { down: 0, drop: true },
  { down: 1, drop: true },
  { down: 2, drop: true },
  { down: 3, drop: false },
  { down: 3, drop: true },
  { down: 4, drop: false },
];
const tuningKey = (x: Tuned) => `${x.down}${x.drop ? "d" : ""}`;
export function tuningLabel(x: Tuned): string {
  if (x.drop) return t("Drop {note}", { note: ["D", "C♯", "C", "B"][x.down] ?? "?" });
  return [t("Standard (E)"), t("Half step down (E♭)"), t("Whole step down (D)"), t("C♯ Standard"), t("C Standard")][x.down] ?? "?";
}

export function ExportSheet({ id, title, stems, controls, notes, marks, onOpenModels, onClose, onDone, onError, onTuningChange, ownTuning }: Props) {
  useLang();
  const [tuning, setTuning] = useState<SongTuning | null>(null);
  useEffect(() => {
    api.tuningGet(id).then(setTuning, () => setTuning(null));
  }, [id, notes.stems.length]);
  const chooseTuning = async (key: string) => {
    if (!tuning) return;
    const chosen = TUNINGS.find((x) => tuningKey(x) === key) ?? null;
    try {
      await api.tuningSet(id, chosen);
      setTuning({ ...tuning, chosen });
      onTuningChange();
    } catch (e) {
      onError(errorText(e));
    }
  };
  const [what, setWhat] = useState<What>("stems");
  const [format, setFormatState] = useState<Format>(loadFormat);
  const [chosen, setChosen] = useState<Record<What, string[]>>(() => ({
    stems,
    mix: [],
    gp5: stems.filter(inScore),
    midi: stems.filter((s) => notes.stems.includes(s)),
  }));
  const [busy, setBusy] = useState(false);
  const setFormat = (f: Format) => {
    localStorage.setItem(FORMAT_KEY, f);
    setFormatState(f);
  };

  // the stems each choice lists, and which of them can be ticked
  const listed = what === "stems" ? stems : what === "gp5" ? stems.filter((s) => inScore(s) && notes.stems.includes(s)) : what === "midi" ? stems.filter((s) => notes.stems.includes(s)) : [];
  const picked = listed.filter((s) => chosen[what].includes(s));
  const heard = heardGains(stems, controls);
  const ext = what === "gp5" ? "gp5" : what === "midi" ? "mid" : format;
  const filter =
    what === "gp5"
      ? { name: "Guitar Pro", extensions: ["gp5"] }
      : what === "midi"
        ? { name: "MIDI", extensions: ["mid"] }
        : format === "wav"
          ? { name: "WAV", extensions: ["wav"] }
          : { name: "FLAC", extensions: ["flac"] };
  const noNotes = (what === "gp5" || what === "midi") && listed.length === 0;
  const blocked = noNotes || (what === "mix" ? Object.keys(heard).length === 0 : picked.length === 0);
  const severalFiles = (what === "stems" || what === "midi") && picked.length > 1;

  // one file: a save dialog; several: a folder named after the song, in a place the user picks
  const savePath = (name: string) => save({ defaultPath: fileName(`${name}.${ext}`), filters: [filter] });
  const folderPaths = async (names: string[]): Promise<string[] | null> => {
    const dir = await open({ directory: true, title: t("Choose where to put the files") });
    if (typeof dir !== "string") return null;
    const paths = await Promise.all(names.map((n) => join(dir, fileName(title), fileName(`${n}.${ext}`))));
    const existing = await api.filesExisting(paths);
    if (existing.length > 0) {
      const replace = await ask(t("{n} of these files are already in the folder “{folder}”. Replace them?", { n: existing.length, folder: title }), {
        title: t("Export"),
        kind: "warning",
        okLabel: t("Replace"),
        cancelLabel: t("Cancel"),
      });
      if (!replace) return null;
    }
    return paths;
  };
  const label = (s: string) => stemInfo(s).label;

  const run = async () => {
    try {
      if (what === "gp5") {
        const path = await savePath(title);
        if (!path) return;
        setBusy(true);
        const { sections, chords } = marks();
        const inLibrary = await api.exportGp5(id, title, picked, path, sections, chords);
        onDone(inLibrary ? t("Saved the tablature as a Guitar Pro file, and put it in Tabs.") : t("Saved the tablature as a Guitar Pro file."));
      } else if (what === "midi") {
        const paths = picked.length === 1 ? await savePath(`${title} - ${label(picked[0])}`).then((p) => (p ? [p] : null)) : await folderPaths(picked.map(label));
        if (!paths) return;
        setBusy(true);
        for (const [i, s] of picked.entries()) await api.exportMidi(id, s, paths[i]);
        onDone(paths.length === 1 ? t("Saved the notes as MIDI.") : t("Saved {n} MIDI files.", { n: paths.length }));
      } else {
        let files: { path: string; gains: Record<string, number> }[];
        if (what === "mix") {
          const path = await savePath(`${title} - ${t("Mix")}`);
          if (!path) return;
          files = [{ path, gains: heard }];
        } else if (picked.length === 1) {
          const path = await savePath(`${title} - ${label(picked[0])}`);
          if (!path) return;
          files = [{ path, gains: { [picked[0]]: 1 } }];
        } else {
          const paths = await folderPaths(picked.map(label));
          if (!paths) return;
          files = picked.map((s, i) => ({ path: paths[i], gains: { [s]: 1 } }));
        }
        setBusy(true);
        const down = await api.exportAudio(id, files);
        const saved = what === "mix" ? t("Saved the mix.") : files.length === 1 ? t("Saved the stem.") : t("Saved {n} stems.", { n: files.length });
        onDone(down > 0.05 ? `${saved} ${t("Turned down {db} dB so it doesn't clip.", { db: down.toFixed(1) })}` : saved);
      }
      onClose();
    } catch (e) {
      onError(t("Could not export: {msg}", { msg: errorText(e) }));
      setBusy(false);
    }
  };

  const notesHint =
    notes.status === "working"
      ? t("Finding the notes… They're ready a moment after the song is split.")
      : notes.status === "no-model"
        ? t("Tablature and MIDI need the note finder.")
        : notes.status === "failed"
          ? t("Could not find the notes of this song.")
          : what === "gp5"
            ? t("This song has no guitar, bass or drums stem.")
            : t("This song has no stem with notes (guitar, bass, piano or drums).");

  return (
    <Sheet label={t("Export")} onClose={busy ? () => {} : onClose} className="export-sheet">
      <header className="sheet-head">
        <h2>{t("Export")}</h2>
        <button className="quiet icon close" onClick={onClose} disabled={busy} aria-label={t("Close")} title={t("Close (Esc)")}>
          <CloseIcon />
        </button>
      </header>
      <Segmented<What>
        label={t("What to export")}
        value={what}
        onChange={setWhat}
        options={[
          ["stems", t("Stems")],
          ["mix", t("Mix as heard")],
          ["gp5", t("Tab (GP5)")],
          ["midi", t("MIDI")],
        ]}
      />
      {what === "mix" ? (
        <p className="note">
          {Object.keys(heard).length === 0
            ? t("Every stem is muted: unmute what you want to hear first.")
            : t("The stems you hear, at their volumes, in one file. Speed, pitch and the loop are not applied.")}
        </p>
      ) : noNotes ? (
        <p className="note">
          {notesHint}{" "}
          {notes.status === "no-model" && (
            <button className="link" onClick={onOpenModels}>
              {t("Add it in Settings")}
            </button>
          )}
        </p>
      ) : (
        <>
          <div className="export-stems">
            {listed.map((s) => (
              <label key={s} className="check">
                <input
                  type="checkbox"
                  checked={chosen[what].includes(s)}
                  onChange={(e) => setChosen((c) => ({ ...c, [what]: e.target.checked ? [...c[what], s] : c[what].filter((x) => x !== s) }))}
                />
                {label(s)}
              </label>
            ))}
          </div>
          {what === "gp5" && <p className="note">{t("One Guitar Pro 5 file with a track per stem, the chord names and the sections.")}</p>}
          {what === "gp5" && tuning && (
            <div className="export-format">
              <span>{t("Tuning")}</span>
              <select
                value={tuning.chosen ? tuningKey(tuning.chosen) : "auto"}
                disabled={ownTuning}
                title={ownTuning ? t("The tab was edited or came from a tab file, so it keeps its own tuning.") : undefined}
                onChange={(e) => chooseTuning(e.target.value)}
              >
                <option value="auto">{t("As found: {name}", { name: tuningLabel(tuning.detected) })}</option>
                {TUNINGS.map((x) => (
                  <option key={tuningKey(x)} value={tuningKey(x)}>
                    {tuningLabel(x)}
                  </option>
                ))}
              </select>
            </div>
          )}
          {what === "midi" && <p className="note">{t("A MIDI file per stem, at the song's tempo.")}</p>}
        </>
      )}
      {(what === "stems" || what === "mix") && (
        <div className="export-format">
          <span>{t("Format")}</span>
          <Segmented<Format>
            label={t("Format")}
            value={format}
            onChange={setFormat}
            options={[
              ["wav", t("WAV, 24-bit")],
              ["flac", t("FLAC, smaller")],
            ]}
          />
        </div>
      )}
      <div className="export-actions">
        <button className="primary" disabled={busy || blocked} onClick={run}>
          {busy ? t("Exporting…") : severalFiles ? t("Export {n} files…", { n: picked.length }) : t("Export…")}
        </button>
      </div>
    </Sheet>
  );
}
