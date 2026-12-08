import { registerFeature } from "../../core/registry.ts";
import { PdkPicker } from "./PdkPicker.tsx";

registerFeature({
  id: "pdk-picker",
  toolbar: [
    {
      id: "pdk-picker.choose",
      label: "PDK",
      title: "The PDK this project's flow uses",
      // Last on the Implement row: the top-right corner.
      order: 99,
      stages: ["implement"],
      group: "pdk",
      control: PdkPicker,
      run: () => undefined,
    },
  ],
});
