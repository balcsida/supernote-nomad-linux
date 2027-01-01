#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the databases in this folder that the tests of `ui::sqlite` and `ui::lock` read.

They are made-up copies of the Supernote software's `file_manage.db`: its table of what is
locked, with invented paths; and one of its `settings.db`, with an invented password. Nothing
here comes from anybody's tablet.

Run it with Python 3 (its own sqlite3 module, nothing else) from anywhere:

    python3 ui/fixtures/make.py

It writes the files beside itself, checks each with SQLite, and says what it wrote. The tests
name the rows they expect, so change both together. A log (`-wal`) gets new salts with every
run, so those files differ from run to run; what they say does not.
"""
import os
import shutil
import sqlite3
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
# The table as Android's Room wrote it on the tablet (the layout only was looked at).
TABLE = "CREATE TABLE `encryption_file` (`id` INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, `path` TEXT, `suffix` TEXT, `password` TEXT)"
THEIRS = "/storage/emulated/0/"
work = tempfile.mkdtemp()


def start(name, mode, page=4096, before=()):
    """A new database in the work folder with the table in it."""
    db = sqlite3.connect(os.path.join(work, name), isolation_level=None)
    db.execute(f"PRAGMA page_size={page}")
    for line in before:
        db.execute(line)
    assert db.execute(f"PRAGMA journal_mode={mode}").fetchone()[0] == mode.lower()
    db.execute("PRAGMA wal_autocheckpoint=0")
    db.execute(TABLE)
    return db


def lock(db, path, suffix="note"):
    db.execute("INSERT INTO encryption_file (path, suffix) VALUES (?, ?)", (path, suffix))


def paths(file):
    """What SQLite itself reads in a copy of `file` and its log."""
    look = tempfile.mkdtemp(dir=work)
    for end in ("", "-wal"):
        if os.path.exists(file + end):
            shutil.copy(file + end, os.path.join(look, "x.db" + end))
    db = sqlite3.connect(os.path.join(look, "x.db"))
    try:
        return [row[0] for row in db.execute("SELECT path FROM encryption_file ORDER BY id")]
    finally:
        db.close()


def keep(db, name, expect, log=False):
    """Copies the database as it lies on the disk now, the connection still open, and closes it."""
    for end in ("", "-wal") if log else ("",):
        shutil.copy(os.path.join(work, name + end), os.path.join(HERE, name + end))
    db.close()
    found = paths(os.path.join(HERE, name))
    assert found == expect, (name, found)
    sizes = ", ".join(f"{name + end} {os.path.getsize(os.path.join(HERE, name + end))}" for end in (("", "-wal") if log else ("",)))
    print(f"{sizes}: {len(found)} rows")


# The plain kind, with a journal: a notebook, a folder, a document by the other name of the
# storage, a row without a path, a notebook on a memory card; and a row that was deleted, whose
# letters stay in the file (Android wipes them, this keeps them, to catch a search for bytes).
db = start("journal.db", "DELETE")
db.execute("PRAGMA secure_delete=OFF")
lock(db, THEIRS + "Note/Diary.note")
lock(db, THEIRS + "Note/Unlocked.note")
lock(db, THEIRS + "Document/Private", "")
lock(db, "/sdcard/Document/Letter.pdf", "pdf")
lock(db, None)
lock(db, "/storage/1234-5678/Note/Card.note")
db.execute("DELETE FROM encryption_file WHERE path LIKE '%Unlocked%'")
keep(db, "journal.db", [THEIRS + "Note/Diary.note", THEIRS + "Document/Private", "/sdcard/Document/Letter.pdf", None, "/storage/1234-5678/Note/Card.note"])
assert b"Unlocked.note" in open(os.path.join(HERE, "journal.db"), "rb").read()

# The same file with the table's own page overwritten.
db = sqlite3.connect(os.path.join(HERE, "journal.db"))
(root,) = db.execute("SELECT rootpage FROM sqlite_master WHERE name = 'encryption_file'").fetchone()
db.close()
broken = bytearray(open(os.path.join(HERE, "journal.db"), "rb").read())
broken[(root - 1) * 4096:root * 4096] = b"\xa5" * 4096
open(os.path.join(HERE, "corrupt.db"), "wb").write(broken)
print(f"corrupt.db {len(broken)}: page {root} overwritten")

# With a log, and everything still only in the log: the table and its row.
db = start("wal.db", "WAL")
lock(db, THEIRS + "Note/Diary.note")
keep(db, "wal.db", [THEIRS + "Note/Diary.note"], log=True)
assert b"Diary" not in open(os.path.join(HERE, "wal.db"), "rb").read()

# Three rows in the database file from before it had a log; then, in the log only and one
# commit each, one of them deleted and another added. No frame in this log is stale.
db = start("wal-deleted.db", "DELETE")
for name in ("Diary", "Unlocked", "Plans"):
    lock(db, f"{THEIRS}Note/{name}.note")
assert db.execute("PRAGMA journal_mode=WAL").fetchone()[0] == "wal"
db.execute("DELETE FROM encryption_file WHERE path LIKE '%Unlocked%'")
lock(db, THEIRS + "Note/Letters.note")
keep(db, "wal-deleted.db", [f"{THEIRS}Note/{name}.note" for name in ("Diary", "Plans", "Letters")], log=True)
assert b"Unlocked.note" in open(os.path.join(HERE, "wal-deleted.db"), "rb").read()

# A log that was begun again: three rows, one commit each, all written into the database
# file (a checkpoint); then one row deleted, which starts the log from its top with new salts. The frames
# of the first round that lie further down are stale: they still show the deleted row.
db = start("wal-stale.db", "WAL")
for name in ("Diary", "Unlocked", "Plans"):
    lock(db, f"{THEIRS}Note/{name}.note")
old = os.path.getsize(os.path.join(work, "wal-stale.db-wal"))
assert db.execute("PRAGMA wal_checkpoint(FULL)").fetchone()[0] == 0
db.execute("DELETE FROM encryption_file WHERE path LIKE '%Unlocked%'")
log = open(os.path.join(work, "wal-stale.db-wal"), "rb").read()
assert len(log) == old and log.rindex(b"Unlocked.note") > 32 + 2 * (24 + 4096), "no stale frames"
keep(db, "wal-stale.db", [f"{THEIRS}Note/Diary.note", f"{THEIRS}Note/Plans.note"], log=True)

# A path too long for its page: the rest of it lies on overflow pages.
db = start("overflow.db", "DELETE")
lock(db, THEIRS + "Note/Diary.note")
lock(db, THEIRS + "Note/" + "long " * 1800 + ".note")
lock(db, THEIRS + "Note/Plans.note")
keep(db, "overflow.db", [THEIRS + "Note/Diary.note", THEIRS + "Note/" + "long " * 1800 + ".note", THEIRS + "Note/Plans.note"])

# Small pages, other tables around it and 100 rows: the table has pages that only point to
# other pages, and so has the list of tables on page 1.
db = start("interior.db", "DELETE", page=512, before=("CREATE TABLE android_metadata (locale TEXT)", "CREATE TABLE room_master_table (id INTEGER PRIMARY KEY, identity_hash TEXT)"))
books = [f"{THEIRS}Note/Book {number:03}.note" for number in range(100)]
for book in books:
    lock(db, book)
keep(db, "interior.db", books)
pages = open(os.path.join(HERE, "interior.db"), "rb").read()
assert pages[100] == 5 and sum(pages[at] == 5 for at in range(512, len(pages), 512)) >= 1, "no interior pages"

# Text in UTF-16, which the reader refuses.
db = start("utf16.db", "DELETE", before=("PRAGMA encoding='UTF-16le'",))
lock(db, THEIRS + "Note/Diary.note")
keep(db, "utf16.db", [THEIRS + "Note/Diary.note"])

shutil.rmtree(work)

# The settings, a name and a value in each row: another password and a row without a value
# before the one that locks files. That is "Made-up!1" as the Supernote software keeps it since
# 2026, made with OpenSSL's AES-256-GCM: the key is the bytes 0 to 31, the nonce 100 to 111.
SEALED = "v1$ZGVmZ2hpamtsbW5vBXq6A1ScJr8PhdUzXEjASMTa5iJ0GbcBCw=="
db = sqlite3.connect(os.path.join(work, "settings.db"), isolation_level=None)
db.execute("CREATE TABLE t_varchar(_id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, value TEXT )")
db.executemany("INSERT INTO t_varchar (name, value) VALUES (?, ?)", [("lock_screen_password", "not this one"), ("token", None), ("file_lock_password", SEALED), ("refresh_state", "1")])
db.close()
shutil.copy(os.path.join(work, "settings.db"), HERE)
print("settings.db: 4 rows")
