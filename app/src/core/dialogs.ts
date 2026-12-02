// Which shell dialog is open (command palette, shortcut list, About). Commands open them, so a
// menu item, a shortcut and the palette all go through the same command.

import { createStore } from "./store.ts";

export type ShellDialog = "palette" | "shortcuts" | "about";

export const dialogStore = createStore<ShellDialog | null>(null);

export const openDialog = (d: ShellDialog): void => dialogStore.set(d);
export const closeDialog = (): void => dialogStore.set(null);
