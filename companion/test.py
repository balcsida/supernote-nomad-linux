# SPDX-License-Identifier: Apache-2.0
"""python3 companion/test.py: which to-dos count for teaching, and the strokes as the tablet's reader takes them."""
import os, sys, tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import companion, teach

INK = "X-NOMAD-INK:10:20 30:40.5/50:60 70:80\r\n"
with tempfile.TemporaryDirectory() as tmp:
    def todo(name, body, kind="VTODO"):
        path = os.path.join(tmp, name + ".ics")
        open(path, "w", newline="").write("BEGIN:VCALENDAR\r\nBEGIN:%s\r\n%sEND:%s\r\nEND:VCALENDAR\r\n" % (kind, body, kind))
        return path
    # A long line is folded, as the planner writes it.
    good = todo("good", "SUMMARY:buy mi\r\n lk\\, eggs\r\n" + INK)
    assert teach.todo(good) == ("buy milk, eggs", "10,20 30,40.5;50,60 70,80")
    assert companion.strokes(good) == ("10,20 30,40.5\n50,60 70,80", "buy milk\\, eggs")
    assert "reader's own" in teach.todo(todo("unread", "SUMMARY:buy mjlk\r\nX-NOMAD-READ:1\r\n" + INK))
    assert "no pen strokes" in teach.todo(todo("typed", "SUMMARY:typed\r\n"))
    assert teach.todo(todo("empty", INK)) == "no text"
    assert teach.todo(todo("event", "SUMMARY:dentist\r\n" + INK, "VEVENT")) == "not a to-do"
    assert len(teach.todos(tmp)) == 1
print("ok")
