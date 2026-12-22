"""Porównanie skryptów Wideografa: oryginał (Python z archiwum) i `jarvo skrypt` w Ruście.

Uruchamia oba procesy na tych samych plikach i środowisku (zegar i sieć przez LD_PRELOAD), porównuje
kod wyjścia, stdout, stderr (po normalizacji ramek tracebacku) i pliki po biegu, mierzy czas i szczyt RSS.
"""
from __future__ import annotations

import os
import random
import re
import runpy
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

TUTAJ = Path(__file__).resolve().parent
BASE = runpy.run_path(str(TUTAJ.parent / "porownanie_skryptow" / "porownaj.py"))
POMIAR = BASE["POMIAR"]
uruchom = BASE["uruchom"]
znormalizuj_traceback = BASE["znormalizuj_traceback"]

# uuid.uuid4() w Pythonie czyta os.urandom(16); w Ruście losowy_hex czyta getrandom(32); ruchy.py bez --ziarno
# bierze 4 bajty z os.urandom(4)/getrandom(4). Obie strony dostają te same 32-bajtowe bloki z jednego pliku
# (losowanie.c dla Rusta, ta preambuła dla Pythona), żeby losowe id, elementy projektu i ziarno były porównywalne.
PROBA_LOSOWANIA = '''
import os, runpy, sys
sciezka = os.environ["PROBA_WIDEO_LOSOWANIE_PY"]
blok = open(sciezka, "rb").read()
pozycja = 0
systemowe = os.urandom
def probka(n):
    global pozycja
    if n in (4, 16) and pozycja + 32 <= len(blok):
        dane = blok[pozycja:pozycja + n]
        pozycja += 32
        return dane
    return systemowe(n)
os.urandom = probka
sys.argv.pop(0)
sys.path[0] = os.path.dirname(os.path.abspath(sys.argv[0]))
runpy.run_path(sys.argv[0], run_name="__main__")
'''


def znormalizuj(stderr: bytes) -> bytes:
    # Adresy w logach ffmpeg (`@ 0x55c2...`) zależą od ASLR — maskujemy, żeby porównanie było deterministyczne.
    out = re.sub(rb"(@ )0x[0-9a-fA-F]+", rb"\1<addr>", znormalizuj_traceback(stderr))
    # Chromium/Playwright pod LD_PRELOAD wypisuje czasem wewnętrzny komunikat futex (nie dotyczy skryptu).
    return re.sub(rb"(?m)^\[futex_waiter\.cc : \d+\] RAW: Futex operation failed with error -\d+\r?\n(?:\r?\n)?", b"", out)


def przypadki_wideo():
    generuj = runpy.run_path(str(TUTAJ / "przypadki.py"))["przypadki"]
    return generuj()


def nazwy_archiwum(oryginal: Path) -> dict[str, Path]:
    return {p.stem: p for p in sorted(oryginal.glob("profiles/jarvo-wideo/**/*.py"))}


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        print("Użycie: porownaj.py <oryginal> <jarvo> <biblioteki> [nazwy…]", file=sys.stderr)
        return 2
    oryginal = Path(argv[0]).resolve()
    jarvo = Path(argv[1]).resolve()
    biblioteki = argv[2]
    wybrane = set(argv[3:]) or set(os.environ.get("WIDEO_TYLKO", "").split())
    skrypty = nazwy_archiwum(oryginal)
    if not skrypty:
        raise SystemExit(f"brak skryptów w {oryginal}/profiles/jarvo-wideo")
    if wybrane:
        brak = wybrane - skrypty.keys()
        if brak:
            raise SystemExit(f"nie ma w archiwum: {sorted(brak)}")
        skrypty = {k: v for k, v in skrypty.items() if k in wybrane}
    with tempfile.TemporaryDirectory() as katalog:
        kat = Path(katalog) / "proba"
        env = dict(
            PATH=f"{kat / 'bin'}:/usr/bin:/bin",
            HOME=str(kat / "home"),
            TMPDIR=str(kat / "tmp"),
            JARVO_ROOT=str(kat / "root"),
            HERMES_HOME=str(kat / "dane"),
            JARVO_REPO=str(oryginal),
            JARVO_HERMES_PYTHON=sys.executable,
            LC_ALL="C.UTF-8",
            TZ="UTC",
            COLUMNS="80",
            PYTHONHASHSEED="0",
            PYTHONDONTWRITEBYTECODE="1",
        )
        if biblioteki:
            env["LD_PRELOAD"] = biblioteki
        # Wspólne narzędzia próby (playwright node, silnikjava, huashu, mg, lottie) i przeglądarka: oba procesy
        # widzą ten sam katalog JARVO_NARZEDZIA i ten sam CHROME_PATH.
        if os.environ.get("PROBA_WIDEO_NARZEDZIA"):
            env["JARVO_NARZEDZIA"] = os.environ["PROBA_WIDEO_NARZEDZIA"]
        if os.environ.get("PROBA_WIDEO_CHROME"):
            env["CHROME_PATH"] = os.environ["PROBA_WIDEO_CHROME"]
        losowanie = Path(katalog) / "losowanie.bin"
        losowanie.write_bytes(random.Random(20261222).randbytes(1 << 20))
        model_zrodlo = Path.cwd() / "yunet.onnx"
        if model_zrodlo.is_file():
            modele = Path(katalog) / "modele" / "yunet"
            modele.mkdir(parents=True, exist_ok=True)
            (modele / "face_detection_yunet_2023mar.onnx").write_bytes(model_zrodlo.read_bytes())
            env["JARVO_MODELS_DIR"] = str(Path(katalog) / "modele")
            os.environ["PROBA_WIDEO_MODEL"] = "1"
        env["PROBA_WIDEO_ZEGAR_MONO"] = "1"
        env["ORT_DISABLE_TELEMETRY"] = "1"
        # x264 w trybie ABR (montaz.py zmniejsz) z wątkami daje za każdym razem inne bajty — 1 wątek jak w stałej próbie.
        env["JARVO_WIDEO_WATKI"] = "1"
        # Dzieci Pythona (np. projekt.py wołany przez maskotka.py) też dostają wspólną próbkę losowości:
        # sitecustomize w PYTHONPATH podmienia ich os.urandom tak samo jak preambuła poniżej (Rust: LD_PRELOAD).
        pysite = Path(katalog) / "pysite"
        pysite.mkdir()
        (pysite / "sitecustomize.py").write_text(
            "import os\n"
            "sciezka = os.environ.get('PROBA_WIDEO_LOSOWANIE_PY')\n"
            "if sciezka:\n"
            "    blok = open(sciezka, 'rb').read()\n"
            "    pozycja = 0\n"
            "    systemowe = os.urandom\n"
            "    def probka(n):\n"
            "        global pozycja\n"
            "        if n in (4, 16) and pozycja + 32 <= len(blok):\n"
            "            dane = blok[pozycja:pozycja + n]\n"
            "            pozycja += 32\n"
            "            return dane\n"
            "        return systemowe(n)\n"
            "    os.urandom = probka\n",
            encoding="utf-8",
        )
        env_py = {**env, "PROBA_WIDEO_LOSOWANIE_PY": str(losowanie), "PYTHONPATH": str(pysite)}
        env_rs = {**env, "PROBA_WIDEO_LOSOWANIE": str(losowanie)}
        lista = subprocess.check_output([str(jarvo), "skrypt", "--help"], env=env, text=True)
        nazwy_jarvo = {s.strip() for s in lista.splitlines() if s.startswith("  ")}
        brak_jarvo = sorted(set(skrypty) - nazwy_jarvo)
        if brak_jarvo:
            print(f"BRAK W JARVO: {' '.join(brak_jarvo)}", flush=True)
        przypadki = []
        for nazwa in sorted(skrypty):
            if nazwa in brak_jarvo:
                continue
            przypadki.append((nazwa, ["--help"], {}, b""))
            zle = "ąęść'\"\\\u200b\U0001f642" * 2
            przypadki.append((nazwa, ["--nieznane=" + zle], {}, b""))
        for nazwa, args, pliki, stdin in przypadki_wideo():
            if nazwa in skrypty and nazwa not in brak_jarvo:
                przypadki.append((nazwa, args, pliki, stdin))
        licznik = Counter()
        bledy = Counter()
        wolniej = Counter()
        for nr, (nazwa, args, pliki, stdin) in enumerate(przypadki, 1):
            py_exe = sys.executable
            ep, er = dict(env_py), dict(env_rs)
            if os.environ.get("PROBA_WIDEO_PYTHON"):
                # ONNX Runtime widzą tylko procesy, które dostaną ścieżkę do Pythona z pakietem (twarze/klipy/montaz);
                # kolor.py w Pythonie nie ma reexecu, więc bez tego oba procesy są bez twarzy (ta sama uwaga).
                if nazwa in ("twarze", "klipy", "montaz"):
                    ep["JARVO_TOOLS_PYTHON"] = os.environ["PROBA_WIDEO_PYTHON"]
                    er["JARVO_TOOLS_PYTHON"] = os.environ["PROBA_WIDEO_PYTHON"]
                # Pythona 3.13 na flota-02 nie ma Pillow (krytyka.py w ciecie.py sprawdz, kadry.py, malarz.py,
                # dwa_ekrany.py, maskotka.py); pyort to 3.12 z PIL i numpy. Pomoc i błędy argparse bierzemy z
                # żywego 3.13 (jego argparse formatuje `-o, --wyjscie WYJSCIE` i wybory jak Rust), a pyort
                # tylko tam, gdzie skrypt naprawdę potrzebuje Pillow (maskotka --help na 3.12 różni się).
                pomoc = args[:1] == ["--help"] or (bool(args) and args[0].startswith("--nieznane="))
                if not pomoc and (
                    nazwa in ("ciecie", "kadry", "malarz", "dwa_ekrany", "maskotka")
                    or (nazwa == "krytyka" and args[:1] == ["ciecia"])
                ):
                    py_exe = os.environ["PROBA_WIDEO_PYTHON"]
            py = [py_exe, "-B", "-c", PROBA_LOSOWANIA, str(skrypty[nazwa])]
            rs = [str(jarvo), "skrypt", nazwa]
            a, przed, pamiec_a = uruchom(kat, py, args, pliki, stdin, ep)
            b, po, pamiec_b = uruchom(kat, rs, args, pliki, stdin, er)
            a["stderr"] = znormalizuj(a["stderr"])
            b["stderr"] = znormalizuj(b["stderr"])
            licznik[nazwa] += 1
            if po > przed:
                wolniej[nazwa] += 1
            print(
                f"POMIAR {nr} {nazwa} {przed} {pamiec_a} {po} {pamiec_b} {args!r}",
                flush=True,
            )
            if a != b:
                bledy[nazwa] += 1
                print(f"RÓŻNICA {nr} {nazwa}", *POMIAR["roznice"](a, b), sep="\n", flush=True)
        for n in sorted(skrypty):
            if n in brak_jarvo:
                continue
            print("WYNIK", n, licznik[n], bledy[n], wolniej[n])
        print("RAZEM", len(licznik), licznik.total(), bledy.total(), wolniej.total())
        return int(bool(bledy or wolniej or brak_jarvo))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
