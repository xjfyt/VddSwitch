import re
import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]
CHINESE_ORDINALS = "一二三四五六七八九十"
LINK = re.compile(r"(?<!!)\[[^\]\n]+\]\(<?([^\s)>]+)>?\)")
TOPIC = re.compile(r"\d{2}-[a-z0-9]+(?:-[a-z0-9]+)*\.md")
SECTION = re.compile(r"\d{2}-[a-z0-9]+(?:-[a-z0-9]+)*")
RELEASE = re.compile(r"RELEASE_NOTES_\d+\.\d+\.\d+\.md")


def check_page(path: Path) -> list[str]:
    name = path.relative_to(ROOT)
    lines = path.read_text(encoding="utf-8").splitlines()
    errors = []
    if not lines or not lines[0].startswith("# ") or re.match(r"^# [一二三四五六七八九十]+、", lines[0]):
        errors.append(f"{name}: expected one unnumbered H1 on the first line")
    for required in ("**维护提示**", "**最后验证**"):
        if not any(line.startswith("> ") and required in line for line in lines[:16]):
            errors.append(f"{name}: missing {required}")
    if not any(re.match(r"^> \*\*最后验证\*\* — \d{4}-\d{2}-\d{2}$", line) for line in lines[:16]):
        errors.append(f"{name}: last verification date must use YYYY-MM-DD")

    if len(name.parts) > 2:
        if not SECTION.fullmatch(name.parts[1]):
            errors.append(f"{name}: invalid document section name")
        if name.parts[1:3] == ("08-progress", "releases"):
            if not RELEASE.fullmatch(path.name):
                errors.append(f"{name}: invalid release notes filename")
        elif not TOPIC.fullmatch(path.name):
            errors.append(f"{name}: invalid numbered topic filename")

    fenced = False
    h2 = 0
    h3 = 0
    for number, line in enumerate(lines, 1):
        if line.startswith("```"):
            if not fenced and line == "```":
                errors.append(f"{name}:{number}: add a code fence language")
            fenced = not fenced
            continue
        if fenced:
            continue
        if number != 1 and line.startswith("# "):
            errors.append(f"{name}:{number}: duplicate H1")
        if line.startswith("## "):
            if h2 >= len(CHINESE_ORDINALS) or not line.startswith(f"## {CHINESE_ORDINALS[h2]}、"):
                errors.append(f"{name}:{number}: H2 numbering is out of sequence")
            h2 += 1
            h3 = 0
        if line.startswith("### "):
            h3 += 1
            if h2 == 0 or not line.startswith(f"### {h3}、"):
                errors.append(f"{name}:{number}: H3 numbering is out of sequence")
        for target in LINK.findall(line):
            link = urlsplit(target)
            if link.scheme in {"https", "http", "mailto"}:
                continue
            if link.scheme or target.startswith("/") or (link.path and not (path.parent / unquote(link.path)).exists()):
                errors.append(f"{name}:{number}: invalid relative link {target}")
    return errors


def main() -> None:
    pages = [ROOT / "README.md", *sorted((ROOT / "docs").rglob("*.md"))]
    errors = [error for page in pages for error in check_page(page)]
    if errors:
        sys.exit("\n".join(errors))
    print(f"Verified {len(pages)} documentation pages.")


if __name__ == "__main__":
    main()
