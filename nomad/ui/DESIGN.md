# How the Nomad's programs look and behave

Every program on the tablet (home, notes, reader, settings, the boot menu) draws with this
crate and keeps to this page, so that they read as one hand's work. The look is that of a
well-set printed form: black on white, one typeface, a heavy rule over a heading, hairlines
between rows, values at the right, much white. It is our own; reMarkable's software was looked
at for its restraint (content first, few controls, tools and their options in one place), and
nothing of its layouts, pictures or wording is taken. The same holds for Ratta's.

## The screen is e-ink

It shows black and white at once, greys in a second pass, and keeps a shadow of what was there.
So:

- **Greys are for pictures only**: covers, thumbnails, photographs, a pen that writes grey.
  The second pass drives only the pixels that are to be grey, so everything around a picture
  is left alone, and a screen without one has no second pass. Pictures of pages (thumbnails)
  are reduced to the four greys 0x00, 0x55, 0xaa, 0xff before they are drawn.
- **All else is black and white**: letters and icons have hard edges, and what cannot be used
  now is drawn in `kit::PALE`, which is every second pixel black. No grey areas, no shadows, no
  gradients, no dimmed background behind a panel. The one exception is a book's text when the
  reader's "Font smoothing" is switched on.
- **Nothing moves.** No animation, no blinking cursor, no spinner, no progress bar that creeps.
  Work that takes time says so in words ("Syncing…") and is replaced by the result. Where its steps can be
  counted, a bar may go on with each step that is done (Settings, "Updates").
- **Change as little as possible.** Draw the whole screen into an `Image` and hand it over with
  `Canvas::update`: only what differs reaches the panel. Do not redraw on a timer unless what
  is shown changed (a clock changes once a minute, not once a second).
- **No scrolling.** Lists and grids come in pages: `kit::pager`, and a swipe left or right where
  that is natural (`ui::swipe` in `App::release`). A page turn is one change of the screen.
- **Large black areas leave shadows.** What is chosen is white on black (a row, a key, a tool);
  nothing else is. Never a black screen or a black half.
- **A hovering pen changes nothing.** Only its tip, pressed, is a touch.
- **Touch targets are a centimetre** (118 pixels) or more: `kit::ROW`, `kit::BAR`. The panel
  has 300 dots an inch: 1404 x 1872 upright, 1872 x 1404 lying; both must work.
- **After a panel or a dark picture goes away** the page under it may show its shadow. The kit's
  window has the screen driver clean that spot once the screen has rested (`ui::clean`), unless
  more than half of the screen changed: a page turn never flashes. Programs do nothing for it.

## Type

Atkinson Hyperlegible Next, regular and bold (its italic, a feature of this crate, is for the
text of books alone). Five sizes and no others: `TITLE` (the screen's
name in the bar, the title of a question), `BODY` (rows, buttons, text), `STRONG` (the same,
bold), `SMALL` (values, notes, counts), `HEAD` (headings of groups). Text is black; hierarchy
comes from size, weight and place, not from grey. Left-aligned; only a button's label, a
choice and an empty page's line are centred.

## Words

- Sentence case everywhere: "Date and time", "New notebook". No capitals for effect, no
  exclamation marks, no emoji, no "please", no "successfully", no "Oops".
- A label is a word or two. A value is what it is now: "On", "Home", "12 notebooks",
  "Today 14:32". No sentence explains what a row does if its name can say it.
- Use the words people know from other programs: "Default", "Set all to default", "Line
  spacing", "Font smoothing". No home-made ones for them.
- Explanations (`kit::note`) only where a person would otherwise be lost, one sentence, in
  the user's terms: nothing about files, programs, settings keys, pixels, waveforms or paths.
  A folder is shown by its name, never by its path.
- When something fails, say what the person can do: "No connection. Turn on Wi-Fi and try
  again." The technical cause goes to the log (stderr), not to the screen.
- The same thing has the same name in every program: Notebook, Document, Folder, Page, Sync,
  Delete, Rename, Move, Cancel, Done.
- Icons are Phosphor's, by name (`Canvas::icon`), `kit::ICON` high in bars and rows. Back is
  "caret-left", close "x", more "dots-three", add "plus", done "check", settings "gear",
  sync "arrows-clockwise", delete "trash", search "magnifying-glass", locked with a password
  "lock" (in place of the file's own icon or picture, and the word "Locked" in place of what
  would be told of it; the sentences are `lock::shut` and `lock::kept`). An icon alone only where
  its meaning is common; otherwise icon and word, or the word alone.

## The parts (`kit`)

- `bar`: every screen has one. Left: back or close. Then the title. Right: at most four icons
  (five on home's first screen, which leads to the planner too)
  for what the screen is for. Nothing else in it, except the button to the files beside the title
  of home's first screen.
- `row`: label left, value right, then `Tail::Go` (leads on), `Tail::Switch`, `Tail::Tick`.
  Rows of one kind stand together under a `heading`.
- `button`: one `Look::Main` on a screen or panel at most (what the screen is for); the others
  plain. Destructive things ask first with `ask`.
- `choice`: two to five things of which one holds.
- `panel`: a menu or sheet over the page; it closes when something in it is chosen or the page
  beside it is touched.
- `notice`: what just happened, one line, gone with the next touch.
- `empty`: a page with nothing yet says so and how to begin.
- The keyboard (`ui::Keyboard`) has the letters as the layout chosen in Settings has them. What can only be a
  number (a page, a date, a time) is typed into a `Field::numbers`, and the keyboard is digits alone.

A screen is made of these. If one is missing, draw it in your program in the same measures
(`MARGIN`, `ROW`, `RULE`, `EDGE`, `RADIUS`) and say so, so that it can move here.

## The mouse

A mouse is a finger (`ui::mouse`; `window::run` has it): its left button down is a touch, and a click a tap. The
wheel is the page keys; the other buttons do nothing. Its arrow is on the screen only while it moves and for half a
second after. So nothing may show only under the arrow.

## The side strips

The two strips beside the screen are swiped, not tapped: four swipes. What each does in a notebook and in a
document is the owner's choice (Settings, "Side strips"; `ui::strips` holds the choices and what is usual: up
the right strip redraws the whole panel everywhere, the left strip is undo and redo in a notebook and the pages
in a document, down the right strip is the notebook's menu). A program gets the choice as `App::strip` and never
the swipe itself. Use the strips for what the hand at the edge wants without looking. A swipe that means nothing
where the program is does nothing: no message.

## The shutter

The time, the day, the battery, Wi-Fi and the last sync are not on any program's screen: a finger that comes
down in the first 5 mm under the top edge and goes 1.5 cm down pulls a shutter over the top of whatever
program is in front (`ui::shutter`; `window::run` has it, a program with its own window hooks it in as `notes`
does in `top.rs`). It has one row of things to switch that exist as code: Wi-Fi, auto-rotate (only with the
turn sensor), refresh the screen, Settings. A swipe up, a tap on its mark or beside it puts it away. So:

- Do not draw a clock, a battery or a Wi-Fi mark on a screen. The foot of a page is for its pages.
- A button in the first 5 mm under the top edge answers when the finger leaves, not when it lands, because
  that finger may be pulling the shutter. Nothing else changes for a program: a tap there is a tap, a swipe
  across is a swipe. Do not put there what must answer on landing (keys), and no swipe downwards of your own.
- The pen never pulls it, and a finger does not while the pen is at the screen.
- It comes in one change and goes in one, and what was under it is there again to the pixel; the program's
  own drawing goes on beside it. It reads files when it opens, asks `settings status` for the rest and fills
  that in, keeps the minute while it is open, and does nothing at all while it is closed.
- What it switches it switches through `settings` (`settings set`, `settings wifi on|off`), so that there is
  one place that knows how. A program that holds the kept settings reads them again in `App::kept_changed`.

## Starting

A program is on the panel 170 to 180 ms after it is started (measured; `NOMAD_MARKS=1` writes the stages of a
start into the kernel log). What that needs: `ui::text::warm()` first thing; nothing asked of the system before
the first page is drawn (draw what is known, fill in the rest in one redraw); icons that are in
`font/Phosphor-used.ttf` (run `font/used-icons.sh` after using a new one, or it costs 130 ms).

## Looking at it

Every program has tests that draw each of its screens into an `Image` and, with an environment
variable set, write them as PPM files. Look at them (`ffmpeg -i x.ppm x.png`) before calling a
screen done: upright and lying, with long names, with nothing in the list, with an error.
