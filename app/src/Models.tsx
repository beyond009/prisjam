// The models the app uses: which are installed, downloading them (with progress), adding a model
// from a file, removing one. Shared by Settings → Models and the "needs its model" banner.
import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorText, type ModelProgress, type ModelSource, type ModelStatus } from "./api";
import { t, useLang } from "./i18n";

export type Models = {
  list: ModelStatus[] | null;
  progress: Record<string, ModelProgress>;
  has: (id: string) => boolean;
  download: (id: string) => Promise<void>;
  cancel: (id: string) => void;
  addFromFile: (id: string) => Promise<void>;
  remove: (id: string) => Promise<void>;
};

/** `onError` and `onDone` report to the app's error line and toast; `source` is read at each download. */
export function useModels(onError: (e: string) => void, onDone: (m: string) => void, source: () => ModelSource): Models {
  const sourceRef = useRef(source);
  sourceRef.current = source;
  const [list, setList] = useState<ModelStatus[] | null>(null);
  const [progress, setProgress] = useState<Record<string, ModelProgress>>({});

  useEffect(() => {
    api.models().then(setList, (e) => onError(errorText(e)));
    const un = api.onModelProgress((p) => setProgress((all) => (all[p.id] ? { ...all, [p.id]: p } : all)));
    return () => void un.then((f) => f());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const title = (id: string) => t(list?.find((m) => m.id === id)?.title ?? id);

  const download = useCallback(
    async (id: string) => {
      setProgress((all) => ({ ...all, [id]: { id, done: 0, total: 0 } }));
      try {
        setList(await api.downloadModel(id, sourceRef.current()));
        onDone(t("{title} is ready.", { title: title(id) }));
      } catch (e) {
        const msg = errorText(e);
        if (msg !== "cancelled") onError(t("Could not download {title}: {msg}", { title: title(id), msg }));
      } finally {
        setProgress(({ [id]: _, ...rest }) => rest);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [list],
  );

  const addFromFile = useCallback(
    async (id: string) => {
      const picked = await open({ multiple: false, filters: [{ name: t("ONNX model"), extensions: ["onnx"] }] });
      if (typeof picked !== "string") return;
      try {
        setList(await api.importModel(id, picked));
        onDone(t("{title} is ready.", { title: title(id) }));
      } catch (e) {
        onError(t("Could not add {title}: {msg}", { title: title(id), msg: errorText(e) }));
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [list],
  );

  const remove = useCallback(
    async (id: string) => {
      try {
        setList(await api.removeModel(id));
        onDone(t("Removed {title}.", { title: title(id) }));
      } catch (e) {
        onError(t("Could not remove {title}: {msg}", { title: title(id), msg: errorText(e) }));
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [list],
  );

  return {
    list,
    progress,
    has: (id) => !!list?.find((m) => m.id === id)?.installed,
    download,
    cancel: (id) => void api.cancelModel(id),
    addFromFile,
    remove,
  };
}

export function megabytes(bytes: number): string {
  return `${Math.max(1, Math.round(bytes / 1e6))}\u00a0MB`;
}

function percent(p: ModelProgress): number {
  return p.total ? Math.floor((p.done / p.total) * 100) : 0;
}

/** Settings → Models. */
export function ModelsGroup({ models }: { models: Models }) {
  const [confirm, setConfirm] = useState<string | null>(null);
  useLang();
  if (!models.list) return null;
  return (
    <section className="models-group">
      <ul className="models">
        {models.list.map((m) => {
          const p = models.progress[m.id];
          return (
            <li key={m.id} className={m.installed ? "installed" : ""}>
              <div className="model-head">
                <strong>
                  {t(m.title)}
                  {m.required && <span className="tag">{t("Required")}</span>}
                </strong>
                <span className="model-state">
                  {p ? (
                    <>
                      <span className="model-bar" role="progressbar" aria-valuenow={percent(p)} aria-valuemin={0} aria-valuemax={100}>
                        <span style={{ width: `${percent(p)}%` }} />
                      </span>
                      <span className="model-pct">{percent(p)}%</span>
                      <button className="quiet" onClick={() => models.cancel(m.id)}>
                        {t("Cancel")}
                      </button>
                    </>
                  ) : m.installed ? (
                    confirm === m.id ? (
                      <>
                        <span className="hint">{m.required ? t("Songs can't be split without it.") : t("Delete it?")}</span>
                        <button
                          className="quiet danger"
                          onClick={() => {
                            setConfirm(null);
                            models.remove(m.id);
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
                          {t("Installed")}
                        </span>
                        <button className="quiet" onClick={() => setConfirm(m.id)} aria-label={t("Remove {title}", { title: t(m.title) })}>
                          {t("Remove")}
                        </button>
                      </>
                    )
                  ) : (
                    <>
                      {m.canDownload && (
                        <button className="primary" onClick={() => models.download(m.id)}>
                          {t("Download {size}", { size: megabytes(m.size) })}
                        </button>
                      )}
                      <button className="quiet" onClick={() => models.addFromFile(m.id)}>
                        {t("Add from file…")}
                      </button>
                    </>
                  )}
                </span>
              </div>
              <p className="model-purpose">{t(m.purpose)}</p>
              <p className="model-credit">
                {t("By {author}. Licence: {license}.", { author: m.author, license: m.license })}
                {!m.installed && !m.shareable && !m.upstream && t(" Prisjam can't offer it for download without the author's permission, so add your own converted copy.")}
                {!m.installed && m.upstream && t(" Downloaded from the author's own page and set up on this computer.")}
                {!m.installed && m.shareable && !m.canDownload && t(" Not available for download in this build yet.")}
              </p>
              <p className="model-source">{m.source}</p>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** Shown above the stage while the stem splitter is missing. */
/** The stem splitter isn't installed yet (and no download of it is under way). */
export function splitterMissing(models: Models): boolean {
  const main = models.list?.find((m) => m.required && !m.installed);
  return !!main && !models.progress[main.id];
}

/** Asks for the stem splitter where it's needed: with no song open, or on a song not yet split.
 * A download under way shows wherever it is. */
export function NeedsModelBanner({ models, onOpenSettings, needed = true }: { models: Models; onOpenSettings: () => void; needed?: boolean }) {
  useLang();
  // "later" hides it until the next start; a download under way still shows
  const [later, setLater] = useState(() => sessionStorage.getItem("prisjam.splitterLater") === "1");
  const main = models.list?.find((m) => m.required && !m.installed);
  if (!main) return null;
  const p = models.progress[main.id];
  if ((later || !needed) && !p) return null;
  return (
    <div className="model-banner" role="status">
      <span>
        {p
          ? t("Downloading the stem splitter… {pct}%", { pct: percent(p) })
          : t("Prisjam needs its stem splitter ({size}) before it can split songs.", { size: megabytes(main.size) })}
      </span>
      {p ? (
        <button className="quiet" onClick={() => models.cancel(main.id)}>
          {t("Cancel")}
        </button>
      ) : main.canDownload ? (
        <span className="model-banner-actions">
          <button
            className="quiet"
            onClick={() => {
              sessionStorage.setItem("prisjam.splitterLater", "1");
              setLater(true);
            }}
          >
            {t("Later")}
          </button>
          <button className="primary" onClick={() => models.download(main.id)}>
            {t("Download")}
          </button>
        </span>
      ) : (
        <button className="quiet" onClick={onOpenSettings}>
          {t("Open Models")}
        </button>
      )}
    </div>
  );
}
