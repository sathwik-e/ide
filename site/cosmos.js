// The page background: faint stars that twinkle slowly and drift a little as
// you scroll. Redrawn about 30 times a second at most, stopped when the tab
// is hidden, and drawn once for people who ask for reduced motion.
(function () {
  "use strict";

  var canvas = document.getElementById("cosmos");
  if (!canvas || !canvas.getContext) return;
  var ctx = canvas.getContext("2d");
  var still = window.matchMedia("(prefers-reduced-motion: reduce)");

  var W = 0, H = 0, dpr = 1, stars = [];
  var t0 = performance.now(), last = 0, running = false, raf = 0;

  function rand(a, b) { return a + Math.random() * (b - a); }

  function layout() {
    dpr = Math.min(window.devicePixelRatio || 1, 2);
    W = window.innerWidth; H = window.innerHeight;
    canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
    canvas.style.width = W + "px"; canvas.style.height = H + "px";
    var count = Math.min(420, Math.round((W * H) / 6500));
    stars = [];
    for (var i = 0; i < count; i++) {
      stars.push({
        x: Math.random() * W, y: Math.random() * H,
        z: rand(0.02, 0.12),
        s: Math.pow(Math.random(), 3) * 1.1 + 0.3,
        a: rand(0.18, 0.75),
        tw: rand(0.2, 0.9), ph: Math.random() * Math.PI * 2
      });
    }
  }

  function render(now) {
    var t = (now - t0) / 1000, scroll = window.scrollY || 0;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, H);
    for (var i = 0; i < stars.length; i++) {
      var s = stars[i];
      var y = (((s.y - scroll * s.z) % H) + H) % H;
      var a = s.a * (0.65 + 0.35 * Math.sin(t * s.tw + s.ph));
      ctx.fillStyle = "rgba(235,238,245," + a.toFixed(3) + ")";
      ctx.fillRect(s.x, y, s.s, s.s);
    }
  }

  function loop(now) {
    raf = 0;
    if (!running) return;
    if (now - last > 32) { last = now; render(now); }
    raf = requestAnimationFrame(loop);
  }
  function start() {
    if (running || document.hidden) return;
    if (still.matches) { render(t0); return; }
    running = true; raf = requestAnimationFrame(loop);
  }
  function stop() { running = false; if (raf) cancelAnimationFrame(raf); raf = 0; }

  layout(); start();
  var rt;
  window.addEventListener("resize", function () { clearTimeout(rt); rt = setTimeout(function () { layout(); render(performance.now()); }, 120); });
  window.addEventListener("scroll", function () { if (!running) render(t0); }, { passive: true });
  document.addEventListener("visibilitychange", function () { document.hidden ? stop() : start(); });
  var onChange = function () { stop(); start(); };
  if (still.addEventListener) still.addEventListener("change", onChange); else if (still.addListener) still.addListener(onChange);
})();
