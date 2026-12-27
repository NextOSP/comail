// Takes the README's screenshots (docs/screenshots) from the app's sample data: node scripts/readme-shots.mjs [name…]
// Run `pnpm dev` first; APP_URL says where it is. PLAYWRIGHT_CORE is the path to playwright-core/index.mjs and CHROME
// the browser to use.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const APP = process.env.APP_URL ?? "http://localhost:1420/";
const { chromium } = await import(process.env.PLAYWRIGHT_CORE ?? "playwright-core");
const out = process.env.OUT ?? fileURLToPath(new URL("../docs/screenshots/", import.meta.url));

/** The project notice, marked as seen so it doesn't cover the app. */
const notice = readFileSync(new URL("../NOTIFICATION.md", import.meta.url), "utf8").match(/^id: *(.+)$/m)?.[1].trim() ?? "";

const wait = ms => page => page.waitForTimeout(ms);
const press = (...keys) => async page => { for (const key of keys) { await page.keyboard.press(key); await page.waitForTimeout(450); } };
const type = (text, delay = 15) => page => page.keyboard.type(text, { delay });
const click = text => async page => { await page.getByText(text, { exact: false }).first().click(); await page.waitForTimeout(900); };
const settings = section => [press("Meta+Comma"), wait(900), async page => { await page.getByText(section, { exact: true }).first().click(); await page.waitForTimeout(700); }];
/** Rules and decision models to show, instead of empty lists. */
const example = {
  aiAutomationRules: [
    { id: "invoices", name: "Invoices from vendors", sourcePrompt: "", instruction: "It is an invoice or receipt from a vendor", enabled: true, actions: [{ kind: "add_label", value: "1" }, { kind: "subject_prefix", value: "[INVOICE]" }] },
    { id: "travel", name: "Trips", sourcePrompt: "", instruction: "It confirms a flight, train or hotel booking", enabled: true, actions: [{ kind: "star", value: "" }] },
    { id: "alerts", name: "Resolved alerts", sourcePrompt: "", instruction: "It says an incident is resolved", enabled: true, actions: [{ kind: "mark_read", value: "" }, { kind: "archive", value: "" }] },
  ],
  decisionProvider: "openrouter",
  decisionBackups: [{ provider: "openai", model: "", baseUrl: "", format: "" }],
};

const shots = {
  inbox: [],
  "inbox-dark": { dark: true, steps: [] },
  conversation: [click("Sync engine - IDLE reconnect storm")],
  "command-palette": [press("Meta+k"), type("snooze"), wait(600)],
  classic: { classic: true, dark: true, steps: [] },
  "three-panes": { panes: true, steps: [click("Sync engine - IDLE reconnect storm"), wait(900)] },
  search: [press("/"), type("reconnect"), press("Enter"), wait(1200)],
  "ask-ai": [press("/"), type("What is still open on the Quietloop acquisition?"), async page => { await page.getByRole("button", { name: /Ask AI/ }).first().click(); }, wait(600), press("Enter"), wait(6000)],
  attachments: [click("Q3 roadmap review"), click("q3-roadmap-v4.pdf"), wait(2500)],
  compose: [press("c"), wait(900), type("ana", 90), wait(900), press("Enter"), async page => { await page.getByPlaceholder("Subject").first().click(); }, type("Roadmap deck: notes on slides 7 and 11"), async page => { await page.locator("[contenteditable=true]").last().click(); }, type("Hi Ana,\n\nSlide 7: let's frame it as one hire plus a contractor budget. Slide 11: the March numbers still hold, p95 is within 3%.\n\nB.D."), wait(1500)],
  calendar: [press("2"), wait(1500)],
  "calendar-dark": { dark: true, steps: [press("2"), wait(1500)] },
  rules: settings("Rules & automations"),
  "decision-model": [...settings("AI"), async page => { await page.getByText("Decision model", { exact: true }).last().evaluate(e => { let box = e.parentElement; while (box && !(box.scrollHeight > box.clientHeight + 40 && /auto|scroll/.test(getComputedStyle(box).overflowY))) box = box.parentElement; box?.scrollBy(0, e.getBoundingClientRect().top - box.getBoundingClientRect().top - 24); }); }, wait(500)],
  settings: settings("Appearance"),
};

const only = process.argv.slice(2);
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? undefined });
const jobs = Object.entries(shots).filter(([name]) => !only.length || only.includes(name));
let failed = 0;
await Promise.all(Array.from({ length: 4 }, async () => {
  for (let job = jobs.shift(); job; job = jobs.shift()) {
    const [name, shot] = job;
    const { steps, dark = false, classic = false, panes = false } = Array.isArray(shot) ? { steps: shot } : shot;
    const context = await browser.newContext({
      viewport: { width: 1200, height: 750 }, deviceScaleFactor: 2, colorScheme: dark ? "dark" : "light", locale: "en-US",
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
    });
    // A weekday morning, so the calendar has its week around it. No project notice over the app.
    await context.clock.install({ time: new Date("2026-12-15T10:20:00") });
    await context.addInitScript(([focus, panes, settings, notice]) => {
      if (panes) localStorage.setItem("comail:readingPane", "1");
      localStorage.setItem("comail.notice.seen", notice);
      localStorage.setItem("comail:mock-settings", JSON.stringify(settings));
      localStorage.setItem("comail:splitsTipDismissed", "1");
      localStorage.setItem("comail:tipsBarDismissed", "1");
      localStorage.setItem("comail:betaUi", focus ? "1" : "0");
      localStorage.setItem("comail:betaInviteSeen", "1");
    }, [!classic && !panes, panes, example, notice]);
    const page = await context.newPage();
    page.setDefaultTimeout(10_000);
    try {
      await page.goto(APP);
      await page.getByText("Ana Moreau").first().waitFor({ timeout: 15_000 });
      await page.waitForTimeout(1500);
      for (const step of steps) await step(page);
      await page.waitForTimeout(500);
      await page.screenshot({ path: `${out}/${name}.png` });
    } catch (error) {
      failed++;
      console.error(`${name}: ${error.message.split("\n").slice(0, 3).join(" ")}`);
      await page.screenshot({ path: `${out}/${name}.png` }).catch(() => {});
    }
    await context.close();
  }
}));
await browser.close();
process.exit(failed ? 1 : 0);
