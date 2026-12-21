![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

Switch the model provider for Claude Code. Save multiple Anthropic-compatible endpoints (Base URL, API key, model list) and apply the selected one to Claude Code with one click.

Two entry points: a native Windows GUI, and a console CLI for Windows and Linux that is built for scripts and agents.

## Features

- Manage providers: name, base URL, auth mode (`bearer` / `api_key`), key, models, default model and an optional separate models URL
- Fetch a provider's model list online and browse it as a searchable, collapsible checklist, with **Deselect all** and a lossless multiline text fallback
- Check one model at a time with a minimal request and inspect the upstream HTTP status and raw response body in a modal; probes to the official OpenCode Go endpoint include the session routing header it requires
- A Settings dialog for interface language, launch at sign-in, minimize to tray on start (checked by default; it only affects a sign-in launch and is enabled or greyed out together with autostart), masking saved keys on screen, an optional outbound proxy for ClaudeSwitch's own requests, and a manual GitHub release check
- Apply: write the base URL, key and model into Claude Code's `settings.json`, and register the key as trusted in Claude Code's own config so it does not ask again
- Undo the last apply
- Export / import all providers as plaintext JSON
- Before writing, check for running Claude Code sessions; refuse when busy or when the state is unknown
- Autostart for the current user, on by default for a new setup and controlled from Settings, with no administrator rights required; with the defaults, a Windows sign-in launch stays in the system tray instead of opening its window, while manually double-clicking the exe always opens the window
- A persistent system tray icon while the GUI runs: left-click opens or foregrounds the main window, right-click offers **Open ClaudeSwitch / Exit**. Closing the window hides it to the tray; only **Exit** in the tray menu ends the process

## Platforms

| | GUI | CLI |
|---|---|---|
| Windows 10/11 x64 | yes | yes |
| Linux x86_64 | no | yes |

Requires Claude Code (`claude`) to be installed.

## Install

Windows portable build: download `ClaudeSwitch-v*-win-x64.zip` from Releases, extract and run `ClaudeSwitch.exe`. No installer, no background service. Closing the window leaves the app in the tray; to quit, right-click the tray icon and choose **Exit**.

Build from source (Rust 1.85+, edition 2024):

```bash
cargo build --release --locked
```

On Windows this produces `target/release/ClaudeSwitch.exe` and `ClaudeSwitchCli.exe`; on Linux only `ClaudeSwitchCli`.

## Using the GUI

1. The hero shows the config currently active on disk: primary model, base URL, and the Auth Key value only (no `ANTHROPIC_AUTH_TOKEN =` / `ANTHROPIC_API_KEY =` prefix). With "Mask keys" on, the key is masked; turn it off in Settings to see the full value. Each of the base URL and Auth Key rows has its own Copy button fixed on the right. Long values are ellipsized in the flexible value column and never push Copy out; Copy always puts the complete underlying value on the clipboard. Confirmation is inline: the button turns green with a check and “Copied” for 1.5 seconds, with no additional success toast.
2. Click **Settings** immediately to the right of **Providers & Models** (same capsule style as **Add provider**). It contains the language dropdown, **Launch at sign-in**, **Minimize to tray on start**, **Mask keys**, **Use proxy**, and **Check for updates** with its result shown directly to the right of the button. Close it with Done, the ×, or Esc.
3. Under "Providers & Models" add or edit a provider: base URL, auth mode, key, then fetch the model list or type model IDs, and save. Saving only writes ClaudeSwitch's own store, never Claude's config. After a successful fetch, the full-width model area becomes a structured catalog below its search field: group headers collapse and expand, each model has a checkbox, and the list scrolls vertically with the mouse wheel or Page Up/Down/Home/End. Changing a checkbox updates the canonical model list. **Deselect all** sits between **Fetch models** and **Edit as text**: it clears every checked model, including filtered-out or manually added checked entries, while keeping all fetched rows available to re-check. With zero selected it stays in place, disabled. **Edit as text** switches to the lossless multiline editor; edits there are parsed back into checked rows, and IDs not in the fetched list are preserved as checked rows (IDs with no recognized family appear under "Other models"). Fetching again replaces the fetched catalog. A successful fetch reports only its result; the permanent footer note already explains that Save writes to this tool's library and leaves Claude's config unchanged.
4. Pick exactly one model in the Models column. Right-click that row (right-click itself selects it) and choose the single action **Test selected model**. The bottom of the workbench no longer has a Test button, and there is no multi-select test.
5. The check dialog opens immediately and shows progress, then the HTTP status, elapsed time, and the **Response body (raw)** exactly as returned by the upstream (wrapped only to the panel width; scroll for long bodies). It is not a friendly rewrite of the response. A transport failure has no HTTP body and shows its diagnostic instead. A valid HTTP 200 message that stopped because it reached the output-token cap (`stop_reason: "max_tokens"`) is still a usable key/model response. The request timeout remains 15 seconds. Close with Esc or Close; Cancel stops a check in progress.

   OpenCode Go's official Messages endpoint requires a stable conversation identifier in `x-opencode-session`; Claude Code sends its own native session identifier when you chat, which is why a provider can work in Claude Code yet fail a bare probe with HTTP 400 `MissingSessionID`. For OpenCode Go's official bases `https://opencode.ai/inference/go` and `https://opencode.ai/inference/go/anthropic` (the base used by the built-in template and existing saved providers), ClaudeSwitch sends that header with a fresh opaque UUID for each standalone probe. The identifier is routing metadata, not a credential: it is generated from OS randomness, is not saved, and is never logged. No routing header is sent to other providers or to the separate OpenCode Zen/Anthropic endpoint.
6. Click "Apply selected model to Claude", then start a new Claude Code session; running sessions are not refreshed. "Undo last switch" restores the fields changed by the last apply.

The GUI uses only the standard Windows title bar and window frame; there is no second in-client toolbar. Content starts directly below the native title bar with consistent margins, and dragging, resizing, snapping, and moving between monitors with different display scaling follow Windows. Language, autostart, and tray-on-start live only in Settings.

The layout keeps the compact density: tighter spacing, smaller control chrome, and fewer repeated helper sentences. Validation, masking, destructive-action, busy and recovery notices remain visible. In Add/Edit Provider the fields span the card width, **Fetch models**, **Deselect all**, and **Edit as text** sit in one row below the model catalog, and the save footer stays at the bottom of the window. Settings keeps a retained baseline of the dimmed page and dialog: hovering its controls or moving through the language list restores and repaints only that control's damaged rectangle instead of rebuilding the whole window. When the window is taller than the form needs, the extra height goes to the structured model catalog; there is no right-hand fetch panel. Rounded rectangles and circular controls are rasterized with analytic coverage on the CPU. Cards, dialogs, panels, and other roomy rounded rectangles use an Apple-style continuous-curvature contour—three cubic Bézier segments per corner, with softly tapered shoulders—while capsules, pills, and tighter controls automatically keep circular geometry, so edges stay smooth at 100%, 125%, 150%, and 200% display scaling.

Motion is restrained and touches only local pixels. A Settings switch travels for 180 ms with the knob and track colour drawn directly into the Canvas; each tick repaints only the small rectangle around that switch, never the whole window. Feedback toasts rise 8 px while fading in for 240 ms, composited only inside their own rectangle over a cached underlay. Once a switch settles, the dimmed page behind the dialog is refreshed once so, for example, keys are masked again right after turning **Mask keys** on. Pointer highlights, selection, menus, page changes and wheel scrolling update immediately: there is no whole-window cross-fade, scroll glide or hover animation. Windows' **Settings → Accessibility → Visual effects → Animation effects** preference is respected; when it is off, switches and toasts appear directly in their final state while real progress, busy spinners and success/error feedback remain.

**Launch at sign-in** is on by default for a new setup. It is applied once when the app first runs with registry access; if Windows already records an enabled or deliberately disabled startup state, that state is kept. Turning it on launches ClaudeSwitch whenever you sign in to Windows. The command written to `Run` has the form `"C:\path\ClaudeSwitch.exe" --autostart`: Windows passes the trailing `--autostart` only when it starts the app from that entry, while double-clicking the exe or launching it by hand from Explorer, a script, or a terminal supplies no such argument. The app uses that marker to tell a sign-in launch from a manual one. Turning autostart off deletes both the startup entry in the current user's registry and its same-named Windows approval record, leaving nothing behind. After moving or updating the app, run the new `ClaudeSwitch.exe` once and it rewrites the registered command to its own path plus the marker. An older entry without the marker is upgraded in place on the first launch of this version without changing whether it is enabled. **Mask keys** is also on by default; it only changes what is shown on screen and in the saved-key fields, never what Copy or the provider store holds.

**Minimize to tray on start** sits immediately below **Launch at sign-in** and is checked by default for new setups and for older `prefs.json` files that predate the option. Its description is “At sign-in, stay in the tray without opening a window”. It only decides what the first frame of a marked sign-in launch looks like: the window stays in the tray, without being shown or flashing even once, only when this process was actually started with the `--autostart` marker, this option is checked, and the registry confirms autostart is enabled. **Manually double-clicking `ClaudeSwitch.exe` passes no marker, so it always opens the main window normally even with autostart and this option both on.** A flagged launch with this option unchecked also shows the window. If you turn off **Launch at sign-in** above (or disable the entry in Task Manager / Windows Settings), this row is greyed out immediately: title, description, and switch fade to neutral warm greys, the description tells you to turn on Launch at sign-in first, and the row accepts no click, hover highlight, or Tab focus. Greying out never erases the stored check; turning autostart back on re-enables the row with your previous choice. The window is kept hidden only after the tray icon was actually created; if icon creation fails, startup falls back to showing it. This switch only controls visibility at startup and never enables or disables the tray itself.

During normal use the tray belongs to the portable app: every GUI launch creates the icon, whether it was manual or at sign-in and whatever the two switches above say, and the icon remains for as long as the GUI process lives — while the window is visible, minimised to the taskbar, or hidden in the background. Left-clicking the tray icon (or starting `ClaudeSwitch.exe` again) reopens a hidden window and brings it to the foreground, or brings back a visible window covered by others or minimised to the taskbar. The icon is never removed by opening the window. Right-click opens the native menu with **Open ClaudeSwitch** (the default item) and **Exit**. Clicking the title-bar ×, pressing Alt+F4, or choosing Close from the taskbar only hides the window in the tray: the process, tray icon, any open Settings page or editor state, and unsaved input stay alive, and the next left-click returns to exactly where you were. **Only Exit in the tray menu really ends the app** (Windows sign-out or shutdown also exits normally and removes the icon), so use the tray menu when you want to quit. The title-bar Minimize button and Win+Down keep their native Windows behaviour and minimise to the taskbar rather than redirecting to the tray. There are no tray balloon notifications and no extra background service or thread just to host the tray. If Explorer restarts, the icon registers itself again; if the shell refuses to create the icon, the window still opens normally, and closing it then exits like an ordinary app instead of leaving an unreachable hidden process.

**Use proxy** is on by default with scheme **HTTP / HTTPS**, address `127.0.0.1`, port `7897`, and blank username and password. Click **SOCKS5** or **HTTP / HTTPS** to choose the protocol; the address accepts a host name or IPv4 address (no `http://` prefix, path, or port inside the address field) and the port is a separate field. Authentication is optional: enter both username and password, or leave both blank. The HTTP / HTTPS choice uses an HTTP proxy — plain `http://` requests are forwarded, and `https://` destinations are reached through a `CONNECT` tunnel, which is what most local mixed port proxies expect. SOCKS5 performs a local handshake and supports RFC 1929 username/password authentication.

Changes are saved immediately. **Test proxy** checks the values currently in the fields before any request: malformed addresses, ports or half-filled credentials produce an inline error without network traffic. A valid test sends an anonymous HTTPS `GET https://api.github.com/zen` through the configured proxy with a 15-second budget and reports **proxy connection successful**, authentication failure, timeout, or unreachable next to the button. Any HTTP response from the destination (including an error status) proves the proxy tunnel works; an HTTP `407` or rejected SOCKS5 authentication is reported as an authentication failure. Editing a field, changing the scheme, or switching the proxy off cancels the test and clears its old result.

While the switch is on, every ClaudeSwitch online action goes through the selected proxy: key checks, model list fetching (and the update check, including its GitHub requests). Local addresses are not exempt. There is no fallback to environment or Windows system proxy settings. While it is off, the proxy card folds up to just its title and switch: the protocol selector, address/port, username/password, Test button and any test result are hidden, and the update row and dialog footer move up with it. The saved values come back unchanged when you switch it on again. ClaudeSwitch then connects directly and ignores those saved fields. These settings belong to ClaudeSwitch only: they do not configure Claude Code, write proxy variables into `settings.json`, or change Claude Code's own network traffic. The password is stored with the rest of the proxy configuration in the protected `proxy.dat`, never in `prefs.json`, and never appears in logs, test results, or error messages.

**Check for updates** runs only when you click it inside Settings. It asks the public GitHub API for this repository's latest release over HTTPS (no API key or provider credentials are sent), compares it with the running version, and reports in place whether an update is available or this is the current version. Offline, timeout, rate-limit, proxy-authentication, invalid-proxy, and invalid-response cases have their own inline messages. It does not download or install anything and does not check in the background.

## Using the CLI

Every command supports `--json` (one JSON object on stdout, for programs); the default is short human-readable output. Keys are never printed.

```bash
# List saved providers (ids come from here)
ClaudeSwitchCli providers --json

# Add: read the key from a file or stdin so it stays out of process arguments
ClaudeSwitchCli add --name Work --base-url https://api.example.com/anthropic --auth bearer \
  --models "claude-opus-5-5,claude-sonnet-5-5" --default-model claude-opus-5-5 \
  --key-file key.txt --json

ClaudeSwitchCli models --provider 1 --json          # fetch model list
ClaudeSwitchCli check --provider 1 --json           # verify the key
ClaudeSwitchCli edit --provider 1 --name Work2 --json
ClaudeSwitchCli remove --provider 1 --json

ClaudeSwitchCli apply --provider 2 --model claude-opus-5-5 --json
ClaudeSwitchCli undo --json

ClaudeSwitchCli export --out providers.json --json  # plaintext, includes keys
ClaudeSwitchCli import --in providers.json --json
```

The key can be supplied with `--key-file <FILE>` (or `-` for stdin), `--key-stdin`, or piped stdin; `--key <KEY>` also exists but lands in shell history and `ps`.

Exit codes: 0 success; 2 usage or input error; 3 busy, retryable; 4 blocked (for example the export target exists); 5 execution failed. Full error codes and JSON shapes: [docs/cli.md](docs/cli.md).

## Files and registry it reads and writes

| Location | What |
|---|---|
| `%USERPROFILE%\.claude\settings.json` (Linux: `$HOME/.claude/settings.json`) | Only whitelisted fields (base URL, key, models); the content is validated before writing |
| `%USERPROFILE%\.claude.json` (or `$CLAUDE_CONFIG_DIR/.claude.json`) | Adds the last 20 characters of the applied key to `customApiKeyResponses.approved` so Claude Code stops asking to trust it |
| `%LOCALAPPDATA%\ClaudeSwitch\` | ClaudeSwitch's own data: provider store `state.dat`, log, lock file, non-secret GUI preferences in `prefs.json` (language, on-screen mask preference, a one-time autostart-default marker, and the `minimize_to_tray` preference for hiding a sign-in launch — it neither controls whether the daily tray exists nor stores the live autostart switch state), and proxy preferences in `proxy.dat` (created with the local default on first GUI launch) |
| Linux: `$XDG_DATA_HOME/claude-switch/` (default `~/.local/share/claude-switch/`) | Same as above |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | Only when autostart is on: value `ClaudeSwitch` (`REG_SZ`, the quoted absolute path of the current exe followed by a space and the sign-in launch marker `--autostart`) |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | Enabled/disabled state recorded by Windows; the same-named value for ClaudeSwitch is deleted on enable and disable, so it is absent when on normally and nothing remains when off |

Provider store: on Windows `state.dat` is encrypted with DPAPI for the current user. Proxy preferences follow the same boundary: on Windows the whole `proxy.dat` payload, including any username and password, is encrypted with CurrentUser DPAPI (separate entropy from the provider store) and written by atomic replacement. Linux has no DPAPI, so `state.dat`, `proxy.dat` and exported files are plaintext with mode 0600. `proxy.dat` is never included in exports. The GUI creates it with the defaults on first launch; `ClaudeSwitchCli models` and `check` honor a saved `proxy.dat` read-only. If that file does not exist (for example a standalone CLI install that never ran the GUI), the CLI keeps its legacy behavior — WinHTTP system proxy on Windows, environment proxy on other platforms. A corrupt or unreadable `proxy.dat` makes those CLI actions fail with `STATE_ERROR` instead of connecting directly.

## Safety

- Before writing, running Claude Code sessions are checked; writing only proceeds when all are idle. Unknown state is treated as busy
- The GUI and the CLI share one lock; two processes never write the store concurrently
- Undo restores only the fields changed by the last apply
- Provider credentials and model-list requests go only to the provider you configured. The only other network requests are the opt-in **Check for updates** click, which sends an anonymous HTTPS GET to GitHub's public releases API for this repository, and **Test proxy**, which sends an anonymous HTTPS GET to `api.github.com/zen` through the proxy you entered. Both require your click. When **Use proxy** is on, all of these requests go only through that explicit proxy; when off, ClaudeSwitch bypasses system and environment proxies and connects directly
- Proxy credentials are optional and go only to the proxy you configured: SOCKS5 username/password during the SOCKS handshake, or HTTP Basic credentials on the proxy request/CONNECT. They are never sent to a provider or to GitHub, never enter `raw_http`, logs, test status text, exported provider files or `prefs.json`; `Debug` output redacts the password. Saved proxy preferences are protected like the provider store
- Raw upstream response bodies from a connection test stay in GUI memory for the result dialog and are never written to logs, the provider store, CLI stdout/stderr, or error messages. The dialog displays at most the first 64 KiB; the underlying network read remains bounded to 1 MiB
- The OpenCode Go session header is added only for the official HTTPS Go Messages endpoints (`/inference/go/v1/messages` and `/inference/go/anthropic/v1/messages`). It is a random per-probe routing ID, never an authentication secret or persistent user identifier; authentication still uses only the provider key you configured
- **Mask keys** affects display and the saved-key field only. Explicit Copy actions always copy the complete value even while it is masked

## Build and test

```bash
cargo test --locked
```

The Windows target needs the MSVC toolchain. Tests do not touch the network, the real Claude configuration, or the real startup entry (autostart tests use an isolated temporary `HKCU\Software\ClaudeSwitchAutostartTest-*` key and delete it when done; the Settings UI, startup rule, callback classification, and close semantics are verified with synthetic preferences, injected registry snapshots, pure functions, and offscreen rendering; `cargo test` itself does not create a real tray icon). Real tray clicks, close-to-tray, and tray-menu Exit are exercised against the final release with isolated data directories; see appendix K of `docs/ui-design-spec.md`.

## Known limitations

- No support for multiple Claude profiles, or for a `settings.json` under a custom `CLAUDE_CONFIG_DIR`
- Applying does not restart running Claude Code sessions
- Model list fetching only understands `GET {base URL}/v1/models` (Anthropic-style `data[].id`) or an explicitly configured OpenAI-compatible models URL
- Catalog grouping is a conservative presentation heuristic: explicit `namespace/model` IDs use the namespace, well-known model families are grouped by name, and everything else goes under "Other models". The saved model list is still the exact IDs; use **Edit as text** whenever you want to see or change it without grouping
- The raw response viewer shows the first 64 KiB; an upstream body over 1 MiB is cut off and flagged. Non-200 responses still keep their real HTTP status and raw body instead of being turned into a summarized success or failure
- The update checker only reports GitHub's latest published release; it does not download, install, or run an update itself
- Proxy support covers SOCKS5 and HTTP proxies (HTTPS via `CONNECT`) with optional username/password. Proxy address fields accept host names, IPv4 addresses, and `localhost`; IPv6 literals and TLS-to-the-proxy (`https://` as the proxy connection itself) are not supported. Only username/password authentication is available; SOCKS5 GSSAPI and HTTP Negotiate/NTLM are not
- The proxy applies to ClaudeSwitch's own requests only. It does not replace a system proxy for other apps, and Claude Code sessions keep using their own environment and proxy configuration
- OpenCode Go compatibility is scoped to the official HTTPS Go Messages endpoints under `https://opencode.ai/inference/go` and `https://opencode.ai/inference/go/anthropic`. A proxy, mirror, or custom path that also rejects requests without `x-opencode-session` is not detected automatically, and model-list requests do not claim to be chat sessions
- Session detection only recognizes `claude` processes and `node`/`bun` processes whose command line contains `@anthropic-ai/claude-code`; other launch methods are not detected, exit those sessions yourself
- No GUI and no autostart on Linux
- Autostart applies only to the current Windows user's sign-in; it is not a system service, and Windows may delay `Run` entries at its own discretion
- **Minimize to tray on start** only governs whether a launch carrying the sign-in marker begins hidden; a manual double-click always shows the window, and the option is greyed out while autostart is off. The daily tray itself is independent of this option and persists for the whole GUI process. There are no tray balloon notifications, provider switching in the tray, or separate tray-resident setting; the title-bar Minimize button keeps Windows' native minimise-to-taskbar behaviour, and only closing the window sends it to the tray
- Windows 11 may place the tray icon in the taskbar tray overflow (^); set it to always show under **Settings → Personalization → Taskbar → Other system tray icons**. Clicking it inside the expanded overflow works the same way
- The registered path is repaired only when a new or moved copy is launched; if you move the app and never start the new copy, the `Run` value still points to the old location. An old entry without `--autostart` is upgraded on the first launch of this version, whether manual or at sign-in
- A `Run` command is limited to 260 UTF-16 characters including the quotes, path, and the 12-character ` --autostart` suffix; starting autostart from a longer path fails with an error message

## License

[MIT](LICENSE)

[简体中文说明](README.zh-CN.md)
