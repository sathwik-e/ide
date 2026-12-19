// Traces light around a non-spinning black hole once, off the main thread.
// For every sample on a grid around the hole it follows the photon's bent
// path (units where the event horizon radius is 1) and records:
//   - up to two crossings of the accretion disk: radius, angle and how much
//     the disk's motion and gravity shift its light (g factor),
//   - whether the ray falls in (the shadow),
//   - how close it skimmed the photon sphere (the thin bright ring).
// The page then animates the disk by looking these up, which is cheap on any
// device.
"use strict";

var R_IN = 3.0, R_OUT = 14.0;

self.onmessage = function (e) {
  var o = e.data;
  var N = o.n, ext = o.extent, F = o.focal;
  var cam = o.cam, fw = o.fwd, rt = o.right, up = o.up;
  var c1 = new Uint8Array(N * N * 4);
  var c2 = new Uint8Array(N * N * 4);
  var misc = new Uint8Array(N * N * 4);

  for (var j = 0; j < N; j++) {
    var py = ((j + 0.5) / N * 2 - 1) * ext;
    for (var i = 0; i < N; i++) {
      var px = ((i + 0.5) / N * 2 - 1) * ext;
      var dx = fw[0] * F + rt[0] * px + up[0] * py;
      var dy = fw[1] * F + rt[1] * px + up[1] * py;
      var dz = fw[2] * F + rt[2] * px + up[2] * py;
      var dl = Math.sqrt(dx * dx + dy * dy + dz * dz);
      var vx = dx / dl, vy = dy / dl, vz = dz / dl;
      var x = cam[0], y = cam[1], z = cam[2];

      var hx = y * vz - z * vy, hy = z * vx - x * vz, hz = x * vy - y * vx;
      var h2 = hx * hx + hy * hy + hz * hz;

      var r2 = x * x + y * y + z * z, r = Math.sqrt(r2);
      var k = -1.5 * h2 / (r2 * r2 * r);
      var ax = k * x, ay = k * y, az = k * z;

      var hits = 0, captured = false, minR = r;
      var o4 = (j * N + i) * 4;

      for (var s = 0; s < 700; s++) {
        var dt = r < 4 ? 0.03 * r : Math.min(1.0, 0.07 * r);
        vx += 0.5 * ax * dt; vy += 0.5 * ay * dt; vz += 0.5 * az * dt;
        var oy = y, ox = x, oz = z;
        x += vx * dt; y += vy * dt; z += vz * dt;
        r2 = x * x + y * y + z * z; r = Math.sqrt(r2);
        k = -1.5 * h2 / (r2 * r2 * r);
        ax = k * x; ay = k * y; az = k * z;
        vx += 0.5 * ax * dt; vy += 0.5 * ay * dt; vz += 0.5 * az * dt;
        if (r < minR) minR = r;

        if (oy * y < 0) {
          var f = oy / (oy - y);
          var cx = ox + (x - ox) * f, cz = oz + (z - oz) * f;
          var rr = Math.sqrt(cx * cx + cz * cz);
          if (rr >= R_IN - 0.4 && rr <= R_OUT) {
            // Orbital speed seen by a static observer, and the Doppler and
            // gravitational shift of light leaving toward the camera.
            var v = Math.min(Math.sqrt(0.5 / Math.max(rr - 1, 0.5)), 0.75);
            var ux = -cz / rr, uz = cx / rr;
            var vl = Math.sqrt(vx * vx + vy * vy + vz * vz);
            var cosT = -(ux * vx + uz * vz) / vl;
            var dop = Math.sqrt(1 - v * v) / (1 - v * cosT);
            var g = dop * Math.sqrt(Math.max(1 - 1 / rr, 0));
            var out = hits === 0 ? c1 : c2;
            var rn = 0.1 + 0.9 * Math.max(0, (rr - R_IN)) / (R_OUT - R_IN);
            out[o4] = Math.round(255 * Math.min(rn, 1));
            out[o4 + 1] = Math.round(255 * (cx / rr * 0.5 + 0.5));
            out[o4 + 2] = Math.round(255 * (cz / rr * 0.5 + 0.5));
            out[o4 + 3] = Math.round(255 * Math.min(g / 2, 1));
            hits++;
            if (hits === 2) break;
          }
        }
        if (r < 1.0) { captured = true; break; }
        if (r > 34 && (x * vx + y * vy + z * vz) > 0) break;
      }

      misc[o4] = captured ? 255 : 0;
      var ring = captured ? 0 : Math.exp(-Math.pow((minR - 1.5) / 0.09, 2));
      misc[o4 + 1] = Math.round(255 * ring);
      misc[o4 + 3] = 255;
    }
  }
  self.postMessage({ c1: c1, c2: c2, misc: misc, n: N }, [c1.buffer, c2.buffer, misc.buffer]);
};
