import argparse
import hashlib
import json
import re
import shutil
import subprocess
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"
PUBLISHED_FILES = ("VddSwitch.exe", "VddSwitch-Windows-x64.zip")


def cargo(*args: str) -> str:
    return subprocess.check_output(["cargo", *args], cwd=ROOT, encoding="utf-8")


def runtime_packages() -> list[dict]:
    metadata = json.loads(cargo("metadata", "--locked", "--filter-platform", TARGET, "--format-version", "1"))
    tree = cargo("tree", "--locked", "--target", TARGET, "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    packages = {match.groups() for line in tree.splitlines() if (match := re.match(r"^(\S+) v(\S+)", line))}
    indexed = {(package["name"], package["version"]): package for package in metadata["packages"]}
    if missing := packages - indexed.keys():
        raise RuntimeError(f"Dependency metadata missing for {sorted(missing)}")
    return [indexed[key] for key in sorted(packages) if indexed[key]["source"] is not None]


def license_files(package: dict) -> list[Path]:
    root = Path(package["manifest_path"]).parent
    files = {path for path in root.iterdir() if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT"))}
    if declared := package.get("license_file"):
        path = root / declared
        if path.is_file():
            files.add(path)
    return sorted(files)


def package(executable: Path, output: Path) -> None:
    output.mkdir(parents=True, exist_ok=True)
    standalone, bundle = (output / name for name in PUBLISHED_FILES)
    shutil.copyfile(executable, standalone)
    notices = ["VddSwitch third-party notices", "", "Desktop icon: MiWork. The logo retains its original rights.", "", "This list covers the Windows x64 runtime dependencies.", ""]
    with ZipFile(bundle, "w", ZIP_DEFLATED, compresslevel=8, strict_timestamps=False) as archive:
        archive.write(standalone, "VddSwitch/VddSwitch.exe")
        archive.write(ROOT / "README.md", "VddSwitch/README.md")
        for page in sorted((ROOT / "docs").rglob("*.md")):
            archive.write(page, f"VddSwitch/{page.relative_to(ROOT).as_posix()}")
        for dependency in runtime_packages():
            key = f"{dependency['name']}-{dependency['version']}"
            notices.append(f"{key} — {dependency['license'] or 'see included notice'}")
            if dependency["repository"]:
                notices.append(f"  {dependency['repository']}")
            for path in license_files(dependency):
                licensed_path = f"licenses/{key}/{path.name}"
                archive.write(path, f"VddSwitch/{licensed_path}")
                notices.append(f"  {licensed_path}")
            notices.append("")
        archive.writestr("VddSwitch/THIRD-PARTY.txt", "\n".join(notices))
    with ZipFile(bundle) as archive:
        if bad_file := archive.testzip():
            raise RuntimeError(f"Invalid archive entry: {bad_file}")
    checksums = []
    for artifact in (standalone, bundle):
        with artifact.open("rb") as stream:
            checksums.append(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {artifact.name}")
    (output / "SHA256SUMS.txt").write_text("\n".join(checksums) + "\n", encoding="ascii", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Package a Windows x64 VddSwitch release.")
    parser.add_argument("executable", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    package(options.executable, options.output)
