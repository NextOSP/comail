import * as DialogPrimitive from "@radix-ui/react-dialog";
import { useEffect, useRef, type CSSProperties, type ReactNode } from "react";
import { useBetaUi } from "../../lib/betaUi";
import { overlayExit } from "../../lib/exitAnimation";
import { Dialog, DialogContent } from "../kit/dialog/dialog";

/**
 * The one modal shell: tinted overlay + centered card. Esc is handled by the
 * global esc-stack (keyboard/context.ts `escape`), not here, so nested
 * overlays always close in the right order. Dialogs whose open state is local
 * (not on that stack, e.g. an editor opened from Settings) pass `closeOnEsc`:
 * a capture-phase listener closes just this dialog before the global handler
 * would close its parent.
 */
export function Modal({
  onClose,
  children,
  width = 440,
  top = "18vh",
  center = false,
  sheet = false,
  className = "",
  style,
  labelledBy,
  manageFocus = false,
  closeOnEsc = false,
  title,
  description,
}: {
  onClose: () => void;
  children: ReactNode;
  width?: number | string;
  /** Distance from the top of the viewport (ignored when `center`). */
  top?: string;
  center?: boolean;
  /** Large panel variant (settings, onboarding): bigger radius. */
  sheet?: boolean;
  className?: string;
  style?: CSSProperties;
  labelledBy?: string;
  manageFocus?: boolean;
  closeOnEsc?: boolean;
  /** BETA (kit dialog): shown in the kit's dialog header. Without it the
   *  children bring their own header, identified by `labelledBy`. */
  title?: string;
  description?: string;
}) {
  const beta = useBetaUi();
  const closeRef = useRef(onClose);
  const openerRef = useRef<HTMLElement | null>(null);
  closeRef.current = onClose;
  useEffect(() => {
    if (!closeOnEsc) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      closeRef.current();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [closeOnEsc]);

  const focusProps = manageFocus ? {
    onOpenAutoFocus: () => {
      const opener = document.activeElement;
      openerRef.current = opener instanceof HTMLElement ? opener : null;
    },
    onCloseAutoFocus: (event: Event) => {
      event.preventDefault();
      const opener = openerRef.current;
      if (opener?.isConnected) opener.focus({ preventScroll: true });
    },
  } : undefined;

  if (beta) {
    const w = typeof width === "number" ? `${width}px` : width;
    return (
      <Dialog open onOpenChange={(open) => !open && onClose()}>
        <DialogContent
          {...focusProps}
          title={title ?? "Dialog"}
          description={title ? description : undefined}
          bare={!title}
          aria-labelledby={title ? undefined : labelledBy}
          aria-describedby={undefined}
          // Esc belongs to the global esc-stack (keyboard/context.ts), which
          // closes nested overlays in order; `closeOnEsc` dialogs close
          // themselves in the capture listener above.
          onEscapeKeyDown={(e) => e.preventDefault()}
          // The parent unmounts this whole dialog on close, so the kit's own
          // exit never runs; leave copies of both layers to animate out.
          layerRef={overlayExit}
          // Bare: the caller's className (Tailwind layout like `flex flex-col
          // overflow-hidden`) goes on an inner box, because the kit's unlayered
          // module CSS (overflow:auto, height:fit-content) would beat those
          // utilities on the dialog itself and scroll the whole panel as one.
          className={title ? className : undefined}
          style={{
            width: `min(calc(100vw - 32px), ${w})`,
            ...(title
              ? null
              : { display: "flex", flexDirection: "column", overflow: "hidden", maxHeight: "calc(100dvh - 8vh)" }),
            ...style,
          }}
        >
          {title ? (
            children
          ) : (
            // `max-h-*` in old call sites was relative to the full-screen
            // overlay; on this inner box it would cut the panel short (a
            // blank band at the bottom). The dialog already caps its height.
            <div className={`flex min-h-0 flex-1 flex-col ${className.replace(/(^|\s)max-h-\S+/g, " ")}`}>{children}</div>
          )}
        </DialogContent>
      </Dialog>
    );
  }

  const overlayProps = {
    className: `co-overlay flex justify-center ${center ? "items-center" : "items-start"}`,
    style: center ? undefined : { paddingTop: top },
  };
  const contentProps = {
    "aria-modal": true,
    "aria-labelledby": labelledBy,
    className: `co-pop-in max-w-[calc(100%-32px)] border border-hairline bg-bg1 shadow-elev-2 ${
      sheet ? "rounded-sheet" : "rounded-card"
    } ${className}`,
    style: { width, ...style },
  };

  return (
    <div ref={overlayExit} {...overlayProps} onMouseDown={onClose}>
      {manageFocus ? (
        // Classic editors can portal outside this panel and still need pointer and keyboard focus.
        <DialogPrimitive.Root open modal={false}>
          <DialogPrimitive.Content
            {...contentProps}
            {...focusProps}
            onEscapeKeyDown={(event) => event.preventDefault()}
            onInteractOutside={(event) => event.preventDefault()}
            onMouseDown={(event) => event.stopPropagation()}
          >
            {children}
          </DialogPrimitive.Content>
        </DialogPrimitive.Root>
      ) : (
        <div role="dialog" {...contentProps} onMouseDown={(event) => event.stopPropagation()}>
          {children}
        </div>
      )}
    </div>
  );
}
