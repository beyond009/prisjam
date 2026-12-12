// "Export audio": stems (one file each) or the mix as it plays, as WAV or FLAC.
import { useState } from "react";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { join } from "@tauri-apps/api/path";
import { api } from "./api";
import { stemInfo, type StemControl } from "./Lanes";
import { t, useLang } from "./i18n";
import { CloseIcon, Segmented, Sheet } from "./ui";

type Format = "wav" | "flac";
type What = "stems" | "mix";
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

type Props = {
  id: string;
  title: string;
  stems: string[];
  controls: StemControl[];
  onClose: () => void;
  onDone: (message: string) => void;
  onError: (message: string) => void;
};

export function ExportSheet({ id, title, stems, controls, onClose, onDone, onError }: Props) {
  useLang();
  const [what, setWhat] = useState<What>("stems");
  const [format, setFormatState] = useState<Format>(loadFormat);
  const [chosen, setChosen] = useState<string[]>(stems);
  const [busy, setBusy] = useState(false);
  const setFormat = (f: Format) => {
    localStorage.setItem(FORMAT_KEY, f);
    setFormatState(f);
  };
  const heard = heardGains(stems, controls);
  const silent = what === "mix" && Object.keys(heard).length === 0;
  const picked = stems.filter((s) => chosen.includes(s));
  const filter = format === "wav" ? { name: "WAV", extensions: ["wav"] } : { name: "FLAC", extensions: ["flac"] };

  // where to write: a save dialog for one file, a folder for several
  const choosePaths = async (): Promise<{ path: string; gains: Record<string, number> }[] | null> => {
    if (what === "mix") {
      const path = await save({ defaultPath: fileName(`${title} - ${t("Mix")}.${format}`), filters: [filter] });
      return path ? [{ path, gains: heard }] : null;
    }
    if (picked.length === 1) {
      const label = stemInfo(picked[0]).label;
      const path = await save({ defaultPath: fileName(`${title} - ${label}.${format}`), filters: [filter] });
      return path ? [{ path, gains: { [picked[0]]: 1 } }] : null;
    }
    // into a folder named after the song, made if needed; each file named after its stem
    const dir = await open({ directory: true, title: t("Choose where to put the stems") });
    if (typeof dir !== "string") return null;
    const files = await Promise.all(
      picked.map(async (s) => ({ path: await join(dir, fileName(title), fileName(`${stemInfo(s).label}.${format}`)), gains: { [s]: 1 } })),
    );
    const existing = await api.filesExisting(files.map((f) => f.path));
    if (existing.length > 0) {
      const replace = await ask(t("{n} of these files are already in the folder “{folder}”. Replace them?", { n: existing.length, folder: title }), {
        title: t("Export audio"),
        kind: "warning",
        okLabel: t("Replace"),
        cancelLabel: t("Cancel"),
      });
      if (!replace) return null;
    }
    return files;
  };

  const run = async () => {
    const files = await choosePaths();
    if (!files) return;
    setBusy(true);
    try {
      const down = await api.exportAudio(id, files);
      const saved = what === "mix" ? t("Saved the mix.") : files.length === 1 ? t("Saved the stem.") : t("Saved {n} stems.", { n: files.length });
      onDone(down > 0.05 ? `${saved} ${t("Turned down {db} dB so it doesn't clip.", { db: down.toFixed(1) })}` : saved);
      onClose();
    } catch (e) {
      onError(t("Could not export the audio: {msg}", { msg: String(e) }));
      setBusy(false);
    }
  };

  return (
    <Sheet label={t("Export audio")} onClose={busy ? () => {} : onClose} className="export-sheet">
      <header className="sheet-head">
        <h2>{t("Export audio")}</h2>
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
        ]}
      />
      {what === "stems" ? (
        <div className="export-stems">
          {stems.map((s) => (
            <label key={s} className="check">
              <input
                type="checkbox"
                checked={chosen.includes(s)}
                onChange={(e) => setChosen((c) => (e.target.checked ? [...c, s] : c.filter((x) => x !== s)))}
              />
              {stemInfo(s).label}
            </label>
          ))}
        </div>
      ) : (
        <p className="note">
          {silent
            ? t("Every stem is muted: unmute what you want to hear first.")
            : t("The stems you hear, at their volumes, in one file. Speed, pitch and the loop are not applied.")}
        </p>
      )}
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
      <div className="export-actions">
        <button className="primary" disabled={busy || silent || (what === "stems" && picked.length === 0)} onClick={run}>
          {busy ? t("Exporting…") : what === "stems" && picked.length > 1 ? t("Export {n} files…", { n: picked.length }) : t("Export…")}
        </button>
      </div>
    </Sheet>
  );
}
