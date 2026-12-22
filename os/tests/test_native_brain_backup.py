"""Exercise encrypted Commonplace backups with a local test repository."""
import hashlib
import importlib.machinery
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile


SCRIPT = Path(__file__).parents[1] / "scripts/wros-backup"
backend = importlib.machinery.SourceFileLoader("wros_brain_backup", str(SCRIPT)).load_module()


def checked(path, payload):
    path.write_bytes(hashlib.sha256(payload).digest() + payload)


def minimal_epub(title="Along the Estuary", author="Mira Rao"):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_STORED) as book:
        book.writestr("mimetype", "application/epub+zip")
        book.writestr(
            "META-INF/container.xml",
            '<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
            '<rootfiles><rootfile full-path="book.opf"'
            ' media-type="application/oebps-package+xml"/></rootfiles></container>',
        )
        book.writestr(
            "book.opf",
            '<package xmlns="http://www.idpf.org/2007/opf" version="3.0">'
            '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
            f"<dc:title>{title}</dc:title><dc:creator>{author}</dc:creator></metadata>"
            '<manifest><item id="ch" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>'
            '<spine><itemref idref="ch"/></spine></package>',
        )
        book.writestr(
            "ch1.xhtml",
            '<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Tide line.</p></body></html>',
        )
    return buffer.getvalue()


class BrainBackup(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="wros-brain-backup-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.library = self.root / "Documents" / "Commonplace"
        self.journal = self.library / "store/journal"
        self.journal.mkdir(parents=True)
        checked(self.journal / "00000000000000000001.update", b"first durable edit")
        (self.library / "device-id").write_text("10\n")
        (self.library / "readable").mkdir()
        (self.library / "readable/draft.md").write_text("Derived copy")
        (self.library / "files").mkdir()
        media = b"Immutable media fixture"
        self.media = hashlib.sha256(media).hexdigest()
        (self.library / "files" / self.media).write_bytes(media)
        self.service = backend.Service(self.root / "backup-state")

    def test_brain_backup_tracks_brain_only_saves_and_restores_with_new_identity(self):
        self.service.configure(str(self.root / "encrypted"))
        result = self.service.backup_brain(str(self.library), revision="a" * 64)
        self.assertEqual(result["snapshots"], [])
        self.assertEqual(result["brain_revisions"][str(self.library)], "a" * 64)
        older = result["brain_snapshots"][0]["id"]
        checked(self.journal / "00000000000000000002.update", b"second durable edit")
        result = self.service.backup_brain(str(self.library), automatic=True, revision="b" * 64)
        self.assertEqual(result["brain_revisions"][str(self.library)], "b" * 64)
        target = self.root / "Documents" / "Commonplace-restored-fixture"
        legacy = self.library.with_name("Brain")
        legacy.mkdir()
        with patch.object(Path, "home", return_value=self.root):
            for live in (self.library, legacy):
                with self.assertRaisesRegex(ValueError, "Restore Commonplace to an isolated folder"):
                    self.service.restore(older, str(live / "restore"))
            self.service.restore(older, str(target))
        self.assertNotEqual((target / "device-id").read_text(), "10\n")
        self.assertEqual((target / "files" / self.media).read_bytes(), b"Immutable media fixture")
        self.assertFalse((target / "readable").exists())
        self.assertFalse((target / "store/journal/00000000000000000002.update").exists())
        self.assertTrue((self.journal / "00000000000000000002.update").exists())

    def test_verified_brain_at_record_limit_restores(self):
        self.service.configure(str(self.root / "encrypted"))
        checked(self.journal / "00000000000000000002.update", b"two")
        with patch.object(backend, "MAX_FILES", 4), patch.object(Path, "home", return_value=self.root):
            for count in (2, 3):
                if count == 3:
                    (self.library / "files" / self.media).unlink()
                    checked(self.journal / "00000000000000000003.update", b"three")
                result = self.service.backup_brain(str(self.library), revision=str(count) * 64)
                target = self.root / f"restore-{count}"
                snapshot = self.service.latest()[str(self.library)]["id"]
                self.assertTrue(result["brain_snapshots"])
                self.service.restore(snapshot, str(target))
                self.assertNotEqual((target / "device-id").read_text().strip(), "10")
                for source in [*self.journal.iterdir(), *(self.library / "files").iterdir()]:
                    self.assertEqual((target / source.relative_to(self.library)).read_bytes(), source.read_bytes())
                with self.assertRaises(ValueError):
                    backend.inventory(target)
            checked(self.journal / "00000000000000000004.update", b"four")
            with self.assertRaises(ValueError):
                backend.brain_inventory(self.library)

    def test_pinning_hardlinks_committed_records_and_refuses_corruption(self):
        stage = self.root / "pinned"
        stage.mkdir()
        backend.pin_brain(self.library, stage)
        self.assertEqual((stage / "files" / self.media).stat().st_ino,
                         (self.library / "files" / self.media).stat().st_ino)
        update = self.journal / "00000000000000000001.update"
        update.rename(self.journal / "quarantined")
        self.assertEqual(backend.checked_brain_payload(stage / "store/journal" / update.name, 64),
                         b"first durable edit")
        checked(update, b"broken")
        update.write_bytes(b"truncated")
        self.service.configure(str(self.root / "encrypted"))
        with self.assertRaisesRegex(ValueError, "invalid checksum"):
            self.service.backup_brain(str(self.library))
        self.assertEqual(self.service.snapshots(kind=backend.BRAIN_TAG), [])

    def test_epub_backup_restores_content_entry_and_leaves_books_links_to_rc36_open(self):
        # Filed EPUB: content-addressed entry in files/<sha256> hard-linked to
        # Books/<Author>/<Title>.epub (same inode, one physical copy).
        filed_bytes = minimal_epub("Along the Estuary", "Mira Rao")
        filed_sha = hashlib.sha256(filed_bytes).hexdigest()
        filed_content = self.library / "files" / filed_sha
        filed_content.write_bytes(filed_bytes)
        books_dir = self.library / "Books" / "Rao_Mira"
        books_dir.mkdir(parents=True)
        filed_readable = books_dir / "Along_the_Estuary.epub"
        os.link(filed_content, filed_readable)
        self.assertEqual(filed_content.stat().st_ino, filed_readable.stat().st_ino)

        # Legacy/unfiled EPUB without a private filing map or Books/ link.
        legacy_bytes = minimal_epub("Legacy Monograph", "A. Reader")
        legacy_sha = hashlib.sha256(legacy_bytes).hexdigest()
        (self.library / "files" / legacy_sha).write_bytes(legacy_bytes)

        # Pinning hard-links files/<sha256> to the same inode as the readable
        # link and skips Books/ so the snapshot stores one copy of the bytes.
        stage = self.root / "pinned-epub"
        stage.mkdir()
        backend.pin_brain(self.library, stage)
        self.assertEqual((stage / "files" / filed_sha).stat().st_ino, filed_readable.stat().st_ino)
        self.assertEqual((stage / "files" / legacy_sha).stat().st_ino,
                         (self.library / "files" / legacy_sha).stat().st_ino)
        self.assertFalse((stage / "Books").exists())

        self.service.configure(str(self.root / "encrypted"))
        result = self.service.backup_brain(str(self.library), revision="c" * 64)
        snapshot_id = result["brain_snapshots"][0]["id"]
        target = self.root / "Documents" / "Commonplace-epub-restored"
        with patch.object(Path, "home", return_value=self.root):
            self.service.restore(snapshot_id, str(target))

        # Both EPUB content entries restore byte-for-byte with verified SHA-256.
        self.assertEqual((target / "files" / filed_sha).read_bytes(), filed_bytes)
        self.assertEqual((target / "files" / legacy_sha).read_bytes(), legacy_bytes)
        # wros-backup keeps the rc35 snapshot format: it does not back up or
        # recreate Books/. Recreating Books/<Author>/<Title>.epub as a hard link
        # to files/<sha256> (when x-wros-epub-filing-v1 is present in the Loro
        # store, and omitting it when absent) happens in PagedBrain on rc36 open.
        self.assertFalse((target / "Books").exists())
        self.assertFalse((target / "readable").exists())


if __name__ == "__main__":
    unittest.main()
