import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/instrument-sans/standard.css";
import "@fontsource-variable/geist-mono";
// Reading face for chat text; the optical-size axis keeps small text sturdy.
import "@fontsource-variable/inter/opsz.css";
import "@fontsource-variable/inter/opsz-italic.css";
import "./styles.css";
import App from "./App";
import { applyCachedTheme } from "./lib/themes";

// Paint last session's theme straight away instead of flashing the default.
applyCachedTheme();

async function boot() {
  // In a plain browser (pnpm dev), fake the Rust core for UI work.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    (await import("./dev/mock")).installMock();
  }
  ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
  );
}

void boot();
