"""Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → `<program>/node-floty/<skrót locka>`.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/infra_node_floty.rs, wiązanie z Pythonem:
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
from jarvo.jarvo_rdzen.infra_node_floty import main as _main_natywny
from jarvo.jarvo_rdzen.infra_node_floty import suma_locka as _suma_locka_natywna
from jarvo.jarvo_rdzen.infra_node_floty import zainstaluj as _zainstaluj_natywny

TU = _tu.parent


def suma_locka(katalog: "Path" = TU) -> "str":
    """sha256 package-lock.json z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę)."""
    return _suma_locka_natywna(katalog)


def zainstaluj(program: "Path", npm: "Path | str", *, cache: "Path", stan: "Path | None" = None,
               bin_ffmpeg: "Iterable[Path]" = (), log: "Callable[[str], None]" = print) -> "tuple[dict, bool]":
    """npm ci z locka tej wersji do `<program>/node-floty/<skrót>`; (wpis narzedzia.json, czy coś zainstalowano).
    `cache` = `<root>/cache` (paczki npm w `npm-floty/`, klatki HyperFrames w `hyperframes/`, jego pamięć podręczna
    w `hyperframes-cache/`), `stan` = katalog stanu instalacji (ustawienia HyperFrames w `hyperframes/`)."""
    return _zainstaluj_natywny(program, npm, cache=cache, stan=stan, bin_ffmpeg=bin_ffmpeg, log=log,
                               tu=TU, przerwa_npm_s=PRZERWA_NPM_S)


def main(argv: "list[str] | None" = None) -> "int":
    return _main_natywny(argv, tu=TU, przerwa_npm_s=PRZERWA_NPM_S)


if __name__ == "__main__":
    _sys.exit(main())
