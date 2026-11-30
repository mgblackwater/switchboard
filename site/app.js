"use strict";

// Points the download buttons straight at the newest installers.
// Without JavaScript, or if GitHub cannot be reached, the buttons still
// lead to the releases page.
(async function () {
  const repo = document.body.dataset.repo;
  if (!repo || repo.startsWith("__")) return;

  const patterns = {
    "mac-arm": /aarch64.*\.dmg$/i,
    "mac-intel": /(x64|x86_64).*\.dmg$/i,
    "windows": /setup\.exe$/i,
  };

  // Put the visitor's own system first.
  const ua = navigator.userAgent;
  const mine = /Windows/i.test(ua) ? "windows" : /Mac/i.test(ua) ? "mac-arm" : null;
  if (mine) {
    const button = document.querySelector(`.dl[data-kind="${mine}"]`);
    if (button) {
      button.classList.add("mine");
      button.parentElement.prepend(button);
    }
  }

  try {
    const response = await fetch(`https://api.github.com/repos/${repo}/releases?per_page=10`, {
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) return;
    const releases = await response.json();
    const release = releases.find((r) => !r.draft && r.assets && r.assets.length > 0);
    if (!release) return;

    for (const [kind, pattern] of Object.entries(patterns)) {
      const asset = release.assets.find((a) => pattern.test(a.name));
      const button = document.querySelector(`.dl[data-kind="${kind}"]`);
      if (asset && button) button.href = asset.browser_download_url;
    }

    const note = document.getElementById("version");
    const link = note.querySelector("a");
    note.textContent = `Version ${release.tag_name.replace(/^v/, "")}. Free and open source. `;
    note.append(link, ".");
  } catch (error) {
    // Leave the fallback links in place.
  }
})();
