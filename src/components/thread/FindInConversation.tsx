import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { IconButton } from "../ui/Button";
import st from "./thread.module.css";

/** Opens (or refocuses) the find bar of the open conversation: ⌘F. */
export const FIND_EVENT = "comail:find";

const MATCH = "comail-find";
const CURRENT = "comail-find-current";
/** Past this many matches the bar stops collecting: "1000+". */
const MAX_MATCHES = 1000;

// The CSS Custom Highlight API, typed locally: highlights paint matches
// without touching the DOM, which matters inside email bodies whose layout
// we measure, and in the reply composer's editor.
interface HighlightLike {
  add(range: Range): void;
}
interface HighlightRegistryLike {
  set(name: string, highlight: HighlightLike): void;
  delete(name: string): void;
}
type FindWindow = Window & {
  CSS?: { highlights?: HighlightRegistryLike };
  Highlight?: new (...ranges: Range[]) => HighlightLike;
  CSSStyleSheet: typeof CSSStyleSheet;
};

interface Match {
  range: Range;
  doc: Document;
  /** The email body frame the match is in; null for the reader itself. */
  frame: HTMLIFrameElement | null;
}

const styled = new WeakSet<Document>();

/** Teach a document how to paint the highlights (once per document; an
 *  email body's document is replaced whenever its frame reloads). */
function ensureStyles(doc: Document) {
  if (styled.has(doc)) return;
  const win = doc.defaultView as FindWindow | null;
  if (!win) return;
  try {
    const sheet = new win.CSSStyleSheet();
    sheet.replaceSync(
      `::highlight(${MATCH}) { background-color: rgba(255, 214, 10, 0.45); color: inherit; }` +
        `::highlight(${CURRENT}) { background-color: rgba(255, 149, 0, 0.9); color: #111; }`,
    );
    doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, sheet];
    styled.add(doc);
  } catch {
    // No constructable sheets: matches still count and scroll, unpainted.
  }
}

function clearHighlights(doc: Document) {
  const reg = (doc.defaultView as FindWindow | null)?.CSS?.highlights;
  reg?.delete(MATCH);
  reg?.delete(CURRENT);
}

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Text nodes worth searching: rendered, and not inside a field. */
function textNodes(root: Node, doc: Document): Text[] {
  const out: Text[] = [];
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      const el = node.parentElement;
      if (!el || !node.nodeValue?.trim()) return NodeFilter.FILTER_REJECT;
      if (el.closest("script, style, noscript, template, input, textarea, [contenteditable='true'], [data-find-skip]")) {
        return NodeFilter.FILTER_REJECT;
      }
      if (el.getClientRects().length === 0) return NodeFilter.FILTER_REJECT;
      return NodeFilter.FILTER_ACCEPT;
    },
  });
  for (let n = walker.nextNode(); n; n = walker.nextNode()) out.push(n as Text);
  return out;
}

function collect(scroller: HTMLElement, query: string): Match[] {
  const re = new RegExp(escapeRegExp(query), "giu");
  const matches: Match[] = [];
  const scan = (root: Node, doc: Document, frame: HTMLIFrameElement | null) => {
    for (const node of textNodes(root, doc)) {
      const text = node.nodeValue ?? "";
      re.lastIndex = 0;
      for (let m = re.exec(text); m; m = re.exec(text)) {
        if (m[0].length === 0) break;
        const range = doc.createRange();
        range.setStart(node, m.index);
        range.setEnd(node, m.index + m[0].length);
        matches.push({ range, doc, frame });
        if (matches.length >= MAX_MATCHES) return;
      }
    }
  };
  scan(scroller, document, null);
  for (const frame of scroller.querySelectorAll<HTMLIFrameElement>("iframe[data-app-iframe]")) {
    const doc = frame.contentDocument;
    if (doc?.body && matches.length < MAX_MATCHES) scan(doc.body, doc, frame);
  }
  // Reader text and email bodies interleave on screen: order by position so
  // Next walks down the page.
  const top = (m: Match) => (m.frame ? m.frame.getBoundingClientRect().top : 0) + m.range.getBoundingClientRect().top;
  return matches
    .map((m) => ({ m, y: top(m) }))
    .sort((a, b) => a.y - b.y)
    .map(({ m }) => m);
}

function paint(matches: Match[], current: number, docs: Set<Document>) {
  for (const doc of docs) clearHighlights(doc);
  const byDoc = new Map<Document, Match[]>();
  for (const m of matches) byDoc.set(m.doc, [...(byDoc.get(m.doc) ?? []), m]);
  for (const [doc, list] of byDoc) {
    const win = doc.defaultView as FindWindow | null;
    const reg = win?.CSS?.highlights;
    if (!win?.Highlight || !reg) continue;
    ensureStyles(doc);
    const all = new win.Highlight();
    const cur = new win.Highlight();
    for (const m of list) (m === matches[current] ? cur : all).add(m.range);
    reg.set(MATCH, all);
    reg.set(CURRENT, cur);
  }
}

/** Bring a match into the middle of the reader if it isn't comfortably visible. */
function reveal(scroller: HTMLElement, m: Match) {
  const r = m.range.getBoundingClientRect();
  const offset = m.frame ? m.frame.getBoundingClientRect().top : 0;
  const top = offset + r.top;
  const bottom = offset + r.bottom;
  const box = scroller.getBoundingClientRect();
  // Leave room for the find bar above and the floating command bar below.
  if (top < box.top + 72 || bottom > box.bottom - 120) {
    scroller.scrollTop += top - (box.top + box.height / 2);
  }
}

/**
 * Find in the open conversation (⌘F): the reader's text and every email
 * body, highlighted in place. Enter / ⌘G go to the next match, Shift+Enter /
 * ⇧⌘G to the previous one, Esc closes the bar and leaves the email open.
 */
export function FindInConversation({
  scrollerRef,
  onClose,
  focusSignal,
  docked = false,
}: {
  scrollerRef: RefObject<HTMLDivElement | null>;
  onClose: () => void;
  /** Changes each time ⌘F is pressed while the bar is open: refocus it. */
  focusSignal: number;
  /** Three panes: keep the search bar in the reader, above its scroll area. */
  docked?: boolean;
}) {
  const { t } = useTranslation();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [matches, setMatches] = useState<Match[]>([]);
  const [current, setCurrent] = useState(0);
  const docs = useRef(new Set<Document>());
  const currentRef = useRef(0);
  currentRef.current = current;

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [focusSignal]);

  const run = useCallback(
    (keepPlace: boolean) => {
      const scroller = scrollerRef.current;
      const q = query.trim();
      if (!scroller || q === "") {
        setMatches([]);
        setCurrent(0);
        return;
      }
      const found = collect(scroller, q);
      for (const m of found) docs.current.add(m.doc);
      setMatches(found);
      setCurrent((c) => (keepPlace ? Math.min(c, Math.max(found.length - 1, 0)) : 0));
    },
    [query, scrollerRef],
  );

  // A new query searches from the top, a moment after typing stops.
  useEffect(() => {
    const id = window.setTimeout(() => run(false), 90);
    return () => window.clearTimeout(id);
  }, [run]);

  // Bodies finish loading, messages expand, a reply is saved: search again,
  // keeping the place.
  useEffect(() => {
    const scroller = scrollerRef.current;
    if (!scroller || query.trim() === "") return;
    let id = 0;
    const again = () => {
      window.clearTimeout(id);
      id = window.setTimeout(() => run(true), 200);
    };
    const mo = new MutationObserver(again);
    mo.observe(scroller, { subtree: true, childList: true, characterData: true });
    scroller.addEventListener("load", again, true);
    return () => {
      window.clearTimeout(id);
      mo.disconnect();
      scroller.removeEventListener("load", again, true);
    };
  }, [query, run, scrollerRef]);

  useEffect(() => {
    paint(matches, current, docs.current);
    const m = matches[current];
    if (m && scrollerRef.current) reveal(scrollerRef.current, m);
  }, [matches, current, scrollerRef]);

  // Leave no highlights behind.
  useEffect(() => {
    const all = docs.current;
    return () => {
      for (const doc of all) clearHighlights(doc);
      clearHighlights(document);
    };
  }, []);

  const step = (delta: number) => {
    if (matches.length === 0) return;
    setCurrent((c) => (c + delta + matches.length) % matches.length);
  };

  const close = () => {
    for (const doc of docs.current) clearHighlights(doc);
    onClose();
  };

  const count =
    query.trim() === ""
      ? ""
      : matches.length === 0
        ? t("thread:find.none")
        : t("thread:find.count", {
            current: current + 1,
            total: matches.length >= MAX_MATCHES ? `${MAX_MATCHES}+` : matches.length,
          });

  return (
    <div className={`${st.find}${docked ? ` ${st.findDocked}` : ""}`} role="search" data-find-skip>
      <input
        ref={inputRef}
        className={st.findInput}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder={t("thread:find.placeholder")}
        aria-label={t("thread:find.placeholder")}
        spellCheck={false}
        onKeyDown={(e) => {
          const mod = e.metaKey || e.ctrlKey;
          if (e.key === "Escape") {
            // Handled here: Esc closes the bar, not the email.
            e.preventDefault();
            e.stopPropagation();
            close();
          } else if (e.key === "Enter" || (mod && e.key.toLowerCase() === "g")) {
            e.preventDefault();
            e.stopPropagation();
            step(e.shiftKey ? -1 : 1);
          }
        }}
      />
      <span className={st.findCount} aria-live="polite">
        {count}
      </span>
      <IconButton icon="chevronUp" label={t("thread:find.previous")} onClick={() => step(-1)} disabled={matches.length === 0} />
      <IconButton icon="chevronDown" label={t("thread:find.next")} onClick={() => step(1)} disabled={matches.length === 0} />
      <IconButton icon="close" label={t("thread:find.close")} onClick={close} />
    </div>
  );
}
