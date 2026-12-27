import { useState } from "react";
import { useTranslation } from "react-i18next";
import { openUrl } from "@tauri-apps/plugin-opener";
import { call } from "../../../ipc/commands";
import { MOCK_MODE } from "../../../ipc/mock";
import { MOCK_SERVER_SCENARIOS, setMockServerScenario, type MockServerScenario } from "../../../ipc/mockServer";
import type { ServerStatus } from "../../../ipc/types";
import { relativeTime } from "../../../lib/format";
import { formatFingerprint, moveOnHold, moveRunning, nextStep, oldCopies, serverStopped } from "../../../lib/server";
import {
  devicesKey,
  serverErrorText,
  setServerHost,
  useServerDevices,
  useServerHost,
  useServerMove,
  useServerStatus,
} from "../../../queries/server";
import { queryClient } from "../../../queries/client";
import { useUi } from "../../../stores/ui";
import { Button } from "../../ui/Button";
import { Select, Toggle } from "../../ui/Field";
import { Icon } from "../../ui/Icon";
import { ConfirmButton, SettingRow, SettingsGroup } from "../panelKit";
import { Notice } from "./ServerDialog";
import { afterConnecting, ServerDialogs, type OpenDialog } from "./ServerDialogs";
import { useHostStart } from "./useHostStart";

const DOT: Record<ServerStatus["state"], string> = {
  off: "var(--bg4)",
  connecting: "var(--info)",
  online: "var(--ok)",
  offline: "var(--star)",
  signed_out: "var(--danger)",
  certificate_changed: "var(--danger)",
  other_server: "var(--danger)",
};

const GUIDE_URL = "https://github.com/DeanOpen/slim-email-server/blob/master/docs/setup.md";
const openGuide = () => void openUrl(GUIDE_URL).catch(() => window.open(GUIDE_URL, "_blank"));

const showError = (err: unknown) =>
  useUi.getState().pushToast({ kind: "error", message: serverErrorText(err) });

/** Settings > Sync > "Your own server". */
export function ServerSettings() {
  const { data: status } = useServerStatus();
  const [dialog, setDialog] = useState<OpenDialog | null>(null);
  if (!status) return null;

  const goOn = (next: ServerStatus) => afterConnecting(next, setDialog);

  return (
    <>
      {status.state === "off" ? <NotConnected open={setDialog} onHosted={goOn} />
        : serverStopped(status.state) ? <Stopped status={status} open={setDialog} />
        : <Connected status={status} open={setDialog} onHosted={goOn} />}
      {MOCK_MODE && <DemoStates />}

      <ServerDialogs status={status} dialog={dialog} setDialog={setDialog} />
    </>
  );
}

function NotConnected({ open, onHosted }: { open: (d: OpenDialog) => void; onHosted: (s: ServerStatus) => void }) {
  const { t } = useTranslation();
  const { data: host } = useServerHost();
  const [atSignIn, setAtSignIn] = useState(true);
  const { starting, start } = useHostStart(onHosted);
  const existing = host?.existing === true;

  return (
    <SettingsGroup title={t("server:title")}>
      <div className="!py-5">
        <p className="text-base font-medium text-ink">{t("server:pitch.lead")}</p>
        <ul className="mt-3 flex flex-col gap-2 text-sm text-ink">
          {(["send", "same", "own"] as const).map((key) => (
            <li key={key} className="flex items-start gap-2.5">
              <Icon name="check" size={14} className="mt-0.5 shrink-0 text-accent" />
              {t(`server:pitch.${key}`)}
            </li>
          ))}
        </ul>
        <div className="mt-5 flex flex-wrap items-center gap-2">
          <Button size="sm" variant={host?.supported ? "secondary" : "primary"} onClick={() => open("install")}>{t("server:pitch.setUp")}</Button>
          <Button size="sm" onClick={() => open("connect")}>{t("server:host.existing")}</Button>
          <Button size="sm" variant="ghost" onClick={() => openGuide()}>{t("server:pitch.guide")}</Button>
        </div>
        <p className="mt-3 text-xs text-ink-muted">{t("server:pitch.move")}</p>
      </div>
      {host?.supported && (
        <div>
          <SettingRow
            label={t(existing ? "server:host.reconnect" : "server:host.here")}
            hint={t(existing ? "server:host.reconnectHint" : "server:host.hereHint")}
          >
            <Button size="sm" variant="primary" busy={starting} onClick={() => void start(atSignIn)}>
              {t(existing
                ? starting ? "server:host.reconnecting" : "server:host.reconnectAction"
                : starting ? "server:host.starting" : "server:host.start")}
            </Button>
          </SettingRow>
          <div className="mt-3">
            <SettingRow label={t("server:host.atSignIn")} hint={t("server:host.atSignInHint")}>
              <Toggle checked={atSignIn} onChange={setAtSignIn} label={t("server:host.atSignIn")} />
            </SettingRow>
          </div>
          {host.state === "failed" && !starting && host.error && (
            <div className="mt-3">
              <Notice>{t("server:host.failed", { reason: host.error.message })}</Notice>
            </div>
          )}
        </div>
      )}
    </SettingsGroup>
  );
}

/** The certificate changed. There is deliberately no way to go on. */
function Stopped({ status, open }: { status: ServerStatus; open: (d: OpenDialog) => void }) {
  const { t } = useTranslation();
  // Another certificate may be an attack; another server is usually a mix-up.
  const other = status.state === "other_server";
  const text = other ? "server:otherServer" : "server:stopped";
  return (
    <SettingsGroup title={t("server:title")}>
      <div role="alert">
        <div className="flex items-center gap-2 text-base font-medium text-danger">
          <Icon name="alert" size={16} className="shrink-0" />
          {t(`${text}.title`)}
        </div>
        <p className="mt-2 text-sm text-ink">{t(`${text}.body`, { url: status.url })}</p>
        {other && status.waitingChanges > 0 && (
          <p className="mt-2 text-sm text-ink">{t("server:status.waiting", { count: status.waitingChanges })}</p>
        )}
        {!other && <dl className="mt-3 flex flex-col gap-2 text-xs">
          {([["expected", status.fingerprint], ["seen", status.seenFingerprint]] as const).map(([key, value]) => value && (
            <div key={key}>
              <dt className="text-ink-faint">{t(`server:stopped.${key}`)}</dt>
              <dd className="font-mono leading-5 text-ink select-text">{formatFingerprint(value)}</dd>
            </div>
          ))}
        </dl>}
        <p className="mt-3 text-sm text-ink-muted">{t(`${text}.todo`)}</p>
        <div className="mt-3 flex flex-wrap gap-2">
          <Button size="sm" onClick={() => open(other ? "rightServer" : "newLink")}>{t("server:stopped.newLink")}</Button>
          <Button size="sm" variant="ghost" onClick={() => open("disconnect")}>{t("server:disconnect.action")}</Button>
        </div>
      </div>
    </SettingsGroup>
  );
}

function Connected({
  status,
  open,
  onHosted,
}: {
  status: ServerStatus;
  open: (d: OpenDialog) => void;
  onHosted: (s: ServerStatus) => void;
}) {
  const { t } = useTranslation();
  const { starting, start } = useHostStart(onHosted);
  const { data: host } = useServerHost();
  const { data: move } = useServerMove();
  const step = nextStep(status);
  const signedOut = status.state === "signed_out";
  const waiting = t("server:status.waiting", { count: status.waitingChanges });

  return (
    <>
      <SettingsGroup title={t("server:title")}>
        <SettingRow
          label={
            <span className="flex items-center gap-2">
              <span className="size-2 shrink-0 rounded-full" style={{ background: DOT[status.state] }} />
              {t(`server:status.${status.state}`)}
            </span>
          }
          hint={
            <>
              <span className="block break-all">{status.url}{status.login && ` · ${status.login}`}</span>
              <span className="block">
                {status.lastSyncAt == null
                  ? t("server:status.never")
                  : t("server:status.lastSync", { when: relativeTime(status.lastSyncAt) })}
                {" · "}{waiting}
              </span>
              {(status.state === "offline" || signedOut) && (
                <span className="mt-1 block text-ink-muted">
                  {t(signedOut ? "server:status.signedOutHint" : "server:status.offlineHint")}
                </span>
              )}
            </>
          }
        >
          {signedOut ? (
            status.hostedHere ? (
              <Button size="sm" variant="primary" busy={starting} onClick={() => void start(host?.startAtSignIn ?? true)}>
                {t(starting ? "server:host.reconnecting" : "server:host.reconnectAction")}
              </Button>
            ) : (
              <Button size="sm" variant="primary" onClick={() => open("signIn")}>{t("server:status.signIn")}</Button>
            )
          ) : status.state === "offline" && !status.hostedHere && (
            <Button size="sm" onClick={() => open("newAddress")}>{t("server:status.newAddress")}</Button>
          )}
        </SettingRow>

        {moveOnHold(move) ? (
          <SettingRow
            label={t("server:move.rowHeld")}
            hint={t("server:move.rowHeldHint", { count: move?.held.length ?? 0 })}
          >
            <Button size="sm" variant="primary" onClick={() => open("move")}>{t("server:move.rowShow")}</Button>
          </SettingRow>
        ) : moveRunning(move) ? (
          <SettingRow label={t("server:move.rowRunning")} hint={t(`server:move.step.${move!.phase}`)}>
            <Button size="sm" onClick={() => open("move")}>{t("server:move.rowShow")}</Button>
          </SettingRow>
        ) : step === "recovery" ? (
          <SettingRow label={t("server:recovery.row")} hint={t("server:recovery.rowHint")}>
            <Button size="sm" variant="primary" onClick={() => open("recovery")}>{t("server:recovery.show")}</Button>
          </SettingRow>
        ) : step === "move" && (
          <SettingRow label={t("server:move.row")} hint={t("server:move.rowHint")}>
            <Button size="sm" variant="primary" disabled={status.state !== "online"} onClick={() => open("move")}>
              {t("server:move.rowAction")}
            </Button>
          </SettingRow>
        )}

        {status.hostedHere && <HostHere />}
        {status.fingerprint && (
          <SettingRow label={t("server:status.fingerprint")} hint={t("server:status.fingerprintHint")} stacked>
            <code className="block font-mono text-xs leading-5 text-ink-muted select-text">
              {formatFingerprint(status.fingerprint)}
            </code>
          </SettingRow>
        )}
        {status.backupPath && (
          <SettingRow
            label={t("server:status.backup")}
            hint={<span className="font-mono break-all select-text">{status.backupPath}</span>}
          >
            {null}
          </SettingRow>
        )}
        <SettingRow label={t("server:disconnect.row")} hint={t("server:disconnect.rowHint")}>
          <Button size="sm" variant="danger" disabled={moveRunning(move)} onClick={() => open("disconnect")}>
            {t("server:disconnect.action")}
          </Button>
        </SettingRow>
      </SettingsGroup>
      {!signedOut && <Devices online={status.state === "online"} onAdd={() => open("pair")} />}
    </>
  );
}

function HostHere() {
  const { t } = useTranslation();
  const { data: host } = useServerHost();
  const [busy, setBusy] = useState(false);
  if (!host) return null;
  const running = host.state === "running";

  async function run(action: () => ReturnType<typeof stop>) {
    setBusy(true);
    try {
      setServerHost(await action());
    } catch (err) {
      showError(err);
    } finally {
      setBusy(false);
    }
  }
  const stop = () => call("server_host_stop", {});
  const start = (startAtSignIn: boolean) => call("server_host_start", { startAtSignIn });

  return (
    <>
      <SettingRow
        label={t(running ? "server:host.isServer" : "server:host.isStopped")}
        hint={running ? t("server:host.isServerHint", { url: host.url }) : t("server:host.isStoppedHint")}
      >
        {running ? (
          <ConfirmButton
            label={t("server:host.stop")}
            confirmLabel={t("server:host.stopConfirm")}
            onConfirm={() => void run(stop)}
          />
        ) : (
          <Button size="sm" variant="primary" busy={busy || host.state === "starting"} onClick={() => void run(() => start(true))}>
            {t("server:host.startAgain")}
          </Button>
        )}
      </SettingRow>
      {running && (
        <SettingRow label={t("server:host.atSignIn")} hint={t("server:host.atSignInHint")}>
          <Toggle
            checked={host.startAtSignIn}
            disabled={busy}
            onChange={(on) => void run(() => start(on))}
            label={t("server:host.atSignIn")}
          />
        </SettingRow>
      )}
    </>
  );
}

function Devices({ online, onAdd }: { online: boolean; onAdd: () => void }) {
  const { t } = useTranslation();
  const { data: devices } = useServerDevices(online);
  const old = new Set(oldCopies(devices ?? []).map((d) => d.id));

  async function revoke(id: string, name: string) {
    try {
      await call("server_revoke_device", { id });
      await queryClient.invalidateQueries({ queryKey: devicesKey });
      useUi.getState().pushToast({ kind: "info", message: t("server:devices.revoked", { name }) });
    } catch (err) {
      showError(err);
    }
  }

  return (
    <SettingsGroup
      title={t("server:devices.title")}
      actions={<Button size="sm" icon="plus" disabled={!online} onClick={onAdd}>{t("server:devices.add")}</Button>}
    >
      {!devices || !online ? (
        <p className="text-sm text-ink-faint">{online ? "…" : t("server:devices.unavailable")}</p>
      ) : (
        devices.map((d) => (
          <SettingRow
            key={d.id}
            label={d.name}
            hint={d.current
              ? t("server:devices.current")
              : t(old.has(d.id) ? "server:devices.oldCopy" : "server:devices.lastSeen", { when: relativeTime(d.lastSeen) })}
          >
            {!d.current && (
              <ConfirmButton
                label={t("server:devices.revoke")}
                ariaLabel={t("server:devices.revokeDevice", { name: d.name })}
                confirmLabel={t("server:devices.revokeConfirm")}
                onConfirm={() => void revoke(d.id, d.name)}
              />
            )}
          </SettingRow>
        ))
      )}
    </SettingsGroup>
  );
}

export function Protection() {
  const { t } = useTranslation();
  return (
    <SettingsGroup title={t("server:protect.title")}>
      <ul className="flex flex-col gap-2 text-sm text-ink-muted">
        {(["connection", "disk", "passwords", "devices", "limit"] as const).map((key) => (
          <li key={key} className={`flex gap-2.5 ${key === "limit" ? "text-ink" : ""}`}>
            <Icon
              name={key === "limit" ? "alert" : "check"}
              size={15}
              className={`mt-0.5 shrink-0 ${key === "limit" ? "text-ink-muted" : "text-ok"}`}
            />
            {t(`server:protect.${key}`)}
          </li>
        ))}
      </ul>
    </SettingsGroup>
  );
}

/** Browser demo only, so it isn't translated: jump to any state. */
function DemoStates() {
  const [scenario, setScenario] = useState<MockServerScenario | "">("");
  return (
    <SettingsGroup title="Demo">
      <SettingRow label="Server state" hint="Only in the browser demo. Addresses starting with down, selfsigned or new, and the password wrong, also do something.">
        <Select
          aria-label="Server state"
          value={scenario}
          onChange={(e) => {
            const next = e.target.value as MockServerScenario;
            setScenario(next);
            setMockServerScenario(next);
            void queryClient.invalidateQueries();
          }}
        >
          <option value="" disabled>Choose…</option>
          {MOCK_SERVER_SCENARIOS.map((s) => <option key={s} value={s}>{s}</option>)}
        </Select>
      </SettingRow>
    </SettingsGroup>
  );
}
