// The sections strip above the ruler: named parts of the song (intro, verse, solo...).
// Click a section to jump to it, double-click to loop it, drag its left edge to move it.
import { useRef, useState } from "react";
import type { Analysis } from "./api";
import { SECTION_NAMES, sectionAt, snap, type Loop, type Section } from "./practice";
import { t, tn, useLang } from "./i18n";
import { PlusIcon, Popover, SparkleIcon } from "./ui";
import type { View } from "./view";

type Props = {
  sections: Section[];
  view: View;
  width: number;
  duration: number;
  position: number;
  analysis: Analysis | null;
  onSeek: (t: number) => void;
  onLoop: (loop: Loop) => void;
  onChange: (s: Section[]) => void;
  onAdd: () => void;
  /** Find the sections from the music (null until the beats are known). */
  onFind: (() => void) | null;
  finding: boolean;
};

export function SectionsRow({ sections, view, width, duration, position, analysis, onSeek, onLoop, onChange, onAdd, onFind, finding }: Props) {
  useLang();
  const [menu, setMenu] = useState<number | null>(null);
  const [name, setName] = useState("");
  const trackRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ i: number; moved: boolean } | null>(null);
  const current = sectionAt(sections, position);
  const end = view.start + view.span;
  const pct = (t: number) => `${((t - view.start) / view.span) * 100}%`;

  const timeAt = (clientX: number) => {
    const r = trackRef.current!.getBoundingClientRect();
    return view.start + Math.max(0, Math.min(1, (clientX - r.left) / r.width)) * view.span;
  };

  const openMenu = (i: number) => {
    setMenu(i);
    setName(sections[i].label);
  };
  const update = (i: number, patch: Partial<Section>) =>
    onChange(sections.map((s, k) => (k === i ? { ...s, ...patch } : s)).sort((a, b) => a.t - b.t));
  const range = (i: number): [number, number] => [sections[i].t, sections[i + 1]?.t ?? duration];

  return (
    <div className="sections-row">
      <div className="sections-corner">
        <span>{t("Sections")}</span>
        <span className="sections-actions">
          {onFind && (
            <button
              className="quiet icon small"
              onClick={onFind}
              disabled={finding}
              title={t("Find the sections from the music")}
              aria-label={t("Find the sections from the music")}
            >
              <SparkleIcon />
            </button>
          )}
        <button className="quiet icon small" onClick={onAdd} title={t("Mark a section at the playhead (M)")} aria-label={t("Mark a section at the playhead")}>
          <PlusIcon />
        </button>
        </span>
      </div>
      <div className="sections-track" ref={trackRef}>
        {finding && sections.length === 0 && <span className="sections-empty working">{t("Finding the sections…")}</span>}
        {!finding && sections.length === 0 && (
          <span className="sections-empty">
            {tn("Press {key} while listening to mark where the verse, chorus or solo starts.", { key: <kbd>M</kbd> })}
          </span>
        )}
        {sections.map((s, i) => {
          const [a, b] = range(i);
          if (b < view.start || a > end) return null;
          const left = Math.max(a, view.start);
          const w = ((Math.min(b, end) - left) / view.span) * width;
          return (
            <div
              // by place, not by time: a key that changed as the edge is dragged would replace the
              // element under the pointer and lose the drag
              key={i}
              className={`section${i === current ? " current" : ""}${menu === i ? " editing" : ""}`}
              style={{ left: pct(left), width: `${(w / width) * 100}%` }}
            >
              <button
                className="section-body"
                title={t("{label}. Click to jump, double-click to loop, right-click to rename.", { label: s.label })}
                onClick={() => !drag.current?.moved && onSeek(a)}
                onDoubleClick={() => onLoop({ start: a, end: b, on: true })}
                onContextMenu={(e) => {
                  e.preventDefault();
                  openMenu(i);
                }}
              >
                <span className="section-name">{s.label}</span>
              </button>
              {a >= view.start && (
                <span
                  className="section-edge"
                  title={t("Drag to move where this section starts")}
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    e.stopPropagation();
                    e.currentTarget.setPointerCapture(e.pointerId);
                    drag.current = { i, moved: false };
                  }}
                  onPointerMove={(e) => {
                    const d = drag.current;
                    if (!d || !(e.buttons & 1)) return;
                    d.moved = true;
                    const lo = sections[d.i - 1]?.t ?? 0;
                    const hi = sections[d.i + 1]?.t ?? duration;
                    const raw = timeAt(e.clientX);
                    const t = e.altKey ? raw : snap(raw, analysis, (10 / width) * view.span);
                    update(d.i, { t: Math.max(lo + 0.2, Math.min(hi - 0.2, t)) });
                  }}
                  onPointerUp={() => setTimeout(() => (drag.current = null))}
                />
              )}
              <button className="section-more" aria-label={t("Edit {label}", { label: s.label })} onClick={() => openMenu(i)}>
                ⋯
              </button>
              {menu === i && (
                <Popover onClose={() => setMenu(null)} anchor=".section-more" className="section-menu" label={t("Section {label}", { label: s.label })}>
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (name.trim()) update(i, { label: name.trim() });
                      setMenu(null);
                    }}
                  >
                    <input
                      className="text"
                      value={name}
                      autoFocus
                      onFocus={(e) => e.currentTarget.select()}
                      onChange={(e) => setName(e.target.value)}
                      aria-label={t("Section name")}
                    />
                  </form>
                  <div className="name-chips">
                    {SECTION_NAMES.map((n) => (
                      <button
                        key={n}
                        className="quiet"
                        onClick={() => {
                          update(i, { label: t(n) });
                          setMenu(null);
                        }}
                      >
                        {t(n)}
                      </button>
                    ))}
                  </div>
                  <div className="panel-actions">
                    <button
                      onClick={() => {
                        onLoop({ start: a, end: b, on: true });
                        setMenu(null);
                      }}
                    >
                      {t("Loop this section")}
                    </button>
                    <button
                      className="quiet danger"
                      onClick={() => {
                        onChange(sections.filter((_, k) => k !== i));
                        setMenu(null);
                      }}
                    >
                      {t("Remove")}
                    </button>
                  </div>
                </Popover>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
