![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

Switch the model provider for Claude Code. Save multiple Anthropic-compatible endpoints (Base URL, API key, model list) and apply the selected one to Claude Code with one click.

Two entry points: a native Windows GUI, and a console CLI for Windows and Linux that is built for scripts and agents.

## Features

- Manage providers: name, base URL, auth mode (`bearer` / `api_key`), key, models, default model and an optional separate models URL
- Fetch a provider's model list online and check a key with one minimal request
- Apply: write the base URL, key and model into Claude Code's `settings.json`, and register the key as trusted in Claude Code's own config so it does not ask again
- Undo the last apply
- Export / import all providers as plaintext JSON
- Before writing, check for running Claude Code sessions; refuse when busy or when the state is unknown
- Optional autostart: start with Windows for the current user; toggle it in the title bar, left of the language selector, with no administrator rights required

## Platforms

| | GUI | CLI |
|---|---|---|
| Windows 10/11 x64 | yes | yes |
| Linux x86_64 | no | yes |

Requires Claude Code (`claude`) to be installed.

## Install

Windows portable build: download `ClaudeSwitch-v*-win-x64.zip` from Releases, extract and run `ClaudeSwitch.exe`. No installer, no background service.

Build from source (Rust 1.85+, edition 2024):

```bash
cargo build --release --locked
```

On Windows this produces `target/release/ClaudeSwitch.exe` and `ClaudeSwitchCli.exe`; on Linux only `ClaudeSwitchCli`.

## Using the GUI

1. The hero shows the config currently active on disk (base URL, masked key, primary model)
2. Under "Providers & Models" add a provider: base URL, auth mode, key, then fetch the model list or type model IDs, and save. Saving only writes ClaudeSwitch's own store, never Claude's config
3. Pick a model, click "Test selected key" to confirm it works
4. Click "Apply selected model to Claude"
5. Start a new Claude Code session; running sessions are not refreshed
6. "Undo last switch" restores the fields changed by the last apply

The GUI uses the standard Windows title bar and window frame, so dragging, resizing, snapping, and moving between monitors with different display scaling follow Windows. The language selector sits at the right of the app's own top toolbar just below the title bar, and the Home screen's language and autostart controls are laid out from the right edge of that toolbar.

The default layout uses a compact density: tighter spacing, smaller control chrome, and fewer repeated helper sentences, so more providers and models fit on screen without scrolling. Validation, masking, destructive-action, busy and recovery notices remain visible. Copying an existing key is confirmed by the button changing to “Copied” for 1.5 seconds; it does not also show a success toast. In Add/Edit Provider, the save footer stays at the bottom of the window; when the window is taller than the form needs, the extra space goes to the model list and its fetch panel instead of leaving a blank area under the footer.

To the left of the language selector is the autostart switch: a knob on the right with an accent-tinted capsule means on; a knob on the left on the neutral warm capsule means off. Turning it on launches ClaudeSwitch whenever you sign in to Windows. Turning it off deletes both the startup entry in the current user's registry and its same-named Windows approval record, leaving nothing behind. After moving or updating the app, run the new `ClaudeSwitch.exe` once and it rewrites the registered path to itself.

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
| `%LOCALAPPDATA%\ClaudeSwitch\` | ClaudeSwitch's own data: provider store `state.dat`, log, lock file, GUI preferences (`prefs.json`) |
| Linux: `$XDG_DATA_HOME/claude-switch/` (default `~/.local/share/claude-switch/`) | Same as above |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | Only when autostart is on: value `ClaudeSwitch` (`REG_SZ`, the quoted path of the current exe) |
| Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | Enabled/disabled state recorded by Windows; the same-named value for ClaudeSwitch is deleted on enable and disable, so it is absent when on normally and nothing remains when off |

Provider store: on Windows `state.dat` is encrypted with DPAPI for the current user. Linux has no DPAPI, so `state.dat` and exported files are plaintext JSON with mode 0600.

## Safety

- Before writing, running Claude Code sessions are checked; writing only proceeds when all are idle. Unknown state is treated as busy
- The GUI and the CLI share one lock; two processes never write the store concurrently
- Undo restores only the fields changed by the last apply

## Build and test

```bash
cargo test --locked
```

The Windows target needs the MSVC toolchain. Tests do not touch the network, the real Claude configuration, or the real startup entry (autostart tests use an isolated temporary `HKCU\Software\ClaudeSwitchAutostartTest-*` key and delete it when done).

## Known limitations

- No support for multiple Claude profiles, or for a `settings.json` under a custom `CLAUDE_CONFIG_DIR`
- Applying does not restart running Claude Code sessions
- Model list fetching only understands `GET {base URL}/v1/models` (Anthropic-style `data[].id`) or an explicitly configured OpenAI-compatible models URL
- Session detection only recognizes `claude` processes and `node`/`bun` processes whose command line contains `@anthropic-ai/claude-code`; other launch methods are not detected, exit those sessions yourself
- No GUI and no autostart on Linux
- Autostart applies only to the current Windows user's sign-in; it is not a system service, and Windows may delay `Run` entries at its own discretion
- The registered path is repaired only when a new or moved copy is launched; if you move the app and never start the new copy, the `Run` value still points to the old location
- A `Run` command is limited to 260 UTF-16 characters including quotes; starting autostart from a longer path fails with an error message

## License

[MIT](LICENSE)

[简体中文说明](README.zh-CN.md)
