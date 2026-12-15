import argparse
import hashlib
import io
import json
import re
import shutil
import subprocess
from pathlib import Path
from tarfile import TarInfo, open as open_tar
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]
WINDOWS_X64 = "x86_64-pc-windows-msvc"
WINDOWS_ARM64 = "aarch64-pc-windows-msvc"
TARGETS = (
    WINDOWS_X64,
    WINDOWS_ARM64,
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
)
LYON_LICENSE_VERSIONS = {
    "lyon-1.0.19",
    "lyon_algorithms-1.0.22",
    "lyon_geom-1.0.20",
    "lyon_path-1.0.19",
    "lyon_tessellation-1.0.23",
}


def cargo(*args: str) -> str:
    return subprocess.check_output(["cargo", *args], cwd=ROOT, encoding="utf-8")


def runtime_packages(target: str) -> list[dict]:
    metadata = json.loads(cargo("metadata", "--locked", "--filter-platform", target, "--format-version", "1"))
    tree = cargo("tree", "--locked", "--target", target, "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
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
    if not files:
        key = f"{package['name']}-{package['version']}"
        folder = ROOT / "packaging/licenses" / ("lyon" if key in LYON_LICENSE_VERSIONS else key)
        if folder.is_dir():
            files.update(path for path in folder.iterdir() if path.is_file())
        if not files:
            raise RuntimeError(f"{key} has no packaged license files; verify the upstream license and add it to packaging/licenses")
    return sorted(files)


def bundle_entries(executable: Path, target: str) -> dict[str, Path | bytes]:
    windows = target.endswith("windows-msvc")
    entries = {"VddSwitch.exe" if windows else "VddSwitch": executable}
    for path in [ROOT / "LICENSE", ROOT / "README.md", *sorted((ROOT / "docs").rglob("*.md"))]:
        entries[path.relative_to(ROOT).as_posix()] = path
    path = "packaging/linux/vddswitch.service"
    entries[path] = ROOT / path

    notices = ["VddSwitch third-party notices", "", f"Runtime dependencies for {target}.", ""]
    if windows:
        driver = ROOT / "packaging/mttvdd"
        arch = "x64" if target == WINDOWS_X64 else "arm64"
        binary = executable.read_bytes()
        for name in ("MttVDD.inf", "MttVDD.dll", "mttvdd.cat", "vdd_settings.xml"):
            payload = (driver / arch / name).read_bytes()
            if not payload or payload not in binary:
                raise RuntimeError(f"Missing embedded {arch} driver file: {name}")
        entries["licenses/MttVDD/LICENSE"] = driver / "LICENSE"
        notices += [
            f"Virtual Display Driver 25.7.23 ({arch}) — MIT",
            "  https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23",
            "  licenses/MttVDD/LICENSE",
            "",
            "Windows icon: MiWork.ico. The MiWork icon and branding retain their original rights.",
            "The project MIT license does not extend to the icon or branding.",
            "",
        ]
    for dependency in runtime_packages(target):
        key = f"{dependency['name']}-{dependency['version']}"
        notices.append(f"{key} — {dependency['license'] or 'see included notice'}")
        if dependency["repository"]:
            notices.append(f"  {dependency['repository']}")
        for path in license_files(dependency):
            licensed_path = f"licenses/{key}/{path.name}"
            entries[licensed_path] = path
            notices.append(f"  {licensed_path}")
        notices.append("")
    entries["THIRD-PARTY.txt"] = "\n".join(notices).encode("utf-8")
    return entries


def write_zip(bundle: Path, entries: dict[str, Path | bytes]) -> None:
    with ZipFile(bundle, "w", ZIP_DEFLATED, compresslevel=8, strict_timestamps=False) as archive:
        for name, content in entries.items():
            if isinstance(content, Path):
                archive.write(content, f"VddSwitch/{name}")
            else:
                archive.writestr(f"VddSwitch/{name}", content)
    with ZipFile(bundle) as archive:
        if bad_file := archive.testzip():
            raise RuntimeError(f"Invalid archive entry: {bad_file}")


def write_tar(bundle: Path, entries: dict[str, Path | bytes]) -> None:
    with open_tar(bundle, "w:gz") as archive:
        for name, content in entries.items():
            if isinstance(content, Path):
                archive.add(content, arcname=name, recursive=False)
            else:
                entry = TarInfo(name)
                entry.size = len(content)
                archive.addfile(entry, io.BytesIO(content))
    with open_tar(bundle, "r:gz") as archive:
        if set(archive.getnames()) != entries.keys() or not archive.getmember("VddSwitch").mode & 0o111:
            raise RuntimeError(f"Incomplete archive or non-executable payload in {bundle}")


def package(executable: Path, output: Path, target: str) -> None:
    output.mkdir(parents=True, exist_ok=True)
    entries = bundle_entries(executable, target)
    if target in (WINDOWS_X64, WINDOWS_ARM64):
        arch = "x64" if target == WINDOWS_X64 else "ARM64-preview"
        standalone = output / "VddSwitch.exe"
        bundle = output / f"VddSwitch-Windows-{arch}.zip"
        shutil.copyfile(executable, standalone)
        write_zip(bundle, entries)
        artifacts = (standalone, bundle)
    else:
        bundle = output / f"VddSwitch-{target}-preview.tar.gz"
        write_tar(bundle, entries)
        artifacts = (bundle,)

    checksums = []
    for artifact in artifacts:
        with artifact.open("rb") as stream:
            checksums.append(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {artifact.name}")
    (output / "SHA256SUMS.txt").write_text("\n".join(checksums) + "\n", encoding="ascii", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Package a VddSwitch binary with project and dependency licenses.")
    parser.add_argument("executable", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--target", default=WINDOWS_X64, choices=TARGETS)
    options = parser.parse_args()
    package(options.executable, options.output, options.target)
