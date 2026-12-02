/// <reference types="node" />
import { readFileSync } from "node:fs";
import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

// Vitest blanks CSS imports, so give the gallery the real token file.
vi.mock("../../styles/theme.css?raw", () => ({ default: readFileSync("src/styles/theme.css", "utf8") }));

import Gallery from "./Gallery.tsx";

afterEach(cleanup);

it("renders every section and no contrast FAIL", () => {
  const { container } = render(<Gallery />);
  for (const h of ["Colour tokens", "Button", "StatusPill (icon and text, never colour alone)", "Tabs", "Table (2000 rows, windowed)"]) expect(container.textContent).toContain(h);
  expect(container.textContent).not.toContain("FAIL");
});
