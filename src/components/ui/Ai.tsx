import type { ReactNode } from "react";
import { useBetaUi } from "../../lib/betaUi";
import { Icon } from "./Icon";
import ai from "./ai.module.css";

/**
 * AI identity primitives. Every AI entry point or output uses these so the
 * gradient, sparkle and wording read as one system (Superhuman-style).
 */

/** Sparkle glyph in the AI color. */
export function AiSparkle({ size = 13, className = "" }: { size?: number; className?: string }) {
  return <Icon name="sparkle" size={size} className={`co-ai-icon ${className}`} />;
}

/** Inline "✦ AI" marker (or a custom label) in gradient text. */
export function AiBadge({ label = "AI", className = "" }: { label?: ReactNode; className?: string }) {
  const beta = useBetaUi();
  // kit: no gradient text, weight 500; the sparkle carries the AI accent.
  if (beta)
    return (
      <span className={`${ai.badge} ${className}`}>
        <Icon name="sparkle" size={12} />
        <span>{label}</span>
      </span>
    );
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 text-xs font-semibold ${className}`}>
      <AiSparkle size={12} />
      <span className="co-ai-text">{label}</span>
    </span>
  );
}

/** Gradient-ringed container for AI-owned input/output (⌘J bar, summary,
 *  Ask answer, AI quick-add). */
export function AiSurface({
  children,
  className = "",
  as: Tag = "div",
}: {
  children: ReactNode;
  className?: string;
  as?: "div" | "section" | "form";
}) {
  const beta = useBetaUi();
  // kit: no decorative gradient ring; a plain bordered panel.
  if (beta) return <Tag className={`${ai.surface} ${className}`}>{children}</Tag>;
  return <Tag className={`co-ai-border rounded-card ${className}`}>{children}</Tag>;
}
