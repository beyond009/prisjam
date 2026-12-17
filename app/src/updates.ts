// Whether a newer Prisjam is out: the latest release on GitHub, asked from the page (so it goes
// through the system's proxy) at most every few hours, and remembered between runs. Nothing is
// downloaded or installed: the notice links to the release.
import { getVersion } from "@tauri-apps/api/app";

const REPO = "beyond009/prisjam";
export const RELEASES = `https://github.com/${REPO}/releases`;
const CHECKED = "prisjam.updateChecked"; // when we last asked (ms)
const LATEST = "prisjam.updateLatest"; // the latest version seen, "0.1.6"
const SKIPPED = "prisjam.updateSkipped"; // a version the user chose to skip
const OFF = "prisjam.updateCheck"; // "off" to never ask
const EVERY = 6 * 3600 * 1000;

export type Update = { version: string; current: string; url: string };

export const updateChecksOn = () => localStorage.getItem(OFF) !== "off";
export function setUpdateChecks(on: boolean) {
  if (on) localStorage.removeItem(OFF);
  else localStorage.setItem(OFF, "off");
}
export const skipUpdate = (version: string) => localStorage.setItem(SKIPPED, version);

/** Compares dotted versions ("0.1.10" > "0.1.9"); a leading "v" is ignored. */
export function newer(a: string, b: string): boolean {
  const p = (v: string) => v.replace(/^v/, "").split(/[.-]/).map((x) => parseInt(x, 10) || 0);
  const [x, y] = [p(a), p(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  }
  return false;
}

/** This app's version, or null outside the app. */
export async function appVersion(): Promise<string | null> {
  if (!("__TAURI_INTERNALS__" in window)) return null;
  try {
    return (await getVersion()) || null;
  } catch {
    return null;
  }
}

/** A newer version to tell about, if there is one and it wasn't skipped; asks GitHub only when
 * the last answer is old. Quiet on any failure (offline, rate limited). */
export async function checkForUpdate(): Promise<Update | null> {
  if (!updateChecksOn()) return null;
  const current = await appVersion();
  if (!current) return null;
  if (Date.now() - Number(localStorage.getItem(CHECKED) ?? 0) > EVERY) {
    try {
      const r = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, { headers: { Accept: "application/vnd.github+json" } });
      if (r.ok) {
        const j = (await r.json()) as { tag_name?: string; draft?: boolean; prerelease?: boolean };
        if (j.tag_name && !j.draft && !j.prerelease) localStorage.setItem(LATEST, j.tag_name.replace(/^v/, ""));
        localStorage.setItem(CHECKED, String(Date.now()));
      }
    } catch {
      // offline: try again next time
    }
  }
  const latest = localStorage.getItem(LATEST);
  if (!latest || !newer(latest, current) || localStorage.getItem(SKIPPED) === latest) return null;
  return { version: latest, current, url: `${RELEASES}/tag/v${latest}` };
}
