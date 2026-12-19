#!/usr/bin/env python3
"""Generate zerodyne's Material Design Icons.

This is the only script that downloads assets. The build never touches
the network; run this deliberately after cloning or after changing an
icon name. (Fonts are already vendored under assets/fonts/: Rajdhani +
plain JetBrains Mono — no Nerd Font; shell icons are these SVGs.)

Every MDI glyph is extracted to a local cache, then only the names
found in Rust sources (plus ALWAYS_INCLUDE) are emitted into
assets/icons/mdi. The build embeds only that small, tree-shaken set.

Usage:
    python3 scripts/fetch-assets.py
"""

from __future__ import annotations

import io
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ICON_DIR = ROOT / "assets" / "icons" / "mdi"
ALL_ICON_DIR = ROOT / "assets" / "icons" / "mdi-all"
SOURCE_DIRS = (ROOT / "crates" / "ui" / "src",)

MDI_VERSION = "7.4.47"
MDI_TARBALL = f"https://registry.npmjs.org/@mdi/js/-/js-{MDI_VERSION}.tgz"
MDI_LICENSE = f"https://cdn.jsdelivr.net/npm/@mdi/js@{MDI_VERSION}/LICENSE"

# Names that cannot be found by the source scan, or that must fail
# loudly when mistyped. Mirrors the semantic consts in
# crates/ui/src/icons.rs; keep the two in sync when adding an icon.
ALWAYS_INCLUDE: list[str] = [
    "wifi-off", "wifi-strength1", "wifi-strength2", "wifi-strength3",
    "wifi-strength4", "wifi", "lan-connect", "qrcode-scan", "link-off",
    "lock", "bluetooth", "bluetooth-off", "bluetooth-connect",
    "headphones", "cellphone", "mouse", "speaker", "volume-mute",
    "volume-low", "volume-medium", "volume-high", "headset", "monitor",
    "car", "camera", "microphone", "microphone-off", "logout", "power",
    "restart", "battery10", "battery20", "battery30", "battery40",
    "battery50", "battery60", "battery70", "battery80", "battery90",
    "battery", "check", "close", "chevron-left", "chevron-right",
]


def fetch(url: str) -> bytes:
    request = urllib.request.Request(
        url,
        headers={"User-Agent": "zerodyne-asset-fetch/1.0"},
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def kebab(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def parse_mdi(source: str) -> dict[str, str]:
    paths: dict[str, str] = {}
    for match in re.finditer(r'export var (mdi\w+) = "([^"]*)";', source):
        paths[kebab(match.group(1)[3:])] = match.group(2)
    return paths


def source_text() -> str:
    """All Rust source text, used to discover icon names in literals."""
    chunks = []
    for directory in SOURCE_DIRS:
        for path in directory.rglob("*"):
            if path.is_file() and path.suffix == ".rs":
                chunks.append(path.read_text(encoding="utf-8", errors="ignore"))
    return "\n".join(chunks)


def used_icon_names(available: set[str]) -> set[str]:
    # Quoted literals only, and only under crates/ui/src: the bare-token
    # scan Aperture uses also catches English words in comments/docs
    # ("pizza", "home", ...) that happen to be MDI names. We embed only
    # icons actually referenced from painting code.
    tokens = set(re.findall(r'"([a-z][a-z0-9]*(?:-[a-z0-9]+)*)"', source_text()))
    return (tokens & available) | set(ALWAYS_INCLUDE)


def write_svg(path: Path, data: str) -> None:
    path.write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">'
        f'<path d="{data}"/></svg>\n',
        encoding="utf-8",
    )


def vendor_icons() -> None:
    print(f"Downloading Material Design Icons {MDI_VERSION}…")
    archive = tarfile.open(fileobj=io.BytesIO(fetch(MDI_TARBALL)), mode="r:gz")
    try:
        member = archive.extractfile("package/mdi.js")
        if member is None:
            raise SystemExit("package/mdi.js not found in the @mdi/js tarball")
        paths = parse_mdi(member.read().decode("utf-8"))
    finally:
        archive.close()

    missing = [name for name in ALWAYS_INCLUDE if name not in paths]
    if missing:
        raise SystemExit(
            "Unknown MDI icon(s): " + ", ".join(sorted(missing)) +
            "\nAdd a valid name to ALWAYS_INCLUDE or remove the typo."
        )

    # Cache every glyph locally; nothing here is embedded by the build.
    ALL_ICON_DIR.mkdir(parents=True, exist_ok=True)
    for old in ALL_ICON_DIR.glob("*.svg"):
        old.unlink()
    for name, data in paths.items():
        write_svg(ALL_ICON_DIR / f"{name}.svg", data)

    # Tree-shake: only names referenced by the source are embedded.
    selected = used_icon_names(set(paths))
    ICON_DIR.mkdir(parents=True, exist_ok=True)
    for old in ICON_DIR.glob("*.svg"):
        old.unlink()
    for name in selected:
        write_svg(ICON_DIR / f"{name}.svg", paths[name])

    (ICON_DIR / "LICENSE").write_bytes(fetch(MDI_LICENSE))
    (ICON_DIR / "SOURCE.md").write_text(
        "# Material Design Icons\n\n"
        f"- Source: https://github.com/Templarian/MaterialDesign\n"
        f"- Package: `@mdi/js` {MDI_VERSION}\n"
        "- License: Pictogrammers Free License (see `LICENSE`)\n"
        f"- Full cache: {len(paths)} glyphs in `assets/icons/mdi-all/`\n"
        f"- Embedded icons: {len(selected)} (source scan + ALWAYS_INCLUDE)\n\n"
        "Regenerate with `python3 scripts/fetch-assets.py`. Both icon\n"
        "directories are git-ignored in Aperture; zerodyne is a\n"
        "git-ignored working copy as a whole.\n",
        encoding="utf-8",
    )
    print(f"  {len(paths)} glyphs cached; {len(selected)} used -> {ICON_DIR.relative_to(ROOT)}")


def main() -> int:
    vendor_icons()
    print("Icons updated. Fonts are already vendored under assets/fonts/.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
