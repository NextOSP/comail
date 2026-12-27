import { useState } from "react";
import { useTranslation } from "react-i18next";
import { LINK_COMMANDS } from "../../../lib/server";
import { Segmented } from "../../ui/Field";
import { CopyLine, Part } from "./ServerDialog";

type Method = keyof typeof LINK_COMMANDS;

/** Every way to get back in: a command on the server, another device, or the
 *  password. */
export function LinkHelp() {
  const { t } = useTranslation();
  const [method, setMethod] = useState<Method>("compose");
  return (
    <Part title={t("server:help.title")}>
      <p className="mb-2 text-sm text-ink-muted">{t("server:help.run")}</p>
      <div className="mb-2 flex">
        <Segmented
          value={method}
          onChange={setMethod}
          options={(Object.keys(LINK_COMMANDS) as Method[]).map((m) => ({ value: m, label: t(`server:method.${m}`) }))}
        />
      </div>
      <CopyLine text={LINK_COMMANDS[method]} />
      {method === "compose" && <p className="mt-1.5 text-xs text-ink-faint">{t("server:help.folder")}</p>}
      <ul className="mt-3 flex flex-col gap-1.5 text-sm text-ink-muted">
        <li>{t("server:help.device")}</li>
        <li>{t("server:help.password")}</li>
      </ul>
    </Part>
  );
}
