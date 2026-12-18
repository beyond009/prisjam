// Settings → Splitting: where songs are split (graphics chip or processor), what the app fell back
// to after a GPU failed, and the CUDA pack for NVIDIA cards on Windows (downloaded on request).
import { useEffect, useState } from "react";
import { api, CUDA_PACK, errorText, type Device, type GpuStatus, type ModelSource, type RunDevice } from "./api";
import { megabytes } from "./Models";
import { IS_MAC, t, useLang } from "./i18n";
import { Segmented } from "./ui";

const IS_WINDOWS = /Win/.test(navigator.platform || navigator.userAgent);

/** A device as the user knows it. */
function deviceName(d: RunDevice): string {
  switch (d) {
    case "cuda":
      return "CUDA";
    case "direct-ml":
      return "DirectML";
    case "coreml-gpu":
    case "coreml-ane":
      return t("the graphics chip");
    default:
      return t("the processor");
  }
}

type Props = { device: Device; onDevice: (d: Device) => void; source: ModelSource };

export function GpuRows({ device, onDevice, source }: Props) {
  useLang();
  const [status, setStatus] = useState<GpuStatus | null>(null);
  const [pct, setPct] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState(false);

  useEffect(() => {
    api.gpuStatus().then((s) => {
      setStatus(s);
      if (s.downloading) setPct((p) => p ?? 0); // started before Settings was opened
    }, () => {});
    const un = api.onModelProgress((p) => {
      if (p.id === CUDA_PACK) setPct(p.total ? Math.floor((p.done / p.total) * 100) : 0);
    });
    return () => void un.then((f) => f());
  }, []);

  // the download goes on when Settings is closed: whoever started it awaits it here
  const download = async () => {
    setError("");
    setPct(0);
    try {
      setStatus(await api.gpuPackDownload(source));
    } catch (e) {
      const msg = errorText(e);
      if (msg !== "cancelled") setError(t("Could not install the CUDA pack: {msg}", { msg }));
      api.gpuStatus().then(setStatus, () => {});
    } finally {
      setPct(null);
    }
  };

  const remove = async () => {
    setConfirm(false);
    setError("");
    try {
      setStatus(await api.gpuPackRemove());
    } catch (e) {
      setError(t("Could not remove the CUDA pack: {msg}", { msg: errorText(e) }));
    }
  };

  if (!IS_MAC && !IS_WINDOWS) return null;
  const failed = status?.failed ?? [];
  const pack = status?.pack;
  return (
    <>
      <div className="row">
        <div className="row-text">
          <b>{t("Split songs on")}</b>
          <span>{t("The graphics chip is several times faster. If it fails, Prisjam carries on with the processor.")}</span>
          {device === "auto" && failed.length > 0 && status && (
            <span className="row-note">
              {t("{failed} failed in this session, so Prisjam uses {now} until it restarts.", {
                failed: failed.map(deviceName).join(", "),
                now: deviceName(status.autoDevice),
              })}
            </span>
          )}
        </div>
        <Segmented
          label={t("Split songs on")}
          value={device}
          options={[
            ["auto", t("Graphics chip")],
            ["cpu", t("Processor")],
          ]}
          onChange={(d) => onDevice(d as Device)}
        />
      </div>
      {status && (status.nvidia || (pack && pack !== "missing")) && (
        <div className="row">
          <div className="row-text">
            <b>{t("NVIDIA CUDA pack")}</b>
            <span>
              {t(
                "Splits faster on NVIDIA cards from the GeForce GTX 16 and RTX 20 series on. Without it Prisjam uses DirectML, which works on any graphics card.",
              )}
            </span>
            <span>{t("From NVIDIA (through PyPI, or the mirror chosen under Models) and ONNX Runtime. Takes about 1.4 GB of disk space.")}</span>
            {error && <span className="row-note bad">{error}</span>}
          </div>
          <span className="model-state">
            {pct !== null ? (
              <>
                <span className="model-bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                  <span style={{ width: `${pct}%` }} />
                </span>
                <span className="model-pct">{pct}%</span>
                <button className="quiet" onClick={() => void api.cancelModel(CUDA_PACK)}>
                  {t("Cancel")}
                </button>
              </>
            ) : pack === "removing" ? (
              <span className="hint">{t("Removed when Prisjam restarts")}</span>
            ) : pack === "installed" ? (
              confirm ? (
                <>
                  <span className="hint">{t("Delete it?")}</span>
                  <button className="quiet danger" onClick={remove}>
                    {t("Remove")}
                  </button>
                  <button className="quiet" onClick={() => setConfirm(false)}>
                    {t("Keep")}
                  </button>
                </>
              ) : (
                <>
                  <span className="model-ok">
                    <span className="ok-dot" aria-hidden="true" />
                    {status.autoDevice === "cuda" || device === "cpu" ? t("Installed") : t("Installed, not in use")}
                  </span>
                  <button className="quiet" onClick={() => setConfirm(true)}>
                    {t("Remove")}
                  </button>
                </>
              )
            ) : (
              <button className="primary" onClick={download}>
                {t(pack === "outdated" ? "Update {size}" : "Download {size}", { size: megabytes(status.size) })}
              </button>
            )}
          </span>
        </div>
      )}
    </>
  );
}
