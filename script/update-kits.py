#!/usr/bin/env python3
"""Bring src/kits/ up to date: the versions QStar's one-click language setup
installs, with each download's address, size and checksum as its publisher
states them. Reads version lists only, never the downloads themselves.

    python3 script/update-kits.py      then review the diff and commit it

Needs npm on PATH (for package-lock.json, which holds npm's own checksums).
"""
import concurrent.futures, hashlib, json, os, re, shutil, subprocess, tempfile, tomllib, urllib.request

HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src", "kits")
SYSTEMS = ["macos-aarch64", "macos-x86_64", "linux-x86_64", "windows-x86_64"]
NPM = ["@vtsls/language-server", "vscode-langservers-extracted", "bash-language-server", "yaml-language-server", "svelte-language-server", "prettier", "tsx", "pnpm", "yarn"]
DOTNET = "10.0"
PIP = ["basedpyright", "nodejs-wheel-binaries", "ruff", "debugpy"]


def get(url, method="GET"):
    request = urllib.request.Request(url, method=method, headers={"User-Agent": "kit-check"})
    with urllib.request.urlopen(request, timeout=60) as r:
        return int(r.headers["Content-Length"]) if method == "HEAD" else r.read()


def size(url):
    """The registry leaves the length out of some answers to HEAD."""
    request = urllib.request.Request(url, headers={"User-Agent": "kit-check", "Range": "bytes=0-0"})
    with urllib.request.urlopen(request, timeout=60) as r:
        return int((r.headers["Content-Range"] or "/0").split("/")[1]) or int(r.headers["Content-Length"] or 0)


def js(url):
    return json.loads(get(url))


def pick(systems, make):
    return {s: make(name) for s, name in zip(SYSTEMS, systems)}


def github(repo, names):
    release = js(f"https://api.github.com/repos/{repo}/releases/latest")
    version = release["tag_name"]
    assets = {a["name"]: a for a in release["assets"]}

    def one(name):
        a = assets[name.format(v=version.lstrip("v"), tag=version)]
        assert a["digest"].startswith("sha256:")
        return [{"url": a["browser_download_url"], "sha256": a["digest"][7:], "size": a["size"]}]

    return version.lstrip("v"), one


def node():
    version = next(v["version"] for v in js("https://nodejs.org/dist/index.json") if v["lts"])
    base = f"https://nodejs.org/dist/{version}/"
    sums = dict(reversed(l.split()) for l in get(base + "SHASUMS256.txt").decode().splitlines())
    files = [f"node-{version}-{s}" for s in ("darwin-arm64.tar.gz", "darwin-x64.tar.gz", "linux-x64.tar.gz", "win-x64.zip")]
    return version[1:], pick(files, lambda f: [{"url": base + f, "sha256": sums[f], "size": get(base + f, "HEAD")}])


def python():
    release = js("https://api.github.com/repos/astral-sh/python-build-standalone/releases/latest")
    found, version = {}, None
    for s, triple in zip(SYSTEMS, ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc")):
        # 3.13: the newest series nearly every package has wheels for.
        a = next(a for a in release["assets"] if re.fullmatch(rf"cpython-3\.13\.\d+\+\d+-{triple}-install_only_stripped\.tar\.gz", a["name"]))
        version = a["name"].split("-")[1]
        found[s] = [{"url": a["browser_download_url"], "sha256": a["digest"][7:], "size": a["size"]}]
    return version, found


def go():
    newest = js("https://go.dev/dl/?mode=json")[0]
    files = {f["filename"]: f for f in newest["files"]}
    names = [f"{newest['version']}.{s}" for s in ("darwin-arm64.tar.gz", "darwin-amd64.tar.gz", "linux-amd64.tar.gz", "windows-amd64.zip")]
    return newest["version"][2:], pick(names, lambda n: [{"url": "https://go.dev/dl/" + n, "sha256": files[n]["sha256"], "size": files[n]["size"]}])


def java():
    all_ = js("https://api.adoptium.net/v3/assets/latest/25/hotspot?image_type=jdk&vendor=eclipse")
    found, version = {}, None
    for s, (system, arch) in zip(SYSTEMS, (("mac", "aarch64"), ("mac", "x64"), ("linux", "x64"), ("windows", "x64"))):
        a = next(a for a in all_ if a["binary"]["os"] == system and a["binary"]["architecture"] == arch)
        p = a["binary"]["package"]
        version = a["version"]["openjdk_version"].split("-")[0]
        found[s] = [{"url": p["link"], "sha256": p["checksum"], "size": p["size"]}]
    return version, found


def dotnet():
    sdk = js("https://builds.dotnet.microsoft.com/dotnet/release-metadata/%s/releases.json" % DOTNET)["releases"][0]["sdk"]
    files = {f["name"]: f for f in sdk["files"]}
    names = ["dotnet-sdk-osx-arm64.tar.gz", "dotnet-sdk-osx-x64.tar.gz", "dotnet-sdk-linux-x64.tar.gz", "dotnet-sdk-win-x64.zip"]
    return sdk["version"], pick(names, lambda n: [{"url": files[n]["url"], "sha512": files[n]["hash"].lower(), "size": get(files[n]["url"], "HEAD")}])


def csharp_ls():
    # The newest that runs on the SDK above: later ones need a later .NET.
    for version in reversed(js("https://api.nuget.org/v3-flatcontainer/csharp-ls/index.json")["versions"]):
        entry = js(js(f"https://api.nuget.org/v3/registration5-semver1/csharp-ls/{version}.json")["catalogEntry"])
        if any(p["fullName"].startswith(f"tools/net{DOTNET}/") for p in entry["packageEntries"]):
            break
    else:
        raise SystemExit(f"no csharp-ls for .NET {DOTNET}")
    url = f"https://api.nuget.org/v3-flatcontainer/csharp-ls/{version}/csharp-ls.{version}.nupkg"
    assert entry["packageHashAlgorithm"] == "SHA512"
    import base64
    f = {"url": url, "sha512": base64.b64decode(entry["packageHash"]).hex(), "size": entry["packageSize"]}
    return version, {s: [f] for s in SYSTEMS}


def rust():
    m = tomllib.loads(get("https://static.rust-lang.org/dist/channel-rust-stable.toml").decode())
    version = m["pkg"]["rust"]["version"].split()[0]
    found = {}
    for s, triple in zip(SYSTEMS, ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu")):
        parts = ["rustc", "cargo", "rust-std", "rustfmt-preview", "clippy-preview", "rust-analyzer-preview", "rust-src"]
        # The gnu toolchain brings its own linker: no Visual Studio needed.
        parts += ["rust-mingw"] if "windows" in s else []
        found[s] = []
        for p in parts:
            targets = m["pkg"][p]["target"]
            t = targets.get(triple) or targets["*"]
            found[s].append({"url": t["url"], "sha256": t["hash"], "size": get(t["url"], "HEAD")})
    return version, found


def winlibs():
    for r in js("https://api.github.com/repos/brechtsanders/winlibs_mingw/releases?per_page=30"):
        for a in r["assets"]:
            if not r["prerelease"] and re.fullmatch(r"winlibs-x86_64-posix-seh-gcc-[\d.]+-llvm-[\d.]+-mingw-w64ucrt-.*\.zip", a["name"]):
                return a["name"].split("gcc-")[1].split("-")[0], {"windows-x86_64": [{"url": a["browser_download_url"], "sha256": a["digest"][7:], "size": a["size"]}]}
    raise SystemExit("no WinLibs release")


def powershell():
    version, one = github("PowerShell/PowerShell", None)
    return version, pick(["powershell-{v}-osx-arm64.tar.gz", "powershell-{v}-osx-x64.tar.gz", "powershell-{v}-linux-x64.tar.gz", "PowerShell-{v}-win-x64.zip"], one)


def lua_ls():
    version, one = github("LuaLS/lua-language-server", None)
    return version, pick(["lua-language-server-{v}-darwin-arm64.tar.gz", "lua-language-server-{v}-darwin-x64.tar.gz", "lua-language-server-{v}-linux-x64.tar.gz", "lua-language-server-{v}-win32-x64.zip"], one)


def go_tool(module):
    escaped = re.sub("[A-Z]", lambda c: "!" + c[0].lower(), module)
    return js(f"https://proxy.golang.org/{escaped}/@latest")["Version"]


def npm():
    package = {"name": "qstar-node-tools", "private": True, "license": "UNLICENSED", "dependencies": {}}
    for name in NPM:
        package["dependencies"][name] = js(f"https://registry.npmjs.org/{name}/latest")["version"]
    with tempfile.TemporaryDirectory() as tmp:
        with open(f"{tmp}/package.json", "w") as f:
            json.dump(package, f, indent=2)
            f.write("\n")
        subprocess.run(["npm", "install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund", "--cache", f"{tmp}/cache"], cwd=tmp, check=True)
        for name in ("package.json", "package-lock.json"):
            shutil.copy(f"{tmp}/{name}", f"{HERE}/{name}")
    packages = json.load(open(f"{HERE}/package-lock.json"))["packages"]
    for path, p in packages.items():
        assert not path or (p["integrity"].startswith("sha512-") and p["resolved"].startswith("https://registry.npmjs.org/")), path
    urls = [p["resolved"] for path, p in packages.items() if path and not p.get("os")]
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        return sum(pool.map(size, urls))


def pip():
    lines, size = ["# Made by script/update-kits.py. pip installs only files with these checksums."], 0
    for name in PIP:
        p = js(f"https://pypi.org/pypi/{name}/json")
        wheels = [u for u in p["urls"] if u["packagetype"] == "bdist_wheel"]
        size += max((u["size"] for u in wheels if "macosx" in u["filename"] or "none-any" in u["filename"]), default=0)
        lines.append(f"{name}=={p['info']['version']} \\\n" + " \\\n".join(f"    --hash=sha256:{h}" for h in sorted(u["digests"]["sha256"] for u in wheels)))
    with open(f"{HERE}/requirements.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    return size


makers = {"node": node, "python": python, "go": go, "java": java, "dotnet": dotnet, "csharp-ls": csharp_ls, "rust": rust, "winlibs": winlibs, "powershell": powershell, "lua-ls": lua_ls}
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    jobs = {k: pool.submit(f) for k, f in makers.items()}
    sizes = {"npm": pool.submit(npm), "pip": pool.submit(pip)}
    out = {
        "parts": {k: dict(zip(("version", "files"), j.result())) for k, j in jobs.items()},
        "packages": {k: j.result() for k, j in sizes.items()},
        "go": {m: go_tool(m) for m in ("golang.org/x/tools/gopls", "github.com/go-delve/delve")},
    }
for name, part in out["parts"].items():
    for system, files in part["files"].items():
        for f in files:
            assert f["url"].startswith("https://") and f["size"] > 1000, (name, system)
            assert len(f.get("sha256", "")) == 64 or len(f.get("sha512", "")) == 128, (name, system)
with open(f"{HERE}/kits.json", "w") as f:
    json.dump(out, f, indent=1)
    f.write("\n")
for name, part in out["parts"].items():
    print(f"{name:12} {part['version']:16}", {s: f"{sum(f['size'] for f in fs) / 1e6:.0f} MB" for s, fs in part["files"].items()})
print(out["packages"], out["go"])
