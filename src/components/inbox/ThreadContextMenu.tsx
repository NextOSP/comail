import { useTranslation } from "react-i18next";
import { createRuleFromThread } from "../../lib/ruleFromThread";
import { runPrint } from "../../keyboard/commands";
import { buildCommandContext, mailboxAction, type CommandCtx } from "../../keyboard/context";
import { useShortcutHint } from "../../keyboard/registry";
import { activeMailView, useUi } from "../../stores/ui";
import { MenuDivider as Divider, MenuItem as Item, Popover } from "../ui/Menu";

/**
 * Right-click context menu for a thread row. Opened from ThreadList (targets +
 * pointer position stored in the ui store) and mounted globally in App. Every
 * action routes through the shared command context so auto-advance, undo toasts
 * and optimistic updates match the keyboard shortcuts exactly.
 */
export function ThreadContextMenu() {
  const { t } = useTranslation();
  const hint = useShortcutHint();
  const menu = useUi((s) => s.contextMenu);
  const view = useUi(activeMailView);
  const set = useUi((s) => s.set);
  const close = () => set({ contextMenu: null });

  if (!menu) return null;

  const targets = menu.targets;
  // Run a command-context verb against the menu's targets, then dismiss.
  const run = (fn: (ctx: CommandCtx) => void) => () => {
    close();
    fn(buildCommandContext(targets));
  };

  const single = targets.length === 1;

  return (
    <Popover x={menu.x} y={menu.y} onClose={close}>
      {single && (
        <>
          <Item
            label={t("common:contextMenu.open")}
            kbd={hint("open-thread")}
            onClick={run((c) => {
              if (c.targets.length === 1) useUi.getState().openThread(c.targets[0]);
            })}
          />
          <Divider />
          <Item label={t("common:focus.reply")} kbd={hint("reply")} onClick={run((c) => c.compose("reply"))} />
          <Item label={t("common:focus.replyAll")} onClick={run((c) => c.compose("reply_all"))} />
          <Item label={t("common:focus.forward")} kbd={hint("forward")} onClick={run((c) => c.compose("forward"))} />
          <Divider />
        </>
      )}
      <Item
        label={menu.unread ? t("common:contextMenu.markRead") : t("common:contextMenu.markUnread")}
        kbd={hint("read")}
        onClick={run((c) => c.toggleRead())}
      />
      <Item
        label={menu.starred ? t("common:contextMenu.unstar") : t("common:contextMenu.star")}
        kbd={hint("star")}
        onClick={run((c) => c.toggleStar())}
      />
      <Divider />
      <Item label={t("common:contextMenu.archive")} kbd={hint("mark-done")} onClick={run((c) => c.act("archive"))} />
      <Item label={t("common:contextMenu.snooze")} kbd={hint("snooze")} onClick={run((c) => c.openSnooze())} />
      <Item label={t("common:contextMenu.move")} kbd={hint("move-to-folder")} onClick={run((c) => c.openMove())} />
      <Item label={t("common:contextMenu.label")} kbd={hint("label")} onClick={run((c) => c.openLabel())} />
      {single && (
        <Item
          label={t("common:contextMenu.print")}
          kbd={hint("print-thread")}
          onClick={() => {
            close();
            void runPrint(targets[0]);
          }}
        />
      )}
      {single && (
        <Item
          label={t("common:contextMenu.createRule")}
          onClick={() => {
            close();
            void createRuleFromThread(targets[0]);
          }}
        />
      )}
      <Divider />
      <Item danger label={t(mailboxAction(view, "trash").labelKey ?? "common:contextMenu.trash")} kbd={hint("trash")} onClick={run((c) => c.act("trash"))} />
      <Item label={t(mailboxAction(view, "spam").labelKey ?? "common:contextMenu.spam")} kbd={hint("spam")} onClick={run((c) => c.act("spam"))} />
    </Popover>
  );
}
