#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The tablet's companion on the computer, over the USB cable. A proof of concept: README.md says what it fakes.

    companion.py find                          is the tablet there, and what has it got
    companion.py fetch DIR [--from TABLETDIR]  copies the planner's to-dos from the tablet into DIR
    companion.py check DIR                     how many of them the reader can learn from, and why not the others
    companion.py teach DIR OUT [--model M]     teaches the reader (nomad/recognise/tools/teach.py), new model in OUT
    companion.py put OUT [--to TABLETDIR | --install]
                                               copies a model to the tablet: to a trial folder in /tmp, or with
                                               --install in place of the reader's own (the old one stays beside it)
    companion.py read TODO.ics [--with TABLETDIR]
                                               the tablet reads that to-do's writing with its own and the trial model

The to-dos are somebody's handwriting: they go from the tablet to DIR and nowhere else.
"""
import argparse, base64, collections, functools, hashlib, http.server, io, os, re, select, socket, subprocess, sys, tarfile, tempfile, termios, threading, time

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(here, "..", "nomad", "recognise", "tools"))
TODOS = "/cache/mainline/settings/planner/todos"     # the planner's, in the image
READER = "/var/lib/nomad/recognise"                 # the reader's model, on the data partition
TRIAL = "/tmp/companion/model"                       # gone at the tablet's next start
FILES = ("model.onnx", "letters.txt", "words.tsv")


def find():
    """The tablet's serial port and the computer's network card to it."""
    # shortcut: macOS only (ioreg), Linux has /dev/serial/by-id and /sys/class/net, add them with the first Linux user
    said = subprocess.run(["ioreg", "-r", "-c", "IOUSBHostDevice", "-n", "Supernote Nomad mainline test", "-l"], capture_output=True, text=True).stdout
    port, card = (re.search(r'"%s" = "([^"]+)"' % key, said) for key in ("IOCalloutDevice", "BSD Name"))
    if not port or not card: sys.exit("No tablet on USB (it must be attached and running our Linux).")
    return port[1], card[1]


def shell(port, command, limit=30):
    """Runs shell text on the tablet's serial shell (docs/shell.md): what it printed, and its exit status."""
    # Nothing here may block on the tablet: the shell would be stuck until the cable is pulled. Give commands a timeout.
    # In brackets, so that a `cd` or an `exit` in it is not the shell's own.
    tag = "x%d" % os.getpid()
    fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        a = termios.tcgetattr(fd)
        a[0] = a[1] = a[3] = 0                           # raw on this side: the tablet's side does the echo
        a[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
        termios.tcsetattr(fd, termios.TCSANOW, a)
        # The marks are typed in two pieces, so the echo of the typed line does not hold them.
        out = ("\necho B''EGIN%s; ( %s\n) 2>&1; echo E''ND%s $?\n" % (tag, command, tag)).encode()
        begin, end = ("BEGIN%s" % tag).encode(), ("END%s " % tag).encode()
        got, sent, start = b"", 0, time.time()
        while time.time() - start < limit:
            r, w, _ = select.select([fd], [fd] if sent < len(out) else [], [], 0.2)
            if w: sent += os.write(fd, out[sent:sent + 4096])
            if not r: continue
            got += os.read(fd, 65536)
            e = got.rfind(end)
            if e >= 0 and b"\n" in got[e:]:
                body = got[got.rfind(begin, 0, e) + len(begin):e].lstrip(b"\r\n")
                return body.decode("utf8", "replace").replace("\r\n", "\n"), int(got[e + len(end):].split()[0])
        sys.exit("The tablet did not answer in %g s." % limit)
    finally:
        os.close(fd)


def must(port, command, limit=30):
    said, status = shell(port, command, limit)
    if status: sys.exit("On the tablet `%s` failed (%d):\n%s" % (command, status, said))
    return said


class Files(http.server.SimpleHTTPRequestHandler):
    """Gives the tablet's wget the files of one folder, and takes what it posts into the same folder."""
    def do_POST(self):
        with open(os.path.join(self.directory, os.path.basename(self.path)), "wb") as file:
            left = int(self.headers["Content-Length"])
            while left > 0:
                piece = self.rfile.read(min(left, 1 << 20))
                if not piece: break
                file.write(piece); left -= len(piece)
        self.send_response(200 if left == 0 else 400); self.send_header("Content-Length", "0"); self.end_headers()

    def log_message(self, *args): pass


class Link:
    """A folder on the computer that the tablet reaches at `url`, over the cable only."""
    def __init__(self, card, folder):
        said = subprocess.run(["ifconfig", card], capture_output=True, text=True).stdout
        address = re.search(r"inet6 (fe80:[0-9a-f:]+)", said)        # both ends have one by themselves: nothing to set up
        if not address: sys.exit("The network card %s to the tablet has no IPv6 address." % card)
        server = type("Server", (http.server.ThreadingHTTPServer,), {"address_family": socket.AF_INET6})
        self.server = server(socket.getaddrinfo("%s%%%s" % (address[1], card), 0, socket.AF_INET6)[0][4], functools.partial(Files, directory=folder))
        self.url = "http://[%s%%usb0]:%d" % (address[1], self.server.server_address[1])

    def __enter__(self):
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *_): self.server.shutdown(); self.server.server_close()


def quote(text):
    return "'" + text.replace("'", "'\\''") + "'"


def strokes(ics):
    """A to-do's pen strokes as `notes read` takes them (a stroke a line, `x,y x,y ...`), and its text."""
    lines = re.sub(r"\r?\n[ \t]", "", open(ics, encoding="utf8", errors="replace").read()).splitlines()
    prop = {l.split(":", 1)[0].split(";")[0]: l.split(":", 1)[1] for l in lines if ":" in l}
    return prop.get("X-NOMAD-INK", "").replace("/", "\n").replace(":", ","), prop.get("SUMMARY", "")


def usable(folder):
    """Counts the to-do files of a folder by what the teaching makes of them; the key None is the usable ones."""
    import teach                                       # its own rules, not a copy of them
    paths = sorted(os.path.join(d, f) for d, _, fs in os.walk(folder) for f in fs if f.endswith(".ics"))
    found = [teach.todo(path) for path in paths]
    good = [f for f in found if not isinstance(f, str)]
    counts = collections.Counter(f for f in found if isinstance(f, str))
    if good:
        with tempfile.TemporaryDirectory() as tmp:
            rows = teach.tool("draw", os.path.join(tmp, "one"), lines=["2\t1.2\t" + ink for _, ink in good])
        counts.update("more than one line of writing" if row != "1" else None for row in rows)
    return counts


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter, usage="companion.py COMMAND ...")
    sub = ap.add_subparsers(dest="command", required=True)
    sub.add_parser("find")
    p = sub.add_parser("fetch"); p.add_argument("dir"); p.add_argument("--from", dest="source", default=TODOS)
    p = sub.add_parser("check"); p.add_argument("dir")
    p = sub.add_parser("teach"); p.add_argument("dir"); p.add_argument("out"); p.add_argument("--model", default=os.path.join(here, "..", "nomad", "recognise", "model"))
    p = sub.add_parser("put"); p.add_argument("model"); p.add_argument("--to", default=TRIAL); p.add_argument("--install", action="store_true")
    p = sub.add_parser("read"); p.add_argument("todo"); p.add_argument("--with", dest="trial", default=TRIAL)
    args = ap.parse_args()

    if args.command == "find":
        port, card = find()
        print("Tablet on %s, network card %s." % (port, card))
        print(must(port, "echo Linux $(uname -r); for d in %s %s; do echo \"$d: $(timeout 10 find $d -type f 2>/dev/null | wc -l) files\"; done" % (TODOS, READER)), end="")

    elif args.command == "fetch":
        port, card = find()
        with tempfile.TemporaryDirectory() as tmp, Link(card, tmp) as link:
            if shell(port, "test -d %s" % quote(args.source))[1]: sys.exit("The tablet has no folder %s." % args.source)
            # As base64: busybox wget posts a file only up to its first zero byte.
            must(port, "mkdir -p /tmp/companion && timeout 60 tar c -C %s . | base64 > /tmp/companion/todos.tar && timeout 60 wget -q -T 10 -O /dev/null --post-file /tmp/companion/todos.tar %s/todos.tar; s=$?; rm -f /tmp/companion/todos.tar; test $s = 0"
                 % (quote(args.source), quote(link.url)), 150)
            with tarfile.open(fileobj=io.BytesIO(base64.b64decode(open(os.path.join(tmp, "todos.tar"), "rb").read()))) as tar:
                names = [m.name for m in tar.getmembers() if m.isfile()]
                os.makedirs(args.dir, exist_ok=True)
                tar.extractall(args.dir, filter="data")
        print("%d files from the tablet's %s are in %s." % (len(names), args.source, args.dir))

    elif args.command == "check":
        import teach
        counts = usable(args.dir)
        good = counts.pop(None, 0)
        print("%d to-dos, %d to learn from (teaching wants %d at the least, 150 and more are better)." % (good + sum(counts.values()), good, teach.LEAST))
        for why, count in counts.most_common(): print("  %d not: %s" % (count, why))
        sys.exit(0 if good >= teach.LEAST else 1)

    elif args.command == "teach":
        sys.exit(subprocess.run(["uv", "run", os.path.join(here, "..", "nomad", "recognise", "tools", "teach.py"), args.dir, args.model, args.out]).returncode)

    elif args.command == "put":
        missing = [name for name in FILES if not os.path.isfile(os.path.join(args.model, name))]
        if missing: sys.exit("No model in %s: %s missing." % (args.model, ", ".join(missing)))
        port, card = find()
        to = quote(READER if args.install else args.to)
        sums = "".join("%s  %s\n" % (hashlib.sha256(open(os.path.join(args.model, name), "rb").read()).hexdigest(), name) for name in FILES)
        with Link(card, os.path.abspath(args.model)) as link:
            # Whole into a folder beside, checked, and only then in the place of the old one, which stays as .old.
            must(port, "rm -rf {0}.new && mkdir -p {0}.new && cd {0}.new && {{ for f in {1}; do timeout 120 wget -q -T 10 -O $f {2}/$f || break; done; printf '{3}' | sha256sum -c -s; }}"
                 .format(to, " ".join(FILES), quote(link.url), sums.replace("\n", "\\n")), 400)
        must(port, "rm -rf {0}.old; if test -e {0}; then mv {0} {0}.old; fi && mv {0}.new {0} && sync".format(to), 60)
        print("The model is on the tablet in %s%s." % (READER if args.install else args.to, ", the one before it beside it as .old" if args.install else ""))

    elif args.command == "read":
        ink, text = strokes(args.todo)
        if not ink: sys.exit("No pen strokes in %s." % args.todo)
        port, card = find()
        print("its text now:  %s" % text)
        with tempfile.TemporaryDirectory() as tmp, Link(card, tmp) as link:
            open(os.path.join(tmp, "ink"), "w").write(ink + "\n")
            for name, folder in (("the tablet's ", READER), ("the trial's  ", args.trial)):
                said, status = shell(port, "if test -f {0}/model.onnx; then timeout 20 wget -q -T 10 -O - {1}/ink | NOMAD_READER={0} timeout 60 notes read; else echo '(no model in {0})'; fi".format(quote(folder), quote(link.url)), 90)
                print("%s  %s" % (name, said.strip() if status == 0 else "failed (%d): %s" % (status, said.strip())))


if __name__ == "__main__":
    main()
