#!/usr/bin/env python3
"""iPhone bez Maca: testy i zrzuty aplikacji w symulatorze iOS na GitHub Actions (runner macos-26).

    ios_ci.py przygotuj <app>                                   # workflow .github/workflows/jarvo-ios.yml w repo aplikacji
    ios_ci.py wypchnij <app> --repo wlasciciel/nazwa             # kod na gałąź jarvo/ci repozytorium właściciela
    ios_ci.py uruchom <app> --repo wlasciciel/nazwa [--tryb expo-go|build] [--trasy / /wiecej] [--czekaj 45]
    ios_ci.py wynik <app> --repo wlasciciel/nazwa --run <id>     # pobranie artefaktu z zakończonego przebiegu

Wymaga `GITHUB_TOKEN` w .env profilu: token „fine-grained” właściciela tylko do repozytorium aplikacji, uprawnienia
Contents: read and write (gałąź jarvo/ci), Actions: read and write. Token idzie do gita przez zmienne środowiska
(GIT_CONFIG_*), nigdy w argumentach polecenia. Repo publiczne: minuty macOS za darmo; prywatne: płatne ponad limit.

Wynik: `<app>/out/jakosc/ios/` (zrzuty jasny / ciemny / duża czcionka, logi) i `wynik.json` w formacie warstw bramki.
Kod: 0 = OK, 1 = błędy w testach albo przebieg nieudany, 2 = złe wejście, 3 = brak tokenu.
"""

from __future__ import annotations

import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if (_tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'ios_ci.py')
        and (_tu.parents[3] / "jarvo" / "__init__.py").is_file()):
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

import typing as _typing  # noqa: E402

if _typing.TYPE_CHECKING:
    from pathlib import Path  # noqa: F401

from jarvo.jarvo_rdzen.profiles_ios_ci import (  # noqa: E402
    API,
    GALAZ,
    WORKFLOW,
    BrakTokenu,
    api,
    ocen_artefakt,
    token,
    wypchnij,
)
from jarvo.jarvo_rdzen.profiles_ios_ci import (  # noqa: E402
    czekaj as _czekaj,
    main as _main,
    przygotuj as _przygotuj,
    uruchom as _uruchom,
    wynik as _wynik,
)

SZABLON = _tu.parent.parent / "templates" / "ci" / WORKFLOW


def przygotuj(app: Path) -> Path:
    return _przygotuj(app, szablon=SZABLON)


def uruchom(repo: str, tryb: str, trasy: list[str]) -> int:
    return _uruchom(repo, tryb, trasy, api=api)


def czekaj(repo: str, run_id: int, minuty: int) -> dict:
    return _czekaj(repo, run_id, minuty, api=api)


def wynik(app: Path, repo: str, run_id: int, run: dict | None = None) -> dict:
    return _wynik(app, repo, run_id, run, api=api)


def main(argv: list[str] | None = None) -> int:
    return _main(argv, api=api, szablon=SZABLON)


if __name__ == "__main__":
    _sys.exit(main())
