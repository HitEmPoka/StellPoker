import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { Card } from "@/components/Card";
import { Board } from "@/components/Board";
import { AnimatedChipCounter } from "@/components/PixelChip";
import { ReducedMotionToggle } from "@/components/ReducedMotionToggle";
import { setReducedMotionOverride } from "@/lib/reduced-motion";

describe("Reduced motion support (#931)", () => {
  const store = new Map<string, string>();

  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => store.set(k, v),
      removeItem: (k: string) => store.delete(k),
      clear: () => store.clear(),
      length: 0,
      key: () => null,
    });
    document.documentElement.removeAttribute("data-reduced-motion");
  });

  it("honours prefers-reduced-motion and renders static dealing order cues", () => {
    vi.stubGlobal(
      "matchMedia",
      vi.fn().mockReturnValue({
        matches: true,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    );

    const { container } = render(
      <Board cards={[51, 38, 25]} pot={500} />,
    );

    expect(container.querySelector(".card-flip")).toBeNull();
    expect(container.querySelector(".animate-card-deal")).toBeNull();
    expect(screen.getAllByTestId("card-deal-order").map((n) => n.textContent)).toEqual(["#1", "#2", "#3"]);
    expect(screen.getByTestId("board-deal-order-cue").textContent).toContain("FLOP");
  });

  it("applies in-app override immediately without reload", () => {
    vi.stubGlobal(
      "matchMedia",
      vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    );

    const { container } = render(
      <div>
        <ReducedMotionToggle />
        <Card value={51} flip dealOrder={1} />
      </div>,
    );

    expect(container.querySelector(".card-flip")).not.toBeNull();
    expect(screen.queryByTestId("card-deal-order")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /motion on/i }));

    expect(document.documentElement.getAttribute("data-reduced-motion")).toBe("true");
    expect(container.querySelector(".card-flip")).toBeNull();
    expect(container.querySelector(".animate-card-deal")).toBeNull();
    expect(screen.getByTestId("card-deal-order").textContent).toBe("#1");

    act(() => {
      setReducedMotionOverride("full");
    });
    expect(document.documentElement.getAttribute("data-reduced-motion")).toBe("false");
    expect(container.querySelector(".card-flip")).not.toBeNull();
  });

  it("updates chip counters instantaneously when reduced motion is enabled", () => {
    setReducedMotionOverride("reduce");
    const rafSpy = vi.spyOn(window, "requestAnimationFrame");

    const { rerender } = render(<AnimatedChipCounter value={100} />);
    expect(screen.getByText("100")).toBeTruthy();

    rerender(<AnimatedChipCounter value={500} />);
    expect(screen.getByText("500")).toBeTruthy();
    expect(rafSpy).not.toHaveBeenCalled();

    rafSpy.mockRestore();
  });
});
