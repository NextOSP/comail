import { useId, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useBetaUi } from "../../../lib/betaUi";
import { useCopyFeedback } from "../../kit/lib/use-copy-feedback";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { Modal } from "../../ui/Modal";
import { fx } from "../betaKit";

/** Title, scrolling body and buttons: the frame of every server dialog. */
export function ServerDialog({
  title,
  onClose,
  footer,
  children,
}: {
  title: string;
  onClose: () => void;
  footer: ReactNode;
  children: ReactNode;
}) {
  const beta = useBetaUi();
  const titleId = useId();
  return (
    <Modal
      onClose={onClose}
      width={500}
      top="10vh"
      closeOnEsc
      manageFocus
      labelledBy={titleId}
      title={beta ? title : undefined}
      className={beta ? fx.scope : "flex max-h-[80vh] flex-col"}
    >
      {!beta && (
        <h2 id={titleId} className="shrink-0 border-b border-hairline px-5 py-3.5 text-md font-semibold text-ink">
          {title}
        </h2>
      )}
      <div className={beta ? "flex flex-col gap-5" : "flex min-h-0 flex-col gap-4 overflow-y-auto px-5 py-4"}>
        {children}
      </div>
      <footer
        className={
          beta
            ? "mt-6 flex flex-wrap items-center justify-end gap-2"
            : "flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-hairline px-5 py-3"
        }
      >
        {footer}
      </footer>
    </Modal>
  );
}

/** A problem, or something to know before going on. */
export function Notice({ tone = "danger", children }: { tone?: "danger" | "plain"; children: ReactNode }) {
  return (
    <div
      role={tone === "danger" ? "alert" : undefined}
      className={`flex gap-2.5 rounded-control px-3 py-2.5 text-sm ${
        tone === "danger" ? "bg-danger/8 text-danger" : "bg-bg2 text-ink-muted"
      }`}
    >
      <Icon name={tone === "danger" ? "alert" : "info"} size={15} className="mt-0.5 shrink-0" />
      <div className="min-w-0 flex-1 break-words">{children}</div>
    </div>
  );
}

/** A part of a dialog under a small heading. */
export function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="mb-1.5 text-sm font-medium text-ink">{title}</h3>
      {children}
    </section>
  );
}

/** Text to take somewhere else (a command, a path), with a copy button. */
export function CopyLine({ text, copyLabel }: { text: string; copyLabel?: string }) {
  const { t } = useTranslation();
  const { state, copy } = useCopyFeedback();
  return (
    <div className="flex items-center gap-3 rounded-control bg-bg2 py-1.5 pr-1.5 pl-3">
      <code className="min-w-0 flex-1 font-mono text-xs leading-5 break-all text-ink select-text">{text}</code>
      <Button size="sm" variant="ghost" icon={state === "copied" ? "check" : "copy"} onClick={() => void copy(text)}>
        {state === "copied" ? t("server:recovery.copied") : copyLabel ?? t("server:recovery.copy")}
      </Button>
    </div>
  );
}
