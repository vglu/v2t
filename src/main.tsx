import React from "react";
import ReactDOM from "react-dom/client";

// i18n must initialize *before* any component that calls useTranslation.
// The import has side effects only (registers detectors and inits i18next);
// it must stay above the App import so the very first render is localized.
// Non-English catalogs load from their own chunks (card 128): render once the
// detected language is in, so the first frame is not English-then-switched.
import { i18nReady } from "./i18n";
import "./i18n/types";

import App from "./App";

function render() {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

// A catalog that failed to load still leaves the English fallback: render anyway.
void i18nReady.then(render, render);
