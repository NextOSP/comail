import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { ServerCheck, ServerStatus } from "../../../ipc/types";
import { parseError } from "../../../ipc/errors";
import { formatFingerprint, isThisComputer, needsNewLink, readServerTarget } from "../../../lib/server";
import { serverErrorText, useServerHost } from "../../../queries/server";
import { Button } from "../../ui/Button";
import { Segmented } from "../../ui/Field";
import { FxFormField } from "../betaKit";
import { inputCls } from "../panelKit";
import { LinkHelp } from "./LinkHelp";
import { CopyLine, Notice, Part, ServerDialog } from "./ServerDialog";

/**
 * - "install": start one now on another machine.
 * - "connect": one that already runs somewhere.
 * - "signIn": the known server signed this computer out.
 * - "newAddress": the known server moved.
 * - "newLink": its certificate changed, so only a fresh link will do.
 * - "rightServer": another server answers at its address.
 */
export type ConnectPurpose = "install" | "connect" | "signIn" | "newAddress" | "newLink" | "rightServer";

const TITLES: Record<ConnectPurpose, string> = {
  install: "server:connect.otherTitle",
  connect: "server:connect.title",
  signIn: "server:connect.signInTitle",
  newAddress: "server:connect.addressTitle",
  newLink: "server:connect.newLinkTitle",
  rightServer: "server:connect.newLinkTitle",
};

const INTROS: Partial<Record<ConnectPurpose, string>> = {
  newAddress: "server:connect.addressIntro",
  newLink: "server:connect.newLinkIntro",
  rightServer: "server:connect.rightServerIntro",
};

/** The known server, so its password is enough: the certificate is pinned. */
const known = (status: ServerStatus): ServerCheck | null =>
  status.url ? { url: status.url, fingerprint: status.fingerprint, needsSetup: false, link: null, setupCode: null } : null;

/** First the address, then the sign-in the server asks for. */
export function ConnectDialog({
  purpose,
  status,
  onClose,
  onConnected,
  onDisconnect,
}: {
  purpose: ConnectPurpose;
  status: ServerStatus;
  onClose: () => void;
  onConnected: (status: ServerStatus) => void;
  onDisconnect: () => void;
}) {
  const { t } = useTranslation();
  const { data: host } = useServerHost();
  const install = purpose === "install";
  const intro = INTROS[purpose];
  const [target, setTarget] = useState("");
  const [found, setFound] = useState<ServerCheck | null>(() => (purpose === "signIn" ? known(status) : null));
  const [help, setHelp] = useState(purpose !== "connect" && !install);
  const [method, setMethod] = useState<"docker" | "direct">("docker");
  const [setupCode, setSetupCode] = useState("");
  const [login, setLogin] = useState(purpose === "signIn" ? status.login ?? "" : "");
  const [password, setPassword] = useState("");
  const [repeat, setRepeat] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The server couldn't prove it is the known one. There is deliberately no
   *  way to connect anyway. */
  const [unproven, setUnproven] = useState(false);
  /** This computer still belongs to another server: leaving that one comes first. */
  const [elsewhere, setElsewhere] = useState(false);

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
    setElsewhere(false);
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
      const { code } = parseError(err);
      if (code === "server_unproven") {
        setUnproven(true);
        return;
      }
      setError(serverErrorText(err));
      setElsewhere(code === "other_server");
      // Only another link helps now, so go back to where one is pasted.
      if (needsNewLink(code) && !found?.needsSetup) {
        setFound(null);
        setHelp(true);
      }
    } finally {
      setBusy(false);
    }
  }

  // Docker first: it is the way that keeps the machine tidy.
  const commands = [...(host?.installCommands ?? [])].sort((a, b) => Number(b.method === "docker") - Number(a.method === "docker"));
  const command = commands.find((c) => c.method === method) ?? commands[0];
  const sameCertificate = status.state !== "off" && purpose !== "signIn" &&
    found?.fingerprint != null && found.fingerprint === status.fingerprint;

  const back = () => {
    setFound(null);
    setUnproven(false);
    setPassword("");
    setRepeat("");
    setError(null);
  };

  if (unproven && found) {
    return (
      <ServerDialog
        title={t("server:unproven.title")}
        onClose={onClose}
        footer={
          <>
            <Button variant="ghost" onClick={onDisconnect}>{t("server:disconnect.action")}</Button>
            <Button
              variant="primary"
              autoFocus
              onClick={() => {
                back();
                setTarget("");
                setHelp(true);
              }}
            >
              {t("server:unproven.otherLink")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-ink">{t("server:unproven.body", { url: found.url })}</p>
        <Part title={t("server:unproven.restoreTitle")}>
          <p className="text-sm text-ink-muted">{t("server:unproven.restore")}</p>
        </Part>
        <Part title={t("server:unproven.newTitle")}>
          <p className="text-sm text-ink-muted">{t("server:unproven.new")}</p>
        </Part>
        <details className="text-xs">
          <summary className="cursor-pointer text-ink-muted">{t("server:unproven.details")}</summary>
          <dl className="mt-2 flex flex-col gap-2">
            {([["expected", status.fingerprint], ["seen", found.fingerprint]] as const).map(([key, value]) => value && (
              <div key={key}>
                <dt className="text-ink-faint">{t(`server:stopped.${key}`)}</dt>
                <dd className="font-mono leading-5 text-ink select-text">{formatFingerprint(value)}</dd>
              </div>
            ))}
          </dl>
        </details>
      </ServerDialog>
    );
  }

  return (
    <ServerDialog
      title={t(TITLES[purpose])}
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
          {commands.length > 1 && (
            <div className="mb-2 flex">
              <Segmented
                value={command!.method}
                onChange={setMethod}
                options={commands.map((c) => ({ value: c.method, label: t(`server:method.${c.method}`) }))}
              />
            </div>
          )}
          {command
            ? <CopyLine text={command.command} />
            : <Notice tone="plain">{t("server:connect.noCommand")}</Notice>}
        </Part>
      )}
      {!found && intro && (
        <p className="text-sm text-ink-muted">
          {t(intro)}
        </p>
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
              setElsewhere(false);
            }}
            placeholder={install ? "slimemail://…" : "https://"}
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
                  {t(purpose === "signIn" && !target && found.fingerprint
                    ? "server:connect.known"
                    : found.fingerprint
                    ? "server:connect.pinned"
                    : isThisComputer(new URL(found.url).hostname) ? "server:connect.local" : "server:connect.trusted")}
                </div>
              </div>
              <Button size="sm" variant="ghost" onClick={back}>{t(purpose === "signIn" && !target ? "server:connect.useLink" : "server:connect.change")}</Button>
            </div>
            {sameCertificate && <Notice tone="plain">{t("server:connect.sameServer")}</Notice>}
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
        {elsewhere && error && (
          <Button size="sm" variant="ghost" className="self-start" onClick={onDisconnect}>{t("server:disconnect.action")}</Button>
        )}
      </form>
      {!found && !install && (help ? <LinkHelp /> : (
        <button type="button" className="self-start text-sm font-medium text-accent hover:underline" onClick={() => setHelp(true)}>
          {t("server:help.open")}
        </button>
      ))}
    </ServerDialog>
  );
}
