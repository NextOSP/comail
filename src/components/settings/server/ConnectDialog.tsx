import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { ServerCheck, ServerStatus } from "../../../ipc/types";
import { isThisComputer, readServerTarget } from "../../../lib/server";
import { serverErrorText, useServerHost } from "../../../queries/server";
import { Button } from "../../ui/Button";
import { FxFormField } from "../betaKit";
import { inputCls } from "../panelKit";
import { CopyLine, Notice, Part, ServerDialog } from "./ServerDialog";

/** Connect to a server that already runs somewhere, or that the person starts
 *  now on another machine (`install`). First the address, then the sign-in the
 *  server asks for. */
export function ConnectDialog({
  install = false,
  address = "",
  onClose,
  onConnected,
}: {
  install?: boolean;
  /** To sign in again to a known server. */
  address?: string;
  onClose: () => void;
  onConnected: (status: ServerStatus) => void;
}) {
  const { t } = useTranslation();
  const { data: host } = useServerHost();
  const [target, setTarget] = useState(address);
  const [found, setFound] = useState<ServerCheck | null>(null);
  const [setupCode, setSetupCode] = useState("");
  const [login, setLogin] = useState("");
  const [password, setPassword] = useState("");
  const [repeat, setRepeat] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Say it while they type: nothing else they enter would help.
  const typed = readServerTarget(target);
  const insecure = !typed.ok && typed.problem === "insecure_address";
  const mismatch = repeat !== "" && password !== repeat;
  const ready = !found
    ? target.trim() !== "" && !insecure
    : found.link === "pair" ||
      (login.trim() !== "" &&
        (found.needsSetup ? setupCode !== "" && password.length >= 10 && password === repeat : password !== ""));

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    try {
      if (!found) {
        const check = await call("server_check", { url: target.trim() });
        setFound(check);
        setSetupCode(check.setupCode ?? "");
        return;
      }
      const { url, fingerprint } = found;
      onConnected(
        found.link === "pair"
          ? await call("server_connect_link", { link: target.trim() })
          : found.needsSetup
            ? await call("server_set_up", { url, fingerprint, setupCode: setupCode.trim(), login: login.trim(), password })
            : await call("server_connect", { url, fingerprint, login: login.trim(), password }),
      );
    } catch (err) {
      setError(serverErrorText(err));
    } finally {
      setBusy(false);
    }
  }

  const back = () => {
    setFound(null);
    setPassword("");
    setRepeat("");
    setError(null);
  };

  return (
    <ServerDialog
      title={t(install ? "server:connect.otherTitle" : "server:connect.title")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t("server:move.cancel")}</Button>
          <Button variant="primary" type="submit" form="server-connect" busy={busy} disabled={!ready}>
            {t(!found ? "server:connect.next" : found.needsSetup ? "server:connect.create" : "server:connect.connect")}
          </Button>
        </>
      }
    >
      {install && !found && (
        <Part title={t("server:connect.runCommand")}>
          {host?.installCommand
            ? <CopyLine text={host.installCommand} />
            : <Notice tone="plain">{t("server:connect.noCommand")}</Notice>}
        </Part>
      )}
      <form id="server-connect" className="flex flex-col gap-4" onSubmit={(e) => void submit(e)}>
        {!found ? (
          <FxFormField
            label={t(install ? "server:connect.pasteLink" : "server:connect.target")}
            hint={t("server:connect.targetHint")}
            className={inputCls}
            value={target}
            onChange={(e) => {
              setTarget(e.target.value);
              setError(null);
            }}
            placeholder={install ? "slimmail://…" : "https://"}
            autoFocus
            autoComplete="off"
            spellCheck={false}
          />
        ) : (
          <>
            <div className="flex items-center gap-3">
              <div className="min-w-0 flex-1">
                <div className="truncate text-base font-medium text-ink">{found.url}</div>
                <div className="mt-0.5 text-xs text-ink-faint">
                  {t(found.fingerprint
                    ? "server:connect.pinned"
                    : isThisComputer(new URL(found.url).hostname) ? "server:connect.local" : "server:connect.trusted")}
                </div>
              </div>
              <Button size="sm" variant="ghost" onClick={back}>{t("server:connect.change")}</Button>
            </div>
            {found.link === "pair" ? (
              <p className="text-sm text-ink-muted">{t("server:connect.pair")}</p>
            ) : (
              <>
                {found.needsSetup && <p className="text-sm text-ink-muted">{t("server:connect.setup")}</p>}
                {found.needsSetup && !found.setupCode && (
                  <FxFormField
                    label={t("server:connect.setupCode")}
                    hint={t("server:connect.setupCodeHint")}
                    className={inputCls}
                    value={setupCode}
                    onChange={(e) => setSetupCode(e.target.value)}
                    autoFocus
                    autoComplete="off"
                    spellCheck={false}
                  />
                )}
                <FxFormField
                  label={t("server:connect.login")}
                  className={inputCls}
                  value={login}
                  onChange={(e) => setLogin(e.target.value)}
                  autoFocus={!found.needsSetup || found.setupCode != null}
                  autoComplete="username"
                  autoCapitalize="none"
                  spellCheck={false}
                />
                <FxFormField
                  type="password"
                  label={t(found.needsSetup ? "server:connect.newPassword" : "server:connect.password")}
                  hint={found.needsSetup ? t("server:connect.passwordHint") : undefined}
                  className={inputCls}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  autoComplete={found.needsSetup ? "new-password" : "current-password"}
                />
                {found.needsSetup && (
                  <FxFormField
                    type="password"
                    label={t("server:connect.repeat")}
                    className={inputCls}
                    value={repeat}
                    onChange={(e) => setRepeat(e.target.value)}
                    autoComplete="new-password"
                  />
                )}
              </>
            )}
          </>
        )}
        {(insecure || error || mismatch) && (
          <Notice>
            {insecure ? t("server:errors.insecure_address") : error ?? t("server:connect.mismatch")}
          </Notice>
        )}
      </form>
    </ServerDialog>
  );
}
