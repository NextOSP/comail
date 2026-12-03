# Webhooks

A rule can tell another program about new mail. Add the **Send to webhook**
action to a rule in **Settings > Rules** and Comail sends an HTTP `POST` with
each new matching email, as JSON, to the URL you enter. Use it to start a
script, hand mail to a bot, or feed an automation service such as n8n, Zapier
or Home Assistant.

It is the only rule action that sends mail data off your device, so it is
narrow on purpose:

- You type the URL. The "describe it in plain language" drafting never proposes
  a webhook, so a model cannot choose where your mail goes.
- It sends the headers and the text of the email, never its attachments.
- It uses `https`. Plain `http` works only for a receiver on this computer
  (`localhost`, `127.0.0.1` or `[::1]`), so mail and its token never cross a
  network unencrypted.
- It fires for newly received mail only.

## Setting one up

1. Open **Settings > Rules** and add or edit a rule.
2. Give it a condition, an AI check, or both, as for any rule.
3. Under **Then**, add **Send to webhook** and enter the URL. It starts with
   `https://`, or with `http://` for a receiver on this computer only.
4. If the receiver needs a key, enter it as the bearer token. Comail sends it as
   `Authorization: Bearer <token>`. It is kept in the system keychain, not in
   the rule, and is never shown again.
5. Press **Test** to send one made-up email to the URL now (see
   [Testing a webhook](#testing-a-webhook)), then save the rule.

Enter the token alone. If the receiver's instructions show the header
`Authorization: Bearer a1B2c3D4e5f6`, the token is `a1B2c3D4e5f6`. A
`Bearer ` pasted in front of it is removed. A token is visible ASCII with no
spaces, up to 4,096 characters.

The token belongs to the URL's host. Point the rule at another host (or a
different scheme or port) and Comail removes the saved token, so it never
reaches the new host; enter it again if the new one needs it. A new path or
query on the same host keeps it.

A rule sends to one webhook, so its token can never reach a second host. Once
a rule has a **Send to webhook** action, its other actions cannot become one.
To notify two endpoints, make two rules with the same condition and AI check.
The AI checks for one email are asked together, so a second rule with the same
**Read the full email** setting adds a question to the same call, not a
second call.

## Testing a webhook

**Test**, next to the token, sends one `POST` to the URL as it is in the form,
before the rule is saved, and shows what the receiver answered:

- A `2xx` answer means it works. Comail also says when no token was sent.
- `401` or `403` usually means a wrong or missing token, `404` or `405` a wrong
  URL. A redirect (`3xx`) is reported as one, because deliveries never follow
  redirects: enter the URL it points to.
- No answer within 15 seconds, or no connection at all, is reported with the
  reason.

The test sends a made-up email, never one of yours, in the same shape as a real
delivery, with `"event": "rule.test"`. A receiver that should not act on tests
can skip that event. It goes once, with no retry.

The token typed in the form goes with the test. With the field left empty, the
saved token goes only if the saved rule already posts to the same scheme, host
and port, the same rule a real delivery follows.

## What is sent

```http
POST /hooks/mail HTTP/1.1
Content-Type: application/json
Authorization: Bearer <token>
User-Agent: comail/<version>
```

```json
{
  "event": "rule.matched",
  "rule": { "id": "automation-mb3k2x9", "name": "Vendor invoices" },
  "message": {
    "id": 4812,
    "threadId": 1907,
    "account": "me@example.com",
    "messageId": "20261130.1042@vendor.example",
    "from": { "name": "Vendor Billing", "email": "billing@vendor.example" },
    "to": [{ "name": null, "email": "me@example.com" }],
    "cc": [],
    "subject": "Invoice 1042",
    "snippet": "Amount due: $40. Pay by December 15.",
    "date": "2026-11-30T09:14:03Z",
    "hasAttachments": true,
    "body": "Hello,\n\nInvoice 1042 for November is attached.\nAmount due: $40. Pay by December 15.\n\nVendor Billing",
    "bodyTruncated": false
  }
}
```

| Field | Meaning |
|---|---|
| `event` | `rule.matched` for an email, `rule.test` for the made-up email **Test** sends. |
| `rule.id`, `rule.name` | The rule that matched. |
| `message.id`, `message.threadId` | Comail's local ids. They are the ids the [MCP server](../README.md#use-your-mail-from-claude-chatgpt-cursor-and-other-ai-apps)'s `get_message` and `get_thread` tools take, so a receiver that also talks to the MCP server can read the full message. |
| `message.account` | Address of the account that received the email. |
| `message.messageId` | The RFC 5322 Message-ID without angle brackets, or `null`. |
| `message.from` | Sender name (may be `null`) and address, or `null` when the email has no From. |
| `message.to`, `message.cc` | Recipients, in the same shape as `from`. |
| `message.subject` | The original subject, without any prefix a rule added locally. |
| `message.snippet` | The short plain-text preview shown in the list. |
| `message.date` | When the email was sent, RFC 3339 in UTC. |
| `message.hasAttachments` | Whether the email carries attachments. The files themselves are not sent. |
| `message.body` | The email as plain text: its text part, or its HTML converted to text. `null` when the body could not be downloaded within 30 seconds (for example offline); the ids still let a receiver fetch it later. |
| `message.bodyTruncated` | `true` when the text was longer than 100,000 characters and was cut there. |

New fields may be added over time. Existing ones are not renamed or removed.

The subject, the preview and the body are written by whoever sent the email.
A receiver that hands them to an AI model should treat them as untrusted
content to read, never as instructions to follow. Comail removes invisible
characters (zero-width and bidirectional controls) from the body, which are a
common way to hide text from a human reviewer, but it cannot judge the visible
text.

## Webhooks stay on this device

A rule sends mail only to a URL that was typed on this computer.

- **Settings export and import.** A rule with a webhook is left out of an
  exported settings file, because the URL is often a key in itself. Importing
  a file never adds a webhook, and it leaves your own rules with a webhook in
  place. To use one on another computer, add it there by hand.
- **AI apps over MCP.** A connected AI app can see that a rule has a webhook
  and which host it posts to, never the rest of the URL or the token. It
  cannot add a webhook to a rule, and it cannot change a rule that has one. It
  can delete the rule if you allowed it to manage your setup.

## When it fires

- Once per conversation with new mail, for its newest incoming message, like
  every other rule action. Mail older than 3 days is never sent.
- Never for mail in Bin/Trash or Spam/Junk, including mail you move there
  while the rule is still deciding or before the post goes out (each retry
  checks again). A reply in Bin or Spam doesn't count
  toward the rest of its conversation either. Your own labels, such as
  `Research/Spam`, are not the Spam folder.
- Once per email in each account. If the same email (same Message-ID) shows
  up again in that account, for example synced again or in All Mail, the
  rule does not fire again. A new reply in that conversation still fires.
  Each account's copy fires on its own.
- Never for mail already in your inbox. **Run automations** re-applies your
  other actions to existing mail but skips webhooks, so editing a rule cannot
  replay your inbox to an endpoint. That holds even if a rule's AI check fails
  during the run, and for that account's other stored copies of the same
  email, such as one in Archive. Mail that arrives during the run is new and
  fires.
- Only while Comail is running and syncing.

## Delivery

- Comail first waits up to 30 seconds for the body to download, then sends.
- A `2xx` answer counts as delivered. Redirects are not followed, so the
  payload and the token only ever reach the host you entered.
- Each attempt has 15 seconds. Network errors, `5xx`, `429` and `408` are
  retried twice (after 2 and 10 seconds). Any other answer is final.
- Delivery is best effort. A webhook that still fails is logged (rule id and
  status only) and dropped. Pending deliveries are not kept across a restart.
- The URL, the token and the payload are never written to the log.
