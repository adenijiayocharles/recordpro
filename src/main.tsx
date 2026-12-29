import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "@fontsource-variable/arimo";
import "@fontsource-variable/nunito-sans";
import "@fontsource-variable/gelasio";
import "@fontsource-variable/source-code-pro";
import "@fontsource-variable/fira-code";
import "@/styles.css";
import App from "@/App";
import { ErrorBoundary } from "@/components/common/ErrorBoundary";
import { installModalFocus } from "@/lib/app/modalFocus";

installModalFocus();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary what="RecordPro" reload>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
