// The button beside a modelled part's sound that opens its rig (Rig.tsx). The rig starts from the
// part's preset; every change re-renders the part, so changes are sent once the hand rests (by
// the caller).
import { useEffect, useState, type ReactNode } from "react";
import { api, type ToneModel } from "./api";
import { t } from "./i18n";
import { RigDrawer } from "./Rig";
import { KnobsIcon } from "./ui";

let presets: Promise<{ id: string; model: ToneModel }[]> | null = null;
const presetList = () => (presets ??= api.soundsModels().catch(() => []));

type Props = {
  preset: string;
  tone: ToneModel | undefined;
  /** The part's name and sound, for the rig's title. */
  title: ReactNode;
  onChange: (tone: ToneModel | undefined) => void;
};

export function ToneDial({ preset, tone, title, onChange }: Props) {
  const [open, setOpen] = useState(false);
  const [base, setBase] = useState<ToneModel | null>(null);
  useEffect(() => {
    presetList().then((all) => setBase(all.find((p) => p.id === preset)?.model ?? null));
  }, [preset]);
  const m = tone ?? base;
  return (
    <>
      <button
        className={`quiet tone-open${tone ? " moved" : ""}${open ? " on" : ""}`}
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title={t("Open the rig")}
        aria-label={t("Open the rig")}
      >
        <KnobsIcon />
      </button>
      {open && m && <RigDrawer title={title} model={m} preset={base} moved={!!tone} onChange={onChange} onClose={() => setOpen(false)} />}
    </>
  );
}
