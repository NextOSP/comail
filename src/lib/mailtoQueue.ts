import { useUi } from "../stores/ui";
import { parseMailto, type MailtoFields } from "./mailto";

const waiting: MailtoFields[] = [];

export function openWaitingMailto() {
  const ui = useUi.getState();
  if (ui.composer) return;
  const fields = waiting.shift();
  if (!fields) return;
  ui.set({ panel: null, paletteOpen: false, addAccountOpen: false });
  ui.openComposer({ mode: "new", initial: fields });
}

export function receiveMailtos(urls: string[]) {
  for (const url of urls) {
    const fields = parseMailto(url);
    if (fields) waiting.push(fields);
  }
  openWaitingMailto();
}
