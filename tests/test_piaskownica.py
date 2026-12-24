"""`jarvo skrypt piaskownica` naprawdę uruchomiona (bubblewrap) na atrapie instalacji: żywe dane nietknięte, kopia znika."""
import functools
import http.server
import os
import shutil
import signal
import subprocess
import threading
import time
from pathlib import Path

import pytest

from skrypty_cli import BIN

pytestmark = [pytest.mark.linux_only, pytest.mark.skipif(
    not shutil.which("bwrap") or subprocess.run(["bwrap", "--ro-bind", "/", "/", "--unshare-pid", "--unshare-net", "--proc", "/proc", "true"], capture_output=True).returncode != 0,
    reason="bez bubblewrap albo przestrzeni nazw użytkownika")]


def _kopie():
    return {p.name for p in Path("/var/tmp").glob("jarvo-piaskownica-*")}


@pytest.fixture
def instalacja(tmp_path):
    root = tmp_path / "jarvo"
    skarbiec = root / "dane" / "jarvo" / "knowledge"
    for k in (skarbiec, root / "dane" / "jarvo" / "state", root / "dane" / "profiles" / "jarvo" / "cron", root / "stan"):
        k.mkdir(parents=True)
    (skarbiec / "notatka.md").write_text("# Żywa notatka\n", encoding="utf-8")
    (root / "dane" / ".env").write_text("KLUCZ=tajne-7731\n", encoding="utf-8")
    (root / "dane" / "profiles" / "jarvo" / "cron" / "jobs.json").write_text('{"jobs": [{"id": "r1", "name": "Brief"}]}', encoding="utf-8")
    return root


def _polecenie(root, *argv):
    env = {**os.environ, "JARVO_ROOT": str(root), "HERMES_KANBAN_TASK": "t_1"}
    return [str(BIN), "skrypt", "piaskownica", *argv], env


def _stan(root):
    return {str(p.relative_to(root)): p.read_bytes() for p in root.rglob("*") if p.is_file()}


def test_polecenie_widzi_kopie_a_zywe_dane_i_dysk_zostaja(instalacja, tmp_path):
    przed, kopie = _stan(instalacja), _kopie()
    wyniki = tmp_path / "wyniki"
    wyniki.mkdir()
    dane = instalacja / "dane"
    skrypt = f"""
        cat {dane}/jarvo/knowledge/notatka.md {dane}/.env
        echo zmiana > {dane}/jarvo/knowledge/notatka.md; echo nowa > {dane}/jarvo/knowledge/nowa.md
        echo x > {dane}/.env || echo "klucz tylko do odczytu"
        ls {dane}/profiles/jarvo/cron | wc -l; echo "karta=${{HERMES_KANBAN_TASK:-brak}}"
        touch "$HOME/ślad-piaskownicy" || echo "dysk tylko do odczytu"
        curl -sS -m 5 https://api.telegram.org || echo "bez telegrama"
        echo wynik > {wyniki}/w.txt; exit 7"""
    polecenie, env = _polecenie(instalacja, "--kontrola", "--zapis", str(wyniki), "--", "bash", "-c", skrypt)
    r = subprocess.run(polecenie, env=env, capture_output=True, text=True, timeout=120)
    assert r.returncode == 7, r.stderr
    for napis in ("# Żywa notatka", "KLUCZ=tajne-7731", "klucz tylko do odczytu", "karta=brak", "dysk tylko do odczytu", "bez telegrama",
                  "+ nowa.md", "~ notatka.md", "PRZYBYŁO: 2"):
        assert napis in r.stdout, (napis, r.stdout, r.stderr)
    assert "\n0\n" in r.stdout                          # rutyny żywego Jarva nie ruszą w kopii
    assert (wyniki / "w.txt").read_text() == "wynik\n"
    assert _stan(instalacja) == przed and _kopie() == kopie


@pytest.mark.parametrize("sygnal", ["SIGINT", "SIGTERM", "SIGKILL"])
def test_przerwana_nie_zostawia_kopii_ani_procesow(instalacja, tmp_path, sygnal):
    kopie, znak = _kopie(), tmp_path / "znak"
    znak.mkdir()
    polecenie, env = _polecenie(instalacja, "--zapis", str(znak), "--", "bash", "-c", f"touch {znak}/start; sleep 7731")
    p = subprocess.Popen(polecenie, env=env, stderr=subprocess.DEVNULL, start_new_session=True)
    for _ in range(300):
        if (znak / "start").exists():
            break
        time.sleep(0.1)
    assert len(_kopie() - kopie) == 1
    p.send_signal(getattr(signal, sygnal))
    p.wait(timeout=30)
    if sygnal == "SIGKILL":                        # sprząta następne uruchomienie
        polecenie, env = _polecenie(instalacja, "--", "true")
        assert subprocess.run(polecenie, env=env, capture_output=True, timeout=60).returncode == 0
    for _ in range(50):
        if subprocess.run(["pgrep", "-f", "^sleep 7731"], capture_output=True).returncode:
            break
        time.sleep(0.1)
    else:
        pytest.fail("proces piaskownicy przeżył przerwanie")
    assert _kopie() == kopie


def test_port_z_tego_komputera_jest_w_piaskownicy_a_inne_nie(instalacja, tmp_path):
    (tmp_path / "w.txt").write_text("most", encoding="utf-8")
    serwery = [http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(tmp_path))) for _ in range(2)]
    for s in serwery:
        threading.Thread(target=s.serve_forever, daemon=True).start()
    otwarty, zamkniety = (s.server_address[1] for s in serwery)
    polecenie, env = _polecenie(instalacja, "--port", str(otwarty), "--", "bash", "-c",
                                f"curl -sf -m 5 http://127.0.0.1:{otwarty}/w.txt; echo; curl -sf -m 5 http://127.0.0.1:{zamkniety}/w.txt || echo zamkniety")
    r = subprocess.run(polecenie, env=env, capture_output=True, text=True, timeout=120)
    for s in serwery:
        s.shutdown()
    assert r.stdout.split() == ["most", "zamkniety"], r.stderr
