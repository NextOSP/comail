/**
 * Helpers for the HTML email iframe, which is sized to its full content height
 * so the email never shows a vertical scrollbar of its own.
 */

/** Space kept below the measured content (descenders, sub-pixel layout). */
export const FRAME_SLACK_PX = 8;

/**
 * Last-resort ceiling for the frame height. Far past any real email; it only
 * bounds a layout that keeps growing with the frame. Past it the frame
 * scrolls instead of clipping.
 */
export const FRAME_MAX_PX = 60_000;

/**
 * Height for the email frame. `content` is the laid-out height of the email;
 * `overflow` the document's scroll height, counted only when the content
 * actually spills past the frame (it never reports less than the frame
 * itself, so counting it always would stop the frame from shrinking);
 * `hScrollbar` the height a horizontal scrollbar takes (wide emails on
 * platforms with classic scrollbars), which would otherwise hide the bottom
 * of the email. Rounds up: a frame a fraction of a pixel short still scrolls.
 */
export function emailFrameHeight({
  content,
  overflow,
  hScrollbar,
}: {
  content: number;
  overflow: number | null;
  hScrollbar: number;
}): number {
  const needed = Math.max(content, overflow ?? 0);
  return Math.ceil(needed) + Math.max(0, Math.ceil(hScrollbar)) + FRAME_SLACK_PX;
}

// A number with a viewport unit, standing alone (not part of a class name like
// `.col-12vw` or a file name like `2vw.png`). The leading character is
// captured rather than looked behind, for older WebKit.
const VIEWPORT_UNIT = /(^|[^\w.-])(-?(?:\d+\.?\d*|\.\d+))(d|s|l)?(vh|vw|vmin|vmax|vb|vi)(?![\w.-])/gi;

/**
 * Pin viewport units (vh, vw, vmin, vmax and their dvh/svh/lvh forms) in an
 * email's CSS to pixels of the reading area. Inside the iframe they would
 * track the frame itself: a `min-height: 100vh` block grows the content,
 * which grows the frame, which grows the block, and the frame never settles.
 * Only CSS is touched (style attributes and <style> blocks), never text.
 */
export function pinViewportUnits(html: string, viewport: { width: number; height: number }): string {
  if (!/v(?:h|w|min|max|b|i)\b/i.test(html)) return html;
  const { width, height } = viewport;
  const px = (_m: string, lead: string, num: string, _variant: string | undefined, unit: string) => {
    const n = Number(num);
    const u = unit.toLowerCase();
    const base =
      u === "vh" || u === "vb"
        ? height
        : u === "vw" || u === "vi"
          ? width
          : u === "vmin"
            ? Math.min(width, height)
            : Math.max(width, height);
    return `${lead}${Math.round(((n * base) / 100) * 100) / 100}px`;
  };
  const pin = (css: string) => css.replace(VIEWPORT_UNIT, px);
  return html.replace(
    /(<style\b[^>]*>)([\s\S]*?)(<\/style\s*>)|(\sstyle\s*=\s*)("[^"]*"|'[^']*')/gi,
    (m, open, css, close, attr, value) => (open ? open + pin(css) + close : attr ? attr + pin(value) : m),
  );
}
