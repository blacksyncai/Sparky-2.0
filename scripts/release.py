"""Gate Hover releases on consistent versions, fresh main and verified files."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tomllib

REPO = "promptadvisers/hover"
NAMES = ("Sparky-macOS.dmg", "Sparky-Windows-x64-setup.exe", "Sparky-Windows-arm64-setup.exe")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def version(value):
    require(re.fullmatch(r"(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){2}", value),
            "Expected a stable three-part version")
    return tuple(map(int, value.split(".")))


def manifest():
    read = lambda path: json.loads(Path(path).read_text())
    npm = read("package-lock.json")
    cargo = tomllib.loads(Path("src-rust/Cargo.lock").read_text())["package"]
    locked = [p["version"] for p in cargo if p["name"] == "reflexdesk"]
    v = read("package.json")["version"]
    version(v)
    require(locked == [v] and all(x == v for x in [
        npm["version"], npm["packages"][""]["version"], read("src-rust/tauri.conf.json")["version"],
        tomllib.loads(Path("src-rust/Cargo.toml").read_text())["package"]["version"]
    ]), "Release versions disagree")
    return v


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True).strip()


def current():
    return gh("api", f"repos/{REPO}/commits/main", "--jq", ".sha") == os.environ["GITHUB_SHA"]


def eligible(v):
    # Check every page. Never reuse a tag or move latest backwards.
    tags = gh("api", "--paginate", f"repos/{REPO}/tags?per_page=100", "--jq", ".[].name").splitlines()
    drafts = gh("api", "--paginate", f"repos/{REPO}/releases?per_page=100", "--jq",
                ".[] | select(.draft) | .tag_name").splitlines()
    require("v" + v not in drafts, "A draft already exists. Inspect it before retrying.")
    return current() and all(version(t[1:]) < version(v) for t in tags if re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", t))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verified(folder, filename):
    root = Path("incoming") / folder / "release"
    file = root / filename
    lines = (root / "SHA256SUMS").read_text().splitlines()
    matches = [line[:64] for line in lines if line[64:] in ("  " + filename, "  ./" + filename)]
    require(file.is_file() and not file.is_symlink() and file.stat().st_size > 1000000
            and matches == [digest(file)], f"Missing or mismatched file: {filename}")
    return file


def prepare(v, mac, windows):
    out = Path("publish")
    out.mkdir()
    mac_dir = "signed-mac" if mac else "desktop-macOS-universal"
    shutil.copyfile(verified(mac_dir, NAMES[0]), out / NAMES[0])
    for arch, name in zip(["x64", "arm64"], NAMES[1:]):
        folder = ("signed-" if windows else "desktop-Windows-") + arch
        shutil.copyfile(verified(folder, f"Sparky_{v}_{arch}-setup.exe"), out / name)
    (out / "SHA256SUMS").write_text("".join(f"{digest(out / n)}  {n}\n" for n in NAMES))
    apple = "Signed with Developer ID and notarized by Apple." if mac else "No Apple Developer ID signature or notarization. Gatekeeper may block opening."
    ms = "Publisher signed with Microsoft Artifact Signing." if windows else "No publisher signature. Windows may show an unknown publisher warning."
    notes = f"""## Download Hover {v}

- **Mac** (macOS 14+, Apple silicon and Intel) · [Disk image](https://github.com/{REPO}/releases/download/v{v}/{NAMES[0]}). Open the DMG and drag Hover to Applications. {apple}
- **Windows 10 or 11** (experimental) · [Intel or AMD x64](https://github.com/{REPO}/releases/download/v{v}/{NAMES[1]}) · [ARM64](https://github.com/{REPO}/releases/download/v{v}/{NAMES[2]}). Run the installer for your processor. {ms}

[What's changed](https://github.com/{REPO}/blob/v{v}/CHANGELOG.md) · [First steps](https://github.com/{REPO}/blob/v{v}/START-HERE.md) · [Verify a download](https://github.com/{REPO}/blob/v{v}/docs/RELEASES.md#verify-a-download)

SHA256SUMS lists file hashes. GitHub attestations verify build origin. Publisher signing is listed separately above. If your system blocks installation, keep its protections enabled and use the [source instructions](https://github.com/{REPO}/blob/v{v}/README.md#build-from-source).
"""
    Path("release-notes.md").write_text(notes)


def publish(v):
    require(eligible(v), "A newer push or version superseded this release")
    out = Path("publish")
    files = [out / name for name in (*NAMES, "SHA256SUMS")]
    tag = "v" + v
    sha = os.environ["GITHUB_SHA"]
    gh("release", "create", tag, "--repo", REPO, "--target", sha, "--draft",
       "--title", "Hover " + v, "--notes-file", "release-notes.md", *map(str, files))
    draft_id = gh("release", "view", tag, "--repo", REPO, "--json", "databaseId", "--jq", ".databaseId")
    require(draft_id.isdecimal(), "Missing draft")
    row = json.loads(gh("api", f"repos/{REPO}/releases/{draft_id}"))
    wanted = {f.name: "sha256:" + digest(f) for f in files}
    require(row["draft"] and row["target_commitish"] == sha and len(row["assets"]) == len(files)
            and {a["name"]: a["digest"] for a in row["assets"]} == wanted, "Review draft assets")
    require(current(), "Main changed during upload. Inspect the draft.")
    gh("release", "edit", tag, "--repo", REPO, "--draft=false", "--latest")
    require(gh("api", f"repos/{REPO}/commits/{tag}", "--jq", ".sha") == sha, "Tag mismatch")
    require(gh("api", f"repos/{REPO}/releases/latest", "--jq", ".tag_name") == tag, "Latest mismatch")
    print(f"https://github.com/{REPO}/releases/tag/{tag}")


if __name__ == "__main__":
    v = manifest()
    mode = sys.argv[1]
    if mode == "check":
        print(v)
    elif mode == "plan":
        policy = json.loads(Path(".github/signing.json").read_text())
        require(set(policy) == {"mac", "windows"} and all(type(x) is bool for x in policy.values()), "Invalid policy")
        with open(os.environ["GITHUB_OUTPUT"], "a") as stream:
            for key, value in {**policy, "release": eligible(v)}.items():
                print(f"{key}={json.dumps(value)}", file=stream)
    elif mode == "prepare":
        for key in ["MAC_SIGNED", "WINDOWS_SIGNED"]:
            require(os.environ[key] in ("true", "false"), "Missing signing decision")
        prepare(v, os.environ["MAC_SIGNED"] == "true", os.environ["WINDOWS_SIGNED"] == "true")
    elif mode == "publish":
        publish(v)
    else:
        raise SystemExit("Unknown command")
