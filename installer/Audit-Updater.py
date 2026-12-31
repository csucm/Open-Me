"""Offline source and exact PE audit. Never load the updater or an installer."""
import json
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
HERE = ROOT / "installer/updater"
sys.path.insert(0, str(ROOT / "hardware"))
from prepare import digest, directory_files, package, require
from audit_candidate import pe

FILES = {
    ".cargo/config.toml", "Cargo.toml", "Cargo.lock", "build.rs", "update.rc",
    "update.manifest", "imports.txt", "src/main.rs", "src/wire.rs", "src/http.rs",
    "src/catalog.rs", "src/cache.rs", "src/identity.rs", "src/tests.rs",
}
SHARED = [
    "hardware/shared/files/Cargo.toml", "crates/openme-ipc/src/local.rs",
    "hardware/Cargo.toml", "hardware/Cargo.lock", "hardware/packages.json",
    "hardware/prepare.py", "hardware/audit_candidate.py", "Build-Cache.ps1",
    "installer/Build-Updater.ps1", "installer/Audit-Updater.py", "installer/version.rcinc",
    "crates/openme-ui-core/assets/Branding/App.ico", ".cargo/config.toml",
]


def inventory():
    paths = list(HERE.rglob("*"))
    require(not any(p.is_symlink() or p.is_junction() for p in paths), "linked source")
    require({p.relative_to(HERE).as_posix() for p in paths if p.is_file()} == FILES, "source set")
    files = [HERE / x for x in sorted(FILES)] + [ROOT / x for x in SHARED]
    return [{"Path": str(p), "Hash": digest(p.read_bytes()).upper()} for p in files]


def sources(out):
    lock = tomllib.loads((HERE / "Cargo.lock").read_text("utf8"))["package"]
    pins = json.loads((ROOT / "hardware/packages.json").read_bytes())["packages"]
    used = {}
    local = set()
    for row in lock:
        key = row["name"] + "-" + row["version"]
        if "source" not in row:
            local.add(key)
            continue
        require(row["source"] == "registry+https://github.com/rust-lang/crates.io-index", key)
        item = pins[key]
        path = ROOT / "hardware/vendor" / key
        require(item["sha256"] == row["checksum"], key)
        require(digest((path / ".cargo-checksum.json").read_bytes()) == item["index_sha256"], key)
        require(package(path) == (key, item["license"]) and item["license"], key)
        used[key] = dict(sha256=row["checksum"], license=item["license"],
                         files=sum(1 for _ in directory_files(path, row["checksum"])))
    require(local == {"openme-updater-0.7.7", "local-files-0.1.0"} and len(used) == 37, "dependency set")
    (out / "updater-deps.json").write_text(json.dumps(used, indent=2, sort_keys=True))
    (out / "updater-inputs.json").write_text(json.dumps(inventory(), indent=2))
    print("Verified offline registry packages", len(used))


def audit(out):
    require(json.loads((out / "updater-inputs.json").read_bytes()) == inventory(), "source drift")
    image = out / "updater/OpenMe.Update.exe"
    _, report = pe(image)
    require(not report["upx_sections"] and b"UPX!" not in image.read_bytes(), "packed executable")
    approved = (HERE / "imports.txt").read_text("ascii").splitlines()
    require(report["symbols"] == approved and len(approved) == len(set(approved)), "unexpected PE imports")
    forbidden = r"(?i)(?:deviceiocontrol|firmwareenvironment|oemmagic|wmi_|iwbem|openrevo|setdisplayconfig|setmonitorbrightness|powrprof|ntdeviceiocontrol)"
    require(not re.search(forbidden, "\n".join(approved)), "hardware access")
    for path in (HERE / "src").glob("*.rs"):
        require(not re.search(forbidden, path.read_text("utf8")), path)
    require({"kernel32.dll!OpenProcess", "kernel32.dll!GetExitCodeProcess",
             "kernel32.dll!QueryFullProcessImageNameW", "kernel32.dll!WaitForSingleObject",
             "kernel32.dll!CreateProcessW", "winhttp.dll!WinHttpOpen",
             "comctl32.dll!TaskDialogIndirect"} <= set(approved), "missing handoff imports")
    (out / "updater-pe.json").write_text(json.dumps(report, indent=2))
    print("AMD64 PE32+ imports", len(approved), "UPX=False", report["sha256"])


if __name__ == "__main__":
    phase, dest = sys.argv[1:]
    out = Path(dest).resolve(strict=True)
    require(out.parent == ROOT / "build-out" and re.fullmatch("[a-f0-9]{32}", out.name), out)
    {"sources": sources, "pe": audit}[phase](out)
