import { describe, expect, it } from "vitest";
import { FRAME_SLACK_PX, emailFrameHeight, pinViewportUnits } from "./emailFrame";

describe("emailFrameHeight", () => {
  it("rounds fractional content up and adds the slack", () => {
    expect(emailFrameHeight({ content: 1234.2, overflow: null, hScrollbar: 0 })).toBe(1235 + FRAME_SLACK_PX);
  });

  it("covers content that spills past the frame", () => {
    expect(emailFrameHeight({ content: 900, overflow: 1500, hScrollbar: 0 })).toBe(1500 + FRAME_SLACK_PX);
  });

  it("makes room for a horizontal scrollbar", () => {
    expect(emailFrameHeight({ content: 900, overflow: null, hScrollbar: 15 })).toBe(915 + FRAME_SLACK_PX);
  });

  it("has no ceiling for long emails", () => {
    expect(emailFrameHeight({ content: 12_000, overflow: null, hScrollbar: 0 })).toBe(12_000 + FRAME_SLACK_PX);
  });
});

describe("pinViewportUnits", () => {
  const vp = { width: 1000, height: 800 };

  it("pins units in style attributes and style blocks", () => {
    expect(pinViewportUnits('<div style="min-height:100vh;width:50vw">x</div>', vp)).toBe(
      '<div style="min-height:800px;width:500px">x</div>',
    );
    expect(pinViewportUnits("<style>.a{height:calc(100dvh - 20px);margin:-10vmin .5vmax}</style>", vp)).toBe(
      "<style>.a{height:calc(800px - 20px);margin:-80px 5px}</style>",
    );
  });

  it("leaves text, class names and file names alone", () => {
    const html =
      '<style>.col-12vw{color:red}</style><p class="h-100vh">Set it to 100vh please</p><img style="background:url(2vw.png)">';
    expect(pinViewportUnits(html, vp)).toBe(html);
  });

  it("returns the input untouched when there are no viewport units", () => {
    const html = '<p style="height:100px">hi</p>';
    expect(pinViewportUnits(html, vp)).toBe(html);
  });
});
