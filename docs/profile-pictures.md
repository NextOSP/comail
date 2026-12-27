# Profile pictures

> Where the picture next to a sender comes from, and what to do when it is missing.

## Turn pictures on

1. **On the computer:** open Settings &rarr; **Appearance** &rarr; **Inbox UI**
   and choose **Avatar**. The Focus layout shows pictures without this step.
2. Make sure **Show sender photos and logos** is on. It is on from the start. On
   the phone, use the search in Settings to find it.

## Where a picture comes from

Slim Email uses the first one it finds:

| Order | Source | Who has one |
| --- | --- | --- |
| 1 | Your organization's Microsoft 365 directory | Colleagues, once you allow it (below) |
| 2 | [Gravatar](https://gravatar.com) | Anyone who added a photo there for their address |
| 3 | The company's official logo (BIMI) | Larger companies |
| 4 | The company website's icon | Most companies |
| 5 | Initials | Everyone else |

For personal addresses such as `@gmail.com` or `@outlook.com`, only Gravatar is
asked. Otherwise every Gmail user would get Google's logo.

## Show your colleagues' photos (Microsoft 365)

1. In Entra, add the permission `User.ReadBasic.All` to your app registration:
   [which permissions to tick](oauth-setup.md#step-2--add-api-permissions).
   Choose **Delegated permissions**.
2. In Slim Email, open Settings &rarr; **Accounts**, find your Microsoft account
   and choose **Allow** next to **Colleagues' photos**.
3. Accept in the browser. The setting now says **On**.

This works for people whose address has the same domain as yours and who have a
photo in Microsoft 365. Personal Outlook.com accounts have no such directory.

## Show your own picture to others

- **Your own address:** add a photo for it at [gravatar.com](https://gravatar.com).
  Slim Email and other apps that use Gravatar will show it.
- **At work:** add a photo to your Microsoft 365 profile. Colleagues see that one.
- **Your company's logo:** publish a BIMI record for your domain, or put an
  `apple-touch-icon.png` on your website.

## With your own server

The server looks the pictures up for all your devices, so it needs internet access.
Allow colleagues' photos once, on any device.

If you moved to a server with a Slim Email older than 0.2.73, the computer may show
the list without pictures, because the move reset how it looks. Choose **Avatar**
again as described at the top.

## When a picture is missing or old

- **A new photo doesn't show yet.** Results are kept for 7 days, also when nothing
  was found.
- **Only initials, for everyone.** Check **Show sender photos and logos**, and that
  the computer or your server can reach the internet.
- **"Need admin approval".** Your organization has to allow the app:
  [who needs to agree](oauth-setup.md#step-3--admin-consent-who-needs-it).

## Privacy

Looking up a picture asks Gravatar with a scrambled form of the address (a hash),
and asks the sender's domain and website for a logo. To ask nobody, turn off
**Show sender photos and logos**.
