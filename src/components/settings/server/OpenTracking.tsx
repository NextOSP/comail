import { useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../../ipc/commands";
import type { OpensResult } from "../../../ipc/types";
import { useSettings } from "../../../queries/hooks";
import { serverErrorText, useOpenTracking } from "../../../queries/server";
import { updateSettings } from "../../../queries/settings";
import { Button } from "../../ui/Button";
import { Toggle } from "../../ui/Field";
import { SettingRow, SettingsGroup } from "../panelKit";
import { Notice } from "./ServerDialog";

const RESULTS: readonly string[] = [
  "works", "no_address", "not_reachable", "wrong_certificate", "other_answer",
] satisfies OpensResult[];

/** Settings > Sync > "Open tracking": off unless the person turns it on. */
export function OpenTracking() {
  const { t } = useTranslation();
  const { data: settings } = useSettings();
  const { data: tracking } = useOpenTracking();
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  if (!settings || !tracking) return null;
  const on = settings.openTracking;

  async function test() {
    setTesting(true);
    setResult(null);
    try {
      const { result } = await call("server_opens_check", {});
      setResult({
        ok: result === "works",
        text: t(`server:opens.result.${RESULTS.includes(result) ? result : "unknown"}`),
      });
    } catch (err) {
      setResult({ ok: false, text: serverErrorText(err) });
    } finally {
      setTesting(false);
    }
  }

  return (
    <SettingsGroup title={t("server:opens.title")}>
      <SettingRow
        label={t("server:opens.label")}
        hint={
          <>
            <span className="block">{t("server:opens.hint")}</span>
            {tracking.reason && (
              <span className="mt-1 block text-ink-muted">{t(`server:opens.reason.${tracking.reason}`)}</span>
            )}
          </>
        }
      >
        {/* Turning it off always works. */}
        <Toggle
          checked={on}
          disabled={!on && !tracking.available}
          onChange={(openTracking) => void updateSettings({ openTracking })}
          label={t("server:opens.label")}
        />
      </SettingRow>
      {tracking.address && (
        <SettingRow
          label={t("server:opens.address")}
          hint={<span className="font-mono break-all select-text">{tracking.address}</span>}
        >
          <Button size="sm" busy={testing} onClick={() => void test()}>{t("server:opens.test")}</Button>
        </SettingRow>
      )}
      {result && (
        <div role="status">
          <Notice tone={result.ok ? "plain" : "danger"}>{result.text}</Notice>
        </div>
      )}
      <div>
        <ul className="list-disc space-y-1 ps-4 text-xs text-ink-muted">
          {(["ahead", "blocked", "who", "own", "consent", "stored"] as const).map((key) => (
            <li key={key}>{t(`server:opens.limits.${key}`)}</li>
          ))}
        </ul>
      </div>
    </SettingsGroup>
  );
}
