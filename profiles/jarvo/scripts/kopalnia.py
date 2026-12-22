#!/usr/bin/env python3
"""Kopalnia pomysłów (decyzja właściciela 2026-11-14, wzór: skill idea-miner Garry'ego Tana): dane bez modelu (0 tokenów)
do porannego briefu, z których Jarvo wybiera jedną rzecz wartą zbudowania (skill `kopalnia-pomyslow`).

Źródła z ostatnich 48 h (brief idzie codziennie):
- wiadomości właściciela do Jarva (state.db profilu jarvo; bez tablicy, terminala i rutyn), skrócone, z zamaskowanymi
  długimi ciągami podobnymi do kluczy;
- notatki skarbca nowe albo zmienione (ścieżki; bez surowych źródeł, szkiców, lustra repo, stron skilli i briefów);
- własne skille floty (z `metadata.jarvo` we frontmatterze), żeby nie proponować drugi raz tego, co już jest;
- wcześniejsze pomysły z briefów (pozycje „🛠” z 30 dni) z odpowiedzią właściciela i tym, co zrobiono.

    python3 kopalnia.py            # JSON jak w danych briefu
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'kopalnia.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401
import briefy  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_kopalnia import (  # noqa: E402, F401
    DNI_POMYSLOW, DOPISEK_BRAMY, GODZIN, HASLO, KLUCZ, MAX_NOTATEK, MAX_OPISU_SKILLA, MAX_WIADOMOSCI,
    MAX_ZNAKOW_RAZEM, MAX_ZNAKOW_WIADOMOSCI, POMIJANE_W_SKARBCU, POMIJANE_ZRODLA, SYSTEMOWE, TECHNICZNE,
    ZNAK_POMYSLU, main, notatki_zmienione, pomysly_wczesniej, skille_floty, tresc_wlasciciela,
    wiadomosci_wlasciciela, zbierz,
)

if __name__ == "__main__":
    _sys.exit(main())
