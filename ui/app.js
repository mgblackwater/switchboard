"use strict";

// The Rust side exposes its commands through this global (withGlobalTauri).
const tauri = window.__TAURI__;
const invoke = tauri ? tauri.core.invoke : () => Promise.reject("Not running inside the app");

// Calm colours that read well as small tiles on a dark background.
const COLORS = ["#3ec9b0", "#e8894f", "#6f9bf0", "#63c174", "#a78bfa", "#9ca3af"];

// Names for the terminals the app can open. Which ones are offered comes
// from the backend, which checks what is installed.
const TERMINAL_NAMES = {
  "default": { mac: "Terminal", windows: "Windows Terminal if installed, else PowerShell", linux: "Not supported on Linux" },
  "iterm": "iTerm2",
  "ghostty": "Ghostty",
  "wezterm": "WezTerm",
  "kitty": "kitty",
  "alacritty": "Alacritty",
  "herdr": "Herdr app",
  "herdr-tui": "Herdr in the terminal (new workspace)",
  "windows-terminal": "Windows Terminal",
  "powershell": "PowerShell window",
  "custom": "Custom command…",
};

function terminalName(value) {
  const name = TERMINAL_NAMES[value] || value;
  return typeof name === "string" ? name : (name[view.os] || name.mac);
}

const CUSTOM_HINT = {
  mac: 'Your command is run by sh. The lines to run are in $SWITCHBOARD_SCRIPT and the folder is in $SWITCHBOARD_CWD. Example: myterm -e /bin/sh -c "$SWITCHBOARD_SCRIPT"',
  windows: "Your command is run by PowerShell. The lines to run are in $env:SWITCHBOARD_SCRIPT_ENCODED (for powershell -EncodedCommand) and the folder is in $env:SWITCHBOARD_CWD.",
};

const STATUS = {
  "running": ["Running", "on"],
  "stopped": ["Stopped", ""],
  "not-created": ["Not started yet", ""],
  "no-config": ["No dev container files", "warn"],
  "unknown": ["Docker is not running", "warn"],
};

let view = null;
let busy = false;

const $ = (id) => document.getElementById(id);

/** Small DOM builder. Text always goes in as text, never as HTML. */
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === "class") node.className = value;
    else if (key === "on") for (const [evt, fn] of Object.entries(value)) node.addEventListener(evt, fn);
    else if (value === true) node.setAttribute(key, "");
    else if (value !== false && value != null) node.setAttribute(key, value);
  }
  for (const child of children.flat()) {
    if (child == null || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

/** Square tile with the first letter of a name, in the profile's colour. */
function avatar(name, color, small = false) {
  const tile = el("span", { class: small ? "avatar small" : "avatar", "aria-hidden": "true" }, (name.trim()[0] || "?").toUpperCase());
  if (color) tile.style.setProperty("--profile", color);
  return tile;
}

function button(label, onClick, { cls = "", disabled = false, title = null } = {}) {
  return el("button", { class: cls, disabled: disabled || busy, title, type: "button", on: { click: onClick } }, label);
}

// ------------------------------------------------------------------ notices

let noticeTimer = null;

function notice(message, kind = "info", sticky = false) {
  const box = $("notice");
  clearTimeout(noticeTimer);
  // Warnings and errors stay until closed, so they get a visible close
  // button. Clicking anywhere on the note still closes it too.
  if (kind === "warn" || kind === "error") {
    box.replaceChildren(
      el("span", { class: "notice-text" }, message),
      el("button", { type: "button", class: "notice-close", "aria-label": "Close", title: "Close" }, "×"));
  } else {
    box.textContent = message;
  }
  box.className = `notice ${kind}`;
  box.hidden = false;
  if (!sticky) noticeTimer = setTimeout(() => { box.hidden = true; }, 6000);
}

function clearNotice() {
  clearTimeout(noticeTimer);
  $("notice").hidden = true;
}

/**
 * Runs a command. Commands that change something return the new view.
 * `wait` is shown while slow work (such as a container build) runs.
 */
async function run(command, args = {}, { wait = null, done = null } = {}) {
  if (busy) return false;
  busy = true;
  if (wait) notice(wait, "busy", true);
  render();
  try {
    const result = await invoke(command, args);
    if (result && result.profiles) view = result;
    // A plain string back is a warning: it worked, but not quite as set up.
    if (typeof result === "string") notice(result, "warn", true);
    else if (done) notice(done);
    else if (wait) clearNotice();
    return true;
  } catch (error) {
    notice(String(error), "error", true);
    return false;
  } finally {
    busy = false;
    render();
  }
}

/**
 * Container actions run in the background. The command returns at once
 * with a view that shows the job, so nothing else in the window is blocked.
 */
async function startJob(command, args) {
  try {
    const next = await invoke(command, args);
    if (next && next.profiles) view = next;
    render();
  } catch (error) {
    notice(String(error), "error", true);
  }
}

/** The view without the parts that change every second while a job runs. */
function stableView(v) {
  if (!v) return "";
  return JSON.stringify(v, (key, value) => (key === "seconds" || key === "line" || key === "tail" ? undefined : value));
}

function formatElapsed(seconds) {
  const m = Math.floor(seconds / 60);
  const sec = String(seconds % 60).padStart(2, "0");
  return m > 0 ? `${m}m ${sec}s` : `${seconds}s`;
}

// When each job started (by this computer's clock), and which rows have
// their details open, kept across redraws.
const jobStarted = new Map();
const jobTail = new Map();
const detailsOpen = new Set();

function progressBlock(p) {
  if (!jobStarted.has(p.id)) jobStarted.set(p.id, Date.now() - p.job.seconds * 1000);
  if (!jobTail.has(p.id) || p.job.tail.length > 0) jobTail.set(p.id, [...p.job.tail]);
  const tail = jobTail.get(p.id);
  const open = detailsOpen.has(p.id);
  const log = el("pre", { class: "job-log", "data-job-log": p.id, hidden: !open }, tail.join("\n"));
  const toggle = button(open ? "Hide details" : "Show details", () => {
    if (detailsOpen.has(p.id)) detailsOpen.delete(p.id); else detailsOpen.add(p.id);
    const nowOpen = detailsOpen.has(p.id);
    log.hidden = !nowOpen;
    toggle.textContent = nowOpen ? "Hide details" : "Show details";
    if (nowOpen) log.scrollTop = log.scrollHeight;
  }, { cls: "quiet" });
  toggle.disabled = false;
  const actions = [toggle];
  if (p.job.action !== "Stopping") {
    const cancel = button("Cancel", () => startJob("container_cancel", { id: p.id }), { cls: "quiet" });
    cancel.disabled = false;
    actions.push(cancel);
  }
  return el("div", { class: "job", role: "status" },
    el("div", { class: "job-head" },
      el("span", { class: "spinner", "aria-hidden": "true" }),
      el("strong", {}, `${p.job.action}…`),
      el("span", { class: "job-time", "data-job-time": p.id }, formatElapsed(Math.round((Date.now() - jobStarted.get(p.id)) / 1000))),
      el("span", { class: "spacer" }),
      ...actions),
    el("div", { class: "job-line", "data-job-line": p.id }, tail.length ? tail[tail.length - 1] : "Getting ready…"),
    p.job.action === "Stopping" ? null : el("p", { class: "hint" }, "The first build downloads images and can take several minutes. You can keep using the app."),
    log);
}

function errorBlock(p) {
  const copy = button("Copy", async () => {
    try { await navigator.clipboard.writeText(p.error); copy.textContent = "Copied"; } catch (error) { copy.textContent = "Select and copy"; }
    setTimeout(() => { copy.textContent = "Copy"; }, 1600);
  }, { cls: "quiet" });
  const dismiss = button("Dismiss", () => startJob("dismiss_container_error", { id: p.id }), { cls: "quiet" });
  copy.disabled = false;
  dismiss.disabled = false;
  return el("div", { class: "job failed", role: "alert" },
    el("div", { class: "job-head" }, el("strong", {}, "That did not work"), el("span", { class: "spacer" }), copy, dismiss),
    el("pre", { class: "job-log" }, p.error));
}

async function reload(silent = false) {
  if (busy) return;
  try {
    const next = await invoke("get_view");
    // Skip the redraw when nothing changed, so an open menu or a focused
    // control is not reset by the background refresh.
    if (stableView(next) !== stableView(view)) {
      view = next;
      render();
    }
  } catch (error) {
    if (!silent) notice(String(error), "error", true);
  }
}

// ----------------------------------------------------------------- dialogs

function confirmDialog(title, text, okLabel) {
  return new Promise((resolve) => {
    const dialog = $("confirm-dialog");
    $("confirm-title").textContent = title;
    $("confirm-text").textContent = text;
    $("confirm-ok").textContent = okLabel;
    // Submitting the form closes the dialog with the button's value ("ok");
    // Cancel and Escape leave it empty.
    dialog.returnValue = "";
    dialog.onclose = () => resolve(dialog.returnValue === "ok");
    dialog.showModal();
  });
}

function openProfileDialog(existing = null) {
  const dialog = $("profile-dialog");
  $("profile-title").textContent = existing ? "Edit profile" : "Add profile";
  $("profile-name").value = existing ? existing.name : "";
  $("profile-kind").hidden = Boolean(existing);

  // The start folder is set when editing; a new profile uses the default.
  let startDir = existing ? existing.start_dir : null;
  const showStartDir = () => {
    $("profile-start-dir").textContent = startDir || "Uses the default";
    $("profile-start-clear").hidden = !startDir;
  };
  $("profile-start").hidden = !existing;
  showStartDir();
  $("profile-start-choose").onclick = async () => {
    try {
      const path = await invoke("pick_folder");
      if (path) { startDir = path; showStartDir(); }
    } catch (error) {
      notice(String(error), "error", true);
    }
  };
  $("profile-start-clear").onclick = () => { startDir = null; showStartDir(); };

  const usedExisting = view.profiles.some((p) => !p.isolated);
  const existingRadio = dialog.querySelector('input[value="existing"]');
  existingRadio.disabled = usedExisting;
  // First profile: the logins already on the machine is the natural start.
  dialog.querySelector(`input[value="${!existing && view.profiles.length === 0 ? "existing" : "isolated"}"]`).checked = true;

  const taken = view.profiles.map((p) => p.color);
  const preferred = existing ? existing.color : COLORS.find((c) => !taken.includes(c)) || COLORS[0];
  $("profile-colors").replaceChildren(...COLORS.map((color) => {
    const swatch = el("span");
    swatch.style.setProperty("--swatch", color);
    return el("label", { title: color },
      el("input", { type: "radio", name: "color", value: color, checked: color === preferred }), swatch);
  }));

  $("profile-form").onsubmit = (event) => {
    event.preventDefault();
    const name = $("profile-name").value.trim();
    const color = dialog.querySelector('input[name="color"]:checked')?.value || COLORS[0];
    if (!name) return;
    dialog.close();
    if (existing) run("update_profile", { id: existing.id, name, color, startDir });
    else run("add_profile", { name, color, useExisting: dialog.querySelector('input[name="kind"]:checked').value === "existing" });
  };
  dialog.showModal();
  $("profile-name").focus();
}

function openTemplateDialog(project, update = false) {
  const dialog = $("template-dialog");
  const hasFiles = project.status !== "no-config";
  $("template-path").textContent = project.path;
  $("tpl-overwrite-row").hidden = !hasFiles;
  // Updating our own older files: replacing them is the whole point.
  $("tpl-overwrite").checked = update;
  $("tpl-domains").value = "";
  $("template-form").onsubmit = (event) => {
    event.preventDefault();
    if (hasFiles && !$("tpl-overwrite").checked) {
      notice("Tick “Replace existing files” to overwrite this folder's dev container files.", "error");
      return;
    }
    dialog.close();
    run("scaffold_devcontainer", {
      id: project.id,
      request: {
        firewall: $("tpl-firewall").checked,
        disableBypass: $("tpl-bypass").checked,
        extraDomains: $("tpl-domains").value.split(/\s+/).filter(Boolean),
        overwrite: hasFiles,
      },
    }, { done: project.status === "running" || project.status === "stopped"
      ? "Dev container files written. Press Rebuild to use them."
      : "Dev container files written. Start the container to build it." });
  };
  dialog.showModal();
}

// -------------------------------------------------------------------- help

/** A command with a Copy button. The text can also be selected by hand. */
function commandLine(text) {
  const copy = button("Copy", async () => {
    try {
      await navigator.clipboard.writeText(text);
      copy.textContent = "Copied";
    } catch (error) {
      copy.textContent = "Select and copy";
    }
    setTimeout(() => { copy.textContent = "Copy"; }, 1600);
  });
  copy.disabled = false;
  return el("div", { class: "cmd" }, el("code", {}, text), copy);
}

/**
 * For a tool that is installed but not found: let the user point at the
 * folder it lives in. `which <tool>` in a terminal prints that folder.
 */
function alreadyInstalled(tool, topic) {
  const choose = button("Choose its folder…", async () => {
    try {
      const next = await invoke("add_tool_folder");
      if (!next) return;
      view = next;
      render();
      if (topicReady(topic)) {
        $("help-dialog").close();
        notice("Found it. You are all set.");
      } else {
        notice(`That folder does not contain ${tool}. Pick the folder that "which ${tool}" prints, without the last part.`, "error", true);
      }
    } catch (error) {
      notice(String(error), "error", true);
    }
  });
  choose.disabled = false;
  return [
    el("p", {}, bold("Already installed?"), " Press Check again first. If Switchboard still cannot see it, find where it is:"),
    commandLine(`which ${tool}`),
    el("p", { class: "after-cmd" }, "That prints something like /some/folder/", tool, ". Choose /some/folder here:"),
    choose,
  ];
}

const step = (...content) => el("li", {}, ...content);
const bold = (text) => el("strong", {}, text);

/** What to show for each missing tool, per operating system. */
function helpContent(topic) {
  const mac = view.os !== "windows";
  switch (topic) {
    case "devcontainer":
      return ["Install the dev container tool", [
        el("p", {}, "Switchboard uses a small command-line tool called devcontainer to start containers. It is free and made by the same people as VS Code dev containers. Open a terminal and run one of these."),
        el("ol", {},
          mac
            ? step(bold("If you use Homebrew:"), commandLine("brew install devcontainer"))
            : step(bold("Install Node.js first"), " if you do not have it, from nodejs.org."),
          step(bold(mac ? "Or, if you have Node.js:" : "Then run:"), commandLine("npm install -g @devcontainers/cli")),
          step(bold("Check that it worked:"), commandLine("devcontainer --version")),
          step("Come back here and press ", bold("Check again"), ".")),
        ...(mac ? alreadyInstalled("devcontainer", "devcontainer") : []),
      ]];
    case "docker":
      return [view.tools.docker ? "Start Docker" : "Install Docker", [
        el("p", {}, view.tools.docker
          ? "Docker is installed but is not running. Containers cannot start until it is."
          : "Dev containers run inside Docker. You only need it if you want to use dev containers."),
        el("ol", {},
          view.tools.docker ? null : step(bold("Install Docker Desktop"), " from docker.com. On a Mac, OrbStack and Colima also work."),
          step(bold("Open Docker"), " and wait until it says it is running."),
          step(bold("Check that it worked:"), commandLine("docker ps")),
          step("Come back here and press ", bold("Check again"), ".")),
      ]];
    case "claude":
      return ["Install Claude Code", [
        el("p", {}, "The Claude Code buttons and the claude-work style commands need Claude Code installed. You can still use Switchboard for Claude Desktop without it."),
        el("ol", {},
          step(bold("Install it:"), commandLine(mac ? "curl -fsSL https://claude.ai/install.sh | bash" : "irm https://claude.ai/install.ps1 | iex")),
          step(bold("Check that it worked:"), commandLine("claude --version")),
          step("Come back here and press ", bold("Check again"), ".")),
        ...(mac ? alreadyInstalled("claude", "claude") : []),
      ]];
    default:
      return ["Find Claude Desktop", [
        el("p", {}, "Switchboard could not find the Claude Desktop app."),
        el("ol", {},
          step(bold("Not installed?"), " Download it from claude.com/download and install it."),
          step(bold("Installed somewhere unusual?"), " Close this, go to Settings, and use ", bold("Choose…"), " next to Claude Desktop location."),
          step("Then press ", bold("Check again"), ".")),
      ]];
  }
}

let helpTopic = null;

function openHelp(topic) {
  helpTopic = topic;
  const [title, body] = helpContent(topic);
  $("help-title").textContent = title;
  $("help-body").replaceChildren(...body);
  const dialog = $("help-dialog");
  if (!dialog.open) dialog.showModal();
}

/** True when the tool behind a help topic is now available. */
function topicReady(topic) {
  const t = view.tools;
  if (topic === "devcontainer") return t.devcontainer;
  if (topic === "docker") return t.docker && t.docker_running;
  if (topic === "claude") return t.claude;
  return Boolean(view.desktop_app);
}

// ------------------------------------------------------------------ render

function renderTools() {
  const t = view.tools;
  // A missing tool is a button that explains how to get it.
  const chip = (ok, good, bad, topic) => ok
    ? el("span", { class: "chip ok" }, good)
    : el("button", { class: "chip missing", type: "button", title: "Show how to fix this", on: { click: () => openHelp(topic) } }, bad);
  $("tools").replaceChildren(
    chip(Boolean(view.desktop_app), "Claude Desktop found", "Claude Desktop not found", "desktop"),
    chip(t.claude, "Claude Code found", "Claude Code not found", "claude"),
    chip(t.docker && t.docker_running, "Docker running", t.docker ? "Docker not running" : "Docker not installed", "docker"),
    chip(t.devcontainer, "devcontainer tool found", "devcontainer tool missing", "devcontainer"),
  );
}

function renderProfiles() {
  const box = $("profiles");
  if (view.profiles.length === 0) {
    box.replaceChildren(el("div", { class: "empty" },
      el("p", {}, "Start by adding a profile for the account you already use on this computer, then add a second one for the other account."),
      button("Add profile", () => openProfileDialog(), { cls: "primary" })));
    return;
  }
  box.replaceChildren(...view.profiles.map((p) => {
    const card = el("div", { class: "card" });
    card.append(
      el("div", { class: "card-head" },
        avatar(p.name, p.color),
        el("strong", { title: p.name }, p.name),
        p.desktop_running ? el("span", { class: "badge on" }, "Desktop open") : null,
        el("span", { class: "badge" }, p.isolated ? "Separate logins" : "This computer's logins"),
        button("Edit", () => openProfileDialog(p), { cls: "quiet" }),
        button("Remove", async () => {
          const where = p.isolated ? ` Its login data stays on disk in ${p.desktop_dir || p.code_dir}; delete that folder yourself to sign the account out.` : "";
          if (await confirmDialog(`Remove “${p.name}”?`, `This removes the profile from Switchboard.${where}`, "Remove")) {
            run("remove_profile", { id: p.id });
          }
        }, { cls: "quiet" })),
      el("p", { class: "hint" }, "In any terminal: ", el("code", {}, p.shim_command),
        p.shim_installed ? "" : " (install commands in Settings)"),
      el("div", { class: "buttons" },
        button("Claude Code", () => run("open_terminal", { id: p.id, runClaude: true }),
          { cls: "primary", disabled: !view.tools.claude, title: "Open a terminal and start Claude Code in it as this profile" }),
        button("Claude Desktop", () => run("launch_desktop", { id: p.id }, { done: `Opening Claude Desktop for ${p.name}.` }),
          { disabled: !view.desktop_app, title: "Open the Claude Desktop app signed in to this profile" }),
        button("Empty terminal", () => run("open_terminal", { id: p.id, runClaude: false }),
          { cls: "quiet", title: "Open a terminal set to this profile, without starting anything. For git, scripts or your own claude commands." })));
    return card;
  }));
}

function renderProjects() {
  const box = $("projects");
  $("add-project").disabled = busy || view.profiles.length === 0;
  if (view.projects.length === 0) {
    box.replaceChildren(el("div", { class: "empty" },
      el("p", {}, view.profiles.length === 0
        ? "Add a profile first. Then add a project folder to run Claude Code for that account inside a container."
        : "Add a project folder to run Claude Code inside a container, with the login kept in a volume that belongs to one profile.")));
    return;
  }
  const canRun = view.tools.devcontainer && view.tools.docker && view.tools.docker_running;
  // Say what is missing right where the greyed-out buttons are.
  const missing = !view.tools.devcontainer ? "devcontainer" : "docker";
  const setup = canRun ? null : el("div", { class: "setup-note" },
    el("span", {}, !view.tools.devcontainer
      ? "Containers cannot start yet: the devcontainer tool is not installed."
      : (view.tools.docker ? "Containers cannot start yet: Docker is not running." : "Containers cannot start yet: Docker is not installed.")),
    button("Show me how", () => openHelp(missing)));
  box.replaceChildren(setup || "", ...view.projects.map((p) => {
    const profile = view.profiles.find((x) => x.id === p.profile_id);
    const [label, tone] = STATUS[p.status] || [p.status, ""];
    const row = el("div", { class: "row" });

    // Drawn as a tag, not an account switch: the tag only records which
    // profile this project is for. Sign-in happens inside the container.
    const select = el("select", { "aria-label": `Tag for ${p.name}`, disabled: busy, on: {
      change: async (event) => {
        const ok = await run("set_project_profile", { id: p.id, profileId: event.target.value });
        if (ok && (p.status === "running" || p.status === "stopped")) {
          notice("Tag changed. Rebuild the container to use it. Claude Code will ask you to sign in once for this project under the new tag.", "info", true);
        }
      },
    } }, view.profiles.map((x) => el("option", { value: x.id, selected: x.id === p.profile_id }, x.name)));

    const actions = [];
    const up = (rebuild) => startJob("container_up", { id: p.id, rebuild });
    const working = Boolean(p.job);
    if (!working) { jobStarted.delete(p.id); jobTail.delete(p.id); }
    if (p.status === "no-config") {
      actions.push(button("Generate dev container", () => openTemplateDialog(p), { cls: "primary" }));
    } else {
      if (p.status === "running") {
        actions.push(button("Claude Code", () => run("container_shell", { id: p.id, target: "claude" }), { cls: "primary" }));
        actions.push(button("Shell", () => run("container_shell", { id: p.id, target: "bash" })));
        actions.push(button("Stop", () => startJob("container_stop", { id: p.id })));
      } else {
        actions.push(button("Start", () => up(false), { cls: "primary", disabled: !canRun,
          title: canRun ? null : "Needs Docker running and the devcontainer CLI" }));
      }
      actions.push(button("Rebuild", () => up(true), { disabled: !canRun }));
      actions.push(button("Regenerate files", () => openTemplateDialog(p), { cls: "quiet" }));
    }
    actions.push(el("span", { class: "spacer" }));
    actions.push(button("Remove", async () => {
      if (await confirmDialog(`Remove “${p.name}” from the list?`, "The folder, its files and any container are left as they are.", "Remove")) {
        run("remove_project", { id: p.id });
      }
    }, { cls: "quiet" }));

    const stale = p.files_outdated ? el("div", { class: "setup-note" },
      el("span", {}, "This folder's dev container files were made by an older version of Switchboard. Update them to get the latest fixes."),
      button("Update files", () => openTemplateDialog(p, true))) : null;
    // While this container is busy, its own buttons wait; the rest of the
    // window stays usable.
    if (working) {
      for (const node of actions) if (node.tagName === "BUTTON") node.disabled = true;
      select.disabled = true;
    }
    row.append(
      stale || "",
      el("div", { class: "row-head" }, el("strong", {}, p.name), el("span", { class: `badge ${tone}` }, label), el("span", { class: "spacer" }),
        el("span", { class: "tag-label", "aria-hidden": "true" }, "Tag"),
        el("label", { class: "tag-pick", title: "The tag records which profile this project is for. It does not sign you in." },
          avatar(profile ? profile.name : "?", profile && profile.color, true), select)),
      el("span", { class: "path" }, p.path),
      el("div", { class: "buttons" }, actions),
      working ? progressBlock(p) : (p.error ? errorBlock(p) : ""));
    return row;
  }));
}

function renderSettings() {
  const select = $("terminal");
  // Installed terminals, then the saved choice even if it has since been
  // removed (marked, so it is clear why it will not open), then Custom.
  const current = view.terminal;
  const values = [...view.terminals];
  const missing = current !== "custom" && !values.includes(current);
  if (missing) values.push(current);
  if (view.os !== "linux") values.push("custom");
  select.replaceChildren(...values.map((value) => el("option", { value, selected: value === current },
    terminalName(value) + (missing && value === current ? " (not found)" : ""))));
  select.disabled = busy;
  const terminalNote = {
    "herdr": "Starts a new terminal in Herdr for the profile and brings Herdr forward.",
    "herdr-tui": "Opens a new Herdr workspace for the profile. Herdr must be running.",
  };
  $("terminal-found").textContent = view.os === "linux" ? ""
    : (terminalNote[current] || "Showing the terminals found on this computer.");

  const custom = current === "custom";
  $("terminal-custom").hidden = !custom;
  $("terminal-custom-hint").hidden = !custom;
  $("terminal-custom-hint").textContent = CUSTOM_HINT[view.os] || "";
  const input = $("terminal-command");
  // Do not overwrite what the user is typing during a background refresh.
  if (document.activeElement !== input) input.value = view.terminal_command || "";

  $("start-dir").textContent = view.terminal_start_dir || "Home folder";
  $("reset-start-dir").hidden = !view.terminal_start_dir;
  $("choose-start-dir").disabled = busy;

  $("desktop-app").textContent = view.desktop_app || "Not found";
  $("reset-desktop").hidden = !view.desktop_app_is_custom;

  $("tool-dirs").textContent = view.tool_dirs.length === 0
    ? "Only needed if Switchboard cannot find a tool you have installed, such as devcontainer, claude or herdr-app. Add the folder that holds it."
    : `Also looking in: ${view.tool_dirs.join(", ")}`;
  $("add-tool-dir").disabled = busy;

  const notInstalled = view.profiles.filter((p) => !p.shim_installed).length + (view.cli_installed ? 0 : 1);
  const pathNote = view.shim_dir_on_path ? "" : ` Add ${view.shim_dir} to your PATH to use them.`;
  $("shim-text").textContent = notInstalled === 0
    ? `Installed in ${view.shim_dir}.${pathNote} Try: switchboard help`
    : `Adds the switchboard command, and one command per profile such as claude-work, to ${view.shim_dir}.${pathNote}`;
  $("install-shims").disabled = busy;
  $("install-shims").textContent = notInstalled === 0 ? "Reinstall commands" : "Install commands";
}

function render() {
  $("add-profile").disabled = busy;
  if (!view) return;
  renderTools();
  renderProfiles();
  renderProjects();
  renderSettings();
}

// -------------------------------------------------------------------- wire

$("add-profile").addEventListener("click", () => view && openProfileDialog());
$("notice").addEventListener("click", clearNotice);

$("help-recheck").addEventListener("click", async () => {
  const topic = helpTopic;
  const ok = await run("recheck_tools");
  if (!ok || !topic) return;
  if (topicReady(topic)) {
    $("help-dialog").close();
    notice("Found it. You are all set.");
  } else {
    openHelp(topic);
    notice("Still not found. See “Already installed?” in the help window for another way.", "error", true);
  }
});

$("add-project").addEventListener("click", async () => {
  if (!view || busy) return;
  let path;
  try {
    path = await invoke("pick_folder");
  } catch (error) {
    notice(String(error), "error", true);
    return;
  }
  if (path) run("add_project", { path, profileId: view.profiles[0].id });
});

function saveTerminal() {
  const terminal = $("terminal").value;
  const command = $("terminal-command").value.trim();
  // Choosing "Custom" with nothing typed yet just reveals the box.
  if (terminal === "custom" && !command) {
    view.terminal = "custom";
    renderSettings();
    $("terminal-command").focus();
    return;
  }
  run("set_terminal", { terminal, customCommand: terminal === "custom" ? command : null });
}
$("terminal").addEventListener("change", saveTerminal);
$("terminal-save").addEventListener("click", saveTerminal);
$("terminal-command").addEventListener("keydown", (event) => { if (event.key === "Enter") saveTerminal(); });
$("reset-start-dir").addEventListener("click", () => run("set_terminal_start_dir", { path: null }));
$("choose-start-dir").addEventListener("click", async () => {
  if (busy) return;
  try {
    const path = await invoke("pick_folder");
    if (path) run("set_terminal_start_dir", { path });
  } catch (error) {
    notice(String(error), "error", true);
  }
});
$("reset-desktop").addEventListener("click", () => run("set_desktop_app", { path: null }));
$("choose-desktop").addEventListener("click", async () => {
  if (busy) return;
  try {
    const path = await invoke("pick_file");
    if (path) run("set_desktop_app", { path });
  } catch (error) {
    notice(String(error), "error", true);
  }
});
$("add-tool-dir").addEventListener("click", async () => {
  if (busy) return;
  try {
    const next = await invoke("add_tool_folder");
    if (!next) return;
    view = next;
    render();
    notice("Folder added. Switchboard now looks there too.");
  } catch (error) {
    notice(String(error), "error", true);
  }
});
$("install-shims").addEventListener("click", () => run("install_shims", {}, { done: "Commands installed." }));

for (const closer of document.querySelectorAll("[data-close]")) {
  closer.addEventListener("click", () => closer.closest("dialog").close());
}

if (tauri) {
  // Sent by the tray menu after it has done something.
  tauri.event.listen("state-changed", () => reload(true));
  tauri.event.listen("action-error", (event) => notice(String(event.payload), "error", true));
  tauri.event.listen("action-notice", (event) => notice(String(event.payload), "warn", true));
  // A line of build output: update the row in place, without a redraw.
  tauri.event.listen("container-progress", (event) => {
    const { id, line } = event.payload;
    const tail = jobTail.get(id) || [];
    tail.push(line);
    if (tail.length > 200) tail.splice(0, tail.length - 200);
    jobTail.set(id, tail);
    const lineNode = document.querySelector(`[data-job-line="${CSS.escape(id)}"]`);
    if (lineNode) lineNode.textContent = line;
    const logNode = document.querySelector(`[data-job-log="${CSS.escape(id)}"]`);
    if (logNode && !logNode.hidden) {
      const pinned = logNode.scrollTop + logNode.clientHeight >= logNode.scrollHeight - 30;
      logNode.textContent = tail.join("\n");
      if (pinned) logNode.scrollTop = logNode.scrollHeight;
    }
  });
  tauri.event.listen("container-done", (event) => {
    const { id, ok } = event.payload;
    const project = view && view.projects.find((p) => p.id === id);
    jobStarted.delete(id);
    jobTail.delete(id);
    if (ok && project) notice(`${project.name}: done.`);
    reload(true);
  });
}

// Keep "Desktop open" and container status current while the window is visible.
setInterval(() => { if (!document.hidden && !document.querySelector("dialog[open]")) reload(true); }, 8000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) reload(true); });

// Tick the elapsed time of running jobs.
setInterval(() => {
  for (const [id, started] of jobStarted) {
    const node = document.querySelector(`[data-job-time="${CSS.escape(id)}"]`);
    if (node) node.textContent = formatElapsed(Math.round((Date.now() - started) / 1000));
  }
}, 1000);

reload();
