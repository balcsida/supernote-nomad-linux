// SPDX-License-Identifier: Apache-2.0
// Pages are turned, not scrolled: on e-ink a page that follows the finger is a smear of half-drawn pictures. A swipe
// moves what lies under the finger by one screen, in one change. touch.css keeps Firefox from scrolling as well.

/// How far a finger has to go to have swiped, in the page's pixels: half a centimetre.
const SWIPE = 30;
/// What stays in sight of the screen before, in the page's pixels: about two lines of text.
const KEPT = 40;
/// How long a page that was turned needs to the screen, in ms: a refresh before that would flash the page before.
const SHOWN = 200;

export class NomadPagesChild extends JSWindowActorChild {
  #from = null;

  handleEvent(event) {
    const touch = event.changedTouches?.[0];
    switch (event.type) {
      case "DOMWindowCreated":
        // Without this there are no events for style sheets.
        if (this.contentWindow.matchMedia("(forced-colors: active)").matches) this.document.styleSheetChangeEventsEnabled = true;
        break;
      case "StyleSheetApplicableStateChanged":
        if (event.applicable) this.#icons(event.stylesheet.cssRules);
        break;
      case "pageshow":
        if (this.contentWindow == this.contentWindow.top && !this.document.hidden) this.#turned();
        break;
      case "touchstart":
        // A second finger zooms, and two move a page that is zoomed in: Firefox's own ways. The page may have its own,
        // too.
        this.#from = event.touches.length == 1 && !event.defaultPrevented && !this.#pages(event.composedTarget)
          ? { x: touch.screenX, y: touch.screenY, target: event.composedTarget } : null;
        break;
      case "touchmove":
        if (event.defaultPrevented) this.#from = null;
        break;
      case "touchend":
        if (this.#from) this.#swiped(touch.screenX - this.#from.x, touch.screenY - this.#from.y, this.#from.target);
        this.#from = null;
        break;
      case "touchcancel":
        this.#from = null;
    }
  }

  receiveMessage({ data: { forward, across } }) {
    const win = this.contentWindow;
    this.#turn(win.document.elementFromPoint(win.innerWidth / 2, win.innerHeight / 2), forward, across);
  }

  /// Many pages cut their icons out of a coloured background with a mask. Black on white takes the background away and
  /// leaves empty boxes, so these get a black one. A mask without a picture only fades something out: that stays.
  /// shortcut: not for masks in a style attribute; look for those once a page that matters has them.
  #icons(rules) {
    for (const rule of rules) {
      const mask = rule.style?.getPropertyValue("mask-image") || rule.style?.getPropertyValue("mask") || "";
      if (/(url|var)\(/.test(mask)) rule.style.setProperty("forced-color-adjust", "none", "important");
      // What a variable holds is not known here, and a fade with text in it must not turn black.
      if (mask.includes("url(")) rule.style.setProperty("background-color", "CanvasText", "important");
      const inside = rule.cssRules ?? rule.styleSheet?.cssRules;
      if (inside) this.#icons(inside);
    }
  }

  /// Whether a finger on `node` is none of ours: on a map, a slider, a page that is zoomed in.
  #pages(node) {
    if (this.contentWindow.visualViewport.scale > 1.01) return true;
    for (; node; node = node.flattenedTreeParentNode) {
      if (node.nodeType == 1 && (node.matches("input[type=range]") || this.contentWindow.getComputedStyle(node).touchAction == "none")) return true;
    }
    return false;
  }

  #swiped(x, y, target) {
    const across = Math.abs(x) > Math.abs(y);
    const way = across ? x : y;
    if (Math.abs(way) >= SWIPE) this.#turn(target, way < 0, across);
  }

  /// Turns the innermost thing around `node` that has more to show in that direction; else the page.
  #turn(node, forward, across = false) {
    const win = this.contentWindow, root = win.document.scrollingElement;
    const [size, seen, at, overflow] = across ? ["scrollWidth", "clientWidth", "scrollLeft", "overflowX"] : ["scrollHeight", "clientHeight", "scrollTop", "overflowY"];
    const more = node => forward ? node[at] + node[seen] < node[size] - 1 : node[at] > 0;
    const move = (node, way) => node.scrollBy({ [across ? "left" : "top"]: forward ? way : -way, behavior: "instant" });
    const turn = (node, way) => { move(node, way); this.#turned(); };
    for (; node; node = node.flattenedTreeParentNode) {
      if (node.nodeType == 1 && node != root && more(node) && ["auto", "scroll"].includes(win.getComputedStyle(node)[overflow])) {
        return turn(node, Math.max(node[seen] - KEPT, node[seen] / 2));
      }
    }
    if (root && more(root)) {
      const seen = across ? win.innerWidth : win.innerHeight - this.#covered(!forward) - KEPT;
      turn(win, seen);
      // What the page keeps standing at the other edge may stand there only now. Both are one change on the screen.
      if (!across) move(win, -this.#covered(forward));
    } else if (win != win.top) {
      this.sendAsyncMessage("turn", { forward, across });
    }
  }

  /// Another page is on the screen: every few of them it is refreshed (Panel).
  #turned() {
    this.contentWindow.setTimeout(() => this.sendAsyncMessage("turned"), SHOWN);
  }

  /// How much of the screen's top, or foot, is under something that does not move with the page.
  #covered(top) {
    const win = this.contentWindow;
    let node = win.document.elementFromPoint(win.innerWidth / 2, top ? 1 : win.innerHeight - 2);
    for (; node; node = node.flattenedTreeParentNode) {
      if (node.nodeType != 1 || !["fixed", "sticky"].includes(win.getComputedStyle(node).position)) continue;
      const box = node.getBoundingClientRect(), covered = top ? box.bottom : win.innerHeight - box.top;
      return covered < win.innerHeight / 3 ? covered : 0;
    }
    return 0;
  }
}
