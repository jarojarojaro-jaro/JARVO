"""`jarvo skrypt <nazwa> [argumenty]`: każdy skrypt floty jednym poleceniem, z każdego katalogu.

Skrypty leżą w kodzie Jarva: `profiles/<agent>/scripts/`, `scripts/` skilli (agentów i wspólnych), `wiedza/`,
`infra/node/` i `scripts/`, a własnych agentów w nakładce (sciezki.nakladka). Uruchamiamy kopię zainstalowaną
w profilu (build dokłada obok niej pliki, np. kroje), a gdy jej nie ma, plik z kodu. Nazwa to nazwa pliku bez `.py`;
„-” i „_” znaczą to samo. JARVO_REPO=<kopia repo> bierze skrypty z tej kopii (praca nad kodem).

Programem jest Python venvu narzędzi (ten sam co @@PY@@ w skillach) ze środowiskiem Jarva; proces agenta zachowuje
swoje zmienne i profil. jarvo/skrypt_start.py zamienia w pomocy i komunikatach skryptu `<nazwa>.py` na
`jarvo skrypt <nazwa>`. Argumentów za nazwą nie czytamy: `--`, `--help` i opcje Jarva należą do skryptu.

WBUDOWANE działają w procesie polecenia: piaskownica, przyrost, wrzuc_do_kernel.
"""
from __future__ import annotations

import difflib
import importlib
import os
import re
import sys
from pathlib import Path
from typing import NamedTuple

from . import angielski, instalator, sciezki, srodowisko
from .sciezki import Uklad

START = Path(__file__).with_name("skrypt_start.py")
WBUDOWANE = ("piaskownica", "przyrost", "wrzuc_do_kernel")
MIEJSCA_AGENTOW = ("profiles/*/scripts/*.py", "profiles/*/skills/*/*/scripts/*.py")
MIEJSCA = (*MIEJSCA_AGENTOW, "shared/skills/*/scripts/*.py", "wiedza/*.py", "infra/node/*.py", "scripts/*.py")
_PROGRAM = re.compile(r"__main__|^sys\.exit\(", re.M)      # moduły pomocnicze (wideo_lib.py) nie mają wejścia


class Skrypt(NamedTuple):
    korzen: Path                    # kod Jarva albo nakładka
    wzgledna: Path

    @property
    def plik(self) -> Path:
        return self.korzen / self.wzgledna


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


def _ten_sam(a: Path, b: Path) -> bool:
    return os.path.normcase(os.path.realpath(a)) == os.path.normcase(os.path.realpath(b))


def kod(env: dict) -> Path:
    """Kod Jarva ze skryptami: JARVO_REPO albo ten, z którego działa polecenie."""
    repo = str(env.get("JARVO_REPO") or "").strip()
    return Path(repo) if repo and (Path(repo) / "jarvo" / "start.py").is_file() else instalator.APP


def spis(app: Path, nakladka: Path | None = None) -> dict[str, Skrypt]:
    """Programy z kodu `app` i nakładki właściciela po nazwie; przy tej samej wygrywa kod Jarva."""
    wynik: dict[str, Skrypt] = {}
    for korzen, miejsca in ((app, MIEJSCA), (nakladka, MIEJSCA_AGENTOW)):
        for wzor in miejsca if korzen is not None else ():
            for p in sorted(korzen.glob(wzor)):
                if not p.name.startswith("_") and p.stem not in wynik \
                        and _PROGRAM.search(p.read_text(encoding="utf-8", errors="replace")):
                    wynik[p.stem] = Skrypt(korzen, p.relative_to(korzen))
    return wynik


def _agent(u: Uklad, env: dict) -> str | None:
    """Profil procesu agenta (HERMES_HOME = `<dane>/profiles/<agent>`)."""
    dom = str(env.get("HERMES_HOME") or "").strip()
    return Path(dom).name if dom and _ten_sam(Path(dom).parent, u.dane / "profiles") else None


def _zainstalowany(u: Uklad, s: Skrypt, agent: str | None) -> tuple[Path, str | None]:
    """(plik, profil): kopia skryptu w profilu; wspólnego skilla najpierw u tego agenta, potem u Jarva i u innych."""
    czesci = s.wzgledna.parts
    if czesci[0] == "profiles":
        kopia = u.dane / s.wzgledna
        return kopia if kopia.is_file() else s.plik, czesci[1]
    profile = u.dane / "profiles"
    if czesci[0] == "shared" and profile.is_dir():
        inni = sorted(p.name for p in profile.iterdir() if p.is_dir() and not p.name.startswith("."))
        for profil in dict.fromkeys([*([agent] if agent else []), "jarvo", *inni]):
            for kopia in sorted((profile / profil / "skills").glob("*/" + "/".join(czesci[2:]))):
                return kopia, profil
    return s.plik, None


def srodowisko_skryptu(u: Uklad, env: dict, profil: str | None) -> dict[str, str]:
    """Środowisko Jarva dla skryptu. Proces agenta ma swoje wartości przed domyślnymi; w terminalu właściciela skrypt
    pracuje w profilu agenta, do którego należy, a klucze z powłoki właściciela (np. EXPO_TOKEN) przechodzą."""
    obce = {n.upper() for n in srodowisko.OBCE}
    swoje = {k: v for k, v in env.items() if k.upper() not in obce}
    jarva = srodowisko.srodowisko(u, env)
    if _agent(u, env):
        return {**jarva, **swoje, "PATH": jarva["PATH"], "HERMES_HOME": env["HERMES_HOME"]}
    dom = u.dane / "profiles" / profil if profil else u.dane
    return {**swoje, **jarva, "HERMES_HOME": str(dom if dom.is_dir() else u.dane)}


def _pomoc(nazwy: list[str]) -> str:
    return _w_jezyku("Użycie: jarvo skrypt <nazwa> [argumenty]\n\nPomoc skryptu: jarvo skrypt <nazwa> --help\n\nSkrypty:",
                     "Usage: jarvo skrypt <name> [arguments]\n\nHelp of a script: jarvo skrypt <name> --help\n\nScripts:"
                     ) + "".join(f"\n  {n}" for n in nazwy)


def _klucz(nazwa: str) -> str:
    return nazwa.casefold().removesuffix(".py").replace("-", "_")


def polecenie(u: Uklad, argv: list[str], ot) -> int:
    """`jarvo skrypt …`; kod wyjścia jest kodem skryptu, 2 = nie ma takiego skryptu."""
    app = kod(ot.env)
    skrypty = spis(app, sciezki.nakladka(u, ot.env))
    nazwy = sorted([*WBUDOWANE, *skrypty])
    if not argv or argv[0] in ("-h", "--help"):
        print(_pomoc(nazwy), file=sys.stdout if argv else sys.stderr)
        return 0 if argv else 2
    klucze = {_klucz(n): n for n in nazwy}
    nazwa = klucze.get(_klucz(argv[0]))
    if nazwa is None:
        podobne = [klucze[k] for k in difflib.get_close_matches(_klucz(argv[0]), klucze, n=3)]
        print(_w_jezyku(f"Nie ma skryptu {argv[0]!r}.", f"There is no script {argv[0]!r}.")
              + (_w_jezyku(" Podobne: ", " Similar: ") + ", ".join(podobne) + "." if podobne else "")
              + _w_jezyku(" Lista: jarvo skrypt --help", " List: jarvo skrypt --help"), file=sys.stderr)
        return 2
    if nazwa in WBUDOWANE:
        return importlib.import_module(f"{__package__}.{nazwa}").uruchom(argv[1:], u, ot)
    plik, profil, python, env = skrypty[nazwa].plik, None, sys.executable, dict(ot.env)
    if srodowisko.biezace(u).get("app"):
        if _ten_sam(app, instalator.katalog_aplikacji(u)):
            plik, profil = _zainstalowany(u, skrypty[nazwa], _agent(u, env))
        venv = srodowisko.narzedzia(u).get("venv-narzedzia")
        venv = venv.get("python") if isinstance(venv, dict) else None
        python = srodowisko.stala_sciezka(u, venv) if venv and Path(venv).is_file() else instalator.python_jarva(u)
        env = srodowisko_skryptu(u, env, profil)
    env["JARVO_SKRYPTY"] = ",".join(skrypty)
    from .cli import uruchom_na_pierwszym_planie
    return int((ot.na_pierwszym_planie or uruchom_na_pierwszym_planie)(
        [str(python), "-X", "utf8", str(START), nazwa, str(plik), *argv[1:]], env))
