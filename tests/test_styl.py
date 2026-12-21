"""wiedza/plugin/styl.py: odpowiedzi floty bez myślników (właściciel 20.11: „wypierdol pisanie double myślników…
AI slop… w briefie jest tego od groma”)."""
from __future__ import annotations

import pytest
from conftest import load_script

st = load_script("wiedza/plugin/styl.py", "jarvo_test_styl")


@pytest.mark.parametrize("przed, po", [
    ("Działa — sprawdzone przed chwilą.", "Działa: sprawdzone przed chwilą."),
    ("Status: Web — zrobione.", "Status: Web, zrobione."),
    ("Sherlock — po dwóch rundach — oddał raport.", "Sherlock, po dwóch rundach, oddał raport."),
    ("Monid -- ocena przed wydaniem $1.", "Monid: ocena przed wydaniem $1."),
    ("— punkt listy\n– drugi punkt", "- punkt listy\n- drugi punkt"),
    ("| misja | — |\n| x | – |", "| misja | - |\n| x | - |"),
    ("tak—nie", "tak, nie"),
    ("zakres 2–3 min, 13:46–15:01", "zakres 2–3 min, 13:46–15:01"),
    ("Na końcu —", "Na końcu"),
])
def test_bez_myslnikow(przed, po):
    assert st.bez_myslnikow(przed) == po


def test_kod_i_adresy_bez_zmian():
    tekst = ("Polecenie `ls -- -x` — działa.\n```\na — b\n```\nLink https://x.com/a—b — gotowe.")
    assert st.bez_myslnikow(tekst) == ("Polecenie `ls -- -x`: działa.\n```\na — b\n```\n"
                                        "Link https://x.com/a—b: gotowe.")


def test_brief_z_20_11_bez_myslnikow():
    wiersz = ("| Z-261118-monid | Monid: płatne API pod sygnały zakupowe (Reddit, LinkedIn, G2) — ocena przed wydaniem "
              "$1 (wpis @Jasperli0122) | zakończona |")
    wynik = st.bez_myslnikow(wiersz)
    assert "—" not in wynik and "(Reddit, LinkedIn, G2), ocena przed wydaniem $1" in wynik


@pytest.mark.parametrize("przed, po", [
    ("Karta wróciła do oceny. Sprawdzam dowody.", "Zadanie wróciło do oceny. Sprawdzam dowody."),   # panel 26.11
    ("Zakładam kartę dla Wideografa, karta `t_e2666e55`.", "Zakładam zadanie dla Wideografa, zadanie `t_e2666e55`."),
    ("Nowa karta stoi.", "Nowe zadanie stoi."),
    ("karta SolCard ma saldo 23,75 USD", "karta SolCard ma saldo 23,75 USD"),
    ("doładowanie karty", "doładowanie karty"),
    ("dane karty z sejfu", "dane karty z sejfu"),
    ("karta floty do płatności", "karta floty do płatności"),
    ("karta t9e43 jest w toku", "zadanie t9e43 jest w toku"),
    ("oddałem kartę do oceny", "oddałem zadanie do oceny"),
    ("Numer karty Visa. Karta wróciła do oceny.", "Numer karty Visa. Zadanie wróciło do oceny."),
    ("Karta Mastercard, karta Revolut i karta za 5 zł", "Karta Mastercard, karta Revolut i karta za 5 zł"),
    ("Karta floty z kartą 23,75 USD", "Karta floty z kartą 23,75 USD"),
    ("Karta floty ma saldo, karta t9e43 jest w toku.", "Karta floty ma saldo, zadanie t9e43 jest w toku."),
    ("Numer karty. Karta przedpłacona.", "Numer karty. Karta przedpłacona."),
    ("Rozdane: 3 karty w toku, w kartach są dowody.", "Rozdane: 3 zadania w toku, w zadaniach są dowody."),
    ("Jak w karcie Łowcy.", "Jak w zadaniu Łowcy."),
    ("Nową kartę 5713 mam, karta 0451 odpada.", "Nową kartę 5713 mam, karta 0451 odpada."),
    ("Karta graficzna Intela koduje, płacę kartą kredytową.", "Karta graficzna Intela koduje, płacę kartą kredytową."),
    ("Do środka karty: lecisz w wielką kartę graficzną. Karta t9e43 jest w toku.",
     "Do środka karty: lecisz w wielką kartę graficzną. Zadanie t9e43 jest w toku."),
    ("Plik `karta.md` i https://x.pl/karta zostają.", "Plik `karta.md` i https://x.pl/karta zostają."),
    # 19.12: odpowiedzi o zakupie z „zadaniem” zamiast karty płatniczej
    ("Karta SolCard jest wpisana. Nie ponawiam tej samej karty, bo dwie próby mają wynik nieznany.",
     "Karta SolCard jest wpisana. Nie ponawiam tej samej karty, bo dwie próby mają wynik nieznany."),
    ("W oknie banku wpisz CVV i potwierdź, że masz kartę przy sobie.",
     "W oknie banku wpisz CVV i potwierdź, że masz kartę przy sobie."),
    ("Transakcja Allegro ma status DECLINED. Po tych odmowach karta ma decline rate 50%.",
     "Transakcja Allegro ma status DECLINED. Po tych odmowach karta ma decline rate 50%."),
    ("Zakup nie przeszedł, bo karta ma limit. Karta t_9e43ab jest w toku.",
     "Zakup nie przeszedł, bo karta ma limit. Zadanie t_9e43ab jest w toku."),
])
def test_bez_karty(przed, po):
    assert st.bez_karty(przed) == po


@pytest.mark.parametrize("przed, po", [
    ("Jestem, Jaro. Z czym potrzebujesz pomocy?", "Jestem tutaj, Jaro. Z czym potrzebujesz pomocy?"),   # panel 8.12 22:47
    ("jestem, JARO!", "Jestem tutaj, JARO!"),
    ("Jestem Jarvo, szef floty.", "Jestem Jarvo, szef floty."),
    ("Hej Jaro, jestem.", "Hej Jaro, jestem."),
    ("Jestem, Jarosław wspominał o tym wczoraj.", "Jestem, Jarosław wspominał o tym wczoraj."),
])
def test_powitanie_bez_imienia(przed, po):
    assert st.powitanie_bez_imienia(przed, "Jaro") == po
    assert st.powitanie_bez_imienia(przed, "") == przed                              # przed wywiadem: bez zmian

