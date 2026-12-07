import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import { newRule } from "../components/settings/RulesEditor";
import { useUi } from "../stores/ui";

/** "Create rule…" (#177, #199): open Settings › Rules & automations with a new
 *  rule whose condition is the thread's sender, ready to pick actions for.
 *  Shared by the thread row's context menu and the command bar. */
export async function createRuleFromThread(threadId: number) {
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
