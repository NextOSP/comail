import { useEffect, useMemo, useState } from "react";
import type { AttachmentMeta, AttachmentPreview } from "../../../ipc/types";
import { fileKind, type FileKind } from "../../../lib/fileKind";
import { useAttachmentPreview } from "../../../queries/hooks";
import { FileBadge } from "./common";

/** Files above this aren't fetched just to draw a thumbnail. */
const THUMB_MAX_BYTES = 8 * 1024 * 1024;

/** First-page renders, kept for the session so paging the strip never redraws. */
const pdfThumbs = new Map<number, string>();

/**
 * A miniature of the file itself (first PDF page, the document, the top of a
 * sheet, the first slide, the first lines of text, the image), drawn from the
 * same cached safe-preview payload the viewer uses. Falls back to the colored
 * type badge while loading, for big files and for types without a preview.
 * A small type label stays in the corner so the kind still reads at a glance.
 */
export function ContentThumb({ attachment, width, height }: { attachment: AttachmentMeta; width: number; height: number }) {
  const kind = fileKind(attachment.filename, attachment.mimeType);
  const wanted = kind.family !== "other" && (attachment.size ?? 0) <= THUMB_MAX_BYTES;
  const { data } = useAttachmentPreview(attachment.id, wanted);
  const body = wanted && data ? <Miniature id={attachment.id} preview={data} width={width} height={height} /> : null;
  if (!body) {
    return (
      <span className="flex items-center justify-center" style={{ width, height }}>
        <FileBadge kind={kind} size={Math.min(width, height) - (width >= 48 ? 8 : 0)} />
      </span>
    );
  }
  return (
    <span
      className="relative block shrink-0 overflow-hidden rounded-lg bg-white"
      style={{ width, height, boxShadow: "inset 0 0 0 1px var(--hairline)" }}
    >
      {body}
      {data?.kind !== "image" && <KindTag kind={kind} />}
    </span>
  );
}

function KindTag({ kind }: { kind: FileKind }) {
  return (
    <span
      className="absolute bottom-1 left-1 rounded-[3px] px-1 text-[7px] leading-[11px] font-bold tracking-tight text-white uppercase"
      style={{ backgroundColor: kind.color }}
      aria-hidden
    >
      {kind.label}
    </span>
  );
}

function Miniature({ id, preview, width, height }: { id: number; preview: AttachmentPreview; width: number; height: number }) {
  switch (preview.kind) {
    case "image":
      return (
        <span className="co-checker absolute inset-0">
          <img src={preview.dataUri} alt="" draggable={false} className="h-full w-full object-cover" />
        </span>
      );
    case "pdf":
      return <PdfPage id={id} base64={preview.base64} width={width} />;
    case "html":
      return <DocPage html={preview.html} width={width} height={height} />;
    case "sheet": {
      const rows = preview.sheets[0]?.rows ?? [];
      if (rows.length === 0) return null;
      return <SheetGrid rows={rows} maxCols={width < 48 ? 3 : 4} />;
    }
    case "slides": {
      const lines = preview.slides[0]?.lines ?? [];
      return (
        <span className="absolute inset-0 flex flex-col justify-center gap-[2px] px-1.5 text-left text-[#1c1e22]">
          <span className="line-clamp-2 text-[6.5px] leading-[8px] font-semibold">{lines[0]}</span>
          {lines.slice(1, 5).map((line, i) => (
            <span key={i} className="truncate text-[4.5px] leading-[6px] text-[#5c6068]">
              {line}
            </span>
          ))}
        </span>
      );
    }
    case "text":
      return (
        <span className="absolute inset-0 overflow-hidden px-1 pt-1 text-left font-mono text-[4.5px] leading-[6px] whitespace-pre text-[#3a3d44]">
          {preview.text.split("\n").slice(0, 16).join("\n")}
        </span>
      );
    case "unsupported":
      return null;
  }
}

/** The top-left corner of the first sheet as a tiny grid. */
function SheetGrid({ rows, maxCols }: { rows: string[][]; maxCols: number }) {
  const shown = rows.slice(0, 9);
  const cols = Math.min(maxCols, Math.max(...shown.map((r) => r.length)));
  return (
    <span
      className="absolute inset-0 grid content-start text-left text-[4.5px] leading-[7px] text-[#1c1e22]"
      style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }}
    >
      {shown.flatMap((row, r) =>
        Array.from({ length: cols }, (_, c) => (
          <span
            key={`${r}-${c}`}
            className={`truncate border-r border-b border-[#e3e4e8] px-[2px] ${r === 0 ? "bg-[#f1f2f4] font-semibold" : ""}`}
          >
            {row[c] ?? ""}
          </span>
        )),
      )}
    </span>
  );
}

/** The document laid out at reading width in an inert iframe, then scaled
 *  down, so headings, lists and tables keep their real shape. */
function DocPage({ html, width, height }: { html: string; width: number; height: number }) {
  const pageWidth = 640;
  const scale = width / pageWidth;
  const srcDoc = useMemo(
    () => `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">
<style>
  html { background: #fff; overflow: hidden; }
  body { margin: 0; padding: 44px 48px; font: 15px/1.6 ui-sans-serif, system-ui, -apple-system, sans-serif; color: #1c1e22; }
  h1, h2, h3 { line-height: 1.25; margin: 1.1em 0 0.4em; } h1 { font-size: 1.9em; } h2 { font-size: 1.45em; }
  body > :first-child { margin-top: 0; }
  img { max-width: 100%; height: auto; }
  table { border-collapse: collapse; } td, th { border: 1px solid #dcdde1; padding: 6px 10px; } th { background: #f6f6f8; }
</style></head><body>${html}</body></html>`,
    [html],
  );
  return (
    <iframe
      // Same isolation as the full document viewer: no scripts, CSP-locked.
      sandbox="allow-same-origin"
      tabIndex={-1}
      aria-hidden
      srcDoc={srcDoc}
      className="pointer-events-none absolute top-0 left-0 origin-top-left border-0 bg-white"
      style={{ width: pageWidth, height: height / scale, transform: `scale(${scale})` }}
    />
  );
}

/** Page 1 rendered once with the bundled pdf.js, cached as an image. */
function PdfPage({ id, base64, width }: { id: number; base64: string; width: number }) {
  const [src, setSrc] = useState(() => pdfThumbs.get(id) ?? null);
  useEffect(() => {
    if (pdfThumbs.has(id)) return;
    let cancelled = false;
    let destroy: (() => void) | undefined;
    (async () => {
      const pdfjs = await import("pdfjs-dist");
      const worker = await import("pdfjs-dist/build/pdf.worker.min.mjs?url");
      pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
      const task = pdfjs.getDocument({ data: Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)) });
      destroy = () => void task.destroy();
      const doc = await task.promise;
      const page = await doc.getPage(1);
      const base = page.getViewport({ scale: 1 });
      const viewport = page.getViewport({ scale: (width * 2) / base.width });
      const canvas = document.createElement("canvas");
      canvas.width = Math.ceil(viewport.width);
      canvas.height = Math.ceil(viewport.height);
      await page.render({ canvas, viewport }).promise;
      const url = canvas.toDataURL("image/png");
      pdfThumbs.set(id, url);
      if (!cancelled) setSrc(url);
      void task.destroy();
    })().catch(() => {
      /* keep the badge */
    });
    return () => {
      cancelled = true;
      destroy?.();
    };
  }, [id, base64, width]);
  if (!src) return null;
  return <img src={src} alt="" draggable={false} className="absolute inset-0 h-full w-full object-cover object-top" />;
}
