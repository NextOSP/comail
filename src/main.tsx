import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { queryClient } from "./queries/client";
import "./i18n";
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
        <App />
      </ErrorBoundary>
    </QueryClientProvider>
  </React.StrictMode>,
);
