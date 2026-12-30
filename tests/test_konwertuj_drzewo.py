"""Konwerter i OCR kończą się w swoim limicie razem ze wszystkim, co uruchomiły, a przerwane niczego nie zostawiają.

Programy są tu prawdziwymi procesami: skrypt powłoki uruchamia dziecko, które ignoruje SIGTERM i trzyma wyjście, tak jak
`soffice` (skrypt) uruchamia `soffice.bin`.
"""
from __future__ import annotations

import contextlib
from concurrent.futures import ThreadPoolExecutor
import http.client
import os
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
SKILLE = REPO / "shared" / "skills"
K = load_script("shared/skills/konwersja-plikow/scripts/konwertuj.py")
O = load_script("shared/skills/odczyt-ekranu/scripts/ocr.py")

ZAWIESZONY = """#!/bin/sh
sh -c 'trap "" TERM HUP; echo $$ > "{pid}"; while :; do sleep 1; done' &
wait
"""


def _program(p: Path, tresc: str) -> Path:
    p.write_text(tresc, encoding="utf-8")
    p.chmod(0o755)
    return p


def _pid(plik: Path) -> int:
    for _ in range(200):
        if plik.is_file() and (t := plik.read_text().strip()):
            return int(t)
        time.sleep(0.05)
    raise AssertionError("program się nie uruchomił")


def _zyje(pid: int) -> bool:
    for _ in range(40):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        stat = Path(f"/proc/{pid}/stat")
        if stat.is_file() and stat.read_text().rpartition(")")[2].split()[0] == "Z":
            return False                # zabity, czeka już tylko na odebranie przez init
        time.sleep(0.05)
    return True


def test_wspolny_modul_jest_ten_sam_w_obu_skillach():
    pliki = [SKILLE / s / "scripts" / "_skrypt.py" for s in ("konwersja-plikow", "odczyt-ekranu")]
    assert pliki[0].read_bytes() == pliki[1].read_bytes()


@pytest.mark.posix_only
def test_limit_czasu_konczy_libreoffice_z_wnukiem(tmp_path):
    prog = _program(tmp_path / "soffice", ZAWIESZONY.format(pid=tmp_path / "pid"))
    start = time.monotonic()
    with pytest.raises(K.Blad, match=r"LibreOffice: przekroczony czas"):
        K._run([str(prog)], "LibreOffice", 1)
    assert time.monotonic() - start < 6                                    # nie czeka na wyjście, które trzyma wnuk
    assert not _zyje(_pid(tmp_path / "pid"))


@pytest.mark.posix_only
def test_limit_czasu_konczy_tesseract_z_wnukiem(tmp_path, monkeypatch):
    _program(tmp_path / "tesseract", ZAWIESZONY.format(pid=tmp_path / "pid"))
    monkeypatch.setenv("PATH", f"{tmp_path}{os.pathsep}{os.environ['PATH']}")
    with pytest.raises(O.Blad, match=r"tesseract: przekroczony czas \(1 s\)"):
        O._proc(["tesseract", "stdin", "stdout"], timeout=1, input=b"x" * 200_000)       # wejścia też nikt nie czyta
    assert not _zyje(_pid(tmp_path / "pid"))


@pytest.mark.posix_only
def test_limit_konczy_potomka_gdy_program_juz_sie_skonczyl(tmp_path, monkeypatch):
    """Program oddał pracę potomkowi i wyszedł, a potomek trzyma jego wyjście. Działa też bez programu `ps`."""
    prog = _program(tmp_path / "soffice", ZAWIESZONY.format(pid=tmp_path / "pid").replace("\nwait\n", "\n"))
    pid_plik = tmp_path / "pid"
    monkeypatch.setenv("PATH", str(tmp_path / "bin"))
    (tmp_path / "bin").mkdir()
    for nazwa in ("sh", "sleep"):
        (tmp_path / "bin" / nazwa).symlink_to(shutil.which(nazwa, path=os.defpath))
    with pytest.raises(K.Blad, match="przekroczony czas"):
        K._run([str(prog)], "LibreOffice", 1)
    assert not _zyje(_pid(pid_plik))


@pytest.mark.posix_only
def test_przerwana_zamiana_nie_zostawia_niczego_i_udaje_sie_za_drugim_razem(tmp_path):
    robocze = tmp_path / "tmp"
    robocze.mkdir()
    dok = tmp_path / "Zażółć umowa.xlsx"
    dok.write_bytes(b"PK")
    soffice = _program(tmp_path / "soffice", ZAWIESZONY.format(pid=tmp_path / "pid"))
    env = {**os.environ, "JARVO_SOFFICE": str(soffice), "TMPDIR": str(robocze)}
    cmd = [sys.executable, "-I", str(SKILLE / "konwersja-plikow/scripts/konwertuj.py"), str(dok), "--na", "ods"]
    # bez Pillow skrypt przeszedłby do Pythona Hermesa: tu ma zostać ten proces
    env.pop("HERMES_SRC", None), env.pop("JARVO_HERMES_BIN", None)
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    pid = _pid(tmp_path / "pid")
    p.send_signal(signal.SIGTERM)
    assert p.wait(10) == 128 + signal.SIGTERM
    p.communicate()
    assert not _zyje(pid) and not list(robocze.iterdir())
    assert not (tmp_path / "Zażółć umowa.ods").exists() and dok.read_bytes() == b"PK"

    _program(soffice, '#!/bin/sh\nwhile [ "$1" != "--outdir" ]; do shift; done\nprintf gotowe > "$2/$(basename "$3" .xlsx).ods"\n')
    r = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    assert (tmp_path / "Zażółć umowa.ods").read_text() == "gotowe" and not list(robocze.iterdir())


# --------------------------------------------------------------------------- lokalny serwer dla przeglądarki

def _serwery(katalog: Path):
    handler = type("H", (K._Zasoby,), {"strona": katalog / "strona.html", "korzenie": (katalog.resolve(),)})
    sys.path.insert(0, str(REPO / "profiles/jarvo-wideo/scripts"))
    html_wideo = load_script("profiles/jarvo-wideo/scripts/html_wideo.py")
    srv = K._Serwer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return [srv, html_wideo.serve(katalog)]


def test_lokalny_serwer_oddaje_calosc_powolnemu_i_wielu_naraz(tmp_path):
    """Przeglądarka, która odbiera powoli, dostaje cały plik, a czterdzieści połączeń otwartych w jednej chwili nie
    odbija się od serwera (kolejka domyślna ma pięć miejsc)."""
    dane = os.urandom(1_000_000) * 20
    (tmp_path / "film.bin").write_bytes(dane)
    (tmp_path / "strona.html").write_text("<p>Zażółć</p>", encoding="utf-8")
    for srv in _serwery(tmp_path):
        port = srv.server_address[1]
        try:
            s = socket.create_connection(("127.0.0.1", port), timeout=20)
            s.sendall(b"GET /film.bin HTTP/1.0\r\n\r\n")
            time.sleep(0.5)                         # bufor gniazda dawno pełny, serwer musi zaczekać
            odebrane = b"".join(iter(lambda: s.recv(65536), b""))
            s.close()
            naglowki, _, tresc = odebrane.partition(b"\r\n\r\n")
            assert tresc == dane and b"Content-Length: 20000000" in naglowki

            start = threading.Barrier(40, timeout=20)

            def pobierz(_):
                with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=20)) as p:
                    start.wait()
                    p.request("GET", "/strona.html")
                    return p.getresponse().read()

            with ThreadPoolExecutor(max_workers=40) as pula:
                assert list(pula.map(pobierz, range(40))) == ["<p>Zażółć</p>".encode()] * 40
        finally:
            srv.shutdown()
            srv.server_close()
