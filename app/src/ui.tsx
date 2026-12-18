// Small shared pieces: popovers, sheets, icons.
import { useEffect, useRef } from "react";

export function Popover({
  onClose,
  anchor,
  className,
  label,
  style,
  children,
}: {
  onClose: () => void;
  /** Selector of the button that toggles it, so clicking that button doesn't close and reopen it. */
  anchor: string;
  className?: string;
  label?: string;
  /** For a popover placed by its opener (e.g. fixed beside a scrolling panel). */
  style?: React.CSSProperties;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      const t = e.target as HTMLElement;
      if (!ref.current?.contains(t) && !t.closest(anchor)) onClose();
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("pointerdown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [onClose, anchor]);
  return (
    <div className={`popover ${className ?? ""}`} ref={ref} role="dialog" aria-label={label} style={style}>
      {children}
    </div>
  );
}

export function Sheet({
  label,
  onClose,
  children,
  wide,
  className,
}: {
  label: string;
  onClose: () => void;
  children: React.ReactNode;
  wide?: boolean;
  className?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    ref.current?.focus(); // keyboard users tab on from here; no focus ring on open
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && close.current();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <div className="sheet-backdrop" onPointerDown={onClose}>
      <div
        ref={ref}
        className={`sheet${wide ? " wide" : ""}${className ? ` ${className}` : ""}`}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={label}
        onPointerDown={(e) => e.stopPropagation()}
      >
        {children}
      </div>
    </div>
  );
}

export const PlayIcon = () => (
  <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
    <path d="M7 4.5v15l12.5-7.5z" fill="currentColor" />
  </svg>
);
export const PauseIcon = () => (
  <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
    <path d="M6.5 4.5h4v15h-4zM13.5 4.5h4v15h-4z" fill="currentColor" />
  </svg>
);
export const PlusIcon = () => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
    <path d="M7.25 2.5h1.5v4.75h4.75v1.5H8.75v4.75h-1.5V8.75H2.5v-1.5h4.75z" fill="currentColor" />
  </svg>
);
export const MinusIcon = () => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
    <path d="M2.5 7.25h11v1.5h-11z" fill="currentColor" />
  </svg>
);
export const MoreIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
    <circle cx="3.5" cy="8" r="1.4" fill="currentColor" />
    <circle cx="8" cy="8" r="1.4" fill="currentColor" />
    <circle cx="12.5" cy="8" r="1.4" fill="currentColor" />
  </svg>
);
export const LoopIcon = () => (
  <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
    <path
      d="M4.5 4.5h6.25a3.25 3.25 0 0 1 0 6.5H9.5V9.5h1.25a1.75 1.75 0 0 0 0-3.5H4.5v1.75L1.75 5.25 4.5 2.75zM11.5 11.5H5.25a3.25 3.25 0 0 1 0-6.5h.25v1.5h-.25a1.75 1.75 0 0 0 0 3.5h6.25V8.25l2.75 2.5-2.75 2.5z"
      fill="currentColor"
    />
  </svg>
);
/** A speech bubble with an exclamation mark: report a problem. */
export const FeedbackIcon = () => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
    <path
      d="M3.5 2h9A1.5 1.5 0 0 1 14 3.5v6.5a1.5 1.5 0 0 1-1.5 1.5H8.2L5 14v-2.5H3.5A1.5 1.5 0 0 1 2 10V3.5A1.5 1.5 0 0 1 3.5 2zm3.75 2.2v3.6h1.5V4.2zm0 4.6v1.5h1.5V8.8z"
      fill="currentColor"
      fillRule="evenodd"
    />
  </svg>
);

export const GearIcon = () => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
    <path
      d="M6.9 1.5h2.2l.35 1.75c.4.15.77.36 1.1.62l1.7-.57 1.1 1.9-1.35 1.18a4.6 4.6 0 0 1 0 1.24l1.35 1.18-1.1 1.9-1.7-.57c-.33.26-.7.47-1.1.62L9.1 14.5H6.9l-.35-1.75a4.6 4.6 0 0 1-1.1-.62l-1.7.57-1.1-1.9L4 9.62a4.6 4.6 0 0 1 0-1.24L2.65 7.2l1.1-1.9 1.7.57c.33-.26.7-.47 1.1-.62zM8 6a2 2 0 1 0 0 4 2 2 0 0 0 0-4z"
      fill="currentColor"
      fillRule="evenodd"
    />
  </svg>
);

export const SpeedIcon = () => (
  <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M2.6 11.5a5.75 5.75 0 1 1 10.8 0" />
    <path d="M8 9.5l2.6-3" />
    <circle cx="8" cy="9.6" r="0.9" fill="currentColor" stroke="none" />
  </svg>
);
export const PitchIcon = () => (
  <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M6.5 12.2V3.2l6-1.4v8.9" />
    <circle cx="4.8" cy="12.2" r="1.8" fill="currentColor" stroke="none" />
    <circle cx="10.8" cy="10.7" r="1.8" fill="currentColor" stroke="none" />
  </svg>
);
export const MetronomeIcon = () => (
  <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" strokeLinecap="round">
    <path d="M5.8 2h4.4l2.6 12H3.2z" />
    <path d="M8 10.5l3.6-6.5" />
  </svg>
);

/** A row of mutually exclusive choices with a thumb that slides to the chosen one. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: [T, string][];
  onChange: (v: T) => void;
  label: string;
}) {
  const i = Math.max(0, options.findIndex(([v]) => v === value));
  return (
    <div className="segmented" role="radiogroup" aria-label={label} style={{ ["--n" as string]: options.length, ["--i" as string]: i }}>
      <span className="segmented-thumb" aria-hidden="true" />
      {options.map(([v, text]) => (
        <button key={v} role="radio" aria-checked={v === value} className={v === value ? "on" : ""} onClick={() => onChange(v)}>
          {text}
        </button>
      ))}
    </div>
  );
}

export function Switch({ checked, onChange, label }: { checked: boolean; onChange: (on: boolean) => void; label: string }) {
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={checked} aria-label={label} onChange={(e) => onChange(e.target.checked)} />
      <span className="switch-track" aria-hidden="true" />
    </label>
  );
}

const stroke = { fill: "none", stroke: "currentColor", strokeWidth: 1.5, strokeLinecap: "round", strokeLinejoin: "round" } as const;
export const CloseIcon = () => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" {...stroke}>
    <path d="M4 4l8 8M12 4l-8 8" />
  </svg>
);
export const AppearanceIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <circle cx="8" cy="8" r="5.75" />
    <path d="M8 2.25a5.75 5.75 0 0 1 0 11.5z" fill="currentColor" stroke="none" />
  </svg>
);
export const StemsIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M2.5 4h11M2.5 8h7M2.5 12h9" />
  </svg>
);
export const PedalIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <rect x="2" y="7.5" width="12" height="6" rx="1.75" />
    <path d="M8 7.5V5.25" />
    <circle cx="8" cy="3.75" r="1.5" />
  </svg>
);
export const ModelIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M8 1.75l5.5 3v6.5L8 14.25l-5.5-3v-6.5z" />
    <path d="M2.5 4.75L8 7.75l5.5-3M8 7.75v6.5" />
  </svg>
);
export const UndoIcon = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M9 14 4 9l5-5" />
    <path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11" />
  </svg>
);
export const RedoIcon = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m15 14 5-5-5-5" />
    <path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13" />
  </svg>
);
export const PencilIcon = () => (
  <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M4 20h4L19 9a2.8 2.8 0 0 0-4-4L4 16v4Z" />
    <path d="m13.5 6.5 4 4" />
  </svg>
);
export const RestartIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M3.5 3v10" />
    <path d="M12.5 3.5L6 8l6.5 4.5z" />
  </svg>
);
export const FoldIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <rect x="2" y="2.75" width="12" height="10.5" rx="2" />
    <path d="M6 2.75v10.5M10.5 6.25L8.75 8l1.75 1.75" />
  </svg>
);
export const KnobsIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M3 2.5v11M8 2.5v11M13 2.5v11" />
    <circle cx="3" cy="10" r="1.6" fill="var(--raised)" />
    <circle cx="8" cy="5.5" r="1.6" fill="var(--raised)" />
    <circle cx="13" cy="8.5" r="1.6" fill="var(--raised)" />
  </svg>
);
export const SoundIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M2.5 6.25h2.25L8 3.5v9L4.75 9.75H2.5z" />
    <path d="M10.5 5.75a3.2 3.2 0 0 1 0 4.5M12.5 3.75a6 6 0 0 1 0 8.5" />
  </svg>
);
export const TrashIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M2.75 4.25h10.5M6.25 4.25V2.75h3.5v1.5M4 4.25l.6 8.6a1 1 0 0 0 1 .9h4.8a1 1 0 0 0 1-.9l.6-8.6" />
  </svg>
);
export const SparkleIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M7 2.5l1.1 3.4L11.5 7 8.1 8.1 7 11.5 5.9 8.1 2.5 7l3.4-1.1z" />
    <path d="M12.25 10.5v3M10.75 12h3" />
  </svg>
);
export const SplitIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M2 8h4.5M6.5 8c2 0 2-4.5 4.5-4.5H14M6.5 8c2 0 2 4.5 4.5 4.5H14M9.5 8H14" />
  </svg>
);

export const ExportIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M8 2.5v7.5M4.75 6.75 8 10l3.25-3.25M3 13.5h10" />
  </svg>
);

export const SongsIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M6 12.5V3.5l7-1.5v9" />
    <circle cx="4.2" cy="12.5" r="1.8" />
    <circle cx="11.2" cy="11" r="1.8" />
  </svg>
);

export const TabsIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <path d="M2.5 4h11M2.5 7h11M2.5 10h11M2.5 13h11" />
    <path d="M5.5 2.5v3M9.5 8.5v3M7 5.5v3" />
  </svg>
);

export const SearchIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
    <circle cx="7" cy="7" r="4.25" />
    <path d="M10.25 10.25 13.5 13.5" />
  </svg>
);

/** Six little level bars in the stem colours. They bob while `live`. */
export function StemBars({ live = true }: { live?: boolean }) {
  return (
    <span className={`stem-bars${live ? " live" : ""}`} aria-hidden="true">
      {["drums", "bass", "vocals", "guitar", "piano", "other"].map((s, i) => (
        <span key={s} style={{ ["--c" as string]: `var(--s-${s})`, ["--d" as string]: `${i * -0.23}s` }} />
      ))}
    </span>
  );
}
