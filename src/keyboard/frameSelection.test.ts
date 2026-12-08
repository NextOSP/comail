import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { trackFrameSelection } from "./registry";

// No DOM in this suite: each message body's document is an EventTarget with a
// selection stub, and the parent document just lists the frames. Every
// document keeps its own selection, like real iframes in a thread.
interface FakeSel {
  text: string;
  isCollapsed: boolean;
  anchorNode: unknown;
  removeAllRanges(): void;
  toString(): string;
}

function fakeSelection(text: string, anchorNode: unknown = null): FakeSel {
  return {
    text,
    anchorNode,
    get isCollapsed() {
      return this.text === "";
    },
    removeAllRanges() {
      this.text = "";
    },
    toString() {
      return this.text;
    },
  };
}

function fakeFrameDoc(text = "") {
  const doc = Object.assign(new EventTarget(), { sel: fakeSelection(text) });
  return Object.assign(doc, { getSelection: () => doc.sel });
}

function mousedown(target: EventTarget, button = 0) {
  target.dispatchEvent(Object.assign(new Event("mousedown"), { button }));
}

const g = globalThis as { window?: unknown; document?: unknown };
const had = { window: "window" in g, document: "document" in g };
let frames: ReturnType<typeof fakeFrameDoc>[];
let topSel: FakeSel;

function editableHost(editable: boolean) {
  return {
    nodeType: 1,
    closest: (sel: string) => (editable && sel.includes("contenteditable") ? {} : null),
  };
}

beforeEach(() => {
  frames = [fakeFrameDoc(), fakeFrameDoc(), fakeFrameDoc()];
  for (const f of frames) trackFrameSelection(f as unknown as Document);
  topSel = fakeSelection("");
  g.document = { querySelectorAll: () => frames.map((contentDocument) => ({ contentDocument })) };
  g.window = Object.assign(new EventTarget(), { getSelection: () => topSel });
});

afterEach(() => {
  if (!had.window) delete g.window;
  if (!had.document) delete g.document;
});

describe("selecting text in one message of a thread", () => {
  it("drops the stale selection left in an earlier message", () => {
    frames[0].sel.text = "text selected earlier";
    mousedown(frames[2]);
    frames[2].sel.text = "what the user wants now";
    expect(frames[0].sel.text).toBe("");
    expect(frames[2].sel.text).toBe("what the user wants now");
  });

  it("drops a stale selection in the app itself, but not one in the composer", () => {
    topSel = fakeSelection("subject line", editableHost(false));
    mousedown(frames[1]);
    expect(topSel.text).toBe("");

    topSel = fakeSelection("my draft", editableHost(true));
    mousedown(frames[1]);
    expect(topSel.text).toBe("my draft");
  });

  it("keeps the frame's own selection and ignores non-left buttons", () => {
    frames[1].sel.text = "keep me";
    mousedown(frames[1]); // shift+click extends within the same message
    expect(frames[1].sel.text).toBe("keep me");

    frames[0].sel.text = "also keep";
    mousedown(frames[2], 2); // right-click for the context menu
    expect(frames[0].sel.text).toBe("also keep");
  });
});
