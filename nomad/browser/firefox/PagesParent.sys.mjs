// SPDX-License-Identifier: Apache-2.0
/// The screen's refresh: one flash that clears the shadows e-ink collects.
export const Panel = {
  turns: 0,
  // The launcher waits at this pipe; the browser's user may not talk to the screen driver.
  refresh() {
    this.turns = 0;
    IOUtils.writeUTF8(Services.env.get("XDG_RUNTIME_DIR") + "/refresh", "\n", { mode: "append" });
  },
  turned() {
    const most = Services.prefs.getIntPref("nomad.refresh.turns");
    if (most && ++this.turns >= most) this.refresh();
  },
};

export class NomadPagesParent extends JSWindowActorParent {
  receiveMessage({ name, data }) {
    if (name == "turned") {
      // Only what is on the screen: add-ons and tabs at the back have pages too.
      const browser = this.browsingContext.top.embedderElement;
      if (browser && browser == browser.ownerDocument.defaultView.gBrowser?.selectedBrowser) Panel.turned();
    }
    // A frame inside a page that has nothing to turn hands the swipe to the page around it.
    else this.browsingContext.top.currentWindowGlobal?.getActor("NomadPages").sendAsyncMessage("turn", data);
  }
}
