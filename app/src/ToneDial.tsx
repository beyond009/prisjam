// The button beside a modelled part's sound that opens its rig (Rig.tsx). The rig starts from the
// part's preset; every change re-renders the part, so changes are sent once the hand rests (by
// the caller).
import { useEffect, useState, type ReactNode } from "react";
import { api, type Rig } from "./api";
import { t } from "./i18n";
import { RigDrawer } from "./Rig";
import { KnobsIcon } from "./ui";

let presets: Promise<{ id: string; rig: Rig }[]> | null = null;
export const rigPresets = () => (presets ??= api.soundsRigs().catch(() => []));

type Props = {
  preset: string;
  rig: Rig | undefined;
  /** The part's name and sound, for the rig's title. */
  title: ReactNode;
  onChange: (rig: Rig | undefined) => void;
};

export function ToneDial({ preset, rig, title, onChange }: Props) {
  const [open, setOpen] = useState(false);
  const [base, setBase] = useState<Rig | null>(null);
  useEffect(() => {
    rigPresets().then((all) => setBase((all ?? []).find((p) => p.id === preset)?.rig ?? null));
  }, [preset]);
  const r = rig ?? base;
  return (
    <>
      <button
        className={`quiet tone-open${rig ? " moved" : ""}${open ? " on" : ""}`}
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title={t("Open the rig")}
        aria-label={t("Open the rig")}
      >
        <KnobsIcon />
      </button>
      {open && r && <RigDrawer title={title} rig={r} preset={base} moved={!!rig} onChange={onChange} onClose={() => setOpen(false)} />}
    </>
  );
}
