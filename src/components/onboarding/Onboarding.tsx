import { useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Button, IconButton } from "../ui/Button";
import { useBetaUi } from "../../lib/betaUi";
import { overlayExit } from "../../lib/exitAnimation";
import { Modal } from "../ui/Modal";
import { fx } from "../settings/betaKit";
import s from "./onboarding.module.css";
import { ImapForm, OAuthButtons, useOAuth } from "./connect";

/**
 * The add-account modal opened from Settings (first run uses OnboardingFlow).
 * Opens straight on the IMAP form; Back reveals the OAuth sign-in options.
 *
 * It opens on top of Settings, which renders above the app root (the root is
 * its own stacking context, and the kit dialog portals to <body>), so this
 * modal has to live at that level too. BETA goes through the kit dialog, so it
 * joins the same layer stack as Settings: it stacks above it and owns focus
 * and outside clicks while open. Classic portals its overlay to <body>.
 */
export function AddAccountModal({ onClose }: { onClose: () => void }) {
  const beta = useBetaUi();
  if (beta) {
    return (
      <Modal onClose={onClose} width={420} labelledBy={TITLE_ID} className={`${s.scope} ${fx.scope}`}>
        <AddAccountCard onClose={onClose} bare />
      </Modal>
    );
  }
  return createPortal(
    <div ref={overlayExit} className="co-overlay flex">
      <AddAccountCard onClose={onClose} />
    </div>,
    document.body,
  );
}

const TITLE_ID = "add-account-title";

/**
 * The add-account form. `bare` renders just the content, for a host dialog
 * that brings the card and backdrop; otherwise it fills its overlay with a
 * click-to-close backdrop around its own card.
 */
export function AddAccountCard({ onClose, bare = false }: { onClose: () => void; bare?: boolean }) {
  const { t } = useTranslation();
  const [showForm, setShowForm] = useState(true);
  const oauth = useOAuth({ onDone: onClose, onLeave: onClose });
  const beta = useBetaUi();

  const content = (
    <>
      <h1 id={TITLE_ID} className={beta ? "co-onb-title text-xl" : "text-xl font-semibold tracking-tight text-ink"}>
        {t("onboarding:titleAddAccount")}
      </h1>
      <p className="mt-1 mb-6 text-base text-ink-muted">{t("onboarding:subtitleAddAccount")}</p>

      {showForm ? (
        <ImapForm onDone={onClose} onBack={() => setShowForm(false)} />
      ) : (
        <div className="flex flex-col gap-2.5">
          {beta ? (
            <Button variant="primary" className="w-full" onClick={() => setShowForm(true)}>
              {t("onboarding:addAccountImapSmtp")}
            </Button>
          ) : (
          <button
            className="w-full rounded-control bg-accent py-2.5 text-md font-semibold text-on-accent transition-transform hover:brightness-110 active:scale-[0.99]"
            onClick={() => setShowForm(true)}
          >
            {t("onboarding:addAccountImapSmtp")}
          </button>
          )}
          <OAuthButtons oauth={oauth} />
        </div>
      )}
      {/* Last in the DOM, so opening focuses the first field instead of this
          button (and doesn't pop its tooltip); the wrapper carries the
          position, which the kit button's own styles would override. */}
      <div className="absolute top-4 right-4">
        <IconButton icon="close" label={t("onboarding:closeAria")} onClick={onClose} />
      </div>
    </>
  );

  if (bare) return <div className="relative min-h-0 overflow-y-auto p-8">{content}</div>;

  return (
    <div
      className="relative flex flex-1 items-center justify-center overflow-hidden"
      data-tauri-drag-region
      onMouseDown={onClose}
    >
      <div
        className={
          beta
            ? `co-pop-in relative z-10 max-h-[calc(100dvh-2rem)] w-[420px] overflow-y-auto p-8 ${s.card} ${s.scope} ${fx.scope}`
            : "co-pop-in relative z-10 max-h-[calc(100dvh-2rem)] w-[420px] overflow-y-auto rounded-sheet border border-hairline bg-bg1 p-8 shadow-elev-2"
        }
        onMouseDown={(e) => e.stopPropagation()}
      >
        {content}
      </div>
    </div>
  );
}
