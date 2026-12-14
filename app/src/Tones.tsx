// The amps and cabinets a rig borrows: neural amp captures (.nam) and cabinet impulse responses,
// brought in from a file or picked on TONE3000 (tones.rs, tone3000.rs). A picker lists them,
// TONE3000's grouped under their tone with its creator and licence (as TONE3000 asks), and
// opens TONE3000's own select page in the browser to find more.
import { ask, open } from "@tauri-apps/plugin-dialog";
import { createPortal } from "react-dom";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { api, errorText, type Tone, type Tone3000Status } from "./api";
import { lang, t } from "./i18n";
import { CloseIcon } from "./ui";

/* ---------------------------------------------------------------- the list, shared */

let cache: Tone[] | null = null;
const subs = new Set<(l: Tone[]) => void>();
function publish(l: Tone[]) {
  cache = l;
  subs.forEach((f) => f(l));
}
export async function refreshTones() {
  publish(await api.tonesList());
}

/** The tones, kept fresh across every picker and face. */
export function useTones(): Tone[] {
  const [list, setList] = useState<Tone[]>(cache ?? []);
  useEffect(() => {
    subs.add(setList);
    if (!cache) refreshTones().catch(() => {});
    return () => void subs.delete(setList);
  }, []);
  return list;
}

export function useTone(id: string | undefined): Tone | undefined {
  const list = useTones();
  return id ? list.find((x) => x.id === id) : undefined;
}

const LICENSES: Record<string, string> = {
  t3k: "TONE3000 licence",
  "cc-by": "CC BY",
  "cc-by-sa": "CC BY-SA",
  "cc-by-nc": "CC BY-NC",
  "cc-by-nc-sa": "CC BY-NC-SA",
  "cc-by-nd": "CC BY-ND",
  "cc-by-nc-nd": "CC BY-NC-ND",
  cco: "CC0",
};
export const licenseName = (l: string | null | undefined) => (l ? (LICENSES[l] ? t(LICENSES[l]) : l) : "");

export function openTone3000(url = "https://www.tone3000.com") {
  api.tone3000Open(url).catch(() => {});
}

/** "Powered by TONE3000", linked, as TONE3000 asks wherever its tones are offered. */
export function PoweredBy() {
  return (
    <button className="t3k-powered" onClick={() => openTone3000()} title="tone3000.com">
      Powered by <b>TONE3000</b>
    </button>
  );
}

/** A tone's name: Prisjam's own are translated. */
export const toneName = (x: Tone) => (x.builtin ? t(x.name) : x.name);

/** Where a tone came from, in a line: Prisjam, its creator on TONE3000, or a file. */
export function toneSource(x: Tone): string {
  if (x.builtin) return t("Comes with Prisjam");
  if (!x.from) return t("From a file");
  return x.from.creator ? t("by {who} on TONE3000", { who: x.from.creator }) : "TONE3000";
}

/* ---------------------------------------------------------------- the picker */

type PickerProps = {
  kind: "amp" | "ir";
  current?: string;
  /** The button that opened it: the picker sits above it. */
  opener: HTMLElement | null;
  onPick: (tone: Tone) => void;
  onClose: () => void;
};

/** Where a popover fixed above `el` goes, kept on screen. */
function placeAbove(el: HTMLElement | null, width: number): CSSProperties {
  if (!el) return { left: 16, bottom: 120, width };
  const r = el.getBoundingClientRect();
  const left = Math.min(Math.max(8, r.left + r.width / 2 - width / 2), window.innerWidth - width - 8);
  // above the opener, no taller than the room there
  return { left, bottom: window.innerHeight - r.top + 10, width, maxHeight: Math.min(560, r.top - 22) };
}

export function TonePicker({ kind, current, opener, onPick, onClose }: PickerProps) {
  const all = useTones();
  const list = all.filter((x) => x.kind === kind);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<Tone3000Status | null>(null);
  const [asking, setAsking] = useState(false);
  const [key, setKey] = useState("");
  const ref = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties>(() => placeAbove(opener, 380));
  useLayoutEffect(() => setStyle(placeAbove(opener, 380)), [opener]);

  useEffect(() => {
    api.tone3000Status().then(setStatus, () => {});
  }, []);
  useEffect(() => {
    const down = (e: PointerEvent) => {
      const el = e.target as Node;
      if (!ref.current?.contains(el) && !opener?.contains(el)) onClose();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // the picker closes, not the drawer behind it
      e.stopImmediatePropagation();
      onClose();
    };
    window.addEventListener("pointerdown", down);
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("pointerdown", down);
      window.removeEventListener("keydown", key, true);
    };
  }, [onClose, opener]);

  const choose = async (x: Tone) => {
    setError(null);
    if (x.file) return onPick(x);
    setBusy(x.id);
    try {
      const got = await api.tonesFetch(x.id);
      await refreshTones();
      onPick(got);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const importFile = async () => {
    setError(null);
    const picked = await open({
      multiple: true,
      filters: kind === "amp" ? [{ name: t("Amp capture"), extensions: ["nam"] }] : [{ name: t("Impulse response"), extensions: ["wav", "aif", "aiff", "flac"] }],
    });
    const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (!paths.length) return;
    setBusy("import");
    try {
      const got = await api.tonesImport(paths);
      await refreshTones();
      const mine = got.filter((x) => x.kind === kind);
      if (mine.length === 1) onPick(mine[0]);
      else if (got.length && !mine.length) setError(kind === "amp" ? t("That's an impulse response: choose it on the cabinet.") : t("That's an amp capture: choose it on the amp."));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const find = async () => {
    setError(null);
    if (!status?.hasKey) return setAsking(true);
    setBusy("t3k");
    setStatus((s) => s && { ...s, picking: true });
    try {
      const got = await api.tone3000Pick(kind === "ir", lang());
      await refreshTones();
      if (got.length === 1 && got[0].file) onPick(got[0]);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
      api.tone3000Status().then(setStatus, () => {});
    }
  };

  const saveKey = async () => {
    setError(null);
    try {
      await api.tone3000SetKey(key);
      setAsking(false);
      setStatus(await api.tone3000Status());
    } catch (e) {
      setError(errorText(e));
    }
  };

  const remove = async (x: Tone) => {
    const sure = await ask(t("{name} is deleted from Prisjam. Parts that play through it go back to their preset.", { name: toneName(x) }), {
      title: t("Remove this tone?"),
      kind: "warning",
      okLabel: t("Remove"),
      cancelLabel: t("Cancel"),
    });
    if (!sure) return;
    await api.tonesRemove(x.id).catch((e) => setError(errorText(e)));
    await refreshTones();
  };

  // TONE3000's grouped under their tone; files on their own
  const groups: { key: string; head?: Tone; items: Tone[] }[] = [];
  for (const x of list) {
    const k = x.builtin ? "builtin" : x.from ? `t3k-${x.from.toneId}` : "files";
    let g = groups.find((g) => g.key === k);
    if (!g) groups.push((g = { key: k, head: x.from ? x : undefined, items: [] }));
    g.items.push(x);
  }
  // Prisjam's first, then TONE3000's, then files
  const rank = (k: string) => (k === "builtin" ? 0 : k === "files" ? 2 : 1);
  groups.sort((a, b) => rank(a.key) - rank(b.key));

  return createPortal(

    <div className="tone-picker" ref={ref} style={style} role="dialog" aria-label={kind === "amp" ? t("Amp captures") : t("Cabinet impulse responses")}>
      <header>
        <h4>{kind === "amp" ? t("Amp captures") : t("Cabinet impulse responses")}</h4>
        <PoweredBy />
        <button className="icon quiet" onClick={onClose} aria-label={t("Close")}>
          <CloseIcon />
        </button>
      </header>
      <div className="tone-list">
        {!list.length && (
          <p className="tone-empty">
            {kind === "amp"
              ? t("No captures yet. Find one on TONE3000, or bring in a .nam file you have.")
              : t("No impulse responses yet. Find one on TONE3000, or bring in a .wav file you have.")}
          </p>
        )}
        {groups.map((g) => (
          <section key={g.key} className="tone-group">
            {g.head?.from ? (
              <div className="tone-group-head">
                <button className="link" onClick={() => g.head?.from?.url && openTone3000(g.head.from.url)} title={t("Open on TONE3000")}>
                  {g.head.from.title}
                </button>
                <span>
                  {toneSource(g.head)}
                  {g.head.from.license ? `, ${licenseName(g.head.from.license)}` : ""}
                </span>
              </div>
            ) : (
              <div className="tone-group-head">
                <span>{g.key === "builtin" ? t("Comes with Prisjam") : t("Your files")}</span>
                {g.key === "builtin" && <span className="tone-credit">{t("from TONE3000's open-source library (MIT)")}</span>}
              </div>
            )}
            {g.items.map((x) => (
              <div key={x.id} className={`tone-row${x.id === current ? " on" : ""}`}>
                <button className="tone-choose" onClick={() => choose(x)} disabled={!!busy} aria-pressed={x.id === current}>
                  <span className="tone-name">{toneName(x)}</span>
                  <span className="tone-meta">
                    {busy === x.id ? t("Downloading…") : !x.file ? t("Downloads when chosen") : x.includesCab ? t("Cabinet included") : x.from?.size && x.from.size !== "standard" ? x.from.size : ""}
                  </span>
                </button>
                {!x.builtin && <button className="icon quiet tone-remove" onClick={() => remove(x)} disabled={!!busy || x.id === current} aria-label={t("Remove {name}", { name: x.name })} title={x.id === current ? t("In use") : t("Remove")}>
                  <CloseIcon />
                </button>}
              </div>
            ))}
          </section>
        ))}
      </div>
      {error && <p className="tone-error">{error}</p>}
      {asking && (
        <div className="t3k-key">
          <p>{t("To pick tones on TONE3000, Prisjam needs an app key. Create a publishable key (it starts with t3k_pub_) under API Keys in your TONE3000 settings, then paste it here.")}</p>
          <div>
            <input value={key} onChange={(e) => setKey(e.target.value)} placeholder="t3k_pub_…" spellCheck={false} autoFocus onKeyDown={(e) => e.key === "Enter" && saveKey()} />
            <button className="primary" disabled={!key.trim()} onClick={saveKey}>
              {t("Save")}
            </button>
          </div>
          <button className="link" onClick={() => openTone3000("https://www.tone3000.com/settings")}>
            {t("Open TONE3000 settings")}
          </button>
        </div>
      )}
      <footer>
        {busy === "t3k" ? (
          <>
            <span className="t3k-wait">{t("Pick a tone in your browser…")}</span>
            <button onClick={() => api.tone3000Cancel()}>{t("Cancel")}</button>
          </>
        ) : (
          <>
            <button className="primary" onClick={find} disabled={!!busy}>
              {t("Find on TONE3000")}
            </button>
            <button onClick={importFile} disabled={!!busy}>
              {busy === "import" ? t("Bringing in…") : t("Import a file…")}
            </button>
          </>
        )}
      </footer>
      {!busy && (status?.signedIn || status?.ownKey) && (
        <div className="t3k-links">
          {status.signedIn && (
            <button className="link" onClick={() => api.tone3000SignOut().then(() => api.tone3000Status().then(setStatus))}>
              {t("Sign out of TONE3000")}
            </button>
          )}
          {status.ownKey && !asking && (
            <button className="link" onClick={() => setAsking(true)}>
              {t("Change app key")}
            </button>
          )}
        </div>
      )}
    </div>,
    document.body,
  );
}
