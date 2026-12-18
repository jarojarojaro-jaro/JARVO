"""Odbiór kopii VPS na syntetycznych bazach, bez połączenia z magazynem."""
import json
import shutil
import sqlite3
from contextlib import closing

import pytest

import kopia_sqlite as kopia


@pytest.fixture
def odtworzona(tmp_path):
    dane = tmp_path / "dane"
    rozmowy = dane / kopia.ROZMOWY
    rozmowy.parent.mkdir(parents=True)
    with closing(sqlite3.connect(rozmowy)) as c:
        c.executescript("CREATE TABLE watki(id); CREATE TABLE wpisy(watek_id);")
    with closing(sqlite3.connect(dane / "firma i sklep.db")) as db:
        db.executescript("PRAGMA journal_mode=WAL; CREATE TABLE misje(id); INSERT INTO misje VALUES (17);")
        kopia.przygotuj(dane, tmp_path / "etap")
    return shutil.copytree(tmp_path / "etap", tmp_path / "odtworzona")


def test_odtworzenie_obejmuje_wal_i_spacje(odtworzona):
    assert kopia.sprawdz(odtworzona) == 2
    with closing(sqlite3.connect(odtworzona / "sqlite/firma i sklep.db")) as db:
        assert db.execute("SELECT id FROM misje").fetchall() == [(17,)]


@pytest.mark.parametrize("blad", ["brak", "pusto", "podmiana", "spis", "brak_spisu", "schemat", "uszkodzona"])
def test_niepelna_kopia_nie_daje_sukcesu(odtworzona, blad):
    p = odtworzona / "sqlite" / kopia.ROZMOWY
    spis = odtworzona / "bazy.json"
    if blad == "brak":
        p.rename(p.with_suffix(".brak"))
    elif blad == "pusto":
        p.write_bytes(b"")
    elif blad == "spis":
        spis.write_text("{}")
    elif blad == "brak_spisu":
        spis.rename(spis.with_suffix(".brak"))
    else:
        shutil.copyfile(odtworzona / "sqlite/firma i sklep.db", p)
        if blad == "uszkodzona":
            p.write_bytes(b"not a database")
        if blad != "podmiana":
            stan = json.loads(spis.read_text())
            stan[kopia.ROZMOWY.as_posix()] = kopia._suma(p)
            spis.write_text(json.dumps(stan))
    with pytest.raises((ValueError, sqlite3.Error, FileNotFoundError)):
        kopia.sprawdz(odtworzona)


def test_pusty_zestaw_bez_dowodu_odtworzenia(tmp_path):
    (tmp_path / "sqlite").mkdir()
    (tmp_path / "bazy.json").write_text("{}")
    with pytest.raises(ValueError, match="żadnej"):
        kopia.sprawdz(tmp_path)
