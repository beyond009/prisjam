// The tab library: a page of its own for finding tabs on gprotab.net (its most popular and most
// recent, any search, an artist's whole list) and keeping your own: downloaded or added from
// disk, looked at as a page, printed, or laid onto a song. Where each tab came from is shown.
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { api, errorText, type LocalTab, type TabArtist, type TabDetails, type TabHit, type TabHome, type TabImported } from "./api";
import { t } from "./i18n";
import type { Score } from "./score";
import { ScorePage } from "./ScorePage";
import { PlusIcon, SearchIcon } from "./ui";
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

type Tab = "popular" | "recent" | "mine" | "found" | "artist";
type Song = { id: string; title: string };

type Props = {
  songs: Song[];
  /** The song a tab went into, with what happened. */
  onUsed: (song: string, r: TabImported) => void;
  onError: (msg: string) => void;
  /** Frees the player for a tab (the song in it is paused and let go). */
  takePlayer: () => Promise<void>;
};

export function TabLibrary({ songs, onUsed, onError, takePlayer }: Props) {
  const [tab, setTab] = useKept<Tab>("tab", "popular");
  const [home, setHome] = useKept<TabHome | null>("home", null);
  const [homeFailed, setHomeFailed] = useState<string | null>(null);
  const [mine, setMine] = useKept<LocalTab[]>("mine", []);
  const [query, setQuery] = useKept("query", "");
  const [found, setFound] = useKept<{ q: string; tabs: TabHit[]; artists: TabArtist[] } | null>("found", null);
  const [searching, setSearching] = useState(false);
  const [artist, setArtist] = useKept<{ a: TabArtist; tabs: TabHit[] | null } | null>("artist", null);
  const [picked, setPicked] = useKept<TabHit | null>("picked", null);
  const [pickedMine, setPickedMine] = useKept<string | null>("pickedMine", null);
  const [details, setDetails] = useKept<Record<string, TabDetails | "failed">>("details", {});
  const [busy, setBusy] = useState<string | null>(null);
  const [filter, setFilter] = useKept("filter", "");
  const [viewing, setViewing] = useState<{ tab: LocalTab; score: Score; track: number } | null>(null);
  /** The tab in the player: its bars as played. */
  const [played, setPlayed] = useState<{ id: string; timeline: { bar: number; times: number[] }[]; tracks: string[] } | null>(null);
  const [muted, setMuted] = useState<boolean[]>([]);
  const [speed, setSpeedValue] = useState(1);
  const transport = useTransport(!!played && !!viewing);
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
    setBusy(lt.id);
    api.tablibScore(lt.id).then(
      (score) => {
        setBusy(null);
        setViewing({ tab: lt, score, track: 0 });
        setPlayed(null);
        setSpeedValue(1);
        takePlayer()
          .then(() => api.tablibLoad(lt.id))
          .then((l) => {
            transport.reset(l.duration);
            transport.setSpeed(1);
            setMuted(l.tracks.map(() => false));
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

  // space plays and pauses while a tab is open
  useEffect(() => {
    if (!viewing || !played) return;
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (e.code !== "Space" || el.closest("input, select, textarea")) return;
      e.preventDefault();
      transport.toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [viewing, played, transport.toggle]);

  const close = () => {
    if (transport.status.playing) transport.pause();
    setViewing(null);
  };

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
    const fmt = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
    const controls = (
      <div className="tab-transport">
        <button className="primary play" disabled={!played} onClick={() => transport.toggle()} aria-label={transport.status.playing ? t("Pause") : t("Play")}>
          {!played ? "…" : transport.status.playing ? "❚❚" : "▶"}
        </button>
        <span className="tab-time">
          {fmt(transport.position)} / {fmt(transport.status.duration)}
        </span>
        <select
          value={speed}
          aria-label={t("Speed")}
          disabled={!played}
          onChange={(e) => {
            const v = Number(e.target.value);
            setSpeedValue(v);
            transport.setSpeed(v);
            api.tempoPitch(v, 0).catch(() => {});
          }}
        >
          {[0.5, 0.6, 0.7, 0.8, 0.9, 1].map((v) => (
            <option key={v} value={v}>
              {Math.round(v * 100)}%
            </option>
          ))}
        </select>
        {played &&
          played.tracks.length > 1 &&
          played.tracks.map((name, i) => (
            <label key={i} className="tab-mute" title={t("Hear this part")}>
              <input
                type="checkbox"
                checked={!muted[i]}
                onChange={() => {
                  const m = muted.map((x, j) => (j === i ? !x : x));
                  setMuted(m);
                  api.setStem(i, 1, m[i], false).catch(() => {});
                }}
              />
              {name || t("Track {n}", { n: i + 1 })}
            </label>
          ))}
      </div>
    );
    return (
      <ScorePage
        score={viewing.score}
        track={viewing.track}
        onTrack={(i) => setViewing((v) => (v ? { ...v, track: i } : v))}
        position={played ? transport.position : -1}
        playing={transport.status.playing}
        sel={null}
        onSelect={(s) => seekBar(s.bar, s.tick)}
        onClose={close}
        timeline={tl}
        extra={controls}
        closeLabel={t("Back to the tabs")}
        onPrint={() => api.printPage().catch((e) => onError(errorText(e)))}
      />
    );
  }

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

  const siteList = (
    <div className="tablib-list" role="listbox" aria-label={t("Tabs")}>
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
      {(tab === "popular" || tab === "recent") && !home && <p className="note">{homeFailed ?? t("Loading…")}</p>}
      {tab === "found" && searching && <p className="note">{t("Searching…")}</p>}
      {tab === "found" && !searching && found && !found.tabs.length && !found.artists.length && (
        <p className="note">{t("Nothing found. Try the song's name alone, or the artist's name.")}</p>
      )}
      {tab === "artist" && artist && artist.tabs === null && <p className="note">{t("Loading…")}</p>}
      {hits.map((h) => (
        <div key={h.path} role="option" aria-selected={picked?.path === h.path} className={`tablib-row${picked?.path === h.path ? " on" : ""}`} onClick={() => pick(h)}>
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
            <span />
          )}
          <span className="tablib-state">{local.has(h.path) ? "✓" : ""}</span>
        </div>
      ))}
    </div>
  );

  const siteDetail = picked && (
    <aside className="tablib-detail">
      <h2>{picked.song}</h2>
      <button className="link" onClick={() => openArtist(artistOf(picked))}>
        {picked.artist}
      </button>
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
      </div>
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
        <button className="quiet" onClick={() => api.tabsiteOpen(SITE_URL + picked.path.replace(/^\//, "")).catch(() => {})}>
          {t("Open its page")}
        </button>
      </div>
      {pickedLocal && <p className="note">{t("In your tabs.")}</p>}
    </aside>
  );

  const mineList = (
    <div className="tablib-list">
      <div className="tablib-filter">
        <input type="search" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t("Filter your tabs")} aria-label={t("Filter your tabs")} />
      </div>
      {!mine.length && <p className="note">{t("Tabs you download or add from your computer are kept here.")}</p>}
      {shownMine.map((m) => (
        <div
          key={m.id}
          role="option"
          aria-selected={pickedMine === m.id}
          className={`tablib-row${pickedMine === m.id ? " on" : ""}`}
          onClick={() => setPickedMine(m.id)}
          onDoubleClick={() => view(m)}
        >
          <span className="tablib-song">{m.title}</span>
          <span className="tablib-artist muted">{m.artist}</span>
          <span className="tablib-state">{m.kind.toUpperCase()}</span>
        </div>
      ))}
    </div>
  );

  const mineDetail = mineTab && (
    <aside className="tablib-detail">
      <h2>{mineTab.title}</h2>
      <p className="muted">{mineTab.artist}</p>
      <div className="tab-facts">
        <span>{mineTab.kind.toUpperCase()}</span>
        <span>{t("{n} bars", { n: mineTab.bars })}</span>
        <span>{new Date(mineTab.addedAt * 1000).toLocaleDateString()}</span>
      </div>
      {mineTab.tracks.length > 0 && <p className="tablib-tracks">{mineTab.tracks.join(" · ")}</p>}
      <p className="note">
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
      <div className="tablib-actions">
        <button className="primary" disabled={busy === mineTab.id} onClick={() => view(mineTab)}>
          {t("Open")}
        </button>
        <button className="quiet" onClick={() => api.tablibReveal(mineTab.id).catch((e) => onError(errorText(e)))}>
          {t("Show in Finder")}
        </button>
        <button className="quiet danger" onClick={() => remove(mineTab)}>
          {t("Remove")}
        </button>
      </div>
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
      </header>
      <nav className="tablib-tabs" role="tablist">
        {(
          [
            ["popular", t("Popular")],
            ["recent", t("New")],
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
      <div className="tablib-body">
        {tab === "mine" ? mineList : siteList}
        {tab === "mine" ? mineDetail || <aside className="tablib-detail empty" /> : siteDetail || <aside className="tablib-detail empty" />}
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
