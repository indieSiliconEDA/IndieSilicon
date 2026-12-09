import { registerFeature } from "../../core/registry.ts";
import { useSummary } from "../home/api.ts";
import { TT_PDKS, TT_TAB, openTinyTapeout } from "./api.ts";
import { TinyTapeoutTab } from "./TinyTapeoutTab.tsx";

registerFeature({
  id: "tinytapeout",
  tabViews: [{ kind: TT_TAB.kind, component: TinyTapeoutTab }],
  toolbar: [
    {
      id: "tinytapeout.open",
      label: "Tiny Tapeout",
      title: "Export the design to a Tiny Tapeout repository",
      order: 80,
      stages: ["analyze"],
      group: "export",
      // Rule 5: no button at all unless the PDK is a Fab PDK Tiny Tapeout builds on.
      useStatus: () => {
        const s = useSummary();
        const ok = s?.pdk_class === "fab" && TT_PDKS.includes(s.pdk ?? "");
        return { enabled: ok, hidden: !ok };
      },
      run: openTinyTapeout,
    },
  ],
});
