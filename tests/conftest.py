"""The tests that import the gateway in this process get it as it is for one game (DIVE_GAME), the
way evaluation runs and a game's own registration have it; the gateway for every game at once is
tested where it is asked for (tests/test_feedback.py)."""

import os
import sys

import pytest

os.environ.setdefault("DIVE_GAME", "tilerun")
# (the tests were written against the engine's Korean words, whatever the shell says; the English ones have tests of their own)
os.environ["DIVE_LANG"] = "ko"


def _engine() -> dict:
    return {n: m for n, m in list(sys.modules.items()) if n.partition(".")[0] in ("dive", "games") and hasattr(m, "__spec__")}


@pytest.fixture(autouse=True)
def the_engine_as_it_was_read():
    """The gateway reads the engine's modules anew when the code is not the one it began with: a test may change a
    file, or go over to the other rules. The tests after it hold names of the first reading (`from dive import
    CommandError` at their top), so what was read anew is put back here, the gateway's game with it. (Without that
    they failed after some files and passed after others.)"""
    was = {n: (m, dict(vars(m))) for n, m in _engine().items()}
    gateway = sys.modules.get("dive.gateway.server")
    kept = [(d, dict(d)) for d in (gateway._state, gateway._others)] if gateway else []
    yield
    anew = [(m, names) for m, names in was.values() if m.__spec__ is not names["__spec__"]]
    if not anew:
        return
    for n in _engine().keys() - was.keys():     # (first read in this test: its names may be of the second reading)
        over, _, own = n.rpartition(".")
        del sys.modules[n]
        if over in sys.modules:
            vars(sys.modules[over]).pop(own, None)
    for d, names in [(vars(m), names) for m, names in anew] + kept:
        d.update(names)
        for n in d.keys() - names.keys():
            del d[n]
    if gateway:
        gateway._unsaid[0] = None   # (that it was read anew is no news any more)
