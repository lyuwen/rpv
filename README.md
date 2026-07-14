# rpv

`rpv` is a Rust port of [`pv`](https://www.ivarch.com/programs/pv.shtml) (Pipe
Viewer) version 1.6.6 by Andrew Wood. It monitors the progress of data through a
pipe, printing to standard error while copying standard input to standard output
like `cat(1)`.

This is a from-scratch port of pv 1.6.6; the upstream C source it was based on
is not distributed with this repository. pv's own shell test scripts, however,
are vendored under `tests/shell/cases/` so the test suite is self-contained.

## Building

```sh
cargo build --release
```

The resulting binary is `target/release/rpv`.

## Usage

```
Usage: rpv [OPTION] [FILE]...
```

Run `rpv -h` for the full option list. All of pv's display switches, output
modifiers, and data-transfer modifiers are supported:

- Display: `-p -t -e -I -r -a -b -T -A -F -n -q`
- Output modifiers: `-W -D -s -l -0 -i -w -H -N -f -c`
- Data transfer: `-L -B -C -E -S`
- General: `-P -h -V`

### Differences from the original

- **`splice(2)`** is never used; transfers always go through the read/write
  buffer (equivalent to always passing `-C`). This is always correct and keeps
  `-A`/`-T` working.
- **`-R` (remote control)** and **`-d` (watchfd)** rely on SysV IPC and
  `/proc` fd-watching respectively. They are not implemented; `-R` reports that
  IPC is unsupported (exit status 1) and is intentionally omitted from `-h`
  output, so pv's own remote-control tests self-skip.

`-c` (cursor positioning) **is** implemented, including the multi-instance
coordination from pv's `cursor.c`: instances share a SysV shared-memory segment
keyed on the controlling tty, each claims a distinct terminal row (discovered
via the `ESC[6n` cursor-position query), and repaints only that row with
absolute `ESC[y;1H` positioning. Terminal access is serialised with a POSIX
write lock, falling back to a per-tty lock file under `$TMPDIR`.

## Tests

The test suite is fully self-contained — it does not depend on any external
`pv` checkout. Three layers are included:

1. **Unit tests** (`cargo test --lib`) cover the number parser, the option
   parser, and the display/format logic.
2. **Integration tests** (`tests/integration.rs`) spawn the built binary. They
   port pv's own `tests/000`–`tests/020` shell scripts and add many more cases
   covering each CLI option.
3. **Vendored shell tests** — pv's own test scripts are kept verbatim under
   `tests/shell/cases/`, and `tests/shell/run.sh` runs them against the built
   `rpv` binary. There is also `tests/shell/pty_cursor_test.py`, which drives
   two `rpv -c` instances inside a real pseudo-terminal to verify cursor
   coordination.

Run the Rust tests with:

```sh
cargo test
```

Run the vendored shell tests (after `cargo build --release`) with:

```sh
sh tests/shell/run.sh
```
