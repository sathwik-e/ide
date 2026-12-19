// Fills in download links from the latest GitHub release, picks the visitor's
// platform, and wires up the install tabs and copy buttons. Without JavaScript
// every link still goes to the Releases page.
(function () {
  "use strict";

  var REPO = "sathwik-e/ide";

  function platform() {
    var p = ((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "").toLowerCase();
    var ua = navigator.userAgent.toLowerCase();
    if (/iphone|ipad|android/.test(ua)) return "mobile";
    if (p.indexOf("mac") === 0 || /mac os x/.test(ua)) return "mac";
    if (p.indexOf("win") === 0 || /windows/.test(ua)) return "win";
    if (/linux|x11/.test(p + " " + ua)) return "linux";
    return "other";
  }

  // Tabs
  var tabs = Array.prototype.slice.call(document.querySelectorAll('[role="tab"]'));
  function select(tab, focus) {
    tabs.forEach(function (t) {
      var on = t === tab;
      t.setAttribute("aria-selected", on ? "true" : "false");
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
    });
    if (focus) tab.focus();
  }
  tabs.forEach(function (tab, i) {
    tab.addEventListener("click", function () { select(tab, false); });
    tab.addEventListener("keydown", function (e) {
      var next = null;
      if (e.key === "ArrowRight") next = tabs[(i + 1) % tabs.length];
      if (e.key === "ArrowLeft") next = tabs[(i - 1 + tabs.length) % tabs.length];
      if (next) { e.preventDefault(); select(next, true); }
    });
  });

  var os = platform();
  var tabFor = { mac: "tab-mac", win: "tab-win", linux: "tab-linux" };
  if (tabFor[os]) select(document.getElementById(tabFor[os]), false);

  // Shortcuts are written for the Mac; Windows and Linux use Ctrl, Alt, Shift.
  if (os === "win" || os === "linux") {
    document.querySelectorAll("kbd[data-pc]").forEach(function (k) {
      k.textContent = k.getAttribute("data-pc").split(" ").join("+");
    });
    var note = document.getElementById("keys-note");
    if (note) note.textContent = "Shortcuts shown for " + (os === "win" ? "Windows" : "Linux");
  }

  // Copy buttons
  document.querySelectorAll(".copy").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var text = btn.parentNode.querySelector("code").textContent;
      var done = function () {
        btn.textContent = "Copied";
        setTimeout(function () { btn.textContent = "Copy"; }, 1600);
      };
      if (navigator.clipboard && window.isSecureContext) {
        navigator.clipboard.writeText(text).then(done, function () {});
      } else {
        var ta = document.createElement("textarea");
        ta.value = text; document.body.appendChild(ta); ta.select();
        try { document.execCommand("copy"); done(); } catch (e) {}
        ta.remove();
      }
    });
  });

  // Primary button: the right file for this platform.
  var primary = document.getElementById("primary-download");
  var labels = { mac: "Download for macOS", win: "Download for Windows", linux: "Install on Linux" };
  if (os === "linux") primary.href = "#install";
  if (labels[os]) primary.textContent = labels[os];

  function apply(release) {
    var version = (release.tag_name || "").replace(/^v/, "");
    var assets = {};
    (release.assets || []).forEach(function (a) { assets[a.name] = a.browser_download_url; });
    var url = function (suffix) { return assets["QStar-" + version + "-" + suffix] || null; };

    document.querySelectorAll("a.dl").forEach(function (a) {
      var u = url(a.getAttribute("data-asset"));
      if (u) a.href = u;
    });
    var file = { mac: "macos-universal.zip", win: "windows-x64-setup.exe" }[os];
    if (file && url(file)) primary.href = url(file);

    if (version) {
      document.getElementById("foot-version").textContent = "v" + version;
      var meta = document.getElementById("release-meta");
      meta.textContent = "v" + version + " · " + meta.textContent;
    }
  }

  if (window.fetch) {
    fetch("https://api.github.com/repos/" + REPO + "/releases/latest", { headers: { Accept: "application/vnd.github+json" } })
      .then(function (r) { return r.ok ? r.json() : Promise.reject(r.status); })
      .then(apply)
      .catch(function () { /* links already point at the Releases page */ });
  }
})();
