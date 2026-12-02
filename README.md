# Switchboard

**Website and downloads: https://mgblackwater.github.io/switchboard/**

Switchboard is a small Mac and Windows app that gives each Claude account its own space on one computer. It is for two kinds of people:

- **You have two or more Claude accounts** (for example work and personal, or one per client) and want to use them side by side without them mixing.
- **You have one account** but want Claude Code to run in a clean dev container that is kept apart from the rest of your computer.

You create one **profile** per account. Each profile keeps its own logins, and you can open three things for it:

- **Claude Desktop**, as its own window signed in to that account
- **a terminal**, where `claude` (Claude Code) runs as that account
- **a dev container**, where Claude Code runs inside Docker with that account's login stored in its own volume

The app sits in the menu bar (Mac) or system tray (Windows), so opening "the work one" is two clicks.

> Switchboard is an independent project. It is not made, endorsed or supported by Anthropic. Claude is a trademark of Anthropic.

## Install

Download the installer for your computer from the [Releases](../../releases) page:

| Your computer | File to download |
|---|---|
| Mac with Apple Silicon (M1 or newer) | ends in `aarch64.dmg` |
| Mac with Intel | ends in `x64.dmg` |
| Windows 10 or 11 | ends in `x64-setup.exe` |

The installers are not code-signed, so your computer will warn you the first time.

- **Mac:** open the app once, then go to System Settings > Privacy & Security, scroll down, and choose **Open Anyway**.
- **Windows:** in the "Windows protected your PC" box, choose **More info**, then **Run anyway**.

This is an early preview. Please open an issue for anything that breaks.

## Why this exists

Claude Desktop holds one login at a time. Claude Code keeps its login in one folder. With more than one account you end up signing out and back in, or you paste something into the wrong account by accident. And if you want Claude Code boxed in, you have to write the container setup yourself. The pieces to solve this already exist, but each one is a different trick you have to remember. Switchboard puts the tricks behind one screen.

## How it keeps accounts apart

| What you open | How it is separated | Where the login lives |
|---|---|---|
| Claude Desktop | Started with `--user-data-dir=<folder>`, which gives an independent instance | The profile's `desktop` folder |
| Terminal / Claude Code | `CLAUDE_CONFIG_DIR=<folder>` is set for that window | The profile's `code` folder |
| Dev container | `SWITCHBOARD_PROFILE=<id>` goes into the name of the credentials volume | Docker volume `claude-code-config-<id>-<container id>`, one per project and profile |

A profile can also be marked as "the logins already on this computer". That one uses the normal Claude Desktop and `~/.claude`, so you do not have to sign in again for the account you already use. Only one profile can do this, and Switchboard refuses to let two profiles share a folder.

Profile folders are stored under:

- Mac: `~/Library/Application Support/Switchboard/profiles/<id>/`
- Windows: `%APPDATA%\Switchboard\profiles\<id>\`

### Choosing a terminal

Settings has a terminal picker that lists the terminals found on your computer. On a Mac it looks for iTerm2, Ghostty, WezTerm, kitty and Alacritty next to the built-in Terminal. On Windows: Windows Terminal, PowerShell, WezTerm and Alacritty. Herdr is offered on both. With the Herdr desktop app each profile gets its own space, and every terminal you open is a tab in it (through the app's `herdr-app` command); with Herdr's terminal app it opens a new workspace through the `herdr` command, which needs Herdr to be running.

If yours is not listed, choose **Custom command** and type the command that opens it. Switchboard does not paste anything into your command. It runs it with these environment variables set, so odd folder names cannot break it:

| Variable | What it holds |
|---|---|
| `SWITCHBOARD_SCRIPT` | Shell lines that select the profile, run the command if any, then start your shell |
| `SWITCHBOARD_COMMANDS` | The same lines without the final shell (Mac only) |
| `SWITCHBOARD_SCRIPT_ENCODED` | The script for `powershell -EncodedCommand` (Windows only) |
| `SWITCHBOARD_CWD` | The folder to start in |
| `SWITCHBOARD_PROFILE`, `SWITCHBOARD_PROFILE_NAME` | The profile's id and name |

Example: `myterm -e /bin/sh -c "$SWITCHBOARD_SCRIPT"`

**Terminal start folder**, also under Settings, sets the folder that **Claude Code** and **Empty terminal** open in; it is the home folder unless you choose one. A profile can set its own in **Edit**, which wins over the Settings one. If a chosen folder no longer exists, the terminal opens in the next one down (the Settings folder, then home) and the app says so. `switchboard term` is not affected: it opens where you run it, or in `--dir`.

For a terminal multiplexer such as tmux or Herdr, where you are already inside a terminal, the command line below is usually the better fit: `switchboard run work -- claude` runs in the pane you are in.

### Command line

Under Settings, **Install commands** adds two kinds of command:

- `switchboard`, the app's command line
- one short launcher per profile, such as `claude-work`, which is the same as `switchboard run work -- claude`

```
switchboard list                      Show profiles and projects
switchboard desktop <profile>         Open Claude Desktop for a profile
switchboard term <profile> [--claude] [--dir <path>]
                                      Open a new terminal window for a profile
switchboard run <profile> -- <cmd>    Run a command here, as a profile
switchboard env <profile>             Print the lines that select a profile
switchboard init <folder>             Write a .devcontainer folder
switchboard up <project> [--rebuild]  Start a project's container
switchboard stop <project>            Stop it
switchboard shell <project> [--bash]  Open Claude Code (or bash) in the container, here
```

A profile or project can be named by its id or its name. `eval "$(switchboard env work)"` switches the shell you are in.

The command line only reads your settings. Profiles and projects are created in the app window.

- Mac: installed to `~/.local/bin`
- Windows: installed to `%APPDATA%\Switchboard\bin`

The app tells you if that folder is not on your `PATH`.

### Dev containers

Add a project folder and tag it with a profile. The tag records which account the project is for; you sign in once inside each project's container. If the folder has no `.devcontainer`, **Generate dev container** writes one with:

- the official Claude Code dev container feature
- the login in a named volume, with the profile in the volume's name. Each project gets its own volume, so one project cannot read or change another's Claude settings, history or hooks. You sign in once per project. (The login cannot be copied from your Mac, because Claude Code keeps it in the macOS Keychain, which a container cannot read.)
- no mounts from your home folder, so `~/.ssh`, cloud credentials and your host `~/.claude` are not visible inside
- optionally, an outbound firewall that only allows the hosts in `allowed-domains.txt`, with general `sudo` removed so the rules cannot be switched off from inside
- optionally, a managed setting that blocks `--dangerously-skip-permissions`

Start, stop, rebuild and "open Claude Code in the container" are buttons in the app and entries in the tray menu. If you move a project to another profile, rebuild the container, because Docker fixes a container's volumes when it is created.

If a tool is missing, the status line at the top of the app turns amber. Click it for install steps and a **Check again** button. If a tool is installed but the app cannot see it, the same window lets you point at its folder.

This needs Docker running and the dev container CLI:

```
npm install -g @devcontainers/cli
```

## What it does not protect against

Be clear-eyed about the limits.

- **The project folder is shared with the container.** Claude can change any file in it, and those changes appear on your computer. Review with git.
- **The Desktop separation is not an official feature.** It relies on how Electron apps work. An update to Claude Desktop could change it.
- **The two Desktop windows look the same.** Nothing stops you typing in the wrong one. Check the account name before pasting work material.
- **The firewall allows by host name, resolved to addresses at start.** Addresses behind large hosting providers change, so a long-running container may need the script re-run. Any allowed host, including GitHub, is also somewhere data could be sent.
- **A managed setting baked into the image is advice, not enforcement.** Anyone who can edit the repository can remove it. Real enforcement comes from the admin console or device management.
- **Your employer's rules still apply.** Check that running a second account, or this tool, is allowed on a work machine.

## What has and has not been tested

This first version was built and tested on Linux, which is not one of the target platforms. That shapes what can honestly be claimed:

| Area | Status |
|---|---|
| Profile rules, config save and load | Unit tested |
| Mac and Windows command lines for Desktop, terminals and containers | Unit tested as text; **not yet run on a real Mac or Windows machine** |
| Shell quoting of unusual paths | Tested through a real shell |
| Terminal launcher commands (Mac/Linux form) | Tested by running them |
| Generated `devcontainer.json` | Parsed with the real dev container CLI, including the per-profile volume name |
| Window, profile dialogs, template generation | Exercised by hand on Linux |
| Building the container image and the firewall inside it | **Not tested.** The build environment could not download the base image |
| Windows detection of the Claude Desktop install location | **Best guess.** Use Settings > Choose if it is not found |
| Tray menu | Compiles; **not seen on a real Mac or Windows tray** |
| Command line | Unit tested and run on Linux; **printing to the console on Windows is untested** |
| Terminal picker | Terminal and iTerm2 use AppleScript; Ghostty, WezTerm, kitty and Alacritty follow each app's launch flags; Herdr follows its documented CLI. **None has been run on a real machine yet** |
| Custom terminal command | Tested by running it through a real shell |

The CI workflow runs the core tests on Mac, Windows and Linux and compiles the app on Mac and Windows, so the first push will show whether it builds on both.

## Build and run

Requirements: [Rust](https://rustup.rs), Node.js 20 or newer, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system.

```
npm install
npm run dev      # run the app
npm run build    # build an installer into target/release/bundle
cargo test -p switchboard-core
```

## Releasing

Installers are built by GitHub Actions, not on your own machine.

1. Set the same version number in `Cargo.toml` (under `[workspace.package]`), `src-tauri/tauri.conf.json` and `package.json`.
2. Commit and push. Then either push a tag (`git tag v0.2.0 && git push origin v0.2.0`) or run the **Release** workflow by hand from the Actions tab.
3. The **Release** workflow builds the Mac (Apple Silicon and Intel) and Windows installers and attaches them to a **draft** release.
4. Download the installers from the draft, try them on a real machine, then press **Publish release**. Nothing is public before that step.

The website in `site/` is published to GitHub Pages by the **Website** workflow whenever `site/` changes on `main`. This needs a one-time setting: repository Settings > Pages > Source: **GitHub Actions**. The download buttons find the newest published release on their own.

### Signing the Mac app

The Release workflow signs and notarizes the Mac app when these repository secrets exist (Settings > Secrets and variables > Actions). Without them it builds an unsigned app.

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | A **Developer ID Application** certificate exported as `.p12`, base64-encoded: `openssl base64 -A -in cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | The password set when exporting the `.p12` |
| `APPLE_ID` | Apple account email, for notarization |
| `APPLE_PASSWORD` | An app-specific password for that account |
| `APPLE_TEAM_ID` | The Team ID from the Apple developer membership page |
| `APPLE_SIGNING_IDENTITY` | Optional. The certificate's name, if it cannot be read automatically |

The quick way to add them is `./scripts/setup-mac-signing.sh`, run on your own Mac. It asks for the `.p12` file and the passwords and sends them straight to GitHub.

An App Store distribution certificate does not work here. It must be the Developer ID Application type.

The Windows installer is not signed. The planned route is the SignPath Foundation programme for open-source projects.

## Layout

```
crates/core     All the logic, with no GUI dependency. Start reading here.
  model.rs        Profiles, projects, validation
  desktop.rs      Claude Desktop launch and "is it open" detection
  terminal.rs     Terminal windows for a profile
  shim.rs         The switchboard and claude-<profile> commands
  cli.rs          The command line
  devcontainer.rs Start, stop and status through the devcontainer CLI and Docker
  template.rs     The generated .devcontainer folder
  templates/      Firewall script and default allowlist
src-tauri       The app: commands, tray menu, window state
ui              The window: plain HTML, CSS and JavaScript, no build step
site            The download website, published to GitHub Pages
```

Functions that build a command take the target operating system as a parameter and return a description of the command. That is why the Mac and Windows behaviour can be tested on any machine.
