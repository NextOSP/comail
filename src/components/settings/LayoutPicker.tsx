import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { setAppLayout, useAppLayout, type AppLayout } from "../../lib/layout";
import { Icon } from "../ui/Icon";
import { BetaBadge } from "../ui/BetaBadge";
import { fx, FxButton, useBetaUi } from "./betaKit";

/**
 * Settings > Appearance > Layout: pick the app's layout by clicking a picture
 * of it: classic (sidebar and list), three panes (sidebar, list and the open
 * email), or Focus. Per device, like the Focus flag it switches.
 */
export function LayoutPicker({ labelId }: { labelId?: string }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const value = useAppLayout();
  const options: { id: AppLayout; mock: ReactNode }[] = [
    { id: "classic", mock: <ClassicMock /> },
    { id: "panes", mock: <PanesMock /> },
    { id: "focus", mock: <FocusMock /> },
  ];
  return (
    <div>
      <div id={labelId} className={beta ? fx.settingLabel : "text-base text-ink"}>
        {t("settings:layout.label")}
      </div>
      <div className={beta ? fx.settingHint : "mt-0.5 text-xs text-ink-faint"}>{t("settings:layout.hint")}</div>
      <div
        className="mt-3 grid grid-cols-3 gap-3"
        role="radiogroup"
        aria-labelledby={labelId}
        // One Tab stop; the arrow keys move between the cards and Space or
        // Enter picks one (picking rebuilds the window, so arrows only move).
        onKeyDown={(e) => {
          const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
          if (!step) return;
          e.preventDefault();
          const cards = [...e.currentTarget.querySelectorAll<HTMLElement>("[role='radio']")];
          const at = cards.indexOf(document.activeElement as HTMLElement);
          cards[(Math.max(at, 0) + step + cards.length) % cards.length]?.focus();
        }}
      >
        {options.map(({ id, mock }) => {
          const selected = value === id;
          return (
            <FxButton
              key={id}
              type="button"
              role="radio"
              aria-checked={selected}
              tabIndex={selected ? 0 : -1}
              onClick={() => setAppLayout(id)}
              fx={fx.pictureCard}
              className={`group relative flex flex-col overflow-hidden rounded-card border-2 text-start transition-colors ${
                selected ? "border-accent" : "border-hairline hover:border-hairline-strong"
              }`}
            >
              <div className="h-[96px] bg-bg0 p-2">{mock}</div>
              <div className="flex items-center justify-between gap-2 border-t border-hairline bg-bg1 px-3 py-2">
                <span className={`flex min-w-0 items-center gap-1.5 text-base ${selected ? "font-semibold text-ink" : "text-ink-muted"}`}>
                  <span className="truncate">{t(`settings:layout.${id}`)}</span>
                  {id === "focus" && <BetaBadge />}
                </span>
                <span
                  className={`flex size-4 shrink-0 items-center justify-center rounded-full ${
                    selected ? "bg-accent text-on-accent" : "border border-hairline-strong text-transparent"
                  }`}
                >
                  <Icon name="check" size={10} />
                </span>
              </div>
            </FxButton>
          );
        })}
      </div>
    </div>
  );
}

function Bar({ w, strong = false }: { w: string; strong?: boolean }) {
  return <span className={`block h-[4px] shrink-0 rounded-full ${strong ? "bg-ink-muted/60" : "bg-ink-faint/30"}`} style={{ width: w }} />;
}

/** The folder menu: a quiet strip of short bars. */
function Menu() {
  return (
    <div className="flex w-[22%] shrink-0 flex-col gap-[7px] border-e border-hairline bg-bg2/60 p-1.5 pt-2">
      <Bar w="80%" strong />
      <Bar w="65%" />
      <Bar w="72%" />
      <Bar w="55%" />
      <Bar w="68%" />
    </div>
  );
}

function Frame({ children }: { children: ReactNode }) {
  return <div className="flex h-full overflow-hidden rounded-[6px] border border-hairline bg-bg1">{children}</div>;
}

function ClassicMock() {
  const rows = ["30%", "24%", "34%", "26%", "30%", "22%"];
  return (
    <Frame>
      <Menu />
      <div className="flex flex-1 flex-col gap-[8px] p-2">
        {rows.map((w, i) => (
          <div key={i} className="flex items-center gap-1.5">
            <span className={`size-[4px] shrink-0 rounded-full ${i < 2 ? "bg-info" : "bg-transparent"}`} />
            <Bar w={w} strong={i < 2} />
            <Bar w="46%" />
          </div>
        ))}
      </div>
    </Frame>
  );
}

function PanesMock() {
  return (
    <Frame>
      <Menu />
      <div className="flex w-[34%] shrink-0 flex-col border-e border-hairline">
        {[0, 1, 2].map((i) => (
          <div key={i} className={`flex flex-col gap-[4px] border-b border-hairline px-1.5 py-[6px] ${i === 0 ? "bg-accent/10" : ""}`}>
            <Bar w="60%" strong />
            <Bar w="85%" />
          </div>
        ))}
      </div>
      <div className="flex flex-1 flex-col gap-[6px] p-2">
        <Bar w="70%" strong />
        <Bar w="40%" />
        <span className="h-1" />
        <Bar w="90%" />
        <Bar w="84%" />
        <Bar w="88%" />
        <Bar w="50%" />
      </div>
    </Frame>
  );
}

function FocusMock() {
  return (
    <Frame>
      <div className="relative flex flex-1 flex-col items-center gap-[8px] px-[18%] pt-2.5">
        <Bar w="100%" strong />
        <Bar w="100%" />
        <Bar w="100%" />
        <Bar w="100%" />
        <span className="absolute bottom-2 h-[10px] w-[52%] rounded-full border border-hairline-strong bg-bg1" />
      </div>
    </Frame>
  );
}
