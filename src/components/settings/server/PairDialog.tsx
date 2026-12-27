import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { ServerPairingCode } from "../../../ipc/types";
import { encodeQr, qrPath } from "../../../lib/qr";
import { clockText, secondsLeft } from "../../../lib/server";
import { devicesKey, serverErrorText } from "../../../queries/server";
import { queryClient } from "../../../queries/client";
import { useCopyFeedback } from "../../kit/lib/use-copy-feedback";
import { Button } from "../../ui/Button";
import { Notice, ServerDialog } from "./ServerDialog";

/** Always dark on white, also in the dark theme: many cameras can't read an
 *  inverted code. */
function QrCode({ text, label, faded }: { text: string; label: string; faded: boolean }) {
  const modules = useMemo(() => encodeQr(text), [text]);
  const size = modules.length + 8;
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`-4 -4 ${size} ${size}`}
      shapeRendering="crispEdges"
      className={`size-56 rounded-control transition-opacity ${faded ? "opacity-15" : ""}`}
    >
      <rect x={-4} y={-4} width={size} height={size} fill="#fff" />
      <path d={qrPath(modules)} fill="#000" />
    </svg>
  );
}

export function PairDialog({ hostedHere, onClose }: { hostedHere: boolean; onClose: () => void }) {
  const { t } = useTranslation();
  const { state, copy } = useCopyFeedback();
  const [code, setCode] = useState<ServerPairingCode | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now);

  const renew = useCallback(() => {
    setError(null);
    void call("server_pairing_code", {}).then(
      (next) => {
        setNow(Date.now());
        setCode(next);
      },
      (err) => {
        setCode(null);
        setError(serverErrorText(err));
      },
    );
  }, []);

  useEffect(() => {
    renew();
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => {
      clearInterval(tick);
      void queryClient.invalidateQueries({ queryKey: devicesKey });
    };
  }, [renew]);

  const left = code ? secondsLeft(code.expiresAt, now) : 0;
  const expired = code != null && left === 0;

  return (
    <ServerDialog
      title={t("server:pair.title")}
      onClose={onClose}
      footer={<Button variant="primary" onClick={onClose}>{t("server:pair.done")}</Button>}
    >
      <p className="text-sm text-ink-muted">
        {t("server:pair.body")} {hostedHere && t("server:pair.sameNetwork")}
      </p>
      {error ? (
        <Notice>
          <p>{error}</p>
          <Button size="sm" className="mt-2" onClick={renew}>{t("server:move.retry")}</Button>
        </Notice>
      ) : (
        <div className="flex flex-col items-center gap-3">
          <div className="relative flex size-56 items-center justify-center">
            {code && <QrCode text={code.link} label={t("server:pair.alt")} faded={expired} />}
            {expired && (
              <div className="absolute">
                <Button variant="primary" onClick={renew}>{t("server:pair.again")}</Button>
              </div>
            )}
          </div>
          <p className="text-sm text-ink tabular-nums" role={expired ? "status" : undefined}>
            {code && (expired ? t("server:pair.expired") : t("server:pair.expires", { time: clockText(left) }))}
          </p>
          <Button size="sm" variant="ghost" disabled={!code || expired} onClick={() => code && void copy(code.link)}>
            {t(state === "copied" ? "server:pair.copied" : "server:pair.copy")}
          </Button>
        </div>
      )}
      <p className="text-xs text-ink-faint">{t("server:pair.secret")}</p>
    </ServerDialog>
  );
}
