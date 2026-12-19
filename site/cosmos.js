// The background: a field of faint stars, and near the top of the page a
// black hole with a turning accretion disk and a quasar slowly orbiting it.
// Stars close to the hole are pushed outward, the way its gravity bends their
// light. Everything stays dim and slow, sits behind the content, stops when
// the tab is hidden, and holds still for people who ask for reduced motion.
(function () {
  "use strict";

  var canvas = document.getElementById("cosmos");
  if (!canvas || !canvas.getContext) return;
  var ctx = canvas.getContext("2d");
  var still = window.matchMedia("(prefers-reduced-motion: reduce)");

  var W = 0, H = 0, dpr = 1;
  var stars = [], disk = [];
  var hole = { x: 0, y: 0, r: 40, pageY: 0 };
  var t0 = performance.now();
  var running = false, frame = 0;

  function rand(a, b) { return a + Math.random() * (b - a); }

  function layout() {
    dpr = Math.min(window.devicePixelRatio || 1, 2);
    W = window.innerWidth;
    H = window.innerHeight;
    canvas.width = Math.round(W * dpr);
    canvas.height = Math.round(H * dpr);
    canvas.style.width = W + "px";
    canvas.style.height = H + "px";

    var wide = W >= 900;
    hole.r = wide ? Math.min(46, W * 0.032) : 26;
    hole.x = wide ? W * 0.77 : W - 56;
    hole.pageY = wide ? 330 : 120;

    var count = Math.round((W * H) / 7000);
    stars = [];
    for (var i = 0; i < count; i++) {
      stars.push({
        x: Math.random() * W,
        y: Math.random() * H,
        z: rand(0.02, 0.12),          // how much it drifts when scrolling
        s: Math.pow(Math.random(), 3) * 1.1 + 0.25,
        a: rand(0.18, 0.75),
        tw: rand(0.2, 0.9),           // twinkle speed
        ph: Math.random() * Math.PI * 2
      });
    }

    disk = [];
    for (var j = 0; j < 1400; j++) {
      var rr = hole.r * (1.45 + Math.pow(Math.random(), 1.8) * 2.6);
      disk.push({ r: rr, th: Math.random() * Math.PI * 2, s: rand(0.5, 1.4), a: rand(0.25, 0.9) });
    }
  }

  var TILT = 0.24;                 // how flat the disk looks: 0 edge-on, 1 face-on
  function project(r, th) { return [hole.x + r * Math.cos(th), hole.y + r * Math.sin(th) * TILT]; }

  function drawStars(t, scroll) {
    var lens = hole.r * 7, lens2 = lens * lens;
    for (var i = 0; i < stars.length; i++) {
      var s = stars[i];
      var y = s.y - scroll * s.z;
      y = ((y % H) + H) % H;
      var x = s.x;
      var dx = x - hole.x, dy = y - hole.y, d2 = dx * dx + dy * dy;
      if (d2 < lens2) {
        var d = Math.sqrt(d2) || 1;
        if (d < hole.r * 1.15) continue;            // behind the shadow
        var push = (hole.r * hole.r * 1.4) / d;      // light bent around the hole
        x += (dx / d) * push; y += (dy / d) * push;
      }
      var a = s.a * (0.65 + 0.35 * Math.sin(t * s.tw + s.ph));
      ctx.fillStyle = "rgba(235,238,245," + a.toFixed(3) + ")";
      ctx.fillRect(x, y, s.s, s.s);
    }
  }

  function drawBand(front) {
    var r = hole.r;
    ctx.save();
    ctx.beginPath();
    if (front) ctx.rect(hole.x - r * 5, hole.y, r * 10, r * 3);
    else ctx.rect(hole.x - r * 5, hole.y - r * 3, r * 10, r * 3);
    ctx.clip();
    ctx.translate(hole.x, hole.y);
    ctx.scale(1, TILT);
    var g = ctx.createRadialGradient(0, 0, r * 1.3, 0, 0, r * 4.1);
    g.addColorStop(0, "rgba(255,236,214,0)");
    g.addColorStop(0.08, "rgba(255,236,214,0.26)");
    g.addColorStop(0.3, "rgba(255,228,200,0.12)");
    g.addColorStop(1, "rgba(255,228,200,0)");
    ctx.globalCompositeOperation = "lighter";
    ctx.fillStyle = g;
    ctx.beginPath(); ctx.arc(0, 0, r * 4.1, 0, Math.PI * 2); ctx.fill();
    ctx.restore();
  }

  function drawDisk(t, front) {
    drawBand(front);
    ctx.globalCompositeOperation = "lighter";
    for (var i = 0; i < disk.length; i++) {
      var p = disk[i];
      // Keplerian: the inner disk turns faster.
      var th = p.th + t * 0.9 * Math.pow(hole.r / p.r, 1.5);
      var sin = Math.sin(th);
      if ((sin > 0) !== front) continue;
      var xy = project(p.r, th);
      var beam = 0.7 + 0.3 * Math.cos(th + 0.4);   // the side coming toward us is brighter
      var heat = Math.max(0, 1 - (p.r - hole.r * 1.45) / (hole.r * 2.6));
      var a = p.a * beam * (0.2 + 0.8 * heat) * 0.6;
      ctx.fillStyle = "rgba(255," + Math.round(226 + 24 * heat) + "," + Math.round(190 + 55 * heat) + "," + a.toFixed(3) + ")";
      ctx.fillRect(xy[0], xy[1], p.s, p.s);
    }
    ctx.globalCompositeOperation = "source-over";
  }

  function drawHole() {
    var r = hole.r;
    // A faint glow, flattened like the disk.
    ctx.save();
    ctx.translate(hole.x, hole.y); ctx.scale(1, 0.55);
    var g = ctx.createRadialGradient(0, 0, r, 0, 0, r * 3.2);
    g.addColorStop(0, "rgba(255,236,210,0.06)");
    g.addColorStop(1, "rgba(255,236,210,0)");
    ctx.fillStyle = g;
    ctx.beginPath(); ctx.arc(0, 0, r * 3.2, 0, Math.PI * 2); ctx.fill();
    ctx.restore();

    // The far side of the disk, bent over the top (and, fainter, under the
    // bottom) by the hole's gravity.
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    ctx.lineCap = "round";
    ctx.lineWidth = r * 0.22;
    ctx.strokeStyle = "rgba(255,232,205,0.16)";
    ctx.beginPath(); ctx.ellipse(hole.x, hole.y, r * 1.42, r * 1.3, 0, Math.PI * 1.05, Math.PI * 1.95); ctx.stroke();
    ctx.lineWidth = r * 0.1;
    ctx.strokeStyle = "rgba(255,232,205,0.07)";
    ctx.beginPath(); ctx.ellipse(hole.x, hole.y, r * 1.3, r * 1.18, 0, Math.PI * 0.12, Math.PI * 0.88); ctx.stroke();
    ctx.restore();

    // Photon ring and shadow.
    ctx.beginPath(); ctx.arc(hole.x, hole.y, r * 1.06, 0, Math.PI * 2);
    ctx.strokeStyle = "rgba(255,240,222,0.55)"; ctx.lineWidth = 1.2; ctx.stroke();
    ctx.beginPath(); ctx.arc(hole.x, hole.y, r, 0, Math.PI * 2);
    ctx.fillStyle = "#000"; ctx.fill();
  }

  function quasarAt(t) {
    var orbit = hole.r * (W >= 900 ? 5.2 : 4);
    var th = t * 0.11 + 2.2;                         // one lap a minute or so
    var xy = [hole.x + orbit * Math.cos(th), hole.y + orbit * Math.sin(th) * 0.32];
    return { x: xy[0], y: xy[1], behind: Math.sin(th) < 0, depth: Math.sin(th) };
  }

  function drawQuasar(t, q) {
    var size = (W >= 900 ? 1 : 0.7) * (0.85 + 0.15 * q.depth);
    var dim = q.behind ? 0.7 : 1;
    // Its jets: two thin beams that slowly precess.
    var ang = -1.2 + 0.25 * Math.sin(t * 0.07);
    var len = 46 * size;
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    ctx.translate(q.x, q.y); ctx.rotate(ang);
    for (var k = -1; k <= 1; k += 2) {
      var jg = ctx.createLinearGradient(0, 0, 0, k * len);
      jg.addColorStop(0, "rgba(190,215,255," + (0.42 * dim).toFixed(3) + ")");
      jg.addColorStop(1, "rgba(190,215,255,0)");
      ctx.fillStyle = jg;
      ctx.beginPath(); ctx.moveTo(-1.1 * size, 0); ctx.lineTo(1.1 * size, 0); ctx.lineTo(0.2, k * len); ctx.lineTo(-0.2, k * len); ctx.closePath(); ctx.fill();
    }
    ctx.restore();
    // Core and halo.
    var hg = ctx.createRadialGradient(q.x, q.y, 0, q.x, q.y, 14 * size);
    hg.addColorStop(0, "rgba(225,235,255," + (0.55 * dim).toFixed(3) + ")");
    hg.addColorStop(1, "rgba(225,235,255,0)");
    ctx.fillStyle = hg;
    ctx.beginPath(); ctx.arc(q.x, q.y, 14 * size, 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "rgba(255,255,255," + (0.95 * dim).toFixed(3) + ")";
    ctx.beginPath(); ctx.arc(q.x, q.y, 1.6 * size, 0, Math.PI * 2); ctx.fill();
  }

  function render(now) {
    var t = (now - t0) / 1000;
    var scroll = window.scrollY || 0;
    hole.y = hole.pageY - scroll * 0.8;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, H);
    drawStars(t, scroll);

    if (hole.y > -hole.r * 8) {
      ctx.globalAlpha = W >= 900 ? 1 : 0.7;
      var q = quasarAt(t);
      if (q.behind) drawQuasar(t, q);
      drawDisk(t, false);
      drawHole();
      drawDisk(t, true);
      if (!q.behind) drawQuasar(t, q);
      ctx.globalAlpha = 1;
    }
  }

  function loop(now) {
    render(now);
    frame = running ? requestAnimationFrame(loop) : 0;
  }

  function start() {
    if (running || document.hidden) return;
    if (still.matches) { render(t0 + 20000); return; }
    running = true;
    frame = requestAnimationFrame(loop);
  }
  function stop() { running = false; if (frame) cancelAnimationFrame(frame); frame = 0; }

  layout();
  start();

  var resizeTimer;
  window.addEventListener("resize", function () {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(function () { layout(); if (!running) render(t0 + 20000); }, 120);
  });
  window.addEventListener("scroll", function () { if (!running) render(t0 + 20000); }, { passive: true });
  document.addEventListener("visibilitychange", function () { document.hidden ? stop() : start(); });
  var onChange = function () { stop(); start(); };
  if (still.addEventListener) still.addEventListener("change", onChange); else if (still.addListener) still.addListener(onChange);
})();
