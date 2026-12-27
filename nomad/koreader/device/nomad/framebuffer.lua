-- SPDX-License-Identifier: AGPL-3.0-only
--- The Nomad's screen: an SDL window whose picture is grey, one byte a pixel (so KOReader dithers pictures to
-- the panel's 16 greys), and the screen driver's flashes for the refreshes that ask for one. All other changes
-- need no request: the driver compares each picture with the panel and drives what differs, black and white at
-- once and the greys after it.

local BB = require("ffi/blitbuffer")
local SDL = require("ffi/SDL3")
local SDLScreen = require("ffi/framebuffer_SDL3")
local Window = require("device/nomad/wayland")
local ffi = require("ffi")
local logger = require("logger")
local C = ffi.C
require("ffi/posix_h")
pcall(ffi.cdef, "bool SDL_GetWindowSizeInPixels(SDL_Window *, int *, int *);")

-- The screen driver's requests (nomad/ebc-rs): flash the panel; flash an area once nothing moves any more.
local REFRESH, CLEAN = 0xc0016440, 0x40086448

local Screen = SDLScreen:extend{ fb_bpp = 8 }

function Screen:init()
    self.card = C.open("/dev/dri/card0", bit.bor(C.O_RDWR, C.O_CLOEXEC))
    if self.card < 0 then logger.warn("no screen driver: no flashes") end
    SDLScreen.init(self)
end

--- The window's size in the panel's pixels. SDL's own is in the compositor's, two of them to one, and touches
-- are reported in it: SDL.w and SDL.h are what KOReader's event code scales them to.
function Screen:_newBB()
    local w, h = ffi.new("int[1]"), ffi.new("int[1]")
    SDL.SDL.SDL_GetWindowSizeInPixels(SDL.screen, w, h)
    SDL.w, SDL.h = w[0], h[0]
    if not self.window then self.window = Window:open(SDL.SDL, SDL.screen) end

    local rotation, inverse = 0, 0
    if self.bb then
        rotation, inverse = self.bb:getRotation(), self.bb:getInverse()
        self.bb:free()
    end
    local memory, stride = self.window:resize(SDL.w, SDL.h)
    self.sdl_bb = BB.new(SDL.w, SDL.h, BB.TYPE_BBRGB32, memory, stride) -- what the compositor takes
    self.bb = BB.new(SDL.w, SDL.h, BB.TYPE_BB8)
    self.bb:setRotation(rotation)
    self.bb:setInverse(inverse)
end

function Screen:resize(w, h)
    SDL.win_w, SDL.win_h = w, h
    self:_newBB()
    self.bb:fill(BB.COLOR_WHITE)
    self:refreshPartial(0, 0, self:getWidth(), self:getHeight())
end

function Screen:_show(x, y, w, h)
    local bb = self.full_bb or self.bb
    x, y, w, h = bb:getBoundedRect(x, y, w, h)
    self.sdl_bb:setRotation(bb:getRotation())
    self.sdl_bb:setInverse(bb:getInverse())
    self.sdl_bb:blitFrom(bb, x, y, x, y, w, h)
    self.window:show(bb:getPhysicalRect(x, y, w, h))
    return x, y, w, h
end

function Screen:refreshPartialImp(x, y, w, h)
    if not self.dummy then self:_show(x, y, w, h) end
end

function Screen:refreshFullImp(x, y, w, h)
    if self.dummy then return end
    self:_show(x, y, w, h)
    if self.card < 0 then return end
    -- The driver flashes at once, with the picture it has: that must be this one.
    self.window:wait(100)
    C.ioctl(self.card, ffi.cast("unsigned long", REFRESH), ffi.new("uint8_t[1]", 1))
end

--- Where a rectangle of the window lies on the panel, whose own frame is the landscape one.
-- shortcut: held upside down (auto-rotate only) the opposite area is named; the driver is told the turn when
-- the compositor's answer to it is worth asking for.
function Screen:onPanel(x, y, w, h)
    local px, py, pw, ph = (self.full_bb or self.bb):getPhysicalRect(x, y, w, h)
    if self.sdl_bb.w < self.sdl_bb.h then
        px, py, pw, ph = py, self.sdl_bb.w - px - pw, ph, pw
    end
    return px, py, px + pw, py + ph
end

--- A flash that KOReader wants for a part only: a dialog that closed, a picture.
function Screen:_clean(x, y, w, h)
    if self.dummy then return end
    x, y, w, h = self:_show(x, y, w, h)
    if self.card < 0 then return end
    C.ioctl(self.card, ffi.cast("unsigned long", CLEAN), ffi.new("uint16_t[4]", self:onPanel(x, y, w, h)))
end
Screen.refreshFlashPartialImp = Screen._clean
Screen.refreshFlashUIImp = Screen._clean

function Screen:close()
    if self.card >= 0 then C.close(self.card) end
    SDLScreen.close(self)
end

return Screen
