"""Magazyn rozmów aplikacji Jarvo: re-eksport z modułu natywnego jarvo_rdzen.hq_rozmowy.

Logika: rust/jarvo-logika-panelu/src/hq_rozmowy.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_rozmowy.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_rozmowy import (BOOL_POLA, JSON_POLA, KOPIE_MIGRACJI, KOSZ_DNI,  # noqa: F401
                                          MIGRACJA_1, MIGRACJA_2, MIGRACJA_3, MIGRACJE, OSTATNI_MAX,
                                          PAYLOAD_DNI, PODGLAD_MAX, POLA_PRZEBIEGU, POLA_WATKU_ZMIANA,
                                          PROFIL_RE, PULA_ODCZYTU, SQL_AKTYWNE, STANY_AKTYWNE,
                                          STANY_KONCOWE, STANY_W_LIMICIE, TYTUL_AUTO, TYTUL_MAX, Rozmowy,
                                          agenci_z_fleet_json, kursor_tekst, migruj_hq_sessions, nowe_id,
                                          podglad_z, powiaz_wtyczke, tytul_z_tresci, zloz)
powiaz_wtyczke(globals())
