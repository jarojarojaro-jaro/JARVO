"""hq/plugin/opis_prac.py: zdanie o robocie ze zlecenia, skrót i linki wyniku, postęp z logu."""
from __future__ import annotations

import pytest

from conftest import load_script

op = load_script("hq/plugin/opis_prac.py", "jarvo_opis_prac")


@pytest.mark.parametrize("task, context, jest", [
    ("Complete assignment thoroughly:\n\n# Prototyp Jarva na goose, maszyna flota-01 (katalog /data)\nTo samo…", "",
     "Prototyp Jarva na goose, maszyna flota-01"),
    ("# Zadanie\nPrzebuduj `~/x/onb.rs` (ok. 800 linii), żeby pierwszy krok mieścił się na ekranie. Potem reszta.",
     "# Cel\nInny, wspólny cel całej partii zleceń.", "Przebuduj onb.rs, żeby pierwszy krok mieścił się na ekranie"),
    ("# Wejście\n- Badanie ~/x/RAPORT.md (całe).",
     "# Cel\nJARO 24.12: „w momencie wpisywania już tekstu. Zaczęłoby się szukanie pamięci, tak chcę”. Pełny fokus. "
     "Gdy właściciel pisze, szukanie rusza w tle, ok. 2 s wcześniej. Dalej.",
     "Gdy właściciel pisze, szukanie rusza w tle, ok. 2 s wcześniej"),
    ("Maszyna: flota-04, katalog /data/home/x do dyspozycji.\n1. Zmierz trzy silniki pamięci na tym samym teście.", "",
     "Zmierz trzy silniki pamięci na tym samym teście"),
    ("# Goal\nMeasure all three memory engines on the same test. Then stop.", "",
     "Measure all three memory engines on the same test"),
    ("# Target\nWorktree ~/praca/warm-ort", "# Zasady\nBez pusha.", ""),
    ("", "", ""),
])
def test_zdanie_z_naglowka_celu_albo_kontekstu(task, context, jest):
    assert op.opis_zlecenia(task, context) == jest


def test_dlugie_zdanie_konczy_sie_na_slowie():
    z = op.opis_zlecenia("# Cel\n" + "bardzo długie zdanie " * 20)
    assert z.endswith("zdanie…") or z.endswith("długie…") or z.endswith("bardzo…")
    assert len(z) <= op.OPIS_MAKS + 1


@pytest.mark.parametrize("wiadomosc, jest", [
    ("309 jest złożone: kod ~/x (gałąź w309), programy /var/tmp/p. Zrób test pamięci prawdziwego Jarva z 309, bo od tego "
     "zależy wgranie:\n1. Czysty Jarvo.", "Zrób test pamięci prawdziwego Jarva z 309, bo od tego zależy wgranie"),
    ("przyjęte, świetny wynik, wchodzi do 310. Pilne, blokuje 309 (dowód: ~/x): zmiana decyzji w istniejącym temacie ginie "
     "na stałe. Szkic trafia do kosza.", "Zmiana decyzji w istniejącym temacie ginie na stałe"),
    ("Zgoda na próbę z punktu 5 i progi z punktu 6, najwyżej 2 godziny.", ""),
    ("Dobra robota.", ""),
])
def test_wznowiony_podagent_ma_zdanie_z_ostatniego_zlecenia(wiadomosc, jest):
    assert op.opis_dalszy(wiadomosc) == jest


@pytest.mark.parametrize("poczatek, jest", [
    ("Zgoda: eliminacje na `glm-5`, wszystkie programy po 3 próby.", "Eliminacje na glm-5, wszystkie programy po 3 próby"),
    ("JARO 15:11: „wykorzystaj tego najnowszego i porób testy na różnych modelach”. Po pełnym egzaminie najlepsze 4 silniki "
     "idą jeszcze na trzy modele.", "Po pełnym egzaminie najlepsze 4 silniki idą jeszcze na trzy modele"),
    ("Świetna robota, wchodzi do 310 dziś wieczorem. Zrób na gałęzi x od w311: czas liczony od zlecenia.",
     "Zrób na gałęzi x od w311: czas liczony od zlecenia"),
    ("JARO pyta 21:20, jak to wygląda. Odpowiedz od razu 5 zdaniami, ile zostało.", ""),
])
def test_w_trakcie_liczy_sie_nowa_robota_a_nie_odpowiedz_ani_pytanie(poczatek, jest):
    assert op.opis_w_trakcie(poczatek + " Szczegóły zadania i miary są niżej." * 9) == jest
    assert op.opis_w_trakcie(poczatek) == ""


def test_skrot_i_linki_wyniku():
    wynik = ("## Wynik\n- **Raport** leży w ~/praca/x/RAPORT.md. PL/EN działa.\n```\nkod\n```\n| a | b |\n"
             "Zobacz [zgłoszenie](https://github.com/a/b/issues/118) i https://example.com/x). http://localhost:9119/jarvo\n")
    assert op.skrot_wyniku(wynik) == "Wynik. Raport leży w RAPORT.md. PL/EN działa. Zobacz zgłoszenie i example.com). localhost"
    assert op.linki(wynik) == ["https://github.com/a/b/issues/118", "https://example.com/x"]
    dlugi = op.skrot_wyniku("Pierwsze zdanie ma swoją treść i kończy się dalej niż na osiemdziesiątym znaku, o tak. " + "słowo " * 100)
    assert dlugi == "Pierwsze zdanie ma swoją treść i kończy się dalej niż na osiemdziesiątym znaku, o tak."


def test_postep_z_logu_a_nie_dowolne_wyjscie():
    w = op.wiersze_logu("\x1b[2Kstart\nkrok 1 z 7\rkrok 3 z 7\r\n{\"p\": \"5/7\"}\nUpdateHostKeys no\n")
    assert w[1] == "krok 3 z 7" and op.postep(w) == "krok 3 z 7"
    assert op.postep(["tunel gotowy", "UpdateHostKeys no"]) == ""
