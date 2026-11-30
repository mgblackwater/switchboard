"use strict";

// Columns of falling binary and hex digits behind the page header.
// Purely decorative: it is hidden from assistive technology, pauses when
// the tab is in the background, and draws a single still frame for anyone
// who has asked their system to reduce motion.
(function () {
  const canvas = document.getElementById("rain");
  if (!canvas || !canvas.getContext) return;
  const ctx = canvas.getContext("2d");
  const GLYPHS = "0101010011ABCDEF0123456789";
  const SIZE = 16;
  const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  let columns = [];
  let width = 0;
  let height = 0;

  function resize() {
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    width = canvas.clientWidth;
    height = canvas.clientHeight;
    canvas.width = Math.floor(width * ratio);
    canvas.height = Math.floor(height * ratio);
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.font = `${SIZE}px ui-monospace, Menlo, Consolas, monospace`;
    const count = Math.ceil(width / SIZE);
    // Start each column at a random height so they do not fall in a line.
    columns = Array.from({ length: count }, () => Math.floor(Math.random() * (height / SIZE)));
    ctx.fillStyle = "#1c2128";
    ctx.fillRect(0, 0, width, height);
  }

  function step() {
    // A translucent wash each frame is what leaves the fading trails.
    ctx.fillStyle = "rgba(28, 33, 40, 0.1)";
    ctx.fillRect(0, 0, width, height);
    for (let i = 0; i < columns.length; i++) {
      const glyph = GLYPHS[Math.floor(Math.random() * GLYPHS.length)];
      const y = columns[i] * SIZE;
      ctx.fillStyle = Math.random() < 0.06 ? "#d7ffe4" : "#2bff76";
      ctx.fillText(glyph, i * SIZE, y);
      columns[i] = y > height && Math.random() > 0.975 ? 0 : columns[i] + 1;
    }
  }

  resize();
  window.addEventListener("resize", resize);

  if (still) {
    for (let i = 0; i < 40; i++) step();
    return;
  }

  let last = 0;
  function loop(now) {
    if (!document.hidden && now - last > 70) {
      step();
      last = now;
    }
    requestAnimationFrame(loop);
  }
  requestAnimationFrame(loop);
})();
