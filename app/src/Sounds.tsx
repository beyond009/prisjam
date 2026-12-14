// The sounds tabs are played with: the few built into the app and the drum kits, guitars and
// basses of GeneralUser GS, each downloaded on its own (just its samples, a few hundred
// kilobytes to a few megabytes), heard first, removed again. The state lives in the app so a
// download carries on when Settings is closed.
import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorText, type ModelSource, type SoundCatalog, type SoundEntry, type SoundGroup, type SoundProgress } from "./api";
import { t, useLang } from "./i18n";
import { PauseIcon, PlayIcon } from "./ui";

export type Sounds = {
  catalog: SoundCatalog | null;
  /** Downloads under way, by `bank:preset`. */
  progress: Record<string, SoundProgress>;
  /** Changes whenever the sounds that can play change (for lists of voices to fetch again). */
  rev: number;
  load: () => void;
  download: (s: SoundEntry) => Promise<void>;
  cancel: (s: SoundEntry) => void;
  remove: (s: SoundEntry) => Promise<void>;
};

export const soundKey = (s: { bank: number; preset: number }) => `${s.bank}:${s.preset}`;

export function useSounds(onError: (e: string) => void, onDone: (m: string) => void, source: () => ModelSource): Sounds {
  const sourceRef = useRef(source);
  sourceRef.current = source;
  const [catalog, setCatalog] = useState<SoundCatalog | null>(null);
  const [progress, setProgress] = useState<Record<string, SoundProgress>>({});
  const [rev, setRev] = useState(0);

  const load = useCallback(() => {
    api.soundsCatalog(sourceRef.current()).then(setCatalog, (e) => onError(errorText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const un = api.onSoundProgress((p) => setProgress((all) => (all[soundKey(p)] ? { ...all, [soundKey(p)]: p } : all)));
    return () => void un.then((f) => f());
  }, []);

  const download = useCallback(
    async (s: SoundEntry) => {
      const k = soundKey(s);
      setProgress((all) => ({ ...all, [k]: { bank: s.bank, preset: s.preset, done: 0, total: s.bytes } }));
      try {
        await api.soundsDownload(s.bank, s.preset, sourceRef.current());
        onDone(t("{name} is ready.", { name: s.name }));
        setRev((r) => r + 1);
        load();
      } catch (e) {
        const msg = errorText(e);
        if (msg !== "cancelled") onError(t("Could not download {name}: {msg}", { name: s.name, msg }));
      } finally {
        setProgress(({ [k]: _, ...rest }) => rest);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [load],
  );

  const remove = useCallback(
    async (s: SoundEntry) => {
      try {
        await api.soundsRemove(s.bank, s.preset);
        setRev((r) => r + 1);
        load();
      } catch (e) {
        onError(errorText(e));
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [load],
  );

  const cancel = useCallback((s: SoundEntry) => void api.soundsCancel(s.bank, s.preset).catch(() => {}), []);

  return { catalog, progress, rev, load, download, cancel, remove };
}

const size = (b: number) => (b >= 1e6 ? `${(b / 1e6).toFixed(1)}\u00a0MB` : `${Math.max(1, Math.round(b / 1e3))}\u00a0KB`);
const pct = (p: SoundProgress) => (p.total ? Math.floor((p.done / p.total) * 100) : 0);

const GROUPS: [SoundGroup, string, string][] = [
  ["drums", "Drum kits", "For the drum parts of tabs."],
  ["guitar", "Guitars", "Clean, acoustic, overdriven, distorted and more."],
  ["bass", "Basses", "Finger, pick, fretless, slap and synth basses."],
];

/** One sound heard at a time. */
function usePreview(onError: (e: string) => void) {
  const audio = useRef<HTMLAudioElement | null>(null);
  const [playing, setPlaying] = useState<string | null>(null);
  const [loading, setLoading] = useState<string | null>(null);
  const stop = useCallback(() => {
    audio.current?.pause();
    if (audio.current?.src) URL.revokeObjectURL(audio.current.src);
    audio.current = null;
    setPlaying(null);
  }, []);
  useEffect(() => stop, [stop]);
  const toggle = async (s: SoundEntry) => {
    const k = soundKey(s);
    if (playing === k) return stop();
    stop();
    if (!s.pack) return;
    setLoading(k);
    try {
      const wav = await api.soundsPreview(s.pack, s.bank, s.preset);
      const a = new Audio(URL.createObjectURL(new Blob([wav], { type: "audio/wav" })));
      a.onended = () => setPlaying((p) => (p === k ? null : p));
      audio.current = a;
      await a.play();
      setPlaying(k);
    } catch (e) {
      onError(errorText(e));
    } finally {
      setLoading(null);
    }
  };
  return { playing, loading, toggle };
}

/** Settings → Sounds. */
export function SoundsGroup({ sounds, onError }: { sounds: Sounds; onError: (e: string) => void }) {
  useLang();
  const [confirm, setConfirm] = useState<string | null>(null);
  const preview = usePreview(onError);
  const { catalog } = sounds;
  useEffect(() => {
    sounds.load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!catalog) return <p className="sounds-loading">{t("Looking up the sound library…")}</p>;
  const mb = catalog.sounds.filter((s) => s.installed && !s.builtin).reduce((n, s) => n + s.bytes, 0);
  return (
    <section className="sounds-group">
      <p className="sounds-intro">
        {t("The sounds tabs play with. A few come with Prisjam; download others one at a time, only what you want.")}
        {mb > 0 && ` ${t("Downloaded: {size}.", { size: size(mb) })}`}
      </p>
      {!catalog.online && (
        <div className="sounds-offline" role="status">
          <span>{t("Couldn't reach the sound library, so only the sounds on this computer are shown. The download source is set under Models.")}</span>
          <button className="quiet" onClick={sounds.load}>
            {t("Try again")}
          </button>
        </div>
      )}
      {GROUPS.map(([g, title, note]) => {
        const list = catalog.sounds.filter((s) => s.group === g);
        if (!list.length) return null;
        return (
          <div key={g} className="sound-section">
            <h4>
              {t(title)} <small>{t(note)}</small>
            </h4>
            <ul className="sound-list">
              {list.map((s) => {
                const k = soundKey(s);
                const p = sounds.progress[k];
                const on = preview.playing === k;
                return (
                  <li key={k} className={s.installed ? "installed" : ""}>
                    <button
                      className={`sound-play${on ? " on" : ""}`}
                      disabled={!s.installed || preview.loading === k}
                      onClick={() => preview.toggle(s)}
                      aria-label={on ? t("Stop") : t("Hear {name}", { name: s.name })}
                      title={s.installed ? (on ? t("Stop") : t("Hear it")) : t("Download it to hear it")}
                    >
                      {on ? <PauseIcon /> : <PlayIcon />}
                    </button>
                    <span className="sound-name">{s.name}</span>
                    <span className="sound-state">
                      {p ? (
                        <>
                          <span className="model-bar" role="progressbar" aria-valuenow={pct(p)} aria-valuemin={0} aria-valuemax={100}>
                            <span style={{ width: `${pct(p)}%` }} />
                          </span>
                          <span className="model-pct">{pct(p)}%</span>
                          <button className="quiet" onClick={() => sounds.cancel(s)}>
                            {t("Cancel")}
                          </button>
                        </>
                      ) : s.builtin ? (
                        <span className="tag">{t("Built in")}</span>
                      ) : s.installed ? (
                        confirm === k ? (
                          <>
                            <button
                              className="quiet danger"
                              onClick={() => {
                                setConfirm(null);
                                sounds.remove(s);
                              }}
                            >
                              {t("Remove")}
                            </button>
                            <button className="quiet" onClick={() => setConfirm(null)}>
                              {t("Keep")}
                            </button>
                          </>
                        ) : (
                          <>
                            <span className="model-ok">
                              <span className="ok-dot" aria-hidden="true" />
                              {s.bytes ? size(s.bytes) : t("Installed")}
                            </span>
                            <button className="quiet" onClick={() => setConfirm(k)} aria-label={t("Remove {title}", { title: s.name })}>
                              {t("Remove")}
                            </button>
                          </>
                        )
                      ) : (
                        <button className="quiet download" onClick={() => sounds.download(s)}>
                          {t("Download {size}", { size: size(s.bytes) })}
                        </button>
                      )}
                    </span>
                  </li>
                );
              })}
            </ul>
          </div>
        );
      })}
      <p className="model-credit">
        {t("Sounds from GeneralUser GS 2.0.3 by S. Christian Collins, free to use and share.")}
      </p>
    </section>
  );
}
