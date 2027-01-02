// The settings window of the mode selector (settings.html): a page apart from
// Testing View, without its store or its connection to the backend.

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { SettingsWindow } from "./pages/SettingsWindow";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <SettingsWindow />
  </StrictMode>,
);
