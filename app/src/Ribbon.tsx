// The song's sections as a strip across the top of the score: each as wide as it lasts, the one
// playing marked, the looped one outlined. Clicking a section loops it (again: stops looping).
import { t } from "./i18n";

export type RibbonItem = { label: string; start: number; end: number };

type Props = {
  items: RibbonItem[];
  duration: number;
  position: number;
  loop: { start: number; end: number; on: boolean } | null;
  onPick: (item: RibbonItem) => void;
};

export function Ribbon({ items, duration, position, loop, onPick }: Props) {
  if (!items.length || duration <= 0) return null;
  const looped = (it: RibbonItem) => !!loop?.on && Math.abs(loop.start - it.start) < 0.05 && Math.abs(loop.end - it.end) < 0.05;
  return (
    <div className="ribbon" role="group" aria-label={t("Sections")}>
      {items.map((it, i) => {
        const now = position >= it.start && position < it.end;
        const f = now ? (position - it.start) / Math.max(0.01, it.end - it.start) : 0;
        return (
          <button
            key={`${i}-${it.start}`}
            className={`seg${now ? " now" : ""}${looped(it) ? " looped" : ""}`}
            style={{ flexGrow: Math.max(0.01, it.end - it.start) }}
            onClick={() => onPick(it)}
            title={looped(it) ? t("Stop looping {name}", { name: it.label }) : t("Loop {name}", { name: it.label })}
          >
            <span>{it.label}</span>
            {now && <i className="seg-head" style={{ left: `${f * 100}%` }} />}
          </button>
        );
      })}
    </div>
  );
}
