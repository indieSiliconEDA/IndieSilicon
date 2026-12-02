// Dev-only design-language gallery. Everything is behind `import.meta.env.DEV` and a dynamic
// import, so a production build contains neither this feature nor the kit it shows
// (check: `npm run build`, then grep dist/ for "ui-gallery").

import { Suspense, lazy } from "react";

import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { openTab } from "../../core/tabs.ts";

if (import.meta.env.DEV) {
  const Gallery = lazy(() => import("./Gallery.tsx"));
  const open = () => openTab({ id: "ui-gallery", kind: "ui-gallery", title: "UI gallery" });
  registerFeature({
    id: "gallery",
    activities: [{ id: "ui-gallery", label: "UI gallery (dev)", icon: <span aria-hidden="true">UI</span>, order: 99, stages: ALL_STAGES, position: "bottom", run: open }],
    tabViews: [
      {
        kind: "ui-gallery",
        component: () => (
          <Suspense fallback={null}>
            <Gallery />
          </Suspense>
        ),
      },
    ],
    commands: [{ id: "gallery.open", title: "Open the UI gallery (dev)", run: open }],
  });
}
