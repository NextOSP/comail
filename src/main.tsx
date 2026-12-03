import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import { ComposeWindow } from "./components/compose/ComposeWindow";
import { IS_COMPOSE_WINDOW } from "./lib/composeWindow";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { queryClient } from "./queries/client";
import "./i18n";
// Sets <html data-shortcut-hints> before the first paint.
import "./lib/shortcutHints";
import "./themes/app.css";
// BETA UI: kit tokens (scoped to <html data-ui="beta">) and the comail bridge.
import "@fontsource-variable/inter";
import "@fontsource-variable/geist";
import "./components/kit/foundation.css";
import "./themes/beta.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <ErrorBoundary fullScreen>
        {/* A pop-out compose window loads the same bundle but shows only the composer. */}
        {IS_COMPOSE_WINDOW ? <ComposeWindow /> : <App />}
      </ErrorBoundary>
    </QueryClientProvider>
  </React.StrictMode>,
);
