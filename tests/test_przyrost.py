"""`jarvo skrypt przyrost` (jarvo/przyrost.py): dowód, że test nie zostawił śladu w danych. Kontrola ma oblać każdy
wariant, w którym coś zostało, także gdy źródła nie da się odczytać."""
from __future__ import annotations

import json
import os
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO))
from jarvo import cli, instalator, przyrost  # noqa: E402

BAZY = {
    "profiles/jarvo/state.db": "CREATE TABLE sessions (id TEXT, source TEXT, started_at REAL, message_count INTEGER);"
                               "INSERT INTO sessions VALUES ('stara', 'cli', 1, 2);",
    "kanban.db": "CREATE TABLE tasks (id TEXT, status TEXT, assignee TEXT, title TEXT);",
    "jarvo/state/rozmowy.db": "CREATE TABLE watki (id TEXT, tytul TEXT); CREATE TABLE wpisy (watek_id TEXT);"
                              "CREATE TABLE przebiegi (watek_id TEXT);"
                              "CREATE TABLE sesje (agent TEXT, sesja_id TEXT, watek_id TEXT);"}


@pytest.fixture
def dane(tmp_path, monkeypatch) -> Path:
    monkeypatch.setenv("JARVO_JEZYK", "pl")
    d = tmp_path / "root" / "dane"
    for rel, sql in BAZY.items():
        baza(d / rel, sql)
    for rel, tekst in (("knowledge/INDEX.md", "a"), ("knowledge/.git/HEAD", "x"), ("knowledge/skrzynka/stary.md", "s")):
        zapisz(d / "jarvo" / rel, tekst)
    return d


def baza(p: Path, sql: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(p)) as db, db:
        db.executescript(sql)


def zapisz(p: Path, tekst: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(tekst, encoding="utf-8")


def polecenie(dane: Path, *argv: str) -> int:
    return cli.main(["skrypt", "przyrost", *argv], otoczenie=instalator.Otoczenie(env={"JARVO_ROOT": str(dane.parent)}))


def test_kazdy_slad_testu_jest_na_liscie(dane, capsys, tmp_path):
    przed = tmp_path / "przed.json"
    assert polecenie(dane, "zapisz", str(przed)) == 0
    assert "s" not in json.loads(przed.read_text(encoding="utf-8"))["kategorie"]["szkice"]["skrzynka/stary.md"][1]
    if os.name != "nt":
        assert przed.stat().st_mode & 0o777 == 0o600
    capsys.readouterr()
    assert polecenie(dane, "porownaj", str(przed)) == 0
    assert capsys.readouterr().out.endswith("ZERO PRZYROSTU\n")

    baza(dane / "profiles/jarvo/state.db", "UPDATE sessions SET message_count = 4;"
                                           "INSERT INTO sessions VALUES ('nowa', 'tool', 2, 2);")
    baza(dane / "kanban.db", "INSERT INTO tasks VALUES ('t_1', 'ready', 'jarvo-web', 'Test');")
    baza(dane / "jarvo/state/rozmowy.db", "INSERT INTO watki VALUES ('w_1', 'T');"
                                          "INSERT INTO sesje VALUES ('jarvo', 's', NULL);")
    baza(dane / "jarvo/state/os-floty.db", "CREATE TABLE zadania (id TEXT, stan TEXT, tytul TEXT);"
                                           "INSERT INTO zadania VALUES ('z1', 'gotowe', 'Praca');")
    k = dane / "jarvo" / "knowledge"
    zapisz(k / ".git/HEAD", "y")
    zapisz(dane / "profiles/jarvo/memories/MEMORY.md", "fakt")
    zapisz(dane / "profiles/jarvo/cron/jobs.json", '{"jobs": [{"id": "r1", "name": "Brief"}]}')
    zapisz(k / "skrzynka/nowy.md", "s")
    (k / "skrzynka/stary.md").unlink()
    zapisz(k / "zrodla/rozmowy/w.md", "s")
    assert polecenie(dane, "porownaj", str(przed), "--json") == przyrost.PRZYROST
    r = json.loads(capsys.readouterr().out)
    kat = r["kategorie"]

    def klucze(nazwa, co="nowe"):
        return sorted(x[0] for x in kat[nazwa][co])
    assert klucze("sesje Hermesa") == ["jarvo/nowa"] and klucze("sesje Hermesa", "dopisane") == ["jarvo/stara"]
    assert kat["karty"]["nowe"] == [["t_1", "jarvo-web: Test"]] and kat["rutyny"]["nowe"] == [["jarvo/r1", "Brief"]]
    assert klucze("rozmowy panelu") == ["sesja jarvo s", "w_1"] and klucze("oś floty") == ["z1"]
    assert klucze("pamięć agentów") == ["jarvo/MEMORY.md"] and klucze("wyciągi") == ["zrodla/rozmowy/w.md"]
    assert klucze("szkice") == ["skrzynka/nowy.md"] and kat["szkice"]["usuniete"] == 1
    assert not kat["notatki"]["nowe"] + kat["notatki"]["dopisane"]           # git skarbca to nie notatka
    assert r["przybylo"] == 10
    po = tmp_path / "po.json"
    assert polecenie(dane, "zapisz", str(po)) == 0
    assert polecenie(dane, "porownaj", str(przed), str(po)) == przyrost.PRZYROST
    assert capsys.readouterr().out.endswith("PRZYBYŁO: 10\n")


def test_wokol_polecenia_kod_polecenia_ma_pierwszenstwo(dane, capfd):
    nota = str(dane / "jarvo" / "knowledge" / "nowa.md")
    pisz = "import sys; open(sys.argv[1], 'w').write('x'); sys.exit(int(sys.argv[2]))"
    assert polecenie(dane, "--", sys.executable, "-c", "pass", "--json") == 0
    assert polecenie(dane, "--", sys.executable, "-c", pisz, nota, "0") == przyrost.PRZYROST
    assert "+ nowa.md" in capfd.readouterr().out
    assert polecenie(dane, "--", sys.executable, "-c", pisz, nota + "2", "9") == 9
    assert polecenie(dane, "--", str(dane / "nie-ma")) == 2
    assert "nie uruchomiłem" in capfd.readouterr().err


def test_nieczytelne_zrodlo_nie_udaje_zera(dane, capsys, tmp_path):
    zapisz(dane / "state.db", "to nie jest baza, tylko tekst dłuższy niż nagłówek" * 40)
    assert polecenie(dane, "--", sys.executable, "-c", "pass") == 2
    assert "state.db" in capsys.readouterr().err
    (dane / "state.db").unlink()
    zapisz(dane / "profiles/jarvo/cron/jobs.json", "{")
    assert polecenie(dane, "--", sys.executable, "-c", "pass") == 2
    assert polecenie(dane, "--dane", str(tmp_path), "--", sys.executable, "-c", "pass") == 2
    assert "to nie są dane Jarva" in capsys.readouterr().err


@pytest.mark.posix_only
@pytest.mark.skipif(hasattr(os, "geteuid") and os.geteuid() == 0, reason="root czyta każdy plik")
def test_plik_bez_prawa_odczytu_to_blad(dane, capsys):
    p = dane / "jarvo" / "knowledge" / "INDEX.md"
    p.chmod(0)
    try:
        assert polecenie(dane, "--", sys.executable, "-c", "pass") == 2
    finally:
        p.chmod(0o600)
    assert "INDEX.md" in capsys.readouterr().err


def test_zle_argumenty_i_nie_migawka(dane, capsys, tmp_path):
    zapisz(tmp_path / "zle.json", '{"kategorie": {"karty": {"t": "x"}}}')
    for argv in (["porownaj", str(tmp_path / "zle.json")], ["porownaj", str(tmp_path / "brak.json")], ["--nie-ma"],
                 ["zapisz"], ["--dane"], []):
        assert polecenie(dane, *argv) == 2, argv
        assert capsys.readouterr().err
    assert polecenie(dane, "--help") == 0


def test_po_angielsku(dane, capsys, monkeypatch, tmp_path):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert polecenie(dane, "--", sys.executable, "-c", "pass") == 0
    wyj = capsys.readouterr().out
    assert wyj.endswith("NOTHING ADDED\n") and "Hermes sessions" in wyj and "notatki" not in wyj
