# companion

What runs on the computer beside the tablet, over the USB cable. For now a proof of concept with one use: teaching the
tablet's reader of handwriting from the to-dos you wrote by hand and put right
([how that works](../nomad/recognise/README.md#teaching-it-your-handwriting)). Your writing goes from the tablet to a
folder on your computer and nowhere else.

```sh
python3 companion/companion.py find                 # is the tablet there
python3 companion/companion.py fetch todos          # the planner's to-dos, into the folder todos
python3 companion/companion.py check todos          # how many lines can be learnt from, and why not the others
python3 companion/companion.py teach todos out      # a few minutes; writes out only if the reader got better
python3 companion/companion.py put out              # to /tmp/companion/model on the tablet, for a trial
python3 companion/companion.py read todos/general/UID.ics    # the tablet reads one to-do with both models
python3 companion/companion.py put out --install    # in place of the reader's model; the old one stays as recognise.old
```

`fetch --from DIR`, `put --to DIR` and `read --with DIR` name other folders on the tablet. A trial model is gone when
the tablet restarts; a program started with `NOMAD_READER=/tmp/companion/model` reads with it.

It needs Python 3.12, and for `check` and `teach` also `cargo` and `uv`. Self-check: `python3 companion/test.py`.

## What it fakes

- **The tablet's side is the root shell on the USB serial port** ([docs/shell.md](../docs/shell.md)): no program of
  ours answers there, no password, anybody with the cable is root. A real companion needs a small service on the
  tablet with its own commands (list, fetch, put, install a model) and a pairing step.
- **Files go over HTTP on the USB network card**, between the IPv6 addresses both ends give themselves: the computer
  serves one folder for the length of a command and the tablet's `wget` fetches from it or posts to it.
- **Finding the tablet works on macOS only** (`ioreg`), and the serial port is opened the Unix way (`termios`).
- `teach` starts from the model in this repository, not from the one on the tablet.
