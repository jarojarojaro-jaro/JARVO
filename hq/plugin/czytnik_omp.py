"""Oś rozmowy z pliku sesji omp (`*.jsonl`, wersja 3), tylko odczyt: re-eksport z modułu natywnego jarvo_rdzen.
Logika: rust/jarvo-rdzen/src/hq_czytnik_omp.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_czytnik_omp.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_czytnik_omp import (LINIA_MAKS, NARZEDZIA_KOMPUTERA, NARZEDZIE_PULPITU,  # noqa: E402,F401
                                              NARZEDZIE_TELEFONU, SCHEMAT_WYMAGANY, SZCZEGOLY_PAMIEC,
                                              WERSJE, WSTEP_DOPISKU, ZNACZNIK_LINKOW, ZNACZNIK_ODDAJ,
                                              ZNACZNIK_TAK, _DZIALANIE, _HEREDOC, _KLUCZ, _LINKI,
                                              _NAGLOWEK, _NAZWA_TELEFONU, _ODDAJ, _OPIS_ARGUMENTOW,
                                              _PAMIEC, _SZCZEGOLY, _czytaj, _liczba, _linia, _roznica_ms,
                                              _skrot, _tekst, _tekst_wyniku, _za_cudzyslowem, _z_panelu,
                                              argumenty_urzadzenia, bez_powtorki, bloki_obwiedni,
                                              nr_liscia, odpowiedzi, opis_kroku, os_sesji, szczegoly,
                                              tekst_oddania, teksty_oddania, zapomnij)
