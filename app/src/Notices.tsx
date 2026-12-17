// Notices that stay until answered, in a corner: the language the computer also has (offered
// once, in that language), and a newer Prisjam out.
import { useEffect, useState } from "react";
import { api } from "./api";
import { answerLangOffer, IS_MAC, langOffer, t, useLang, type Lang } from "./i18n";
import { checkForUpdate, skipUpdate, type Update } from "./updates";

// The offer is written in the language offered: it is for someone who reads that one.
const OFFER: Record<Lang, { text: string; yes: string; no: string }> = {
  zh: { text: "你的电脑也在用中文。要把 Prisjam 换成中文界面吗？", yes: "换成中文", no: "不用了" },
  en: { text: "Your computer uses English too. Switch Prisjam to English?", yes: "Switch to English", no: "No, thanks" },
};

export function Notices() {
  useLang();
  const [offer, setOffer] = useState<Lang | null>(() => langOffer());
  const [update, setUpdate] = useState<Update | null>(null);
  useEffect(() => {
    // after the app has settled, not in the way of the first screen
    const id = setTimeout(() => checkForUpdate().then(setUpdate), 4000);
    return () => clearTimeout(id);
  }, []);

  if (offer) {
    const o = OFFER[offer];
    return (
      <div className="notice" role="dialog" aria-label={o.text} lang={offer === "zh" ? "zh-Hans" : "en"}>
        <p>{o.text}</p>
        <div className="notice-actions">
          <button className="quiet" onClick={() => (answerLangOffer(null), setOffer(null))}>
            {o.no}
          </button>
          <button className="primary" onClick={() => (answerLangOffer(offer), setOffer(null))}>
            {o.yes}
          </button>
        </div>
      </div>
    );
  }
  if (update) {
    return (
      <div className="notice" role="dialog" aria-label={t("A new version of Prisjam")}>
        <p>
          <b>{t("Prisjam {version} is out.", { version: update.version })}</b> {t("You have {version}.", { version: update.current })}
        </p>
        {IS_MAC && (
          <p className="notice-hint">
            {t("Installed with Homebrew? Run")} <code>brew upgrade --cask prisjam</code>
          </p>
        )}
        <div className="notice-actions">
          <button className="quiet" onClick={() => (skipUpdate(update.version), setUpdate(null))}>
            {t("Skip this version")}
          </button>
          <button className="quiet" onClick={() => setUpdate(null)}>
            {t("Later")}
          </button>
          <button className="primary" onClick={() => (api.openRelease(update.url).catch(() => {}), setUpdate(null))}>
            {t("Download")}
          </button>
        </div>
      </div>
    );
  }
  return null;
}
