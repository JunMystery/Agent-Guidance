#!/usr/bin/env python3
"""
Cross-Platform Single-Source-of-Truth Version Synchronizer

Reads version from Cargo.toml and synchronizes all files across the repository:
- Cargo.lock (via cargo check)
- scripts/install.ps1
- scripts/install.sh
- src/dashboard_src/package.json
- build.rs
- package.json & packaging/npm/package.json
- packaging/homebrew/agent-guidance.rb
- README.md badge

Usage:
    python scripts/sync-version.py [OPTIONAL_NEW_VERSION]
    (e.g., python scripts/sync-version.py 2.1.0)
"""

import re
import sys
import subprocess
from pathlib import Path

SEMVER_RE = re.compile(r'^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$')

def get_script_dir():
    return Path(__file__).resolve().parent

def get_project_root():
    return get_script_dir().parent

def read_cargo_version(cargo_path):
    content = cargo_path.read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', content, re.MULTILINE)
    if not match:
        raise ValueError(f"Could not parse version from {cargo_path}")
    return match.group(1)

def set_cargo_version(cargo_path, new_version):
    content = cargo_path.read_text(encoding="utf-8")
    updated = re.sub(r'^(version\s*=\s*")[^"]+(")', f'\\g<1>{new_version}\\g<2>', content, count=1, flags=re.MULTILINE)
    cargo_path.write_text(updated, encoding="utf-8", newline="\n")
    print(f"  [OK] Updated Cargo.toml to version {new_version}")

def replace_in_file(path, pattern, replacement):
    if not path.exists():
        print(f"  [WARN] File not found {path}")
        return
    content = path.read_text(encoding="utf-8")
    updated, count = re.subn(pattern, replacement, content)
    if count > 0:
        path.write_text(updated, encoding="utf-8", newline="\n")
        print(f"  [OK] Updated {path.relative_to(get_project_root())} ({count} replacements)")
    else:
        print(f"  [INFO] No matches found in {path.relative_to(get_project_root())}")

def main():
    root = get_project_root()
    cargo_path = root / "Cargo.toml"

    if len(sys.argv) > 1:
        candidate = sys.argv[1].strip().lstrip("v")
        if not SEMVER_RE.match(candidate):
            print(f"Error: invalid semantic version '{sys.argv[1]}'. Expected e.g. 2.1.0", file=sys.stderr)
            sys.exit(1)
        set_cargo_version(cargo_path, candidate)
        version_changed = True
    else:
        version_changed = False

    version = read_cargo_version(cargo_path)
    # Windows FileVersion/ProductVersion/manifest version require 4 numeric components (X.Y.Z.W);
    # strip any semver prerelease/build suffix so e.g. "2.1.0-rc.1" becomes "2.1.0.0".
    core_version = version.split("-", 1)[0].split("+", 1)[0]
    win_version = f"{core_version}.0"
    v_version = f"v{version}"
    print(f"Synchronizing codebase version to {version} ({v_version})...")

    # 1. scripts/install.ps1
    replace_in_file(
        root / "scripts" / "install.ps1",
        r'\$version\s*=\s*"v[^"]+"',
        f'$version = "{v_version}"'
    )

    # 2. scripts/install.sh & scripts/install.ps1 pinned git clone branch
    replace_in_file(
        root / "scripts" / "install.sh",
        r'version="\$\{version:-v[^"]+\}"',
        f'version="${{version:-{v_version}}}"'
    )
    replace_in_file(
        root / "scripts" / "install.sh",
        r'VERSION="v[^"]+"',
        f'VERSION="{v_version}"'
    )
    replace_in_file(
        root / "scripts" / "install.sh",
        r'--branch\s+v[0-9A-Za-z.\-]+',
        f'--branch {v_version}'
    )
    replace_in_file(
        root / "scripts" / "install.ps1",
        r'--branch\s+v[0-9A-Za-z.\-]+',
        f'--branch {v_version}'
    )
    replace_in_file(
        root / "scripts" / "install.sh",
        r'origin tag v[0-9A-Za-z.\-]+',
        f'origin tag {v_version}'
    )
    replace_in_file(
        root / "scripts" / "install.ps1",
        r'origin tag v[0-9A-Za-z.\-]+',
        f'origin tag {v_version}'
    )

    # 2b. Pinned Quick Start URLs/tags in README.md and docs/installation.md
    for doc_rel in ("README.md", "docs/installation.md"):
        doc_path = root / doc_rel
        replace_in_file(
            doc_path,
            r'github:JunMystery/Agent-Guidance(?:#v[0-9A-Za-z.\-]+)?',
            f'github:JunMystery/Agent-Guidance#{v_version}'
        )
        replace_in_file(
            doc_path,
            r'raw\.githubusercontent\.com/JunMystery/Agent-Guidance/(?:main|v[0-9A-Za-z.\-]+)/scripts/',
            f'raw.githubusercontent.com/JunMystery/Agent-Guidance/{v_version}/scripts/'
        )
        replace_in_file(
            doc_path,
            r'git clone --branch v[0-9A-Za-z.\-]+',
            f'git clone --branch {v_version}'
        )
        replace_in_file(
            doc_path,
            r'\(pinned to `v[0-9A-Za-z.\-]+`\)',
            f'(pinned to `{v_version}`)'
        )

    # 3. src/dashboard_src/package.json
    replace_in_file(
        root / "src" / "dashboard_src" / "package.json",
        r'"version":\s*"[^"]+"',
        f'"version": "{version}"'
    )

    # 4. build.rs Windows resource version (numeric X.Y.Z.0 only)
    replace_in_file(
        root / "build.rs",
        r'version="\d+\.\d+\.\d+\.\d+"',
        f'version="{win_version}"'
    )
    replace_in_file(
        root / "build.rs",
        r'res\.set\("FileVersion",\s*"[^"]+"\);',
        f'res.set("FileVersion", "{win_version}");'
    )
    replace_in_file(
        root / "build.rs",
        r'res\.set\("ProductVersion",\s*"[^"]+"\);',
        f'res.set("ProductVersion", "{win_version}");'
    )

    # 5. package.json manifests (Root & NPM Runner)
    replace_in_file(
        root / "package.json",
        r'"version":\s*"[^"]+"',
        f'"version": "{version}"'
    )
    replace_in_file(
        root / "packaging" / "npm" / "package.json",
        r'"version":\s*"[^"]+"',
        f'"version": "{version}"'
    )


    # 6. packaging/homebrew/agent-guidance.rb
    replace_in_file(
        root / "packaging" / "homebrew" / "agent-guidance.rb",
        r'version\s+"[^"]+"',
        f'version "{version}"'
    )
    replace_in_file(
        root / "packaging" / "homebrew" / "agent-guidance.rb",
        r'releases/download/v[^/]+/',
        f'releases/download/{v_version}/'
    )

    # 7. README.md badge, release tag link, and comparison table header (supports prerelease semver)
    replace_in_file(
        root / "README.md",
        r'badge/Version-v[0-9A-Za-z.\-]+-blue\.svg',
        f'badge/Version-{v_version}-blue.svg'
    )
    replace_in_file(
        root / "README.md",
        r'alt="Version v[0-9A-Za-z.\-]+"',
        f'alt="Version {v_version}"'
    )
    replace_in_file(
        root / "README.md",
        r'releases/tag/v[0-9A-Za-z.\-]+',
        f'releases/tag/{v_version}'
    )
    replace_in_file(
        root / "README.md",
        r'With Agent Guidance \(v[0-9A-Za-z.\-]+\)',
        f'With Agent Guidance ({v_version})'
    )

    # 7b. Release workflow example & agent docs metadata
    replace_in_file(
        root / ".github" / "workflows" / "release.yml",
        r'\(e\.g\. v[0-9A-Za-z.\-]+\)',
        f'(e.g. {v_version})'
    )
    replace_in_file(
        root / "docs" / "development.md",
        r'Rust package metadata \(v[0-9A-Za-z.\-]+\)',
        f'Rust package metadata ({v_version})'
    )
    replace_in_file(
        root / "docs" / "reference" / "repo-map-for-agents.md",
        r'for the MCP server \(v[0-9A-Za-z.\-]+\)',
        f'for the MCP server ({v_version})'
    )
    replace_in_file(
        root / "docs" / "reference" / "repo-map-for-agents.md",
        r'Rust package metadata \(v[0-9A-Za-z.\-]+;',
        f'Rust package metadata ({v_version};'
    )

    # 8. Cargo.lock (only run cargo check when version actually changed)
    if version_changed:
        try:
            subprocess.run(["cargo", "check"], cwd=root, check=True, capture_output=True)
            print("  [OK] Updated Cargo.lock via cargo check")
        except Exception:
            lock_path = root / "Cargo.lock"
            if lock_path.exists():
                replace_in_file(
                    lock_path,
                    r'(\[\[package\]\]\nname = "agent-guidance"\nversion = ")[^"]+(")',
                    rf'\g<1>{version}\g<2>'
                )
                print("  [OK] Updated Cargo.lock via direct manifest replacement")
    else:
        print("  [INFO] No version argument given; skipping cargo check")

    print(f"\nVersion synchronization to v{version} complete across all files!")

if __name__ == "__main__":
    main()
