// SPDX-License-Identifier: GPL-2.0
//! Driver for the Rockchip EBC, the e-ink controller of the RK3566/RK3568.
//!
//! The controller's own lookup-table mode does the per-pixel work: it gets the previous and the
//! next picture (4 bits per pixel) plus the waveform as a table, and drives the panel through
//! all phases by itself. A change is first drawn in black or white on the fast path (see
//! `fast`), which starts within a few frames; greys get their real level when nothing has been
//! drawn for a moment, in one pass over the whole picture. When the panel has come to rest, the
//! white around what was erased gets a short kick that takes the grey fringe off it (see
//! `Panel::rest`).
//!
//! Ink can skip the desktop altogether: on request (`IOCTL_INK`) the driver listens to the pen
//! itself and draws its strokes straight onto the fast path. The notes app draws the same
//! strokes into its page a little later, with the same code (`ink`), and takes over from there.
//!
//! Register layout and sequences follow the C driver by Samuel Holland
//! (https://github.com/smaeul/linux, branch rk35/ebc-drm-v5).
//!
//! The file has two halves: `Panel` is the hardware, in safe Rust. The rest registers a display
//! with the kernel's graphics stack (KMS); the kernel has no Rust interface for that yet, so it
//! is written against the C functions directly.

use core::{
    ffi::{
        c_char,
        c_int,
        c_uint,
        c_void, //
    },
    mem::{
        offset_of,
        size_of,
        zeroed, //
    },
    ptr,
    sync::atomic::{
        AtomicBool,
        AtomicI64,
        AtomicPtr,
        AtomicU32,
        AtomicUsize,
        Ordering::Relaxed, //
    },
};
use kernel::{
    bindings,
    clk::{
        Clk,
        Hertz, //
    },
    container_of,
    device::{
        self,
        Bound,
        Core, //
    },
    dma::{
        Coherent,
        Device as _,
        DmaMask, //
    },
    error::{
        from_err_ptr,
        to_result, //
    },
    firmware::Firmware,
    io::{
        mem::IoMem,
        Io, //
    },
    of,
    platform,
    prelude::*,
    regulator::{
        Enabled,
        Regulator, //
    },
    sync::{
        new_condvar,
        new_mutex,
        static_lock_class,
        CondVar,
        Mutex, //
    },
    time::{
        delay::fsleep,
        msecs_to_jiffies,
        Delta, //
    },
    types::Opaque,
    uaccess::{
        UserPtr,
        UserSlice, //
    }, //
};

mod fast;
mod hint;
mod ink;
mod wbf;

const REG_SIZE: usize = 0x5000;

const DSP_START: usize = 0x00;
const DSP_START_OUT_LOW: u32 = 1 << 31;
const DSP_START_SW_BURST_CTRL: u32 = 1 << 12;
const DSP_START_FRM_START: u32 = 1 << 0;
const EPD_CTRL: usize = 0x04;
const EPD_CTRL_SDDW_MODE: u32 = 1 << 6;
const DSP_CTRL: usize = 0x08;
const DSP_CTRL_LUT_MODE: u32 = 1 << 28;
const DSP_HTIMING0: usize = 0x0c;
const DSP_HTIMING1: usize = 0x10;
const DSP_VTIMING0: usize = 0x14;
const DSP_VTIMING1: usize = 0x18;
const DSP_ACT_INFO: usize = 0x1c;
const WIN_CTRL: usize = 0x20;
const WIN_CTRL_WIN_EN: u32 = 1 << 18;
const WIN_MST0: usize = 0x24;
const WIN_MST1: usize = 0x28;
const WIN_VIR: usize = 0x2c;
const WIN_ACT: usize = 0x30;
const WIN_DSP: usize = 0x34;
const WIN_DSP_ST: usize = 0x38;
const INT_STATUS: usize = 0x3c;
const INT_DSP_END_CLR: u32 = 1 << 9;
const INT_LINE_FLAG_MSK: u32 = 1 << 7;
const INT_DSP_FRM_MSK: u32 = 1 << 6;
const INT_FRM_END_MSK: u32 = 1 << 4;
const INT_DSP_END_ST: u32 = 1 << 1;
const CONFIG_DONE: usize = 0x50;
const LUT_DATA: usize = 0x1000;
const MAX_PHASES: usize = (REG_SIZE - LUT_DATA) / (4 * wbf::WORDS_PER_PHASE);

/// Panel timings in pixels and lines, named as in `struct drm_display_mode`.
struct Mode {
    hdisplay: u32,
    hsync_start: u32,
    hsync_end: u32,
    htotal: u32,
    hskew: u32,
    vdisplay: u32,
    vsync_start: u32,
    vsync_end: u32,
    vtotal: u32,
    width_mm: u32,
    height_mm: u32,
}

// shortcut: fixed timings of the Supernote Nomad's ED078KC2 (from the vendor device tree, 16-bit
// source bus), read them from the device tree when a second panel needs this driver.
//
// The pauses of a line are shorter than the vendor's (in source clocks: 9, 14 and 12 where it has
// 15, 18 and 17), so that a frame lasts 12.15 ms at our slower clock, as measured on the stock
// system (12.16 ms); with the vendor's pauses it lasted 12.82 ms and every phase drove 5% longer.
// In time the pauses are 78% of the vendor's. If lines ever show shifted or torn, put 120, 144
// and 136 back here.
const MODE: Mode = Mode {
    hdisplay: 1872,
    hsync_start: 1872 + 72,
    hsync_end: 1872 + 72 + 112,
    htotal: 1872 + 72 + 112 + 96,
    hskew: 272,
    vdisplay: 1404,
    vsync_start: 1404 + 2,
    vsync_end: 1404 + 2 + 1,
    vtotal: 1404 + 2 + 1 + 4,
    width_mm: 158,
    height_mm: 119,
};

// The pixel clock comes straight from one of three fixed sources. The vendor's timings want
// 272 MHz; 250 MHz is the nearest rate below, and the line above is shortened to make up for it.
// The controller must divide the clock by eight itself: handing it a 33.33 MHz clock undivided
// gives the right frame time and streaks instead of a picture (tried 2026-12-26).
const DCLK_MHZ: u32 = 250;

/// Pixels the 16-bit source bus takes per clock.
const PIXELS_PER_SDCK: u32 = 8;

/// Bytes per line of a 4-bit picture; the low half of a byte is the left pixel.
const PITCH: usize = (MODE.hdisplay / 2) as usize;

type Regs<'a> = IoMem<'a, REG_SIZE>;

/// Programs the timings and returns the value of DSP_START between refreshes.
fn set_mode(io: &Regs<'_>, m: &Mode) -> u32 {
    // Horizontal timings are counted in source driver clocks. Linux orders a line as
    // display, front porch, sync, back porch; the controller as sync, back porch, display.
    let (hdisplay, htotal, hskew) =
        (m.hdisplay / PIXELS_PER_SDCK, m.htotal / PIXELS_PER_SDCK, m.hskew / PIXELS_PER_SDCK);
    let hsync = (m.hsync_end - m.hsync_start) / PIXELS_PER_SDCK;
    let hact_start = htotal - m.hsync_start / PIXELS_PER_SDCK;
    let vsync = m.vsync_end - m.vsync_start;
    let vact_start = m.vtotal - m.vsync_start;
    let size = m.vdisplay << 16 | m.hdisplay;

    io.write32((htotal - hskew) << 16 | (hsync + hskew) << 8 | EPD_CTRL_SDDW_MODE, EPD_CTRL);
    // Byte order for the 16-bit bus, one source clock per 8 pixel clocks.
    io.write32(2 << 30 | DSP_CTRL_LUT_MODE | (PIXELS_PER_SDCK - 1) << 16, DSP_CTRL);
    io.write32(htotal << 16 | hsync, DSP_HTIMING0);
    // "- 1" is a fixed delay in the controller's timing sequence.
    io.write32((hact_start + hdisplay) << 16 | (hact_start - 1), DSP_HTIMING1);
    io.write32(m.vtotal << 16 | vsync, DSP_VTIMING0);
    io.write32((vact_start + m.vdisplay) << 16 | vact_start, DSP_VTIMING1);
    io.write32(size, DSP_ACT_INFO);
    // FIFO thresholds (depth - 16), 16-beat bus bursts, 4 bits per pixel input.
    io.write32(496 << 19 | WIN_CTRL_WIN_EN | 7 << 10 | 240 << 2, WIN_CTRL);
    io.write32(size, WIN_VIR);
    io.write32(size, WIN_ACT);
    io.write32(size, WIN_DSP);
    io.write32(vact_start << 16 | hact_start, WIN_DSP_ST);
    // Only "all phases done" is left unmasked.
    io.write32(INT_DSP_END_CLR | INT_LINE_FLAG_MSK | INT_DSP_FRM_MSK | INT_FRM_END_MSK, INT_STATUS);

    hdisplay << 16 | DSP_START_SW_BURST_CTRL
}

/// Drives the panel from picture `prev` to picture `next` (bus addresses) with the waveform in
/// `lut`, and returns when the controller has finished.
fn refresh(io: &Regs<'_>, dsp_start: u32, lut: &[u32], prev: u32, next: u32) -> Result {
    start(io, dsp_start, lut, prev, next)?;
    finish(io, dsp_start, lut.len() / wbf::WORDS_PER_PHASE)
}

/// Microseconds the controller takes for `phases` frames.
fn duration(phases: usize) -> i64 {
    (phases as u32 * MODE.htotal * MODE.vtotal / DCLK_MHZ).into()
}

/// The first half of `refresh`: sets the controller going.
fn start(io: &Regs<'_>, dsp_start: u32, lut: &[u32], prev: u32, next: u32) -> Result {
    let phases = lut.len() / wbf::WORDS_PER_PHASE;
    for (i, &word) in lut.iter().enumerate() {
        io.try_write32(word, LUT_DATA + 4 * i)?;
    }
    io.write32(dsp_start, DSP_START);
    io.write32(next, WIN_MST0);
    io.write32(prev, WIN_MST1);
    io.write32(1, CONFIG_DONE);
    io.write32(dsp_start | (phases as u32 - 1) << 2 | DSP_START_FRM_START, DSP_START);
    Ok(())
}

/// The second half of `refresh`: waits until the controller has done its `phases`.
fn finish(io: &Regs<'_>, dsp_start: u32, phases: usize) -> Result {
    // shortcut: polls instead of sleeping on the interrupt (the kernel's Rust completion cannot
    // be reused after it fired); costs a wake-up every 2 ms during a refresh only.
    let mut result = Err(ETIMEDOUT);
    for _ in 0..phases * 10 + 100 {
        fsleep(Delta::from_millis(2));
        let status = io.read32(INT_STATUS);
        if status & INT_DSP_END_ST != 0 {
            io.write32(status | INT_DSP_END_CLR, INT_STATUS);
            result = Ok(());
            break;
        }
    }
    // Source and gate outputs low while the panel rests.
    io.write32(dsp_start | DSP_START_OUT_LOW, DSP_START);
    result
}

/// The controller with its clocks, the waveform file and the two pictures it reads.
struct Panel<'a> {
    dev: &'a device::Device<Bound>,
    io: Regs<'a>,
    hclk: Clk,
    dclk: Clk,
    firmware: Firmware,
    /// Temperature range of the waveform file in use.
    temp: usize,
    /// Room for the waveform of a pass.
    lut: KVec<u32>,
    /// One chunk of the black/white waveform for the fast path.
    chunk_lut: KVec<u32>,
    /// Chunks a pixel on the fast path takes.
    chunks: u8,
    /// What the panel shows; for a pixel with a countdown, which way it goes (`fast::heading`).
    shown: KVVec<u8>,
    /// What it should show: `frame`, except where the pen has left ink that the desktop has
    /// not drawn yet.
    wanted: KVVec<u8>,
    /// What the desktop wants shown.
    frame: KVVec<u8>,
    /// The drawing mode of every pixel, as programs set them; see `hint`.
    hints: KVVec<u8>,
    /// The rectangles of the last request for hints, as it gave them.
    rects: KVec<u8>,
    /// Everything in black and white: the C driver's "fast" mode.
    two_level: bool,
    /// A grey that may not show a draft is waiting: its pass comes without the usual pause.
    direct: bool,
    /// "Zero waveform" mode is asked for, and entered: nothing is drawn until it is switched
    /// off, while the supplies stay on and the controller keeps sending frames of no drive.
    zero: bool,
    resting: bool,
    /// A phase sequence to play, as the request gave it.
    sequence: Option<KVec<u8>>,
    /// The drive of every pixel in the sequence being played (0 none, 1 to black, 2 to white),
    /// as a picture for the controller.
    phases: KVVec<u8>,
    /// A sequence has drawn on the panel behind the back of `shown`.
    scribbled: bool,
    /// The picture for a sleeping tablet; `off` asks for it, and `asleep` says it is showing.
    off_screen: KVVec<u8>,
    off: bool,
    asleep: bool,
    /// The system itself sleeps, or is about to: nothing is driven, and the clocks are off.
    suspended: bool,
    /// Ink straight from the pen, if a program asked for it.
    ink: Option<Ink>,
    /// Where the pen's tip was at its last sample, if it was down.
    pen_at: Option<(i32, i32)>,
    /// Columns and lines that may hold ink the desktop has not drawn.
    inked: Option<((usize, usize), (usize, usize))>,
    /// What the panel showed when it last came to rest, and whether it has been driven since:
    /// what `rest` goes by.
    rested: KVVec<u8>,
    moved: bool,
    /// Chunks each pixel on the fast path still has to go.
    countdown: KVVec<u8>,
    /// The copies of the three pictures above that the controller reads. Their memory is not
    /// cached, which makes it about a hundred times too slow to work in.
    dma_shown: Coherent<'a, [u8]>,
    dma_wanted: Coherent<'a, [u8]>,
    dma_countdown: Coherent<'a, [u8]>,
    /// Number of pixels with a countdown, and the columns and lines they are in.
    running: usize,
    active: ((usize, usize), (usize, usize)),
    /// Some pixel needs a pass: it shows a grey or should.
    slow: bool,
    /// A flashing pass over the whole picture was asked for; it removes the shadows that the
    /// other changes leave behind.
    flash: bool,
    /// The same for one area (columns, lines), which a program asked to have cleaned, and when
    /// it last asked: the pass waits until the panel has been quiet for a while.
    clean: Option<((usize, usize), (usize, usize))>,
    clean_at: i64,
    dsp_start: u32,
    /// The display is on. The clocks are running then, and until the end of a chunk that was
    /// on its way when the display went off: the registers hang the bus without them.
    enabled: bool,
    /// The controller is running a chunk, and `work` has let go of the lock for that time.
    flying: bool,
    /// What it is running is a chunk of the fast path, which new ink can join (see `join`).
    chunking: bool,
    /// Set once the panel's real content is known to match `prev`.
    cleared: bool,
    trace: Trace,
}

/// The kernel's clock, in nanoseconds.
fn now() -> i64 {
    // SAFETY: Callable anywhere.
    unsafe { bindings::ktime_get() }
}

/// For measuring (the `pen_trace` setting): how long the pen's samples waited until the
/// controller had their ink, stroke by stroke.
#[derive(Default)]
struct Trace {
    /// When the samples came whose ink the controller does not have yet.
    waiting: [i64; 16],
    held: usize,
    /// The tip is up, and the stroke's numbers go out when nothing waits any more.
    up: bool,
    count: i64,
    joined: i64,
    first: i64,
    sum: i64,
    worst: i64,
    /// How long the supplies took to come on, if they had to during this stroke.
    power: i64,
}

impl Trace {
    /// The controller has the ink of a sample that came at `at`.
    fn done(&mut self, at: i64) {
        let took = now() - at;
        if self.count == 0 {
            self.first = took;
        }
        (self.count, self.sum, self.worst) = (self.count + 1, self.sum + took, self.worst.max(took));
    }

    /// A sample that came at `at` has been drawn; `joined` if into the chunk that is running.
    fn sample(&mut self, at: i64, joined: bool) {
        if joined {
            self.joined += 1;
            self.done(at);
        } else if self.held < self.waiting.len() {
            self.waiting[self.held] = at;
            self.held += 1;
        }
    }

    /// A chunk has started: the controller has everything drawn so far.
    fn handed(&mut self, dev: &device::Device<Bound>) {
        for at in self.waiting.into_iter().take(core::mem::take(&mut self.held)) {
            self.done(at);
        }
        if self.up {
            self.lifted(dev);
        }
    }

    /// The tip is up: the stroke's numbers go into the kernel's log, if that is asked for.
    fn lifted(&mut self, dev: &device::Device<Bound>) {
        self.up = self.held > 0;
        if self.up {
            return;
        }
        if value(setting::PEN_TRACE) != 0 && self.count > 0 {
            dev_info!(
                dev,
                "pen: {} samples reached the controller after {} us at first, {} us on average, {} us at worst; {} joined a running chunk; supplies {} us\n",
                self.count,
                self.first / 1000,
                self.sum / self.count / 1000,
                self.worst / 1000,
                self.joined,
                self.power / 1000
            );
        }
        *self = Trace::default();
    }
}

/// One chunk of the black/white waveform for temperature range `temp`, and the chunks a pixel
/// takes; `lut` is working room.
fn chunked(firmware: &Firmware, temp: usize, lut: &mut [u32]) -> Result<(KVec<u32>, u8)> {
    let du = wbf::Wbf::new(firmware.data()).ok_or(EINVAL)?.ebc_lut(wbf::mode::DU, temp, lut);
    let du = du.filter(|&phases| phases > 0).ok_or(EINVAL)?;
    let (frames, chunks) = fast::chunking(du);
    let mut chunk_lut = KVec::from_elem(0u32, frames * wbf::WORDS_PER_PHASE, GFP_KERNEL)?;
    fast::chunk_lut(&lut[..du * wbf::WORDS_PER_PHASE], frames, chunks, &mut chunk_lut);
    Ok((chunk_lut, chunks))
}

impl Panel<'_> {
    /// Reads the panel's temperature and switches to the waveforms for it. The supply chip only
    /// measures while the rails are on, and the fast path's table can only change while no pixel
    /// has a countdown: both hold at the start of a pass.
    fn sense(&mut self) {
        let mut milli = 1000 * value(setting::TEMPERATURE) as c_int;
        // SAFETY: The name is a C string. A zone found is only used for this one read.
        // shortcut: nothing holds the zone in between; it goes away only if sy7636a-hwmon is
        // unloaded at that very moment. Take a reference when the kernel offers one to drivers.
        let read = if milli > 0 {
            0 // someone set the temperature by hand
        } else {
            unsafe {
                let zone = bindings::thermal_zone_get_zone_by_name(c"epd-thermal".as_ptr());
                bindings::thermal_zone_get_temp(zone, &mut milli) // refuses an error pointer itself
            }
        };
        // 0 is what the chip says before it has measured.
        // shortcut: so a panel at or below 0 degrees keeps the last range; fine for a tablet.
        if read != 0 || !(1000..=60_000).contains(&milli) {
            return;
        }
        let Some(temp) = wbf::Wbf::new(self.firmware.data()).map(|w| w.temp_index(milli / 1000)) else { return };
        if temp == self.temp {
            return;
        }
        match chunked(&self.firmware, temp, &mut self.lut) {
            Ok((chunk_lut, chunks)) => {
                dev_info!(self.dev, "panel at {} degrees: waveform range {}\n", milli / 1000, temp);
                (self.temp, self.chunk_lut, self.chunks) = (temp, chunk_lut, chunks);
            }
            Err(e) => dev_err!(self.dev, "no waveform for {} degrees: {:?}\n", milli / 1000, e),
        }
    }

    /// Clocks on and timings set; the first time also clears the panel to white.
    fn enable(&mut self) -> Result {
        if self.flying || self.suspended {
            // Off and on again within one chunk: the clocks never stopped. In the system's
            // sleep: `resume` starts them.
            self.enabled = true;
            return Ok(());
        }
        self.clocks_on()?;
        self.enabled = true;
        self.dsp_start = set_mode(&self.io, &MODE);
        if !self.cleared {
            // INIT takes any picture to white, and both pictures start out white.
            let _power = self.power()?;
            self.show(wbf::mode::INIT)?;
            self.cleared = true;
        }
        Ok(())
    }

    /// Switches the panel's supplies on until the returned value is dropped: logic, then the
    /// +-15 V rails, then VCOM, and off in reverse.
    fn power(&self) -> Result<[Regulator<Enabled>; 3]> {
        let panel = Regulator::<Enabled>::get(self.dev, c"panel")?;
        let vdrive = Regulator::<Enabled>::get(self.dev, c"vdrive")?;
        let vcom = Regulator::<Enabled>::get(self.dev, c"vcom")?;
        Ok([vcom, vdrive, panel])
    }

    /// Something is left for `work` to do.
    fn busy(&self) -> bool {
        self.enabled && !self.suspended && (self.running > 0 || self.slow || self.flash || self.clean.is_some() || self.zero || self.off || self.sequence.is_some() || self.moved)
    }

    fn disable(&mut self) {
        if core::mem::take(&mut self.enabled) && !self.flying && !self.suspended {
            self.clocks_off(); // otherwise `chunk_finish` does it, or `suspend` has
        }
    }

    fn clocks_off(&self) {
        self.dclk.disable_unprepare();
        self.hclk.disable_unprepare();
    }

    fn clocks_on(&self) -> Result {
        self.hclk.prepare_enable()?;
        if let Err(e) = self.dclk.prepare_enable() {
            self.hclk.disable_unprepare();
            return Err(e);
        }
        Ok(())
    }

    /// The system wakes. The controller sat in a power domain that was off with the system,
    /// so it has forgotten its timings; the panel itself still shows what `shown` says.
    fn resume(&mut self) {
        self.suspended = false;
        if !self.enabled {
            return;
        }
        match self.clocks_on() {
            Ok(()) => self.dsp_start = set_mode(&self.io, &MODE),
            Err(e) => {
                // Without its clocks the controller's registers hang the bus: the display
                // stays off until someone enables it again.
                dev_err!(self.dev, "no clocks after sleep: {:?}\n", e);
                self.enabled = false;
            }
        }
    }

    /// One pass: runs waveform `mode` from `shown` to `wanted`. GC16 redraws the whole picture,
    /// which is what cleans it; any other moves only the pixels that change. The panel must have
    /// power and no pixel a countdown.
    fn show(&mut self, mode: usize) -> Result {
        self.pass(mode, None)
    }

    /// `show`, or with an area a flashing pass that redraws that area and moves, like any
    /// other pass, the pixels elsewhere that change.
    fn pass(&mut self, mode: usize, area: Option<((usize, usize), (usize, usize))>) -> Result {
        if !self.enabled {
            return Err(ENODEV);
        }
        self.sense();
        let waveforms = wbf::Wbf::new(self.firmware.data()).ok_or(EINVAL)?;
        let phases = waveforms.ebc_lut(mode, self.temp, &mut self.lut).filter(|&p| p > 0).ok_or(EINVAL)?;
        if mode != wbf::mode::GC16 || area.is_some() {
            wbf::leave_unchanged(&mut self.lut[..phases * wbf::WORDS_PER_PHASE]);
        }
        // SAFETY: The controller reads its pictures only inside `refresh`, and whoever uses
        // `self` holds the lock around it.
        unsafe {
            self.dma_shown.as_mut().copy_from_slice(&self.shown);
            self.dma_wanted.as_mut().copy_from_slice(&self.wanted);
            if let Some((x, y)) = area {
                fast::nudge(self.dma_shown.as_mut(), &self.wanted, MODE.hdisplay as usize, x, y);
            }
        }
        VALUES[setting::DRIVEN].fetch_add(1, Relaxed);
        if let (Some((x, y)), true) = (area, value(setting::PEN_TRACE) != 0) {
            dev_info!(self.dev, "cleaning {}..{} by {}..{}, {} phases\n", x.0, x.1, y.0, y.1, phases);
        }
        refresh(
            &self.io,
            self.dsp_start,
            &self.lut[..phases * wbf::WORDS_PER_PHASE],
            self.dma_shown.dma_address() as u32,
            self.dma_wanted.dma_address() as u32,
        )?;
        fast::remember(&mut self.rested, &self.shown);
        self.shown.copy_from_slice(&self.wanted);
        if mode == wbf::mode::GC16 {
            // What has flashed has no fringe left and counts as rested: `rest` finds nothing
            // there. Around an area, the pixels that changed have moved.
            let (x, y) = area.unwrap_or(((0, MODE.hdisplay as usize), (0, MODE.vdisplay as usize)));
            for line in y.0..y.1 {
                let bytes = line * PITCH + x.0 / 2..line * PITCH + x.1.div_ceil(2);
                self.rested[bytes.clone()].copy_from_slice(&self.shown[bytes]);
            }
            self.moved |= area.is_some();
        }
        Ok(())
    }

    /// Shows the picture for a sleeping tablet, with the waveform that leaves the least behind.
    /// With `sleep_keeps_page` the page stays instead, and what is not white in the picture (a
    /// small label) is laid on it: only those pixels change, and nothing flashes.
    fn sleep(&mut self) -> Result {
        (self.inked, self.asleep, self.slow) = (None, true, false);
        if value(setting::SLEEP_KEEPS_PAGE) != 0 {
            self.wanted.copy_from_slice(&self.frame);
            fast::overlay(&mut self.wanted, &self.off_screen, PITCH);
            return self.settle();
        }
        self.wanted.copy_from_slice(&self.off_screen);
        self.show(wbf::mode::GC16)
    }

    /// Awake again: the desktop's picture comes back.
    fn wake(&mut self) {
        if core::mem::take(&mut self.asleep) {
            self.wanted.copy_from_slice(&self.frame);
            (self.slow, self.direct) = (true, true);
        }
    }

    /// Carries the hints of the last request out again, after a change of the default.
    fn rehint(&mut self) {
        let corner = |r: &[u8], at: usize| i32::from_ne_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
        let rects = self.rects.chunks_exact(24).map(|r| (r[0] & 0xf0, [corner(r, 8), corner(r, 12), corner(r, 16), corner(r, 20)]));
        hint::fill(&mut self.hints, MODE.hdisplay as usize, value(setting::DEFAULT_HINT) as u8, rects);
    }

    /// The pass for the pixels the fast path left alone.
    fn settle(&mut self) -> Result {
        (self.slow, self.direct) = (false, false);
        if self.shown[..] == self.wanted[..] {
            return Ok(()); // they were all redrawn again in the meantime
        }
        // Four greys only, as Quill asks for by default: their own waveform takes two thirds of
        // the time of the one for sixteen.
        let quick = fast::four_greys(&self.shown, &self.wanted);
        self.moved = true;
        self.show(if quick { wbf::mode::DU4 } else { wbf::mode::GL16 })
    }

    /// The panel has come to rest after it was driven. What was taken away since the last rest
    /// (something erased, a page that changed) has left a grey fringe on the white pixels around
    /// it, and no waveform touches those, because they do not change. `fast::fringe` finds
    /// them, and they get a kick of a few frames: towards black and back to white. Nothing else
    /// is driven, so nothing flashes. Ink that is written turns no pixel white: no kick. With
    /// the `fringe_dark` setting the black around new black gets a kick of its own.
    ///
    /// The marks go where the countdowns are, which are all zero now, and the kick runs like a
    /// chunk of the fast path with a table of its own (`fast::kick_lut`); the panel must have
    /// power.
    // shortcut: the lock is held while the kick runs, as for a pass (6 frames, 77 ms, unless set
    // otherwise), so ink drawn just as it starts appears that much late; run it like a chunk,
    // with the lock let go, if that shows.
    // shortcut: whole lines go to the controller's copy of the marks and are zeroed there again,
    // from the first with a mark to the last, as in `hand_over`: a whole changed page pays about
    // 17 ms for it. Write only the sixteens with marks when that matters.
    fn rest(&mut self) -> Result {
        self.moved = false;
        let (black, white, dark) = match value(setting::FRINGE_KICK) {
            0 => (0, 0, 0),
            _ => (value(setting::FRINGE_BLACK) as usize, value(setting::FRINGE_WHITE) as usize, value(setting::FRINGE_DARK) as usize),
        };
        let lit = match black + white {
            0 => None,
            _ => fast::fringe(&self.rested, &self.shown, &mut self.countdown, PITCH, fast::WHITE, fast::STAYS_WHITE),
        };
        let dim = match dark {
            0 => None,
            _ => fast::fringe(&self.rested, &self.shown, &mut self.countdown, PITCH, fast::BLACK, fast::STAYS_BLACK),
        };
        self.rested.copy_from_slice(&self.shown);
        let (first, end) = match (lit, dim) {
            (Some(lit), Some(dim)) => (lit.0.min(dim.0), lit.1.max(dim.1)),
            (Some(lines), None) | (None, Some(lines)) => lines,
            (None, None) => return Ok(()),
        };
        let lines = first * PITCH..end * PITCH;
        let phases = fast::kick_lut(black, white, dark, &mut self.lut);
        // SAFETY: As in `show`.
        unsafe { self.dma_countdown.as_mut()[lines.clone()].copy_from_slice(&self.countdown[lines.clone()]) };
        VALUES[setting::DRIVEN].fetch_add(1, Relaxed);
        VALUES[setting::FRINGE_KICKS].fetch_add(1, Relaxed);
        // The marks are the "previous" picture; the table does not look at the "next" one.
        let result = refresh(
            &self.io,
            self.dsp_start,
            &self.lut[..phases * wbf::WORDS_PER_PHASE],
            self.dma_countdown.dma_address() as u32,
            self.dma_shown.dma_address() as u32,
        );
        // Marks are no countdowns: both pictures are all zero again before anything is drawn.
        self.countdown[lines.clone()].fill(0);
        // SAFETY: As in `show`.
        unsafe { self.dma_countdown.as_mut()[lines].fill(0) };
        result
    }

    /// Hands the controller the lines of the fast path's pictures that have pixels on their way.
    // shortcut: whole lines from the first to the last; a change of the whole picture pays 20 ms
    // per chunk for it (45 instead of 28 ms measured). Track the lines in use when that matters.
    fn hand_over(&mut self) {
        let (_, y) = self.active;
        let lines = y.0 * PITCH..y.1 * PITCH;
        // SAFETY: As in `show`.
        unsafe {
            self.dma_countdown.as_mut()[lines.clone()].copy_from_slice(&self.countdown[lines.clone()]);
            self.dma_shown.as_mut()[lines.clone()].copy_from_slice(&self.shown[lines]);
        }
    }

    /// Starts driving the pixels on the fast path for one chunk; the panel must have power. The
    /// chunk runs on the copies `hand_over` made, so the caller lets go of the lock until it is
    /// time for `chunk_finish`, and new ink does not have to wait for the chunk.
    fn chunk_start(&mut self) -> Result {
        self.hand_over();
        start(
            &self.io,
            self.dsp_start,
            &self.chunk_lut,
            self.dma_countdown.dma_address() as u32,
            self.dma_shown.dma_address() as u32,
        )?;
        (self.flying, self.chunking, self.moved) = (true, true, true);
        VALUES[setting::DRIVEN].fetch_add(1, Relaxed);
        self.trace.handed(self.dev);
        Ok(())
    }

    /// Gives the controller byte `byte` of the fast path's pictures while it runs a chunk on
    /// them, so that ink need not wait for the next chunk: a pixel that sets off during a chunk
    /// has the countdown that `fast::chunk_lut` drives like a waveform's first frame, and the
    /// controller comes by it within a frame.
    fn join(&mut self, byte: usize) {
        let (shown, countdown) = (self.shown[byte], self.countdown[byte]);
        // SAFETY: `byte` is inside both pictures, which are as large as the two just read. The
        // controller may read the byte at this moment: it then gets the old or the new value,
        // and both are states it can drive. The level first: a new countdown with the old level
        // would drive the pixel towards what it shows.
        unsafe {
            self.dma_shown.as_mut_ptr().cast::<u8>().add(byte).write_volatile(shown);
            self.dma_countdown.as_mut_ptr().cast::<u8>().add(byte).write_volatile(countdown);
        }
    }

    /// Waits for the end of the chunk and steps the countdowns.
    fn chunk_finish(&mut self) -> Result {
        let result = finish(&self.io, self.dsp_start, self.chunk_lut.len() / wbf::WORDS_PER_PHASE);
        (self.flying, self.chunking) = (false, false);
        if !self.enabled {
            self.clocks_off(); // `disable` left them to us
        }
        result?;
        let (x, y) = self.active;
        let (hints, drafts) = (&self.hints, value(setting::REDRAW_DELAY) > 0);
        let draft = |pixel: usize| drafts && hint::redraw(hints[pixel]);
        let began = now();
        let (running, slow, bare) =
            fast::advance(&mut self.countdown, &mut self.shown, &self.wanted, PITCH, x, y, self.chunks, draft);
        if value(setting::PEN_TRACE) != 0 {
            dev_info!(self.dev, "advance: {} us for lines {}..{}\n", (now() - began) / 1000, y.0, y.1);
        }
        self.direct |= bare;
        self.running = running;
        self.slow |= slow;
        if running == 0 {
            // The controller's countdowns must not keep their last "1" outside the next rectangle.
            self.hand_over();
            // shortcut: what turned black and white again before the fast path ran dry is missed;
            // note it in `fast::start` if that ever leaves something to see.
            let lines = y.0 * PITCH..y.1 * PITCH;
            fast::remember(&mut self.rested[lines.clone()], &self.shown[lines]);
        }
        Ok(())
    }

    /// Takes the rectangle `x.0..x.1`, `y.0..y.1` of an XRGB8888 picture with lines of `pitch`
    /// bytes over as grey levels. Changed pixels set off on the fast path if they can; `busy`
    /// tells whether `work` has to run.
    fn update(&mut self, picture: &[u8], pitch: usize, x: (usize, usize), y: (usize, usize)) {
        let before = self.running;
        let tuning = hint::Tuning {
            threshold: value(setting::THRESHOLD) as u8,
            y2_round: hint::steps(value(setting::Y2_ROUND)),
            y2_dither: hint::steps(value(setting::Y2_DITHER)),
            pattern: value(setting::PATTERN) as u8,
        };
        // As in the C driver, a delay of 0 means no drafts at all.
        let drafts = value(setting::REDRAW_DELAY) > 0;
        // Two pixels at a time, a byte of the frame. Most of a page is plain white or black and
        // already shown so: such a pair costs one comparison (a whole new page took 76 ms before),
        // and eight such pairs in a row cost little more (`fast::still`).
        const X: u64 = 0xff00_0000_ff00_0000;
        let stay = tuning.keeps_black_and_white();
        let width = MODE.hdisplay as usize;
        let x = (x.0 & !1, (x.1 + 1) & !1);
        for line in y.0..y.1 {
            let pixels = &picture[line * pitch + 4 * x.0..line * pitch + 4 * x.1];
            let first = line * width + x.0;
            // The pairs as numbers of 64 bits, where the row lies so that they can be read as
            // such: one load a pair instead of eight (the kernel's Rust reads a number put
            // together from bytes byte by byte). Every row of the desktop's picture does.
            // SAFETY: Any eight bytes are a number of 64 bits, and `align_to` hands out as
            // numbers only bytes that lie inside the slice and where such a number may lie.
            let (unfit, words, _) = unsafe { pixels.align_to::<u64>() };
            let words = if stay && unfit.is_empty() { words } else { &[] };
            let mut pair = 0;
            while pair < words.len() {
                let (word, at) = (u64::from_le(words[pair]) | X, first / 2 + pair);
                if word == u64::MAX && self.frame[at] == 0xff || word == X && self.frame[at] == 0 {
                    // This pair rests, and where eight may start, so may the ones after it:
                    // only there is `still` asked, so that a picture with nothing at rest
                    // does not pay for the asking.
                    pair += if at % 8 == 0 { fast::still(&pixels[8 * pair..], &self.frame[at..first / 2 + words.len()]).max(1) } else { 1 };
                    continue;
                }
                self.pair(first + 2 * pair, &pixels[8 * pair..8 * pair + 8], line, &tuning, drafts);
                pair += 1;
            }
            // What was not read as numbers (nothing, on this tablet), pair by pair from bytes.
            for (first, pair) in (first + 2 * words.len()..).step_by(2).zip(pixels[8 * words.len()..].chunks_exact(8)) {
                let word = u64::from_le_bytes([pair[0], pair[1], pair[2], pair[3], pair[4], pair[5], pair[6], pair[7]]) | X;
                if stay && (word == u64::MAX && self.frame[first / 2] == 0xff || word == X && self.frame[first / 2] == 0) {
                    continue;
                }
                self.pair(first, pair, line, &tuning, drafts);
            }
        }
        self.cover(before, x, y);
    }

    /// Takes over the two pixels of `pair` (XRGB8888), `first` and the one after it in `line`,
    /// for `update`, which has found that they do not simply rest.
    #[inline(always)]
    fn pair(&mut self, first: usize, pair: &[u8], line: usize, tuning: &hint::Tuning, drafts: bool) {
        let width = MODE.hdisplay as usize;
        for (pixel, p) in (first..).zip(pair.chunks_exact(4)) {
            // Blue, green, red; weights add up to 256.
            let level = ((p[0] as u32 * 28 + p[1] as u32 * 151 + p[2] as u32 * 77) >> 12) as u8;
            let mode = if self.two_level { hint::two_level(self.hints[pixel]) } else { self.hints[pixel] };
            let level = hint::apply(mode, level, pixel - line * width, line, tuning);
            let old = fast::get(&self.frame, pixel);
            if old == level {
                continue;
            }
            fast::set(&mut self.frame, pixel, level);
            // The picture for a sleeping tablet stays whole; `wake` brings this one.
            if self.asleep {
                continue;
            }
            // The pen's ink stays until the desktop draws ink there too.
            if fast::get(&self.wanted, pixel) != old && level >= fast::INK {
                continue;
            }
            self.aim(pixel, level, drafts && hint::redraw(mode));
        }
    }

    /// Makes `level` what `pixel` should show, and sets the pixel off on the fast path if it
    /// can go now; a grey only where it may show a `draft`.
    fn aim(&mut self, pixel: usize, level: u8, draft: bool) {
        if fast::get(&self.wanted, pixel) == level {
            return;
        }
        fast::set(&mut self.wanted, pixel, level);
        if fast::get(&self.countdown, pixel) != 0 {
            return; // on its way to the old level; `fast::advance` sends it on from there
        }
        // The step after a chunk that is running now counts this pixel too.
        let chunks = self.chunks + self.flying as u8;
        match fast::start(&mut self.countdown, &mut self.shown, &self.wanted, pixel, chunks, draft) {
            fast::Start::Fast => self.running += 1,
            fast::Start::Slow => (self.slow, self.direct) = (true, self.direct || !draft),
            fast::Start::Rests => {}
        }
    }

    /// Lets the fast path reach columns `x` and lines `y`, if pixels there have set off since
    /// `before` were running.
    fn cover(&mut self, before: usize, x: (usize, usize), y: (usize, usize)) {
        if self.running > before {
            let (ax, ay) = self.active;
            self.active = if before == 0 { (x, y) } else { ((ax.0.min(x.0), ax.1.max(x.1)), (ay.0.min(y.0), ay.1.max(y.1))) };
        }
    }

    /// The pen's tip has moved to `to`, or was lifted, at the time `at`: draws its way as ink
    /// where that is asked for.
    fn pen(&mut self, to: Option<(i32, i32)>, at: i64) {
        let from = core::mem::replace(&mut self.pen_at, to);
        if self.asleep {
            return; // no ink on the picture for a sleeping tablet
        }
        let (Some(ink), Some(to)) = (&self.ink, to) else {
            if to.is_none() {
                self.trace.lifted(self.dev);
            }
            return;
        };
        let (x, y, width) = (ink.x, ink.y, ink.width);
        let from = from.unwrap_or(to);
        let before = self.running;
        // Ink that comes while a chunk runs joins it (measured: it waited 14 ms on average for
        // the next one, 28 ms at worst).
        let join = self.chunking && value(setting::INK_JOIN) != 0;
        ink::segment(from, to, width, |column, line| {
            let (column, line) = (column as usize, line as usize); // left of or above the panel: huge
            if (x.0..x.1).contains(&column) && (y.0..y.1).contains(&line) {
                let (pixel, ran) = (line * MODE.hdisplay as usize + column, self.running);
                self.aim(pixel, fast::BLACK, true);
                if join && self.running > ran {
                    self.join(pixel / 2);
                }
            }
        });
        // A sample that sets no pixel off has nothing to wait for.
        if self.running > before {
            self.trace.sample(at, join);
        }
        // The part of the rectangle that the stroke can have touched.
        let span = |a: i32, b: i32, within: (usize, usize)| {
            let low = (a.min(b) - width).clamp(within.0 as i32, within.1 as i32) as usize;
            (low, (a.max(b) + width + 1).clamp(low as i32, within.1 as i32) as usize)
        };
        let (bx, by) = (span(from.0, to.0, x), span(from.1, to.1, y));
        self.cover(before, bx, by);
        self.inked = Some(match self.inked {
            Some((ix, iy)) => ((ix.0.min(bx.0), ix.1.max(bx.1)), (iy.0.min(by.0), iy.1.max(by.1))),
            None => (bx, by),
        });
    }

    /// Takes the pen's ink back wherever the desktop has not drawn ink of its own.
    fn sync_ink(&mut self) {
        let Some((x, y)) = self.inked.take() else { return };
        let before = self.running;
        for line in y.0..y.1 {
            for pixel in line * MODE.hdisplay as usize + x.0..line * MODE.hdisplay as usize + x.1 {
                self.aim(pixel, fast::get(&self.frame, pixel), true);
            }
        }
        self.cover(before, x, y);
    }
}

/// Where and how thick the pen draws by itself, and the open file that asked for it.
struct Ink {
    x: (usize, usize),
    y: (usize, usize),
    width: i32,
    owner: usize,
}

/// Pen samples on their way to `work`. The input core hands them over with interrupts off, so
/// they are queued without a lock: one side only writes `head`, the other only `tail`.
struct Pen {
    /// Direct ink is asked for; nothing is queued without.
    on: AtomicBool,
    /// The last sample queued, to leave out reports that change nothing.
    last: AtomicU32,
    queue: [AtomicU32; Pen::QUEUE],
    /// When each sample in the queue came, on the kernel's clock.
    times: [AtomicI64; Pen::QUEUE],
    head: AtomicUsize,
    tail: AtomicUsize,
    /// The pen is within reach of the screen, and when it last came there or touched.
    near: AtomicBool,
    stirred: AtomicI64,
}

impl Pen {
    /// Over a second of samples; `work` looks every chunk, and after a pass at the latest.
    const QUEUE: usize = 1024;
    /// The sample that says the tip is up. Positions are x in the low half, y in the high.
    const UP: u32 = u32::MAX;

    fn new() -> Self {
        Self {
            on: AtomicBool::new(false),
            last: AtomicU32::new(Self::UP),
            queue: [const { AtomicU32::new(0) }; Self::QUEUE],
            times: [const { AtomicI64::new(0) }; Self::QUEUE],
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            near: AtomicBool::new(false),
            stirred: AtomicI64::new(0),
        }
    }

    /// Whether the panel's supplies should be on although nothing is drawn: a pen that asked
    /// for ink is near, and has been for no longer than the `pen_warm` setting allows a pen
    /// that only lies there. The supplies take 20 to 30 ms to come on, which the first line of
    /// a stroke would otherwise wait for. Nothing on the screen changes by it.
    fn warm(&self) -> bool {
        self.on.load(Relaxed) && self.near.load(Relaxed) && now() - self.stirred.load(Relaxed) < value(setting::PEN_WARM) as i64 * 1_000_000
    }

    /// Queues a sample that came at `at`; true if `work` has something new.
    fn put(&self, sample: u32, at: i64) -> bool {
        let head = self.head.load(Relaxed);
        let next = (head + 1) % Self::QUEUE;
        // A full queue drops the sample: `work` has not run for over a second.
        if !self.on.load(Relaxed) || self.last.swap(sample, Relaxed) == sample || next == self.tail.load(Relaxed) {
            return false;
        }
        self.queue[head].store(sample, Relaxed);
        self.times[head].store(at, Relaxed);
        self.head.store(next, Relaxed);
        true
    }

    /// The oldest sample waiting and when it came: where the tip is, or `None` for a lifted tip.
    /// One taker at a time: call it with the panel locked.
    fn take(&self) -> Option<(Option<(i32, i32)>, i64)> {
        let tail = self.tail.load(Relaxed);
        if tail == self.head.load(Relaxed) {
            return None;
        }
        let (sample, at) = (self.queue[tail].load(Relaxed), self.times[tail].load(Relaxed));
        self.tail.store((tail + 1) % Self::QUEUE, Relaxed);
        Some(((sample != Self::UP).then_some(((sample & 0xffff) as i32, (sample >> 16) as i32)), at))
    }
}

/// What the display callbacks and `work` share.
#[pin_data]
struct Shared<'a> {
    #[pin]
    panel: Mutex<Panel<'a>>,
    /// Runs `work`. Queued after every change, cancelled when the driver is unbound.
    #[pin]
    work: Opaque<bindings::work_struct>,
    /// Wakes `work` where it waits with nothing to drive, or for a chunk to end: there is
    /// something new.
    #[pin]
    wake: CondVar,
    pen: Pen,
    /// Our entry in the input core's list of listeners; it feeds `pen`.
    #[pin]
    pen_handler: Opaque<bindings::input_handler>,
    /// Our entry in the list of those told when the system goes to sleep and wakes.
    #[pin]
    sleep: Opaque<bindings::notifier_block>,
}

impl Shared<'_> {
    /// Hands the pen's samples to the panel, which is locked by the caller.
    fn pen_to(&self, panel: &mut Panel<'_>) {
        while let Some((sample, at)) = self.pen.take() {
            panel.pen(sample, at);
        }
    }

    /// Lets `work` run (again), or go on at once if it is waiting.
    fn kick(&self) {
        self.wake.notify_one();
        // SAFETY: `work` was initialised when `self` was made, and is cancelled before `self`
        // goes away.
        unsafe {
            bindings::queue_work_on(
                bindings::wq_misc_consts_WORK_CPU_UNBOUND as c_int,
                bindings::system_dfl_wq,
                self.work.get(),
            )
        };
    }
}

/// Frames of no drive per round in zero waveform mode.
const REST: usize = 8;

/// Runs the frames that `prepare` puts into the panel's `lut` (it returns how many), from and to
/// the pictures the controller has, and lets go of the lock while the controller is at it.
fn fly(shared: &Shared<'_>, prepare: impl FnOnce(&mut Panel<'_>) -> Result<usize>) -> Result {
    let mut panel = shared.panel.lock();
    if !panel.enabled {
        return Err(ENODEV);
    }
    let phases = prepare(&mut panel)?;
    start(
        &panel.io,
        panel.dsp_start,
        &panel.lut[..phases * wbf::WORDS_PER_PHASE],
        panel.dma_shown.dma_address() as u32,
        panel.dma_wanted.dma_address() as u32,
    )?;
    panel.flying = true;
    drop(panel);
    fsleep(Delta::from_micros((duration(phases) - 2000).max(0)));
    let mut panel = shared.panel.lock();
    let result = finish(&panel.io, panel.dsp_start, phases);
    panel.flying = false;
    if !panel.enabled {
        panel.clocks_off(); // `disable` left them to us
    }
    result
}

/// Size of an element of a phase sequence and of the whole request, in bytes.
const ELEMENT: usize = 148;
const SEQUENCE: usize = 16 + 96 * ELEMENT;

/// Plays a phase sequence, in the bytes of the C driver's `struct drm_rockchip_ebc_phase_sequence`:
/// the number of elements, "do init", "do gc16" and its grey, "force temperature" and the
/// temperature, six unused bytes and a pause in ms; then 96 elements of a frame time in ms, a
/// number of frames, a number of regions, eight rectangles (x1, y1, x2, y2) and eight phases.
///
/// First the INIT waveform and the pause, if asked for. Then the whole panel to one grey and the
/// pause, if asked for (the C driver only pauses there). Then, element by element, each region
/// is set to its phase (1 drives a pixel towards black, 2 towards white, 0 not at all; a region
/// keeps its phase until a later one covers it) and the panel is driven that way for the
/// element's frames, each taking at least the frame time.
// shortcut: with a frame time, frames are sent one by one and the time between them is slept, so
// it is only as exact as a sleep; without one the controller runs the frames back to back.
fn play(shared: &Shared<'_>, s: &[u8]) -> Result {
    let number = |s: &[u8], at: usize| u32::from_ne_bytes([s[at], s[at + 1], s[at + 2], s[at + 3]]);
    let (count, init, gc16, grey) = ((s[0] as usize).min(96), s[1] != 0, s[2] != 0, s[3] & 15);
    let forced = (s[4] != 0).then_some(s[5] as i32);
    let pause = Delta::from_millis(number(s, 12).into());
    // A waveform from the file, for the temperature the sequence names or the panel's own.
    let waveform = |panel: &mut Panel<'_>, mode: usize| -> Result<usize> {
        let waveforms = wbf::Wbf::new(panel.firmware.data()).ok_or(EINVAL)?;
        let temp = forced.map_or(panel.temp, |celsius| waveforms.temp_index(celsius));
        waveforms.ebc_lut(mode, temp, &mut panel.lut).filter(|&p| p > 0).ok_or(EINVAL)
    };
    if init {
        fly(shared, |panel| {
            // SAFETY: As in `show`: the controller is not reading, and we hold the lock.
            unsafe {
                panel.dma_shown.as_mut().fill(0xff);
                panel.dma_wanted.as_mut().fill(0xff);
            }
            waveform(panel, wbf::mode::INIT)
        })?;
        fsleep(pause);
    }
    if gc16 {
        fly(shared, |panel| {
            // SAFETY: As above.
            unsafe {
                match init {
                    true => panel.dma_shown.as_mut().fill(0xff), // INIT left the panel white
                    false => panel.dma_shown.as_mut().copy_from_slice(&panel.shown),
                }
                panel.dma_wanted.as_mut().fill(grey * 0x11);
            }
            waveform(panel, wbf::mode::GC16)
        })?;
        fsleep(pause);
    }
    shared.panel.lock().phases.fill(0);
    for element in s[16..].chunks_exact(ELEMENT).take(count) {
        let (time, frames, regions) = (number(element, 0), element[4] as usize, (number(element, 8) as usize).min(8));
        let mut panel = shared.panel.lock();
        for region in 0..regions {
            let corner = |i: usize, size: u32| (number(element, 12 + 16 * region + 4 * i) as i32).clamp(0, size as i32) as usize;
            let phase = match element[140 + region] & 3 {
                3 => 0, // the C driver has no drive for it either
                phase => phase,
            };
            for line in corner(1, MODE.vdisplay)..corner(3, MODE.vdisplay) {
                for column in corner(0, MODE.hdisplay)..corner(2, MODE.hdisplay) {
                    fast::set(&mut panel.phases, line * MODE.hdisplay as usize + column, phase);
                }
            }
        }
        drop(panel);
        // The picture's "grey" is the drive itself: whatever a pixel showed, 1 gives 1 and 2 gives 2.
        let direct = |panel: &mut Panel<'_>, frames: usize| {
            for words in panel.lut[..frames * wbf::WORDS_PER_PHASE].chunks_exact_mut(wbf::WORDS_PER_PHASE) {
                words.fill(0);
                (words[1], words[2]) = (0x5555_5555, 0xaaaa_aaaa);
            }
            // SAFETY: As above.
            unsafe { panel.dma_wanted.as_mut().copy_from_slice(&panel.phases) };
            Ok(frames)
        };
        match (frames, time) {
            (0, _) => {}
            (_, 0) => fly(shared, |panel| direct(panel, frames))?,
            _ => {
                for _ in 0..frames {
                    fly(shared, |panel| direct(panel, 1))?;
                    fsleep(Delta::from_micros((1000 * time as i64 - duration(1)).max(0)));
                }
            }
        }
    }
    Ok(())
}

/// Drives the panel until every pixel shows what is wanted. The lock is held during a pass, but
/// not while a chunk runs: a commit that had to wait for chunks made the whole desktop slow
/// (57 ms per commit measured, 17 pictures a second).
// shortcut: a pass blocks the fast path while it runs (0.5 s at room temperature), so ink drawn
// just as a pass has started appears late; the pause before a pass (the "redraw delay", 3 s
// unless a program sets another) makes that rare. Generate the phases of grey changes per pixel
// in software to get rid of the pass.
unsafe extern "C" fn work(work: *mut bindings::work_struct) {
    // SAFETY: `work` is the field of a live `Shared`, see `Shared::kick`; `Opaque` does not
    // change its address.
    let shared = unsafe { &*container_of!(work.cast::<Opaque<bindings::work_struct>>(), Shared<'_>, work) };
    let mut power = None;
    // When something last went onto the fast path, and when there was last something to do.
    let (mut drawn, mut busy) = (now(), now());
    // Where it waits with nothing to drive, `kick` wakes it: a hundredth of a second is only
    // how often it looks at the clock.
    let tick = msecs_to_jiffies(10);
    // The processor's full speed for as long as there is something to drive: in between, the
    // governor that init sets (`schedutil`) slows the cores down. A still screen took 231 mA
    // from the battery at full speed all the time and 201 mA with it (measured 2027-01-02).
    // SAFETY: All zeroes is a request that is in no list.
    let mut speed: bindings::freq_qos_request = unsafe { zeroed() };
    // SAFETY: Callable anywhere; null if nothing sets the processor's speed.
    let policy = unsafe { bindings::cpufreq_cpu_get(0) };
    // SAFETY: `policy` is ours until `cpufreq_cpu_put` below. `speed` stays where it is, and is
    // taken out of the policy's list before this function returns.
    let fast = !policy.is_null()
        && unsafe {
            bindings::freq_qos_add_request(
                &raw mut (*policy).constraints,
                &raw mut speed,
                bindings::freq_qos_req_type_FREQ_QOS_MIN,
                (*policy).cpuinfo.max_freq as i32,
            )
        } >= 0;
    loop {
        let mut panel = shared.panel.lock();
        shared.pen_to(&mut panel);
        if !panel.busy() {
            // The supplies are on for a pen that is near, and stay on a while for the next
            // change if someone asked for that.
            // Not for a tablet that sleeps or is about to: its supplies go off at once.
            let awake = panel.enabled && !panel.asleep && !panel.suspended;
            let warm = awake && shared.pen.warm();
            if warm && power.is_none() {
                power = panel.power().ok();
            }
            if warm || power.is_some() && awake && now() - busy < value(setting::LINGER) as i64 * 1_000_000 {
                let _ = shared.wake.wait_interruptible_timeout(&mut panel, tick);
                continue;
            }
            break;
        }
        busy = now();
        if power.is_none() {
            match panel.power() {
                Ok(on) => {
                    power = Some(on);
                    panel.trace.power = now() - busy;
                }
                Err(e) => {
                    dev_err!(panel.dev, "no power for the panel: {:?}\n", e);
                    break;
                }
            }
        }
        // The pause before a pass: the redraw delay, which counts frames.
        let pause = value(setting::REDRAW_DELAY) as i64 * duration(1) * 1000;
        let result = if panel.running > 0 && !panel.resting {
            let flight = duration(panel.chunk_lut.len() / wbf::WORDS_PER_PHASE);
            if let Err(e) = panel.chunk_start() {
                dev_err!(panel.dev, "refresh failed: {:?}\n", e);
                break;
            }
            // Back 2 ms early: `finish` looks every 2 ms. Until then the pen wakes us, and its
            // ink joins the chunk; the lock is free while we wait.
            let end = now() + (flight - 2000) * 1000;
            loop {
                let left = (end - now()) / 1_000_000;
                if left < 2 {
                    break;
                }
                let _ = shared.wake.wait_interruptible_timeout(&mut panel, msecs_to_jiffies(left as u32 - 1));
                shared.pen_to(&mut panel);
            }
            drop(panel);
            // The rest to the microsecond, which the wait above cannot do.
            fsleep(Delta::from_micros(((end - now()) / 1000).max(1)));
            panel = shared.panel.lock();
            drawn = now();
            panel.chunk_finish()
        } else if core::mem::take(&mut panel.off) {
            match panel.resting {
                true => Ok(()), // nothing is drawn in zero waveform mode
                false => panel.sleep(),
            }
        } else if let Some(sequence) = panel.sequence.take() {
            // As in the C driver, zero waveform mode follows a sequence, until someone ends it.
            (panel.zero, panel.resting, panel.scribbled) = (true, true, true);
            drop(panel);
            let result = play(shared, &sequence);
            panel = shared.panel.lock();
            result
        } else if panel.zero {
            panel.resting = true;
            drop(panel);
            let result = fly(shared, |panel| {
                panel.lut[..REST * wbf::WORDS_PER_PHASE].fill(0);
                Ok(REST)
            });
            panel = shared.panel.lock();
            result
        } else if core::mem::take(&mut panel.flash) {
            // Black and white in turn for every pixel, changed or not.
            (panel.slow, panel.direct, panel.clean) = (false, false, None);
            panel.show(wbf::mode::GC16)
        } else if !panel.slow && panel.clean.is_none() {
            // Nothing is on its way and nothing waits for a pass: only `moved` is left.
            panel.rest()
        } else if now() - drawn.max(panel.clean_at) < pause && !panel.direct {
            let _ = shared.wake.wait_interruptible_timeout(&mut panel, tick);
            continue;
        } else if let Some(area) = panel.clean.take() {
            // The same for the area that a program asked to have cleaned; the pixels that wait
            // for their greys go along.
            (panel.slow, panel.direct) = (false, false);
            panel.pass(wbf::mode::GC16, Some(area))
        } else {
            panel.settle()
        };
        if let Err(e) = result {
            dev_err!(panel.dev, "refresh failed: {:?}\n", e);
            break;
        }
    }
    if fast {
        // SAFETY: Added above, and still where it was.
        unsafe { bindings::freq_qos_remove_request(&raw mut speed) };
    }
    if !policy.is_null() {
        // SAFETY: Taken above.
        unsafe { bindings::cpufreq_cpu_put(policy) };
    }
}

// ---- Display registration (KMS), against the C interface ----

const FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const FORMATS: [u32; 1] = [FORMAT_XRGB8888];
/// DRM_FORMAT_MOD_LINEAR, then the list terminator DRM_FORMAT_MOD_INVALID.
const MODIFIERS: [u64; 2] = [0, 0x00ff_ffff_ffff_ffff];

/// The display objects, allocated (zeroed) and freed by the display core.
#[repr(C)]
struct Kms {
    drm: bindings::drm_device,
    plane: bindings::drm_plane,
    crtc: bindings::drm_crtc,
    encoder: bindings::drm_encoder,
    connector: bindings::drm_connector,
    mode: bindings::drm_display_mode,
    /// Null before the display is registered and after the driver is unbound.
    shared: *const Shared<'static>,
}

/// A table of C callbacks: read-only, so it can be shared between threads.
struct Table<T>(T);
// SAFETY: The tables are never written after the compiler created them.
unsafe impl<T> Sync for Table<T> {}

// Only the address is used, so it does not matter that Rust cannot vouch for the layout.
#[allow(improper_ctypes)]
extern "C" {
    static __this_module: bindings::module;
}

static FOPS: Table<bindings::file_operations> = Table(bindings::file_operations {
    owner: ptr::addr_of!(__this_module).cast_mut(),
    open: Some(bindings::drm_open),
    release: Some(bindings::drm_release),
    unlocked_ioctl: Some(bindings::drm_ioctl),
    compat_ioctl: Some(bindings::drm_compat_ioctl),
    poll: Some(bindings::drm_poll),
    read: Some(bindings::drm_read),
    llseek: Some(bindings::noop_llseek),
    mmap: Some(bindings::drm_gem_mmap),
    fop_flags: bindings::FOP_UNSIGNED_OFFSET,
    // SAFETY: All-zero is the "not set" value of every field.
    ..unsafe { zeroed() }
});

/// The request for a flashing full refresh: `_IOWR('d', 0x40, bool)`, the same as in the C
/// driver for this controller (DRM_IOCTL_ROCKCHIP_EBC_GLOBAL_REFRESH), so programs written for
/// that one work here.
const IOCTL_GLOBAL_REFRESH: u32 = 0xc001_6440;

/// The request for ink straight from the pen: `_IOW('d', 0x47, [u16; 6])` with left, top,
/// right, bottom (panel pixels, right and bottom not included), the pen's width in pixels and
/// a zero. From then on the driver draws what the pen writes inside the rectangle by itself, in
/// black, as `ink::segment` shapes it; the program draws the same into its own picture when it
/// gets to it. Width 0 switches it off, and so does closing the file.
///
/// Every request also takes back the ink that the program's picture does not show. A program
/// calls it again when its picture has caught up, and before it removes ink (erasing, undo,
/// another page).
// shortcut: a request while the tip is down takes back the part of the stroke that the program
// has not drawn yet, which then flickers; programs ask between strokes. Fixed width, black only:
// pressure and the eraser go the slow way through the program.
const IOCTL_INK: u32 = 0x400c_6447;

/// The request to clean an area: `_IOW('d', 0x48, [u16; 4])` with left, top, right, bottom
/// (panel pixels, right and bottom not included). A program asks after it has removed or moved
/// something there, which leaves shadows. The areas asked for add up to one rectangle around
/// them, and when nothing new has been drawn for the redraw delay, one flashing pass goes over
/// it: the whole-screen refresh, for that part only. The rest of the panel is left alone.
// shortcut: one rectangle around everything asked for, so two far corners clean what lies
// between; a list of areas when programs ask for places far apart at once.
const IOCTL_CLEAN: u32 = 0x4008_6448;

/// The C driver's request for drawing modes per rectangle (DRM_IOCTL_ROCKCHIP_EBC_RECT_HINTS,
/// `_IOW('d', 0x43, 16 bytes)`): "set the default" and the default hint, two unused bytes, the
/// number of rectangles and the address of that many `(hint, 7 unused bytes, x1, y1, x2, y2)`,
/// in panel pixels with the second corner not included. Each request replaces the last: later
/// rectangles lie over earlier ones, and the default covers the rest. What is drawn from then on
/// follows the new modes; what is on the panel stays until it is drawn again.
const IOCTL_RECT_HINTS: u32 = 0x4010_6443;
/// More rectangles than a desktop has windows.
const MAX_RECTS: usize = 1024;

/// The C driver's request for its modes (DRM_IOCTL_ROCKCHIP_EBC_MODE, `_IOWR('d', 0x44, 8 bytes)`):
/// "set" and value of the driver mode (0 normal, 1 fast: everything in black and white), "set"
/// and value of the dither pattern (0 to 2), the redraw delay in frames as u16 and its "set". A
/// value that is not set is filled in; in zero waveform mode the driver mode reads 8.
const IOCTL_MODE: u32 = 0xc008_6444;

/// The C driver's request for the picture of a sleeping tablet (DRM_IOCTL_ROCKCHIP_EBC_OFF_SCREEN,
/// `_IOW('d', 0x41, 16 bytes)`): an unused u64 and the address of one byte per pixel with the
/// grey in its low half. It is shown when the system goes to sleep, unless the setting
/// `no_off_screen` says "not this time".
// shortcut: the C driver wants this picture mirrored, as its panel is; here it is taken in the
// frame everything else uses. A program written for the PineNote has to stop mirroring it.
const IOCTL_OFF_SCREEN: u32 = 0x4010_6441;

/// The C driver's request for copies of its working pictures (DRM_IOCTL_ROCKCHIP_EBC_EXTRACT_FBS,
/// `_IOWR('d', 0x42, 40 bytes)`): five addresses, each filled unless it is zero. This driver
/// keeps other pictures, so each gets the nearest thing it has:
/// 1. three bytes per pixel, the C driver's counters and "next, previous": the chunks the pixel
///    still has to go on the fast path, a zero, and the grey wanted (high half) with the grey shown;
/// 2. a byte per pixel: its hint, with the grey the desktop wants in the low half;
/// 3. a byte per pixel, "draft, target": the grey the panel is heading for (high half) and the
///    grey the desktop wants;
/// 4. and 5. two bits per pixel, lowest bits the leftmost: the drive of the phase sequence last
///    played (the C driver's two phase buffers; without a sequence the controller makes up the
///    drive itself and there is none to show).
const IOCTL_EXTRACT_FBS: u32 = 0xc028_6442;

/// The C driver's request for zero waveform mode (DRM_IOCTL_ROCKCHIP_EBC_ZERO_WAVEFORM,
/// `_IOWR('d', 0x45, 8 bytes)`): "set" and on or off; not set, whether the mode is on is filled in.
const IOCTL_ZERO_WAVEFORM: u32 = 0xc008_6445;

/// The C driver's request to play a phase sequence (DRM_IOCTL_ROCKCHIP_EBC_PHASE_SEQUENCE,
/// `_IOW('d', 0x46, SEQUENCE bytes)`), see `play`. It drives the panel as the caller says for
/// as long as the caller says: wrong sequences can leave marks.
const IOCTL_PHASE_SEQUENCE: u32 = 0x4000_6446 | (SEQUENCE as u32) << 16;

const fn request(
    cmd: u32,
    func: unsafe extern "C" fn(*mut bindings::drm_device, *mut c_void, *mut bindings::drm_file) -> c_int,
    name: &'static CStr,
) -> bindings::drm_ioctl_desc {
    // Programs ask on a file of their own, next to the desktop's: no rights needed, as in the C driver.
    bindings::drm_ioctl_desc { cmd, flags: bindings::drm_ioctl_flags_DRM_RENDER_ALLOW, func: Some(func), name: name.as_ptr() }
}

// The place in the table is the request's number.
static IOCTLS: Table<[bindings::drm_ioctl_desc; 9]> = Table([
    request(IOCTL_GLOBAL_REFRESH, global_refresh, c"ROCKCHIP_EBC_GLOBAL_REFRESH"),
    request(IOCTL_OFF_SCREEN, off_screen, c"ROCKCHIP_EBC_OFF_SCREEN"),
    request(IOCTL_EXTRACT_FBS, extract_fbs, c"ROCKCHIP_EBC_EXTRACT_FBS"),
    request(IOCTL_RECT_HINTS, rect_hints, c"ROCKCHIP_EBC_RECT_HINTS"),
    request(IOCTL_MODE, mode, c"ROCKCHIP_EBC_MODE"),
    request(IOCTL_ZERO_WAVEFORM, zero_waveform, c"ROCKCHIP_EBC_ZERO_WAVEFORM"),
    request(IOCTL_PHASE_SEQUENCE, phase_sequence, c"ROCKCHIP_EBC_PHASE_SEQUENCE"),
    request(IOCTL_INK, ink_request, c"EBC_RS_INK"),
    request(IOCTL_CLEAN, clean_request, c"EBC_RS_CLEAN"),
]);

/// The settings, by their place in `VALUES`. There is one screen, and its files in /sys have no
/// other way to its driver.
mod setting {
    /// The hint for pixels outside every rectangle.
    pub(super) const DEFAULT_HINT: usize = 0;
    /// The lowest grey that is white where only black and white are kept.
    pub(super) const THRESHOLD: usize = 1;
    /// Frames without changes before greys get their pass; 0: no drafts, the pass comes at once.
    pub(super) const REDRAW_DELAY: usize = 2;
    /// The dither pattern, 0 to 2.
    pub(super) const PATTERN: usize = 3;
    /// The three steps between four greys, with and without a pattern; see `hint::Tuning`.
    pub(super) const Y2_DITHER: usize = 4;
    pub(super) const Y2_ROUND: usize = 5;
    /// A temperature to use instead of the sensor's, 0 for the sensor.
    pub(super) const TEMPERATURE: usize = 6;
    /// No picture at the next sleep.
    pub(super) const NO_OFF_SCREEN: usize = 7;
    /// Milliseconds the panel's supplies stay on after the last change.
    pub(super) const LINGER: usize = 8;
    /// The numbers of every stroke of direct ink go into the kernel's log (see `Trace`).
    pub(super) const PEN_TRACE: usize = 9;
    /// Direct ink joins the chunk that is running (see `Panel::join`).
    pub(super) const INK_JOIN: usize = 10;
    /// Milliseconds the supplies stay on for a pen that is near and has not touched (see
    /// `Pen::warm`); 0: they come on when it writes.
    pub(super) const PEN_WARM: usize = 11;
    /// For measuring: how often the controller was started on the panel, a chunk or a pass.
    /// Nothing reads it but its file; writing 0 there counts anew.
    pub(super) const DRIVEN: usize = 12;
    /// The kick for the white around what was erased (see `Panel::rest`): on or off, and the
    /// frames it drives such a pixel towards black and then towards white. Each kick leaves the
    /// pixel with the difference in drive towards white that nothing takes back, so the two
    /// stay small.
    pub(super) const FRINGE_KICK: usize = 13;
    pub(super) const FRINGE_BLACK: usize = 14;
    pub(super) const FRINGE_WHITE: usize = 15;
    /// Frames of drive towards black for the black around new black, in the same kick; 0: none.
    /// With it, written ink gets a kick too.
    pub(super) const FRINGE_DARK: usize = 16;
    /// For measuring: how often the kick ran. Nothing reads it but its file; writing 0 there
    /// counts anew.
    pub(super) const FRINGE_KICKS: usize = 17;
    /// Asleep, the page stays and only what is not white in the sleep picture is laid on it.
    pub(super) const SLEEP_KEEPS_PAGE: usize = 18;
}

// The C driver's defaults, but for the delay (there 0; here the 3 s this driver always waited,
// at 12.8 ms a frame) and the supplies (there on for 2 s after a change; here off at once).
static VALUES: [AtomicU32; 19] = [
    AtomicU32::new(hint::DEFAULT as u32),
    AtomicU32::new(7),
    AtomicU32::new(234),
    AtomicU32::new(2),
    AtomicU32::new(0x07_0f_16),
    AtomicU32::new(0x04_08_0c),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(1),
    AtomicU32::new(15_000),
    AtomicU32::new(0),
    AtomicU32::new(1),
    AtomicU32::new(1),
    AtomicU32::new(4),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];

fn value(setting: usize) -> u32 {
    VALUES[setting].load(Relaxed)
}

/// The settings as files in the device's folder in /sys, under the names of the C driver's
/// module parameters (a Rust module's parameters cannot be changed once it is loaded): name,
/// setting, lowest and highest value. All take and give decimal numbers, `no_off_screen` Y or N.
/// The C driver's other parameters steer machinery that this driver does not have.
const FILES: [(&CStr, usize, u32, u32); 20] = [
    (c"default_hint", setting::DEFAULT_HINT, 0, 0xf0),
    (c"y4_threshold_y1", setting::THRESHOLD, 2, 15),
    (c"bw_threshold", setting::THRESHOLD, 2, 15), // the C driver's start value for the one above
    (c"redraw_delay", setting::REDRAW_DELAY, 0, 0xffff),
    (c"dithering_method", setting::PATTERN, 0, 2),
    (c"y2_dt_thresholds", setting::Y2_DITHER, 0, 0xff_ffff),
    (c"y2_th_thresholds", setting::Y2_ROUND, 0, 0xff_ffff),
    (c"temp_override", setting::TEMPERATURE, 0, 60),
    (c"no_off_screen", setting::NO_OFF_SCREEN, 0, 1),
    (c"refresh_thread_wait_idle", setting::LINGER, 0, 60_000),
    // This driver's own, for the pen.
    (c"pen_trace", setting::PEN_TRACE, 0, 1),
    (c"ink_join", setting::INK_JOIN, 0, 1),
    (c"pen_warm", setting::PEN_WARM, 0, 600_000),
    (c"driven", setting::DRIVEN, 0, u32::MAX),
    // This driver's own, against the fringe of what was erased.
    (c"fringe_kick", setting::FRINGE_KICK, 0, 1),
    (c"fringe_black", setting::FRINGE_BLACK, 0, 4),
    (c"fringe_white", setting::FRINGE_WHITE, 0, 8),
    (c"fringe_dark", setting::FRINGE_DARK, 0, 4),
    (c"fringe_kicks", setting::FRINGE_KICKS, 0, u32::MAX),
    // This driver's own: Settings writes 1 with a sleep picture that is a small label.
    (c"sleep_keeps_page", setting::SLEEP_KEEPS_PAGE, 0, 1),
];

static SETTINGS: Table<[bindings::device_attribute; FILES.len()]> = Table({
    const FILE: bindings::device_attribute = bindings::device_attribute {
        attr: bindings::attribute { name: ptr::null(), mode: 0o644 },
        __bindgen_anon_1: bindings::device_attribute__bindgen_ty_1 { show: Some(setting_show) },
        __bindgen_anon_2: bindings::device_attribute__bindgen_ty_2 { store: Some(setting_store) },
    };
    let mut files = [FILE; FILES.len()];
    let mut i = 0;
    while i < FILES.len() {
        files[i].attr.name = FILES[i].0.as_ptr();
        i += 1;
    }
    files
});

/// The driver's state for `setting_store`; set while the files exist.
static SHARED: AtomicPtr<Shared<'static>> = AtomicPtr::new(ptr::null_mut());

unsafe extern "C" fn setting_show(
    _dev: *mut bindings::device,
    attr: *mut bindings::device_attribute,
    buf: *mut c_char,
) -> isize {
    // SAFETY: `attr` is one of `SETTINGS`; `buf` is the page that /sys hands out for the answer.
    unsafe {
        let (_, setting, ..) = FILES[attr.cast_const().offset_from(SETTINGS.0.as_ptr()) as usize];
        match setting {
            setting::NO_OFF_SCREEN => bindings::sysfs_emit(buf, if value(setting) != 0 { c"Y\n" } else { c"N\n" }.as_ptr()) as isize,
            _ => bindings::sysfs_emit(buf, c"%u\n".as_ptr(), value(setting)) as isize,
        }
    }
}

unsafe extern "C" fn setting_store(
    _dev: *mut bindings::device,
    attr: *mut bindings::device_attribute,
    buf: *const c_char,
    count: usize,
) -> isize {
    // SAFETY: `attr` is one of `SETTINGS`; `buf` is what was written, with a zero behind it.
    let (file, parsed, new) = unsafe {
        let (mut number, mut yes) = (0, false);
        let file = FILES[attr.cast_const().offset_from(SETTINGS.0.as_ptr()) as usize];
        let parsed = match file.1 {
            setting::NO_OFF_SCREEN => bindings::kstrtobool(buf, &mut yes),
            _ => bindings::kstrtouint(buf, 0, &mut number),
        };
        (file, parsed, number | yes as u32)
    };
    let (_, setting, lowest, highest) = file;
    if parsed != 0 || new < lowest || new > highest || setting == setting::DEFAULT_HINT && !hint::valid(new as u8) {
        return EINVAL.to_errno() as isize;
    }
    VALUES[setting].store(new, Relaxed);
    if setting == setting::DEFAULT_HINT {
        // SAFETY: Set to the live `Shared` before the files are made, and cleared after they
        // are removed, which waits for this call.
        if let Some(shared) = unsafe { SHARED.load(Relaxed).as_ref() } {
            shared.panel.lock().rehint();
        }
    }
    count as isize
}

/// The system is about to sleep, or has woken: the picture for a sleeping tablet, and back.
unsafe extern "C" fn sleep_event(block: *mut bindings::notifier_block, event: usize, _data: *mut c_void) -> c_int {
    // SAFETY: `block` is the field of a live `Shared`: it is taken off the list before that goes.
    let shared = unsafe { &*container_of!(block.cast::<Opaque<bindings::notifier_block>>(), Shared<'_>, sleep) };
    match event as u32 {
        bindings::PM_SUSPEND_PREPARE => {
            // "Not this time" holds for one sleep, as in the C driver.
            if VALUES[setting::NO_OFF_SCREEN].swap(0, Relaxed) == 0 && shared.panel.lock().enabled {
                shared.panel.lock().off = true;
                shared.kick();
                // `work` takes the request and shows the picture without letting go of the lock
                // in between; sleep goes on without the picture if it does not get to it.
                for _ in 0..300 {
                    fsleep(Delta::from_millis(10));
                    if !shared.panel.lock().off {
                        break;
                    }
                }
            }
        }
        bindings::PM_POST_SUSPEND => {
            let mut panel = shared.panel.lock();
            panel.off = false;
            panel.wake();
            if panel.busy() {
                shared.kick();
            }
        }
        _ => {}
    }
    0
}

// The system's sleep itself, after the picture above is on the panel and every program stands
// still. The kernel crate of 7.4 gives a driver no callbacks for it, so the C structure is
// filled in by hand and hung on the driver in `probe`. Both run with the device's lock held,
// as unbinding does, so `SHARED` is theirs for the call.

unsafe extern "C" fn suspend(_dev: *mut bindings::device) -> c_int {
    // SAFETY: Set while the driver is bound, see above.
    let Some(shared) = (unsafe { SHARED.load(Relaxed).as_ref() }) else { return 0 };
    // From here on `work` finds nothing to do: it ends, and with it the panel's supplies go off.
    shared.panel.lock().suspended = true;
    shared.wake.notify_one();
    // SAFETY: The work item lives as long as `shared`. A pen may still queue it again; it then
    // only looks and leaves, without touching the controller.
    unsafe { bindings::flush_work(shared.work.get()) };
    let panel = shared.panel.lock();
    if panel.enabled && !panel.flying {
        panel.clocks_off();
    }
    0
}

unsafe extern "C" fn resume(_dev: *mut bindings::device) -> c_int {
    // SAFETY: As in `suspend`.
    let Some(shared) = (unsafe { SHARED.load(Relaxed).as_ref() }) else { return 0 };
    let mut panel = shared.panel.lock();
    panel.resume();
    // What was on its way when sleep came, if the picture for it was not shown first.
    if panel.busy() {
        shared.kick();
    }
    0
}

static SLEEP: Table<bindings::dev_pm_ops> = Table(bindings::dev_pm_ops {
    suspend: Some(suspend),
    resume: Some(resume),
    // SAFETY: All-zero is a set of no callbacks.
    ..unsafe { zeroed() }
});

/// The pens of this world: devices with the "pen in reach" key.
static PEN_IDS: Table<[bindings::input_device_id; 2]> = Table({
    // SAFETY: All-zero is a valid entry, and the one that ends the list.
    let mut ids: [bindings::input_device_id; 2] = unsafe { zeroed() };
    ids[0].flags = (bindings::INPUT_DEVICE_ID_MATCH_EVBIT | bindings::INPUT_DEVICE_ID_MATCH_KEYBIT) as _;
    ids[0].evbit[0] = 1 << bindings::EV_KEY;
    ids[0].keybit[(bindings::BTN_TOOL_PEN / 64) as usize] = 1 << (bindings::BTN_TOOL_PEN % 64);
    ids
});

static DRIVER: Table<bindings::drm_driver> = Table(bindings::drm_driver {
    driver_features: bindings::drm_driver_feature_DRIVER_GEM
        | bindings::drm_driver_feature_DRIVER_MODESET
        | bindings::drm_driver_feature_DRIVER_ATOMIC,
    fops: &FOPS.0,
    dumb_create: Some(bindings::drm_gem_shmem_dumb_create),
    fbdev_probe: Some(bindings::drm_fbdev_shmem_driver_fbdev_probe),
    postclose: Some(closed),
    ioctls: IOCTLS.0.as_ptr(),
    num_ioctls: IOCTLS.0.len() as c_int,
    name: c"ebc_rs".as_ptr().cast_mut(),
    desc: c"Rockchip EBC e-ink controller".as_ptr().cast_mut(),
    major: 0,
    minor: 1,
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static MODE_CONFIG_FUNCS: Table<bindings::drm_mode_config_funcs> = Table(bindings::drm_mode_config_funcs {
    fb_create: Some(bindings::drm_gem_fb_create_with_dirty),
    atomic_check: Some(bindings::drm_atomic_helper_check),
    atomic_commit: Some(bindings::drm_atomic_helper_commit),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

// The default order draws the planes before it enables the display; this one enables first,
// and `plane_update` needs the controller's clocks.
static MODE_CONFIG_HELPER_FUNCS: Table<bindings::drm_mode_config_helper_funcs> =
    Table(bindings::drm_mode_config_helper_funcs {
        atomic_commit_tail: Some(bindings::drm_atomic_helper_commit_tail_rpm),
        // SAFETY: As for `FOPS`.
        ..unsafe { zeroed() }
    });

// The plane keeps a mapped copy of the framebuffer ("shadow plane") that `plane_update` reads.
static PLANE_FUNCS: Table<bindings::drm_plane_funcs> = Table(bindings::drm_plane_funcs {
    update_plane: Some(bindings::drm_atomic_helper_update_plane),
    disable_plane: Some(bindings::drm_atomic_helper_disable_plane),
    destroy: Some(bindings::drm_plane_cleanup),
    atomic_create_state: Some(bindings::drm_gem_create_shadow_plane_state),
    atomic_duplicate_state: Some(bindings::drm_gem_duplicate_shadow_plane_state),
    atomic_destroy_state: Some(bindings::drm_gem_destroy_shadow_plane_state),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static PLANE_HELPER_FUNCS: Table<bindings::drm_plane_helper_funcs> = Table(bindings::drm_plane_helper_funcs {
    prepare_fb: Some(bindings::drm_gem_plane_helper_prepare_fb),
    begin_fb_access: Some(bindings::drm_gem_begin_shadow_fb_access),
    end_fb_access: Some(bindings::drm_gem_end_shadow_fb_access),
    atomic_check: Some(plane_check),
    atomic_update: Some(plane_update),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static CRTC_FUNCS: Table<bindings::drm_crtc_funcs> = Table(bindings::drm_crtc_funcs {
    atomic_create_state: Some(bindings::drm_atomic_helper_crtc_create_state),
    destroy: Some(bindings::drm_crtc_cleanup),
    set_config: Some(bindings::drm_atomic_helper_set_config),
    page_flip: Some(bindings::drm_atomic_helper_page_flip),
    atomic_duplicate_state: Some(bindings::drm_atomic_helper_crtc_duplicate_state),
    atomic_destroy_state: Some(bindings::drm_atomic_helper_crtc_destroy_state),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static CRTC_HELPER_FUNCS: Table<bindings::drm_crtc_helper_funcs> = Table(bindings::drm_crtc_helper_funcs {
    mode_valid: Some(crtc_mode_valid),
    atomic_check: Some(crtc_check),
    atomic_enable: Some(crtc_enable),
    atomic_disable: Some(crtc_disable),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static ENCODER_FUNCS: Table<bindings::drm_encoder_funcs> = Table(bindings::drm_encoder_funcs {
    destroy: Some(bindings::drm_encoder_cleanup),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static CONNECTOR_FUNCS: Table<bindings::drm_connector_funcs> = Table(bindings::drm_connector_funcs {
    reset: Some(bindings::drm_atomic_helper_connector_reset),
    fill_modes: Some(bindings::drm_helper_probe_single_connector_modes),
    destroy: Some(bindings::drm_connector_cleanup),
    atomic_duplicate_state: Some(bindings::drm_atomic_helper_connector_duplicate_state),
    atomic_destroy_state: Some(bindings::drm_atomic_helper_connector_destroy_state),
    // SAFETY: As for `FOPS`.
    ..unsafe { zeroed() }
});

static CONNECTOR_HELPER_FUNCS: Table<bindings::drm_connector_helper_funcs> =
    Table(bindings::drm_connector_helper_funcs {
        get_modes: Some(connector_get_modes),
        // SAFETY: As for `FOPS`.
        ..unsafe { zeroed() }
    });

// The callbacks below are called by the display core with valid pointers to objects inside a
// `Kms`, one commit at a time; that is the safety argument for all of them.

/// The hardware behind a display object, if the driver is still bound.
unsafe fn shared<'a>(kms: *mut Kms) -> Option<&'a Shared<'static>> {
    // SAFETY: `kms` is valid; `shared` is null or points to the live `Shared`.
    unsafe { (*kms).shared.as_ref() }
}

unsafe extern "C" fn plane_check(plane: *mut bindings::drm_plane, commit: *mut bindings::drm_atomic_commit) -> c_int {
    // SAFETY: See above. The states of a commit are indexed by the object's index.
    unsafe {
        let state = (*(*commit).planes.add((*plane).index as usize)).new_state;
        let crtc = (*state).crtc;
        let crtc_state =
            if crtc.is_null() { ptr::null_mut() } else { (*(*commit).crtcs.add((*crtc).index as usize)).new_state };
        // No scaling: the framebuffer has the size of the panel.
        bindings::drm_atomic_helper_check_plane_state(state, crtc_state, 1 << 16, 1 << 16, false, false)
    }
}

unsafe extern "C" fn plane_update(plane: *mut bindings::drm_plane, commit: *mut bindings::drm_atomic_commit) {
    // SAFETY: See above.
    unsafe {
        let kms = container_of!(plane, Kms, plane);
        let state = (*plane).state;
        let fb = (*state).fb;
        let Some(shared) = shared(kms) else { return };
        if fb.is_null() || !(*(*kms).crtc.state).active {
            return;
        }
        let old = (*(*commit).planes.add((*plane).index as usize)).old_state;
        let mut damage: bindings::drm_rect = zeroed();
        if !bindings::drm_atomic_helper_damage_merged(old, state, &mut damage) {
            return;
        }
        // `plane_check` only lets through unscaled framebuffers, and the plane only takes
        // XRGB8888, but this is what the loop below relies on, so make sure.
        if (*fb).width != MODE.hdisplay || (*fb).height != MODE.vdisplay || (*(*fb).format).format != FORMAT_XRGB8888 {
            return;
        }
        let pitch = (*fb).pitches[0] as usize;
        let shadow = state.cast::<bindings::drm_shadow_plane_state>();
        let pixels = (*shadow).data[0].__bindgen_anon_1.vaddr.cast::<u8>();
        let picture = core::slice::from_raw_parts(pixels, pitch * MODE.vdisplay as usize);
        let x = (damage.x1.clamp(0, MODE.hdisplay as i32) as usize, damage.x2.clamp(0, MODE.hdisplay as i32) as usize);
        let y = (damage.y1.clamp(0, MODE.vdisplay as i32) as usize, damage.y2.clamp(0, MODE.vdisplay as i32) as usize);
        let mut panel = shared.panel.lock();
        let began = now();
        panel.update(picture, pitch, x, y);
        if value(setting::PEN_TRACE) != 0 {
            dev_info!(panel.dev, "update: {} us for {} by {} pixels\n", (now() - began) / 1000, x.1 - x.0, y.1 - y.0);
        }
        if panel.busy() {
            shared.kick();
        }
    }
}

/// Waits until the picture that was handed over last is in the panel's memory. The compositor
/// says "drawn" once it is queued; drawn by the GPU, it arrives here only after that.
///
/// # Safety
///
/// `crtc` is initialised, and no lock is held.
unsafe fn arrived(crtc: *mut bindings::drm_crtc) {
    // SAFETY: The list and its lock belong to the display core, which keeps a commit alive while it
    // is on the list; the reference taken under the lock keeps it for us after that.
    unsafe {
        bindings::spin_lock(&raw mut (*crtc).commit_lock);
        let first = (*crtc).commit_list.next;
        let none = first == &raw mut (*crtc).commit_list;
        let commit = container_of!(first, bindings::drm_crtc_commit, commit_entry);
        if !none {
            bindings::refcount_inc(&raw mut (*commit).ref_.refcount);
        }
        bindings::spin_unlock(&raw mut (*crtc).commit_lock);
        if none {
            return;
        }
        // Not for ever: a picture that hangs in the GPU must not hold up the flash.
        bindings::wait_for_completion_timeout(&raw mut (*commit).hw_done, kernel::time::msecs_to_jiffies(200));
        if bindings::refcount_dec_and_test(&raw mut (*commit).ref_.refcount) {
            bindings::__drm_crtc_commit_free(&raw mut (*commit).ref_);
        }
    }
}

unsafe extern "C" fn global_refresh(
    drm: *mut bindings::drm_device,
    data: *mut c_void,
    _file: *mut bindings::drm_file,
) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's one byte.
    unsafe {
        if *data.cast::<u8>() != 0 {
            let kms: *mut Kms = container_of!(drm, Kms, drm);
            if let Some(shared) = shared(kms) {
                arrived(&raw mut (*kms).crtc);
                shared.panel.lock().flash = true;
                shared.kick();
            }
        }
    }
    0
}

/// The numbers of a request, which the display core hands over as bytes.
fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn address(bytes: &[u8], at: usize) -> usize {
    (number(bytes, at) as u64 | (number(bytes, at + 4) as u64) << 32) as usize
}

const PIXELS: usize = (MODE.hdisplay * MODE.vdisplay) as usize;

unsafe extern "C" fn off_screen(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's 16 bytes.
    let (request, shared) = unsafe { (*data.cast::<[u8; 16]>(), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    let picture = || -> Result<KVVec<u8>> {
        let mut picture = KVVec::from_elem(0u8, PIXELS, GFP_KERNEL)?;
        UserSlice::new(UserPtr::from_addr(address(&request, 8)), PIXELS).reader().read_slice(&mut picture)?;
        Ok(picture)
    };
    match picture() {
        Ok(picture) => {
            let mut panel = shared.panel.lock();
            picture.iter().enumerate().for_each(|(pixel, grey)| fast::set(&mut panel.off_screen, pixel, grey & 15));
            0
        }
        Err(e) => e.to_errno(),
    }
}

unsafe extern "C" fn extract_fbs(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's 40 bytes.
    let (request, shared) = unsafe { (*data.cast::<[u8; 40]>(), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    // One picture at a time: made under the lock, handed over without it.
    let copy = |which: usize, size: usize, fill: &dyn Fn(&Panel<'_>, &mut [u8])| -> Result {
        let to = address(&request, 8 * which);
        if to == 0 {
            return Ok(());
        }
        let mut picture = KVVec::from_elem(0u8, size, GFP_KERNEL)?;
        fill(&shared.panel.lock(), &mut picture);
        UserSlice::new(UserPtr::from_addr(to), size).writer().write_slice(&picture)
    };
    let phases = |panel: &Panel<'_>, out: &mut [u8]| {
        (0..PIXELS).for_each(|pixel| out[pixel / 4] |= fast::get(&panel.phases, pixel) << (2 * (pixel % 4)));
    };
    let all = || -> Result {
        copy(0, 3 * PIXELS, &|panel, out| {
            for (pixel, out) in out.chunks_exact_mut(3).enumerate() {
                out[0] = fast::get(&panel.countdown, pixel);
                out[2] = fast::get(&panel.wanted, pixel) << 4 | fast::heading(out[0], fast::get(&panel.shown, pixel));
            }
        })?;
        copy(1, PIXELS, &|panel, out| (0..PIXELS).for_each(|pixel| out[pixel] = panel.hints[pixel] | fast::get(&panel.frame, pixel)))?;
        copy(2, PIXELS, &|panel, out| {
            (0..PIXELS).for_each(|pixel| out[pixel] = fast::get(&panel.wanted, pixel) << 4 | fast::get(&panel.frame, pixel))
        })?;
        copy(3, PIXELS / 4, &phases)?;
        copy(4, PIXELS / 4, &phases)
    };
    match all() {
        Ok(()) => 0,
        Err(e) => e.to_errno(),
    }
}

unsafe extern "C" fn rect_hints(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's 16 bytes.
    let (request, shared) = unsafe { (*data.cast::<[u8; 16]>(), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    let default = if request[0] != 0 { request[1] & 0xf0 } else { value(setting::DEFAULT_HINT) as u8 };
    let count = number(&request, 4) as usize;
    let rects = || -> Result<KVec<u8>> {
        if count > MAX_RECTS || !hint::valid(default) {
            return Err(EINVAL);
        }
        let mut rects = KVec::from_elem(0u8, count * 24, GFP_KERNEL)?;
        UserSlice::new(UserPtr::from_addr(address(&request, 8)), rects.len()).reader().read_slice(&mut rects)?;
        if rects.chunks_exact(24).any(|r| !hint::valid(r[0] & 0xf0)) {
            return Err(EINVAL);
        }
        Ok(rects)
    };
    match rects() {
        Ok(rects) => {
            let mut panel = shared.panel.lock();
            VALUES[setting::DEFAULT_HINT].store(default.into(), Relaxed);
            panel.rects = rects;
            panel.rehint();
            0
        }
        Err(e) => e.to_errno(),
    }
}

unsafe extern "C" fn mode(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's 8 bytes, and goes back.
    let (m, shared) = unsafe { (&mut *data.cast::<[u8; 8]>(), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    if m[0] != 0 && m[1] > 1 || m[2] != 0 && m[3] > 2 {
        return EINVAL.to_errno();
    }
    let mut panel = shared.panel.lock();
    match m[0] {
        0 => m[1] = if panel.resting { 8 } else { panel.two_level as u8 },
        _ => panel.two_level = m[1] == 1,
    }
    match m[2] {
        0 => m[3] = value(setting::PATTERN) as u8,
        _ => VALUES[setting::PATTERN].store(m[3].into(), Relaxed),
    }
    match m[6] {
        0 => [m[4], m[5]] = (value(setting::REDRAW_DELAY) as u16).to_ne_bytes(),
        _ => VALUES[setting::REDRAW_DELAY].store(u16::from_ne_bytes([m[4], m[5]]).into(), Relaxed),
    }
    0
}

unsafe extern "C" fn zero_waveform(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's 8 bytes, and goes back.
    let (m, shared) = unsafe { (&mut *data.cast::<[u8; 8]>(), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    let mut panel = shared.panel.lock();
    match (m[0], m[1]) {
        (0, _) => m[1] = panel.resting as u8,
        (_, 0) => {
            (panel.zero, panel.resting) = (false, false);
            // What a sequence left on the panel is not what `shown` says: redraw everything.
            panel.flash |= core::mem::take(&mut panel.scribbled);
        }
        _ => panel.zero = true,
    }
    if panel.busy() {
        shared.kick();
    }
    0
}

unsafe extern "C" fn phase_sequence(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's `SEQUENCE` bytes.
    let (request, shared) = unsafe { (core::slice::from_raw_parts(data.cast::<u8>(), SEQUENCE), shared(container_of!(drm, Kms, drm))) };
    let Some(shared) = shared else { return ENODEV.to_errno() };
    let mut sequence = KVec::new();
    if let Err(e) = sequence.extend_from_slice(request, GFP_KERNEL) {
        return Error::from(e).to_errno();
    }
    let mut panel = shared.panel.lock();
    panel.sequence = Some(sequence);
    if panel.busy() {
        shared.kick();
    }
    0
}

unsafe extern "C" fn ink_request(drm: *mut bindings::drm_device, data: *mut c_void, file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's six numbers.
    unsafe {
        let [left, top, right, bottom, width, _] = *data.cast::<[u16; 6]>();
        let Some(shared) = shared(container_of!(drm, Kms, drm)) else { return ENODEV.to_errno() };
        if left > right || top > bottom {
            return EINVAL.to_errno();
        }
        let within = |a: u16, b: u16, size: u32| ((a as u32).min(size) as usize, (b as u32).min(size) as usize);
        let mut panel = shared.panel.lock();
        // What the pen wrote before this request belongs to the ink that is brought in line now.
        shared.pen_to(&mut panel);
        panel.sync_ink();
        panel.ink = (width > 0).then(|| Ink {
            x: within(left, right, MODE.hdisplay),
            y: within(top, bottom, MODE.vdisplay),
            width: width.min(64).into(),
            owner: file as usize,
        });
        shared.pen.on.store(panel.ink.is_some(), Relaxed);
        if panel.busy() {
            shared.kick();
        }
    }
    0
}

unsafe extern "C" fn clean_request(drm: *mut bindings::drm_device, data: *mut c_void, _file: *mut bindings::drm_file) -> c_int {
    // SAFETY: See above; `data` is the display core's copy of the caller's four numbers.
    unsafe {
        let [left, top, right, bottom] = *data.cast::<[u16; 4]>();
        let Some(shared) = shared(container_of!(drm, Kms, drm)) else { return ENODEV.to_errno() };
        if left > right || top > bottom {
            return EINVAL.to_errno();
        }
        let within = |a: u16, b: u16, size: u32| ((a as u32).min(size) as usize, (b as u32).min(size) as usize);
        let (x, y) = (within(left, right, MODE.hdisplay), within(top, bottom, MODE.vdisplay));
        let mut panel = shared.panel.lock();
        panel.clean = Some(match panel.clean {
            Some((cx, cy)) => ((cx.0.min(x.0), cx.1.max(x.1)), (cy.0.min(y.0), cy.1.max(y.1))),
            None => (x, y),
        });
        panel.clean_at = now();
        if panel.busy() {
            shared.kick();
        }
    }
    0
}

/// A program has closed the display device: its request for ink ends with it.
unsafe extern "C" fn closed(drm: *mut bindings::drm_device, file: *mut bindings::drm_file) {
    // SAFETY: See above.
    if let Some(shared) = unsafe { shared(container_of!(drm, Kms, drm)) } {
        let mut panel = shared.panel.lock();
        if panel.ink.as_ref().is_some_and(|ink| ink.owner == file as usize) {
            shared.pen.on.store(false, Relaxed);
            panel.ink = None;
            panel.sync_ink();
            if panel.busy() {
                shared.kick();
            }
        }
    }
}

// The three callbacks of the pen listener. The input core calls `pen_event` with interrupts
// off, for every value of every report of a device that `pen_connect` took.

unsafe extern "C" fn pen_event(handle: *mut bindings::input_handle, kind: c_uint, code: c_uint, _value: c_int) {
    // SAFETY: The handler is the field of a live `Shared` (it is unregistered before that goes
    // away), and the handle's device is valid while events come from it.
    let (shared, dev) = unsafe {
        (&*container_of!((*handle).handler.cast::<Opaque<bindings::input_handler>>(), Shared<'_>, pen_handler), (*handle).dev)
    };
    if (kind, code) != (bindings::EV_SYN, bindings::SYN_REPORT) || !shared.pen.on.load(Relaxed) {
        return;
    }
    // A report is complete. It only held what changed, so the pen's state is taken from the
    // device's own record of it.
    // SAFETY: The input core keeps the record valid and unchanged during this call; a device
    // that reports positions has the table of their ranges.
    let (key, position) = unsafe {
        let key = |code: u32| (*dev).key[(code / usize::BITS) as usize] >> (code % usize::BITS) & 1 != 0;
        // In pixels: the pen's range covers the panel, in the panel's own orientation.
        let position = |axis: u32, size: u32| {
            let info = &*(*dev).absinfo.add(axis as usize);
            ((info.value.max(0) as u64 * size as u64 / (info.maximum.max(1) as u64 + 1)) as u32).min(size - 1)
        };
        (key, position)
    };
    let sample = if key(bindings::BTN_TOUCH) && !key(bindings::BTN_TOOL_RUBBER) {
        position(bindings::ABS_X, MODE.hdisplay) | position(bindings::ABS_Y, MODE.vdisplay) << 16
    } else {
        Pen::UP
    };
    let (at, near) = (now(), key(bindings::BTN_TOOL_PEN));
    let came = near != shared.pen.near.swap(near, Relaxed);
    if near && came || sample != Pen::UP {
        shared.pen.stirred.store(at, Relaxed);
    }
    // `work` hears of a pen that comes or goes too: it has the supplies ready for one that is near.
    if shared.pen.put(sample, at) || came {
        shared.kick();
    }
}

unsafe extern "C" fn pen_connect(
    handler: *mut bindings::input_handler,
    dev: *mut bindings::input_dev,
    _id: *const bindings::input_device_id,
) -> c_int {
    // SAFETY: All-zero is the empty handle.
    let handle = match KBox::new(unsafe { zeroed::<bindings::input_handle>() }, GFP_KERNEL) {
        Ok(handle) => KBox::into_raw(handle),
        Err(_) => return ENOMEM.to_errno(),
    };
    // SAFETY: The input core passes a valid handler and device; the handle is ours until it is
    // registered, and again once that failed or was undone.
    unsafe {
        (*handle).dev = dev;
        (*handle).handler = handler;
        (*handle).name = c"ebc_rs".as_ptr();
        let mut result = bindings::input_register_handle(handle);
        if result == 0 {
            result = bindings::input_open_device(handle);
            if result != 0 {
                bindings::input_unregister_handle(handle);
            }
        }
        if result != 0 {
            drop(KBox::from_raw(handle));
        }
        result
    }
}

unsafe extern "C" fn pen_disconnect(handle: *mut bindings::input_handle) {
    // SAFETY: `handle` is one that `pen_connect` registered and opened.
    unsafe {
        bindings::input_close_device(handle);
        bindings::input_unregister_handle(handle);
        drop(KBox::from_raw(handle));
    }
}

unsafe extern "C" fn crtc_mode_valid(
    crtc: *mut bindings::drm_crtc,
    mode: *const bindings::drm_display_mode,
) -> bindings::drm_mode_status {
    // SAFETY: See above.
    unsafe { bindings::drm_crtc_helper_mode_valid_fixed(crtc, mode, &(*container_of!(crtc, Kms, crtc)).mode) }
}

unsafe extern "C" fn crtc_check(crtc: *mut bindings::drm_crtc, commit: *mut bindings::drm_atomic_commit) -> c_int {
    // SAFETY: See above.
    unsafe {
        let state = (*(*commit).crtcs.add((*crtc).index as usize)).new_state;
        // There is no vertical blanking interrupt; the core completes page flips itself.
        (*state).no_vblank = true;
        if (*state).enable {
            return bindings::drm_atomic_helper_check_crtc_primary_plane(state);
        }
        0
    }
}

unsafe extern "C" fn crtc_enable(crtc: *mut bindings::drm_crtc, _commit: *mut bindings::drm_atomic_commit) {
    // SAFETY: See above.
    if let Some(shared) = unsafe { shared(container_of!(crtc, Kms, crtc)) } {
        let mut panel = shared.panel.lock();
        if let Err(e) = panel.enable() {
            dev_err!(panel.dev, "enabling failed: {:?}\n", e);
        }
        // Pixels that were on their way when the display was switched off.
        if panel.busy() {
            shared.kick();
        }
    }
}

unsafe extern "C" fn crtc_disable(crtc: *mut bindings::drm_crtc, _commit: *mut bindings::drm_atomic_commit) {
    // SAFETY: See above.
    if let Some(shared) = unsafe { shared(container_of!(crtc, Kms, crtc)) } {
        shared.panel.lock().disable();
    }
}

unsafe extern "C" fn connector_get_modes(connector: *mut bindings::drm_connector) -> c_int {
    // SAFETY: See above.
    unsafe { bindings::drm_connector_helper_get_modes_fixed(connector, &(*container_of!(connector, Kms, connector)).mode) }
}

/// Creates the display objects for `dev` and registers them; `shared` must stay where it is
/// until `Kms::shared` has been cleared again.
fn register(dev: &device::Device<Bound>, shared: *const Shared<'static>) -> Result<*mut Kms> {
    // `Device` is a transparent wrapper around the C structure, whose address the kernel crate
    // does not hand out to modules.
    let raw_dev = ptr::from_ref(dev).cast_mut().cast::<bindings::device>();
    // SAFETY: `raw_dev` is a bound device, the driver table is static, and the display core
    // zeroes the allocation: a valid `Kms` with a null `shared`.
    let kms = from_err_ptr(unsafe {
        bindings::__devm_drm_dev_alloc(raw_dev, &DRIVER.0, size_of::<Kms>(), offset_of!(Kms, drm))
    })?
    .cast::<Kms>();
    // SAFETY: `kms` is valid and not yet shared; the calls follow the order every C display
    // driver uses, and all tables are static.
    unsafe {
        let drm = &raw mut (*kms).drm;
        let m = &mut (*kms).mode;
        m.clock = (DCLK_MHZ * 1000) as i32;
        (m.hdisplay, m.hsync_start, m.hsync_end, m.htotal, m.hskew) =
            (MODE.hdisplay as u16, MODE.hsync_start as u16, MODE.hsync_end as u16, MODE.htotal as u16, MODE.hskew as u16);
        (m.vdisplay, m.vsync_start, m.vsync_end, m.vtotal) =
            (MODE.vdisplay as u16, MODE.vsync_start as u16, MODE.vsync_end as u16, MODE.vtotal as u16);
        (m.width_mm, m.height_mm) = (MODE.width_mm as u16, MODE.height_mm as u16);
        m.type_ = (bindings::DRM_MODE_TYPE_DRIVER | bindings::DRM_MODE_TYPE_PREFERRED) as u8;

        to_result(bindings::drmm_mode_config_init(drm))?;
        let config = &mut (*drm).mode_config;
        (config.min_width, config.max_width) = (MODE.hdisplay, MODE.hdisplay);
        (config.min_height, config.max_height) = (MODE.vdisplay, MODE.vdisplay);
        config.funcs = &MODE_CONFIG_FUNCS.0;
        config.helper_private = &MODE_CONFIG_HELPER_FUNCS.0;

        let plane = &raw mut (*kms).plane;
        (*plane).helper_private = &PLANE_HELPER_FUNCS.0;
        to_result(bindings::drm_universal_plane_init(
            drm,
            plane,
            0,
            &PLANE_FUNCS.0,
            FORMATS.as_ptr(),
            FORMATS.len() as u32,
            MODIFIERS.as_ptr(),
            bindings::drm_plane_type_DRM_PLANE_TYPE_PRIMARY,
            ptr::null::<core::ffi::c_char>(),
        ))?;
        bindings::drm_plane_enable_fb_damage_clips(plane);

        let crtc = &raw mut (*kms).crtc;
        (*crtc).helper_private = &CRTC_HELPER_FUNCS.0;
        to_result(bindings::drm_crtc_init_with_planes(
            drm,
            crtc,
            plane,
            ptr::null_mut(),
            &CRTC_FUNCS.0,
            ptr::null::<core::ffi::c_char>(),
        ))?;

        let encoder = &raw mut (*kms).encoder;
        (*encoder).possible_crtcs = 1 << (*crtc).index;
        to_result(bindings::drm_encoder_init(
            drm,
            encoder,
            &ENCODER_FUNCS.0,
            bindings::DRM_MODE_ENCODER_NONE as i32,
            ptr::null::<core::ffi::c_char>(),
        ))?;

        let connector = &raw mut (*kms).connector;
        to_result(bindings::drm_connector_init(
            drm,
            connector,
            &CONNECTOR_FUNCS.0,
            bindings::DRM_MODE_CONNECTOR_DPI as i32,
        ))?;
        (*connector).helper_private = &CONNECTOR_HELPER_FUNCS.0;
        to_result(bindings::drm_connector_attach_encoder(connector, encoder))?;

        bindings::drm_mode_config_reset(drm);
        (*kms).shared = shared;
        if let Err(e) = to_result(bindings::drm_dev_register(drm, 0)) {
            (*kms).shared = ptr::null();
            return Err(e);
        }
        // The kernel's own users of the display: the text console.
        bindings::drm_client_setup(drm, ptr::null());
    }
    Ok(kms)
}

kernel::module_platform_driver! {
    type: EbcDriver,
    name: "ebc_rs",
    authors: ["Supernote Linux port"],
    description: "Rockchip EBC e-ink controller",
    license: "GPL v2",
    params: {
        // Used until the panel's own sensor has been read, and for good where the device tree
        // has no "epd-thermal" zone for it.
        temperature: i32 {
            default: 25,
            description: "Panel temperature in degrees C until the sensor is read (selects the waveform)",
        },
    },
}

kernel::of_device_table!(
    OF_TABLE,
    <EbcDriver as platform::Driver>::IdInfo,
    [(of::DeviceId::new(c"rockchip,rk3568-ebc"), ())]
);

struct EbcDriver;

struct EbcData<'bound> {
    kms: *mut Kms,
    // Dropped after `drop` below has cut the display and the worker off from it.
    shared: Pin<KBox<Shared<'bound>>>,
    /// The pen listener is registered, and so is the notice of sleep.
    listening: bool,
    told_of_sleep: bool,
}

// SAFETY: `kms` is only used to unregister the display, which may happen on any thread.
unsafe impl Send for EbcData<'_> {}

impl Drop for EbcData<'_> {
    fn drop(&mut self) {
        // SAFETY: `kms` stays allocated until the device's managed resources are released,
        // which is after this. Once the display is unplugged and shut down, no callback runs.
        unsafe {
            if self.listening {
                // No pen reports after this.
                bindings::input_unregister_handler(self.shared.pen_handler.get());
            }
            let drm = &raw mut (*self.kms).drm;
            for setting in &SETTINGS.0 {
                bindings::device_remove_file((*drm).dev, setting); // nothing happens if it was never made
            }
            SHARED.store(ptr::null_mut(), Relaxed);
            if self.told_of_sleep {
                bindings::unregister_pm_notifier(self.shared.sleep.get());
            }
            bindings::drm_dev_unplug(drm);
            bindings::drm_atomic_helper_shutdown(drm);
            (*self.kms).shared = ptr::null();
            // Nothing queues the work any more; wait for a run in progress.
            bindings::cancel_work_sync(self.shared.work.get());
        }
    }
}

impl platform::Driver for EbcDriver {
    type IdInfo = ();
    type Data<'bound> = EbcData<'bound>;
    const OF_ID_TABLE: Option<of::IdTable<Self::IdInfo>> = Some(&OF_TABLE);

    fn probe<'bound>(
        pdev: &'bound platform::Device<Core<'_>>,
        _info: Option<&'bound Self::IdInfo>,
    ) -> impl PinInit<Self::Data<'bound>, Error> + 'bound {
        let bound: &'bound platform::Device<Bound> = pdev;
        let dev: &'bound device::Device<Bound> = bound.as_ref();

        let firmware = Firmware::request(c"rockchip/ebc.wbf", dev)?;
        let temp = wbf::Wbf::new(firmware.data()).ok_or(EINVAL)?.temp_index(module_parameters::temperature.value());

        // SAFETY: Nothing else uses this device for DMA yet.
        unsafe { pdev.dma_set_mask_and_coherent(DmaMask::new::<32>())? };
        let size = PITCH * MODE.vdisplay as usize;

        let hclk = Clk::get(dev, Some(c"hclk"))?;
        let dclk = Clk::get(dev, Some(c"dclk"))?;
        let rate = Hertz::from_mhz(DCLK_MHZ as usize);
        Clk::get(dev, Some(c"cpll_333m"))?.set_rate(rate)?;
        dclk.set_rate(rate)?;

        // The power domain needs no code: the platform bus switches it on for probe, and it
        // stays on while runtime power management is not enabled for the device.
        // shortcut: so it also stays on between refreshes; add runtime PM when battery life
        // is looked at.
        let mut lut = KVec::from_elem(0u32, MAX_PHASES * wbf::WORDS_PER_PHASE, GFP_KERNEL)?;
        let (chunk_lut, chunks) = chunked(&firmware, temp, &mut lut)?;
        // White, or the C driver's file for it: a grey per byte, here in the panel's own frame
        // (the C driver wants the picture mirrored).
        let mut off_screen = KVVec::from_elem(0xff, size, GFP_KERNEL)?;
        if let Ok(file) = Firmware::request_nowarn(c"rockchip/rockchip_ebc_default_screen_x4y4.bin", dev) {
            if file.data().len() == 2 * size {
                file.data().iter().enumerate().for_each(|(pixel, grey)| fast::set(&mut off_screen, pixel, grey & 15));
            }
        }

        let panel = Panel {
            dev,
            io: bound.io_request_by_index(0).ok_or(ENODEV)?.iomap_sized::<REG_SIZE>()?,
            hclk,
            dclk,
            firmware,
            temp,
            lut,
            chunk_lut,
            chunks,
            // The panel is taken to white before anything is drawn.
            shown: KVVec::from_elem(0xff, size, GFP_KERNEL)?,
            wanted: KVVec::from_elem(0xff, size, GFP_KERNEL)?,
            frame: KVVec::from_elem(0xff, size, GFP_KERNEL)?,
            hints: KVVec::from_elem(hint::DEFAULT, (MODE.hdisplay * MODE.vdisplay) as usize, GFP_KERNEL)?,
            rects: KVec::new(),
            two_level: false,
            direct: false,
            zero: false,
            resting: false,
            sequence: None,
            phases: KVVec::from_elem(0, size, GFP_KERNEL)?,
            scribbled: false,
            off_screen,
            off: false,
            asleep: false,
            suspended: false,
            ink: None,
            pen_at: None,
            inked: None,
            rested: KVVec::from_elem(0xff, size, GFP_KERNEL)?,
            moved: false,
            countdown: KVVec::from_elem(0, size, GFP_KERNEL)?,
            dma_shown: Coherent::<u8>::zeroed_slice(dev, size, GFP_KERNEL)?,
            dma_wanted: Coherent::<u8>::zeroed_slice(dev, size, GFP_KERNEL)?,
            dma_countdown: Coherent::<u8>::zeroed_slice(dev, size, GFP_KERNEL)?,
            running: 0,
            active: ((0, 0), (0, 0)),
            slow: false,
            flash: false,
            clean: None,
            clean_at: 0,
            dsp_start: 0,
            enabled: false,
            flying: false,
            chunking: false,
            cleared: false,
            trace: Trace::default(),
        };
        let shared = KBox::pin_init(
            pin_init!(Shared {
                panel <- new_mutex!(panel),
                // SAFETY: `slot` is the place for a work item; `work` matches its signature.
                work <- Opaque::ffi_init(|slot| unsafe {
                    bindings::init_work_with_key(
                        slot,
                        Some(work),
                        false,
                        c"ebc_rs".as_ptr(),
                        static_lock_class!().as_ptr(),
                    )
                }),
                wake <- new_condvar!(),
                pen: Pen::new(),
                // SAFETY: `slot` is the place for a listener; all-zero is an empty one.
                pen_handler <- Opaque::ffi_init(|slot: *mut bindings::input_handler| unsafe {
                    slot.write(bindings::input_handler {
                        event: Some(pen_event),
                        connect: Some(pen_connect),
                        disconnect: Some(pen_disconnect),
                        name: c"ebc_rs".as_ptr(),
                        id_table: PEN_IDS.0.as_ptr(),
                        ..zeroed()
                    })
                }),
                // SAFETY: `slot` is the place for an entry.
                sleep <- Opaque::ffi_init(|slot: *mut bindings::notifier_block| unsafe {
                    slot.write(bindings::notifier_block { notifier_call: Some(sleep_event), next: ptr::null_mut(), priority: 0 })
                }),
            }),
            GFP_KERNEL,
        )?;
        let kms = register(dev, ptr::from_ref(&*shared).cast::<c_void>().cast())?;
        let mut data = EbcData { kms, shared, listening: false, told_of_sleep: false };
        SHARED.store(ptr::from_ref(&*data.shared).cast_mut().cast(), Relaxed);
        // SAFETY: `dev` is bound to this driver, whose C structure is the module's own (the
        // kernel crate's `Device` wraps the C one without adding anything); the callbacks are
        // static and look at `SHARED`.
        unsafe { (*(*ptr::from_ref(dev).cast_mut().cast::<bindings::device>()).driver).pm = &SLEEP.0 };
        for setting in &SETTINGS.0 {
            // SAFETY: `kms` was just made for the bound device; the files are removed when `data` is dropped.
            to_result(unsafe { bindings::device_create_file((*kms).drm.dev, setting) })?;
        }
        // SAFETY: The entry is initialised and stays in place until `data` is dropped.
        to_result(unsafe { bindings::register_pm_notifier(data.shared.sleep.get()) })?;
        data.told_of_sleep = true;
        // Last: if it fails, dropping `data` takes the display down again.
        // SAFETY: The listener is initialised and stays in place until `data` is dropped.
        to_result(unsafe { bindings::input_register_handler(data.shared.pen_handler.get()) })?;
        data.listening = true;
        Ok(data)
    }
}
