import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/archivo/wdth.css";
import "./styles.css";
import App from "./App";
import { applyAppearance } from "./theme";
import { initLang } from "./i18n";

applyAppearance();

async function main() {
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    (await import("./devMock")).installDevMock();
  }
  await initLang();
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

main();
