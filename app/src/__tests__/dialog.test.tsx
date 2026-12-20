// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Dialog } from "../components/Dialog";

function TestHarness({ onSubmit = vi.fn() }: { onSubmit?: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <div>
      <button type="button" onClick={() => setOpen(true)}>
        Open Dialog
      </button>
      <button type="button">Outside Button</button>
      <Dialog open={open} onClose={() => setOpen(false)} ariaLabel="Test Modal">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            onSubmit();
          }}
        >
          <button type="button">First</button>
          <button type="button" onClick={() => setOpen(false)}>
            Last
          </button>
        </form>
      </Dialog>
    </div>
  );
}

describe("Shared Dialog focus trap & restoration (#933)", () => {
  it("traps Tab and Shift+Tab inside the dialog, closes on Escape without submitting, and restores focus to trigger", () => {
    const onSubmit = vi.fn();
    render(<TestHarness onSubmit={onSubmit} />);

    const trigger = screen.getByRole("button", { name: "Open Dialog" });
    trigger.focus();
    fireEvent.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "Test Modal" });
    expect(dialog).toHaveAttribute("aria-modal", "true");

    const first = screen.getByRole("button", { name: "First" });
    const last = screen.getByRole("button", { name: "Last" });
    expect(first).toHaveFocus();

    // Tab from last wraps to first
    last.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(first).toHaveFocus();

    // Shift+Tab from first wraps to last
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(last).toHaveFocus();

    // Escape closes without submitting and restores focus to trigger
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(onSubmit).not.toHaveBeenCalled();
    expect(trigger).toHaveFocus();
  });
});
