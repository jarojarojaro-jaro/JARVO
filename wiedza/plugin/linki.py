"""Ścieżki środowiska Hermesa dla narzędzia pobierz_link."""
import sys
from pathlib import Path

from jarvo.wtyczki import wiedza

_HERE = Path(__file__).resolve().parent
globals().update(wiedza({}, 'linki.stale'))


def skrypt(hermes_home):
    p = wiedza({}, 'linki.skrypt', hermes_home=hermes_home, here=_HERE)
    return Path(p) if p else None


def python_narzedzi():
    return wiedza({}, 'linki.python_narzedzi', wyjscie=sys.executable)


def znane(urle, hermes_home):
    return wiedza({}, 'linki.znane', urle=urle, hermes_home=hermes_home)


def obsluz(args, hermes_home=None, **_):
    return wiedza({}, 'linki.obsluz', args=args, hermes_home=hermes_home, here=_HERE, wyjscie=sys.executable)
