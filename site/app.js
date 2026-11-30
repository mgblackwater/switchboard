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
    const button = document.querySelector(`.pill[data-kind="${mine}"]`);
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
      const button = document.querySelector(`.pill[data-kind="${kind}"]`);
      if (asset && button) button.href = asset.browser_download_url;
    }

    document.getElementById("version").textContent = `Version ${release.tag_name.replace(/^v/, "")}. Free.`;
  } catch (error) {
    // Leave the fallback links in place.
  }
})();


// Movement. Everything here is skipped for people who ask their system
// for less motion, and the page reads the same without it.
(function () {
  const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.documentElement.classList.add("js");

  // 1. The rows of small cards glide sideways. Each row is doubled so the
  // loop has no visible seam.
  if (!calm) {
    for (const track of document.querySelectorAll(".track")) {
      track.append(...[...track.children].map((node) => node.cloneNode(true)));
    }
  }

  // 2. Parts of the page fade in as they come into view.
  const targets = document.querySelectorAll("main .split, main section > h2, main .note, main .list li, main .term, main section > p");
  if (calm || !("IntersectionObserver" in window)) return;
  const seen = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("in");
      seen.unobserve(entry.target);
    }
  }, { rootMargin: "0px 0px -8% 0px", threshold: 0.1 });
  targets.forEach((node) => {
    const siblings = node.parentElement ? [...node.parentElement.children].indexOf(node) : 0;
    if (node.matches(".note, .list li")) node.style.setProperty("--d", `${Math.min(siblings, 5) * 0.07}s`);
    node.classList.add("reveal");
    seen.observe(node);
  });
})();
