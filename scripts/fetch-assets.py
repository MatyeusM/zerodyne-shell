#!/usr/bin/env python3
"""Generate zerodyne's Material Design Icons.

This is the only script that downloads assets. The build never touches
the network; run this deliberately after changing an
icon name. (Rajdhani is already vendored under assets/fonts/.)

Every MDI glyph is extracted to a local cache, then only the names
declared in crates/ui/src/icons.rs are emitted into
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
ICON_SOURCE = ROOT / "crates" / "ui" / "src" / "icons.rs"

MDI_VERSION = "7.4.47"
MDI_TARBALL = f"https://registry.npmjs.org/@mdi/js/-/js-{MDI_VERSION}.tgz"
MDI_LICENSE = f"https://cdn.jsdelivr.net/npm/@mdi/js@{MDI_VERSION}/LICENSE"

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


def used_icon_names() -> set[str]:
    """Only semantic icon constants, never UI IDs or device class names."""
    names = set(re.findall(
        r'^pub const [A-Z0-9_]+: &str = "([^"]+)";',
        ICON_SOURCE.read_text(encoding="utf-8"),
        re.MULTILINE,
    ))
    if not names:
        raise SystemExit("No MDI constants found in crates/ui/src/icons.rs")
    return names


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

    selected = used_icon_names()
    missing = selected - paths.keys()
    if missing:
        raise SystemExit(
            "Unknown MDI icon(s): " + ", ".join(sorted(missing)) +
            "\nCheck the constants in crates/ui/src/icons.rs."
        )

    # Cache every glyph locally; nothing here is embedded by the build.
    ALL_ICON_DIR.mkdir(parents=True, exist_ok=True)
    for old in ALL_ICON_DIR.glob("*.svg"):
        old.unlink()
    for name, data in paths.items():
        write_svg(ALL_ICON_DIR / f"{name}.svg", data)

    # Tree-shake: only names referenced by the source are embedded.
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
        f"- Embedded icons: {len(selected)} (declared in `crates/ui/src/icons.rs`)\n\n"
        "Regenerate with `python3 scripts/fetch-assets.py`. The build embeds\n"
        "only tracked SVGs in this directory. The full cache is local.\n",
        encoding="utf-8",
    )
    print(f"  {len(paths)} glyphs cached; {len(selected)} used -> {ICON_DIR.relative_to(ROOT)}")


def main() -> int:
    vendor_icons()
    print("Icons updated. Fonts are already vendored under assets/fonts/.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
