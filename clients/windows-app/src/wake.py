"""Freefall for Windows: the wake word check.

wake.rs runs this with the brain's Python (`python -I -B -c <this file>
<speech model>`) while Settings > Voice > Listen for "freefall" is on. It
loads the speech model on this PC once, then answers one request at a time:

  in:  one byte (b"w": does this phrase start with "freefall"? b"f": the
       phrase after a "freefall" said alone, all of it is the request), a
       4-byte little-endian length, that many bytes of 24 kHz mono PCM16
  out: one JSON line, {"wake": true or false, "rest": "what came after"}

The first line out is "ready" once the model is loaded, or "error <why>".
Nothing is sent anywhere and nothing is kept: a phrase that does not start
with the wake word is dropped here, and its words never leave this process.
"""

import json
import re
import sys

RATE = 24000
# The wake word at the start of a phrase, after at most two short fillers
# ("hey freefall", "ok so freefall"). Not anywhere in a sentence: a video or
# a friend saying "the freefall ride" is not a request.
WAKE = re.compile(
    r"^\W*(?:(?:hey|hi|hello|ok|okay|yo|oi|um|uh|so)\W+){0,2}free[\s-]?falls?\b[\W_]*(.*)$",
    re.IGNORECASE | re.DOTALL,
)


def match(text: str, follow: bool = False) -> tuple[bool, str]:
    """(woken, the request after the wake word). After a "freefall" said
    alone (`follow`), the whole phrase is the request, without the wake word
    if it is said again."""
    text = " ".join(text.split())
    m = WAKE.match(text)
    if m:
        return True, m.group(1).strip()
    return (True, text) if follow else (False, "")


def main() -> int:
    from freefall.audio import local_speech

    spec = sys.argv[1] if len(sys.argv) > 1 else local_speech.DEFAULT
    why = local_speech.problem(spec)
    if why:
        print("error " + " ".join(why.split()), flush=True)
        return 1
    try:
        model = local_speech.Model(spec)
    except Exception as exc:
        print(f"error the speech model did not load ({type(exc).__name__})", flush=True)
        return 1
    print("ready", flush=True)
    stdin = sys.stdin.buffer
    while True:
        head = stdin.read(5)
        if len(head) < 5:
            return 0
        mode, size = head[:1], int.from_bytes(head[1:], "little")
        pcm = stdin.read(size)
        if len(pcm) < size:
            return 0
        try:
            text = model.transcribe(pcm, RATE)
        except Exception:
            text = ""
        woken, rest = match(text, follow=mode == b"f")
        print(json.dumps({"wake": woken, "rest": rest}), flush=True)


if __name__ == "__main__":
    sys.exit(main())
