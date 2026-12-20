// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TableLiveAnnouncer } from "../components/TableLiveAnnouncer";
import { I18nProvider } from "../lib/i18n/context";

describe("TableLiveAnnouncer (#932)", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    window.localStorage.setItem("stellpoker.locale", "en");
  });

  afterEach(() => {
    vi.useRealTimers();
    window.localStorage.clear();
  });

  it("announces turn changes once per turn and debounces rapid pot updates", () => {
    const { rerender } = render(
      <I18nProvider>
        <TableLiveAnnouncer
          activeTurnSeat="Alice"
          isYourTurn={false}
          lastAction="bet"
          lastActionAmount={250}
          pot={500}
          potDebounceMs={300}
        />
      </I18nProvider>
    );

    const turnRegion = screen.getByTestId("turn-live-region");
    const potRegion = screen.getByTestId("pot-live-region");

    expect(turnRegion).toHaveAttribute("aria-live", "polite");
    expect(potRegion).toHaveAttribute("aria-live", "polite");
    expect(turnRegion).toHaveTextContent("Alice bet 250 chips. It is Alice turn");

    // Rapid pot changes should only announce the final pot after debounce
    rerender(
      <I18nProvider>
        <TableLiveAnnouncer
          activeTurnSeat="You"
          isYourTurn={true}
          pot={750}
          potDebounceMs={300}
        />
      </I18nProvider>
    );
    rerender(
      <I18nProvider>
        <TableLiveAnnouncer
          activeTurnSeat="You"
          isYourTurn={true}
          pot={1250}
          potDebounceMs={300}
        />
      </I18nProvider>
    );

    expect(turnRegion).toHaveTextContent("It is your turn");
    expect(potRegion).toHaveTextContent("");

    act(() => {
      vi.advanceTimersByTime(300);
    });
    expect(potRegion).toHaveTextContent("Pot is now 1,250 chips");
  });
});
