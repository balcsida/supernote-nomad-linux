// SPDX-License-Identifier: Apache-2.0
// What Firefox needs to be one of the Nomad's programs: the way out at the left of its bar, the side strips, and pages
// that are turned and not scrolled (PagesChild.sys.mjs). Loaded by nomad.cfg in Firefox's main process.

const { CustomizableUI } = ChromeUtils.importESModule("moz-src:///browser/components/customizableui/CustomizableUI.sys.mjs");

// What a swipe along a strip does: the choice for documents in Settings, "Side strips", or what it is there until
// something is chosen (nomad/ui/src/strips.rs). The keys come from strip-swipe.
// shortcut: as it was when the browser was started; read the file at each swipe once that bothers anybody.
const KEYS = { F13: "left_up", F14: "left_down", F15: "right_up", F16: "right_down" };
const STRIPS = { left_up: "previous", left_down: "next", right_up: "refresh", right_down: "menu" };
for (const line of Services.env.get("NOMAD_STRIPS").split("\n")) {
  const [swipe, does] = line.split("=").map(word => word.trim());
  if (swipe in STRIPS && ["next", "previous", "menu", "refresh", "nothing"].includes(does)) STRIPS[swipe] = does;
}

const DOES = {
  next: win => turn(win, true),
  previous: win => turn(win, false),
  menu: win => win.PanelUI.toggle(),
  // The launcher waits at this pipe; the browser's user may not talk to the screen driver.
  refresh: () => IOUtils.writeUTF8(Services.env.get("XDG_RUNTIME_DIR") + "/refresh", "\n", { mode: "append" }),
};

function turn(win, forward) {
  win.gBrowser.selectedBrowser.browsingContext.currentWindowGlobal?.getActor("NomadPages").sendAsyncMessage("turn", { forward });
}

ChromeUtils.registerWindowActor("NomadPages", {
  parent: { esModuleURI: "chrome://nomad/content/PagesParent.sys.mjs" },
  child: {
    esModuleURI: "chrome://nomad/content/PagesChild.sys.mjs",
    // After the page's own listeners, so that what a page does with a finger itself stays the page's.
    events: {
      touchstart: { mozSystemGroup: true },
      touchmove: { mozSystemGroup: true },
      touchend: { mozSystemGroup: true },
      touchcancel: { mozSystemGroup: true },
      DOMWindowCreated: {},
      StyleSheetApplicableStateChanged: {},
    },
  },
  allFrames: true,
});

const sheets = Cc["@mozilla.org/content/style-sheet-service;1"].getService(Ci.nsIStyleSheetService);
sheets.loadAndRegisterSheet(Services.io.newURI("chrome://nomad/content/touch.css"), sheets.AGENT_SHEET);

CustomizableUI.createWidget({
  id: "nomad-close",
  label: "Close",
  defaultArea: CustomizableUI.AREA_NAVBAR,
  removable: false,
  // With the last window Firefox ends, and keeps its pages for the next start.
  onCommand: event => event.target.ownerDocument.getElementById("cmd_closeWindow").doCommand(),
});

Services.obs.addObserver(win => {
  CustomizableUI.addWidgetToArea("nomad-close", CustomizableUI.AREA_NAVBAR, 0);
  win.windowUtils.loadSheetUsingURIString("chrome://nomad/content/browser.css", win.windowUtils.USER_SHEET);
  win.addEventListener("keydown", event => {
    if (!(event.code in KEYS)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    DOES[STRIPS[KEYS[event.code]]]?.(win);
  }, true);
}, "browser-delayed-startup-finished");
