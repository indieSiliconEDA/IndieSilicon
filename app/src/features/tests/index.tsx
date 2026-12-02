import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { cancelTests, refreshTests, runFailedTests, runSimEntry, runTests, startTests } from "./api.ts";
import { icons } from "../../ui/index.ts";
import { TestsStatus } from "./StatusItem.tsx";
import { TestsView } from "./TestsView.tsx";
import "./tests.css";

registerFeature({
  id: "tests",
  activities: [{ id: "tests", label: "Tests", icon: <icons.FlaskConical size={22} />, order: 25, stages: ["verify"], view: TestsView }],
  statusItems: [{ id: "tests.summary", side: "right", order: 20, component: TestsStatus }],
  commands: [
    { id: "tests.runAll", title: "Run all tests", run: () => void runTests() },
    { id: "tests.runFailed", title: "Run the failed tests again", run: () => void runFailedTests() },
    { id: "tests.runSim", title: "Run the plain testbench ([sim])", run: () => void runSimEntry() },
    { id: "tests.cancel", title: "Cancel the test run", run: () => cancelTests() },
    { id: "tests.refresh", title: "Look for tests again", run: () => refreshTests() },
  ],
  init() {
    // Without Tauri (a plain browser, jsdom) there is no backend to list or run anything.
    if (!inTauri()) return;
    return startTests();
  },
});
