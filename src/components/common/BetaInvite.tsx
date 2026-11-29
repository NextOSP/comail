import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { setBetaUi, useBetaUi } from "../../lib/betaUi";
import { Button, IconButton } from "../ui/Button";
import { Icon } from "../ui/Icon";

/** Set once the invite has been answered (either way), so it shows only once
 *  per device. Per device like the beta flag itself. */
const SEEN_KEY = "comail:betaInviteSeen";
/** Let the app settle (sync, update check) before asking. */
const DELAY_MS = 2500;

function seen(): boolean {
  try {
    return localStorage.getItem(SEEN_KEY) === "1";
  } catch {
    // Storage blocked: don't nag on every launch.
    return true;
  }
}

function markSeen() {
  try {
    localStorage.setItem(SEEN_KEY, "1");
  } catch {
    /* storage blocked */
  }
}

/**
 * A small one-time card inviting people still on the classic layout to try
 * the new Focus layout. "Try it" switches right away; "Not now" closes it for
 * good. Settings > Appearance keeps the switch either way.
 */
export function BetaInvite({ ready }: { ready: boolean }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const reduce = useReducedMotion();
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (!ready || beta || seen()) return;
    const id = window.setTimeout(() => setOpen(true), DELAY_MS);
    return () => window.clearTimeout(id);
  }, [ready, beta]);

  const close = () => {
    markSeen();
    setOpen(false);
  };
  const tryIt = () => {
    markSeen();
    setOpen(false);
    setBetaUi(true);
  };

  return (
    <AnimatePresence>
      {open && !beta && (
        <motion.div
          role="dialog"
          aria-labelledby="beta-invite-title"
          aria-describedby="beta-invite-body"
          className="co-no-drag fixed bottom-4 left-4 z-40 w-[320px] max-w-[calc(100vw-32px)] rounded-card border border-hairline bg-bg1 p-4 shadow-elev-2"
          initial={reduce ? { opacity: 0 } : { opacity: 0, y: 12, scale: 0.98 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={reduce ? { opacity: 0 } : { opacity: 0, y: 6, scale: 0.98, transition: { duration: 0.14 } }}
          transition={reduce ? { duration: 0.12 } : { type: "spring", stiffness: 380, damping: 32 }}
        >
          <div className="flex items-start gap-3">
            <span className="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-control bg-accent/12 text-accent">
              <Icon name="sparkle" size={14} />
            </span>
            <div className="min-w-0 flex-1">
              <div id="beta-invite-title" className="text-base font-medium text-ink">
                {t("common:betaInvite.title")}
              </div>
              <p id="beta-invite-body" className="mt-1 text-sm text-ink-muted">
                {t("common:betaInvite.body")}
              </p>
            </div>
            <IconButton icon="close" label={t("common:betaInvite.later")} size="xs" onClick={close} className="-mt-0.5 -mr-1" />
          </div>
          <div className="mt-3 flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={close}>
              {t("common:betaInvite.later")}
            </Button>
            <Button size="sm" variant="primary" onClick={tryIt}>
              {t("common:betaInvite.try")}
            </Button>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
