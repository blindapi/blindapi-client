#!/usr/bin/env python3
"""Opens built packages and holds them to what a release is: readable, and nothing by accident.

    ci/check-artifacts.py [--release] python/dist/* typescript/blindapi-*.tgz

For every wheel, source distribution and npm tarball named: only the files it is meant to have
(for npm, the source and a source map beside every compiled file; no tests, no fixtures), no
folder, user name or host name of the machine that built it in any file, not the build for tests (the made-up chain of
e2e/params.txt is nowhere in it), and inside it the repository's own LICENSE, which its fields name, and the
third-party notices.

With --release it also holds what stands between a build and a registry: the version is a
real one, the notices were made from the dependencies
Cargo.lock names now, the package names the tag and the commit it was built from, no wheel
carries the classifier PyPI refuses and the npm package is not marked private. An npm
pre-release names its tag. It uploads nothing.

Standard library only: `python3 ci/check-artifacts.py ...`.
"""

import hashlib
import json
import re
import socket
import sys
import tarfile
import zipfile
from pathlib import Path

CLIENT = Path(__file__).resolve().parent.parent
# A build for tests carries the made-up chain; its line of primes is in no build for a user.
MADE_UP = next(
    line
    for line in (CLIENT / "e2e/params.txt").read_text().splitlines()
    if line.startswith("q ")
).encode()
# A compiled library that was not stripped names every function with its hash.
NAMES = re.compile(rb"::h[0-9a-f]{16}")
REPOSITORY = "https://github.com/blindapi/blindapi-client"
# The notices' first line names the dependencies they were made from (ci/third-party-notices.sh).
LOCKED = (
    hashlib.sha256(
        b"".join(
            line
            for line in (CLIENT / "Cargo.lock").read_bytes().splitlines(True)
            if line.startswith(b"checksum = ")
        )
    )
    .hexdigest()
    .encode()
)
LICENCES = ("LICENSE", "THIRD-PARTY-NOTICES")
# The licence of every package is the repository's own file, byte for byte, and what its
# fields say.
LICENCE = (CLIENT / "LICENSE").read_bytes()
WHEEL = re.compile(
    r"blindapi-(?P<version>[0-9][^-]*)-cp39-abi3-(?P<platform>[A-Za-z0-9_.]+)\.whl"
)
WHEEL_FILES = [
    r"blindapi/[a-z_]+\.py",
    r"blindapi/py\.typed",
    r"blindapi/_native\.(abi3\.so|pyd)",
    r"blindapi-{version}\.dist-info/(METADATA|WHEEL|RECORD|entry_points\.txt)",
    r"blindapi-{version}\.dist-info/licenses/(LICENSE|THIRD-PARTY-NOTICES)",
]
NPM_FILES = [
    r"package/(package\.json|README\.md|LICENSE|THIRD-PARTY-NOTICES)",
    r"package/dist/[a-z-]+\.(js|d\.ts)(\.map)?",
    r"package/src/[a-z-]+\.ts",
    r"package/wasm/(blindapi_wasm(\.js|\.d\.ts|_bg\.wasm)|SOURCE\.md)",
]
SDIST = re.compile(r"blindapi-(?P<version>[0-9][^-]*)\.tar\.gz")
SDIST_FILES = [
    r"(PKG-INFO|pyproject\.toml|Cargo\.(toml|lock)|README\.md|LICENSE|THIRD-PARTY-NOTICES|COMMIT)",
    r"blindapi/([a-z_]+\.py|py\.typed)",
    r"(crypto|page|text|sdk|python)/(Cargo\.toml|LICENSE)",
    r"(crypto|page|text|sdk|python)/src/([a-z-]+/)?[a-z_-]+\.(rs|md|js)",
    r"python/(build\.rs|README\.md|uv\.lock)",
]


def machine_marks() -> list[bytes]:
    """What would name the machine a package was built on, learned from the machine itself."""
    home = Path.home()
    marks = [
        b"/Users/",
        b"/home/",
        b"\\Users\\",
        b"/var/folders/",
        b"/private/",
        str(home).encode(),
    ]
    if len(home.name) >= 5 and home.name not in ("runner", "runneradmin", "ubuntu"):
        marks.append(home.name.encode())
    host = socket.gethostname().split(".")[0]
    if len(host) >= 5 and host.lower() not in ("localhost", "runner"):
        marks.append(host.encode())
    return marks


def check(
    name: str, files: dict[str, bytes], allowed: list[str], release: bool
) -> list[str]:
    wrong = []
    for path, data in files.items():
        if not any(re.fullmatch(pattern, path) for pattern in allowed):
            wrong.append(f"{path}: not a file a caller needs")
        for mark in machine_marks():
            if mark in data:
                wrong.append(
                    f"{path}: holds {mark.decode()!r}, which names a build machine"
                )
        if MADE_UP in data or b"allowMadeUpChain" in data:
            wrong.append(f"{path}: this is the build for tests (the test-only feature)")
        if NAMES.search(data):
            wrong.append(f"{path}: holds the Rust functions' names (not stripped)")
    for licence in LICENCES:
        held = [
            data for path, data in files.items() if path.rsplit("/", 1)[-1] == licence
        ]
        if not held:
            wrong.append(f"no {licence} inside")
        elif licence == "LICENSE" and any(data != LICENCE for data in held):
            wrong.append("LICENSE is not the repository's")
        elif (
            release
            and licence == "THIRD-PARTY-NOTICES"
            and LOCKED not in held[0].split(b"\n", 1)[0]
        ):
            wrong.append(
                "the third-party notices were made from other dependencies than Cargo.lock's: ci/third-party-notices.sh"
            )
    return wrong


def wheel(path: Path, release: bool) -> tuple[list[str], str]:
    named = WHEEL.fullmatch(path.name)
    if not named:
        return [f"not a wheel of this package for one platform: {path.name}"], ""
    version = named["version"]
    with zipfile.ZipFile(path) as archive:
        files = {
            info.filename: archive.read(info)
            for info in archive.infolist()
            if not info.is_dir()
        }
    wrong = check(
        path.name,
        files,
        [p.replace("{version}", re.escape(version)) for p in WHEEL_FILES],
        release,
    )
    libraries = [name for name in files if name.startswith("blindapi/_native.")]
    if len(libraries) != 1:
        wrong.append(f"expected one compiled library, found {libraries}")
    metadata = files.get(f"blindapi-{version}.dist-info/METADATA", b"").decode()
    if release:
        wrong += stated(metadata, version)
    if release and "Private :: Do Not Upload" in metadata:
        wrong.append("METADATA carries 'Private :: Do Not Upload', which PyPI refuses")
    if release and version == "0.0.0":
        wrong.append("version 0.0.0 is the placeholder's")
    size = sum(len(files[name]) for name in libraries)
    return (
        wrong,
        f"{len(files)} files, compiled library {size / 1e6:.1f} MB, {named['platform']}",
    )


def stated(metadata: str, version: str) -> list[str]:
    """The package names its licence, the tag of its version and the commit it was built from."""
    wrong = []
    for field in ("License-Expression: LicenseRef-BlindAPI-Client", "License-File: LICENSE", "License-File: THIRD-PARTY-NOTICES"):
        if f"\n{field}\n" not in metadata:
            wrong.append(f"the metadata does not say `{field}`")
    if f"Project-URL: Source, {REPOSITORY}/tree/v{version}\n" not in metadata:
        wrong.append(f"the metadata does not name the tag v{version} as its source")
    if not re.search(rf"^Project-URL: Commit, {re.escape(REPOSITORY)}/commit/[0-9a-f]{{40}}$", metadata, re.M):
        wrong.append("the metadata does not name the commit it was built from")
    return wrong


def sdist(path: Path, release: bool) -> tuple[list[str], str]:
    named = SDIST.fullmatch(path.name)
    if not named:
        return [f"not a source distribution of this package: {path.name}"], ""
    version = named["version"]
    top = f"blindapi-{version}/"
    with tarfile.open(path) as archive:
        members = archive.getmembers()
        files = {m.name.removeprefix(top): archive.extractfile(m).read() for m in members if m.isfile()}
        other = [m.name for m in members if not (m.isfile() or m.isdir()) or not f"{m.name}/".startswith(top)]
    wrong = check(path.name, files, SDIST_FILES, release)
    wrong += [f"{name}: a link, or outside {top}" for name in other]
    if release:
        wrong += stated(files.get("PKG-INFO", b"").decode(), version)
        if not re.fullmatch(rb"[0-9a-f]{40}\n?", files.get("COMMIT", b"")):
            wrong.append("no COMMIT inside")
    return wrong, f"{len(files)} files"


def npm(path: Path, release: bool) -> tuple[list[str], str]:
    with tarfile.open(path) as archive:
        files = {
            m.name: archive.extractfile(m).read()
            for m in archive.getmembers()
            if m.isfile()
        }
        other = [m.name for m in archive.getmembers() if not (m.isfile() or m.isdir())]
    wrong = check(path.name, files, NPM_FILES, release)
    wrong += [f"{name}: a link, not a file" for name in other]
    package = json.loads(files.get("package/package.json", b"{}"))
    # Every compiled file has its map, and every map leads to a source that is here.
    for name in files:
        if name.startswith("package/dist/") and name.endswith((".js", ".d.ts")) and f"{name}.map" not in files:
            wrong.append(f"{name}: no source map")
        if name.startswith("package/dist/") and name.endswith(".map"):
            for source in json.loads(files[name])["sources"]:
                if f"package/{source.removeprefix('../')}" not in files:
                    wrong.append(f"{name}: leads to {source}, which is not in the package")
    if release and not re.fullmatch("[0-9a-f]{40}", package.get("gitHead") or ""):
        wrong.append('package.json does not name the commit it was built from ("gitHead")')
    if release and "package/wasm/SOURCE.md" not in files:
        wrong.append("nothing says where the WebAssembly module comes from (wasm/SOURCE.md)")
    if REPOSITORY not in package.get("repository", {}).get("url", ""):
        wrong.append("package.json does not name the repository")
    if release and package.get("private"):
        wrong.append('package.json says "private": true')
    if release and package.get("version") in (None, "0.0.0"):
        wrong.append("version 0.0.0 is the placeholder's")
    # A pre-release names the tag it is uploaded under, the word in its version, so that
    # it never becomes what a plain install gives.
    before = re.search(r"-([a-z]+)", package.get("version") or "")
    if before and package.get("publishConfig", {}).get("tag") != before[1]:
        wrong.append(f'a pre-release has to name its tag: "publishConfig": {{"tag": "{before[1]}"}}')
    if package.get("license") != "SEE LICENSE IN LICENSE":
        wrong.append(
            f'package.json "license" is {package.get("license")!r}, not "SEE LICENSE IN LICENSE"'
        )
    size = len(files.get("package/wasm/blindapi_wasm_bg.wasm", b""))
    return (
        wrong,
        f"{len(files)} files, WebAssembly {size / 1e6:.1f} MB, version {package.get('version')}",
    )


def main(arguments: list[str]) -> int:
    release = "--release" in arguments
    arguments = [argument for argument in arguments if argument != "--release"]
    paths = [Path(argument) for argument in arguments]
    if not paths:
        print(__doc__)
        return 2
    failed = False
    for path in paths:
        if path.suffix == ".whl":
            wrong, said = wheel(path, release)
        elif path.suffix == ".tgz":
            wrong, said = npm(path, release)
        elif path.name.endswith(".tar.gz"):
            wrong, said = sdist(path, release)
        else:
            wrong, said = (
                [
                    f"neither a wheel, a source distribution nor an npm tarball: {path.name}"
                ],
                "",
            )
        print(
            f"{'FAILED' if wrong else 'ok'}  {path.name}  {path.stat().st_size / 1e6:.2f} MB  {said}"
        )
        for line in wrong:
            print(f"        {line}")
        failed = failed or bool(wrong)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
