# Switchboard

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
| Dev container | `SWITCHBOARD_PROFILE=<id>` goes into the name of the credentials volume | Docker volume `claude-code-config-<id>-<container id>` |

A profile can also be marked as "the logins already on this computer". That one uses the normal Claude Desktop and `~/.claude`, so you do not have to sign in again for the account you already use. Only one profile can do this, and Switchboard refuses to let two profiles share a folder.

Profile folders are stored under:

- Mac: `~/Library/Application Support/Switchboard/profiles/<id>/`
- Windows: `%APPDATA%\Switchboard\profiles\<id>\`

### Terminal commands

Under Settings, **Install commands** writes one small launcher per profile, for example `claude-work` and `claude-personal`. They set the profile's environment and then run `claude`. This is the part that works everywhere: any terminal, an editor's built-in terminal, tmux, or a tool like Herdr. Use `claude-work` where you would have typed `claude`.

- Mac: installed to `~/.local/bin`
- Windows: installed to `%APPDATA%\Switchboard\bin`

The app tells you if that folder is not on your `PATH`.

### Dev containers

Add a project folder and pick which profile it belongs to. If the folder has no `.devcontainer`, **Generate dev container** writes one with:

- the official Claude Code dev container feature
- the login in a named volume, with the profile in the volume's name
- no mounts from your home folder, so `~/.ssh`, cloud credentials and your host `~/.claude` are not visible inside
- optionally, an outbound firewall that only allows the hosts in `allowed-domains.txt`, with general `sudo` removed so the rules cannot be switched off from inside
- optionally, a managed setting that blocks `--dangerously-skip-permissions`

Start, stop, rebuild and "open Claude Code in the container" are buttons in the app and entries in the tray menu. If you move a project to another profile, rebuild the container, because Docker fixes a container's volumes when it is created.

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
2. Commit, then tag and push: `git tag v0.1.0 && git push origin v0.1.0`.
3. The **Release** workflow builds the Mac (Apple Silicon and Intel) and Windows installers and attaches them to a **draft** release.
4. Download the installers from the draft, try them on a real machine, then press **Publish release**. Nothing is public before that step.

The website in `site/` is published to GitHub Pages by the **Website** workflow whenever `site/` changes on `main`. This needs a one-time setting: repository Settings > Pages > Source: **GitHub Actions**. The download buttons find the newest published release on their own.

Proper code signing would remove the first-run warnings. It needs an Apple Developer ID and a Windows code-signing certificate, both paid; the Tauri docs on signing describe how to add them to the Release workflow.

## Layout

```
crates/core     All the logic, with no GUI dependency. Start reading here.
  model.rs        Profiles, projects, validation
  desktop.rs      Claude Desktop launch and "is it open" detection
  terminal.rs     Terminal windows for a profile
  shim.rs         The claude-<profile> commands
  devcontainer.rs Start, stop and status through the devcontainer CLI and Docker
  template.rs     The generated .devcontainer folder
  templates/      Firewall script and default allowlist
src-tauri       The app: commands, tray menu, window state
ui              The window: plain HTML, CSS and JavaScript, no build step
site            The download website, published to GitHub Pages
```

Functions that build a command take the target operating system as a parameter and return a description of the command. That is why the Mac and Windows behaviour can be tested on any machine.
