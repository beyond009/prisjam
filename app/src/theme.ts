// Light or dark (styles.css: :root is light, :root[data-theme="dark"] is dark).
// "system" follows the macOS appearance, live.
import { useEffect, useState } from "react";

export type Appearance = "system" | "light" | "dark";
const KEY = "prisjam.appearance";
const EVENT = "prisjam-theme";
const media = window.matchMedia("(prefers-color-scheme: dark)");

export function getAppearance(): Appearance {
  const v = localStorage.getItem(KEY);
  return v === "light" || v === "dark" ? v : "system";
}

export function setAppearance(a: Appearance) {
  if (a === "system") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, a);
  applyAppearance();
}

export function applyAppearance() {
  const a = getAppearance();
  const dark = a === "dark" || (a === "system" && media.matches);
  if (dark) document.documentElement.dataset.theme = "dark";
  else delete document.documentElement.dataset.theme;
  window.dispatchEvent(new Event(EVENT));
}

media.addEventListener("change", () => getAppearance() === "system" && applyAppearance());

/** Changes whenever the theme does, so canvas drawings that read theme colours redraw. */
export function useThemeVersion(): number {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((x) => x + 1);
    window.addEventListener(EVENT, on);
    return () => window.removeEventListener(EVENT, on);
  }, []);
  return n;
}
