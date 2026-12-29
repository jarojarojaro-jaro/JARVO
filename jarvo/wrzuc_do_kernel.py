"""`jarvo skrypt wrzuc_do_kernel`: wiadomość do skrzynki sesji omp (domyślnie Kernel) bez modelu i bez panelu.

Wpis sesji i zapis pliku są te same co w panelu (hq/plugin/omp_sesje.py: `wpisy` i `wyslij`), więc skrzynka bierze
wiadomość jak każdą inną, a odpowiedź idzie do rozmowy sesji. Id wymyśla wysyłający i ta sama wiadomość drugi raz nie
wchodzi: polecenie szuka jej w `nowe/`, `zrobione/`, `bledy/` i `wycofane/`.
"""
from __future__ import annotations

import argparse
import contextlib
import hashlib
import os
import re
import sys
import time
from pathlib import Path
from typing import Callable, Iterator

from . import angielski, przenosne

DOMYSLNA_NAZWA = "Kernel"
ID_RE = re.compile(r"[0-9A-Za-z_-]{1,64}")
DATA_RE = re.compile(r"\d{8}-\d{6}-")
OPIS = """Wiadomość do skrzynki sesji omp (domyślnie Kernel), bez modelu.

    jarvo skrypt wrzuc_do_kernel [--sesja <klucz>] <id>:<tekst> [<id>:<tekst> ...]

Sesje i ich skrzynki opisuje `<dane>/jarvo/konfig/sesje.json`. Bez `--sesja` wiadomość idzie do jedynej sesji o nazwie
„Kernel”. Id wymyśla wysyłający: 1 do 64 znaków z 0-9, A-Z, a-z, „_” i „-”. Ta sama wiadomość (id) drugi raz nie
wchodzi. Odpowiedź przychodzi do rozmowy sesji."""
OPIS_EN = """A message to the inbox of an omp session (Kernel by default), without a model.

    jarvo skrypt wrzuc_do_kernel [--sesja <key>] <id>:<text> [<id>:<text> ...]

Sessions and their inboxes are listed in `<data>/jarvo/konfig/sesje.json`. Without `--sesja` the message goes to the
only session named “Kernel”. The sender makes up the id: 1 to 64 characters from 0-9, A-Z, a-z, “_” and “-”. The same
message (id) does not go in twice. The answer arrives in the session's chat."""


class BladWiadomosci(Exception):
    pass


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


def _wiadomosc(argument: str) -> tuple[str, str]:
    ident, dwukropek, tekst = argument.partition(":")
    if not dwukropek or not ID_RE.fullmatch(ident) or not tekst.strip():
        raise BladWiadomosci(_w_jezyku(f"zły argument „{argument}”: oczekuję <id>:<tekst>",
                                       f"wrong argument “{argument}”: expected <id>:<text>"))
    return ident, tekst.strip()


def _wybierz(sesje: dict, klucz: str | None):
    if klucz is not None:
        w = sesje.get(klucz.strip().lower())
        if w is not None:
            return w
        raise BladWiadomosci(_w_jezyku(f"nie ma sesji „{klucz}” ze skrzynką", f"there is no session “{klucz}” with an inbox"))
    trafione = [w for w in sesje.values() if w.nazwa.casefold() == DOMYSLNA_NAZWA.casefold()]
    if len(trafione) != 1:
        raise BladWiadomosci(_w_jezyku(f"nie ma jednej sesji o nazwie „{DOMYSLNA_NAZWA}” ze skrzynką",
                                       f"there is no single session named “{DOMYSLNA_NAZWA}” with an inbox"))
    return trafione[0]


def _znak_id(ident: str) -> str:
    """Końcówka klucza wiadomości, stała dla id. Klucz panelu ma najwyżej 64 znaki, a na początku niesie czas, więc id
    (też do 64 znaków) wchodzi do niego skrótem; całe stoi w pliku jako `message_id`."""
    return "-r" + hashlib.sha256(ident.encode()).hexdigest()[:16]


def _ta_sama(plik: str, ident: str) -> bool:
    """Czy plik niesie wiadomość o tym id: z tego polecenia, z panelu (`panel-<id>`) albo z datą
    (`<RRRRMMDD-GGMMSS>-<id>`: tak piszą skrypty rutyn i pisał dawny wrzuc_do_kernel.py)."""
    if not plik.endswith(".json"):
        return False
    rdzen = plik[:-5]
    if rdzen.endswith(_znak_id(ident)):
        return True
    przed = rdzen[:-len(ident)] if rdzen.endswith(ident) else ""
    return przed == "panel-" or bool(DATA_RE.fullmatch(przed))


def _znane(skrzynka: Path) -> list[str]:
    nazwy: list[str] = []
    # kolejność jak droga wiadomości: przeniesiona w trakcie czytania znajdzie się w następnym katalogu
    for katalog in ("nowe", "zrobione", "bledy", "wycofane"):
        with contextlib.suppress(FileNotFoundError):
            nazwy += os.listdir(skrzynka / katalog)
    return nazwy


def _wrzuc(rdzen, w, argumenty: list[str]) -> Iterator[str]:
    wiadomosci = [_wiadomosc(a) for a in argumenty]
    if w.skrzynka is None or w.blad:
        raise BladWiadomosci(_w_jezyku(f"sesja „{w.klucz}” nie ma czynnej skrzynki: {w.blad}",
                                       f"the session “{w.klucz}” has no working inbox: {w.blad}"))
    # dwa wywołania naraz z tym samym id: drugie czeka i widzi plik pierwszego
    with przenosne.Zamek(w.skrzynka / "wrzuc.lock"):
        znane = _znane(w.skrzynka)
        # skrzynka bierze pliki po nazwie; czas na początku klucza (jak w panelu) daje kolejność argumentów
        teraz_ms = int(time.time() * 1000)
        for i, (ident, tekst) in enumerate(wiadomosci):
            if any(_ta_sama(p, ident) for p in znane):
                yield f"{w.nazwa} · {ident}: " + _w_jezyku("już jest", "already there")
                continue
            plik = Path(rdzen.wyslij(w, tekst, f"p_{teraz_ms + i:013x}{_znak_id(ident)}", zrodlo="reczne",
                                     message_id=ident)["plik"]).name
            znane.append(plik)
            yield f"{w.nazwa} · {ident}: " + _w_jezyku("zapisane", "saved") + f" {plik}"


# ---------------------------------------------------------------- katalog domowy

def _dom_konta() -> Path | None:
    try:
        import pwd
        return Path(pwd.getpwuid(os.getuid()).pw_dir)
    except (ImportError, KeyError):
        return None


def dom_skrzynek(dane: Path, dom_procesu: Path, dom_konta: Callable[[], Path | None] = _dom_konta) -> Path:
    """Katalog domowy, względem którego stoją skrzynki: ten sam co u panelu i wykonawcy sesji, czyli dom procesu.
    Proces agenta ma jako dom katalog swojego profilu w danych Jarva: wtedy liczy się dom konta, a bez niego polecenie
    odmawia, żeby wiadomość nie trafiła do skrzynki w profilu, której nikt nie czyta."""
    if not dom_procesu.resolve().is_relative_to(Path(dane).resolve()):
        return dom_procesu
    dom = dom_konta()
    if dom is None:
        raise BladWiadomosci(_w_jezyku(
            "proces agenta ma katalog domowy w swoim profilu, a katalogu domowego konta nie da się ustalić: "
            "skrzynki sesji leżą poza profilem",
            "the agent's process has its home folder inside its profile and the account's home folder is unknown: "
            "session inboxes live outside the profile"))
    return dom


@contextlib.contextmanager
def _dom(dom: Path) -> Iterator[None]:
    """`~` w sesje.json rozwija omp_sesje przez zmienną domu procesu: na ten czas wskazuje `dom`."""
    nazwa = "USERPROFILE" if przenosne.WINDOWS else "HOME"
    stary = os.environ.get(nazwa)
    os.environ[nazwa] = str(dom)
    try:
        yield
    finally:
        if stary is None:
            del os.environ[nazwa]
        else:
            os.environ[nazwa] = stary


# ---------------------------------------------------------------- polecenie

def _parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="jarvo skrypt wrzuc_do_kernel", description=_w_jezyku(OPIS, OPIS_EN),
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--sesja", metavar=_w_jezyku("KLUCZ", "KEY"),
                    help=_w_jezyku(f"klucz sesji z sesje.json (domyślnie sesja o nazwie „{DOMYSLNA_NAZWA}”)",
                                   f"session key from sesje.json (default: the session named “{DOMYSLNA_NAZWA}”)"))
    ap.add_argument("wiadomosci", nargs="+", metavar=_w_jezyku("ID:TEKST", "ID:TEXT"))
    return ap


def uruchom(argv: list[str], u, _ot) -> int:
    from .cli import _po_polsku
    from .sesje_omp import rdzen
    with contextlib.nullcontext() if angielski.jezyk() == "en" else _po_polsku():
        a = _parser().parse_args(argv)
    sesje: dict = {}
    try:
        dom = dom_skrzynek(u.dane, Path.home())
        with _dom(dom):
            sesje = rdzen.wpisy(u.dane, dom)
        for wiersz in _wrzuc(rdzen, _wybierz(sesje, a.sesja), a.wiadomosci):
            print(wiersz, flush=True)
        return 0
    except (BladWiadomosci, OSError, ValueError) as e:
        klucze = ", ".join(k for k, w in sesje.items() if w.skrzynka is not None and not w.blad)
        plik = u.jarvo_dane / "konfig" / rdzen.PLIK_KONFIGURACJI
        print(_w_jezyku(f"błąd: {e} (sesje ze skrzynką w {plik}: {klucze or 'brak'})",
                        f"error: {e} (sessions with an inbox in {plik}: {klucze or 'none'})"), file=sys.stderr)
        return 1
