# Changelog

All notable changes to Slim Email (called Comail until 0.2.68) are listed here. Releases follow
[semantic versioning](https://semver.org/), and the format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Installers for every release are on the
[releases page](https://github.com/DeanOpen/slim-email/releases).

## [Unreleased]

## [0.2.79] - 2026-12-30

Includes everything planned for 0.2.78, which wasn't released.

### Security

- Linux: updated the libraries that talk to the desktop (D-Bus), where a harmful
  message from another program could use up memory or stop the app (RUSTSEC-2026-0740
  and RUSTSEC-2026-0741).

## [0.2.78] - 2026-12-30

### Fixed

- **AI apps (MCP) work again on a computer that uses your own server.** Settings
  said "Starting..." forever and apps couldn't connect. They connect to this
  computer as before, with the same address and token: they read the mail here,
  and what they change goes to your server like anything you do in Slim Email. The
  server doesn't need an update for this.

## [0.2.77] - 2026-12-29

Includes everything planned for 0.2.76, which wasn't released.

### Fixed

- **Ask AI has room again with three panes.** The chat was squeezed into the list
  column and cut off; it now takes the whole width. Going back to search or the
  inbox brings the three panes back
  ([#258](https://github.com/DeanOpen/slim-email/issues/258)).

## [0.2.76] - 2026-12-29

### Fixed

- **AI reads the whole email when it only has an HTML version**, not just the
  preview line. Summaries, quick replies, drafts and questions about your mail no
  longer miss dates, amounts and what you were asked to do
  ([#257](https://github.com/DeanOpen/slim-email/issues/257)).
- **Text taken from HTML emails is cleaner** for AI features, AI clients (MCP) and
  webhooks: € and accented letters come through, and table cells stay apart.

## [0.2.75] - 2026-12-28

### Fixed

- **Proofread works on emails with pictures.** A logo in the signature was sent to
  the AI as text, which ended in "prompt is too long". Pictures now stay out of what
  the AI gets.

### Changed

- **Undo send can be 1, 2 or 3 seconds**, and starts at 3 instead of 10 for new
  installs. What you use now stays; change it in Settings, under Compose.

## [0.2.74] - 2026-12-28

Includes everything planned for 0.2.73, which wasn't released.

### Added

- **Open your own app in Microsoft Entra.** Once the Microsoft client ID is filled
  in, a button under it opens that app's page.
- **Clearer guides**: [which Microsoft permissions to tick](docs/oauth-setup.md),
  also for the Outlook calendar and Teams meetings, and
  [where profile pictures come from](docs/profile-pictures.md).

### Fixed

- **Moving to your own server keeps this computer's settings.** The inbox style,
  zoom, badges and what AI clients may do went back to their defaults, so the
  sender photos were gone from the list. If you moved with 0.2.72, they come back
  from the backup on this computer when you open this version. Your writing style
  moves too.
- **Large folders on a slow mail server finish loading.** Slim Email asked for
  hundreds of emails with one time limit and started over when it ran out, for
  Outlook's Archive and Deleted Items again and again. It now waits for as long
  as emails keep coming, and one that the server gets stuck on no longer holds up
  the others.
- **Pictures inside emails show again when you use your own server**, on this
  computer and on the phone.
- When this computer still belongs to another server, the message that says so
  now has the button to disconnect from it.

## [0.2.72] - 2026-12-27

### Added

- **Connect to your own server.** A Slim Email server that you run yourself
  keeps a copy of your mail and settings, sends scheduled mail while this
  computer is off, and shows every device the same mail. Connect to one in
  Settings, under Sync and server, then use "Move" there to hand it this computer's
  accounts, settings, drafts and scheduled emails. This is new, so keep your mail
  provider's copy of your mail.
  [How to set one up](https://github.com/DeanOpen/slim-email-server/blob/master/docs/setup.md)
- **Real Teams and Zoom meetings.** Choose Teams or Zoom in an email or an
  event, and the meeting is created in your own account, changes with the
  event and goes away with it. Zoom is still reviewing the Slim Email app: until
  that is done, connect Zoom with your own Zoom app's client ID in Settings.
- **Open tracking, off by default.** See when an email you sent was probably
  opened. It needs your own server with a public address, and you can switch it
  for each email.

- **Enter a new password.** Changed it at your mail provider? Type the new one in
  Settings, under Accounts. Before, you had to remove the account and add it
  again.

### Changed

- **A clearer Sync page.** Your server comes first, and each account says in one
  line how it is doing.
- **Sign-in problems stay in view.** If your server signs this computer out or
  can't be reached for a while, the inbox says so until it is solved, with the
  way to sign in again.
- **The project has a new home:** github.com/DeanOpen/slim-email. Updating needs
  nothing from you. GitHub sends the old address there, and the app checks both.

### Fixed

- **Emayler sign-in says what went wrong.** If you ticked several mailboxes, or
  the address is already in the app, it now says so instead of "OAuth sign-in
  failed". Signing in again with an account that is already there renews it.
- **Google Calendar keeps working after you sign in again.** Signing in again
  used to drop the calendar permission, and every calendar sync failed.
  ([#252](https://github.com/DeanOpen/slim-email/pull/252))

## [0.2.71] - 2026-12-27

### Added

- **Reply from the list.** Reply is in the bar at the bottom, in the bar for a
  checked email, and in the right-click menu, next to Reply all and Forward.

### Fixed

- **Reply no longer does nothing.** Moving the mouse over another email while
  the one you were answering was still loading cancelled the reply silently.
- **The list no longer runs away under the mouse.** Moving the mouse near the
  bottom of the list selected one email after another and scrolled quickly.
  Moving the mouse no longer selects: a click or the keyboard does. Clicking
  or right-clicking a row at the bottom doesn't make the list jump either.
- **Calendars you turned off stay hidden.** Their events no longer show on the
  grid or trigger reminders, and come back when you turn the calendar on.
  ([#251](https://github.com/DeanOpen/slim-email/pull/251))

### Security

- **Updated libraries with known security holes.** They clean the HTML of
  received mail, send mail, preview spreadsheets and unpack Windows updates.
  The app also moves to a newer version of Tauri, the framework it runs on.

## [0.2.70] - 2026-12-19

### Added

- **Sign in with Emayler.** Mailboxes hosted at Emayler connect from the
  welcome screen or Settings > Accounts, with no server settings to enter.
  This needs a paid Emayler plan: its free plan has no IMAP or SMTP, so it
  can't be used in mail apps.
  ([#250](https://github.com/DeanOpen/slim-email/pull/250))

### Changed

- **Subjects without the "Re:" and "Fwd:" pile-up.** Lists, search results
  and open conversations show "Termin" instead of "Re: AW: Re: AW: Termin",
  whatever language the other mail app writes its markers in. Only what's
  shown changes: Details still has the full subject, and replies keep
  theirs, so conversations stay together.
  ([#248](https://github.com/DeanOpen/slim-email/issues/248))

### Fixed

- **Search finds recent mail for common words.** When a word matched
  hundreds of conversations, search only looked at the shortest emails among
  them, often years old, so searching for "ebay" missed this week's order.
  The newest matches are now always considered, and newer mail ranks higher
  among equally good matches. `sort:newest` and `sort:oldest` had the same
  gap. ([#249](https://github.com/DeanOpen/slim-email/issues/249))
- **Replying in French no longer stacks "Re :".** Replies and forwards now
  recognize the markers the app itself adds in French and Spanish.
- **Move to Inbox works from the Trash.** Move to Inbox (Shift+E, or from
  the command bar) brought mail back only from Archive and All Mail. It now
  also brings it back from the Trash, Spam and your own folders; sent mail
  stays in Sent. ([#243](https://github.com/DeanOpen/slim-email/issues/243))
- **Undo brings deleted mail back.** With "Mark as read when archiving or
  deleting" on, undoing a delete or archive of unread mail only marked it
  unread again and left it in the Trash. Undo now reverts the whole action.
  ([#244](https://github.com/DeanOpen/slim-email/issues/244))
- **"Tonight 8" means 8 PM.** Snooze, Send later and Follow-up read it as a
  morning time. A "today" time that has already passed is no longer accepted,
  so a scheduled email can't go out at once by mistake.
  ([#246](https://github.com/DeanOpen/slim-email/pull/246))
- **Addresses with a "+" survive email links and Unsubscribe.** An email
  link to `bill+ietf@example.org` could open a message to
  "bill ietf@example.org", and lists with a "+" in their unsubscribe address,
  such as Google Groups, couldn't be unsubscribed from by email.
  ([#245](https://github.com/DeanOpen/slim-email/pull/245),
  [#247](https://github.com/DeanOpen/slim-email/pull/247))

## [0.2.69] - 2026-12-15

### Added

- **About says what Slim Email is.** Settings > About opens with a short
  introduction and links to the website, what's new, the source code and
  the issue tracker. On a Mac, Slim Email > About Slim Email shows the
  introduction and links to the website and GitHub too.

### Fixed

- **Windows: the Start menu shortcut is back.** The update from Comail
  removed the Comail shortcut and added no Slim Email one, so the app
  couldn't be started from the Start menu once quit. Updating adds it again,
  and the desktop shortcut too when Comail had one. A shortcut pinned to the
  taskbar or Start can't be restored by an installer: pin Slim Email again.
  ([#242](https://github.com/DeanOpen/slim-email/issues/242))

- **Mac: the app now shows as Slim Email after updating from Comail.** An
  update keeps the app's file, so the Dock, Finder and Launchpad still said
  Comail. On its first launch the app renames itself to Slim Email and
  restarts once.

## [0.2.68] - 2026-12-15

### Changed

- **Comail is now Slim Email.** The app, its windows, menus, notifications,
  installers and Siri and Shortcuts phrases use the new name. Nothing else
  moves: mail, accounts, settings, saved sign-ins, keyboard shortcuts, AI app
  connections (the MCP server is still `comail`) and auto-updates all carry
  over. Searching for "Comail" still finds the app in Spotlight, Siri, the
  Windows Start menu and Linux app launchers.
- **Updating on Windows removes the old Comail install.** Windows tracks an
  install by its name, so the update removes Comail's files, shortcuts and
  Apps list entry and installs Slim Email in their place. "Start at sign-in"
  stays on if it was on.
- **Linux:** the package is now `slim-email`, and it replaces `comail`.
- **Ready for the project's new home.** Update checks and project notices
  look at both DeanOpen/slimemail and NextOSP/comail, so the app keeps
  updating before and after the repository moves.
- **macOS: a new publisher.** The Mac app is now signed and notarized as
  Binh Ong (team JJ2R5VS64Z). After this update macOS may ask once for your
  Mac password so Slim Email can use its saved sign-ins: choose Always Allow,
  or you'll need to sign in to those accounts again.

## [0.2.67] - 2026-12-15

### Changed

- **Up and down arrows scroll an open email.** Open an email with Enter,
  read it with ↑ and ↓ (hold to keep scrolling), and go back with Esc,
  without clicking into the email first. N and P still move between the
  messages of a conversation, and Settings > Shortcuts can give the arrows
  back to Next and Previous message. In three panes the arrows still walk
  the list. ([#241](https://github.com/DeanOpen/slim-email/issues/241))

## [0.2.66] - 2026-12-15

### Fixed

- **Shortcuts act on the email under the mouse, as highlighted.** Moving
  the mouse onto an email moves the keyboard cursor there, so E, #, H and
  the rest act on the row you point at, not on the email that was selected
  when Comail opened. Scrolling the list under a still mouse counts too.
  ([#239](https://github.com/DeanOpen/slim-email/issues/239))
- **Shortcuts over a bundle act on its emails.** With the mouse on a bundle
  row, a shortcut acts on the emails in that bundle, and never on a
  different email elsewhere in the list. A bundle with more emails than it
  shows is left alone; open it to act on them.
  ([#239](https://github.com/DeanOpen/slim-email/issues/239))

## [0.2.65] - 2026-12-14

### Added

- **News from the project, inside the app.** When there's something every
  user should know, such as a rename or a change to how the Mac app is
  signed, Comail shows it once as a notification. It checks along with the
  update check, and a notice can carry a "Learn more" link and parts meant
  only for Mac, Windows or Linux.

## [0.2.64] - 2026-12-14

### Changed

- **Send errors say what's wrong and who can fix it.** When a Microsoft 365
  organization has turned off sending from mail apps (SMTP AUTH), Comail
  says so and links to the fix, instead of a wall of server codes and
  "Sign in to your account again", which can't help. Other send errors drop
  the codes, hostnames and request ids; "Copy details" keeps the full text
  for an admin or a bug report.
- **Long notifications are easier to read.** A title, the explanation, then
  the buttons on their own row. Short ones like "Archived · Undo" stay on
  one line.
- **New update button.** It takes the layout's colors in light and dark,
  fills as the update downloads, turns solid when it's ready to restart,
  and shows the version on offer.

### Fixed

- A newer release that came out after an older one finished downloading
  replaces it. Restart & install no longer installs the older version and
  asks for another update straight after.
- An update download that stops receiving data gives up after 90 seconds
  and offers a retry, instead of showing "Downloading…" forever.
- Update errors explain what happened ("Couldn't reach the update server")
  instead of showing the updater's raw message.

## [0.2.63] - 2026-12-14

### Fixed

- **Microsoft 365 / Outlook accounts stay signed in.** An account that had
  also allowed Teams meetings, calendar or photos was signed out about an
  hour after signing in, and again after every restart or update: renewing
  its access could return a token for those services instead of mail, which
  Outlook refused. Comail now asks for mail access by name when it renews.
  After updating, an account showing "signed out" for this reason should
  reconnect on its own.
- **A dropped connection while signing in no longer signs an account out.**
  A connection reset during login was taken for a wrong password; it now
  counts as offline and Comail retries.

## [0.2.62] - 2026-12-12

### Changed

- **A bundle with one email opens that email** instead of a tab holding
  only it. When the last email of a bundled tab is done, deleted or moved,
  you're back on Important. (#234)
- **With the tab bar hidden behind bundles,** opening a bundle shows that
  tab on its own, with a back arrow and its name, instead of bringing the
  tab bar back. Esc goes back to Important too. (#226)
- **Holding a key acts once.** Holding E, #, H or any other action key no
  longer archives, deletes or snoozes one email after another. J, K and the
  arrows still repeat to move through mail.

### Fixed

- **Focus shows "Sign in again"** when an account needs it, like Classic and
  Three panes, instead of only a red icon in the top bar.
- Downloading older mail backs off when a folder keeps timing out or the
  server refuses to connect: from a minute, doubling, up to an hour, instead
  of reconnecting every minute. Constant reconnecting could get an Outlook
  account throttled until signing in failed.

## [0.2.61] - 2026-12-12

### Added

- **Create an Archive folder when there is none.** Accounts with neither an
  Archive nor an All Mail folder (163.com, 126.com, QQ Mail and similar)
  used to fail every archive. Comail now offers to create the folder on the
  server, named in your app language, and then archives.
- **Update available button** in the top bar of every layout. Click once to
  download (the button fills as it goes), then Restart & install when you
  are ready. Settings > About > Automatically download updates downloads
  new versions by itself, without restarting.

### Changed

- **Settings opens as its own page** in Classic, Three panes and Focus.
  Back or Esc returns to where you were, with your open email and draft
  kept. Search sits at the top of the Settings menu.

- **Three panes:** the up and down arrows move through the mail list while
  an email is open, like left and right, J and K. N and P still step
  through the messages of a conversation.
- The same error several times in a row shows once, with a count, instead
  of a stack of identical messages.

### Fixed

- Deleting a draft that was only saved in Comail (never on the server)
  removes it right away. Before, the delete waited on the server and failed
  a day later with "Could not verify remote move", putting the draft back.
  Drafts that came back this way can be deleted again now. Archiving or
  moving such a draft files it in Comail without a server move.
- **Focus:** moving through the list with the keyboard keeps the selected
  email above the command bar, and going back to the first email scrolls
  all the way to the top.

## [0.2.60] - 2026-12-11

### Added

- **Three panes layout.** The menu, your mail list and the open email side
  by side. Pick it under Settings > App layout > Layout (Classic, Three
  panes or Focus), or with "Toggle three panes" in the command palette.
  Rows in the list show sender, subject and preview on three lines.

### Changed

- **Thread style in Focus** now changes only the open conversation. The
  mail list keeps your Inbox UI choice (Compact or Avatar).

### Fixed

- With an email open in three panes, Done, Delete and other actions apply
  to the rows you ticked, and acting on another row no longer jumps the
  reader to a different email.
- Switching layout while writing a reply asks first instead of losing
  unsaved text.
- Switching inbox tab closes the open email, so J starts from the first row.
- The contact pane in Focus sits on the right edge, fades with the email,
  and is no longer covered by the command bar.
- The contact pane shows next to search results and for emails inside
  grouped tab rows.
- The search box no longer gets squeezed in a narrow list.
- The back arrow no longer covers the start of the subject.
- The composer's send hint is no longer cut off; it hides when there's no
  room.
- Grouped tab rows no longer show half-cut sender icons.
- Move to tab only shows in the Inbox and no longer offers the current tab.
- Split inbox settings: the colour dot saves straight away, shows a focus
  ring from the keyboard, the delete icon turns red on hover, and "Auto"
  no longer wraps in Vietnamese.

## [0.2.59] - 2026-12-11

### Added

- **Contact pane in Focus.** With Thread style set to Classic (Settings >
  App layout), an open conversation shows who it's with and your recent
  conversations with them on the right, as in the classic layout.

### Changed

- **Calmer Settings.** Plain rows instead of cards inside cards, simple
  section titles, and the same grey for every section icon.
- **Split inbox tab list.** Each tab shows its position, a colour dot and
  its name. Reorder, Hide when empty, Edit and Delete appear when you hover
  a row or reach it with the keyboard. Click the dot to change a tab's
  colour.
- **Message details** list addresses as plain text; copy and search show
  on hover.
- **Composer footer.** Send is the one solid button; Send later, Follow up,
  Attach, Proofread and the rest are quiet text buttons. The footer wraps
  instead of running past the edge of the draft.
- The search indexing status in the classic top bar is plain text.

## [0.2.58] - 2026-12-10

### Added

- **A refreshed classic layout.** The inbox tabs sit in the top bar, rows
  are denser with a blue dot for unread mail, and a contact pane on the
  right shows who the conversation is with and your recent conversations
  with them. A conversation opens with Done, Snooze and previous/next
  buttons in its header, and its messages are cards.
- **Thread style** for the Focus layout (Settings > App layout, under Focus
  layout): show conversations the classic way, with the same rows and
  message cards.
- **Move to tab** from the command bar: type a tab name (⌘K > "Move to
  tab: Newsletter") to file a conversation there, including straight into
  Important. It stays there whatever the rules or the AI decide. (#227)
- **Inter** is the default font in the classic layout, as in Focus. A font
  picked in Settings still replaces it.

### Fixed

- The Set aside tray shows in the Focus layout: it now sits in the list
  header, where the command bar no longer covers it. (#225)
- Large "All settings" files import again: signatures with pictures made
  them too big and they were turned away as "not a settings file". (#204)
- On Gmail, a message sent from Comail (a forward, a reply or a new email)
  no longer shows twice in Sent and search. (#228)
- Compose sends to the address you typed and keeps recipients you hadn't
  finished. (#229)
- Closing an edited calendar event asks before discarding the changes.
  (#230)
- Closing the search filter help keeps your query. (#231)
- The Settings dialog has a name for screen readers and returns focus when
  closed. (#232)
- Screen readers can select and deselect conversations in the list. (#233)

## [0.2.57] - 2026-12-08

### Added

- **Outbox.** A view in the mailbox menu and sidebar (or ⌘K > "Go to Outbox")
  with every email that's scheduled, being sent or failed to send, with a
  count while anything is waiting. (#218)
- **More Send later options.** **Mark as done when scheduled** archives a
  scheduled reply's conversation right away (remembered), and **Don't
  schedule yet** keeps the time on the draft: it shows in the footer, Send
  says **Schedule**, and × removes it. Opening a scheduled email to edit it
  keeps its time. (#218)
- **Set aside.** Shift+H (or ⌘K > "Set aside") takes a conversation out of
  the inbox into a tray at its bottom, one click away. Shift+E brings it
  back. Kept on this computer, like snooze. (#212)
- **Date and time format** (Settings > Appearance > Language): follow the
  language or pick a region, and choose a 12- or 24-hour clock. Used in the
  list, conversations, calendar and every time picker. (#217)
- **Hide the tab bar** when other tabs show at the top as bundles. (#209)
- **Hide when empty** for each inbox tab (Settings > Split inbox): the tab
  leaves the bar while it holds no mail. (#211)
- **Recent searches** on the empty Search page, with × and Clear. Clearing
  search history in Settings clears them too. (#208)
- **Find mail by contact.** A search button beside each address in a
  conversation's details finds mail from or to that person. `to:` now also
  matches Cc. (#207)

### Changed

- Bundle rows in the Focus layout show the first three people with their
  pictures, then "+N". (#210)
- Among equally good search matches, newer mail ranks first. (#206)
- Esc in Starred, Snoozed, Drafts, Sent, Done, All mail or a folder goes back
  to the inbox. (#221)
- Move to inbox (Shift+E) on a snoozed conversation also ends the snooze.
- Remote images are off by default for new installs; existing choices are
  kept. (#214)
- The search index ring fills in as the index builds. (#213)
- CC and BCC are written in capitals. (#188)

### Fixed

- A quote in the middle of an email no longer hides the text after it, and a
  short signature after a quote stays visible. (#220, #222)
- Email written in Outlook no longer shows an empty line between every line.
  (#222)
- Deleting a scheduled email, from All mail or anywhere, cancels its send
  instead of coming back. (#219)
- Long addresses no longer break the folded recipients line, and its Cc and
  Bcc buttons line up. (#188)
- Settings import applies per-account theme, colour and short name properly,
  and carries Open at login. (#204)
- AI replies finish as soon as the response is complete. (#216)
- The shortcuts dialog, Classic search focus ring, composer hints and
  calendar title look right again. (#223)

## [0.2.56] - 2026-12-07

### Added

- **Print or save as PDF.** ⌘P (Ctrl+P), **Print…** in a conversation's
  right-click menu, or **Print this message…** in ⌘K prints the conversation
  with its headers, through the system dialog, which can also save a PDF.
  Remote images stay out unless you load them. (#203)
- **Create a rule from ⌘K.** **Create rule from sender…** in the command bar
  opens a new automation rule for the open or highlighted conversation's
  sender, like the right-click menu. (#199)
- **Markdown while you type.** `**bold**`, `*italic*`, `_italic_` and
  `~~struck~~` format as you close them, and `> `, `# `, `## ` and `### ` at
  the start of a line make a quote or heading. ⌘Z brings back the characters.
  (#174)
- **Account marker style** (Focus layout, Settings > Accounts): the account
  shows as a label (as before), a ring around the sender's picture, or a thin
  stripe on the row's edge. (#198)
- **Your accounts' pictures in the composer's From menu.** (#173)
- Drag recipient chips between To, Cc and Bcc while composing. Cc and Bcc
  appear as drop targets during the drag, and Escape cancels it.
- The About page shows the result of an update check and can install the
  update, and the account menu shows when one is ready.

### Changed

- **Recipients fold into one line while you write.** A reply opens with To,
  Cc and Bcc as one line ("To Ana, Ben · Cc Cleo"); click or Tab to it to edit
  them, and they fold again when you move to the subject or body. (#188)
- **An "All settings" export now brings everything along.** Interface choices
  (layout, command bar, toolbar icons, shortcut hints, colours), snippets,
  labels, inbox tabs, and each account's colour, short name, theme and
  signatures. On import, labels and tabs are matched by name, rules and
  notification tabs point at this computer's labels, and account settings go
  only to the account with the same address. Nothing is deleted. (#204)

### Fixed

- A release no longer leaves a platform out of its update file. Two release
  builds that finished at the same moment could drop each other's entry:
  v0.2.55 left out Windows, so "Check for updates" showed an error on
  Windows. The release now rebuilds the file once every build is done. (#201)

## [0.2.55] - 2026-12-04

### Added

- **Colleagues' photos for Microsoft 365 accounts.** People at your
  organization show their photo from its Microsoft 365 directory instead of
  initials, and so does your own account. Microsoft asks you to allow it once:
  **Allow** under the account in Settings > Accounts (if your organization
  already allowed it, photos just appear).
- **Don't translate.** Settings > AI > Translation lists the languages that
  never get a Translate offer, like English or Vietnamese, with **Add
  language** and a remove button on each. **Never offer for…** in the
  Translate bar adds to the same list.
- **Command bar setting** (Focus layout, Settings > Appearance): Full,
  **Compact** (a small pill with the key badges, names in the tooltips) or
  **Hidden** (⌘K still opens search).

### Changed

- **A clearer Stats page.** Sent and received side by side for today, 7 days,
  30 days and all time, each with a bar for the split. The activity grid has
  month labels and day labels that line up, and shows the year's total, the
  daily average and the busiest day.

### Fixed

- **A shortcut no longer hits the email that slid under the mouse.** After
  deleting or archiving the email under the pointer (or leaving an open
  email), the rows move up under a still mouse; the next # or E now acts on
  the highlighted email until you move the mouse.
- **Rules and webhooks skip the Bin and Spam.** Spam that arrives straight in
  Spam/Junk, mail deleted or marked as spam on another device, and mail moved
  there while a webhook waited for its body no longer run rules or post to
  webhooks. Your own nested folders, like `Research/Spam`, still run them.
  (#191)
- **RAG Search reaches 100%.** Messages with nothing to index (no subject and
  a blank body) are left out of the total, so a finished index no longer
  stops short with the progress bar still animating. (#193)
- **A rule that reads the full email now runs when the email's text can't be
  downloaded.** Such a rule waits up to a minute for the text, then uses the
  preview. But the minute was only checked when something else changed in the
  mailbox, and a failed download changes nothing, so on a quiet mailbox the
  rule (and its webhook) didn't run. After four quiet minutes the wait even
  started over. The rule now runs on the preview as soon as the minute is up.

## [0.2.54] - 2026-12-04

### Added

- **Follow up if there's no reply.** The composer's **Follow up** button
  sets a time; if nobody has replied by then, the conversation comes back to
  the inbox (under Important) marked **No reply**, and a notice offers to open
  it. A reply from anyone cancels it, Done dismisses it, and the open
  conversation shows the reminder with a **Cancel follow-up** link. It works
  with Send later and Send & Done. (#188)
- **Send later button** in the composer, next to Send. A scheduled email shows
  **Scheduled** with its time until it goes out. (#178)
- **Send later and follow-ups run on this computer.** Both pickers say so:
  Comail needs to be open and the computer awake at that time; if it isn't,
  the email goes out (or the reminder comes back) the next time Comail opens.
- **Create a rule from an email.** Right-click a conversation and choose
  **Create rule…** to open a new rule already matching its sender. (#177)
- **Snippet placeholders.** `{first_name}`, `{last_name}`, `{full_name}` and
  `{email}` fill in the first recipient, `{my_first_name}` and `{my_name}` fill
  in you, and anything else in braces, like `{company}`, is selected so you
  can type over it. **Save this email as a snippet** is in the snippet picker.
  (#167)
- **Markdown lists while writing.** Start a line with `- `, `* ` or `1. ` to
  begin a list; one undo brings the characters back. (#174)
- **Paste a link over selected text** to turn that text into a link. (#185)
- **See where a link goes.** Hovering a link in an email shows its address in
  the bottom-left corner. (#186)
- **Click the sender's name** to open the message details. (#187)
- **Answer "Keep this draft?" with a key:** S saves, D discards, K keeps
  writing (the letters are underlined). (#176)
- **New mail starts from the right account.** Writing to someone picks the
  account you last wrote to them from, unless you choose one. (#184)
- **Mark read when archiving** (Settings > Reading): archiving or deleting a
  conversation also marks its unread mail read. Off by default. (#172)
- **Leave after replying** (Settings > Reading): after sending a reply, open
  the next conversation, or go back to the list when Auto-advance is off.
  (#181)
- **Your photo on your accounts** in the top bar and Settings, and **any
  color for an account**, not just the presets. (#173, #165)
- **Account tags on Focus rows.** With several accounts shown together, each
  row shows its account's name and color. (#166)
- **The command bar understands instructions.** Typing something like
  "create meeting tmr 8pm with Hoang" offers to do it, showing what it
  understood, instead of searching for the words.
- **Provider logos** on the AI connection card, tidier model options, and
  translation settings included in settings export and import.

### Changed

- **Cc and Bcc each have their own button** in the composer and stay hidden
  until used. (#188)
- **Quieter translate bar:** one line with a link to translate.

### Fixed

- Gmail mail that reached All Mail before the inbox didn't show in the inbox.
  Missed mail comes back after updating. (#189)
- Send & Archive could fail when the reply was still waiting to send. (#180)
- Send & Done didn't follow Auto-advance. (#182)
- Esc in the link box closed the whole composer. (#175)
- Unread messages in a conversation opened collapsed. (#183)
- The list title didn't show the name of the Other tab or a custom tab.
  (#190)
- The mailbox button in the top bar took keyboard focus from the list.
  (#171)
- Emails meant for light mode could be unreadable in dark mode; they now show
  on a light page. (#192)
- Settings import didn't refresh the AI settings until a restart.
- Anthropic and other providers that use API-key headers failed to list
  models ("anthropic-version header is required").
- White text on colored buttons could turn dark in light mode.
- Detail labels with a recipient count weren't capitalized.

## [0.2.53] - 2026-12-03

### Added

- **Ask AI is a chat assistant that can act for you.** Chats are saved on
  this device and can be reopened, renamed and deleted. Searches and reads
  run on their own; drafts, replies, sending, archiving, labels, moves,
  events and RSVPs wait for your approval, and you can send a step back with
  a note instead. Answers cite their sources, and permanent delete is never
  offered.
- **Reply with AI.** Under a reply, pick a quick reply (or just Draft reply)
  and a full email streams in. Change its tone and length, edit it, and
  Insert (⌘↵) moves it into your reply. Your last tone and length are
  remembered.
- **Tone tuner.** Voice chips and sliders for formality and detail rewrite
  the reply you have, and only the sentences that change fade to their new
  words.
- **Translate an email.** Mail in another language gets a Translate offer.
  On a Mac with macOS 26 it translates on the device; otherwise your AI model
  does it, paragraph by paragraph, with Original / Translation and a language
  picker.
- **Find in conversation (⌘F).** Highlights matches in the open email,
  including every message body. Enter and ⌘G go to the next match, Shift+Enter
  and ⇧⌘G to the previous one.
- **AI usage dashboard** in Settings: tokens for the last 30 days, 90 days or
  12 months, compared with the period before, with a chart per day or week.
- **Google and Microsoft app setup in Settings**, one panel per provider
  with its status, client ID fields and steps. Adding an account opens the
  setup panel when the app isn't registered yet.
- **Attachment thumbnails** show the file itself: the first page of a PDF,
  the top of a sheet, the first slide, the start of a document or image.
- **Open email animation settings.** In Settings > Appearance (Focus layout),
  set how long an opened email takes to grow in (Off to 600 ms) and a delay
  before it starts.
- **Show shortcut hints** in Settings > Appearance. Turn it off to hide key
  badges like ⌘1 on tabs and Esc next to Close. Shortcuts still work, and
  tooltips and the shortcuts list still show them.
- **Folders as a tree in Focus.** In the view menu, subfolders sit under their
  parent and open or close with the arrow (or the Left and Right keys). The
  folder you're in opens its branch by itself. It can be turned off in
  Settings > Appearance to get the flat list back.
- **A tidier Focus view menu.** Mailboxes, Labels and Folders are sections that
  fold open and closed with a short animation, and the menu remembers which
  ones you closed. Mailboxes start closed while the mailbox buttons are on
  screen. Type to filter: it finds any mailbox, label or folder, even inside a
  closed branch, and Enter opens the first match. Rows are shorter.

### Changed

- **Opening an email is smoother.** It grows out of the row you clicked once
  its content is ready, instead of swapping "Loading…" for the email partway
  through, and the page color change no longer repaints the whole window on
  every frame.
- **Menus and popovers open faster.** They settle in under 200 ms, and every
  row arrives with the menu instead of one after another.
- **Archiving, snoozing or deleting from the Focus list animates in two
  steps:** the row slides out, then the rows below move up into its place.
- **The pop-out compose window is the composer itself:** no card inside the
  window, the header and Send row stay put, and only the fields and body
  scroll. Cc / Bcc sits inside the To field, so To and Subject line up, and
  the Pop out button is icon-only.
- **AI settings are reorganized** into the chat model, models by task, and
  usage. Theme is chosen from picture cards, and zoom is one row of steps.
- **The settings screens have a lighter, more consistent look.**
- **The Focus top bar pills are evenly spaced**, and the view menu's ⌘\ hint
  looks like the ⌘1 hints on the inbox tabs.
- **The search bar lines up with the top bar.** Its field, help button and
  Search / Ask AI switch are the same 36px pills as the top bar, and both rows
  share the same left and right edges.
- **Mailbox buttons in the Focus top bar are off by default.** Turn them on in
  Settings > Appearance; the mailboxes are always in the view menu.

### Fixed

- **Arrow keys, letters and Enter in an open menu no longer also move or act
  on the mail list behind it**, and closing a menu hands the keyboard back to
  the list (#163, thanks @nicolasdmolina).
- **The composer's shortcut hint no longer shows as a cut-off "⌘…"** when the
  footer is narrow.
- **Adding an IMAP account from Settings no longer opens a second dialog on
  top of Settings.** The form opens right on the Accounts page, and Back
  returns to the account choices. The Add account dialog (from the account
  menu) has its close button in the corner again and no longer pops a
  "Close" tooltip as it opens.
- **Opening an email scrolls to it and stays there**, also with every message
  expanded. The emails above it load and resize (and wide ones shrink to fit)
  for a while after opening; the reader now holds the email in place until
  that settles or you scroll, and it no longer switches to the newest message
  once the thread is marked read.

## [0.2.52] - 2026-12-03

### Added

- **AI checks can read the full email.** A rule's AI check sees the sender,
  subject and a short preview by default. Turn on **Read the full email** and
  it reads up to 4,000 characters of the text instead, for rules whose answer
  is in the body. Other rules on the same email keep reading the preview. It
  costs about 1,000 more tokens per check for an English email (several times
  that for Chinese, Japanese or Korean). If a new email's text hasn't
  downloaded yet, its rules run once it arrives (after a minute they use the
  preview), and other new mail is sorted in the meantime.
- **Test a webhook before saving.** **Test** next to the token sends one
  made-up email (`"event": "rule.test"`) to the URL and shows what the receiver
  answered, with a hint for a wrong token, a wrong URL or a redirect. See
  [docs/webhooks.md](docs/webhooks.md#testing-a-webhook).
- **Subscriptions page.** Every newsletter you get, busiest first, each with
  an Unsubscribe button, plus the ones you've left and whether they're still
  sending. Open it from the Inbox menu or the command bar.
- **Archive a sender's old mail after unsubscribing.** The confirmation offers
  to archive that list's older inbox mail, and one Undo brings it all back.
- **Compose in a separate window.** **Pop out** moves a draft into its own
  window, so you can keep reading mail while you write. Settings > Composing
  can open every new message and reply that way.
- **Start at sign-in.** Settings > Appearance > Startup can start comail when
  you sign in, optionally minimized to the tray.
- **Unread count on the tray icon** (Windows and Linux), and in the tray
  tooltip everywhere. It can be turned off in Settings > Notifications.
- **Mailbox buttons in the Focus top bar.** Inbox, Starred, Snoozed, Drafts,
  Sent, Done, All mail, Spam and Trash are one click away, with no sidebar.
- **Shortcuts act on the email under the mouse.** With nothing selected, keys
  like E, S or # act on the row the mouse is over.
- **Drag to select in Focus.** Press on an email and drag up or down to select
  a range, as in the classic layout.
- **Esc returns to Important** from another inbox tab.
- **RAG search model downloads are explained.** Picking a model other than the
  bundled one says it will be downloaded and how big it is, and the status
  shows the download's progress.
- **Every new behaviour has a switch** in Settings: hover actions, drag to
  select, Esc to Important, the archive offer, mailbox buttons and the tray
  count.

### Changed

- **The Focus toolbar is icon-only by default.** Calendar, Compose and the
  account menu show their icons; Settings > Appearance > Icon-only toolbar
  brings the labels back.
- **The From field shows the account's name and color** instead of the bare
  address.
- **Unread mail stands out in Focus**, with a dot and medium-weight sender and
  subject, and "Show other tabs at the top" now works in Focus.

### Fixed

- **Semantic search keeps indexing while an action waits to retry.** Indexing
  pauses while you act on mail, but it also paused for actions that were only
  waiting for their next try. A move or delete that the server couldn't confirm
  (for example, a message already deleted on your phone) retries for about six
  hours, and indexing stopped for every account the whole time, one message
  short of 100%. A scheduled send did the same until it went out. Indexing now
  pauses only for actions that are running or due to run.
- **Startup no longer re-downloads link-heavy mail.** Comail checks cached
  messages for text that was never decoded, but it mistook the `=12`-style
  pairs in ordinary links (job alerts, newsletters) for undecoded text. Those
  messages were downloaded and indexed again at every launch, which kept the
  indexing progress from finishing. Links are now ignored by that check.
- **NetEase mail (163.com, 126.com) downloads its messages.** These servers
  don't say where a folder's message numbers end, and they start numbering
  near 1.7 billion, so Comail counted up from 1 and would have taken months to
  reach the first message. It now asks the server for the folder's first and
  last message instead. An account already added catches up on its own.
- **Messages that never finished downloading.** Some messages could hold the
  layout of a different message with the same Message-ID, saved by an older
  release, so their text never loaded and Comail retried them every hour,
  downloading attachments as text each time. When a download fails, Comail now
  checks the message's layout with the server, corrects it, and downloads the
  message again.
- **A second webhook in a rule claimed to have a saved token.** A rule sends to
  one webhook, but the editor let a second action become one, and its token
  field showed the first webhook's token as saved. The token field now belongs
  to the first webhook, and the other actions cannot become one.
- **Pasting `Bearer <token>`** into a webhook's token field no longer fails for
  the space: the `Bearer ` prefix is removed. The field shows an example token.
- **Add account opened behind Settings.** The dialog now appears on top.
- **Long HTML emails no longer get their own scrollbar.** The email is shown
  at its full height.
- **No dark band when closing an email in Focus**, and the window no longer
  jumps when one opens.
- **The composer's buttons stay still** while the draft saves.
- **Guest lists in Focus calendar events expand** to show everyone invited.

## [0.2.51] - 2026-12-02

The macOS installer for 0.2.50 couldn't be built (GitHub had no Apple silicon
build machines free); this release ships everything in 0.2.50 for macOS too.

### Changed

- **macOS builds** now run on GitHub's Intel macOS 26 machines. The app is
  still a universal build for Apple silicon and Intel Macs.

## [0.2.50] - 2026-12-02

### Added

- **Move the data folder.** Settings > Storage shows where Comail keeps your
  mail database, downloaded messages, attachments and search index, and can
  move them to another folder, for example on a larger drive. Comail restarts,
  copies the data before it opens, checks every file, and only then switches
  over and (if you choose) removes the old copy. If anything fails, nothing
  changes. Passwords and API keys stay in the system keychain, and logs stay in
  the default folder. If the chosen folder is missing at startup (an unplugged
  drive), Comail says so and uses the default folder instead of starting an
  empty mailbox there. "Reset to default location" moves the data back.
  ([#134](https://github.com/DeanOpen/slim-email/issues/134))
- **Separate send sound and message previews.** The new-mail sound and the
  send sound are now two switches in Settings > Notifications, and new-mail
  notifications can show the start of the message (off by default; never for
  spam or mail with a verification code).
  ([#114](https://github.com/DeanOpen/slim-email/issues/114))
- **Compact Focus toolbar.** An option to show the Focus top bar's buttons as
  icons only, clearer sync status icons, and scroll arrows when the inbox tabs
  don't fit.

### Fixed

- **NetEase mail (163.com, 126.com) opens its folders.** These servers accept
  the login, then refuse every folder with "Unsafe Login" unless the app has
  said which mail program it is. Comail now sends its name and version (the
  IMAP ID command) to any server that offers it, as Thunderbird does. Nothing
  about you, your account or your computer is sent.
- **Unrelated conversations no longer merge into one thread.** Mail with the
  same generic subject (for example "Following up") could be grouped with
  replies from years earlier during history sync, and mails like "[Day 1 -
  ACME] Kickoff" and "[Day 1 - Globex] Kickoff" were grouped together. Threads
  now join by subject only close in time and with a shared participant, a
  leading [tag] counts as part of the subject, and Gmail's own thread ids are
  used. Existing mailboxes are repaired once on update; no mail is removed.
  ([#131](https://github.com/DeanOpen/slim-email/issues/131))
- **No empty Space after closing in macOS full screen.**
- **Composer buttons line up.** Send, Attach, Proofread and the rest share one
  height, and the shortcut hint shortens instead of wrapping.
- **Notifications stay visible over Settings** and other dialogs instead of
  appearing blurred behind them.
- **Replying in the Focus layout** keeps the reply in view as it grows, and the
  command bar steps aside while you write.
- **Settings say "this computer"** instead of "this Mac" on Windows and Linux.
  ([#135](https://github.com/DeanOpen/slim-email/issues/135))

## [0.2.49] - 2026-12-01

Version 0.2.48 was tagged but its installers failed to build; its changes ship
here.

### Security

- **Sender photos can no longer write files.** A crafted sender address could
  make the photo cache write outside its folder when the message was listed.
  Sender domains are now checked, and cached logos are stored under a hashed
  name.
- **Links in an email stay out of the app window.** Clicking a `data:`,
  relative or other non-web link in a message could replace Comail with a page
  the sender wrote. Only the app's own pages load in the window now; web and
  mail links open in your browser and mail handler as before.
- **Attachments that run code are not opened from an email.** Programs,
  scripts, installers, disk images and link files (for example `.app`,
  `.command`, `.jar`, `.desktop`, `.webloc`, `.exe`) show a message instead.
  You can still save them.
- **No header injection through the subject.** Line breaks in a subject,
  including encoded ones in mail you reply to, no longer reach outgoing
  headers.
- **Unsubscribe by email is limited** to one address and a short, single-line
  subject and body.
- **AI clients (MCP) can't widen their reach.** With the Settings permission
  they can no longer change the AI or decision endpoints, the undo-send delay,
  remote images or code copying. Sending always leaves at least 10 seconds to
  undo. Creating or updating calendar events that email attendees needs the
  Send permission, and rules that archive, trash, mark or star mail need the
  Actions permission. Requests with an `Origin: null` header are refused.
- **API keys stay with their host.** A key is never sent over plain `http://`
  to another machine. Importing a settings file that points AI or a custom
  decision endpoint at a new host removes the stored key for it, and a file
  can no longer change MCP permissions. Settings exports are readable only by
  your user account, and a file with an out-of-range key-derivation count is
  refused.
- **Calendar and contact passwords are never sent unencrypted.** CalDAV and
  CardDAV addresses with a password must use `https://` (plain `http://` is
  allowed for this computer only).
- `COMAIL_TLS_INSECURE` now works in development builds only.
- Updated dependencies with known vulnerabilities: lettre (SMTP), SQLite (via
  rusqlite), url, cookie and quinn-udp.

### Added

- **Webhook rule action.** A rule can send the sender, recipients, subject and
  text of each new matching email to a URL as JSON, with an optional bearer
  token kept in the system keychain. It fires for new mail only, never for
  **Run automations**, and the AI rule drafting cannot propose one. See
  [docs/webhooks.md](docs/webhooks.md).
- **Gmail labels as inbox tabs.** Turn on **Settings → Split inbox → Use Gmail
  labels as tabs** to show your Gmail labels in place of the automatic tabs.

### Fixed

- **Sending.** Drafts go out from the account they were written in, From and
  Reply-To are honored, forwarded files are kept, blind recipients stay
  private, and a send whose delivery is uncertain is held for review instead
  of sent twice.
- **Calendar edits** keep the event's dates, notes and guests. A calendar that
  fails to load shows the error and can be retried.
- **Mailbox recovery.** Interrupted folder moves and older mailbox data are
  recovered without changing a message that only looks like the original.
- **New-mail dot in the Focus layout.** Inbox tabs in the top bar now show a
  dot when mail arrives in them after you last opened them, as the classic
  tab bar does.
- **Threading.** Old replies no longer join a much newer conversation that
  happens to share their subject.
- Fixes in search, labels, keyboard navigation and settings in both layouts.

## [0.2.47] - 2026-11-30

### Added

- **Appearance settings.** A reworked Theme section with custom colors and an
  option to hide message previews in the list.
- **Labels and folders in the Focus view menu.** Jump straight to any label
  or folder from the menu at the top left; its Cmd/Ctrl+\ key now shows only
  while Cmd/Ctrl is held.
- **Smoother closing.** Dialogs, menus, toasts and the calendar, compose and
  search popovers now fade out instead of vanishing.

### Fixed

- **Settings export password.** A password that is too short now says so
  instead of silently keeping Export greyed out, and password fields keep
  their rounded corners when focused.
- **Open emails in the Focus layout** scroll under the command bar and fade
  out behind it, instead of stopping at a hard edge above it.

### Changed

- **One status dot in the Focus top bar.** Sync and search indexing share a
  single small dot; hover it for details, or click it while indexing to open
  RAG Search settings.
- **Attachments** show only their size under the file name.
- **Faster inbox and startup.** The inbox loads details only for the page on
  screen, and startup skips needless checks on cached mail.

## [0.2.46] - 2026-11-30

### Added

- **Focus layout (beta).** A new, calmer layout you can turn on in Settings >
  Appearance. One column with no sidebar: inbox tabs with unread counts sit
  in the top bar (hold Cmd/Ctrl to see their 1-9 keys), and a floating
  command bar shows the shortcuts that matter where you are. Opening an email
  gives it the whole window, J/K steps through conversations and Esc returns
  to the same place in the list. The calendar, compose, search, settings,
  onboarding and dialogs all take the new look while it's on, and you can
  switch back to the classic layout at any time. Classic users get a one-time
  invite to try it.
- **Width options for the Focus layout.** Choose separately whether the mail
  list and an open email use the whole window or a comfortable column.
- **Expand all messages.** Press `;` in a conversation to expand or collapse
  every message, or turn on Settings > Reading > Expand all messages to open
  conversations fully expanded.
- **Richer PDF previews.** Links in a PDF open in your browser, links to
  other pages jump there, comments and highlights show their notes, and text
  can be selected and copied.
- **Indexing indicator.** While semantic search is building its index, a
  small indicator in the top bar shows its progress, and Settings > RAG Search
  explains that indexing can use a lot of CPU until it finishes.
- **Settings export and import.** Save your AI settings or all settings to a
  file, optionally with API keys and protected by a password, and load them
  on another computer.
- **More for AI apps over MCP.** Connected AI apps can manage settings,
  labels, inbox tabs, snippets, rules and calendar events, each behind a new
  permission that is off until you turn it on.
- **Proton Mail Bridge.** Connect Proton Mail through Bridge's local STARTTLS
  servers and its account certificate. See
  [Connect Proton Mail Bridge](docs/proton-bridge.md).

### Fixed

- Folder names with non-Latin characters (for example on Yandex) show
  properly instead of encoded text, and Mark done finds Russian archive
  folders (#115).
- AI providers and gateways that require HTTP/1.1 no longer reject requests
  with "426 Upgrade Required" (#116).
- Certificate trust for custom servers is explicit, and only the
  certificate itself is stored.

### Changed

- Unread badges and inbox tab counts read an index instead of scanning every
  message, so large mailboxes stay responsive while syncing (#117).
- Scrolling the mail list is smoother.
- The README shows the new layout with fresh screenshots.

## [0.2.45] - 2026-11-24

### Added

- **Custom keyboard shortcuts.** Settings > Shortcuts lists every command
  with its keys. Record new keys or sequences, add or remove keys, and
  reset a row or everything. Comail asks before taking a key another command
  uses, and your keys show up in the ? help, the palette and tooltips
  ([#105](https://github.com/DeanOpen/slim-email/issues/105)).
- **Contacts from CardDAV.** Connect an address book server per account in
  Settings > Calendar > Contacts (CardDAV), reusing a CalDAV sign-in on the
  same server. Contacts feed autocomplete, contact search and sender names,
  and the contact pane shows title, organization, other addresses and phone
  numbers. Read-only for now
  ([#106](https://github.com/DeanOpen/slim-email/issues/106)).
- **HTML signatures.** The signature editor has a Rich text / HTML switch,
  and pasted HTML signatures keep their layout
  ([#102](https://github.com/DeanOpen/slim-email/issues/102)).
- **Zoom and brighter dark-mode text.** Settings > Appearance sets the zoom
  from 90% to 150%, also with Cmd/Ctrl +, - and 0, and an option makes text
  brighter in the dark theme (#110, thanks @ravitejarapolu).
- **Tab counts.** Settings > Inbox layout chooses what the number beside each
  tab shows: unread conversations, every conversation, or nothing
  ([#108](https://github.com/DeanOpen/slim-email/issues/108)).
- **Bundles mixed into the list.** In the avatar inbox, a new "Mix bundles
  into the list" setting places each bundle among your Important mail by its
  newest message instead of pinning bundles on top. Clicking a bundle opens
  it in place, J/K walks into it, and its row previews the newest subjects
  in the bundle's label color. The tab bar is hidden on Important while it
  is on (#86, thanks @andy-n).

### Changed

- Adding a category label such as News, by hand or by a rule, moves the
  conversation into that tab and keeps it there. Removing the label sends it
  back to where your rules put it
  ([#103](https://github.com/DeanOpen/slim-email/issues/103)).
- Run automations applies your rules to mail already in the inbox, not only
  to new mail. If a rule archives, trashes, marks read or uses an AI check,
  Comail asks first.

### Fixed

- Ctrl+, opens Settings, as its tooltip says
  ([#104](https://github.com/DeanOpen/slim-email/issues/104)).
- Mouse back/forward buttons work while the pointer is over an email
  ([#107](https://github.com/DeanOpen/slim-email/issues/107)).
- CalDAV and CardDAV servers that write empty elements with end tags (such as
  go-webdav servers) no longer fail with "no calendars found on the server"
  (#113, thanks @chrisgoddard).

## [0.2.44] - 2026-11-18

### Fixed

- Outlook and other accounts that aren't Gmail receive new mail again.
  0.2.42 and 0.2.43 sent these servers a malformed request for message
  headers. Outlook answered it with no messages and no error, so new mail
  was skipped, and accounts added on those versions stayed empty. Updating
  fetches the mail that was skipped.
- Outlook meeting invites whose text part is empty load instead of staying
  unloaded and counting as failed.

## [0.2.43] - 2026-11-18

### Fixed

- Large Gmail mailboxes no longer get stuck syncing history. One message
  whose structure Gmail describes in a way the IMAP parser rejects used to
  fail the same 500-message batch forever and keep every other folder from
  starting. Sync now sets that message aside, saves its headers anyway and
  carries on, and a failing folder no longer holds up the rest
  ([#101](https://github.com/DeanOpen/slim-email/issues/101)).
- New-mail checks and background body downloads get past such a message
  too. Its body is downloaded whole if it is small, or loads when you open
  it.
- Messages with slightly malformed Base64 bodies (stray characters, padding
  in the middle) now load instead of retrying forever as "1 failed".
- Failed message retries back off up to an hour instead of retrying every
  minute.

## [0.2.42] - 2026-11-17

### Added

- **Manual sync and account switching in the sidebar.** Check for new mail
  on demand, switch accounts from the sidebar, and jump to an account's
  settings from there (#85, thanks @hungcuong9125).
- **Private AI routing on OpenRouter.** With OpenRouter as the AI endpoint,
  requests go only to providers that keep no data (on by default; turn it
  off in Settings > AI if your model has no such provider) (#91, thanks
  @andy-n).
- **Quick replies can be turned off.** A setting in Settings > AI stops the
  composer from sending the thread to the AI for reply suggestions (#92,
  thanks @andy-n).

### Changed

- The search field fills the row and lines up with the Search/Ask toggle,
  and no longer draws a second focus ring around the text.
- Inbox lists and unread badges load much faster on large mailboxes
  (#100, thanks @andy-n).
- The log file records less: info level by default, no sender addresses,
  unsubscribe links or search text, and it is readable only by you
  (#96, thanks @andy-n).

### Fixed

- Deleting forever from Trash works for messages moved there by Comail, on
  Gmail, Microsoft and other IMAP servers (#84, thanks @hungcuong9125).
- Opening mail from the full-screen calendar leaves the calendar
  (#82, thanks @hungcuong9125).

### Security

- A malformed calendar invite can no longer crash mail sync, the calendar
  or reminders; a part the parser can't read is skipped (#88, #89, #90,
  thanks @andy-n).
- Attachment names can't disguise their file type with right-to-left
  characters, and on Windows can't write outside Comail's attachment
  folder (#93, thanks @andy-n).
- Opened and saved attachments are marked as downloaded, so macOS
  Gatekeeper and Windows SmartScreen check them first (#94, thanks
  @andy-n).
- Remote images in messages are fetched without a referrer (#95, thanks
  @andy-n).
- Raw server responses, which can include message headers, no longer reach
  error messages or the log (#97, thanks @andy-n).
- Dependency updates for published advisories in ammonia, calamine,
  pulldown-cmark, rustls-webpki and others (#87, thanks @andy-n).

## [0.2.41] - 2026-10-22

### Added

- **Pinned sidebar.** A Pin button keeps the navigation sidebar docked
  next to your mail on windows 960px or wider; narrower windows fall back
  to the drawer without losing the setting (#80, thanks @hungcuong9125).

### Changed

- **Simpler IMAP sign-in.** The form asks only for your address, password
  and an optional sender name. Pick Fastmail, iCloud, Gmail or Custom from
  a row of buttons; preset servers fold into one line you can edit, and
  Custom guesses the server names from your address.

### Fixed

- Settings opened during onboarding can be scrolled again; grabbing its
  scrollbar used to drag the window instead.
- When Google or Microsoft sign-in isn't set up yet, the sign-in buttons
  now open Settings on Accounts, where the setup fields are, instead of
  the first Settings page.
- Conversations moved to Trash or Spam no longer linger in All, Starred or
  Snoozed, and their unread mail no longer counts toward other badges
  (#79, thanks @hungcuong9125).

## [0.2.40] - 2026-10-19

### Added

- **Sender name.** Each account's edit dialog has a new "Sender name" field,
  the name recipients see next to your address. It takes up to 60
  characters, enough for a full name plus an organization. Changes apply to
  the next email you send.

### Changed

- The old "Display name" field is now called "Inbox label", to make clear
  it only labels inbox rows and never shows to recipients.

### Fixed

- Mail sent from Google and Microsoft accounts went out as the bare email
  address because sign-in never saved a name (#77). New sign-ins now pick up
  the name from your Google or Microsoft profile. For an account you already
  have, set the name under Settings › Accounts › Edit; signing in again also
  fills it in if it is still empty.

## [0.2.39] - 2026-10-18

### Added

- **Splits can count every conversation.** Each split rule has a new
  "count every conversation" option. When it is on, the tab badge counts
  everything the split holds, not only unread mail. Splits count unread only
  by default, as before.

### Fixed

- Bulk actions on search results (for example selecting several `is:unread`
  results and pressing Read) now take effect. Before, they failed without
  reaching your mailbox (#75, thanks @knothhe).
- A bundled inbox row for a count-all split no longer looks unread when all
  of its mail has been read.

## [0.2.38] - 2026-10-18

### Added

- **Forward with or without files.** Forwarding a message now carries its
  attachments (not the images embedded in the body). An "Include N
  attachments" checkbox in the composer turns them off or back on. Files
  that haven't downloaded yet are fetched first, and Send waits for them.

### Fixed

- Opening an attachment in its default app no longer fails with "Not allowed
  to open path".

## [0.2.37] - 2026-10-18

### Changed

- **AI model fields confirm saves.** Picking a model from the list saves it
  right away and shows a short "Saved" check, on the main model and on every
  tier (Instant, Cheap, Intelligent).

### Fixed

- Saving an AI API key now loads the endpoint's model list immediately, so
  the model fields offer choices without reopening Settings.
- Picking a model from the dropdown no longer gets lost when Settings is
  closed right after (it used to save only on blur or Enter).
- When the model list can't load, the hint says why (for example a rejected
  key or being offline) instead of waiting for a list that never comes.

## [0.2.36] - 2026-10-18

### Fixed

- Comail no longer stays stuck on "Offline" after the Mac wakes from a long
  sleep. Signing back in to the mail server now gives up after 30 seconds
  instead of waiting forever on a dead connection, and switching back to the
  Comail window while it shows Offline makes it reconnect right away.
- When the AI search filter fails because the AI provider rejected your API
  key, the error says so and offers an "Open AI settings" button.
- The search bar no longer jumps sideways while you type: the loading spinner,
  AI filter button and result count keep fixed places.

## [0.2.35] - 2026-10-18

### Added

- **AI filter in search.** Describe the mail you want in plain words ("all
  email from hoang with subject software update") and press `Cmd/Ctrl+O`. The
  search box fills with the real filter, using your contacts' actual
  addresses. If a name fits several people, Comail asks which one: pick with
  `1`-`9` or a click, or type an answer.
- **Keyboard navigation in the mailbox menu.** The hamburger menu takes focus
  when it opens. `Up`/`Down` (or `J`/`K`) move through it, `Enter` opens a
  row, and `Right`/`Left` expand and collapse folders.

### Changed

- **Ask AI reads more before answering.** It can open whole conversations
  (including bodies that haven't downloaded yet), streams its answer as it
  writes, and no longer shows "Let me search..." filler as the answer.

### Fixed

- The Avatar inbox layout shows the hamburger menu icon again, instead of a
  home icon.
- The composer footer no longer wraps the shortcut hint and "Draft saved"
  onto several lines when space is tight.
- A new search puts the highlight back on the first result.

## [0.2.34] - 2026-10-18

### Fixed

- **macOS builds are back.** The macOS builds of v0.2.31, v0.2.32 and v0.2.33
  failed while compiling the new app icon, so those releases shipped only
  Windows and Linux installers and Macs were not offered the update. The icon
  is now compiled ahead of the build. This release includes the macOS `.dmg`
  and the auto-update, with everything from v0.2.31 to v0.2.33.

## [0.2.33] - 2026-10-18

### Changed

- Release pipeline change only (a first attempt at the macOS build fix). Its
  macOS build still failed, so it shipped Windows and Linux installers only.

## [0.2.32] - 2026-10-18

### Added

- **Discard a draft any time.** The composer has a Discard button and a
  `Cmd/Ctrl+Shift+Backspace` shortcut, so a saved draft can be thrown away even
  without unsaved edits.
- **Delete draft** button on draft cards in a conversation.

### Fixed

- Trash in the Drafts view deletes only the drafts. The thread they reply to
  stays where it is instead of going to Trash with them.
- The From picker and other native dropdowns are readable on Windows and Linux
  (options use the theme's own colors instead of near-white text on white).

## [0.2.31] - 2026-10-18

### Added

- **AI clients over MCP.** Comail can serve a local MCP endpoint
  (`127.0.0.1` only, with a bearer token) so Claude Code, Claude Desktop,
  ChatGPT, Cursor, VS Code, Windsurf, Codex, Gemini CLI, Zed, LM Studio and
  other MCP clients can search, read and draft mail. Settings > AI clients
  (MCP) adds Comail to each app in one click or gives you a config to paste.
  Organizing and sending are separate permissions, both off by default, and
  recent tool calls are shown.

- **Decision models.** AI categories and the AI checks in rules and splits can
  go to a decision model that returns typed answers (yes/no with a confidence
  score, or one pick from a list) instead of chat text. Supported providers are
  TypeSafe Jev through OpenRouter, OpenAI's Decisions API, and any compatible
  endpoint. You can add backup providers, which are tried in order. Answers
  below a minimum confidence (60% by default) count as "no". If every provider
  fails, Comail falls back to the chat model, and with no AI at all, conditions
  and built-in sorting keep working. Set it up in Settings > AI > Decision
  model, where a Test button checks each provider.
- **Rules with conditions and AI checks.** A new rules editor matches on
  sender, recipient, subject, label, automated mail, and attachments, combined
  with AND / OR / NOT, plus an optional yes/no AI check. The AI is only asked
  about mail that passes the condition. Split inbox tabs can use AI checks
  too, and "Run automations" re-applies everything to existing mail.
- **Avatar inbox.** A second inbox style, alongside the classic dense list,
  with taller rows and sender pictures. You choose between them by clicking a
  preview in Settings. Each sender's picture is looked up once (Gravatar, then
  the company's BIMI brand logo, then the site icon), cached on disk, and can be
  turned off. Webmail domains never show the provider's logo.
- **Bundles.** In the avatar inbox, the tabs other than Important collapse
  into single rows that preview their newest senders.
- **Inbox layout options:** show or hide the bundles above Important mail,
  and turn the Today / Yesterday date headers on or off.
- **Accent color and fonts.** Pick an accent color and a typeface from a
  curated set or any Google Font.
- **"New mail" dots on inbox tabs** for tabs that got mail since you last
  looked at them.
- **Verification codes.** One-time codes ("Your code is 482913") are detected
  in incoming mail. They appear in the notification and can be copied to the
  clipboard automatically; on a Mac, Universal Clipboard makes them pasteable
  on your iPhone. Prices, phone numbers, dates, and order numbers are ignored.
- **Apple Intelligence (macOS 26+, Apple silicon).** Choose Apple's on-device
  model as the AI provider. It needs no API key, costs nothing, works offline,
  and keeps everything on your Mac. Settings tells you why it's unavailable when
  it is (wrong hardware, Apple Intelligence turned off, model still
  downloading, or an older macOS).
- **Siri and Shortcuts (macOS).** Six actions: Get Latest Verification Code,
  Check Unread Mail, Catch Up on Mail, Ask About My Email, Compose Email, and
  Search Mail.
- **Calendar day view and sidebar.** A Day view next to Week and Month, a
  time grid with a live "now" line, a mini month for jumping between dates,
  per-calendar visibility toggles, and a popover listing every event on busy
  days.
- **Better attachment viewer.** Dedicated viewers for PDF, images, Word,
  spreadsheets, slides, and plain text, with thumbnails.
- **Search learns from you.** Threads and senders you open from search results
  rank higher next time. This history stays on your device and you can clear
  it in Settings.
- **Tips bar.** A dismissible strip that teaches the core shortcuts
  (done, snooze, compose, search, command palette).
- **Signature preview** in the signature editor.
- A `search_eval` example for testing search ranking offline against a copy of
  a real mailbox.

### Changed

- A new onboarding flow (connect an account, sync, personalize, learn the
  shortcuts) replaces the cinematic first-run intro.
- New app icon.
- The macOS `.dmg` opens to a branded window that shows where to drag Comail.

- The Settings layout has been reorganized into grouped sections (Appearance,
  Notifications, Reading & sending, Models & provider, Advanced), and each page
  now has a one-line description.
- New shared UI components (buttons, fields, menus, modals, icons) give screens
  a more consistent look.
- Contact autocomplete now ranks the people you email most at the top.
  Recipients of mail sent from Comail were never counted, and a migration
  recounts them from the mail you've already sent.

### Fixed

- Inline images in sent mail (pasted screenshots, signature logos) now go in a
  proper `multipart/related` part, so Gmail, Apple Mail, and Outlook display
  them instead of showing a broken image or an extra attachment.
- Switching signatures on a saved draft replaces the old signature instead of
  adding a second one.
- If a screen crashes while rendering, Comail now shows a recovery card instead
  of a blank window.

## [0.2.30] - 2026-09-02

### Added

- Create a split rule directly from an email message.

### Fixed

- `U` / `Cmd+U` no longer says "No unsubscribe link" for threads that
  aren't open, or for mail synced before v0.2.27.
- Toasts have been restyled.

## [0.2.29] - 2026-08-06

### Added

- Comail remembers the window's size and position.
- A first-day-of-week setting.
- Formatting shortcuts in compose, plus a Clear formatting command.

### Fixed

- Exchange IMAP authentication glitches are now retried.

## [0.2.28] - 2026-08-02

### Changed

- Account markers are now colored dots, and you can turn them on or off.
- Each account can have its own color and short name, picked by default from a
  curated palette.

## [0.2.27] - 2026-08-02

### Added

- One-click unsubscribe (RFC 8058), and unsubscribe for `mailto:` links, which
  sends the email for you.
- An unsubscribe button in the thread view.

### Changed

- Unsubscribe toasts now say what actually happened.

## [0.2.26] - 2026-08-02

### Added

- A banner when an account needs to sign in again.
- Account markers in the inbox.
- Calendar colors and local calendars.
- Split exclusions.

## [0.2.25] - 2026-07-21

### Added

- Attach files by clicking to choose them or dragging them into compose.

## [0.2.24] - 2026-07-20

### Changed

- You can delete any calendar event, including ones you didn't organize.

## [0.2.23] - 2026-07-20

### Fixed

- Deleted recurring calendar series no longer come back.
- Error toasts show the real reason.

## [0.2.22] - 2026-07-17

### Fixed

- Keyboard shortcuts keep working after clicking inside an email.
- Opening a thread scrolls reliably.
- The send chime is quieter.

## [0.2.21] - 2026-07-17

### Added

- A search operator guide that covers dates and sorting.
- Ask can be limited to one account.

### Fixed

- Scrolling after auto-advance.

## [0.2.20] - 2026-07-16

### Added

- A warning when a send is stuck waiting for you to sign in again.
- A Compose button.

## [0.2.19] - 2026-07-16

### Added

- Activity heatmaps.
- Guidance for setting up Google Calendar.
- A Gmail-style select-all toggle.

## [0.2.18] - 2026-07-16

### Added

- AI thread summaries now stream in and suggest calendar events.
- An email activity dashboard.
- Contact autocomplete per account.

## [0.2.17] - 2026-07-15

### Added

- @-mentions in compose.
- Start and end times for calendar events.

### Fixed

- Quoting of text in Unicode NFD form.

## [0.2.16] - 2026-07-15

### Added

- Local AI usage tracking that records model, scenario, and token counts only,
  never prompts or responses.
- AI automations can add a subject prefix or a note that only you see. The
  original message is never modified.
- Custom splits and auto-label tabs share one ordering that you can rearrange.

### Fixed

- Signature logos that only declare a height no longer stretch to full width.
- Settings panels show a single, tidy scrollbar.

## [0.2.15] - 2026-07-15

### Added

- Hybrid inbox routing: each email lands in exactly one tab. Your rules run
  first, then an optional AI classifier, then the built-in
  Marketing/News/Social/Pitch heuristics, then Important or Other.
- Split rules can route to any tab, match on To/Cc and attachments, and be
  dragged to reorder (priority numbers are shown).
- "Sort mail into categories" with AI, with decisions cached by sender.
- Auto categories can be deleted individually.

### Fixed

- Automated mail no longer shows up in both Other and its category.
- RFC 2047-encoded attachment filenames are decoded.

## [0.2.14] - 2026-07-14

### Added

- Two-way Microsoft 365 calendar sync through Microsoft Graph.
- Per-account themes, and a new Holiday theme.
- One-click AI signature generation.

## [0.2.13] - 2026-07-14

### Added

- A right-click menu on thread rows that works on the current selection.
- The left and right arrow keys move between threads, like `J` and `K`.

## [0.2.12] - 2026-07-14

### Fixed

- Remote images served over plain HTTP load by upgrading to HTTPS.
- Opening a thread scrolls to the first unread message.

## [0.2.11] - 2026-07-14

### Fixed

- Large Microsoft refresh tokens are split into chunks so they fit in Windows
  secure storage.
- Text in HTML emails, such as one-time codes, can be selected and copied.

## [0.2.10] - 2026-07-14

### Added

- In-app update downloads with live progress.
- The command palette can jump to folders and search mail, and runs the AI
  action for queries that start with a verb.
- Calendar quick-create recognizes online meetings and creates real Teams
  meetings.
- `subject:` and `body:` operators with quoted phrases.

### Fixed

- No white flash at launch.

## [0.2.9] - 2026-07-14

### Added

- A flow for signing an account back in.
- Address chips in the thread view.
- A redesigned calendar event form.
- Notifications while the window is unfocused.

### Fixed

- Recovery from misdecoded MIME, and repair of the full-text index.
- Thread and message loading is faster thanks to batching.

### Changed

- One NSIS installer for Windows, and tidier release assets.

## [0.2.8] - 2026-07-14

### Added

- A cinematic first-run intro.

### Fixed

- The keyring prompt now appears after the intro, not during it.
- Sync handles failures better, and notifications have been improved.

## [0.2.7] - 2026-07-13

### Fixed

- No more blip on the first click; audio is unlocked silently.
- Robot senders (noreply, alerts) never trigger the chime.

## [0.2.6] - 2026-07-13

### Fixed

- No chime for mail that arrived while Comail was closed.
- Hovering no longer selects rows in the thread list.

## [0.2.5] - 2026-07-13

### Added

- Ask AI, with streamed reasoning and source previews.
- Search exclusions (`exclude:` and `-term`).
- An unread badge on the dock.
- Attachment previews.

## [0.2.4] - 2026-07-13

### Added

- Header backfill that resumes from checkpoints.
- A dedicated connection for history sync, so new mail arrives instantly over
  IDLE.

### Fixed

- Office 365 throttling.

## [0.2.3] - 2026-07-13

### Changed

- Smarter search ranking, and a rate limit on the chime.

### Fixed

- Shortcut routing.

## [0.2.2] - 2026-07-13

### Added

- Message details with "via", sender search, and sounds.

### Changed

- Improvements to sync and IMAP.

## [0.2.1] - 2026-07-12

### Fixed

- OAuth issues. Logs now persist, and the setup guide has been overhauled.

[Unreleased]: https://github.com/DeanOpen/slim-email/compare/v0.2.73...HEAD
[0.2.73]: https://github.com/DeanOpen/slim-email/compare/v0.2.72...v0.2.73
[0.2.72]: https://github.com/DeanOpen/slim-email/compare/v0.2.71...v0.2.72
[0.2.71]: https://github.com/DeanOpen/slim-email/compare/v0.2.70...v0.2.71
[0.2.70]: https://github.com/DeanOpen/slim-email/compare/v0.2.69...v0.2.70
[0.2.69]: https://github.com/DeanOpen/slim-email/compare/v0.2.68...v0.2.69
[0.2.68]: https://github.com/DeanOpen/slim-email/compare/v0.2.67...v0.2.68
[0.2.67]: https://github.com/DeanOpen/slim-email/compare/v0.2.66...v0.2.67
[0.2.66]: https://github.com/DeanOpen/slim-email/compare/v0.2.65...v0.2.66
[0.2.65]: https://github.com/DeanOpen/slim-email/compare/v0.2.64...v0.2.65
[0.2.64]: https://github.com/DeanOpen/slim-email/compare/v0.2.63...v0.2.64
[0.2.63]: https://github.com/DeanOpen/slim-email/compare/v0.2.62...v0.2.63
[0.2.62]: https://github.com/DeanOpen/slim-email/compare/v0.2.61...v0.2.62
[0.2.61]: https://github.com/DeanOpen/slim-email/compare/v0.2.60...v0.2.61
[0.2.60]: https://github.com/DeanOpen/slim-email/compare/v0.2.59...v0.2.60
[0.2.59]: https://github.com/DeanOpen/slim-email/compare/v0.2.58...v0.2.59
[0.2.58]: https://github.com/DeanOpen/slim-email/compare/v0.2.57...v0.2.58
[0.2.57]: https://github.com/DeanOpen/slim-email/compare/v0.2.56...v0.2.57
[0.2.56]: https://github.com/DeanOpen/slim-email/compare/v0.2.55...v0.2.56
[0.2.55]: https://github.com/DeanOpen/slim-email/compare/v0.2.54...v0.2.55
[0.2.54]: https://github.com/DeanOpen/slim-email/compare/v0.2.53...v0.2.54
[0.2.53]: https://github.com/DeanOpen/slim-email/compare/v0.2.52...v0.2.53
[0.2.52]: https://github.com/DeanOpen/slim-email/compare/v0.2.51...v0.2.52
[0.2.51]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.51
[0.2.50]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.50
[0.2.49]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.49
[0.2.47]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.47
[0.2.46]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.46
[0.2.45]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.45
[0.2.44]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.44
[0.2.43]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.43
[0.2.42]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.42
[0.2.41]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.41
[0.2.40]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.40
[0.2.39]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.39
[0.2.38]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.38
[0.2.37]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.37
[0.2.36]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.36
[0.2.35]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.35
[0.2.34]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.34
[0.2.33]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.33
[0.2.32]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.32
[0.2.31]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.31
[0.2.30]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.30
[0.2.29]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.29
[0.2.28]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.28
[0.2.27]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.27
[0.2.26]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.26
[0.2.25]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.25
[0.2.24]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.24
[0.2.23]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.23
[0.2.22]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.22
[0.2.21]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.21
[0.2.20]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.20
[0.2.19]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.19
[0.2.18]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.18
[0.2.17]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.17
[0.2.16]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.16
[0.2.15]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.15
[0.2.14]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.14
[0.2.13]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.13
[0.2.12]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.12
[0.2.11]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.11
[0.2.10]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.10
[0.2.9]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.9
[0.2.8]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.8
[0.2.7]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.7
[0.2.6]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.6
[0.2.5]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.5
[0.2.4]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.4
[0.2.3]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.3
[0.2.2]: https://github.com/DeanOpen/slim-email/releases/tag/v0.2.2
[0.2.1]: https://github.com/DeanOpen/slim-email/commit/00e9056
