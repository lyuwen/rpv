#!/usr/bin/env python3
"""Drive `rpv -c` inside a real PTY and inspect the cursor-positioning output.

Runs two `rpv -c` instances in a pipe (like the user's command) with a PTY as
their stderr, then reports which absolute-row escape sequences (ESC[<y>;1H)
each instance emitted. If cursor coordination works, the two instances target
different rows.

A raw PTY master does not answer the ESC[6n cursor-position query that real
terminal emulators do, so this harness emulates that: whenever it sees ESC[6n
from an instance it writes back a synthetic ESC[<row>;1R report, handing out an
increasing row each time so the two instances start on different lines.
"""
import os
import pty
import re
import select
import subprocess
import sys
import threading
import time

RPV = os.path.abspath("target/release/rpv")

payload = b"x" * (4 * 1024 * 1024)


def main() -> int:
    master, slave = pty.openpty()

    p1 = subprocess.Popen(
        [RPV, "-c", "-N", "input", "-f", "-i", "0.1"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=slave,
    )
    assert p1.stdin is not None and p1.stdout is not None
    p2 = subprocess.Popen(
        [RPV, "-c", "-N", "output", "-f", "-i", "0.1"],
        stdin=p1.stdout, stdout=subprocess.DEVNULL, stderr=slave,
    )
    p1.stdout.close()
    os.close(slave)

    def feed():
        try:
            assert p1.stdin is not None
            p1.stdin.write(payload)
            p1.stdin.close()
        except BrokenPipeError:
            pass

    threading.Thread(target=feed, daemon=True).start()

    captured = bytearray()
    next_row = 5  # first CPR answer; each query gets the next line down
    deadline = time.time() + 8
    while time.time() < deadline:
        r, _, _ = select.select([master], [], [], 0.2)
        if master in r:
            try:
                data = os.read(master, 65536)
            except OSError:
                break
            if not data:
                break
            captured.extend(data)
            # Emulate a terminal answering cursor-position queries.
            for _ in re.findall(rb"\x1b\[6n", data):
                reply = b"\x1b[%d;1R" % next_row
                next_row += 1
                try:
                    os.write(master, reply)
                except OSError:
                    pass
        if p1.poll() is not None and p2.poll() is not None:
            break

    for p in (p1, p2):
        if p.poll() is None:
            p.terminate()
    try:
        p1.wait(timeout=3)
        p2.wait(timeout=3)
    except subprocess.TimeoutExpired:
        for p in (p1, p2):
            if p.poll() is None:
                p.kill()
    os.close(master)

    text = captured.decode("latin-1")

    rows = re.findall(r"\x1b\[(\d+);1H", text)
    row_set = sorted(set(int(r) for r in rows))
    has_input = "input:" in text
    has_output = "output:" in text

    print("=== rpv -c PTY test ===")
    print(f"absolute-position escapes seen: {len(rows)}")
    print(f"distinct target rows: {row_set}")
    print(f"'input:' label present:  {has_input}")
    print(f"'output:' label present: {has_output}")

    ok = len(rows) > 0 and len(row_set) >= 2 and has_input and has_output
    print("RESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
