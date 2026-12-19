// Draws a quasar beside the headline: the supermassive black hole's
// accretion disk, bent by its gravity so the far side shows over the top and
// underneath, the shadow and photon ring, lensed background stars, and the
// two jets it fires from its poles at nearly the speed of light (the one
// leaning toward us looks brighter, as relativistic beaming makes it).
// The expensive part (tracing light paths) runs once in bh-worker.js; each
// frame only looks those paths up. Resolution drops by itself on slow
// devices, drawing stops when the hole is off screen or the tab is hidden,
// and with reduced motion it draws a single still frame.
(function () {
  "use strict";

  var canvas = document.getElementById("bh");
  var hero = document.querySelector(".hero");
  if (!canvas || !hero || !window.Worker) return;

  var gl = canvas.getContext("webgl", { alpha: true, premultipliedAlpha: true, antialias: false, powerPreference: "low-power" }) ||
           canvas.getContext("experimental-webgl", { alpha: true, premultipliedAlpha: true, antialias: false });
  if (!gl) return;

  var still = window.matchMedia("(prefers-reduced-motion: reduce)");

  // Scene, in units of the event horizon radius.
  var D = 26, ELEV = 6 * Math.PI / 180, ROLL = -0.1;

  function v3(x, y, z) { return [x, y, z]; }
  function dot(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
  function cross(a, b) { return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; }
  function norm(a) { var l = Math.sqrt(dot(a, a)); return [a[0] / l, a[1] / l, a[2] / l]; }
  function add(a, b, s) { return [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]; }

  var cam = v3(0, D * Math.sin(ELEV), -D * Math.cos(ELEV));
  var fwd = norm([-cam[0], -cam[1], -cam[2]]);
  var right0 = norm(cross([0, 1, 0], fwd));
  var up0 = cross(fwd, right0);
  var right = add(right0.map(function (c) { return c * Math.cos(ROLL); }), up0, Math.sin(ROLL));
  var up = add(up0.map(function (c) { return c * Math.cos(ROLL); }), right0, -Math.sin(ROLL));

  // Layout, in CSS pixels.
  var L = { scale: 18, mask: 420, extent: 280, grid: 360, gain: 1 };

  var VS = "attribute vec2 a; void main(){ gl_Position = vec4(a, 0.0, 1.0); }";
  var FS = [
    "#ifdef GL_FRAGMENT_PRECISION_HIGH",
    "precision highp float;",
    "#else",
    "precision mediump float;",
    "#endif",
    "uniform vec2 uRes; uniform float uCss, uTime, uMask, uExtent, uThetaE, uGain;",
    "uniform sampler2D uC1, uC2, uMisc;",
    "uniform vec2 uAxis; uniform float uUnit;",
    "uniform vec3 uBg;",
    "float h21(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }",
    "float vn(vec2 p){ vec2 i = floor(p), f = fract(p); vec2 u = f * f * (3.0 - 2.0 * f);",
    "  return mix(mix(h21(i), h21(i + vec2(1.0, 0.0)), u.x), mix(h21(i + vec2(0.0, 1.0)), h21(i + vec2(1.0, 1.0)), u.x), u.y); }",
    "float fbm(vec2 p){ float s = 0.0, a = 0.5; for (int i = 0; i < 3; i++){ s += a * vn(p); p = p * 2.03 + vec2(1.7, 9.2); a *= 0.5; } return s; }",
    "vec3 ramp(float t){",
    "  vec3 c = mix(vec3(0.42, 0.08, 0.02), vec3(1.0, 0.38, 0.08), smoothstep(0.3, 0.62, t));",
    "  c = mix(c, vec3(1.0, 0.72, 0.4), smoothstep(0.62, 0.95, t));",
    "  c = mix(c, vec3(1.0, 0.94, 0.86), smoothstep(0.95, 1.3, t));",
    "  return mix(c, vec3(0.8, 0.87, 1.0), smoothstep(1.35, 1.8, t)); }",
    "void disk(vec4 s, inout vec3 col, inout float al){",
    "  if (s.r < 0.05) return;",
    "  float rr = mix(3.0, 14.0, clamp((s.r - 0.1) / 0.9, 0.0, 1.0));",
    "  float ang = atan(s.b * 2.0 - 1.0, s.g * 2.0 - 1.0);",
    "  float g = s.a * 2.0;",
    "  float a2 = ang - 0.9 * pow(3.0 / rr, 1.5) * uTime;",
    "  vec2 q = rr * vec2(cos(a2), sin(a2));",
    "  float n = fbm(vec2(rr * 2.2, 0.0) + q * 0.3);",
    "  float m = fbm(vec2(rr * 0.7, 3.0) + q * 0.12);",
    "  float tex = 0.25 + 1.1 * n * n + 0.35 * m;",
    "  float x = 3.0 / rr;",
    "  float T = pow(x, 0.75) * pow(max(1.0 - 0.98 * sqrt(x), 0.0), 0.25) * 1.9;",
    "  float To = T * g;",
    "  float I = pow(To, 4.0) * tex * 1.7;",
    "  float edge = smoothstep(0.05, 0.15, s.r) * (1.0 - smoothstep(6.5, 11.5, rr));",
    "  float a = clamp(I * 2.2, 0.0, 0.95) * edge;",
    "  col += (1.0 - al) * ramp(To) * I * edge; al += (1.0 - al) * a; }",
    "vec3 stars(vec2 b){",
    "  vec2 cell = floor(b / 5.0); vec2 f = b - cell * 5.0;",
    "  float h = h21(cell);",
    "  if (h < 0.9925) return vec3(0.0);",
    "  vec2 c = vec2(h21(cell + 3.1), h21(cell + 7.7)) * 3.6 + 0.7;",
    "  float d = length(f - c);",
    "  float br = (h - 0.9925) / 0.0075;",
    "  float tw = 0.72 + 0.28 * sin(uTime * (0.4 + br) + h * 40.0);",
    "  return vec3(0.9, 0.93, 1.0) * (0.25 + 0.75 * br) * tw * exp(-d * d * 1.8); }",
    "vec3 jet(float s, float d){",
    "  float u = s / uUnit;",
    "  if (u < 2.2) return vec3(0.0);",
    "  float w = 0.35 + 0.075 * u;",
    "  float x = d / (uUnit * w);",
    "  if (x > 3.0) return vec3(0.0);",
    "  float turb = fbm(vec2(u * 0.55 - uTime * 2.2, x * 0.8 + 4.0));",
    "  float knots = 0.55 + 0.9 * pow(0.5 + 0.5 * sin(u * 0.9 - uTime * 3.4 + turb * 3.0), 6.0);",
    "  float core = exp(-x * x * 7.0), sheath = exp(-x * x * 1.3);",
    "  float len = smoothstep(2.2, 4.8, u) * exp(-u / 9.0);",
    "  return (vec3(0.86, 0.92, 1.0) * core * 1.5 + vec3(0.42, 0.56, 1.0) * sheath * 0.45 * (0.5 + turb)) * knots * len; }",
    "void main(){",
    "  vec2 p = (gl_FragCoord.xy - uRes * 0.5) * uCss;",
    "  float r = length(p);",
    "  if (r > uMask) { gl_FragColor = vec4(0.0); return; }",
    "  vec2 uv = p / (2.0 * uExtent) + 0.5;",
    "  vec3 col = vec3(0.0); float al = 0.0, sh = 0.0, ring = 0.0;",
    "  if (uv.x > 0.0 && uv.y > 0.0 && uv.x < 1.0 && uv.y < 1.0) {",
    "    vec4 m = texture2D(uMisc, uv); sh = m.r; ring = m.g;",
    "    disk(texture2D(uC1, uv), col, al);",
    "    disk(texture2D(uC2, uv), col, al);",
    "  }",
    "  float vis = (1.0 - al) * (1.0 - sh);",
    "  col += vis * vec3(1.0, 0.9, 0.78) * ring * 0.55;",
    "  float r2 = max(r * r, 1.0);",
    "  col += vis * stars(p - uThetaE * uThetaE * p / r2);",
    "  float along = dot(p, uAxis), across = abs(dot(p, vec2(-uAxis.y, uAxis.x)));",
    "  col += vis * vec3(1.0, 0.62, 0.32) * 0.07 * exp(-r / (uUnit * 7.0));",
    "  col += (along > 0.0 ? jet(along, across) : jet(-along, across) * 0.3 * vis);",
    "  col = (1.0 - exp(-col * 1.3)) * uGain;",
    "  float m = 1.0 - smoothstep(uMask * 0.72, uMask, r);",
    "  gl_FragColor = vec4((uBg + col) * m, m);",
    "}"
  ].join("\n");

  function shader(type, src) {
    var s = gl.createShader(type);
    gl.shaderSource(s, src); gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) { throw new Error(gl.getShaderInfoLog(s)); }
    return s;
  }
  var prog;
  try {
    prog = gl.createProgram();
    gl.attachShader(prog, shader(gl.VERTEX_SHADER, VS));
    gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
  } catch (err) { return; }
  gl.useProgram(prog);

  var buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  var aLoc = gl.getAttribLocation(prog, "a");
  gl.enableVertexAttribArray(aLoc);
  gl.vertexAttribPointer(aLoc, 2, gl.FLOAT, false, 0, 0);

  var U = {};
  ["uRes", "uCss", "uTime", "uMask", "uExtent", "uThetaE", "uGain", "uC1", "uC2", "uMisc", "uAxis", "uUnit", "uBg"].forEach(function (n) {
    U[n] = gl.getUniformLocation(prog, n);
  });
  gl.uniform3f(U.uBg, 6 / 255, 7 / 255, 9 / 255);
  gl.uniform1i(U.uC1, 0); gl.uniform1i(U.uC2, 1); gl.uniform1i(U.uMisc, 2);

  var texs = [gl.createTexture(), gl.createTexture(), gl.createTexture()];
  function upload(unit, data, n) {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, texs[unit]);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, n, n, 0, gl.RGBA, gl.UNSIGNED_BYTE, data);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  }

  var quality = 1, ready = false, running = false, visible = true, raf = 0;
  var t0 = performance.now(), lastStamp = 0, slowFrames = 0, sampled = 0;
  var dprCap = 1.5;

  function focal() { return L.scale * D; }

  function layout() {
    var W = window.innerWidth;
    var wide = W >= 900;
    L.scale = wide ? Math.max(11, Math.min(17, W * 0.0112)) : 9;
    L.mask = Math.round(L.scale * 22);
    L.extent = L.scale * 15;
    L.grid = wide ? 480 : 300;
    L.gain = wide ? 1 : 0.7;
    var heroTop = hero.getBoundingClientRect().top + window.scrollY;
    var cx = wide ? W * 0.785 : W - 30;
    var cy = wide ? 330 : 150;
    var size = L.mask * 2;
    canvas.style.width = size + "px";
    canvas.style.height = size + "px";
    canvas.style.left = (cx - L.mask) + "px";
    canvas.style.top = (cy - heroTop - L.mask) + "px";
    resize();
  }

  function resize() {
    var px = Math.min(window.devicePixelRatio || 1, dprCap) * quality;
    var n = Math.round(L.mask * 2 * px);
    if (canvas.width !== n) { canvas.width = n; canvas.height = n; }
    gl.viewport(0, 0, n, n);
    gl.uniform2f(U.uRes, n, n);
    gl.uniform1f(U.uCss, (L.mask * 2) / n);
    gl.uniform1f(U.uMask, L.mask);
    gl.uniform1f(U.uExtent, L.extent);
    gl.uniform1f(U.uGain, L.gain);
    // Einstein radius for very distant stars: sqrt(2 r_s / D), in pixels.
    gl.uniform1f(U.uThetaE, focal() * Math.sqrt(2 / D));
    axis();
  }

  function project(p) {
    var v = [p[0] - cam[0], p[1] - cam[1], p[2] - cam[2]];
    var z = dot(v, fwd);
    var F = focal();
    return [F * dot(v, right) / z, F * dot(v, up) / z, z];
  }

  // The spin axis on screen, pointing at the jet that leans toward us.
  function axis() {
    var c = project([0, 0, 0]), top = project([0, 10, 0]);
    var dx = top[0] - c[0], dy = top[1] - c[1], l = Math.sqrt(dx * dx + dy * dy);
    gl.uniform2f(U.uAxis, dx / l, dy / l);
    gl.uniform1f(U.uUnit, L.scale);
  }

  function draw(t) {
    gl.uniform1f(U.uTime, t);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  function frame(now) {
    raf = 0;
    if (!running) return;
    // Keep frames under ~22 ms: lower the resolution a step if they aren't.
    if (lastStamp) {
      var dt = now - lastStamp;
      if (dt < 200) { sampled++; if (dt > 24) slowFrames++; }
      if (sampled >= 45) {
        if (slowFrames > 15 && quality > 0.5) { quality = Math.max(0.5, quality - 0.15); resize(); }
        sampled = 0; slowFrames = 0;
      }
    }
    lastStamp = now;
    draw((now - t0) / 1000);
    raf = requestAnimationFrame(frame);
  }

  function start() {
    if (!ready) return;
    if (still.matches) { running = false; draw(26); return; }
    if (running || document.hidden || !visible) return;
    running = true; lastStamp = 0;
    raf = requestAnimationFrame(frame);
  }
  function stop() { running = false; if (raf) cancelAnimationFrame(raf); raf = 0; }

  layout();

  var worker = new Worker("/bh-worker.js");
  worker.onmessage = function (e) {
    var d = e.data;
    upload(0, d.c1, d.n); upload(1, d.c2, d.n); upload(2, d.misc, d.n);
    worker.terminate();
    ready = true;
    start();
    canvas.classList.add("on");
  };
  worker.onerror = function () { canvas.remove(); };
  worker.postMessage({ n: L.grid, extent: L.extent, focal: focal(), cam: cam, fwd: fwd, right: right, up: up });

  // The traced paths are stored in units of the view angle, so a new size
  // only needs a new layout, never a new trace.
  var rt;
  window.addEventListener("resize", function () {
    clearTimeout(rt);
    rt = setTimeout(function () {
      layout();
      if (ready && !running) draw(still.matches ? 26 : (performance.now() - t0) / 1000);
    }, 150);
  });

  if ("IntersectionObserver" in window) {
    new IntersectionObserver(function (entries) {
      visible = entries[0].isIntersecting;
      visible ? start() : stop();
    }).observe(canvas);
  }
  document.addEventListener("visibilitychange", function () { document.hidden ? stop() : start(); });
  var onMotion = function () { stop(); start(); };
  if (still.addEventListener) still.addEventListener("change", onMotion); else if (still.addListener) still.addListener(onMotion);
  canvas.addEventListener("webglcontextlost", function (e) { e.preventDefault(); stop(); canvas.remove(); });
})();
