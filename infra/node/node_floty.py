"""Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → `<program>/node-floty/<skrót locka>`.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/infra_node_floty.rs, wiązanie z Pythonem:
rust/jarvo-py/src/infra_node_floty.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-3:] == ('infra', 'node', 'node_floty.py') and (_tu.parents[2] / "jarvo").is_dir():
    _app = str(_tu.parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.infra_node_floty import (ALIAS, BEZ_OKNA, CACHE_NPM, CMD_GLOBALNY, GLOBALNE, PLIKI,  # noqa: E402
                                                PREFIX, PROBY_NPM, PRZERWA_NPM_S, SIEC_NPM, SPRAWDZ, ZNACZNIK,
                                                WINDOWS, BladNodeFloty, alias_biezacy, env_npm, gotowy,
                                                katalog_wersji, prefix_npm, wpis)
from jarvo.jarvo_rdzen.infra_node_floty import instancja as _instancja  # noqa: E402

TU = _Path(_os.path.abspath(__file__)).parent


def _przerwa_npm():
    return PRZERWA_NPM_S


_i = _instancja(TU, _przerwa_npm)
suma_locka = _i.suma_locka
zainstaluj = _i.zainstaluj
main = _i.main
del _i

if __name__ == "__main__":
    _sys.exit(main())
