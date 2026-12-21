"""`python -m jarvo <polecenie>`: to samo co polecenie `jarvo` (jarvo/cli.py), np. w katalogu repo bez instalacji.

Re-eksport z modułu natywnego jarvo_rdzen.__main__; logika: rust/jarvo-rdzen/src/__main__.rs, wiązanie z Pythonem:
rust/jarvo-py/src/__main__.rs, budowa modułu: rust/README.md.
"""
import os as _os
import sys

if __package__ in (None, ""):                         # `python jarvo/__main__.py`: pakiet jarvo z katalogu wyżej
    sys.path.insert(0, _os.path.dirname(_os.path.dirname(_os.path.abspath(__file__))))

from jarvo.jarvo_rdzen.__main__ import main  # noqa: E402

if __name__ == "__main__":
    from jarvo.jarvo_rdzen.__main__ import uruchom
    sys.exit(uruchom(sys.argv))
