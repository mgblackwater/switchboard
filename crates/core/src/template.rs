//! Generates a `.devcontainer/` folder set up for Claude Code.
//!
//! The generated container keeps the Claude Code login in a named volume
//! whose name includes the active profile, mounts no host secrets, and can
//! optionally restrict outbound network traffic to an allowlist.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};

const FIREWALL_SCRIPT: &str = include_str!("../templates/init-firewall.sh");
const DEFAULT_DOMAINS: &str = include_str!("../templates/allowed-domains.txt");

/// Bumped whenever the generated files change in a way that matters, so
/// the app can tell a folder's files were written by an older version.
pub const TEMPLATE_VERSION: u32 = 4;
const VERSION_MARK: &str = "switchboard-template:";
/// A sentence every generated Dockerfile has had since the first version,
/// used to recognise files written before the version line existed.
const LEGACY_MARK: &str = "# The Claude Code login lives in a volume mounted here.";

const USER: &str = "vscode";
const CLAUDE_DIR: &str = "/home/vscode/.claude";
/// Where the firewall script goes inside the image. Not
/// `/usr/local/bin/init-firewall.sh`: the Claude Code feature installs its
/// own script there, and features are added after the Dockerfile, so ours
/// was silently replaced by one that ignores allowed-domains.txt.
const FIREWALL_PATH: &str = "/usr/local/bin/switchboard-firewall.sh";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Restrict outbound traffic to the allowlist and remove general sudo.
    pub firewall: bool,
    /// Bake in a managed setting that blocks `--dangerously-skip-permissions`.
    pub disable_bypass: bool,
    /// Extra host names to allow, on top of the defaults.
    pub extra_domains: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            firewall: true,
            disable_bypass: true,
            extra_domains: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Path relative to the `.devcontainer` folder.
    pub name: &'static str,
    pub content: String,
}

pub fn validate_domain(domain: &str) -> Result<()> {
    let ok = !domain.is_empty()
        && domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "'{domain}' is not a plain host name (wildcards, URLs and ports are not supported)"
        )))
    }
}

/// The embedded templates with LF line endings. `include_str!` takes the
/// files as checked out, and a Windows checkout with `core.autocrlf` turns
/// them into CRLF, which bash inside the container cannot run
/// (`set: pipefail\r: invalid option`). The release builds on Windows.
fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Renders every file of the template without touching the disk.
pub fn render(options: &Options) -> Result<Vec<File>> {
    let mut files = vec![
        File {
            name: "devcontainer.json",
            content: devcontainer_json(options),
        },
        File {
            name: "Dockerfile",
            content: dockerfile(options),
        },
        // Shell scripts must keep LF endings even when checked out on Windows.
        File {
            name: ".gitattributes",
            content: "*.sh text eol=lf\n*.txt text eol=lf\nDockerfile text eol=lf\n".into(),
        },
    ];
    if options.firewall {
        let mut domains = lf(DEFAULT_DOMAINS);
        let extra: Vec<String> = options
            .extra_domains
            .iter()
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        if !extra.is_empty() {
            domains.push_str("\n# Added for this project\n");
            for domain in &extra {
                validate_domain(domain)?;
                domains.push_str(domain);
                domains.push('\n');
            }
        }
        files.push(File {
            name: "init-firewall.sh",
            content: lf(FIREWALL_SCRIPT),
        });
        files.push(File {
            name: "allowed-domains.txt",
            content: domains,
        });
    }
    if options.disable_bypass {
        let settings = json!({ "permissions": { "disableBypassPermissionsMode": "disable" } });
        files.push(File {
            name: "managed-settings.json",
            content: pretty(&settings),
        });
    }
    Ok(files)
}

fn pretty(value: &serde_json::Value) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("static JSON serialises");
    s.push('\n');
    s
}

fn devcontainer_json(options: &Options) -> String {
    // ${localEnv:SWITCHBOARD_PROFILE:default} is filled in by the
    // devcontainer CLI from the environment Switchboard starts it with.
    // Opening the folder from an editor without that variable uses the
    // "default" volume, which stays separate from every named profile.
    let profile = "${localEnv:SWITCHBOARD_PROFILE:default}";
    let mut config = json!({
        "name": "Claude Code",
        "build": { "dockerfile": "Dockerfile" },
        "features": {
            "ghcr.io/anthropics/devcontainer-features/claude-code:1.0": {}
        },
        "remoteUser": USER,
        "mounts": [
            // One volume per project and per profile. It holds Claude Code's
            // whole settings folder (login, history, hooks, MCP servers), so
            // sharing it would let one project read or change another's.
            format!("source=claude-code-config-{profile}-${{devcontainerId}},target={CLAUDE_DIR},type=volume")
        ],
        "containerEnv": {
            "CLAUDE_CONFIG_DIR": CLAUDE_DIR,
            "SWITCHBOARD_PROFILE": profile
        }
    });
    if options.firewall {
        let map = config.as_object_mut().expect("object");
        map.insert(
            "runArgs".into(),
            json!(["--cap-add=NET_ADMIN", "--cap-add=NET_RAW"]),
        );
        map.insert(
            "postStartCommand".into(),
            json!(format!("sudo {FIREWALL_PATH}")),
        );
    }
    pretty(&config)
}

fn dockerfile(options: &Options) -> String {
    let mut out = format!("# Generated by Switchboard. {VERSION_MARK} {TEMPLATE_VERSION}\n");
    out.push_str(
        "FROM mcr.microsoft.com/devcontainers/base:ubuntu\n\
         \n\
         # Claude Code needs Node.js and npm, and the plain Ubuntu image has\n\
         # neither. They are installed here, in the image itself, because this\n\
         # always runs before the Claude Code feature is added.\n\
         RUN apt-get update \\\n\
         \x20   && apt-get install -y --no-install-recommends nodejs npm \\\n\
         \x20   && rm -rf /var/lib/apt/lists/* \\\n\
         \x20   && node --version && npm --version\n\
         \n\
         # The Claude Code login lives in a volume mounted here. Creating the\n\
         # folder first makes the new volume belong to the container user.\n",
    );
    out.push_str(&format!(
        "RUN mkdir -p {CLAUDE_DIR} && chown {USER}:{USER} {CLAUDE_DIR}\n"
    ));
    if options.disable_bypass {
        out.push_str(
            "\n# Organisation-level setting: block --dangerously-skip-permissions.\n\
             # Anyone who can edit this repository can remove this line, so for\n\
             # real enforcement deliver the same setting from the admin console.\n\
             COPY managed-settings.json /etc/claude-code/managed-settings.json\n",
        );
    }
    if options.firewall {
        out.push_str(&format!(
            "\n# Outbound allowlist. The container user may run the firewall script\n\
             # as root and nothing else: general sudo is removed so the rules\n\
             # cannot be switched off from inside the container.\n\
             RUN apt-get update \\\n\
             \x20   && apt-get install -y --no-install-recommends iptables ipset dnsutils curl ca-certificates \\\n\
             \x20   && rm -rf /var/lib/apt/lists/*\n\
             COPY init-firewall.sh {FIREWALL_PATH}\n\
             COPY allowed-domains.txt /etc/switchboard/allowed-domains.txt\n\
             RUN chmod 0755 {FIREWALL_PATH} \\\n\
             \x20   && chmod 0644 /etc/switchboard/allowed-domains.txt \\\n\
             \x20   && rm -f /etc/sudoers.d/{USER} \\\n\
             \x20   && echo '{USER} ALL=(root) NOPASSWD: {FIREWALL_PATH} \"\"' > /etc/sudoers.d/switchboard-firewall \\\n\
             \x20   && chmod 0440 /etc/sudoers.d/switchboard-firewall\n"
        ));
    }
    out
}

/// Which template version wrote this folder's files: `None` if the files
/// were not generated by Switchboard (or there are none), `Some(0)` for
/// files from before versions were recorded.
pub fn installed_version(repo: &Path) -> Option<u32> {
    let text = fs::read_to_string(repo.join(".devcontainer").join("Dockerfile")).ok()?;
    if let Some(rest) = text.split(VERSION_MARK).nth(1) {
        let digits: String = rest
            .trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return digits.parse().ok();
    }
    text.contains(LEGACY_MARK).then_some(0)
}

/// True when the folder has Switchboard's files from an older version.
pub fn is_outdated(repo: &Path) -> bool {
    installed_version(repo).is_some_and(|v| v < TEMPLATE_VERSION)
}

/// Writes the template into `<repo>/.devcontainer`.
///
/// Refuses to replace an existing folder unless `overwrite` is set, because
/// a project's own dev container setup is not ours to discard.
pub fn scaffold(repo: &Path, options: &Options, overwrite: bool) -> Result<Vec<PathBuf>> {
    if !repo.is_dir() {
        return Err(Error::NotFound(format!("folder {}", repo.display())));
    }
    let dir = repo.join(".devcontainer");
    if dir.exists() && !overwrite {
        return Err(Error::Invalid(format!(
            "{} already exists. Choose overwrite to replace its files.",
            dir.display()
        )));
    }
    let files = render(options)?;
    fs::create_dir_all(&dir)?;
    let mut written = Vec::new();
    for file in files {
        let path = dir.join(file.name);
        fs::write(&path, &file.content)?;
        #[cfg(unix)]
        if file.name.ends_with(".sh") {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(files: &'a [File], name: &str) -> &'a str {
        &files
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("{name} missing"))
            .content
    }

    fn names(files: &[File]) -> Vec<&str> {
        files.iter().map(|f| f.name).collect()
    }

    #[test]
    fn hardened_template_has_all_files() {
        let files = render(&Options::default()).unwrap();
        assert_eq!(
            names(&files),
            [
                "devcontainer.json",
                "Dockerfile",
                ".gitattributes",
                "init-firewall.sh",
                "allowed-domains.txt",
                "managed-settings.json"
            ]
        );
    }

    #[test]
    fn minimal_template_leaves_out_firewall_and_policy() {
        let opts = Options {
            firewall: false,
            disable_bypass: false,
            extra_domains: vec![],
        };
        let files = render(&opts).unwrap();
        assert_eq!(
            names(&files),
            ["devcontainer.json", "Dockerfile", ".gitattributes"]
        );
        let config: serde_json::Value =
            serde_json::from_str(get(&files, "devcontainer.json")).unwrap();
        assert!(config.get("runArgs").is_none());
        assert!(config.get("postStartCommand").is_none());
        let docker = get(&files, "Dockerfile");
        assert!(!docker.contains("iptables"));
        assert!(!docker.contains("sudoers"));
        assert!(!docker.contains("managed-settings"));
    }

    #[test]
    fn credentials_volume_is_separate_per_profile_and_per_project() {
        let files = render(&Options::default()).unwrap();
        let config: serde_json::Value =
            serde_json::from_str(get(&files, "devcontainer.json")).unwrap();
        // Both parts must be in the name. Without the project part, every
        // container of a profile would share settings, hooks and history.
        assert_eq!(
            config["mounts"][0],
            "source=claude-code-config-${localEnv:SWITCHBOARD_PROFILE:default}-${devcontainerId},target=/home/vscode/.claude,type=volume"
        );
        assert_eq!(
            config["containerEnv"]["CLAUDE_CONFIG_DIR"],
            "/home/vscode/.claude"
        );
        assert_eq!(config["remoteUser"], "vscode");
    }

    #[test]
    fn node_and_npm_are_in_the_image_before_any_feature_runs() {
        for opts in [
            Options::default(),
            Options {
                firewall: false,
                disable_bypass: false,
                extra_domains: vec![],
            },
        ] {
            let files = render(&opts).unwrap();
            let docker = get(&files, "Dockerfile");
            assert!(
                docker.contains("apt-get install -y --no-install-recommends nodejs npm"),
                "{docker}"
            );
            assert!(docker.contains("node --version && npm --version"));
            // One feature only: nothing depends on the order features install in.
            let config: serde_json::Value =
                serde_json::from_str(get(&files, "devcontainer.json")).unwrap();
            assert_eq!(config["features"].as_object().unwrap().len(), 1);
            assert!(config.get("overrideFeatureInstallOrder").is_none());
        }
    }

    #[test]
    fn template_never_mounts_host_secrets() {
        for opts in [
            Options::default(),
            Options {
                firewall: false,
                disable_bypass: false,
                extra_domains: vec![],
            },
        ] {
            let files = render(&opts).unwrap();
            let config: serde_json::Value =
                serde_json::from_str(get(&files, "devcontainer.json")).unwrap();
            let mounts = config["mounts"].as_array().unwrap();
            assert_eq!(mounts.len(), 1);
            assert!(mounts[0].as_str().unwrap().contains("type=volume"));
            let text = get(&files, "devcontainer.json");
            for secret in [
                ".ssh",
                ".aws",
                ".gnupg",
                "type=bind",
                "localWorkspaceFolder",
            ] {
                assert!(!text.contains(secret), "{secret}");
            }
        }
    }

    #[test]
    fn firewall_mode_removes_general_sudo() {
        let files = render(&Options::default()).unwrap();
        let docker = get(&files, "Dockerfile");
        assert!(docker.contains("rm -f /etc/sudoers.d/vscode"));
        assert!(docker.contains("NOPASSWD: /usr/local/bin/switchboard-firewall.sh \"\""));
        let config: serde_json::Value =
            serde_json::from_str(get(&files, "devcontainer.json")).unwrap();
        assert_eq!(
            config["postStartCommand"],
            "sudo /usr/local/bin/switchboard-firewall.sh"
        );
        assert_eq!(config["runArgs"][0], "--cap-add=NET_ADMIN");
    }

    /// The Claude Code feature writes its own script to
    /// /usr/local/bin/init-firewall.sh after the Dockerfile runs. Ours must
    /// not live there, or the container runs the feature's script instead.
    #[test]
    fn firewall_script_does_not_share_the_claude_feature_path() {
        let files = render(&Options::default()).unwrap();
        for name in ["Dockerfile", "devcontainer.json"] {
            assert!(
                !get(&files, name).contains("/usr/local/bin/init-firewall.sh"),
                "{name}"
            );
        }
        assert!(get(&files, "Dockerfile")
            .contains("COPY init-firewall.sh /usr/local/bin/switchboard-firewall.sh"));
    }

    #[test]
    fn generated_files_have_lf_line_endings() {
        let opts = Options {
            extra_domains: vec!["example.org".into()],
            ..Options::default()
        };
        for file in render(&opts).unwrap() {
            assert!(!file.content.contains('\r'), "{}", file.name);
        }
        assert_eq!(lf("a\r\nb\n"), "a\nb\n");
    }

    #[test]
    fn managed_settings_block_bypass_mode() {
        let files = render(&Options::default()).unwrap();
        let settings: serde_json::Value =
            serde_json::from_str(get(&files, "managed-settings.json")).unwrap();
        assert_eq!(
            settings["permissions"]["disableBypassPermissionsMode"],
            "disable"
        );
    }

    #[test]
    fn extra_domains_are_validated_and_appended() {
        let opts = Options {
            extra_domains: vec![" Registry.Example.com ".into(), "".into()],
            ..Options::default()
        };
        let files = render(&opts).unwrap();
        assert!(get(&files, "allowed-domains.txt").ends_with("registry.example.com\n"));

        for bad in [
            "*.example.com",
            "https://example.com",
            "example.com:443",
            "a b.com",
            "localhost",
            "x.com; rm -rf /",
        ] {
            let opts = Options {
                extra_domains: vec![bad.into()],
                ..Options::default()
            };
            assert!(render(&opts).is_err(), "{bad}");
        }
    }

    #[test]
    fn default_allowlist_entries_are_all_valid() {
        for line in DEFAULT_DOMAINS.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            validate_domain(line).unwrap();
        }
    }

    #[test]
    fn scaffold_writes_files_and_refuses_to_clobber() {
        let repo = tempfile::tempdir().unwrap();
        let written = scaffold(repo.path(), &Options::default(), false).unwrap();
        assert_eq!(written.len(), 6);
        assert!(repo
            .path()
            .join(".devcontainer/devcontainer.json")
            .is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(repo.path().join(".devcontainer/init-firewall.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        assert!(scaffold(repo.path(), &Options::default(), false).is_err());
        assert!(scaffold(repo.path(), &Options::default(), true).is_ok());
        assert!(crate::devcontainer::has_config(repo.path()));
    }

    #[test]
    fn dockerfile_records_the_current_template_version() {
        let docker = dockerfile(&Options::default());
        assert!(docker.starts_with(&format!(
            "# Generated by Switchboard. {VERSION_MARK} {TEMPLATE_VERSION}\n"
        )));
    }

    #[test]
    fn outdated_files_are_recognised() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().join(".devcontainer");
        assert_eq!(installed_version(repo.path()), None);
        assert!(!is_outdated(repo.path()));

        // Someone's own Dockerfile is never called outdated.
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("Dockerfile"), "FROM node:22\n").unwrap();
        assert_eq!(installed_version(repo.path()), None);
        assert!(!is_outdated(repo.path()));

        // Files from before the version line existed.
        fs::write(dir.join("Dockerfile"), format!("FROM x\n{LEGACY_MARK}\n")).unwrap();
        assert_eq!(installed_version(repo.path()), Some(0));
        assert!(is_outdated(repo.path()));

        // Freshly generated files are current.
        scaffold(repo.path(), &Options::default(), true).unwrap();
        assert_eq!(installed_version(repo.path()), Some(TEMPLATE_VERSION));
        assert!(!is_outdated(repo.path()));
    }

    #[test]
    fn scaffold_needs_an_existing_folder() {
        assert!(scaffold(
            Path::new("/definitely/not/here"),
            &Options::default(),
            false
        )
        .is_err());
    }
}
