import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Button, Dialog, EmptyState, KeyValueList, Menu, ProgressBar, StatusPill, Table, Tabs, Tooltip } from "./index.ts";

afterEach(cleanup);

describe("Tabs", () => {
  const tabs = [
    { id: "a", label: "Alpha", panel: <p>alpha body</p> },
    { id: "b", label: "Beta", panel: <p>beta body</p> },
    { id: "c", label: "Gamma", panel: <p>gamma body</p> },
  ];

  it("selects with arrows (wrapping), Home and End, and keeps one tab in the tab order", () => {
    const onChange = vi.fn();
    render(<Tabs label="Demo" tabs={tabs} onChange={onChange} />);
    const tab = (n: string) => screen.getByRole("tab", { name: n });
    expect(tab("Alpha").getAttribute("aria-selected")).toBe("true");
    expect(screen.getByText("alpha body")).toBeTruthy();

    fireEvent.keyDown(tab("Alpha"), { key: "ArrowLeft" });
    expect(tab("Gamma").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("Gamma"));
    expect(screen.getByText("gamma body")).toBeTruthy();
    expect(screen.queryByText("alpha body")).toBeNull();
    expect(tab("Alpha").tabIndex).toBe(-1);

    fireEvent.keyDown(tab("Gamma"), { key: "ArrowRight" });
    expect(tab("Alpha").getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(tab("Alpha"), { key: "End" });
    fireEvent.keyDown(tab("Gamma"), { key: "Home" });
    expect(onChange.mock.calls.map((c) => c[0])).toEqual(["c", "a", "c", "a"]);
    expect(screen.getByRole("tabpanel").getAttribute("aria-labelledby")).toBe(tab("Alpha").id);
  });
});

describe("Menu", () => {
  const items = (onSelect: () => void) => [
    { id: "one", label: "One", onSelect },
    { id: "two", label: "Two (disabled)", onSelect, disabled: true },
    { id: "three", label: "Three", onSelect },
  ];

  it("opens with ArrowDown, skips disabled entries, closes with Escape and returns focus", () => {
    render(<Menu label="File" items={items(vi.fn())} />);
    const trigger = screen.getByRole("button", { name: "File" });
    expect(trigger.getAttribute("aria-haspopup")).toBe("menu");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");

    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "One" }));

    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Three" }));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "One" }));
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Three" }));

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("runs the picked entry and closes; a disabled entry does nothing", () => {
    const onSelect = vi.fn();
    render(<Menu label="File" items={items(onSelect)} />);
    fireEvent.click(screen.getByRole("button", { name: "File" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Two (disabled)" }));
    expect(onSelect).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("menuitem", { name: "Three" }));
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("closes on a click outside", () => {
    render(<Menu label="File" items={items(vi.fn())} />);
    fireEvent.click(screen.getByRole("button", { name: "File" }));
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

describe("Dialog", () => {
  function Host({ onClose }: { onClose: () => void }) {
    return (
      <>
        <button type="button">opener</button>
        <Dialog open title="Delete run" onClose={onClose} footer={<Button variant="primary">Confirm</Button>}>
          <input aria-label="Reason" />
        </Dialog>
      </>
    );
  }

  it("is a labelled modal, focuses in, traps Tab and closes on Escape or backdrop", () => {
    const onClose = vi.fn();
    const { rerender } = render(<button type="button">opener</button>);
    const opener = screen.getByRole("button", { name: "opener" });
    opener.focus();
    rerender(<Host onClose={onClose} />);

    const dialog = screen.getByRole("dialog", { name: "Delete run" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    const reason = screen.getByLabelText("Reason");
    const confirm = screen.getByRole("button", { name: "Confirm" });
    expect(document.activeElement).toBe(reason);

    confirm.focus();
    fireEvent.keyDown(confirm, { key: "Tab" });
    expect(document.activeElement).toBe(reason);
    fireEvent.keyDown(reason, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(confirm);

    fireEvent.keyDown(dialog, { key: "Escape" });
    fireEvent.mouseDown(dialog.parentElement!);
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.mouseDown(dialog);
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("gives focus back to the opener when it closes", () => {
    const { rerender } = render(<button type="button">opener</button>);
    const opener = screen.getByRole("button", { name: "opener" });
    opener.focus();
    rerender(
      <>
        <button type="button">opener</button>
        <Dialog open title="T" onClose={() => {}}>
          <input aria-label="x" />
        </Dialog>
      </>,
    );
    expect(document.activeElement).not.toBe(opener);
    rerender(
      <>
        <button type="button">opener</button>
        <Dialog open={false} title="T" onClose={() => {}}>
          <input aria-label="x" />
        </Dialog>
      </>,
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });
});

describe("Tooltip", () => {
  it("shows at once on keyboard focus, describes the child, hides on Escape and blur", () => {
    render(
      <Tooltip text="Run synthesis">
        <Button variant="icon" label="Synth">
          S
        </Button>
      </Tooltip>,
    );
    const btn = screen.getByRole("button", { name: "Synth" });
    const tip = screen.getByRole("tooltip", { hidden: true });
    expect(btn.getAttribute("aria-describedby")).toBe(tip.id);
    expect(tip.hidden).toBe(true);

    vi.useFakeTimers();
    try {
      act(() => {
        fireEvent.focus(btn);
        vi.advanceTimersByTime(0);
      });
      expect(tip.hidden).toBe(false);
      fireEvent.keyDown(btn, { key: "Escape" });
      expect(tip.hidden).toBe(true);

      act(() => {
        fireEvent.mouseEnter(btn.parentElement!);
        vi.advanceTimersByTime(399);
      });
      expect(tip.hidden).toBe(true);
      act(() => void vi.advanceTimersByTime(1));
      expect(tip.hidden).toBe(false);
      fireEvent.blur(btn);
      expect(tip.hidden).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Button, StatusPill, ProgressBar, KeyValueList, EmptyState, Table", () => {
  it("an icon button is named by its label and is a real button", () => {
    const onClick = vi.fn();
    render(
      <Button variant="icon" label="Close" onClick={onClick}>
        x
      </Button>,
    );
    const btn = screen.getByRole("button", { name: "Close" });
    expect(btn.tagName).toBe("BUTTON");
    expect(btn.getAttribute("type")).toBe("button");
    expect(btn.getAttribute("label")).toBeNull();
    fireEvent.click(btn);
    expect(onClick).toHaveBeenCalled();
  });

  it("a status pill always carries text", () => {
    render(<StatusPill status="error">3 errors</StatusPill>);
    expect(screen.getByText("3 errors")).toBeTruthy();
  });

  it("a progress bar exposes its value, and none while indeterminate", () => {
    const { rerender } = render(<ProgressBar label="Synthesis" value={42.4} />);
    expect(screen.getByRole("progressbar", { name: "Synthesis" }).getAttribute("aria-valuenow")).toBe("42");
    expect(screen.getByText("42%")).toBeTruthy();
    rerender(<ProgressBar label="Synthesis" />);
    expect(screen.getByRole("progressbar").hasAttribute("aria-valuenow")).toBe(false);
  });

  it("lists key/value pairs and an empty state with its action", () => {
    render(
      <>
        <KeyValueList items={[{ label: "PDK", value: "nangate45" }]} />
        <EmptyState title="No runs yet" hint="Run a synthesis." action={<Button variant="primary">Run</Button>} />
      </>,
    );
    expect(screen.getByText("PDK").tagName).toBe("DT");
    expect(screen.getByText("nangate45").tagName).toBe("DD");
    expect(screen.getByRole("button", { name: "Run" })).toBeTruthy();
  });

  it("the table is the shared windowed table", () => {
    render(<Table label="Rows" rows={[{ n: "a" }]} columns={[{ header: "Name", width: "1fr", cell: (r) => r.n }]} />);
    expect(screen.getByRole("table", { name: "Rows" })).toBeTruthy();
    expect(screen.getByRole("cell", { name: "a" })).toBeTruthy();
  });
});
