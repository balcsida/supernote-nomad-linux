// SPDX-License-Identifier: Apache-2.0
// Firefox for the Nomad's e-ink panel: what its settings are until the person changes them.

// Loads nomad.cfg, which brings the page turning and the toolbar.
pref("general.config.filename", "nomad.cfg");
pref("general.config.obscure_value", 0);
pref("general.config.sandbox_enabled", false);

// The panel has 300 dots an inch: a page is as wide as on a small tablet, 702 upright and 936 lying.
pref("layout.css.devPixelsPerPx", "2.0");
pref("browser.uidensity", 2);

// Black on white, greys in pictures alone (nomad/ui/DESIGN.md): Firefox's own colours in place of a page's.
// Settings, General, Contrast Control switches it off.
pref("browser.display.document_color_use", 2);
pref("browser.anchor_color", "#000000");
pref("browser.visited_color", "#000000");
pref("browser.active_color", "#000000");
pref("layout.css.prefers-color-scheme.content-override", 1);
pref("ui.systemUsesDarkTheme", 0);
pref("ui.useAccessibilityTheme", 1);
pref("ui.window", "#ffffff");
pref("ui.windowtext", "#000000");
pref("ui.buttonface", "#ffffff");
pref("ui.buttontext", "#000000");
pref("ui.buttonborder", "#000000");
pref("ui.graytext", "#000000");
pref("ui.highlight", "#000000");
pref("ui.highlighttext", "#ffffff");
pref("ui.selecteditem", "#000000");
pref("ui.selecteditemtext", "#ffffff");
pref("ui.accentcolor", "#000000");
pref("ui.accentcolortext", "#ffffff");
pref("ui.menu", "#ffffff");
pref("ui.menutext", "#000000");
pref("ui.-moz-field", "#ffffff");
pref("ui.-moz-fieldtext", "#000000");
pref("ui.-moz-dialog", "#ffffff");
pref("ui.-moz-dialogtext", "#000000");
pref("ui.-moz-headerbar", "#ffffff");
pref("ui.-moz-headerbartext", "#000000");
pref("ui.-moz-headerbarinactive", "#ffffff");
pref("ui.-moz-headerbarinactivetext", "#000000");
pref("ui.-moz-buttonhoverface", "#ffffff");
pref("ui.-moz-buttonhovertext", "#000000");
pref("ui.-moz-buttonactiveface", "#000000");
pref("ui.-moz-buttonactivetext", "#ffffff");
pref("ui.-moz-menuhover", "#000000");
pref("ui.-moz-menuhovertext", "#ffffff");

// The ad blocker works from the next start on, also for who used the browser before it came with it. Else Firefox looks
// for new add-ons after the start, and has them one start later.
pref("extensions.startupScanScopes", 4);

// After so many pages, turned or opened, the screen is refreshed once, which flashes; 0: never.
pref("nomad.refresh.turns", 6);

// Nothing moves by itself, and a page comes in one change.
pref("ui.prefersReducedMotion", 1);
pref("image.animation_mode", "none");
pref("media.autoplay.default", 5);
pref("media.videocontrols.picture-in-picture.video-toggle.enabled", false);
pref("general.smoothScroll", false);
pref("apz.overscroll.enabled", false);
pref("ui.caretBlinkTime", 0);
pref("widget.gtk.overlay-scrollbars.enabled", false);
// A pen that hovers is no mouse: pages are told that there is only a finger.
pref("ui.primaryPointerCapabilities", 1);
pref("ui.allPointerCapabilities", 1);
pref("dom.w3c_touch_events.enabled", 1);
pref("browser.chrome.toolbar_tips", false);
pref("browser.tabs.hoverPreview.enabled", false);

// Left and opened again, it shows the pages that were open.
pref("browser.startup.page", 3);
// Nothing of the tour for a new user, no advertisements, and no reports to Mozilla, so no notice of them either (more of
// that is in vendor.js, which is Alpine's).
pref("browser.aboutwelcome.enabled", false);
pref("browser.startup.homepage_override.mstone", "ignore");
pref("datareporting.policy.dataSubmissionEnabled", false);
pref("datareporting.policy.firstRunURL", "");
pref("browser.newtabpage.activity-stream.showSponsored", false);
// Mozilla switches things on in running Firefoxes, such as a button for its VPN. Not here.
pref("nimbus.rollouts.enabled", false);
pref("app.normandy.enabled", false);
// The address bar right above searches too.
pref("browser.newtabpage.activity-stream.showSearch", false);
pref("browser.toolbars.bookmarks.visibility", "never");
pref("browser.urlbar.formatting.enabled", false);
pref("sidebar.revamp", false);
pref("browser.tabs.firefox-view.ui-state.opened", false);
pref("extensions.unifiedExtensions.button.always_visible", false);
pref("browser.warnOnQuit", false);
// What asks for a window of its own gets a tab: two windows would lie side by side.
pref("browser.link.open_newwindow.restriction", 0);

// Nothing reads pages aloud: Alpine's Firefox comes without the voices, and says so in a bar over every reader view.
pref("narrate.enabled", false);
pref("media.webspeech.synth.enabled", false);
