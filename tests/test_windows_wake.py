"""The Windows app's wake word check (clients/windows-app/src/wake.py)."""

import importlib.util
import json
import subprocess
import sys
from pathlib import Path

import pytest

WAKE_PY = Path(__file__).resolve().parents[1] / "clients" / "windows-app" / "src" / "wake.py"


def load():
    spec = importlib.util.spec_from_file_location("freefall_windows_wake", WAKE_PY)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


wake = load()


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("Freefall, open Notepad.", (True, "open Notepad.")),
        ("hey free fall open the downloads folder", (True, "open the downloads folder")),
        ("OK so, Free-fall: mute the tab", (True, "mute the tab")),
        ("freefalls open paint", (True, "open paint")),
        ("Freefall.", (True, "")),
        ("  freefall   close   this  ", (True, "close this")),
        ("I like the freefall ride", (False, "")),
        ("so then he said freefall open it", (False, "")),
        ("freefallen leaves", (False, "")),
        ("", (False, "")),
    ],
)
def test_the_wake_word_starts_the_phrase(text, expected):
    assert wake.match(text) == expected


def test_after_freefall_alone_the_whole_phrase_is_the_request():
    assert wake.match("open Notepad", follow=True) == (True, "open Notepad")
    assert wake.match("freefall open Notepad", follow=True) == (True, "open Notepad")
    assert wake.match("", follow=True) == (True, "")


class FakeModel:
    def __init__(self, spec):
        self.spec = spec

    def transcribe(self, pcm, rate):
        assert rate == 24000
        return {b"\x01\x00": "freefall open Notepad", b"\x02\x00": "the freefall ride"}.get(pcm, "")


def test_the_helper_answers_one_line_per_phrase(monkeypatch, capsys):
    from freefall.audio import local_speech

    monkeypatch.setattr(local_speech, "problem", lambda spec: None)
    monkeypatch.setattr(local_speech, "Model", FakeModel)
    messages = b"".join(mode + len(pcm).to_bytes(4, "little") + pcm for mode, pcm in [
        (b"w", b"\x01\x00"),
        (b"w", b"\x02\x00"),
        (b"f", b"\x02\x00"),
    ])
    monkeypatch.setattr(sys, "argv", ["wake.py", "parakeet:v3"])
    monkeypatch.setattr(sys, "stdin", type("In", (), {"buffer": __import__("io").BytesIO(messages)})())
    assert wake.main() == 0
    lines = capsys.readouterr().out.splitlines()
    assert lines[0] == "ready"
    assert [json.loads(line) for line in lines[1:]] == [
        {"wake": True, "rest": "open Notepad"},
        {"wake": False, "rest": ""},
        {"wake": True, "rest": "the freefall ride"},
    ]


def test_a_missing_model_is_one_error_line(monkeypatch, capsys):
    from freefall.audio import local_speech

    monkeypatch.setattr(local_speech, "problem", lambda spec: "the model\nis not downloaded")
    monkeypatch.setattr(sys, "argv", ["wake.py", "parakeet:v3"])
    assert wake.main() == 1
    assert capsys.readouterr().out == "error the model is not downloaded\n"


def test_the_helper_runs_as_the_app_runs_it():
    # wake.rs passes the file as -c; it must stand alone under -I -B.
    code = WAKE_PY.read_text(encoding="utf-8")
    out = subprocess.run(
        [sys.executable, "-I", "-B", "-c", code, "parakeet:v3"],
        input=b"",
        capture_output=True,
        timeout=120,
    )
    first = out.stdout.decode().splitlines()[0]
    assert first == "ready" or first.startswith("error ")
