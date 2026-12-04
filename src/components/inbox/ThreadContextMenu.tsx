import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import { newRule } from "../settings/RulesEditor";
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

/** "Create rule…" (#177): open Settings › Rules & automations with a new rule
 *  whose condition is the thread's sender, ready to pick actions for. */
async function createRuleFromThread(threadId: number) {
  const ui = useUi.getState();
  try {
    const detail = await call("get_thread", { threadId });
    const msgs = detail.messages;
    const from =
      [...msgs].reverse().find((m) => !m.isOutgoing && !m.isDraft)?.from ?? msgs[msgs.length - 1]?.from;
    const email = from?.email?.toLowerCase();
    if (!email) return;
    ui.set({
      ruleSeed: newRule({
        name: i18n.t("common:contextMenu.ruleName", { sender: from?.name || email }),
        condition: { kind: "sender", op: "equals", value: email },
      }),
      panel: "settings",
      settingsTab: "ai_automation",
    });
  } catch (err) {
    ui.pushToast({ kind: "error", message: errorMessage(err) });
  }
}
