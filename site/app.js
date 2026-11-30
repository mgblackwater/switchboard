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

  // 1. The app window steps through: stopped, building, running.
  const frames = [...document.querySelectorAll("#shots .frames img")];
  const steps = [...document.querySelectorAll("#shots .steps span")];
  let current = 0;
  let timer = null;
  const show = (index) => {
    current = index;
    frames.forEach((frame, i) => frame.classList.toggle("on", i === index));
    steps.forEach((step, i) => step.classList.toggle("on", i === index));
  };
  const play = () => {
    clearInterval(timer);
    if (!calm) timer = setInterval(() => show((current + 1) % frames.length), 3800);
  };
  steps.forEach((step, i) => step.addEventListener("click", () => { show(i); play(); }));
  if (frames.length > 1) play();

  // 2. Parts of the page fade in as they come into view.
  const targets = document.querySelectorAll("main .split, main section > h2, main .note, main .list li, main .term, main section > p");
  if (calm || !("IntersectionObserver" in window)) return;
  const seen = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("in");
      seen.unobserve(entry.target);
      if (entry.target.id === "term") typeTerminal(entry.target);
    }
  }, { rootMargin: "0px 0px -8% 0px", threshold: 0.1 });
  targets.forEach((node) => {
    const siblings = node.parentElement ? [...node.parentElement.children].indexOf(node) : 0;
    if (node.matches(".note, .list li")) node.style.setProperty("--d", `${Math.min(siblings, 5) * 0.07}s`);
    node.classList.add("reveal");
    seen.observe(node);
  });

  // 3. The terminal sample types its commands out, one after another.
  function typeTerminal(box) {
    const lines = box.textContent.split("\n");
    box.style.minHeight = `${box.offsetHeight}px`;
    box.textContent = "";
    const cursor = document.createElement("span");
    cursor.className = "cursor";
    const span = (cls, text) => {
      const node = document.createElement("span");
      if (cls) node.className = cls;
      node.textContent = text;
      box.insertBefore(node, cursor);
      return node;
    };
    box.append(cursor);
    const wait = (ms) => new Promise((done) => setTimeout(done, ms));
    (async () => {
      await wait(350);
      for (let i = 0; i < lines.length; i++) {
        const line = lines[i];
        const end = i < lines.length - 1 ? "\n" : "";
        if (line.startsWith("$ ")) {
          span("p", "$");
          const typed = span("", " ");
          for (const letter of line.slice(2)) {
            typed.textContent += letter;
            await wait(22 + Math.random() * 38);
          }
          typed.textContent += end;
          await wait(420);
        } else {
          span(line.startsWith("#") ? "c" : "", line + end);
          if (line) await wait(260);
        }
      }
    })();
  }
})();
