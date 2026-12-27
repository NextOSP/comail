import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { queryClient } from "../queries/client";
import { SPLIT_IMPORTANT, useUi } from "../stores/ui";
import { advanceAfter, buildCommandContext } from "./context";
import { installHoverTarget, wasPressed, setPointerForTest } from "./hoverTarget";

// The row "under the mouse": a stand-in for document.elementFromPoint.
let hovered: number | null = null;
/** A bundle row under the mouse: its data-bundle-threads value. */
let hoveredBundle: string | null = null;

beforeEach(() => {
  hovered = null;
  hoveredBundle = null;
  vi.stubGlobal("document", {
    elementFromPoint: () => ({
      closest: (selector: string) => {
        if (selector.includes("data-thread-row")) return hovered == null ? null : { getAttribute: () => String(hovered) };
        return hoveredBundle == null ? null : { getAttribute: () => hoveredBundle };
      },
    }),
  });
  useUi.setState(useUi.getInitialState(), true);
  useUi.setState({
    view: "inbox",
    visibleThreadIds: [1, 2, 3, 4],
    selectedThreadId: 1,
    selectedIndex: 0,
  });
  setPointerForTest(10, 10);
});

afterEach(() => {
  setPointerForTest(null);
  vi.unstubAllGlobals();
  useUi.setState(useUi.getInitialState(), true);
});

describe("hover target (#143)", () => {
  it("acts on the keyboard cursor when the mouse is not over a row", () => {
    expect(buildCommandContext().targets).toEqual([1]);
    hovered = 3;
    setPointerForTest(null);
    expect(buildCommandContext().targets).toEqual([1]);
  });

  it("acts on the row under the mouse", () => {
    hovered = 3;
    expect(buildCommandContext().targets).toEqual([3]);
  });

  it("ignores a hovered row that is not in the list", () => {
    hovered = 99;
    expect(buildCommandContext().targets).toEqual([1]);
  });

  it("lets a multi-selection and an open email win", () => {
    hovered = 3;
    useUi.setState({ selection: [2, 4] });
    expect(buildCommandContext().targets).toEqual([2, 4]);
    useUi.setState({ selection: [], openThreadId: 2 });
    expect(buildCommandContext().targets).toEqual([2]);
  });

  it("hands back to the cursor once the keyboard moves it", () => {
    hovered = 3;
    buildCommandContext().moveCursor(1);
    expect(useUi.getState().selectedThreadId).toBe(2);
    expect(buildCommandContext().targets).toEqual([2]);
    setPointerForTest(12, 10);
    expect(buildCommandContext().targets).toEqual([3]);
  });

  it("acts on the cursor, not the row that slid under a still mouse, after mail leaves the list", () => {
    // Opened the 2nd email with a click, deleted it, back at the list: the
    // 3rd email now sits under the pointer, the cursor is on the 1st.
    hovered = 3;
    useUi.setState({ visibleThreadIds: [1, 3, 4], selectedThreadId: 1, selectedIndex: 0 });
    advanceAfter([2]);
    expect(buildCommandContext().targets).toEqual([1]);
    // Moving the mouse brings the row under it back into play.
    setPointerForTest(12, 10);
    expect(buildCommandContext().targets).toEqual([3]);
  });

  it("acts on a hovered bundle's emails, never on the cursor (#239)", () => {
    hoveredBundle = "7,8";
    expect(buildCommandContext().targets).toEqual([7, 8]);
    // A bundle with more than it shows: no target at all, not the cursor.
    hoveredBundle = "";
    expect(buildCommandContext().targets).toEqual([]);
  });

  describe("with the mouse", () => {
    let fire: (name: string, e: object) => void;
    let uninstall: () => void;
    class FakeRow {
      closest() {
        return { getAttribute: () => String(hovered) };
      }
    }
    beforeEach(() => {
      const listeners = new Map<string, (e: object) => void>();
      const target = {
        addEventListener: (name: string, fn: (e: object) => void) => void listeners.set(name, fn),
        removeEventListener: () => {},
      };
      vi.stubGlobal("window", target);
      vi.stubGlobal("document", { ...document, ...target });
      vi.stubGlobal("Element", FakeRow);
      vi.stubGlobal("requestAnimationFrame", (fn: () => void) => (fn(), 1));
      fire = (name, e) => listeners.get(name)!(e);
      uninstall = installHoverTarget();
    });
    afterEach(() => uninstall());

    it("never selects by moving", () => {
      hovered = 4;
      for (let y = 500; y < 510; y++) fire("mousemove", { clientX: 10, clientY: y, screenX: 10, screenY: y });
      expect(useUi.getState()).toMatchObject({ selectedThreadId: 1, selectedIndex: 0 });
    });

    it("remembers the pressed row, so the list doesn't scroll it, until the keyboard takes over", () => {
      hovered = 4;
      expect(wasPressed(4)).toBe(false);
      fire("mousedown", { target: new FakeRow() });
      expect(wasPressed(4)).toBe(true);
      expect(wasPressed(3)).toBe(false);
      buildCommandContext().moveCursor(1);
      expect(wasPressed(4)).toBe(false);
    });
  });

  it("keeps the cursor in place after acting on another row", () => {
    useUi.setState({ selectedThreadId: 3, selectedIndex: 2 });
    advanceAfter([2]);
    expect(useUi.getState()).toMatchObject({ selectedThreadId: 3, selectedIndex: 1 });
    advanceAfter([3]);
    expect(useUi.getState()).toMatchObject({ selectedThreadId: 4, selectedIndex: 2 });
  });

  it("keeps the open email when a different row leaves (three panes)", () => {
    useUi.setState({ openThreadId: 1, selectedThreadId: 1, selectedIndex: 0 });
    advanceAfter([3]);
    expect(useUi.getState()).toMatchObject({ openThreadId: 1, selectedThreadId: 1, selectedIndex: 0 });
  });

  it("still opens the next email when the open one leaves", () => {
    useUi.setState({ openThreadId: 2, selectedThreadId: 2, selectedIndex: 1 });
    advanceAfter([2]);
    expect(useUi.getState()).toMatchObject({ openThreadId: 3, selectedThreadId: 3, selectedIndex: 1 });
  });

  it("returns to the list when the open email was never in it (a bundle's only email)", () => {
    useUi.setState({ openThreadId: 99, selectedThreadId: 1, selectedIndex: 0 });
    advanceAfter([99]);
    expect(useUi.getState()).toMatchObject({ openThreadId: null, selectedThreadId: 1 });
  });

  it("goes back to Important when the last email of a bundled tab leaves", () => {
    queryClient.setQueryData(["settings"], { inboxUi: "avatar" });
    useUi.setState({ view: "inbox", splitId: 7, visibleThreadIds: [5], openThreadId: 5, selectedThreadId: 5 });
    advanceAfter([5]);
    expect(useUi.getState()).toMatchObject({ splitId: SPLIT_IMPORTANT, openThreadId: null });
    queryClient.removeQueries({ queryKey: ["settings"] });
  });
});
