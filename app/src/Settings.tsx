// Settings, in five panes: colours and language, where splitting runs, foot pedal / MIDI bindings (learned by pressing the pedal), the models and the sounds tabs play with.
import { useEffect, useState } from "react";
import type { Device, MidiInput, ModelSource } from "./api";
import { DEFAULT_BINDINGS, PEDAL_ACTIONS, bindingText, sameBinding, type Binding, type PedalAction } from "./practice";
import { ModelsGroup, type Models } from "./Models";
import { SoundsGroup, type Sounds } from "./Sounds";
import { getAppearance, setAppearance, type Appearance } from "./theme";
import { getLangPref, IS_MAC, setLangPref, t, useLang, type LangPref } from "./i18n";
import { appVersion, setUpdateChecks, updateChecksOn } from "./updates";
import { AppearanceIcon, CloseIcon, ModelIcon, PedalIcon, Segmented, Sheet, SoundIcon, StemsIcon, Switch } from "./ui";

export type Settings = {
  device: Device;
  autoSplit: boolean;
  bindings: Partial<Record<PedalAction, Binding>>;
  /** Where models are downloaded from; `modelUrl` is used with "custom". */
  modelSource: ModelSource["kind"];
  modelUrl: string;
};

export const DEFAULT_SETTINGS: Settings = {
  device: "auto",
  autoSplit: true,
  bindings: DEFAULT_BINDINGS,
  modelSource: "auto",
  modelUrl: "",
};

export const modelSource = (s: Settings): ModelSource =>
  s.modelSource === "custom" ? { kind: "custom", url: s.modelUrl } : { kind: s.modelSource };

// English text, translated where shown
const SOURCES: [ModelSource["kind"], string, string][] = [
  ["auto", "Automatic", "Tries Hugging Face first and switches to hf-mirror.com if it can't be reached."],
  ["huggingface", "Hugging Face", "Downloads from huggingface.co only."],
  ["mirror", "HF Mirror", "Downloads from hf-mirror.com only, a copy of Hugging Face that works in mainland China."],
  ["custom", "Custom", "Your own server or mirror. Prisjam fetches each file as the address followed by the file name."],
];
const urlOk = (u: string) => /^https?:\/\/\S+$/.test(u.trim());

type Props = {
  settings: Settings;
  onChange: (s: Settings) => void;
  /** The latest MIDI message, with a counter so the same message twice still registers. */
  midi: { n: number; m: MidiInput } | null;
  models: Models;
  sounds: Sounds;
  /** The pane to open on. */
  initialTab?: SettingsTab;
  onError: (e: string) => void;
  onClose: () => void;
};

export type SettingsTab = "appearance" | "splitting" | "pedal" | "models" | "sounds";

export function SettingsSheet({ settings, onChange, midi, models, sounds, initialTab, onError, onClose }: Props) {
  const [learning, setLearning] = useState<PedalAction | null>(null);
  const [midiSeen, setMidiSeen] = useState(midi?.n ?? 0);
  const [appearance, setAppearanceState] = useState<Appearance>(getAppearance);
  const [langPref, setLangPrefState] = useState<LangPref>(getLangPref);
  const [updates, setUpdatesState] = useState(updateChecksOn);
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    appVersion().then(setVersion);
  }, []);
  useLang();

  const bind = (action: PedalAction, b: Binding | undefined) => {
    const bindings = { ...settings.bindings };
    // one input does one thing: take it away from any other action
    if (b) for (const [k, v] of Object.entries(bindings)) if (v && sameBinding(v, b)) delete bindings[k as PedalAction];
    if (b) bindings[action] = b;
    else delete bindings[action];
    onChange({ ...settings, bindings });
    setLearning(null);
  };

  useEffect(() => {
    if (!learning) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape") setLearning(null);
      else if (!["Shift", "Control", "Alt", "Meta"].includes(e.key)) bind(learning, { type: "key", code: e.code });
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  useEffect(() => {
    if (!midi || midi.n === midiSeen) return;
    setMidiSeen(midi.n);
    if (learning && (midi.m.kind === "note" || midi.m.value >= 64)) {
      bind(learning, { type: "midi", kind: midi.m.kind, channel: midi.m.channel, number: midi.m.number });
    }
  });

  const tabs = [
    ["appearance", "Appearance", <AppearanceIcon key="a" />],
    ["splitting", "Splitting", <StemsIcon key="s" />],
    ["pedal", "Foot pedal", <PedalIcon key="p" />],
    ["models", "Models", <ModelIcon key="m" />],
    ["sounds", "Sounds", <SoundIcon key="o" />],
  ] as const;
  const [tab, setTab] = useState<SettingsTab>(initialTab ?? "appearance");
  const index = tabs.findIndex(([id]) => id === tab);
  const missing = models.list?.some((m) => m.required && !m.installed);

  return (
    <Sheet label={t("Settings")} onClose={learning ? () => setLearning(null) : onClose} className="settings-sheet">
      <nav className="settings-nav" style={{ ["--i" as string]: index }}>
        <h2>{t("Settings")}</h2>
        <div className="settings-tabs" role="tablist" aria-orientation="vertical">
          <span className="settings-tab-thumb" aria-hidden="true" />
          {tabs.map(([id, name, icon]) => (
            <button
              key={id}
              role="tab"
              aria-selected={id === tab}
              className={id === tab ? "on" : ""}
              onClick={() => {
                setLearning(null);
                setTab(id);
              }}
            >
              {icon}
              {t(name)}
              {id === "models" && missing && <span className="tab-dot" title={t("The stem splitter isn't installed")} />}
            </button>
          ))}
        </div>
      </nav>

      <div className="settings-pane" role="tabpanel" key={tab}>
        <header className="settings-head">
          <h3>{t(tabs[index][1])}</h3>
          <button className="quiet icon close" onClick={onClose} aria-label={t("Close settings")} title={t("Close (Esc)")}>
            <CloseIcon />
          </button>
        </header>

        {tab === "appearance" && (
          <>
            <div className="theme-cards" role="radiogroup" aria-label={t("Colours")}>
              {(
                [
                  ["system", "Match the system"],
                  ["light", "Light"],
                  ["dark", "Dark"],
                ] as [Appearance, string][]
              ).map(([a, name]) => (
                <button
                  key={a}
                  role="radio"
                  aria-checked={appearance === a}
                  className={`theme-card${appearance === a ? " on" : ""}`}
                  onClick={() => {
                    setAppearance(a);
                    setAppearanceState(a);
                  }}
                >
                  <ThemePreview kind={a} />
                  <span>{t(name)}</span>
                </button>
              ))}
            </div>
            <p className="hint">{t("Match the system switches between light and dark with your computer.")}</p>
            <div className="rows">
              <div className="row">
                <div className="row-text">
                  <b>{t("Language")}</b>
                  <span>{t("Match the system follows your computer's language.")}</span>
                </div>
                <Segmented
                  label={t("Language")}
                  value={langPref}
                  options={[
                    ["system", t("Match the system")],
                    ["zh", "简体中文"],
                    ["en", "English"],
                  ]}
                  onChange={(p) => {
                    setLangPref(p as LangPref);
                    setLangPrefState(p as LangPref);
                  }}
                />
              </div>
              <div className="row">
                <div className="row-text">
                  <b>{t("Tell me about new versions")}</b>
                  <span>
                    {t("Now and then Prisjam looks on GitHub for a newer release. Nothing is installed by itself.")}
                    {version && ` ${t("This is {version}.", { version })}`}
                  </span>
                </div>
                <Switch
                  label={t("Tell me about new versions")}
                  checked={updates}
                  onChange={(on) => {
                    setUpdateChecks(on);
                    setUpdatesState(on);
                  }}
                />
              </div>
            </div>
          </>
        )}

        {tab === "splitting" && (
          <div className="rows">
            {/* only the Mac has a GPU path that is checked against the CPU; Windows splits on the CPU for now */}
            {IS_MAC && (
            <div className="row">
              <div className="row-text">
                <b>{t("Split songs on")}</b>
                <span>{t("The graphics chip is several times faster. Use the processor if splitting fails.")}</span>
              </div>
              <Segmented
                label={t("Split songs on")}
                value={settings.device}
                options={[
                  ["auto", t("Graphics chip")],
                  ["cpu", t("Processor")],
                ]}
                onChange={(device) => onChange({ ...settings, device: device as Device })}
              />
            </div>
            )}
            <div className="row">
              <div className="row-text">
                <b>{t("Split new songs right away")}</b>
                <span>{t("Start separating the stems as soon as a song is added.")}</span>
              </div>
              <Switch label={t("Split new songs right away")} checked={settings.autoSplit} onChange={(autoSplit) => onChange({ ...settings, autoSplit })} />
            </div>
          </div>
        )}

        {tab === "pedal" && (
          <>
            <p className="hint">
              {t(
                "Keep your hands on the instrument. Page-turner pedals work out of the box; MIDI pedals and controllers work once plugged in. Click Change, then press the pedal.",
              )}
            </p>
            <div className="rows bindings">
              {PEDAL_ACTIONS.map(([action, label]) => {
                const b = settings.bindings[action];
                const on = learning === action;
                return (
                  <div key={action} className={`row${on ? " learning" : ""}`}>
                    <span className="row-label">{t(label)}</span>
                    <span className="binding">
                      {on ? (
                        <span className="listening" role="status">
                          <span className="pulse" aria-hidden="true" />
                          {t("Press the pedal or a key")}
                        </span>
                      ) : b ? (
                        <kbd className="bound" key={bindingText(b)}>
                          {bindingText(b)}
                        </kbd>
                      ) : (
                        <span className="unbound">{t("Not set")}</span>
                      )}
                    </span>
                    <span className="binding-actions">
                      <button className="quiet small" onClick={() => setLearning(on ? null : action)}>
                        {on ? t("Cancel") : t("Change")}
                      </button>
                      <button
                        className="quiet icon small"
                        onClick={() => bind(action, undefined)}
                        aria-label={t("Clear {label}", { label: t(label) })}
                        title={t("Clear")}
                        disabled={!b || on}
                      >
                        <CloseIcon />
                      </button>
                    </span>
                  </div>
                );
              })}
            </div>
            {midi && (
              <p className="hint">
                {t("Last MIDI message: {msg} from {port}.", {
                  msg: midi.m.kind === "cc" ? t("CC {n} = {v}", { n: midi.m.number, v: midi.m.value }) : t("note {n}", { n: midi.m.number }),
                  port: midi.m.port,
                })}
              </p>
            )}
          </>
        )}

        {tab === "models" && (
          <>
            <p className="hint">
              {t(
                "Prisjam does its listening with these models, on this computer. Only the stem splitter is needed; the rest make particular parts better.",
              )}
            </p>
            <div className="rows">
              <div className="row stack">
                <div className="row-text">
                  <b>{t("Download from")}</b>
                  <span key={settings.modelSource} className="swap">
                    {t(SOURCES.find(([k]) => k === settings.modelSource)?.[2] ?? "")}
                  </span>
                </div>
                <Segmented
                  label={t("Download from")}
                  value={settings.modelSource}
                  options={SOURCES.map(([k, name]): [ModelSource["kind"], string] => [k, t(name)])}
                  onChange={(k) => onChange({ ...settings, modelSource: k })}
                />
              </div>
              {settings.modelSource === "custom" && (
                <div className="row stack reveal">
                  <input
                    className="text-input"
                    type="url"
                    spellCheck={false}
                    placeholder="https://example.com/prisjam-models"
                    aria-label={t("Download address")}
                    aria-invalid={!!settings.modelUrl && !urlOk(settings.modelUrl)}
                    value={settings.modelUrl}
                    onChange={(e) => onChange({ ...settings, modelUrl: e.target.value })}
                    autoFocus
                  />
                  <span className={`hint${settings.modelUrl && !urlOk(settings.modelUrl) ? " bad" : ""}`}>
                    {settings.modelUrl && !urlOk(settings.modelUrl)
                      ? t("The address must start with https:// or http://.")
                      : t("Every file is checked against its fingerprint, so a wrong server can't install anything else.")}
                  </span>
                </div>
              )}
            </div>
            <ModelsGroup models={models} />
          </>
        )}

        {tab === "sounds" && <SoundsGroup sounds={sounds} onError={onError} />}
      </div>
    </Sheet>
  );
}

/** A tiny drawing of the app in light, dark, or both (split diagonally) for the appearance cards. */
function ThemePreview({ kind }: { kind: Appearance }) {
  const mini = (theme: "light" | "dark") => (
    <span className={`mini mini-${theme}`}>
      <span className="mini-side" />
      <span className="mini-main">
        <span className="mini-lane" style={{ ["--c" as string]: "var(--m1)" }} />
        <span className="mini-lane" style={{ ["--c" as string]: "var(--m2)" }} />
        <span className="mini-lane" style={{ ["--c" as string]: "var(--m3)" }} />
      </span>
    </span>
  );
  return (
    <span className={`theme-preview${kind === "system" ? " split" : ""}`} aria-hidden="true">
      {kind === "dark" ? mini("dark") : mini("light")}
      {kind === "system" && mini("dark")}
    </span>
  );
}
