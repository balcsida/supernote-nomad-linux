// SPDX-License-Identifier: Apache-2.0
// A frame inside a page that has nothing to turn hands the swipe to the page around it.
export class NomadPagesParent extends JSWindowActorParent {
  receiveMessage({ data }) {
    this.browsingContext.top.currentWindowGlobal?.getActor("NomadPages").sendAsyncMessage("turn", data);
  }
}
