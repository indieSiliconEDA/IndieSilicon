import { closeDialog, dialogStore } from "../core/dialogs.ts";
import { useStore } from "../core/store.ts";
import { Button, Dialog, KeyValueList, Logo } from "../ui/index.ts";
import { CommandPalette } from "./CommandPalette.tsx";

const SHORTCUTS: [string, string][] = [
  ["Ctrl+K", "Command palette (inside the code editor Monaco keeps its own Ctrl+K chords; use the search button there)"],
  ["Alt+1 to Alt+5", "Go to Design, Verify, Synthesize, Implement, Analyze"],
  ["Ctrl+S", "Save the active file"],
  ["F5", "Run the simulation (the Run button)"],
  ["Escape", "Close a dialog or menu"],
];

export function ShellDialogs() {
  const open = useStore(dialogStore);
  const close = <Button onClick={closeDialog}>Close</Button>;
  return (
    <>
      <CommandPalette open={open === "palette"} />
      <Dialog open={open === "shortcuts"} title="Keyboard shortcuts" onClose={closeDialog} footer={close}>
        <KeyValueList items={SHORTCUTS.map(([k, v]) => ({ label: k, value: v }))} />
      </Dialog>
      <Dialog open={open === "about"} title="IndieSilicon Studio" onClose={closeDialog} footer={close}>
        <p className="about-logo">
          <Logo size={160} title="IndieSilicon logo" />
        </p>
        <p>Chip design for everyone.</p>
        <p>An open-source chip design environment that drives Yosys, Icarus, Verilator, OpenROAD and KLayout.</p>
        <p>Documentation is in the docs/ folder of the repository.</p>
      </Dialog>
    </>
  );
}
