import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import "./styles/theme.css";
import "./styles/app.css";
import { initTheme } from "./core/theme.ts";
import "./features/index.ts";
import { Shell } from "./shell/Shell.tsx";

initTheme();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Shell />
  </StrictMode>,
);
