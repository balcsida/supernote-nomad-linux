-- SPDX-License-Identifier: AGPL-3.0-only
--- KOReader on the Supernote Nomad's Linux system: a full-screen window of our compositor, on an e-ink
-- panel of 16 greys. Not a desktop: no keyboard, no pointer, no colours, no light. Built on KOReader's own
-- SDL device, which brings the window, the fingers and the pen.
--
-- Loaded in place of KOReader's own choice of a device by the `koreader` script, which lies next to it.

-- The kind of SDL device that has nothing of the emulator's.
local SDLDevice = require("device/sdl/device")
local Event = require("ui/event")
local ffi = require("ffi")
local C = ffi.C
local logger = require("logger")
local util = require("util")
require("ffi/linux_input_h")

local function yes() return true end
local function no() return false end

local STATE = os.getenv("NOMAD_STATE") or "/cache/mainline/settings"

local Nomad = SDLDevice:extend{
    model = "Supernote Nomad",
    isDesktop = no,
    display_dpi = 300,
    isDefaultFullscreen = yes,
    hasEinkScreen = yes,
    hasColorScreen = no,
    -- The side strips: page keys and a menu key. No keyboard, so KOReader shows its own.
    hasKeys = yes,
    hasKeyboard = no,
    hasDPad = no,
    supportsGamepad = no,
    startTextInput = function() end,
    stopTextInput = function() end,
    hasBattery = yes,
    hasWifiToggle = yes,
    hasSeamlessWifiToggle = yes,
    -- Sleeping and switching off are the system's (sleepd, Settings), with KOReader or without.
    canSuspend = no,
    canOpenLink = no,
    canExternalDictLookup = no,
    hasSystemFonts = no,
}

--- What a swipe along a strip does: the choice for documents in Settings, "Side strips", or what it is
-- there until something is chosen (nomad/ui/src/strips.rs). F13 to F16 come from strip-swipe.
local STRIPS = {
    [1073741928] = { "left_up", "previous" },
    [1073741929] = { "left_down", "next" },
    [1073741930] = { "right_up", "refresh" },
    [1073741931] = { "right_down", "menu" },
}
local DOES = { next = "LPgFwd", previous = "LPgBack", menu = "Menu", refresh = "StripRefresh", nothing = "StripNothing" }

function Nomad.stripKey(code)
    local name, does = STRIPS[code][1], STRIPS[code][2]
    local file = io.open(STATE .. "/settings.txt")
    if file then
        for line in file:lines() do
            local word = line:match("^%s*strip_reader_" .. name .. "%s*=%s*(.-)%s*$")
            if word then does = DOES[word] and word or STRIPS[code][2] end
        end
        file:close()
    end
    return DOES[does]
end

function Nomad:init()
    -- The SDL device makes its window's framebuffer itself; ours is that one with the panel's ways.
    package.loaded["ffi/framebuffer_SDL3"] = require("device/nomad/framebuffer")
    SDLDevice.init(self)
    self.powerd = require("device/nomad/powerd"):new{ device = self }

    for code in pairs(STRIPS) do
        self.input.event_map[code] = "StripNothing"
    end
    self.input:registerEventAdjustHook(function(input, ev)
        if ev.type == C.EV_KEY and STRIPS[ev.code] and ev.value == 1 then
            input.event_map[ev.code] = Nomad.stripKey(ev.code)
        end
    end)
    -- SDL's names for KEY_SLEEP and KEY_WAKEUP, which sleepd presses.
    for code, what in pairs{ [1073742082] = "Suspend", [1073742083] = "Resume" } do
        self.input.event_map[code] = what
        self.input.event_map_adapter[what] = function(ev) if ev.value == 1 then return what end end
    end
    self.input.event_map_adapter.StripNothing = function() end
    self.input.event_map_adapter.StripRefresh = function(ev)
        if ev.value == 1 then return Event:new("FullRefresh") end
    end
end

--- sleepd's word that the tablet is about to sleep, and that it is awake again. Sleeping itself, and what the
-- panel shows meanwhile, is the system's: here only the place in the book is kept, and timers and clock put right.
function Nomad:setEventHandlers(UIManager)
    UIManager.event_handlers.Suspend = function() self:_beforeSuspend(false) end
    UIManager.event_handlers.Resume = function() self:_afterResume(false) end
    -- What follows needs a loaded device; the first tick still comes before a book or a menu.
    UIManager:nextTick(function()
        self.hideMenuEntries()
        self.setLook()
    end)
end

--- Entries that do nothing here: a schedule for the light, a stand-in that says it is one, page-turn buttons.
-- The person's own menu order (KOReader's settings/reader_menu_order.lua) can bring them back.
local HIDDEN = { "autowarmth", "keep_alive", "physical_buttons_setup" }

function Nomad.hideMenuEntries()
    for _, menu in ipairs{ "reader", "filemanager" } do
        local order = require("ui/elements/" .. menu .. "_menu_order")
        for _, entries in pairs(order) do
            util.arrayRemove(entries, function(t, i) return not util.arrayContains(HIDDEN, t[i]) end)
        end
        order["KOMenu:disabled"] = HIDDEN
    end
end

--- How books look until the person chooses otherwise. A book opened before keeps its own look.
local LOOK = {
    copt_h_page_margins = { 50, 50 }, -- 8 mm
    copt_t_page_margin = 50,
    copt_b_page_margin = 30,
    copt_font_size = 24,
    copt_word_expansion = 5, -- per cent; without it lines set flush have wide gaps
    show_bottom_menu = false, -- a touch at the top brings the menu alone, one at the bottom the book's settings
}

--- Once, so that a choice taken back later stays taken back; again after settings came over from Android.
function Nomad.setLook()
    if G_reader_settings:isTrue("nomad_look") then return end
    for key, value in pairs(LOOK) do
        if G_reader_settings:hasNot(key) then G_reader_settings:saveSetting(key, value) end
    end
    -- The status line: a thin bar as wide as the text. KOReader saves its own whole at the first book, so one
    -- that is still like that was not chosen.
    local line = require("apps/reader/modules/readerfooter").default_settings
    if util.tableEquals(G_reader_settings:readSetting("footer") or line, line) then
        line = util.tableDeepCopy(line)
        line.progress_style_thin, line.progress_margin, line.container_bottom_padding = true, true, 8
        G_reader_settings:saveSetting("footer", line)
    end
    G_reader_settings:makeTrue("nomad_look")
end

--- The document the tablet's start opens again (nomad/ui/src/last.rs); KOReader calls this when it has
-- opened one, and without one when it has closed it.
function Nomad:notifyBookState(_, document)
    if not document then return end
    local part = STATE .. "/last.part"
    local file, err = io.open(part, "w")
    if not file then return logger.warn("the last document was not kept:", err) end
    file:write(document.file)
    file:close()
    os.rename(part, STATE .. "/last.txt")
end

--- Wi-Fi is switched by the system's own program, which also keeps the choice.
function Nomad:initNetworkManager(NetworkMgr)
    function NetworkMgr:turnOnWifi(complete_callback)
        local ok = os.execute("settings wifi on") == 0
        if complete_callback then complete_callback() end
        return ok
    end
    function NetworkMgr:turnOffWifi(complete_callback)
        os.execute("settings wifi off")
        if complete_callback then complete_callback() end
    end
    function NetworkMgr:getNetworkInterfaceName() return "wlan0" end
    -- The interface stays there with the radio off; its lowest flag says whether it is up.
    function NetworkMgr:isWifiOn()
        local file = io.open("/sys/class/net/wlan0/flags")
        if not file then return false end
        local flags = tonumber(file:read("*l"))
        file:close()
        return flags ~= nil and flags % 2 == 1
    end
    NetworkMgr.isConnected = NetworkMgr.ifHasAnAddress
end

return Nomad
