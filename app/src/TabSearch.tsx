// Finding a tab for the song on gprotab.net and bringing it in: search, pick, see what the site
// says about it, import (src-tauri downloads it and lays it onto the recording). The source is
// named here and kept with the score.
import { useEffect, useRef, useState } from "react";
import { api, errorText, type TabDetails, type TabHit, type TabImported } from "./api";
import { t } from "./i18n";
import { CloseIcon, Sheet } from "./ui";

const SITE_URL = "https://gprotab.net/";
/** Guitar Pro 3–5 can be read; .gpx and .gp (6–8) not yet. */
const readable = (type: string) => /^gp[345]$/.test(type);

type Props = {
  id: string;
  title: string;
  /** The song's guitar or bass notes exist: needed to line a tab up with the recording. */
  canImport: boolean;
  onImported: (r: TabImported) => void;
  onClose: () => void;
};

export function TabSearch({ id, title, canImport, onImported, onClose }: Props) {
  const [query, setQuery] = useState(title);
  const [hits, setHits] = useState<TabHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [picked, setPicked] = useState<TabHit | null>(null);
  const [details, setDetails] = useState<Record<string, TabDetails | "failed">>({});
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<TabImported | null>(null);
  const searched = useRef(false);

  const search = (q = query) => {
    if (!q.trim() || searching) return;
    setSearching(true);
    setError(null);
    setPicked(null);
    api.tabsiteSearch(q).then(
      (h) => {
        setHits(h);
        setSearching(false);
      },
      (e) => {
        setError(errorText(e));
        setSearching(false);
      },
    );
  };
  // the song's own name, searched at once
  useEffect(() => {
    if (searched.current) return;
    searched.current = true;
    search(title);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pick = (h: TabHit) => {
    setPicked(h);
    setError(null);
    if (details[h.path]) return;
    api.tabsiteDetails(h.path).then(
      (d) => setDetails((m) => ({ ...m, [h.path]: d })),
      () => setDetails((m) => ({ ...m, [h.path]: "failed" })),
    );
  };

  const bring = () => {
    if (!picked || importing) return;
    setImporting(true);
    setError(null);
    api.tabsiteImport(id, picked).then(
      (r) => {
        setImporting(false);
        setDone(r);
        onImported(r);
      },
      (e) => {
        setImporting(false);
        setError(errorText(e));
      },
    );
  };

  const d = picked ? details[picked.path] : undefined;
  const info = d && d !== "failed" ? d : null;
  const unreadable = !!info && !!info.fileType && !readable(info.fileType);

  return (
    <Sheet label={t("Find a tab")} onClose={importing ? () => {} : onClose} className="tab-search" wide>
      <header className="sheet-head">
        <h2>{t("Find a tab")}</h2>
        <button className="quiet icon close" onClick={onClose} disabled={importing} aria-label={t("Close")} title={t("Close (Esc)")}>
          <CloseIcon />
        </button>
      </header>

      {done ? (
        <div className="tab-done">
          <p>
            {t("“{song}” by {artist} is now this song's tablature.", { song: picked?.song ?? "", artist: picked?.artist ?? "" })}{" "}
            {done.matched > 0
              ? t("{matched} of its {tracks} parts were matched to the stems.", { matched: done.matched, tracks: done.tracks })
              : t("None of its parts clearly matched a stem; each lane shows the closest one.")}
          </p>
          {done.cost > 0.45 && <p className="hint bad">{t("It doesn't follow the recording closely: it may be another version of the song.")}</p>}
          <p className="note">{t("Your old tablature is one undo away (⌘Z), or use Start over.")}</p>
          <div className="tab-search-actions">
            <button className="primary" onClick={onClose}>
              {t("Done")}
            </button>
          </div>
        </div>
      ) : (
        <>
          <form
            className="tab-search-form"
            onSubmit={(e) => {
              e.preventDefault();
              search();
            }}
          >
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("Song name, or artist - song")}
              aria-label={t("Song name, or artist - song")}
              autoFocus
            />
            <button type="submit" disabled={searching || !query.trim()}>
              {searching ? t("Searching…") : t("Search")}
            </button>
          </form>

          <div className="tab-results" role="listbox" aria-label={t("Tabs found")}>
            {hits === null ? (
              searching && <p className="note">{t("Searching…")}</p>
            ) : hits.length === 0 ? (
              <p className="note">{t("Nothing found. Try the song's name alone, spelled out.")}</p>
            ) : (
              hits.map((h) => (
                <button
                  key={h.path}
                  role="option"
                  aria-selected={picked?.path === h.path}
                  className={`tab-hit${picked?.path === h.path ? " on" : ""}`}
                  onClick={() => pick(h)}
                  onDoubleClick={() => canImport && bring()}
                >
                  <span className="tab-hit-song">{h.song}</span>
                  <span className="tab-hit-artist">{h.artist}</span>
                </button>
              ))
            )}
          </div>

          {picked && (
            <div className="tab-picked">
              <div className="tab-facts">
                {d === undefined ? (
                  <span className="note">{t("Looking it up…")}</span>
                ) : info ? (
                  <>
                    <span>{info.fileType.toUpperCase()}</span>
                    {info.size && <span>{info.size}</span>}
                    {info.downloads && <span>{t("{n} downloads", { n: info.downloads })}</span>}
                    {info.rating && <span>{info.rating}</span>}
                  </>
                ) : null}
                <button className="link" onClick={() => api.tabsiteOpen(SITE_URL + picked.path.replace(/^\//, "")).catch(() => {})}>
                  {t("Open its page")}
                </button>
              </div>
              {unreadable && <p className="hint bad">{t("This one is a newer Guitar Pro file (6–8), which can't be read yet. Pick a GP3, GP4 or GP5.")}</p>}
              {!canImport && <p className="hint">{t("Show the notes of a guitar or bass stem first: they're needed to line the tab up with the recording.")}</p>}
            </div>
          )}

          {error && <p className="hint bad">{error}</p>}

          <div className="tab-search-actions">
            <p className="tab-credit">
              {t("Tabs are shared by the users of")}{" "}
              <button className="link" onClick={() => api.tabsiteOpen(SITE_URL).catch(() => {})}>
                gprotab.net
              </button>{" "}
              {t("for personal study. The source stays with the tab.")}
            </p>
            <button className="primary" disabled={!picked || importing || unreadable || !canImport} onClick={bring}>
              {importing ? t("Lining it up…") : t("Use this tab")}
            </button>
          </div>
        </>
      )}
    </Sheet>
  );
}
