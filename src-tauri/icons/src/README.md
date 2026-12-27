Sources for the app icons. The mark matches the website's `favicon.svg`.

- `../icon.svg`: desktop tile, rendered to `../../app-icon.png`, then `pnpm tauri icon src-tauri/app-icon.png`.
- `full-bleed.svg`: phones (`../ios`, `../android`), where the system cuts the corners.
- `envelope.svg`: the layer in `../Icon.icon` (macOS 26 and later).
- `tray.svg`: the menu bar icon, `../tray-template.png`.
