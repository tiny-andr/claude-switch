![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

Switch the model provider for Claude Code. Save multiple Anthropic-compatible endpoints (Base URL, API key, model list) and apply the selected one to Claude Code with one click.

Two entry points: a native Windows GUI, and a console CLI for Windows and Linux that is built for scripts and agents.

## Features

- Manage providers: name, base URL, auth mode (`bearer` / `api_key`), key, models, default model and an optional separate models URL
- Fetch a provider's model list online and browse it as a searchable, collapsible checklist, with **Deselect all** and a lossless multiline text fallback
- Check one model at a time with a minimal request and inspect the upstream HTTP status and raw response body in a modal; probes to the official OpenCode Go endpoint include the session routing header it requires
- A Settings dialog for interface language, launch at sign-in, masking saved keys on screen, and a manual GitHub release check
- **Tools** (Windows): install Claude Code's official native build for the current user when it is missing, or inspect an existing installation's version, real executable path, PATH availability, and whether the official `latest` channel has a newer release. Both the GUI and CLI share this backend. A second tool, **Claude Config Injector**, applies a closed set of four reversible presets to `settings.json`; a dedicated read-only window shows the complete raw file with **Copy all** and close only
- Apply: write the base URL, key and model into Claude Code's `settings.json`, and register the key as trusted in Claude Code's own config so it does not ask again
- Undo the last apply
- Export / import all providers as plaintext JSON
- Before writing, check for running Claude Code sessions; refuse when busy or when the state is unknown
- Autostart for the current user, on by default for a new setup and controlled from Settings, with no administrator rights required

## Platforms

| | GUI | CLI |
|---|---|---|
| Windows 10/11 x64 | yes | yes |
| Linux x86_64 | no | yes |

Provider switching expects Claude Code (`claude`). On Windows, **Tools** can install it if it is missing.

## Install

Windows portable build: download `ClaudeSwitch-v*-win-x64.zip` from Releases, extract and run `ClaudeSwitch.exe`. No installer, no background service, and no separate Visual C++ Redistributable is needed: both Windows executables link the C runtime statically (`.cargo/config.toml`).

Build from source (Rust 1.85+, edition 2024):

```bash
cargo build --release --locked
```

On Windows this produces `target/release/ClaudeSwitch.exe` and `ClaudeSwitchCli.exe`; on Linux only `ClaudeSwitchCli`.

## Using the GUI

1. The hero shows the config currently active on disk: primary model, base URL, and the Auth Key value only (no `ANTHROPIC_AUTH_TOKEN =` / `ANTHROPIC_API_KEY =` prefix). With "Mask keys" on, the key is masked; turn it off in Settings to see the full value. Each of the base URL and Auth Key rows has its own Copy button fixed on the right. Long values are ellipsized in the flexible value column and never push Copy out; Copy always puts the complete underlying value on the clipboard. Confirmation is inline: the button turns green with a check and “Copied” for 1.5 seconds, with no additional success toast.
2. Click **Settings** immediately to the right of **Providers & Models** (same capsule style as **Add provider**). It contains the language dropdown, **Launch at sign-in**, **Mask keys**, and **Check for updates** with its result shown directly to the right of the button. Close it with Done, the ×, or Esc.
3. Click **Tools** immediately to the right of **Settings** (the same Soft capsule). Its first registered tool is **Claude Code Installer**. Opening it only reads local status first; an update check runs only when a healthy installed version is found. The first matching installation on PATH is reported (an npm launcher is resolved to its bundled `claude.exe`, not shown as the shell shim); a healthy native install in `%USERPROFILE%\.local\bin` is still found when PATH is missing that directory. When Claude Code is not installed, **Install Claude Code** runs Anthropic's official native installer for the current Windows user on the default `latest` channel only. It needs no Node.js, npm, Git, or administrator rights. Download progress may show no output; keep the window open, because installation cannot be cancelled or dismissed once started. On completion ClaudeSwitch runs the installed `claude.exe --version`, reports the verified version and binary path, and adds `%USERPROFILE%\.local\bin` to the current user's PATH only if it is missing. Open a new terminal and run `claude` yourself to log in; ClaudeSwitch does not log in or store Claude credentials.
4. If a healthy Claude Code already exists, **Tools never runs the installer, updates, overwrites, migrates, or removes it**. The panel shows its installed version, source (official native / npm / other), the actual binary path with **Copy path**, and whether the official `latest` channel has a newer release. **Update available** is a notification only; use **Recheck** to query again. If the check is offline, times out, or gets an invalid response, the result is explicitly **Unable to check for updates**, never "up to date". A running native install without its bin directory on user PATH gets a warning and an **Add to PATH** action; this only appends the user PATH entry. An unusable official native install offers **Repair installation** (an explicit rerun of Anthropic's installer); an unusable npm/other install is only reported and left untouched. Close with Done, ×, or Esc once no installation or repair is in flight.
5. Choose **Claude Config Injector** in the left-hand tool rail. It offers only four closed presets, with no free-form input: `env.CLAUDE_CODE_AUTO_COMPACT_WINDOW` (`200K`, `400K`, `600K`, `800K`, `1M`, written as the digit strings `"200000"`, `"400000"`, `"600000"`, `"800000"`, `"1000000"`); `env.CLAUDE_CODE_DISABLE_ARTIFACT` (disable → `"1"` only); `permissions.defaultMode` (`"default"`, `"acceptEdits"`, `"plan"`, `"auto"`, `"dontAsk"`, or the explicitly confirmed `"bypassPermissions"`, shown with its raw mapping as `"bypassPermissions" · Full access (high risk)`); and `env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` (disable → `"1"` only). Every row shows its exact JSON location and live on-disk status, and every dropdown label includes the exact raw string that will be written. A fresh or unmanaged field starts at **Do not inject**: the injector never picks `bypassPermissions`, or even an explicit permission mode, on your behalf. `"default"` is the standard confirmation mode; choosing it or `"bypassPermissions"` is always your explicit action. The two disable flags deliberately have no `true`/`false` or `"0"` option because any non-empty value still disables those features; only leaving the key unset restores normal behaviour. Auto-compact values are compaction thresholds in tokens, not an increase to the model's context window. These are user-level settings: project/local/managed settings, CLI flags, or gateway limits can take precedence, so start a new Claude Code session after applying.
6. **Apply changes** and **Restore all** belong to the injector card, directly beneath its four fields; they do not act on the installer or any other tool. Apply is enabled whenever your explicit staged choices are actionable, even for a single field—including choosing the value that is already on disk for a field this tool does not yet manage. That is an explicit adoption: when the value is equal, the injector only records ownership and does not rewrite `settings.json`. **Original / pre-injection value** means the value present in `settings.json` immediately before the injector first takes ownership of that field, including any value you changed by hand. If the key was absent, the injector remembers its absence. It is not Claude's factory or built-in default. Later preset changes keep this first snapshot. Applying replaces a different existing value only after takeover confirmation; adopting or writing `bypassPermissions`—even when it already equals the disk value—requires the separate high-risk confirmation that it skips most permission prompts and safety checks. Pick **Restore pre-injection value** for one field, or **Restore all** for every managed field, to put back the remembered value or absence (pruning a container only when the injector created it and it is still empty). Restoring an adopted value that never changed only releases ownership. Before any update or restore with file edits the live value is compared with the last value this tool wrote; an external edit blocks the whole transaction instead of overwriting it. Byte-writing changes pass the running-session guard twice, a pending-write log and atomic replacement; metadata-only adoption/release records ownership after the idle-session check without touching the file. If the guard blocks because a Claude Code session is busy or its state cannot be confirmed, the injector card and the main status line explain it in the selected UI language rather than showing raw Chinese diagnostics in English. Only the selected fields are edited byte-wise; every other setting stays untouched. Status lines use the same friendly label plus exact raw string for recognized presets, and hovering a status line shows its full explanation in a tooltip when the normal row lane would shorten it. **View settings.json** opens a dedicated read-only preview above Tools. The complete raw UTF-8 text is displayed in a real native read-only editor inside the painted frame, so drag-selection, Ctrl+A, Ctrl+C for the selected text, a caret, keyboard navigation and wheel scrolling use Windows' own fast text control. The selection highlight is real text, not an image; Ctrl+C copies only what you selected. The painted buttons remain **Copy all** and ×, and Esc also closes. The preview is intentionally unmasked and may reveal API keys or tokens, but it cannot be edited, saved, or handed to an external editor. **Copy all** copies the complete original text byte-for-byte, including its original line endings. For display only, lone CR/LF line ends are normalised to Windows CRLF so every line renders, and an embedded NUL is shown as `␀` so it cannot truncate the view; selected-text copy uses that displayed text. Closing clears and hides the native control before releasing the in-memory raw copy and returning to the injector; the content is never logged or persisted.

7. Under "Providers & Models" add or edit a provider: base URL, auth mode, key, then fetch the model list or type model IDs, and save. Saving only writes ClaudeSwitch's own store, never Claude's config. After a successful fetch, the full-width model area becomes a structured catalog below its search field: group headers collapse and expand, each model has a checkbox, and the list scrolls vertically with the mouse wheel or Page Up/Down/Home/End. Changing a checkbox updates the canonical model list. **Deselect all** sits between **Fetch models** and **Edit as text**: it clears every checked model, including filtered-out or manually added checked entries, while keeping all fetched rows available to re-check. With zero selected it stays in place, disabled. **Edit as text** switches to the lossless multiline editor; edits there are parsed back into checked rows, and IDs not in the fetched list are preserved as checked rows (IDs with no recognized family appear under "Other models"). Fetching again replaces the fetched catalog. A successful fetch reports only its result; the permanent footer note already explains that Save writes to this tool's library and leaves Claude's config unchanged.
8. Pick exactly one model in the Models column. Right-click that row (right-click itself selects it) and choose the single action **Test selected model**. The bottom of the workbench no longer has a Test button, and there is no multi-select test.
9. The check dialog opens immediately and shows progress, then the HTTP status, elapsed time, and the **Response body (raw)** exactly as returned by the upstream (wrapped only to the panel width; scroll for long bodies). It is not a friendly rewrite of the response. A transport failure has no HTTP body and shows its diagnostic instead. A valid HTTP 200 message that stopped because it reached the output-token cap (`stop_reason: "max_tokens"`) is still a usable key/model response. The request timeout remains 15 seconds. Close with Esc or Close; Cancel stops a check in progress.

   OpenCode Go's official Messages endpoint requires a stable conversation identifier in `x-opencode-session`; Claude Code sends its own native session identifier when you chat, which is why a provider can work in Claude Code yet fail a bare probe with HTTP 400 `MissingSessionID`. For OpenCode Go's official bases `https://opencode.ai/inference/go` and `https://opencode.ai/inference/go/anthropic` (the base used by the built-in template and existing saved providers), ClaudeSwitch sends that header with a fresh opaque UUID for each standalone probe. The identifier is routing metadata, not a credential: it is generated from OS randomness, is not saved, and is never logged. No routing header is sent to other providers or to the separate OpenCode Zen/Anthropic endpoint.
10. Click "Apply selected model to Claude", then start a new Claude Code session; running sessions are not refreshed. "Undo last switch" restores the fields changed by the last apply.

The GUI uses only the standard Windows title bar and window frame; there is no second in-client toolbar. Content starts directly below the native title bar with consistent margins, and dragging, resizing, snapping, and moving between monitors with different display scaling follow Windows. Language and autostart live only in Settings.

The layout keeps the compact density: tighter spacing, smaller control chrome, and fewer repeated helper sentences. Validation, masking, destructive-action, busy and recovery notices remain visible. In Add/Edit Provider the fields span the card width, **Fetch models**, **Deselect all**, and **Edit as text** sit in one row below the model catalog, and the save footer stays at the bottom of the window. Tools opens as a 960×620 logical-pixel workspace (at the supported minimum window) so scanning, installing and injected states do not make the dialog jump. Two real tools are registered: compact state cards in a 240-pixel left rail select between **Claude Code Installer** and **Claude Config Injector**, and the selected tool fills the right-hand workspace. In the installer, version and source share one row and the binary path wraps after folder separators so package names stay intact. In the injector, four labelled preset rows show exact JSON paths and disk status; its closed dropdown lists float within the workspace card so they never cover the action footer. The single-tool full-width layout remains available only to direct synthetic `ToolsVm` fixtures that carry no injector. Settings and Tools each keep a retained baseline of the dimmed page and dialog: hovering controls or moving through the language list restores and repaints only that control's damaged rectangle instead of rebuilding the whole window. While a busy Tools scan, install, or update check animates its spinner, the dimmed main page stays cached and only the overlay is repainted. Closing Tools releases its two extra full-frame caches. When the window is taller than the form needs, the extra height goes to the structured model catalog; there is no right-hand fetch panel. Rounded rectangles and circular controls are rasterized with analytic coverage on the CPU. Cards, dialogs, panels, and other roomy rounded rectangles use an Apple-style continuous-curvature contour—three cubic Bézier segments per corner, with softly tapered shoulders—while capsules, pills, and tighter controls automatically keep circular geometry, so edges stay smooth at 100%, 125%, 150%, and 200% display scaling.

Motion is restrained and touches only local pixels. A Settings switch travels for 180 ms with the knob and track colour drawn directly into the Canvas; each tick repaints only the small rectangle around that switch, never the whole window. Feedback toasts rise 8 px while fading in for 240 ms, composited only inside their own rectangle over a cached underlay. Once a switch settles, the dimmed page behind the dialog is refreshed once so, for example, keys are masked again right after turning **Mask keys** on. Pointer highlights, selection, menus, page changes and wheel scrolling update immediately: there is no whole-window cross-fade, scroll glide or hover animation. Windows' **Settings → Accessibility → Visual effects → Animation effects** preference is respected; when it is off, switches and toasts appear directly in their final state while real progress, busy spinners and success/error feedback remain.

**Launch at sign-in** is on by default for a new setup. It is applied once when the app first runs with registry access; if Windows already records an enabled or deliberately disabled startup state, that state is kept. Turning it on launches ClaudeSwitch whenever you sign in to Windows. Turning it off deletes both the startup entry in the current user's registry and its same-named Windows approval record, leaving nothing behind. After moving or updating the app, run the new `ClaudeSwitch.exe` once and it rewrites the registered path to itself. **Mask keys** is also on by default; it only changes what is shown on screen and in the saved-key fields, never what Copy or the provider store holds.

**Check for updates** runs only when you click it inside Settings. It asks the public GitHub API for this repository's latest release over HTTPS (no API key or provider credentials are sent), compares it with the running version, and reports in place whether an update is available or this is the current version. Offline, timeout, rate-limit, and invalid-response cases have their own inline messages. It does not download or install anything and does not check in the background.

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

# Windows: same Tools backend as the GUI (status only hints; install is a no-op if already installed)
ClaudeSwitchCli tools status claude-code --json
ClaudeSwitchCli tools install claude-code --json
```

The key can be supplied with `--key-file <FILE>` (or `-` for stdin), `--key-stdin`, or piped stdin; `--key <KEY>` also exists but lands in shell history and `ps`.

Exit codes: 0 success; 2 usage or input error; 3 busy, retryable; 4 blocked (for example the export target exists); 5 execution failed. Full error codes and JSON shapes: [docs/cli.md](docs/cli.md).

## Files and registry it reads and writes

| Location | What |
|---|---|
| `%USERPROFILE%\.claude\settings.json` (Linux: `$HOME/.claude/settings.json`) | Only whitelisted fields (base URL, key, models); the content is validated before writing |
| `%USERPROFILE%\.claude.json` (or `$CLAUDE_CONFIG_DIR/.claude.json`) | Adds the last 20 characters of the applied key to `customApiKeyResponses.approved` so Claude Code stops asking to trust it |
| `%LOCALAPPDATA%\ClaudeSwitch\` | ClaudeSwitch's own data: encrypted provider store `state.dat` (also holding injector ownership/original-value metadata), log, lock file, and non-secret GUI preferences in `prefs.json` (language, on-screen mask preference, and a one-time autostart-default marker — not the live autostart switch state) |
| Linux: `$XDG_DATA_HOME/claude-switch/` (default `~/.local/share/claude-switch/`) | Same as above |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | Only when autostart is on: value `ClaudeSwitch` (`REG_SZ`, the quoted path of the current exe) |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | Enabled/disabled state recorded by Windows; the same-named value for ClaudeSwitch is deleted on enable and disable, so it is absent when on normally and nothing remains when off |
| `%USERPROFILE%\.local\bin\claude.exe`, `%USERPROFILE%\.local\share\claude\` | Only when you explicitly run **Install Claude Code** / `tools install` on a machine without a healthy install: Anthropic's official installer downloads and manages these Claude Code files. ClaudeSwitch itself only runs the verified binary with `--version` during detection; it does not create credentials or run login/update |
| Registry `HKCU\Environment\Path` | Only when an installed official native binary is missing from the current user's PATH: appends `%USERPROFILE%\.local\bin` if absent, preserves the existing value kind (`REG_EXPAND_SZ` variables stay intact) and never touches the system PATH |

Provider store: on Windows `state.dat` is encrypted with DPAPI for the current user; injector ownership records share that encrypted vault and never live in `settings.json`. Linux has no DPAPI, so `state.dat` and exported files are plaintext JSON with mode 0600 (the GUI injector is Windows-only).

## Safety

- Before writing, running Claude Code sessions are checked; writing only proceeds when all are idle. Unknown state is treated as busy
- The GUI and the CLI share one lock; two processes never write the store concurrently
- Undo restores only the fields changed by the last apply
- Provider credentials and model-list requests go only to the provider you configured. Separate opt-in checks are: **Settings → Check for updates** (anonymous HTTPS GET to GitHub's public releases API for ClaudeSwitch), **Tools** when a healthy Claude Code version exists (anonymous HTTPS GET to Anthropic's fixed `https://downloads.claude.ai/claude-code-releases/latest` metadata endpoint, no provider key or Claude login), and **Install Claude Code** / `tools install` when no healthy install exists (Anthropic's official `https://claude.ai/install.ps1`, which downloads and verifies the native build). None of these sends provider credentials or runs in the background on a timer; detection alone with no healthy install performs no update request
- Tools never requests or stores Claude credentials, never launches an interactive Claude session, and never applies an update to an existing healthy installation. Update availability is a hint only. The official native build may auto-update itself independently under Claude Code's own behavior
- The injector writes only the four reviewed user-settings fields above, never arbitrary input. It refuses to overwrite non-string values, requires explicit confirmation for takeover and for `bypassPermissions`, and refuses any update or restore when a managed field was changed externally. Its ownership metadata (including remembered original values) lives only in the encrypted vault, never in Claude's settings or logs. It never touches `permissions.allow`/`deny` or any other key
- The read-only settings window is opened only by an explicit click. Its raw text, which may contain credentials, stays in GUI memory until the window closes and is never written to logs, the vault, CLI output, or error messages. **Copy all** is the only clipboard action and intentionally copies the unmasked raw file; screenshots or a clipboard share can reveal those secrets
- Raw upstream response bodies from a connection test stay in GUI memory for the result dialog and are never written to logs, the provider store, CLI stdout/stderr, or error messages. The dialog displays at most the first 64 KiB; the underlying network read remains bounded to 1 MiB
- The OpenCode Go session header is added only for the official HTTPS Go Messages endpoints (`/inference/go/v1/messages` and `/inference/go/anthropic/v1/messages`). It is a random per-probe routing ID, never an authentication secret or persistent user identifier; authentication still uses only the provider key you configured
- **Mask keys** affects display and the saved-key field only. Explicit Copy actions always copy the complete value even while it is masked

## Build and test

```bash
cargo test --locked
```

The Windows target needs the MSVC toolchain; `.cargo/config.toml` statically links the C runtime so release executables run on a clean Windows install without the Visual C++ Redistributable. Automated tests do not touch the network, the real Claude configuration, the real Claude installation, or the real startup entry: Tools tests inject fake installations/probes and a loopback HTTP server (autostart tests use an isolated temporary `HKCU\Software\ClaudeSwitchAutostartTest-*` key and delete it when done). Real native installation was accepted separately on a clean Windows 11 VM.

## Known limitations

- No support for multiple Claude profiles, or for a `settings.json` under a custom `CLAUDE_CONFIG_DIR`
- Applying does not restart running Claude Code sessions
- Model list fetching only understands `GET {base URL}/v1/models` (Anthropic-style `data[].id`) or an explicitly configured OpenAI-compatible models URL
- Catalog grouping is a conservative presentation heuristic: explicit `namespace/model` IDs use the namespace, well-known model families are grouped by name, and everything else goes under "Other models". The saved model list is still the exact IDs; use **Edit as text** whenever you want to see or change it without grouping
- The raw response viewer shows the first 64 KiB; an upstream body over 1 MiB is cut off and flagged. Non-200 responses still keep their real HTTP status and raw body instead of being turned into a summarized success or failure
- The update checker only reports GitHub's latest published release; it does not download, install, or run an update itself
- Tools installation/status is Windows-only (Windows 10 1809+ / Windows 11, x64 or ARM64 as supported by Anthropic's installer; this build ships x64). Other platforms report unsupported; Linux CLI `tools install` returns `UNSUPPORTED_PLATFORM`
- Tools installs only Anthropic's per-user native build on the default `latest` channel and has no channel selector, mirror, version pin, uninstall, or update command. It does not log in, and it does not migrate or replace a healthy npm/other installation. Already-open terminals/processes may need reopening to see a newly added PATH entry. The update badge compares the installed version with the official `latest` metadata only; a beta/newer-than-latest local build is reported as up to date, and a failed/offline check is reported as unknown rather than guessed
- OpenCode Go compatibility is scoped to the official HTTPS Go Messages endpoints under `https://opencode.ai/inference/go` and `https://opencode.ai/inference/go/anthropic`. A proxy, mirror, or custom path that also rejects requests without `x-opencode-session` is not detected automatically, and model-list requests do not claim to be chat sessions
- Session detection only recognizes `claude` processes and `node`/`bun` processes whose command line contains `@anthropic-ai/claude-code`; other launch methods are not detected, exit those sessions yourself
- No GUI and no autostart on Linux
- Autostart applies only to the current Windows user's sign-in; it is not a system service, and Windows may delay `Run` entries at its own discretion
- The registered path is repaired only when a new or moved copy is launched; if you move the app and never start the new copy, the `Run` value still points to the old location
- A `Run` command is limited to 260 UTF-16 characters including quotes; starting autostart from a longer path fails with an error message

## License

[MIT](LICENSE)

[简体中文说明](README.zh-CN.md)
