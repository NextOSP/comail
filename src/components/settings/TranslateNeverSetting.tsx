import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { Settings } from "../../ipc/types";
import { TRANSLATE_LANGUAGES, baseLanguage, languageName, sameLanguage } from "../../lib/translate";
import { updateSettings } from "../../queries/settings";
import { DropdownMenu } from "../kit/dropdown-menu/dropdown-menu";
import { Icon } from "../ui/Icon";

/** Settings › Don't translate: languages that never get a Translate offer,
 *  as removable chips, with a filterable "Add language" menu. */
export function TranslateNeverSetting({ settings }: { settings: Settings }) {
  const { t } = useTranslation();
  const never = settings.translateNever ?? [];

  const remove = (code: string) =>
    void updateSettings((cur) => ({
      translateNever: (cur.translateNever ?? []).filter((c) => !sameLanguage(c, code)),
    }));

  const items = useMemo(
    () =>
      TRANSLATE_LANGUAGES.filter((code) => !never.some((c) => sameLanguage(c, code))).map((code) => ({
        id: code,
        label: languageName(code),
        detail: languageName(code, code),
        onSelect: () =>
          void updateSettings((cur) => {
            const list = cur.translateNever ?? [];
            return list.some((c) => sameLanguage(c, code)) ? null : { translateNever: [...list, baseLanguage(code)] };
          }),
      })),
    [never],
  );

  return (
    <div className="flex flex-wrap items-center gap-2">
      {never.map((code) => (
        <span
          key={code}
          className="inline-flex h-8 items-center gap-1 rounded-full border border-hairline bg-bg1 pl-3 pr-1 text-sm text-ink"
        >
          {languageName(code)}
          <button
            type="button"
            onClick={() => remove(code)}
            aria-label={t("settings:translate.neverRemove", { language: languageName(code) })}
            title={t("settings:translate.neverRemove", { language: languageName(code) })}
            className="inline-flex size-6 items-center justify-center rounded-full text-ink-faint transition-colors hover:bg-bg2 hover:text-ink"
          >
            <Icon name="close" size={12} />
          </button>
        </span>
      ))}
      <DropdownMenu
        label={t("settings:translate.neverAdd")}
        icon={<Icon name="plus" size={14} />}
        items={items}
        align="start"
        dense
        filter={{ placeholder: t("thread:translate.findLanguage"), empty: t("thread:translate.noLanguage") }}
      />
    </div>
  );
}
