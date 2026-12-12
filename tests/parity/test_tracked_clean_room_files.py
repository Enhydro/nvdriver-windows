#!/usr/bin/env python3
"""Tracked-file clean-room gate: no blobs, no reference-tree paths.

``tools/audit_clean_room_sources.py`` scans the *contents* of source
trees for proprietary strings and decompiler artifacts, and the
offline runner has a narrow tracked-blob check
(``FORBIDDEN_TRACKED_EXTENSIONS`` in
``tools/run_offline_parity_checks.py``: ``.sys``/``.exe``/``.dll``/
``.bin``/``.fw``/``.cat``/``.pfx``/``.pvk``). Neither looks at paths
that presuppose a local copy of the proprietary reference tree
(``nvdriver-ref``, ``stock-windows``, ``ghidra-*``), at firmware/ROM
blob types outside that short list, or at text files hiding binary
payloads. This test closes those gaps and pins the runner's
extension set so the two lists cannot drift apart silently.

The scan is deliberately narrow and path/extension based:

- forbidden extensions: driver/firmware/object blobs that must never
  be committed (``.sys``, ``.dll``, ``.exe``, ``.bin``, ``.fw``,
  ``.rom``, ``.efi``, ``.o``, ``.obj``, ``.a``, ``.lib``, ``.so``,
  ``.dylib``, ``.pdb``, ``.img``, ``.iso``, ``.msi``, ``.cab``);
- forbidden path tokens: ``nvdriver-ref``, ``stock-windows``,
  ``ghidra-``;
- mislabeled blobs: any tracked file whose first 8 KiB contain a NUL
  byte must carry an image extension (``.png``, ``.jpg``, ...); text
  and code files may not hide binary payloads.

Image assets are allowed: they are documentation illustrations, not
driver or firmware content.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Iterable, List, Tuple

ROOT = Path(__file__).resolve().parents[2]

FORBIDDEN_EXTENSIONS = frozenset(
    {
        ".sys",
        ".dll",
        ".exe",
        ".bin",
        ".fw",
        ".rom",
        ".efi",
        ".o",
        ".obj",
        ".a",
        ".lib",
        ".so",
        ".dylib",
        ".pdb",
        ".img",
        ".iso",
        ".msi",
        ".cab",
        ".cat",
        ".pfx",
        ".pvk",
    }
)

FORBIDDEN_PATH_TOKENS = ("nvdriver-ref", "stock-windows", "ghidra-")

IMAGE_EXTENSIONS = frozenset(
    {".png", ".jpg", ".jpeg", ".gif", ".ico", ".webp", ".bmp", ".svg"}
)

SKIP_DIRS = frozenset({".git", "target", "node_modules", ".venv", "venv"})

HEAD_BYTES = 8192


def repo_files(root: Path) -> List[str]:
    """Tracked paths (POSIX separators), or a filesystem walk without git."""
    try:
        proc = subprocess.run(
            ["git", "ls-files", "-z"],
            cwd=str(root),
            capture_output=True,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError):
        proc = None
    if proc is not None and proc.returncode == 0:
        out = proc.stdout.decode("utf-8", "surrogateescape")
        return [name for name in out.split("\0") if name]
    files: List[str] = []
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root)
        if any(part in SKIP_DIRS for part in rel.parts):
            continue
        files.append(rel.as_posix())
    return files


def scan(root: Path, files: Iterable[str]) -> Tuple[List[str], List[str], List[str]]:
    """(blob_paths, reference_paths, binary_text_paths) for *files*."""
    blobs: List[str] = []
    reference: List[str] = []
    binary_text: List[str] = []
    for rel in files:
        lower = rel.lower()
        suffix = Path(lower).suffix
        if suffix in FORBIDDEN_EXTENSIONS:
            blobs.append(rel)
        if any(token in lower for token in FORBIDDEN_PATH_TOKENS):
            reference.append(rel)
        if suffix in FORBIDDEN_EXTENSIONS or suffix in IMAGE_EXTENSIONS:
            continue
        path = root / rel
        try:
            with path.open("rb") as handle:
                head = handle.read(HEAD_BYTES)
        except OSError:
            continue
        if b"\0" in head:
            binary_text.append(rel)
    return blobs, reference, binary_text


def write(root: Path, rel: str, data: bytes) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    return path


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_clean_tree_passes(self) -> None:
        write(self.root, "docs/MODEL.md", b"# model\n")
        write(self.root, "src/nvidia/src/lib.rs", b"pub fn f() {}\n")
        write(self.root, "assets/hero.svg", b"<svg/>\n")
        files = repo_files(self.root)
        self.assertEqual(scan(self.root, files), ([], [], []))

    def test_forbidden_blob_extension_is_flagged(self) -> None:
        write(self.root, "bin/nvdriver_wddm.sys", b"MZ")
        write(self.root, "src/nvidia/src/lib.rs", b"pub fn f() {}\n")
        blobs, reference, binary_text = scan(self.root, repo_files(self.root))
        self.assertEqual(blobs, ["bin/nvdriver_wddm.sys"])
        self.assertEqual(reference, [])
        self.assertEqual(binary_text, [])

    def test_reference_tree_path_is_flagged(self) -> None:
        write(self.root, "analysis/stock-windows/note.md", b"# note\n")
        write(self.root, "docs/ghidra-run.md", b"# run\n")
        blobs, reference, binary_text = scan(self.root, repo_files(self.root))
        self.assertEqual(blobs, [])
        self.assertEqual(
            reference, ["analysis/stock-windows/note.md", "docs/ghidra-run.md"]
        )
        self.assertEqual(binary_text, [])

    def test_binary_payload_in_text_file_is_flagged(self) -> None:
        write(self.root, "docs/sneaky.md", b"# t\n\0\0")
        blobs, reference, binary_text = scan(self.root, repo_files(self.root))
        self.assertEqual(blobs, [])
        self.assertEqual(reference, [])
        self.assertEqual(binary_text, ["docs/sneaky.md"])

    def test_image_asset_with_nul_bytes_is_allowed(self) -> None:
        write(self.root, "assets/hero.jpg", b"\xff\xd8\xff\0\0jfif")
        self.assertEqual(scan(self.root, repo_files(self.root)), ([], [], []))


class RealRepositoryTests(unittest.TestCase):
    def test_committed_tree_has_no_blobs_or_reference_paths(self) -> None:
        files = repo_files(ROOT)
        self.assertGreater(len(files), 100)
        blobs, reference, binary_text = scan(ROOT, files)
        self.assertEqual(blobs, [], f"committed driver/firmware blobs: {blobs}")
        self.assertEqual(
            reference, [], f"committed reference-tree paths: {reference}"
        )
        self.assertEqual(
            binary_text, [], f"text files hiding binary payloads: {binary_text}"
        )

    def test_runner_extension_set_is_covered(self) -> None:
        """A new runner-forbidden extension must also be forbidden here."""
        sys.path.insert(0, str(ROOT / "tools"))
        try:
            import run_offline_parity_checks
        finally:
            sys.path.pop(0)
        runner = run_offline_parity_checks.FORBIDDEN_TRACKED_EXTENSIONS
        self.assertTrue(runner)
        self.assertEqual(runner - FORBIDDEN_EXTENSIONS, set())


if __name__ == "__main__":
    unittest.main()
