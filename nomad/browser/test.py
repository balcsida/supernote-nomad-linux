# What test.sh checks, from inside its container: "ok: …" or "FAILED: …" for each, as nomad/koreader/test-on-pc.sh does.
import json, os, re, socket, struct, subprocess, sys, threading, time

failed = []
def is_(what, got, want=True):
    print(f"ok: {what}" if got == want else f"FAILED: {what}: {got!r}, not {want!r}")
    got == want or failed.append(what)

def until(question, seconds=5):
    """Asks until the answer is yes, or time is up."""
    end = time.time() + seconds
    while not (answer := question()) and time.time() < end: time.sleep(0.1)
    return answer

def out(command): return subprocess.run(command, shell=True, capture_output=True, text=True).stdout.strip()
def workspace(): return out("swaymsg -t get_workspaces | jq -r '.[] | select(.focused).name'")
def alive(): return [name for name in ("firefox-esr", "keyboard") if out(f"ps -o stat,comm | grep -v '^Z' | grep -w {name}")]

class Firefox:
    """The launcher with Firefox's own test protocol on: runs JavaScript in the page or in the browser's window."""
    def __init__(self, *options):
        self.log = open("/tmp/browser.log", "w")
        self.process = subprocess.Popen(["browser", "--marionette", "--remote-allow-system-access", *options], stdout=self.log, stderr=self.log)
        self.count = 0
        def connected():
            try: self.file = socket.create_connection(("127.0.0.1", 2828)).makefile("rwb")
            except OSError: return False
            return True
        if not until(connected, 30): sys.exit("FAILED: Firefox did not start\n" + open("/tmp/browser.log").read()[-1500:])
        self.answer(); self.ask("WebDriver:NewSession", capabilities={})
    def answer(self):
        size = b""
        while (byte := self.file.read(1)) != b":": size += byte
        return json.loads(self.file.read(int(size)))
    def ask(self, name, **with_):
        self.count += 1
        text = json.dumps([0, self.count, name, with_]).encode()
        self.file.write(b"%d:%s" % (len(text), text)); self.file.flush()
        _, _, error, result = self.answer()
        if error: raise RuntimeError(f"{name}: {error['message']}")
        return result
    def run(self, code, where):
        self.ask("Marionette:SetContext", value=where)
        return self.ask("WebDriver:ExecuteScript", script=code, args=[], sandbox="system" if where == "chrome" else "default").get("value")
    def page(self, code): return self.run(code, "content")
    def window(self, code): return self.run(code, "chrome")
    def swipe(self, start, end):
        self.ask("Marionette:SetContext", value="content")
        move = lambda y, ms: {"type": "pointerMove", "duration": ms, "x": 300, "y": y}
        finger = [move(start, 0), {"type": "pointerDown", "button": 0}, *(move(start + (end - start) * i // 6, 20) for i in range(1, 7)), {"type": "pointerUp", "button": 0}]
        self.ask("WebDriver:PerformActions", actions=[{"type": "pointer", "id": "finger", "parameters": {"pointerType": "touch"}, "actions": finger}])
        time.sleep(0.3)
    def strip(self, key): self.window(f"window.dispatchEvent(new KeyboardEvent('keydown', {{code: '{key}', bubbles: true}}))"); time.sleep(0.3)
    def place(self, field):
        """Where a field of the page is on the screen, in the panel's pixels."""
        x, y = self.page(f"const r = document.querySelector('{field}').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]")
        return x * 2, (y + self.window("return gBrowser.selectedBrowser.getBoundingClientRect().y")) * 2

class Mouse:
    """A mouse for the compositor, which has none without a screen: wlr-virtual-pointer, spoken by hand."""
    def __init__(self):
        self.socket = socket.socket(socket.AF_UNIX); self.socket.connect("/run/user/0/wayland-1")
        self.send(1, 1, struct.pack("=I", 2)); self.send(1, 0, struct.pack("=I", 3))
        name, kind = None, b"zwlr_virtual_pointer_manager_v1\0"
        while name is None:
            head = self.socket.recv(8, socket.MSG_WAITALL); to, size = struct.unpack("=II", head)
            body = self.socket.recv((size >> 16) - 8, socket.MSG_WAITALL) if size >> 16 > 8 else b""
            if to == 2 and kind in body: name, = struct.unpack_from("=I", body)
        self.send(2, 0, struct.pack("=II", name, len(kind)) + kind + struct.pack("=II", 1, 4)); self.send(4, 0, struct.pack("=II", 0, 5))
    def send(self, to, what, body): self.socket.sendall(struct.pack("=II", to, 8 + len(body) << 16 | what) + body)
    def click(self, x, y):
        self.send(5, 1, struct.pack("=IIIII", 0, int(x), int(y), 1404, 1872)); self.send(5, 4, b"")
        for down in (1, 0): self.send(5, 2, struct.pack("=III", 0, 0x110, down)); self.send(5, 4, b"")
        time.sleep(0.15)
    def type(self, text):
        """Touches our keyboard's keys: five rows at the foot of the screen; "<" is Backspace and "\\n" Enter."""
        for letter in text:
            row = next((r for r, keys in enumerate(["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"]) if letter in keys), None)
            if row is None: x, row = {"<": (111, 3), "\n": (108, 4), " ": (60, 4)}[letter]
            else: keys = ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"][row]; x = 60 + 12 * (keys.index(letter) + 0.5 - len(keys) / 2)
            self.click(x * 11.7, 1252 + 124 * (row + 0.5))

def picture(name): subprocess.run(["grim", f"/shots/{name}.png"])

PAGE = """<!doctype html><meta name=viewport content="width=device-width"><title>Test</title><style>body { background: #eee; color: #777 } header { position: sticky; top: 0; height: 40px; background: #ccc }
@media all { .icon { mask: url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'><circle r='9'/></svg>"); background: #08f } }
.sign::before { content: ""; --i: url(x.svg); mask: var(--i); background-color: currentColor } .fade { mask-image: linear-gradient(black, transparent); background: #08f }</style>
<header>Site <i class=icon></i><i class=sign></i><i class=fade>fade</i></header><form onsubmit="document.title = 'Sent'; return false"><input id=text><input id=secret type=password><button>Send</button></form>""" + "".join(f"<p>Paragraph {n} of a long page, to see what a turn does with it." for n in range(200))
open("/tmp/page.html", "w").write(PAGE); os.chmod("/tmp/page.html", 0o644)

# A profile from before the ad blocker came with the browser; the second start below has it.
BLOCKER = "/usr/lib/firefox-esr/browser/extensions/uBlock0@raymondhill.net.xpi"
os.rename(BLOCKER, "/tmp/blocker")

# Its way in: a workspace of its own, a user of its own.
firefox, mouse = Firefox("file:///tmp/page.html"), Mouse()
is_("it has a workspace of its own", until(lambda: workspace() == "browser"))
pid = out("pgrep -u browser -o -x firefox-esr")
is_("it runs as a user of its own, who sees no settings and no files", (out(f"stat -c %U /proc/{pid}"), os.listdir(f"/proc/{pid}/root/cache")), ("browser", []))

# Our defaults: all of them known, and none overruled by Firefox's.
defaults = re.findall(r'^pref\("([^"]+)", (.+)\);$', open("/nomad/browser/firefox/prefs.js").read(), re.M)
LOOK = "const b = Services.prefs.getDefaultBranch(''), n = %s; return {32: () => b.getStringPref(n), 64: () => b.getIntPref(n), 128: () => b.getBoolPref(n)}[b.getPrefType(n)]?.()"
is_("every default holds", [name for name, value in defaults if firefox.window(LOOK % json.dumps(name)) != json.loads(value)], [])
is_("the bar has a Close button, at its left", firefox.window("return document.querySelector('#nav-bar-customization-target').firstElementChild.id"), "nomad-close")
is_("pages get black on white", firefox.page("const s = getComputedStyle(document.body); return [s.color, s.backgroundColor, matchMedia('(forced-colors: active)').matches]"), ["rgb(0, 0, 0)", "rgb(255, 255, 255)", True])

is_("icons that are cut out with a mask are black, a fade is not", firefox.page("const c = (s, p) => getComputedStyle(document.querySelector(s), p).backgroundColor; return [c('.icon'), c('.sign', '::before'), c('.fade')]"), ["rgb(0, 0, 0)", "rgb(0, 0, 0)", "rgb(255, 255, 255)"])

# The panel's refresh, whose program always fails here (test.sh): the browser goes on, and ends, all the same.
TURNS = "return ChromeUtils.importESModule('chrome://nomad/content/PagesParent.sys.mjs').Panel.turns"
time.sleep(0.5); is_("a page that was opened counts once", firefox.window(TURNS), 1)

# What keeps Firefox from scrolling with a real finger, which there is none of here. Its own menus do scroll.
is_("a finger scrolls no page by itself", (firefox.page("return getComputedStyle(document.querySelector('p')).touchAction"), firefox.window("return getComputedStyle(document.documentElement).touchAction")), ("pinch-zoom", "auto"))

# A swipe and a strip turn a page, in one change, and what was at the edge stays in sight.
firefox.page("window.scrolls = 0; addEventListener('scroll', () => window.scrolls++)")
firefox.swipe(700, 300)
at, tall, scrolls = firefox.page("return [scrollY, innerHeight, window.scrolls]")
is_("a swipe turns a page, in one change", (tall - 120 < at < tall - 40, scrolls), (True, 1))
firefox.swipe(300, 700); is_("and back", firefox.page("return scrollY") < 1)
firefox.strip("F14"); is_("the left strip turns a page", firefox.page("return scrollY") > tall - 120)
firefox.strip("F13"); is_("and back", firefox.page("return scrollY") < 1)
firefox.strip("F15"); is_("the right strip refreshes the screen", until(lambda: os.path.exists("/tmp/refreshed")))
flashes = lambda: len(open("/tmp/refreshed").read().split())
before = flashes()
for n in range(5): firefox.strip("F14")
time.sleep(1.5); early = flashes() - before; firefox.strip("F14")
is_("every sixth page refreshes it too", (early, until(lambda: flashes() - before)), (0, 1))
firefox.page("scrollTo(0, 0)"); picture("page")

# Typing: the keyboard comes with a field, takes its room from the page, and goes again.
mouse.click(*firefox.place("#text"))
is_("the keyboard comes, and the page makes room", until(lambda: firefox.page("return innerHeight") < tall - 250))
mouse.type("hello<w x"); is_("letters, space and Backspace", firefox.page("return document.querySelector('#text').value"), "hellw x")
picture("keyboard")
mouse.click(*firefox.place("#secret")); time.sleep(0.4); mouse.type("abc\n")
is_("a password, and Enter sends the form", firefox.page("return [document.querySelector('#secret').value, document.title]"), ["abc", "Sent"])
time.sleep(0.5); picture("question") # whether to keep the password
mouse.click(600, 1000); is_("it goes with a touch on the page", until(lambda: firefox.page("return innerHeight") == tall))

# The tablet's root shell listens on port 2323: no page gets there, whatever the settings say.
heard = []
def listen(port):
    server = socket.create_server(("127.0.0.1", port)); server.settimeout(5)
    try: server.accept(); heard.append(port)
    except OSError: pass
for port in (2323, 2324): threading.Thread(target=listen, args=(port,), daemon=True).start()
try: firefox.window("Services.prefs.setStringPref('network.security.ports.banned', '1')")
except RuntimeError: pass
firefox.page("for (const port of [2323, 2324]) fetch(`http://127.0.0.1:${port}/`, {method: 'POST', mode: 'no-cors', body: 'id'}).catch(() => 0)")
until(lambda: 2324 in heard); time.sleep(1); is_("no page reaches the root shell's port", heard, [2324])

# Its way out, with what was downloaded.
firefox.page("const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['one'])); a.download = 'paper.txt'; document.body.append(a); a.click()")
until(lambda: os.path.exists("/home/browser/Downloads/paper.txt")); time.sleep(0.5)
is_("no errors of ours", firefox.window("return Services.console.getMessageArray().map(m => m.message).filter(m => /nomad|Pages(Child|Parent)/i.test(m))"), [])
firefox.window("document.getElementById('nomad-close').click()")
is_("Close ends it, well", firefox.process.wait(15), 0)
is_("the first screen is back, and nothing is left running", (until(lambda: workspace() == "1"), until(lambda: not alive())), (True, True))
is_("the download is among the files", out("cat /cache/files/Download/paper.txt"), "one")

# Opened again, by someone who meant harm: links in its folders, which root must not follow.
out("rm -r /home/browser/Downloads; ln -s /etc /home/browser/Downloads; ln -s /etc/passwd /home/browser/.config/gtk-3.0; chown -h browser /home/browser/Downloads /home/browser/.config/gtk-3.0")
before = out("ls -lR /etc | sha256sum"); os.rename("/tmp/blocker", BLOCKER)
firefox = Firefox()
is_("the page that was open is there again", until(lambda: "page.html" in firefox.window("return gBrowser.selectedBrowser.currentURI.spec"), 10))
is_("the ad blocker is on at once, in a profile without it", until(lambda: firefox.window("return WebExtensionPolicy.getByID('uBlock0@raymondhill.net')?.active")))
firefox.window("""ChromeUtils.importESModule("resource://gre/modules/NativeManifests.sys.mjs").NativeManifests.lookupManifest("storage", "uBlock0@raymondhill.net",
    { extension: { id: "uBlock0@raymondhill.net" }, url: "", envType: "addon_parent", manifestVersion: 2, logError() {}, preprocessors: {} }).then(found => window.found = JSON.stringify(found?.manifest.data), e => window.found = String(e))""")
is_("it gets its settings", json.loads(until(lambda: firefox.window("return window.found"))), json.load(open("/nomad/browser/firefox/ublock.json"))["data"])
firefox.window("document.getElementById('nomad-close').click()"); firefox.process.wait(15)
is_("root follows no links that Firefox's user made", (out("ls -lR /etc | sha256sum"), os.listdir("/cache/files/Download")), (before, ["paper.txt"]))
sys.exit(bool(failed))
