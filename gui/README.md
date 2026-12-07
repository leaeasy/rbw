# Desktop client

`rbw-gui` is a compact, read-only GPUI desktop client, displayed as
**Bitwarden**. It uses the existing rbw configuration, encrypted local database,
PIN support, and agent. It is an unofficial client.

Search and filter vault entries, browse details, copy fields, reveal secrets,
and generate TOTP codes locally. A compact password query is available with
**Ctrl+K**, the tray menu, or `rbw-gui --search`. The Linux system tray provides
quick access to the vault, synchronization, and locking. Settings control the
application theme, tray appearance and click behavior, and website icons.

![rbw-gui settings showing appearance, tray behavior, website icons, and security options](gui.png)

Build from the repository root (tested with Rust 1.93 on Linux):

```sh
cargo build --locked --bins
cargo build --locked -p rbw-gui
./target/debug/rbw-gui
```

GPUI requires a working graphical session and graphics driver. On Linux its
build dependencies include a C/C++ toolchain, pkg-config, Wayland/X11 development
libraries, xkbcommon, fontconfig, and Vulkan. Build with the checked-in lockfile:
it pins compatible versions of libc and command-fds for GPUI's xattr dependency.
The GUI is a separate workspace member; ordinary `cargo build` still builds
only the command-line package.

The desktop smoke check was performed on KDE Wayland. A forced X11 launch on
the same machine produced a black window, so X11 support still needs validation.

Configure an account first with `rbw config`, then `rbw login` and `rbw sync`.
For graphical unlock prompts, `rbw config set pinentry auto` selects
`pinentry-qt` when available. The GUI prefers an `rbw-agent` beside its own
executable; `RBW_AGENT` overrides that choice. `RBW_PROFILE` selects the same
profile as the CLI. An already running incompatible agent must be stopped
before using the new build.

Only one GUI runs per `RBW_PROFILE` and runtime directory. Launching it again
raises the existing window, or recreates the window if it was closed to the tray;
it never toggles a visible window closed. Different profiles can run concurrently.
Ownership uses an OS file lock (`gui.lock`) beside the agent socket, plus a
separate `gui.socket` for activation only. These files do not contain vault data.
The lock is automatically released on exit or a crash, and the next owner removes
a stale activation socket. The lock file itself is retained and should not be
deleted while an instance is running. A failed activation reports an error rather
than starting a duplicate GUI. Restart an older GUI build once to enable this behavior.

The window supports searching names, usernames and URLs, filtering types and
folders, browsing details, copying fields, revealing secret fields, local TOTP
generation, synchronization, and locking. Enter in the search field opens the
first result. Ctrl+F focuses search, Escape returns to the list, Ctrl+R syncs,
and Ctrl+L locks. The search and list position survive returning from details.
Appearance can follow the desktop or use a fixed light/dark theme. Select the
theme in Settings; it applies immediately and is saved to `gui.json` beside
the current profile's `config.json`, without changing agent configuration.
Tray icon appearance independently supports light, dark, or following the app
appearance. These choices are also stored in `gui.json` as `tray_appearance`.
Normal window dimensions are saved there as `window_size` after 700ms without
resizing and restored at startup. Maximized, fullscreen and tiled dimensions
do not replace the saved normal size; position is not saved.
The window requests client-side decorations explicitly. Its custom title bar
combines the application icon and title with the sync, lock, minimize, and close
controls in one row. Details omit the application icon and replace the main title
with a back button and item type. Drag the title area to move the window; the
client border supports resizing.
The title bar is 56px high, with 8px top window corners. Corners touching a tiled
edge become square. The local `vendor/gpui-component` patch keeps window borders
and root backgrounds aligned with these corners; see its `RBW-PATCHES.md`.
The title bar displays the embedded `assets/icon.svg` at 32px and preserves its
colors. The native window title is explicitly set to the application name so
the taskbar can display it independently of the client-drawn title bar.
Buttons follow the application theme and highlight on hover; close uses a red
background with a white icon on hover. The tray directly renders one complete
embedded SVG for each state, without composing a base and badge:

| State | SVG |
| --- | --- |
| Account not configured | `state-information.svg` |
| Locked | `state-pause.svg` |
| Unlocked and ready | `state-ok.svg` |
| GUI-initiated sync | `state-sync.svg` |
| Loading vault entries or details | `state-download.svg` |
| Explicit network failure | `state-offline.svg` |
| Invalid configuration or authentication required | `state-warning.svg` |
| Other operation failure | `state-error.svg` |

Only the SVG's text foreground follows the tray appearance setting; its original
status colors remain intact. Both theme variants are rendered once at startup.
Tooltips include the state and whether the local vault is unlocked. Cancelling
pinentry does not produce an error state. Network and authentication failures are
classified conservatively from the agent's error text; other failures show Error.
Offline and error states survive ordinary polling until a retry or successful
operation; locking clears operation state. A failed sync preserves loaded local
entries. Missing or invalid configuration takes priority over operation state.
The agent's own periodic sync has no progress notifications and is not displayed
as a GUI sync. Existing `tray.svg` and `vcs-*` resources are no longer used.
Configuration and agent lock
state are checked in a background worker about once a second; unchanged states
do not trigger tray updates or UI redraws.

On Linux, a StatusNotifierItem tray icon provides Show Window, Password Query, Sync Vault, Lock Vault, and
Quit actions, with matching desktop theme icons. It requires a desktop with
StatusNotifierItem support. When tray
registration succeeds, closing the window removes its native surface and taskbar
entry while the application and tray remain running; use the tray Quit action to
exit. If tray registration fails,
closing the window exits normally.
Clicking the tray icon dismisses the active window, raises an inactive window, or
creates a window when none exists. Show Window always opens or raises the window.
The minimize button still performs ordinary minimization and retains a taskbar
entry. GPUI on Linux has no hide/unhide API, so closing to the tray drops the view
and reopening loads a fresh view; search, selection, and revealed fields reset.
Window size and appearance are retained. Closing to the tray does not lock the agent;
its existing idle timeout remains in effect. Quitting clears this client's
displayed data and its unchanged clipboard value, but does not stop or lock
the shared agent.
The local `vendor/gpui` patch keeps the Linux event loop alive after the last
native window closes; see its `RBW-PATCHES.md`. The tray is owned by the application
and continues checking agent lock state while no window exists.
Sync Vault also works while closed to the tray, without opening a window or
unlocking the vault. It updates the encrypted local cache using the existing
login session; authentication or network failures appear in the tray state.
Sync is disabled while the tray reports syncing or loading. With an unlocked
window open, successful sync also reloads the displayed entries.

### Website icons

Login items in the vault list, details, and compact query show a favicon for the
first valid HTTP(S) website domain in their URIs. Icons load in the background
from `https://icons.bitwarden.net/{domain}/icon.png`; the existing local icon
remains visible while loading or when unavailable. Only the domain is sent,
without the URI's credentials, port, path, or query. IP addresses, single-label
hosts, `.local` hosts, and non-web URIs are skipped.

Under **设置 → 网站图标**, turn fetching on or off. Disabling it also stops
displaying cached website icons. Successful icons are cached for seven days and
failed requests for one hour in the current profile's cache directory under
`favicons/` (normally `~/.cache/rbw/favicons/`). Main and query windows share the
same in-memory cache. Downloads have a four-second timeout, a 1 MiB size limit,
and at most four concurrent requests. Unsupported or invalid images use the
local fallback icon.

For a custom compatible icon service, set `favicons` in the profile's `gui.json`
(normally `~/.config/rbw/gui.json`) and restart the application:

```json
{
  "favicons": {
    "enabled": true,
    "server": "https://icons.bitwarden.net"
  }
}
```

The server URL may include a path prefix; the application appends
`/{domain}/icon.png`. Cache entries are separated by service and domain.

### Compact password query

Choose **密码查询** in the tray menu, press **Ctrl+K** in the application,
or run `rbw-gui --search` from the command line
to open an independent compact window containing the application icon, a
focused search box, and a “切换完整界面” icon button on the right. Enter at least two characters (including Chinese characters)
to load and show matching login items that contain a password. Search matches
the name, username, and website. If needed, the existing pinentry flow unlocks
the vault when the search starts.

Use **↑ / ↓** to select a candidate and **Enter** to copy its password, or click
a candidate to copy directly. Passwords are decrypted only for the selected
copy operation, and the usual lock checks and 30-second clipboard cleanup apply.
After a successful copy the query window closes automatically; switch to the
target application to paste. Clipboard cleanup remains owned by the application
for 30 seconds after the window closes, and does not erase replacement content.
**Esc** closes it to the tray and clears the application's clipboard content.
Click the application icon, click the “切换完整界面” button, or press **Ctrl+K** again to open or activate the full vault.
Switching to the full vault from the query window closes the query window.
Opening the query window leaves the main window open.
`--search` opens only the query window on first launch. When the application is
already running, it activates or recreates the query window in that instance,
regardless of the tray-click preference. A launch without arguments activates
the main window. Quit an older build once before using the new activation command.
The query surface has fixed dimensions and a rounded content panel: results
expand inside it without resizing or repositioning the native window. The
unused transparent area does not receive pointer input on Wayland.
Compact window dimensions do not replace the saved full-window size.

In Settings, **托盘点击行为** selects the default tray-click target: **主窗口**
(default) or **密码查询**. Clicking toggles only the chosen window; the right-click
menu always offers both explicit open actions. This preference is saved as
`tray_click` (`main_window` or `password_query`) in `gui.json`.

Agent lock status is checked about once a second without extending its idle
timeout. Locking or losing the agent clears the displayed data and invalidates
outstanding results. TOTP refreshes locally and does not keep the agent unlocked.
Secret fields hide after 30 seconds. Copied content is cleared after 30 seconds,
on lock, or on window close, provided the clipboard still contains that value.
Clipboard managers may keep their own history. Plaintext model strings are
zeroized on drop; GUI text rendering and the system clipboard can make copies
outside those buffers.

On Linux, the GUI listens for desktop screen-lock notifications through D-Bus
(`org.freedesktop.ScreenSaver`, GNOME, Cinnamon, and MATE), and for the current
logind session's `Lock` and `LockedHint` notifications. A lock immediately requests
an agent lock and clears sensitive data in both windows and any unchanged copied
secret. Monitoring continues when the windows are closed to the tray, and bus
connections are retried after disconnection. Unlocking the desktop does not
unlock the vault. Desktops must expose one of these D-Bus interfaces for this
integration to work.

Account setup, editing, attachments, password history, and browser autofill
are not included in this version.
Linked custom fields use the corresponding built-in field already displayed.
Settings show policy information and provide a persistent theme selector;
change account and timeout options with `rbw config`.

For a desktop launcher, install `rbw-gui` and `rbw-agent` into the same directory
on PATH, place `rbw-gui.desktop` under `~/.local/share/applications/`, and place
`rbw-gui.svg` under `~/.local/share/icons/hicolor/scalable/apps/`.
The desktop file includes a **搜索密码** action running `rbw-gui --search`.
Replace an existing installed desktop file to expose the action in the launcher.
