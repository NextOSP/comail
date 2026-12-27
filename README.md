<div align="center">

# Slim Email

**Email that keeps up with you.**

<sub>Formerly **Comail**. Same app, same data, new name.</sub>

A fast, keyboard-driven mail client for Mac, Windows, and Linux.<br>
Your whole mailbox lives on your computer, so everything opens instantly,<br>
search finds what you *meant*, and it all keeps working on a plane.<br>
Now with a new look, and on its way to iPhone and Android.

No account. No subscription. No telemetry. Free and open source.

[**Download**](https://github.com/DeanOpen/slim-email/releases/latest) ·
[New look](#the-new-look) ·
[Mobile](#coming-to-your-phone) ·
[What's new](CHANGELOG.md) ·
[Report a bug](https://github.com/DeanOpen/slim-email/issues)

<a href="https://www.producthunt.com/products/comail?embed=true&amp;utm_source=badge-featured&amp;utm_medium=badge&amp;utm_campaign=badge-comail" target="_blank" rel="noopener noreferrer"><img alt="Slim Email (formerly Comail) - Blazing fast email client with keyboard shortcuts | Product Hunt" width="250" height="54" src="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1195344&amp;theme=light&amp;t=1784029150595"></a>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/inbox-dark.png">
  <img alt="Slim Email's Focus layout: one calm column of mail, inbox tabs with counts, and a floating command bar" src="docs/screenshots/inbox.png">
</picture>

## The new look

The Focus layout is a calmer way to read mail, built for the keyboard.
Turn it on in **Settings > Appearance**: under Layout, choose **Focus** (beta).

- **One column, no clutter.** No sidebar. Your inbox tabs sit in the top bar
  with live unread counts, and every view, label and folder is one menu or
  one `Cmd/Ctrl+K` away.
- **A command bar that knows where you are.** It floats at the bottom and shows
  the shortcuts that matter right now: Done and Later in the list; Reply,
  Forward and Done in a conversation; bulk actions when you've selected mail.
- **Open an email, get the whole window.** Messages read as clean cards, `J`/`K`
  steps to the next conversation, `Esc` takes you back to exactly where you
  were. Press `;` to expand every message at once, or make that the default.
- **Wide or comfortable.** Keep the list in a focused column or let it fill the
  screen, and decide separately how wide an open email gets.
- **Smooth by default.** Light and dark themes, your accent color, sender
  photos, and animations that never get between you and your mail.

<table>
  <tr>
    <td width="50%"><img alt="A conversation in the Focus layout, with sender avatars and an attachment" src="docs/screenshots/conversation.png"></td>
    <td width="50%"><img alt="The command palette finding Snooze, Go to Snoozed, and search and AI fallbacks" src="docs/screenshots/command-palette.png"></td>
  </tr>
  <tr>
    <td align="center"><sub>Conversations that read like conversations</sub></td>
    <td align="center"><sub><code>Cmd/Ctrl+K</code> runs anything, searches, or asks AI</sub></td>
  </tr>
</table>

### Or pick another layout

**Classic** is the dense list. **Three panes** keeps the menu, your mail and
the open email side by side. Switch any time in **Settings > Appearance**.

<table>
  <tr>
    <td width="50%"><img alt="The Three panes layout, with the mail list on the left and an open conversation beside it" src="docs/screenshots/three-panes.png"></td>
    <td width="50%"><img alt="The Classic layout in the dark theme, with inbox tabs, bundled senders and photos" src="docs/screenshots/classic.png"></td>
  </tr>
  <tr>
    <td align="center"><sub>Three panes</sub></td>
    <td align="center"><sub>Classic</sub></td>
  </tr>
</table>

## Coming to your phone

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/unfold-dark.webp">
  <img alt="An iPhone Duo and a Galaxy Z Fold8 opening side by side: the email stays on the right half and the inbox comes into view on the left" src="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/unfold-light.webp" width="100%">
</picture>

Slim Email for iPhone and Android has the new look, rebuilt for touch. It isn't
in the stores yet, but you can try the
[Android beta](https://github.com/DeanOpen/slim-email-mobile/releases): download
the `.apk` (Android 8 or newer). iPhone comes later.

- **Made for one hand.** Tabs and New email sit at the bottom, where your thumb
  is. Swipe a row to archive or snooze it.
- **Made for phones that fold.** On iPhone Duo, Galaxy Z Fold8 and Z Fold8
  Ultra, open the phone and the email you were reading moves over beside your
  inbox. Set it down half open and the actions become large buttons.
- **A desktop with Samsung DeX.** On a monitor it spreads out, with right-click
  menus and panes you can resize.
- **Full keyboard support.** Connect a keyboard and the desktop app's shortcuts
  work, and you can change them.

<table>
  <tr>
    <td width="50%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/half-dark.webp">
  <img alt="A Galaxy Z Fold8 Ultra half open, with the email upright and large buttons on the flat half" src="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/half-light.webp" width="100%">
</picture></td>
    <td width="50%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/desk-dark.webp">
  <img alt="Slim Email on a monitor through Samsung DeX, with a keyboard and the phone it runs on" src="https://raw.githubusercontent.com/DeanOpen/slim-email-mobile/main/docs/images/desk-light.webp" width="100%">
</picture></td>
  </tr>
  <tr>
    <td align="center"><sub>Half open: read above, act below</sub></td>
    <td align="center"><sub>Samsung DeX with a keyboard</sub></td>
  </tr>
</table>

The mobile apps will be a paid extra. The desktop app stays free.

<sub>iPhone is a trademark of Apple Inc. Galaxy, Galaxy Z Fold and Samsung DeX are trademarks of Samsung Electronics.</sub>

## Get Slim Email

Grab the installer for your platform from the
[latest release](https://github.com/DeanOpen/slim-email/releases/latest):

| Platform | Download |
| --- | --- |
| **macOS** | `.dmg` (universal, Apple Silicon and Intel) |
| **Windows** | NSIS setup `.exe` |
| **Linux** | `.deb` or `.AppImage` |
| **Android** (beta) | [`.apk`](https://github.com/DeanOpen/slim-email-mobile/releases) |
| **iPhone** | [In the works](#coming-to-your-phone) |

On macOS you can also install it with [Homebrew](https://brew.sh):

```sh
brew install --cask nextosp/comail/comail
```

The Homebrew cask keeps its old name, `comail`.

Slim Email keeps itself up to date: it checks for new releases on launch and
installs them in place after asking you. See what changed in each version in
the [changelog](CHANGELOG.md).

Works with **Gmail**, **Microsoft 365 / Outlook**, and any **IMAP** provider
(Fastmail, iCloud, self-hosted, your company server). Regular IMAP accounts
just need an app password - no setup at all. For Proton Mail, follow
[Connect Proton Mail Bridge](docs/proton-bridge.md) to use Bridge's local
STARTTLS servers and account certificate.

## Fly through your inbox

- **Everything is a keystroke.** `J`/`K` to move, `E` to mark done, `H` to
  snooze, `C` to compose, `?` shows every shortcut. Your hands never leave the
  keyboard.
- **A command palette for the rest.** `Cmd/Ctrl+K` finds any action by name -
  even plain language like "archive everything from LinkedIn" works.
- **Split inbox.** Important mail and everything else land in separate tabs,
  plus your own rules - newsletters, receipts, alerts - so the inbox you look
  at is only the mail that matters.
- **Snooze, send later, undo send.** Make mail come back when you can deal with
  it, schedule sends, and actually cancel a send you regret - the message
  doesn't leave for a few seconds, and Slim Email can really stop it.
- **Triage in bulk.** Select a batch with the keyboard or a drag, then archive,
  label, or snooze them all at once. Every action works offline and syncs when
  you're back.

### The shortcuts you'll use most

| Key | Action | Key | Action |
| --- | --- | --- | --- |
| `J` / `K` | Next / previous thread | `C` | Compose |
| `E` | Mark done | `H` | Snooze |
| `/` | Search | `Cmd/Ctrl+K` | Command palette |
| `;` | Expand or collapse all messages | `Cmd+U` | Unsubscribe |
| `2` / `0` | Calendar / quick peek | `Ctrl+1`-`9` | Switch account |
| `?` | Every shortcut | | |

Used to Gmail's or Spark's keys? Rebind any command, including two-key
sequences like `G` then `I`, in **Settings > Shortcuts**.

## Search that finds it

<table>
  <tr>
    <td width="50%"><img alt="Keyword search results, best match first" src="docs/screenshots/search.png"></td>
    <td width="50%"><img alt="Ask AI answering a question across the inbox, with numbered sources" src="docs/screenshots/ask-ai.png"></td>
  </tr>
  <tr>
    <td align="center"><sub>Instant keyword search with filters</sub></td>
    <td align="center"><sub>Ask your inbox, with cited sources</sub></td>
  </tr>
</table>

- **Ask in your own words.** "What did Ana want changed on the roadmap deck"
  finds the right thread even if it never used those words. The understanding
  happens on your machine - nothing is sent anywhere. While the index builds,
  a small indicator shows its progress.
- **Or be precise.** Instant keyword search with `from:`, `in:`, `is:unread`,
  `has:attachment`, `subject:`, `body:`, and `exclude:` filters, plus dates and
  sorting. Sender searches rank people you actually talk to first.
- **It learns what you mean.** Threads and senders you pick out of results
  rank higher next time. That history never leaves your device and you can
  clear it in Settings.
- **Ask AI about your inbox.** Optional: connect an AI and ask questions across
  your mail, with cited sources you can click straight into. On a Mac with
  Apple Intelligence (macOS 26+, Apple silicon) you can use Apple's on-device
  model instead - no key, no cost, nothing leaves your machine.

## All your accounts, one calm app

- **Every account in one place**, each with its own color so a multi-account
  setup never blurs into one anonymous pile. Jump to any account with
  `Ctrl+1`-`9`.
- **Replies right where you're reading.** Replies happen inline under the
  message, and snippets fill in the sentences you type every day.
- **Attachments without the detour.** PDFs, Word, Excel, PowerPoint, CSVs, and
  images preview right in the app. PDF links open, comments and highlights show
  their notes, and text is selectable. Alt-click opens a file externally.
- **One-key unsubscribe.** `Cmd+U` on any newsletter, with true one-click
  unsubscribe where the sender supports it.
- **Verification codes.** Turn on Copy verification codes to copy incoming
  codes to the clipboard. Desktop alerts follow your notification filters and
  show the code only when copying is enabled. On a Mac, Universal Clipboard
  lets you paste it on your iPhone too.
- **Lives in the tray.** Keeps syncing after you close the window, shows an
  unread badge on the dock, and plays a short (optional) chime only for
  genuinely new mail - never for the backlog it downloads when you reopen it.

<table>
  <tr>
    <td width="50%"><img alt="A PDF attachment preview with page thumbnails and an open comment" src="docs/screenshots/attachments.png"></td>
    <td width="50%"><img alt="Composing a new email in the Focus layout" src="docs/screenshots/compose.png"></td>
  </tr>
  <tr>
    <td align="center"><sub>Preview attachments, comments included</sub></td>
    <td align="center"><sub>Write without leaving the keyboard</sub></td>
  </tr>
</table>

## A real calendar, built in

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/calendar-dark.png">
  <img alt="Slim Email's week calendar with a mini month and calendar list" src="docs/screenshots/calendar.png">
</picture>

- **Day, week, and month views** one keystroke away (`2` full screen, `0` for a
  quick peek). Drag on empty time to create; drag to move and resize.
- **Type events like you'd say them.** "Lunch with Ana tuesday 12:30" becomes
  an event - timezone-aware, in any language with the optional AI.
- **Invites just work.** Meeting invitations show up as RSVP cards inside the
  thread; accepting, editing, or cancelling emails the attendees for you.
  Reminders arrive as native notifications, and you can paste your free slots
  into any email.
- **Syncs both ways** with Google Calendar, Microsoft 365, Fastmail, iCloud,
  or any CalDAV server. Edits made offline push when you reconnect.

## AI on your terms

All AI features are optional and work with any OpenAI-compatible provider -
including a local one like LM Studio. Bring your own key, pick which model
handles which job, or use none of it. On a Mac with Apple Intelligence, you can
use Apple's on-device model with no key at all.

- **Summaries** of long threads on one key.
- **Reply drafting in your voice**, learned from your own sent mail.
- **Proofreading** before you send.
- **Plain-language commands** and inbox Q&A with cited sources.
- **Siri and Shortcuts on macOS.** Ask Siri for your latest verification code,
  check unread mail, catch up, ask about your email, search, or start a new
  message.

### Automate the boring parts

![Rules and automations settings, with AI categories and rules](docs/screenshots/rules.png)

Describe a workflow the way you'd say it and let it run on every new email:

- **Automations you write in plain language.** "When an email is an invoice from
  a vendor, add the Finance label, move it to Important, and prefix the subject
  with [INVOICE]." The AI only decides whether a message matches; Slim Email then
  runs the exact actions you configured, so nothing surprising ever happens to
  your mail. Before you save, it shows you what it understood and which actions
  it will take.
- **Rules that combine a condition and an AI check.** Match on sender,
  recipient, subject, label, automated mail, or attachments, combined with
  AND / OR / NOT, and optionally add a yes/no question for the AI ("It is an
  invoice or receipt from a vendor"). Conditions are checked locally and
  instantly. The AI is only asked about mail that passes them. By default it
  sees the sender, subject and a short preview. Turn on **Read the full email**
  for a rule whose answer is in the body; that rule's check then reads up to
  4,000 characters of text, which costs more tokens and waits for the body to
  download. Split inbox tabs can use the same AI checks.
- **Real actions on a match.** Route to any tab, add or remove your labels, star,
  mark read, archive, or trash. Re-run automations across mail you already have
  whenever you tweak a rule.
- **Local-only overlays.** An automation can add a subject prefix or a note to
  the body that only you see. The original message on the server is never
  touched, so nothing you do here can corrupt the real email.
- **Webhooks.** A rule can POST the sender, subject and text of each new
  matching email to a URL you enter, as JSON, to start a script, a bot or an
  automation service. You type the URL yourself, attachments are never sent,
  and mail already in your inbox is never replayed. **Test** sends a made-up
  email first, so you can check the URL and token before saving. See
  [docs/webhooks.md](docs/webhooks.md).
- **Sort the rest into categories.** Mail that no deterministic rule catches can
  be read once by the model and filed into Marketing, News, Social, Pitch, or
  categories you define yourself. Decisions are cached by sender, so it only
  costs a look the first time you hear from someone.

### Decision models: fast, cheap answers for sorting

Sorting mail doesn't need a chat model that writes paragraphs. It needs a
reliable yes or no. Slim Email can send categories and the AI checks in rules and
splits to a **decision model**, which returns typed answers (yes/no with a
confidence score, or one pick from a list) instead of generated text:

- **Providers:** TypeSafe Jev through OpenRouter, OpenAI's Decisions API, or any
  compatible endpoint (both request formats are supported).
- **Backups in order.** Add as many providers as you like. They're tried top to
  bottom, so if one is down or out of credit, the next one answers.
- **Uncertain means no.** Answers below your minimum confidence (60% by
  default) count as "no", so mail Slim Email isn't sure about stays where it is.
- **Nothing depends on it.** If every decision provider fails, Slim Email asks your
  chat model instead (API, local, or Apple on-device). With no AI at all,
  conditions and the built-in sorting still run. A Test button checks each
  provider with one tiny question.

Set it up in **Settings > AI > Decision model**. An empty API key reuses your
main AI key, which works when that key is an OpenRouter key.

![Decision model settings, with a provider chain and confidence threshold](docs/screenshots/decision-model.png)

### Use your mail from Claude, ChatGPT, Cursor and other AI apps

Slim Email can run a local [MCP](https://modelcontextprotocol.io) server so the AI
tools you already use can search, read and draft email. Turn it on in
**Settings > AI clients (MCP)**. It listens on `127.0.0.1` only and requires an
access token.

- **One click to add.** Claude Code, Claude Desktop, Cursor, VS Code, Windsurf,
  Codex CLI, Gemini CLI, opencode and LM Studio are set up for you. Zed, Cline,
  Continue, Goose and any other MCP client get a config to paste. ChatGPT
  connects from the cloud, so it needs a tunnel; Settings has the steps.
- **You decide what they can do.** Searching and reading are always available
  and drafting is on by default. Organizing mail (archive, label, trash) and
  sending are each off until you turn them on. Sent mail still waits out your
  undo-send delay.
- **AI apps know how to use it.** When an app connects, Slim Email tells it today's
  date, your accounts, what it may do, how search works and how to handle mail
  safely, followed by any rules you add in Settings. Ready-made prompts cover
  catching up, triage, finding an email, summarizing a thread, drafting a reply
  and verification codes (in Claude Code: `/mcp__comail__catch_up`).
- **See what happened.** Every tool call is listed under Recent activity.

Any MCP client can connect to `http://127.0.0.1:47823/mcp` with the header
`Authorization: Bearer <token>`. For example, with Claude Code:

```sh
claude mcp add --transport http --scope user comail http://127.0.0.1:47823/mcp \
  --header "Authorization: Bearer <token>"
```

## Private by design

- **Your mail stays on your machine** - the full mailbox syncs into a local
  database, and search (including the semantic kind) runs entirely on-device.
- **Credentials live in the OS keyring**, never in a file.
- **Offline is a feature, not an error.** Read, search, write, and triage with
  no connection; everything replays when you're back.
- **No account, no telemetry, no subscription.** Free software under the AGPL.

## Looks right anywhere

Snow and Carbon themes in light and dark, an accent color of your choice, a
typeface from a curated set or any Google Font, a UI in English, Spanish,
French, Chinese, and Vietnamese, and native builds for all three desktop
platforms. Everything is a switch away in Settings, with search that jumps
straight to the option you want:

![Slim Email's Appearance settings: Classic, Three panes or Focus, and the options for Focus](docs/screenshots/settings.png)

## The new name

Comail is now called Slim Email. Updating needs nothing from you: the app
updates itself as before, and your mail, accounts and settings stay where they
are. Search for either name to find it: Spotlight, the Windows Start menu and
Linux app launchers find Slim Email when you type "Comail". Places that use the
old name as an ID keep it so nothing breaks: the Homebrew cask (`comail`), the MCP server (`comail`)
and the app's data folder.

On a Mac you updated from Comail, the app keeps its file name, `Comail.app`.
Rename it to `Slim Email.app` in Applications if you like; it keeps working,
"Start at sign-in" included.
On Windows, the update removes the old Comail entry from the Apps list and
installs Slim Email in its place. The first update signed by the new publisher
may make macOS ask once for your password so Slim Email can use its saved
sign-ins: choose Always Allow.

## A note on first launch

On macOS, open the `.dmg` and drag Slim Email into Applications. If your build
warns about an unidentified developer, right-click the app and choose Open once
(or run `xattr -dr com.apple.quarantine "/Applications/Slim Email.app"`). On Windows,
choose More info → Run anyway in SmartScreen.

## Gmail and Microsoft accounts

Gmail and Microsoft 365 sign in with OAuth using your own (free) app
registration - a one-time, ten-minute setup with a full walkthrough in
[docs/oauth-setup.md](docs/oauth-setup.md). It also covers the Outlook calendar and
Teams meetings. Everyone else just uses an app password.

Where the pictures next to senders come from, and how to show your colleagues'
photos: [docs/profile-pictures.md](docs/profile-pictures.md).

## Your own server

Keep your mail in sync between your computers and phone with a server you run
yourself: [how to set it up](https://github.com/DeanOpen/slim-email-server/blob/master/docs/setup.md).

## For developers

Slim Email is built on Tauri 2 - a Rust core with a React front end. Setup, tests,
architecture notes, and the release process live in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md), with contribution conventions in
[CONTRIBUTING.md](CONTRIBUTING.md).

## Say hello

Got feedback, a bug, an idea, or just want to talk? Reach out at
[hello@deanoss.com](mailto:hello@deanoss.com). Bug reports and feature requests
are also welcome on the
[issue tracker](https://github.com/DeanOpen/slim-email/issues).

## License

Slim Email is free software, released under the GNU Affero General Public License
v3.0. See [LICENSE](LICENSE).
