"""Sterownik ekranu przeglądarki Jarva przez CDP (docs/NATYWNIE.md J02): ten sam MCP co cua-driver.

Hermes (computer_use) i bramka `komputer/jarvo_cua.py` rozmawiają z nim jak z `cua-driver mcp`: te same nazwy
narzędzi i argumentów, `structuredContent.elements` z `element_index`, `parent_index`, `depth`, `role`, `label`,
`frame` i `element_token` (`<snapshot_id>:<numer>`), obraz zrzutu jako część `image`, a wynik działania z `effect`
(`confirmed`, `suspected_noop` albo `unverifiable`) i `path: cdp`. Okno = karta przeglądarki (window_id to numer
karty), pid = proces przeglądarki, aplikacja nazywa się „Chromium” (zasady.py: uruchamiamy tylko Chromium).

Role z drzewa dostępności Chromium (Accessibility.getFullAXTree) zamieniamy na słownik zasad (role AT-SPI z kontenera:
`push button`, `entry`, `password text`, `form`, `document web`…), a pole hasła rozpoznajemy po atrybucie `type`
z DOMSnapshot (w drzewie dostępności to zwykły `textbox`). Ramki z tej samej domeny i ramki z innych procesów (OOPIF,
np. formularz płatności w ramce, także ramka w takiej ramce: okno 3-D Secure banku w ramce płatności) trafiają do
jednej migawki z przesunięciem do układu okna. Kolejność migawki: najpierw okna i warstwy nad treścią (`dialog`,
`modal`, `position: fixed/sticky`: banery), potem elementy w widoku, na końcu reszta ze stanem `offscreen`. Numery
nadaje kolejność drzewa z warstwami na początku, więc nie zależą od przewinięcia; element, którego środek przykrywa inny
element, w migawce się nie pokazuje. Etykieta pola, którego w drzewie nie ma (ukryty <input type=radio> pod własnym
kółkiem wyboru), jest elementem `label` ze swoim tekstem. Przy oknie 3-D Secure banku migawka ma radę dla agenta
(`warning` i osobny blok tekstu, RADA_3DS).

Dla twardych zasad (wejscie_natywne.KontekstCDP) sterownik opisuje element na żywo: rola, nazwa, atrybuty HTML,
przodkowie, czy pole leży w formularzu i jakie ma on przyciski (Accessibility.queryAXTree), element w punkcie
(DOM.getNodeForLocation w układzie dokumentu, czyli punkt okna plus przewinięcie, bez warstw z
`pointer-events: none`: prawdziwe trafienie silnika strony) i pole z fokusem (document.activeElement w odizolowanym
świecie, przez ramki i shadow DOM). Klik elementem trafia w środek jego widocznej części tylko wtedy, gdy w tym
punkcie leży ten element albo jego potomek (pole wyboru: także jego etykieta, a pole wyboru bez widocznego obszaru
klikamy w etykietę); przykryty element sterownik przewija na środek widoku i sprawdza jeszcze cztery punkty, a dopiero
potem odmawia (`element_przesloniety` z `zasloniety_przez`: baner albo okienko).

Po działaniu sterownik czeka, aż strona się uspokoi (koniec ładowania, CISZA s bez zmian w DOM, najwyżej
CZEKANIE_MAKS s), i porównuje drzewo z drzewem sprzed działania: paragon `zmiana +A -R; adres; nowe: …` daje
`effect: confirmed`, brak zmiany `suspected_noop`. Wpis i klik w pole wyboru rozstrzyga odczyt samego elementu
(dowod.py, `proof`): zmiana gdzie indziej na stronie ich nie potwierdza, a pole z inną treścią niż wpisana to
`suspected_noop`, po którym paczka kroków staje.

Jak telefon (PHONEUSE) i cua-driver 0.38: `run_steps` to do MAKS_KROKOW działań w jednym wywołaniu, z celem numerem
albo napisem (`name`, poza type_text też `text`; kilka pasujących albo żaden = odmowa kroku z kandydatami) i z
`wait_for` przed działaniem. Każdy krok idzie przez `wykonaj` od wejścia (twarde zasady przed każdym krokiem, na
stronie po poprzednim), a odmowa zatrzymuje paczkę; bez wejścia sterownik paczki nie wykona. `wait_for` czeka
w sterowniku na tekst, jego zniknięcie albo adres (najwyżej CZEKANIE_WARUNKU_MAKS s), `navigate` przenosi kartę pod
adres http(s) przez to samo proxy co pasek adresu.

Okna przeglądarki JavaScript (alert, confirm, prompt, beforeunload) są w migawce oknem `dialog` z przyciskami OK
i Anuluj; wybór pliku w trybie w tle jest przechwycony (Page.setInterceptFileChooserDialog) i robi go człowiek.

Pisanie sprawdza fokus jeszcze raz tuż przed wpisaniem (`fokus_zmieniony`): pole z fokusem musi być tym, które
oceniły twarde zasady, a po kliknięciu w cel fokus musi leżeć w tym celu (skrypt strony, który na kliknięcie
przenosi fokus do pola hasła, nie dostanie tekstu).

Podgląd dla HQ (J10): Page.startScreencast aktywnej karty (JPEG), ostatnia klatka dla `podglad()`; podgląd staje sam
po PODGLAD_BEZCZYNNOSC s bez pytań. „Przejmij” w HQ: `wejscie_wlasciciela()` wysyła mysz, kółko, klawisze, tekst,
adres, odpowiedź w oknie JavaScript i plik z katalogu `wysylane` wprost do aktywnej karty przez CDP Input.*, bez
twardych zasad; wejście natywne przepuszcza je tylko z tokenem właściciela i przy jego pauzie.

Postój: `zaparkuj()` przenosi każdą kartę ze stroną na about:blank (strona przestaje rysować, liczyć i pobierać;
profil i zalogowania zostają, strona jest w historii karty), a `wlasciciel_przy_oknie()` mówi, czy przy oknie
widocznym któraś strona ma fokus. Kiedy parkować, decyduje usługa (usluga.py, „Postój”).

Okno zadania agenta (27.11: dwie rozmowy panelu w jednym procesie bramy działały na tej samej karcie, a `hotkey
ctrl+z` w edytorze HQ dał paragon ze strony OLX drugiej rozmowy): wejście podaje każde wywołanie z kluczem zadania
(`wl`: klucz ekranu sesji, czyli rozmowa, karta kanbana albo sama sesja). Zadanie dostaje własną kartę w osobnym oknie
przeglądarki (`okno_dla`: jego aktywna karta, jego dawna karta, wolna pusta karta albo nowe okno), a narzędzia działają
tylko na jego kartach: bez `window_id` na jego aktywnej, `window_id` cudzej karty to odmowa `cudze_okno`,
`list_windows` pokazuje tylko jego karty, `launch_app` i okno otwarte przez jego stronę są jego, `kill_app` zamyka
tylko jego karty. Koniec zadania (ostatnia sesja z tym kluczem) zwalnia karty (`zwolnij_okna`); wolnych kart po
zadaniach zostaje najwyżej MAKS_WOLNYCH. Bez `wl` (testy, HQ) sterownik działa jak dotąd na aktywnej karcie
przeglądarki. Aktywna karta przeglądarki (podgląd i „Przejmij” w HQ) to karta ostatniego działania agenta.
"""
from __future__ import annotations

import base64
import fnmatch
import json
import math
import mimetypes
import os
import platform
import random
import re
import secrets
import struct
import sys
import threading
import time
import zlib
from collections import Counter, OrderedDict
from pathlib import Path
from typing import Any, Callable
from urllib.parse import quote, quote_plus, urlsplit

from . import cdp, dowod, przegladarka

WERSJA = "0.21.0"                  # kontrakt cua-driver, który przyjmuje Hermes (≥ 0.20), bramka podaje tę samą
APLIKACJA = "Chromium"
MAKS_ELEMENTOW = 2000              # jak domyślny limit przejścia drzewa cua-driver (odpowiedź get_window_state)
MAKS_PRZEJSCIE = 5000              # elementów w przejściu drzewa (numery i kolejność nie zależą od max_elements)
CISZA = 0.2                        # s bez zmian w DOM: strona uspokojona po działaniu (jak PHONEUSE)
CZEKANIE_MAKS = 2.5                # s: najdłużej czekamy na uspokojenie strony po działaniu
CZEKANIE_BEZ_ZMIAN = 0.5           # s: tyle czekamy na pierwszą zmianę (odpowiedź z sieci, timer strony)
# Strona z przejściami w skrypcie (SPA: history.pushState, potem fetch nowej treści): adres zmienia się od razu, a DOM
# stoi do odpowiedzi z sieci. 8.12 paragon kliknięcia „Account menu” na higgsfield.ai pokazał nowy adres ze starą
# treścią (404 poprzedniej strony), a agent krążył navigate → klik → navigate. Po działaniu czekamy więc też na
# żądania fetch/XHR/dokumentu, które zaczęły się po nim (Network.*), a gdy działanie zmieniło adres, dłużej:
CZEKANIE_SIECI_MAKS = 8.0          # s: najdłużej po działaniu, które zmieniło adres, gdy jego żądania jeszcze trwają
TYPY_SIECI = frozenset({"Fetch", "XHR", "Document"})   # żądania, na które czekamy (bez obrazów, skryptów, strumieni)
NAZWA_KARTY = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")  # wpis karty w sejfie: <sejf_kart>/<nazwa>.json
# hasła kont zakładanych przez agenta (fill_password): <sejf_hasel>/<domena>.json, wartość nie wychodzi ze sterownika
DOMENA_HASLA = re.compile(r"^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$")
_NAZWY_URZADZEN = frozenset({"con", "prn", "aux", "nul", *(f"com{i}" for i in range(10)), *(f"lpt{i}" for i in range(10))})
_DRUGI_POZIOM_DOMENY = frozenset({"co", "com", "org", "net", "gov", "edu", "ac", "info", "biz"})
_WSPOLNE_HOSTINGI = frozenset({
    "github.io", "gitlab.io", "pages.dev", "vercel.app", "netlify.app", "herokuapp.com", "appspot.com",
    "onrender.com", "fly.dev", "web.app", "firebaseapp.com", "azurewebsites.net", "amazonaws.com",
    "wordpress.com", "blogspot.com", "notion.site", "repl.co",
})
_STARE_HASLO = re.compile(r"\b(?:current|old|existing|previous)\b|obecne|stare|aktualne|dotychczasowe", re.I)
ZNAKI_HASLA = ("abcdefghijkmnopqrstuvwxyz", "ABCDEFGHJKLMNPQRSTUVWXYZ", "23456789", "!#%+=?@_-")
DLUGOSC_HASLA = 20
ROLA_HASLA = "password text"                             # pole <input type=password> w drzewie dostępności
# Pola karty w formularzu płatności (fill_card): rodzaj → wzorzec atrybutu autocomplete i wzorzec napisu pola (etykieta,
# name, placeholder); autocomplete wygrywa (Stripe: cc-number, cc-exp, cc-csc, cc-name, także w ramce js.stripe.com)
POLA_KARTY = (
    ("numer", re.compile(r"^cc-number$"), re.compile(r"card.?number|cardnumber|numer.?karty|kartennummer", re.I)),
    ("waznosc", re.compile(r"^cc-exp$"), re.compile(r"expir|exp.?date|cardexpiry|wa[żz]no|mm ?/ ?(yy|rr)", re.I)),
    ("cvc", re.compile(r"^cc-csc$"), re.compile(r"\bcvc|\bcvv|\bcsc\b|security.?code|kod.?(bezpiecze|cvc|cvv)",
                                                re.I)),
    ("imie", re.compile(r"^cc-name$"), re.compile(r"card.?holder|name.?on.?card|billing.?name|w[łl]a[śs]ciciel", re.I)),
)
# Okno 3-D Secure banku po kliknięciu płatności (17.12 ElevenLabs przez Stripe: wybór trybu „Get One-Time Passcode
# sent to my email”, potem kod z maila). Wyzwanie EMV 3DS jest zawsze w ramce (Stripe: ramka js.stripe.com, w niej
# ramka banku), więc liczy się taki napis w ramce albo napis samej ramki. Migawka ma wtedy radę dla agenta tym samym
# kształtem co dopiski wejścia przy płatności: `warning` i osobny blok tekstu.
WZOR_3DS = re.compile(r"transaction verification|purchase authentication|one[- ]?time pass(?:code|word)|\b3-?d ?secure\b|verified by visa"
                      r"|visa secure|mastercard (?:identity|id) check|securecode", re.I)
GMAIL = "https://mail.google.com/"
RADA_3DS = ("Bank wymaga 3-D Secure. Przy kodzie e-mail użyj przygotowanego okna Gmail w Komputerze, "
            "bez telefonu. Dla SolCard sprawdź najnowszy mail „Transaction Confirmation” dla tej transakcji "
            "i wpisz kod w oknie banku w ciągu 2 minut. Nie podawaj kodu w rozmowie.")
STAN_WAZNY = 2.0                   # s: tyle drzewo okna służy za stan sprzed działania (dalej nowe przed działaniem)
PARAGON_WIERSZE = 10               # nowych elementów w paragonie
STANY_PARAGONU = ("checked", "pressed", "expanded", "selected", "disabled")   # stany, których zmiana to efekt działania
# paczka kroków (run_steps, kontrakt cua-driver 0.38), czekanie na warunek (wait_for) i przejście pod adres (navigate)
MAKS_KROKOW = 20                   # kroków w jednym run_steps (jak batch telefonu PHONEUSE; cua-driver 0.38 ma 64)
CZAS_PACZKI = 60.0                 # s na całą paczkę z czekaniem (jak run_steps cua-driver 0.38)
CZEKANIE_WARUNKU = 10.0            # s: domyślny limit wait_for
CZEKANIE_WARUNKU_MAKS = 30.0       # s: najdłuższy wait_for (sterownik sprawdza warunek sam, co CO_ILE_WARUNEK s)
CO_ILE_WARUNEK = 0.2
CZAS_SZUKANIA = 3.0                # s: tyle krok z celem napisem czeka, aż element się pokaże (cua: timeout_ms)
CZAS_SZUKANIA_MAKS = 10.0
CZAS_NAWIGACJI = 15.0              # s na wczytanie strony po navigate
OBSERWACJA_MAKS = 250              # elementów w obserwacji na końcu paczki (jak observe cua-driver 0.38)
KANDYDACI = 5                      # elementów w odmowie niejednoznacznego celu napisem
KROKI_PACZKI = frozenset({"click", "double_click", "right_click", "type_text", "press_key", "hotkey", "set_value",
                          "scroll", "drag", "navigate", "fill_card", "fill_password"})
ALIASY_KROKOW = {"type": "type_text", "key": "press_key", "press": "press_key", "keypress": "press_key",
                 "set": "set_value", "goto": "navigate"}
POLA_KROKU = frozenset({"tool", "args", "wait_for", "timeout_ms"})
# `role` celu napisem: krótkie nazwy (jak w cua-driver) → role migawki; inna wartość to rola migawki wprost
ROLE_CELU = {"button": {"push button", "toggle button"}, "link": {"link"}, "textfield": {"entry", "password text"},
             "textbox": {"entry", "password text"}, "input": {"entry", "password text"}, "checkbox": {"check box"},
             "radio": {"radio button"}, "combobox": {"combo box"}, "select": {"combo box", "list box"},
             "menuitem": {"menu item", "check menu item", "radio menu item"}, "tab": {"page tab"},
             "heading": {"heading"}, "dialog": {"dialog", "alert"}}
EDYTOWALNE = frozenset({"entry", "password text", "combo box", "spin button"})
POLA_CZASU = frozenset({"date", "datetime", "inputtime"})     # role pól daty i godziny Chrome (nie pola tekstowe w zasadach)
ZAPIS_CZASU = {"date": "RRRR-MM-DD", "time": "GG:MM", "datetime-local": "RRRR-MM-DDTGG:MM", "month": "RRRR-MM",
               "week": "RRRR-Wnn"}
MAKS_RAMEK = 20
MAKS_MIGAWEK = 32
MAKS_NAPIS = 300
CZAS_WEJSCIA = 10.0
CZAS_RUCHU = 0.3                   # s: ruch kursora drogi bez potwierdzenia w tym czasie kończy drogę (_najedz)
CZAS_FOKUSU = 10.0                 # s: tyle ważna jest ocena pola z fokusem przez zasady (sprawdzenie przy pisaniu)
PODGLAD_JAKOSC = 60                # JPEG klatek podglądu
PODGLAD_MAKS = 1280                # px dłuższego boku klatki podglądu
PODGLAD_KLATKI = 3                 # kl./s podglądu (potwierdzenie klatki po odstępie); pytający może chcieć 1 do 15
PODGLAD_KLATKI_MAKS = 15
# Screencast ruchomej strony kosztuje ok. 0,7 rdzenia przy każdym limicie klatek (pomiar 27.11: 1 kl./s tyle co 4),
# a zrzut co 1/klatki s ok. 0,05 do 0,08 rdzenia na klatkę/s; spokojna strona w screencaście nie kosztuje nic. Dlatego:
PODGLAD_RUCH = 2.0                 # s klatek screencastu bez przerwy = strona się rusza: zrzuty zamiast screencastu
PODGLAD_SPOKOJ = 3.0               # s jednakowych zrzutów = strona stoi: z powrotem screencast
PODNIESIENIA = 3                   # ponownych wczytań padniętej karty na minutę (potem zostaje martwa z wpisem w dzienniku)
PODGLAD_BEZCZYNNOSC = 20.0         # s bez pytania o klatkę: screencast staje (nie zużywa procesora bez widza)
PUSTE_ADRESY = ("", "about:blank")  # karta bez strony: nie ma czego parkować
CZAS_POSTOJU = 5.0                 # s na przejście jednej karty na pustą stronę przy postoju
CZAS_PRZYGOTOWANIA = 15.0         # s na odpowiedzi przygotowania nowego celu (_przygotuj_cel), razem, nie na każde
CZAS_NOWEJ_KARTY = 30.0            # s na nową kartę gotową do pracy (Windows arm64 z x64 w emulacji: ponad 10 s)
MAKS_WOLNYCH = 2                   # kart po zakończonych zadaniach agenta, które zostają otwarte (starsze zamykamy)
MAKS_KART_PRZYWRACANYCH = 8        # kart ze stroną zapisywanych przed restartem usługi i otwieranych po nim
MAKS_TEKST_WLASCICIELA = 4000
MAKS_PLIKOW = 10
# strona testowa (usługa z --strona-testowa): trzy witryny, żeby ramka płatności była z innego procesu (OOPIF), a okno
# 3-D Secure banku w niej z jeszcze innego (ramka z innego procesu w ramce z innego procesu)
DOMENA_TESTOWA = re.compile(r"^https://(?:(?:[a-z0-9-]+\.)*jarvo\.test|jarvo-platnosci\.test|jarvo-bank\.test)"
                            r"(?::\d+)?/", re.I)
WZORCE_TESTOWE = ("https://*.jarvo.test/*", "https://jarvo.test/*", "https://jarvo-platnosci.test/*",
                  "https://jarvo-bank.test/*")
SCHEMATY_ZAKAZANE = ("file:", "chrome:", "chrome-untrusted:", "devtools:", "view-source:", "chrome-extension:",
                     "chrome-search:", "edge:")
INSTRUKCJE = ("Przeglądarka Jarva (Chromium) sterowana przez CDP: okno to karta przeglądarki, elementy z drzewa "
              "dostępności strony (najpierw okna i banery, potem to, co widać, na końcu elementy poza ekranem). "
              "Klikaj elementem (element_token z get_window_state). Wynik działania ma paragon (effect confirmed albo "
              "suspected_noop). Adres strony: navigate z adresem http(s) (albo klik w element „Pasek adresu "
              "i wyszukiwania”, numer 0, i type z adresem zakończonym nową linią). Kilka działań naraz: run_steps "
              "(do 20 kroków, cel numerem albo napisem, każdy krok oceniają twarde zasady, paczka staje na pierwszej "
              "odmowie); czekanie na tekst albo adres: wait_for (do 30 s).")
# Pasek adresu karty: drzewo dostępności CDP zawiera tylko stronę, więc sterownik dokłada pasek jako element 0 z tą
# samą nazwą co w Chromium z pulpitu (skill praca-na-ekranie: klik w pasek, type z adresem i nową linią na końcu;
# osobny key return też działa)
PASEK = "Pasek adresu i wyszukiwania"
WYSZUKIWARKA = "https://www.google.com/search?q="          # jak domyślny silnik Chromium dla tekstu bez adresu

# Role drzewa dostępności Chromium (CDP) → słownik zasad (role AT-SPI z kontenera, infra/komputer/zasady.py).
ROLE = {
    "rootwebarea": "document web", "webarea": "document web", "button": "push button",
    "popupbutton": "push button", "togglebutton": "toggle button", "link": "link", "textbox": "entry",
    "searchbox": "entry", "textfield": "entry", "textfieldwithcombobox": "combo box", "combobox": "combo box",
    "combo box select": "combo box", "listbox": "list box", "option": "list item", "listboxoption": "list item",
    "menulistoption": "list item", "menulistpopup": "menu", "checkbox": "check box", "radio": "radio button",
    "radiobutton": "radio button", "switch": "toggle button", "slider": "slider", "spinbutton": "spin button",
    "menuitem": "menu item", "menuitemcheckbox": "check menu item", "menuitemradio": "radio menu item",
    "menu": "menu", "menubar": "menu bar", "tab": "page tab", "tablist": "page tab list", "tabpanel": "panel",
    "form": "form", "dialog": "dialog", "alertdialog": "alert", "alert": "alert", "heading": "heading",
    "paragraph": "paragraph", "img": "image", "image": "image", "figure": "image", "iframe": "internal frame",
    "iframepresentational": "internal frame", "table": "table", "grid": "table", "treegrid": "tree table",
    "row": "table row", "cell": "table cell", "gridcell": "table cell", "columnheader": "table column header",
    "rowheader": "table row header", "list": "list", "listitem": "list item", "tree": "tree",
    "treeitem": "tree item", "navigation": "landmark", "main": "landmark", "banner": "landmark",
    "contentinfo": "landmark", "complementary": "landmark", "region": "landmark", "search": "landmark",
    "article": "article", "blockquote": "block quote", "progressindicator": "progress bar",
    "meter": "level bar", "statictext": "static", "labeltext": "label", "status": "status bar",
    "tooltip": "tool tip", "separator": "separator", "toolbar": "tool bar", "group": "panel",
    "definition": "definition", "term": "description term", "code": "static", "math": "math",
}
POMIJANE = frozenset({"generic", "none", "presentation", "inlinetextbox", "linebreak", "labeltext", "ignored",
                      "genericcontainer", "section", "div", "span", "unknown", "abbr", "time", "mark", "strong",
                      "emphasis", "subscript", "superscript", "insertion", "deletion", "ruby"})
INTERAKTYWNE = frozenset({"push button", "toggle button", "link", "entry", "password text", "combo box", "list box",
                          "list item", "check box", "radio button", "slider", "spin button", "menu item",
                          "check menu item", "radio menu item", "page tab", "tree item"})
TEKSTOWE = frozenset({"paragraph", "heading", "table cell", "table column header", "table row header",
                      "list item", "label", "block quote", "description term", "definition", "status bar",
                      "tool tip", "alert", "article"})

# Klawisze: nazwa (jak w cua-driver i xdotool) → (key, code, windowsVirtualKeyCode, tekst)
KLAWISZE = {
    "return": ("Enter", "Enter", 13, "\r"), "enter": ("Enter", "Enter", 13, "\r"),
    "kp_enter": ("Enter", "NumpadEnter", 13, "\r"), "tab": ("Tab", "Tab", 9, None),
    "escape": ("Escape", "Escape", 27, None), "esc": ("Escape", "Escape", 27, None),
    "backspace": ("Backspace", "Backspace", 8, None), "delete": ("Delete", "Delete", 46, None),
    "space": (" ", "Space", 32, " "), "kp_space": (" ", "Space", 32, " "),
    "up": ("ArrowUp", "ArrowUp", 38, None), "down": ("ArrowDown", "ArrowDown", 40, None),
    "left": ("ArrowLeft", "ArrowLeft", 37, None), "right": ("ArrowRight", "ArrowRight", 39, None),
    "arrowup": ("ArrowUp", "ArrowUp", 38, None), "arrowdown": ("ArrowDown", "ArrowDown", 40, None),
    "arrowleft": ("ArrowLeft", "ArrowLeft", 37, None), "arrowright": ("ArrowRight", "ArrowRight", 39, None),
    "home": ("Home", "Home", 36, None), "end": ("End", "End", 35, None),
    "page_up": ("PageUp", "PageUp", 33, None), "pageup": ("PageUp", "PageUp", 33, None),
    "prior": ("PageUp", "PageUp", 33, None), "page_down": ("PageDown", "PageDown", 34, None),
    "pagedown": ("PageDown", "PageDown", 34, None), "next": ("PageDown", "PageDown", 34, None),
    "insert": ("Insert", "Insert", 45, None),
    **{f"f{i}": (f"F{i}", f"F{i}", 111 + i, None) for i in range(1, 13)},
}
AKTYWUJACE = frozenset({"return", "enter", "kp_enter", "iso_enter", "space", "kp_space", " "})   # jak zasady.py
DZIALANIA_AGENTA = frozenset({"click", "double_click", "right_click", "drag", "scroll", "type_text", "press_key",
                              "hotkey", "set_value", "navigate", "fill_card", "fill_password"})
# narzędzia na jednej karcie (window_id): z kluczem zadania tylko na jego kartach, bez window_id na jego aktywnej
OKNOWE = DZIALANIA_AGENTA | frozenset({"get_window_state", "wait_for", "run_steps", "get_desktop_state",
                                       "bring_to_front", "get_screen_size"})
CUDZE_OKNO = ("to okno przeglądarki należy do innego zadania agenta (inna rozmowa albo karta kanbana) i z niego nie "
              "korzystasz; Twoje okna pokazuje list_windows, a capture (get_window_state) bez window_id patrzy na "
              "Twoje okno")
MODYFIKATORY = {"alt": (1, "Alt", "AltLeft", 18), "option": (1, "Alt", "AltLeft", 18),
                "ctrl": (2, "Control", "ControlLeft", 17), "control": (2, "Control", "ControlLeft", 17),
                "cmd": (4, "Meta", "MetaLeft", 91), "command": (4, "Meta", "MetaLeft", 91),
                "meta": (4, "Meta", "MetaLeft", 91), "super": (4, "Meta", "MetaLeft", 91),
                "win": (4, "Meta", "MetaLeft", 91), "shift": (8, "Shift", "ShiftLeft", 16)}
UPRAWNIENIA_ODMOWA = ("geolocation", "notifications", "camera", "microphone", "clipboard-read", "clipboard-write",
                      "display-capture", "midi", "idle-detection", "window-management", "local-fonts",
                      "accelerometer", "gyroscope", "magnetometer", "ambient-light-sensor", "background-sync",
                      "payment-handler", "nfc", "screen-wake-lock", "storage-access", "keyboard-lock",
                      "pointer-lock", "captured-surface-control", "speaker-selection")
_LOS = random.Random()             # droga i odstępy kursora (droga_myszy)

# JavaScript w odizolowanym świecie (strona go nie widzi ani nie podmieni). Opis elementu dla zasad. Część pola daty
# albo godziny (dzień, minuta) leży w wewnętrznym drzewie przeglądarki pola <input>: jej nazwa, rodzaj i formularz są
# cechami całego pola, więc zasady oceniają ją tak samo (ważność karty zostaje u właściciela).
JS_OPIS = """function(){
  const g = this.getRootNode && this.getRootNode().host, e = g && g.tagName === 'INPUT' ? g : this;
  const t = (e.tagName || '').toLowerCase(), a = n => (e.getAttribute && e.getAttribute(n)) || '';
  const f = e.form || (e.closest && e.closest('form'));
  return {tag: t, typ: (a('type') || (t === 'input' ? 'text' : '')).toLowerCase(), nazwa: a('name'),
    autocomplete: a('autocomplete'), placeholder: a('placeholder'), edytowalny: !!e.isContentEditable,
    wieloliniowy: t === 'textarea' || (!!e.isContentEditable && t !== 'input'), plik: t === 'input' && a('type').toLowerCase() === 'file',
    formularz: !!f, wartosc: ('value' in e && t !== 'button') ? String(e.value).slice(0, 200) : null,
    tekst: t === 'label' ? String(e.innerText || '').slice(0, 300) : '',
    adres: String((e.ownerDocument && e.ownerDocument.URL) || '').split(/[?#]/)[0].slice(0, 300)};
}"""
JS_FORMULARZ = """function(){ const g = this.getRootNode && this.getRootNode().host;
  const e = g && g.tagName === 'INPUT' ? g : this;
  return e.form || (e.closest && e.closest('form')) || null; }"""
JS_FOKUS = """function(){
  let e = document.activeElement;
  for (let i = 0; i < 32 && e && e.shadowRoot && e.shadowRoot.activeElement; i++) e = e.shadowRoot.activeElement;
  if (!e || e === document.body || e === document.documentElement) return null;
  return e;
}"""
# Trafienie w pseudoelement (::before, ::after: kółko wyboru, ikona przycisku) to CSSPseudoElement bez parentNode;
# kliknięcie dostaje jego element (`element`), więc od niego idziemy w górę. Trafienie w część pola daty przeglądarka
# oddaje jako całe pole <input>, więc ono też jest tą częścią.
JS_ZAWIERA = """function(h){ const g = this.getRootNode && this.getRootNode().host;
  for (let n = h && h.element && !h.nodeType ? h.element : h, i = 0; n && i < 4096; i++) {
  if (n === this || (i === 0 && n === g && n.tagName === 'INPUT')) return true;
  n = n.parentNode || (n.host || null); } return false; }"""
# Pole wyboru (radio, checkbox) pod własnym kółkiem albo kwadratem strony: <input> ukryty, 0×0 albo przykryty swoją
# etykietą. Klik w etykietę zaznacza pole, więc trafienie w nią to trafienie w pole, a pole bez widocznego obszaru
# klikamy w jego widoczną etykietę.
JS_ZAWIERA_Z_ETYKIETA = """function(h){ const cele = [this], g = this.getRootNode && this.getRootNode().host;
  if (this.type === 'radio' || this.type === 'checkbox') cele.push(...Array.from(this.labels || []));
  for (let n = h && h.element && !h.nodeType ? h.element : h, i = 0; n && i < 4096; i++) {
    if (cele.includes(n) || (i === 0 && n === g && n.tagName === 'INPUT')) return true;
    n = n.parentNode || (n.host || null); } return false; }"""
JS_ETYKIETA = """function(){ if (this.type !== 'radio' && this.type !== 'checkbox') return null;
  for (const e of Array.from(this.labels || [])) { const r = e.getBoundingClientRect();
    if (r.width >= 1 && r.height >= 1) return e; }
  return null; }"""
# Pole daty albo godziny; dla jego części (dzień, minuta) także jej wartość i zakres.
JS_POLE_CZASU = """function(){
  const g = this.getRootNode && this.getRootNode().host, czesc = !!g && g.tagName === 'INPUT', e = czesc ? g : this;
  if (e.tagName !== 'INPUT' || !['date', 'time', 'datetime-local', 'month', 'week'].includes(e.type)) return null;
  const n = k => { const v = parseInt(this.getAttribute('aria-value' + k), 10); return Number.isFinite(v) ? v : null; };
  return {czesc, typ: e.type, min: n('min'), max: n('max'), teraz: n('now'),
          tekst: czesc ? String(this.textContent || '').trim() : ''};
}"""
# Na części pola daty ustawia całe pole; data w złym zapisie nie czyści tego, co w polu było.
JS_WARTOSC = """function(v, zapisy){
  const g = this.getRootNode && this.getRootNode().host, e = g && g.tagName === 'INPUT' ? g : this;
  const t = (e.tagName || '').toLowerCase();
  if (t === 'select') {
    const o = [...e.options].find(o => o.value === v || o.text.trim() === String(v).trim());
    if (!o) return {ok: false, powod: 'nie ma takiej opcji'};
    e.value = o.value;
  } else if ('value' in e && t !== 'button') {
    const d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value'), byla = e.value;
    const daj = w => { if (d && d.set) d.set.call(e, w); else e.value = w; };
    daj(v);
    const zapis = t === 'input' && zapisy[e.type];
    if (zapis && v && !e.value) {
      daj(byla);
      return {ok: false, powod: 'pole przyjmuje tylko całą wartość w zapisie ' + zapis};
    }
  } else return {ok: false, powod: 'element bez wartości'};
  e.dispatchEvent(new Event('input', {bubbles: true})); e.dispatchEvent(new Event('change', {bubbles: true}));
  return {ok: true, lista: t === 'select',
          wartosc: t === 'select' ? e.options[e.selectedIndex].text : String(e.value).slice(0, 200)};
}"""
# Zaznacza niepustą zawartość pola hasła, żeby wpisany tekst ją zastąpił; w innych polach nic nie robi.
JS_ZAZNACZ_HASLO = """function(){
  if (String(this.type || '').toLowerCase() !== 'password' || !this.value) return false;
  this.select();
  return true;
}"""
# Komunikat strony, że login, hasło albo kod jest zły (PL i EN), w obu kolejnościach słów (składnia wspólna Pythona i JS)
_DANE_LOGOWANIA = r"(?:login|has[łl][oa]|password|passcode|kod|code|e-?mail|username|credentials)"
_ZLE = r"nieprawid[łl]ow|niepoprawn|b[łl][ęe]dn|incorrect|invalid|wrong"
WZORZEC_ZLEGO_LOGOWANIA = (rf"{_DANE_LOGOWANIA}[^.!?]{{0,60}}(?:{_ZLE}|not match)"
                           rf"|(?:{_ZLE}|(?:^|\W)z[łl][yea]\W)[^.!?]{{0,40}}{_DANE_LOGOWANIA}")
ODMOWA_LOGOWANIA, DANE_LOGOWANIA = re.compile(WZORZEC_ZLEGO_LOGOWANIA, re.I), re.compile(_DANE_LOGOWANIA, re.I)
JS_CECHY_HASLA = """function(){
  const e = this, a = n => (e.getAttribute && e.getAttribute(n)) || '';
  const ml = parseInt(a('maxlength'), 10), mnl = parseInt(a('minlength'), 10);
  const s = getComputedStyle(e), r = e.getBoundingClientRect();
  return {
    autocomplete: a('autocomplete').toLowerCase(),
    name: a('name'),
    placeholder: a('placeholder'),
    id: a('id'),
    minlength: Number.isFinite(mnl) && mnl > 0 ? mnl : null,
    maxlength: Number.isFinite(ml) && ml > 0 ? ml : null,
    pattern: a('pattern') || '',
    disabled: !!e.disabled,
    readonly: !!e.readOnly,
    widoczne: s.visibility !== 'hidden' && s.display !== 'none' && parseFloat(s.opacity || '1') > 0.05
              && r.width > 1 && r.height > 1,
  };
}"""
JS_PASUJE_WZORZEC = """function(v){
  const p = this.getAttribute && this.getAttribute('pattern');
  if (!p) return true;
  try { return new RegExp('^(?:' + p + ')$', 'u').test(v); } catch (_) {
    try { return new RegExp('^(?:' + p + ')$').test(v); } catch (_) { return true; }
  }
}"""
JS_NA_SRODEK = "function(){ this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'}); }"
JS_ZASLONA = """function(){ const e = this.nodeType === 1 ? this : (this.element || this.parentElement);
  return e ? {tag: (e.tagName || '').toLowerCase(), tekst: String(e.innerText || '').slice(0, 200)} : null; }"""
# Zmiany DOM od założenia obserwatora (odizolowany świat: strona go nie widzi): czas ciszy w ms i liczba zmian;
# `nowy` = pierwszy odczyt w tym dokumencie (po przejściu na nową stronę)
JS_CISZA = """function(zeruj){
  let s = globalThis.__jarvoCisza;
  if (!s || s.d !== document) {
    s = globalThis.__jarvoCisza = {d: document, t: performance.now(), n: 0, nowy: true};
    new MutationObserver(m => { s.t = performance.now(); s.n += m.length; }).observe(document,
      {subtree: true, childList: true, attributes: true, characterData: true});
  }
  const w = {cisza: performance.now() - s.t, n: s.n, nowy: s.nowy, stan: document.readyState};
  s.nowy = false;
  if (zeruj) s.n = 0;
  return w;
}"""
# Czy tekst jest na stronie (ramka): innerText, czyli tylko to, co strona rysuje; bez wielkości liter i nadmiarowych
# spacji. Odizolowany świat, więc strona nie podmieni funkcji.
JS_JEST_TEKST = """function(t){
  const n = s => String(s || '').toLowerCase().replace(/\\s+/g, ' ').trim();
  const b = document.body;
  return b ? n(b.innerText).includes(n(t)) : false;
}"""
# Wzorzec (składnia wspólna Pythona i JS, bez wielkości liter) w tekście ramki: Sterownik.jest_wzorzec
JS_JEST_WZORZEC = """function(w){
  const b = document.body;
  return b ? new RegExp(w, 'i').test(String(b.innerText || '').replace(/\\s+/g, ' ')) : false;
}"""


class BladSterownika(RuntimeError):
    def __init__(self, kod: str, tekst: str, **dane: Any):
        super().__init__(tekst)
        self.kod, self.tekst, self.dane = kod, tekst, dane


def _wynik(tekst: str, **sc: Any) -> dict:
    return {"content": [{"type": "text", "text": tekst}], "structuredContent": {"ok": True, "message": tekst, **sc},
            "isError": False}


def _blad(kod: str, tekst: str, **sc: Any) -> dict:
    return {"content": [{"type": "text", "text": tekst}], "isError": True,
            "structuredContent": {"ok": False, "code": kod, "message": tekst, **sc}}


KOLOR_MASKI_HASLA = (32, 32, 32)
POWOD_ZRZUTU_HASLA = ("Zrzut ekranu pominięty, ponieważ na stronie może być widoczne hasło z sejfu "
                      "i nie udało się ustalić prostokąta pola do zamazania.")
JS_JAWNE_HASLA = """(hasla) => {
  const wynik = {prostokaty: [], niepewne: false};
  if (!Array.isArray(hasla) || !hasla.length) return wynik;
  const odw = new Set();
  const sprawdz = (root) => {
    if (!root || odw.has(root)) return;
    odw.add(root);
    const lista = root.querySelectorAll ? root.querySelectorAll('*') : [];
    for (const el of lista) {
      if (el.shadowRoot) sprawdz(el.shadowRoot);
      const tag = (el.tagName || '').toUpperCase();
      const jestInput = tag === 'INPUT';
      if (!(jestInput || tag === 'TEXTAREA' || el.isContentEditable)) continue;
      if (jestInput) {
        const typ = (el.type || 'text').toLowerCase();
        if (typ === 'password' || typ === 'hidden') continue;
      }
      const val = (jestInput || tag === 'TEXTAREA') ? String(el.value || '')
        : String(el.innerText || el.textContent || '');
      if (!val || !hasla.some((h) => h && val.includes(h))) continue;
      const st = getComputedStyle(el);
      if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) continue;
      const sec = (st.webkitTextSecurity || st.getPropertyValue('-webkit-text-security') || '').toLowerCase();
      if (sec === 'disc' || sec === 'circle' || sec === 'square') continue;
      const r = el.getBoundingClientRect();
      if (!r || !isFinite(r.left) || !isFinite(r.top) || !isFinite(r.width) || !isFinite(r.height)) {
        wynik.niepewne = true;
        continue;
      }
      if (r.width <= 0 || r.height <= 0) {
        if (el.offsetWidth > 0 || el.offsetHeight > 0) wynik.niepewne = true;
        continue;
      }
      wynik.prostokaty.push([r.left, r.top, r.width, r.height]);
    }
  };
  sprawdz(document);
  return wynik;
}"""


def _chunk_png(typ: bytes, tresc: bytes) -> bytes:
    return struct.pack(">I", len(tresc)) + typ + tresc + struct.pack(">I", zlib.crc32(typ + tresc) & 0xFFFFFFFF)


def zamaz_prostokaty_png(dane: bytes, prostokaty: list[tuple[int, int, int, int]],
                         kolor: tuple[int, int, int] = KOLOR_MASKI_HASLA) -> bytes | None:
    """Zamazuje podane prostokąty `(x, y, w, h)` na 8-bitowym nieprzeplatanym PNG RGB/RGBA jednolitym kolorem,
    pozostawiając resztę pikseli bez zmian; zwraca None dla nieobsługiwanego lub uszkodzonego PNG."""
    if dane[:8] != b"\x89PNG\r\n\x1a\n":
        return None
    ihdr = None
    idaty: list[bytes] = []
    pos = 8
    dl_calosci = len(dane)
    while pos + 12 <= dl_calosci:
        dl = struct.unpack(">I", dane[pos:pos + 4])[0]
        typ = dane[pos + 4:pos + 8]
        koniec = pos + 8 + dl
        if koniec + 4 > dl_calosci:
            return None
        tresc = dane[pos + 8:koniec]
        pos = koniec + 4
        if typ == b"IHDR":
            ihdr = tresc
        elif typ == b"IDAT":
            idaty.append(tresc)
        elif typ == b"IEND":
            break
    if ihdr is None or len(ihdr) != 13 or not idaty:
        return None
    szer, wys, glebia, typ_koloru, kompresja, filtr, przeplot = struct.unpack(">IIBBBBB", ihdr)
    if szer <= 0 or wys <= 0 or glebia != 8 or typ_koloru not in (2, 6) or kompresja != 0 or filtr != 0 or przeplot != 0:
        return None
    przyciete = []
    for x, y, w, h in prostokaty:
        x0, y0 = max(0, int(x)), max(0, int(y))
        x1, y1 = min(szer, int(x + w)), min(wys, int(y + h))
        if x1 > x0 and y1 > y0:
            przyciete.append((x0, y0, x1, y1))
    if not przyciete:
        return dane
    bpp = 3 if typ_koloru == 2 else 4
    krok = szer * bpp
    try:
        surowe = zlib.decompress(b"".join(idaty))
    except zlib.error:
        return None
    if len(surowe) != wys * (1 + krok):
        return None
    wiersze: list[bytearray] = []
    poprz = bytes(krok)
    for y in range(wys):
        start_w = y * (1 + krok)
        ft = surowe[start_w]
        wiersz = bytearray(surowe[start_w + 1:start_w + 1 + krok])
        if ft == 0:
            pass
        elif ft == 1:
            for i in range(bpp, krok):
                wiersz[i] = (wiersz[i] + wiersz[i - bpp]) & 0xFF
        elif ft == 2:
            for i in range(krok):
                wiersz[i] = (wiersz[i] + poprz[i]) & 0xFF
        elif ft == 3:
            for i in range(bpp):
                wiersz[i] = (wiersz[i] + (poprz[i] >> 1)) & 0xFF
            for i in range(bpp, krok):
                wiersz[i] = (wiersz[i] + ((wiersz[i - bpp] + poprz[i]) >> 1)) & 0xFF
        elif ft == 4:
            for i in range(bpp):
                wiersz[i] = (wiersz[i] + poprz[i]) & 0xFF
            for i in range(bpp, krok):
                a, b, c = wiersz[i - bpp], poprz[i], poprz[i - bpp]
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                wiersz[i] = (wiersz[i] + pred) & 0xFF
        else:
            return None
        wiersze.append(wiersz)
        poprz = wiersz
    piksel = bytes(kolor) if bpp == 3 else bytes((*kolor, 255))
    for x0, y0, x1, y1 in przyciete:
        pas = piksel * (x1 - x0)
        od_b, do_b = x0 * bpp, x1 * bpp
        for yy in range(y0, y1):
            wiersze[yy][od_b:do_b] = pas
    blok = b"".join(b"\x00" + bytes(w) for w in wiersze)
    return b"\x89PNG\r\n\x1a\n" + _chunk_png(b"IHDR", ihdr) + _chunk_png(b"IDAT", zlib.compress(blok, 1)) + _chunk_png(b"IEND", b"")


def _rozmiar_png(dane: bytes) -> tuple[int, int]:
    if dane[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", dane[16:24])
    return 0, 0


def _napis(tekst) -> str:
    """Nazwa z drzewa dostępności bez nadmiarowych spacji (etykieta <label> kończy się spacją)."""
    return " ".join(str(tekst or "").split())


_CIAG_KARTY = re.compile(r"(?<!\d)\d(?:[ -]?\d){12,18}(?!\d)")
UKRYTA_KARTA = "•••• (karta)"
UKRYTE_HASLO = "•••• (hasło z sejfu)"


def _luhn(cyfry: str) -> bool:
    suma = 0
    for i, c in enumerate(reversed(cyfry)):
        d = int(c) * (2 if i % 2 else 1)
        suma += d - 9 if d > 9 else d
    return suma % 10 == 0


def bez_numeru_karty(tekst: str) -> str:
    """Tekst migawki bez numerów kart (13 do 19 cyfr z sumą Luhna, także w grupach): pole bez etykiety „numer karty”
    albo napis obok pola nie wyda numeru agentowi (12.12 przegląd)."""
    if len(tekst) < 13 or not any(c.isdigit() for c in tekst):
        return tekst
    return _CIAG_KARTY.sub(lambda m: UKRYTA_KARTA if _luhn(re.sub(r"\D", "", m[0])) else m[0], tekst)


def adres_z_paska(tekst: str) -> str | None:
    """Adres, pod który przechodzi pasek adresu: http(s) bez zmian, sam serwer z https://, tekst bez adresu jako
    wyszukiwanie; inne schematy (javascript:, file:, chrome:, data:…) None."""
    t = " ".join(str(tekst or "").split())
    if not t:
        return None
    schemat = re.match(r"^([a-z][a-z0-9+.-]*):(?!\d)", t, re.I)
    if schemat:
        return t if schemat.group(1).lower() in ("http", "https") and urlsplit(t).netloc else None
    if " " not in t and re.match(r"^(?:localhost|\[[0-9a-f:]+\]|[^\s/?#]+\.[^\s/?#]+)(?::\d+)?(?:[/?#].*)?$", t, re.I):
        return "https://" + t
    return WYSZUKIWARKA + quote_plus(t)


def rola_zasad(rola_cdp: str, typ: str = "") -> str:
    """Rola z drzewa dostępności Chromium w słowniku zasad; pole typu password to `password text`."""
    r = (rola_cdp or "").strip().lower()
    if r in ("textbox", "searchbox", "textfield") and typ == "password":
        return "password text"
    return ROLE.get(r, r)


def marki_chromium(pelna: str, marka: str | None = None) -> tuple[list[dict], list[dict]]:
    """(brands, fullVersionList) navigator.userAgentData tak, jak liczy je Chromium tej wersji: marka-zmyłka (GREASE)
    i jej wersja z wersji głównej, „Chromium” i `marka` („Google Chrome” w Chrome stable; bez niej Chromium bez marki,
    np. Chrome for Testing), kolejność z wersji głównej (components/embedder_support/user_agent_utils.cc,
    GenerateBrandVersionList; sprawdzone na CfT 157 i 158 i na Chrome 158 w tle bez nadpisania)."""
    glowna = int(pelna.split(".")[0] or 0)
    znaki = (" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_")
    zmylka, wersja = f"Not{znaki[glowna % 11]}A{znaki[(glowna + 1) % 11]}Brand", ("8", "99", "24")[glowna % 3]
    zmylka_t, chromium = (zmylka, wersja, wersja + ".0.0.0"), ("Chromium", str(glowna), pelna)
    if marka:
        kolejnosc = ((0, 1, 2), (0, 2, 1), (1, 0, 2), (1, 2, 0), (2, 0, 1), (2, 1, 0))[glowna % 6]
        kolej: list = [None] * 3
        for miejsce, wpis in zip(kolejnosc, (zmylka_t, chromium, (marka, str(glowna), pelna))):
            kolej[miejsce] = wpis
    else:
        kolej = [chromium, zmylka_t] if glowna % 2 else [zmylka_t, chromium]
    return [{"brand": m, "version": w} for m, w, _ in kolej], [{"brand": m, "version": p} for m, _, p in kolej]


def droga_myszy(a: tuple[float, float], b: tuple[float, float],
                los: random.Random = _LOS) -> list[tuple[float, float, float]]:
    """Ruch kursora z punktu a do b jak ręką: łuk (krzywa Béziera z punktem kontrolnym z boku prostej), ruszanie
    i hamowanie (smoothstep), drżenie poniżej piksela poza celem, razem 0,12 do 0,37 s; ostatni punkt to dokładnie b.
    Lista (x, y, przerwa w s przed zdarzeniem). Bez tej drogi kursor skakał wprost na element i wciskał po 3 ms,
    a z takiego wejścia antyboty (Turnstile, DataDome) poznają automat mimo zdarzeń z isTrusted."""
    (x0, y0), (x1, y1) = a, b
    d = math.hypot(x1 - x0, y1 - y0)
    if d < 2:
        return [(x1, y1, 0.0)]
    n = max(6, min(18, int(d / 60) + 6))
    bok = los.uniform(-0.25, 0.25) * min(d, 400)
    kx, ky = (x0 + x1) / 2 - (y1 - y0) / d * bok, (y0 + y1) / 2 + (x1 - x0) / d * bok
    czas = 0.12 + min(d, 1200) / 1200 * 0.25
    droga = []
    for i in range(1, n + 1):
        t = i / n
        s = t * t * (3 - 2 * t)
        x = (1 - s) ** 2 * x0 + 2 * (1 - s) * s * kx + s * s * x1
        y = (1 - s) ** 2 * y0 + 2 * (1 - s) * s * ky + s * s * y1
        if i < n:
            x, y = x + los.uniform(-0.8, 0.8), y + los.uniform(-0.8, 0.8)
        droga.append((round(x, 1), round(y, 1), czas / n * los.uniform(0.8, 1.2)))
    droga[-1] = (x1, y1, droga[-1][2])
    return droga


class Okno:
    """Karta przeglądarki (cel CDP typu page)."""

    def __init__(self, nr: int, target_id: str, sesja: str):
        self.nr, self.target_id, self.sesja = nr, target_id, sesja
        self.tytul = self.url = ""
        self.dialog: dict | None = None
        self.gmail_3ds: int | None = None
        self.wybor_pliku: dict | None = None        # wybór pliku otwarty przez ostatnie działanie agenta
        self.wybor_wlasciciela: dict | None = None  # ostatni wybór pliku (sesja, węzeł): wypełnia go właściciel
        self.fokus_oceniony: tuple | None = None    # (element z fokusem, czas) z ostatniej oceny zasad
        self.pasek: str | None = None               # tekst paska adresu z fokusem (None: fokus na stronie)
        self.ramki: dict[str, str] = {}             # frameId ramki z innego procesu (OOPIF) -> sesja CDP
        self.skala = 1.0                            # piksele zrzutu na piksel CSS (ostatni zrzut tej karty)
        self.rozmiar = przegladarka.EKRAN           # obszar strony w pikselach CSS
        self.zmierzone = False
        self.swiaty: dict[tuple, int] = {}          # (sesja, frameId) -> kontekst odizolowanego świata
        self.utworzone = time.monotonic()
        self.trafienia: dict[tuple, tuple] = {}     # (x, y) -> (czas, sesja, backendNodeId) z oceny zasad
        self.padniecia: list[float] = []            # chwile padnięcia procesu karty (podnoszenie, najwyżej 3 na minutę)
        self.laduje = 0.0                           # chwila startu ładowania głównej ramki (0: nie ładuje)
        self.stan: dict | None = None               # drzewo z ostatniej migawki albo paragonu: stan przed działaniem
        self.przed: dict = {}                       # liczniki sprzed działania (okna, pobrania)
        self.odmowa_logowania = False               # ostatnie działanie pokazało komunikat o złym loginie, haśle albo kodzie
        self.gotowe = threading.Event()             # przygotowanie karty skończone (_przygotuj_cel): Fetch, Page, UA
        self.wlasciciel = None                      # klucz zadania agenta, które ma tę kartę (None: wolna)
        self.byly = None                            # ostatni właściciel: po zwolnieniu wraca do tej samej karty
        self.zwolniona = 0.0                        # chwila zwolnienia (zamykamy najstarsze wolne)
        self.okno_przegl: int | None = None         # okno przeglądarki z tą kartą (Browser.getWindowForTarget)
        self.mysz: tuple[float, float] | None = None  # ostatnie położenie kursora w karcie (droga_myszy)
        self.siec: dict[str, float] = {}            # żądania fetch/XHR/dokumentu w toku (requestId -> chwila startu)
        self.niewczytane: set[tuple] = set()        # (sesja, backendNodeId) ramek niewczytanych w ostatnim odczycie


class Sterownik:
    """Narzędzia MCP sterownika na jednej przeglądarce (cdp.Przegladarka)."""

    def __init__(self, przegl: cdp.Przegladarka, *, pobrane: Path, w_tle: bool = True,
                 strona_testowa: Path | None = None, log: Callable[[str], None] | None = None,
                 wysylane: Path | None = None, marka: str | None = None, sejf_kart: Path | None = None,
                 sejf_hasel: Path | None = None):
        self.b = przegl
        self.pobrane = Path(pobrane)
        self.w_toku = self.pobrane / ".w-toku"
        # pliki, które właściciel wybiera dla strony (HQ zapisuje je tutaj): tylko z tego katalogu, nie z całego dysku
        self.wysylane = Path(wysylane) if wysylane else self.pobrane.parent / "wysylane"
        # karty płatnicze w sejfie konfiguracji (`<dane>/jarvo/konfig/karty/<nazwa>.json`): wpisuje je fill_card,
        # a wartości nie wychodzą ze sterownika (ani do agenta, ani do dziennika)
        self.sejf_kart = Path(sejf_kart) if sejf_kart else None
        self._wpisane_karty: set[str] = set()   # wartości wpisane przez fill_card (bez spacji): migawka je ukrywa
        self._wpisane_hasla: set[str] = set()   # hasła wpisane przez fill_password: migawka je ukrywa
        # hasła kont, które agent zakłada albo na które się loguje (`<dane>/jarvo/konfig/hasla/<domena>.json`):
        # generuje i wpisuje je fill_password, agent ich nie widzi, właściciel czyta je `jarvo komputer hasla`
        self.sejf_hasel = Path(sejf_hasel) if sejf_hasel else None
        self._sejf_hasel_lock = threading.Lock()
        self.w_tle = w_tle
        self.marka = marka                          # „Google Chrome” (Chrome stable) w markach nadpisania w tle
        self.strona_testowa = Path(strona_testowa) if strona_testowa else None
        self.log = log or (lambda _t: None)
        self._lock = threading.RLock()
        self._okna: dict[int, Okno] = {}
        self._po_celu: dict[str, int] = {}
        self._sesje_ramek: dict[str, tuple[int, str, str]] = {}   # sesja ramki OOPIF -> (nr okna, frameId, rodzic)
        self._nr = 0
        self._aktywne: int | None = None
        self._aktywne_wl: dict[Any, int] = {}       # zadanie agenta (klucz od wejścia) -> jego aktywna karta
        self._tworzenie = threading.Lock()          # okno_dla: jedna nowa karta naraz (bez dwóch dla jednego zadania)
        self._migawki: OrderedDict[str, dict] = OrderedDict()
        self._pobrania: dict[str, dict] = {}
        self._pobrania_start = 0                    # pobrań rozpoczętych (paragon: działanie zaczęło pobieranie)
        self.statystyki = {"pobrane": 0, "odrzucone": 0, "nawigacje_zablokowane": 0, "wejscie_wlasciciela": 0}
        self._nowe_okno = threading.Condition(self._lock)
        self._zawracane: set[str | None] = set()    # sesje, które _zawroc właśnie cofa na pustą stronę
        self.ua: str | None = None
        self.produkt = ""                           # Browser.getVersion: nazwa i pełna wersja przeglądarki
        # podgląd (Page.startScreencast): karta, ostatnia klatka i jej numer, czas ostatniego pytania, limit klatek
        # na sekundę, chwila ostatniego potwierdzenia klatki (monotonic), tryb (screencast albo zrzuty ruchomej
        # strony), czasy ostatnich klatek screencastu, ostatni zrzut, jego chwila i chwila ostatniej zmiany obrazu
        self._podglad: dict[str, Any] = {"okno": None, "klatka": None, "nr": 0, "pytanie": 0.0,
                                         "jakosc": PODGLAD_JAKOSC, "maks": PODGLAD_MAKS, "klatki": PODGLAD_KLATKI,
                                         "potwierdzenie": 0.0, "tryb": "screencast", "ruch": [], "zrzut": None,
                                         "zrzut_czas": 0.0, "spokoj": 0.0}
        self._podglad_zmiana = threading.Condition()

    # ------------------------------------------------------------------ przygotowanie

    def start(self) -> None:
        self.w_toku.mkdir(parents=True, exist_ok=True)
        self.b.sluchaj(self._zdarzenie)
        wersja = self.b.wyslij("Browser.getVersion")
        self.ua = str(wersja.get("userAgent") or "")
        self.produkt = str(wersja.get("product") or "")
        self.b.wyslij("Target.setDiscoverTargets", {"discover": True})
        self.b.wyslij("Browser.setDownloadBehavior", {"behavior": "allowAndName", "downloadPath": str(self.w_toku),
                                                      "eventsEnabled": True})
        for nazwa in UPRAWNIENIA_ODMOWA:
            try:
                self.b.wyslij("Browser.setPermission", {"permission": {"name": nazwa}, "setting": "denied"}, czas=5)
            except cdp.BladCDP:
                pass                                 # nazwy nieznane tej wersji przeglądarki
        self.b.wyslij("Target.setAutoAttach", {"autoAttach": True, "waitForDebuggerOnStart": True, "flatten": True})
        koniec = time.monotonic() + 10
        with self._lock:
            while not self._okna and time.monotonic() < koniec:
                self._nowe_okno.wait(0.2)

    def _wzorce_fetch(self) -> list[dict]:
        wzorce = [{"urlPattern": "file://*"}]
        if self.strona_testowa is not None:
            wzorce += [{"urlPattern": w} for w in WZORCE_TESTOWE]
        return wzorce

    def _ua_bez_headless(self) -> dict:
        """User-agent przeglądarki w tle bez „HeadlessChrome” razem z podpowiedziami klienta (navigator.userAgentData,
        nagłówki Sec-CH-UA): sama zmiana napisu zostawiała pustą listę marek, a to tak samo zdradza automat. Marki
        jak w tej wersji przeglądarki z oknem (marki_chromium), a nie stała lista sprzed wersji."""
        ua = self.ua.replace("HeadlessChrome", "Chrome")
        wersja = re.search(r"Chrome/([\d.]+)", self.produkt or ua)
        pelna = wersja.group(1) if wersja else "0.0.0.0"
        system = {"win32": "Windows", "darwin": "macOS"}.get(sys.platform, "Linux")
        marki, pelne = marki_chromium(pelna, self.marka)
        arm = platform.machine().lower() in ("arm64", "aarch64")
        return {"userAgent": ua, "acceptLanguage": "pl-PL,pl,en-US,en",
                "platform": {"Windows": "Win32", "macOS": "MacIntel"}.get(system, "Linux x86_64"),
                "userAgentMetadata": {"brands": marki, "fullVersionList": pelne, "fullVersion": pelna,
                                      "platform": system, "platformVersion": "", "architecture": "arm" if arm else "x86",
                                      "model": "", "mobile": False, "bitness": "64", "wow64": False,
                                      "formFactors": ["Desktop"]}}

    def _przygotuj_cel(self, sesja: str, info: dict, rodzic: str | None) -> None:
        """Nowy cel (karta, ramka z innego procesu): Fetch, Page, Accessibility, automatyczne podpinanie ramek
        i user-agent bez HeadlessChrome, potem wznowienie (Runtime.runIfWaitingForDebugger). Polecenia idą naraz,
        a na odpowiedzi czekamy razem najwyżej CZAS_PRZYGOTOWANIA s: Chrome for Testing odpowiada na Page.enable
        dopiero po pierwszym dokumencie karty, a cel zamknięty w trakcie (karta samotestu proxy usługi) nie odpowiada
        wcale (cdp.KoniecCelu przy odłączeniu, bez czekania). Na końcu karta jest gotowa (`Okno.gotowe`), a adres
        zakazany, który zdążyła wczytać przed Page.enable (pełny Chrome nie wstrzymuje pierwszej nawigacji karty
        z Target.createTarget do wznowienia), cofamy na pustą stronę."""
        typ = info.get("type")
        polecenia = [("Fetch.enable", {"patterns": self._wzorce_fetch()}), ("Page.enable", {}),
                     ("Page.setInterceptFileChooserDialog", {"enabled": self.w_tle}),
                     ("Accessibility.enable", {}), ("Network.enable", {}),
                     ("Target.setAutoAttach", {"autoAttach": True, "waitForDebuggerOnStart": True, "flatten": True})]
        # w tle: user-agent z flagi startu (przegladarka.user_agent) nie ma już „HeadlessChrome”, ale bez nadpisania
        # karta nie ma pełnej wersji w podpowiedziach klienta (fullVersionList pusta, rebrowser: „Cannot detect”);
        # ramka z innego procesu (Turnstile) musi mówić to samo co karta, inaczej Cloudflare odrzuca weryfikację
        if typ in ("page", "iframe") and (self.w_tle or "HeadlessChrome" in f"{self.produkt} {self.ua}"):
            polecenia.append(("Emulation.setUserAgentOverride", self._ua_bez_headless()))
        polecenia.append(("Runtime.runIfWaitingForDebugger", {}))
        oczekiwania = []
        for metoda, params in polecenia:
            try:
                oczekiwania.append(self.b.nadaj(metoda, params, sesja))
            except cdp.BladCDP:
                return
        koniec, bledy = time.monotonic() + CZAS_PRZYGOTOWANIA, []
        for o in oczekiwania:
            try:
                o.wynik(max(0.0, koniec - time.monotonic()))
            except cdp.KoniecCelu:
                return                                   # cel zamknięty w trakcie: nie ma czego przygotować
            except cdp.BladCDP as e:
                bledy.append(f"{o.metoda}: {e.tekst[:120]}")
        if bledy:
            self.log(f"sterownik: przygotowanie celu {typ}: {'; '.join(bledy)}")
        okno = self._okno_sesji(sesja) if typ == "page" and rodzic is None else None
        if okno is None:
            return
        with self._lock:
            okno.gotowe.set()
            self._nowe_okno.notify_all()
        if okno.url.lower().startswith(SCHEMATY_ZAKAZANE):
            self._zawroc(sesja, okno.url)

    # ------------------------------------------------------------------ zdarzenia CDP

    def _zdarzenie(self, metoda: str, p: dict, sesja: str | None) -> None:
        if metoda == "Target.attachedToTarget":
            self._dolaczony(p, sesja)
        elif metoda == "Target.detachedFromTarget":
            self._odlaczony(p.get("sessionId"))
        elif metoda == "Target.targetInfoChanged":
            info = p.get("targetInfo") or {}
            url = str(info.get("url") or "")
            with self._lock:
                okno = self._okna.get(self._po_celu.get(info.get("targetId"), -1))
                if okno is not None:
                    okno.tytul, okno.url = str(info.get("title") or ""), url
            if okno is not None and url.lower().startswith(SCHEMATY_ZAKAZANE):
                # zdarzenie przeglądarki, niezależne od Page.enable karty: dokument wczytany, zanim karta była
                # przygotowana, nie daje zdarzeń Page.*, a zmiana celu przychodzi zawsze
                threading.Thread(target=self._zawroc, args=(okno.sesja, url), daemon=True).start()
        elif metoda == "Page.javascriptDialogOpening":
            okno = self._okno_sesji(sesja)
            if okno is not None:
                okno.dialog = {"typ": str(p.get("type") or "alert"), "wiadomosc": str(p.get("message") or ""),
                               "domyslny": str(p.get("defaultPrompt") or ""), "tekst": None, "sesja": sesja}
        elif metoda == "Page.javascriptDialogClosed":
            okno = self._okno_sesji(sesja)
            if okno is not None:
                okno.dialog = None
        elif metoda == "Page.fileChooserOpened":
            okno = self._okno_sesji(sesja)
            if okno is not None:
                okno.wybor_pliku = {"tryb": p.get("mode"), "czas": time.time()}
                okno.wybor_wlasciciela = {"tryb": p.get("mode"), "czas": time.monotonic(), "sesja": sesja,
                                          "wezel": p.get("backendNodeId")}
                self.log("sterownik: strona otworzyła wybór pliku (robi go właściciel)")
        elif metoda == "Page.screencastFrame":
            self._klatka(p, sesja)
        elif metoda in ("Page.frameStartedNavigating", "Page.frameNavigated"):
            url = str(p.get("url") or (p.get("frame") or {}).get("url") or "")
            if metoda == "Page.frameNavigated":       # nowy dokument: stary odizolowany świat już nie istnieje
                okno = self._okno_sesji(sesja)
                if okno is not None:
                    ramka = (p.get("frame") or {}).get("id")
                    okno.swiaty.pop((sesja, ramka), None)
                    if okno.sesja == sesja and not (p.get("frame") or {}).get("parentId"):
                        okno.pasek = None              # nowa strona w karcie: fokus na stronie, nie w pasku
            elif "samedocument" not in str(p.get("navigationType") or "").lower():
                self._ladowanie(sesja, p.get("frameId"), True)   # przejście na nowy dokument: strona się ładuje
            if url.lower().startswith(SCHEMATY_ZAKAZANE):
                threading.Thread(target=self._zawroc, args=(sesja, url), daemon=True).start()
        elif metoda in ("Page.frameStartedLoading", "Page.frameStoppedLoading"):
            self._ladowanie(sesja, p.get("frameId"), metoda == "Page.frameStartedLoading")
        elif metoda == "Runtime.executionContextsCleared":
            okno = self._okno_sesji(sesja)
            if okno is not None:
                for klucz in [k for k in okno.swiaty if k[0] == sesja]:
                    okno.swiaty.pop(klucz, None)
        elif metoda == "Fetch.requestPaused":
            threading.Thread(target=self._zadanie_fetch, args=(p, sesja), daemon=True).start()
        elif metoda == "Network.requestWillBeSent":
            if p.get("type") in TYPY_SIECI:
                okno = self._okno_sesji(sesja)
                if okno is not None:
                    if len(okno.siec) > 500:               # zgubione końce żądań: najstarsze precz
                        for k in sorted(okno.siec, key=okno.siec.get)[:250]:
                            okno.siec.pop(k, None)
                    # requestId bez sesji: dokument ramki z innego procesu zaczyna się w sesji karty, a kończy w sesji
                    # ramki (inaczej czekalibyśmy na niego do limitu po każdym przejściu ze Stripe w ramce)
                    okno.siec[str(p.get("requestId"))] = time.monotonic()
        elif metoda in ("Network.loadingFinished", "Network.loadingFailed"):
            okno = self._okno_sesji(sesja)
            if okno is not None:
                okno.siec.pop(str(p.get("requestId")), None)
        elif metoda == "Browser.downloadWillBegin":
            self._pobranie_start(p)
        elif metoda == "Browser.downloadProgress":
            self._pobranie_postep(p)
        elif metoda in ("Inspector.targetCrashed", "Target.targetCrashed"):
            with self._lock:
                okno = (self._okno_sesji(sesja) if metoda == "Inspector.targetCrashed"
                        else self._okna.get(self._po_celu.get(p.get("targetId"), -1)))
            if okno is None:
                self.log("sterownik: karta przeglądarki padła")
                return
            threading.Thread(target=self._podnies, args=(okno,), daemon=True).start()

    def _ladowanie(self, sesja: str | None, ramka, start: bool) -> None:
        """Ładowanie głównej ramki karty (frameId głównej ramki = targetId karty): po działaniu sterownik czeka na
        jego koniec, zanim porówna stronę."""
        okno = self._okno_sesji(sesja)
        if okno is not None and ramka == okno.target_id:
            okno.laduje = time.monotonic() if start else 0.0

    def _dolaczony(self, p: dict, rodzic: str | None) -> None:
        info, sesja = p.get("targetInfo") or {}, p.get("sessionId")
        typ = info.get("type")
        if not sesja:
            return
        if typ == "page" and rodzic is None:
            url = str(info.get("url") or "")
            if url.startswith(("devtools:", "chrome-extension:")):
                return
            with self._lock:
                self._nr += 1
                okno = Okno(self._nr, info.get("targetId"), sesja)
                okno.tytul, okno.url = str(info.get("title") or ""), url
                self._okna[okno.nr] = okno
                self._po_celu[okno.target_id] = okno.nr
                self._aktywne = okno.nr
                # okno otwarte przez stronę (window.open, link z target=_blank) należy do zadania tamtej strony
                # i staje się jego aktywną kartą, jak dotąd aktywną kartą przeglądarki
                otwierajaca = self._okna.get(self._po_celu.get(str(info.get("openerId") or ""), -1))
                if otwierajaca is not None and otwierajaca.wlasciciel is not None:
                    self._przypisz(okno, otwierajaca.wlasciciel)
                self._nowe_okno.notify_all()
        elif typ == "iframe":
            with self._lock:
                okno = self._okno_sesji(rodzic)
                if okno is not None:
                    okno.ramki[str(info.get("targetId"))] = sesja
                    self._sesje_ramek[sesja] = (okno.nr, str(info.get("targetId")), rodzic)
        elif typ not in ("page",):
            threading.Thread(target=self._pusc, args=(sesja,), daemon=True).start()   # workery: tylko wznowić
            return
        threading.Thread(target=self._przygotuj_cel, args=(sesja, info, rodzic), daemon=True).start()

    def _podnies(self, okno: Okno) -> None:
        """Proces karty padł (Windows arm64 z przeglądarką x64 w emulacji: renderer czasem pada przy starcie strony,
        CI natywnie WARM): karta zostaje martwa, a polecenia do niej czekają do limitu. Wczytujemy ją jeszcze raz
        (nowy proces renderera), najwyżej PODNIESIENIA razy na minutę; jedno padnięcie daje kilka zdarzeń
        (Inspector i Target), więc te z ostatnich 2 s liczą się raz."""
        teraz = time.monotonic()
        with self._lock:
            if okno.padniecia and teraz - okno.padniecia[-1] < 2.0:
                return
            okno.padniecia = [t for t in okno.padniecia if teraz - t < 60] + [teraz]
            ile = len(okno.padniecia)
        if ile > PODNIESIENIA:
            self.log(f"sterownik: karta {okno.nr} padła {ile} razy w minutę, zostawiam ją (adres: {okno.url[:120]})")
            return
        self.log(f"sterownik: karta {okno.nr} padła, wczytuję ją ponownie ({ile}/{PODNIESIENIA})")
        time.sleep(0.5)
        try:
            self.b.wyslij("Page.reload", {}, okno.sesja, czas=20)
        except cdp.BladCDP as e:
            self.log(f"sterownik: ponowne wczytanie karty {okno.nr}: {e.tekst[:120]}")

    def _pusc(self, sesja: str) -> None:
        try:
            self.b.wyslij("Runtime.runIfWaitingForDebugger", {}, sesja, czas=5)
        except cdp.BladCDP:
            pass

    def _odlaczony(self, sesja: str | None) -> None:
        """Koniec sesji karty albo ramki z innego procesu. Ramki w odłączonej ramce (okno 3-D Secure banku w ramce
        płatności) i ramki zamkniętej karty odchodzą razem z nią: Chrome nie odłącza ich osobno, bo sesji, przez którą
        by to zgłosił, już nie ma, a ich martwe sesje zostawały w karcie (każda migawka pytała je na próżno, a po
        MAKS_RAMEK takich nowe ramki wypadały z migawki)."""
        with self._lock:
            if sesja in self._sesje_ramek:
                odchodza = [sesja]
                while odchodza:
                    s = odchodza.pop()
                    nr, ramka, _ = self._sesje_ramek.pop(s)
                    if nr in self._okna:
                        self._okna[nr].ramki.pop(ramka, None)
                    odchodza += [d for d, (_, _, rodzic) in self._sesje_ramek.items() if rodzic == s]
                return
            for nr, okno in list(self._okna.items()):
                if okno.sesja == sesja:
                    del self._okna[nr]
                    self._po_celu.pop(okno.target_id, None)
                    for s in [s for s, (n, _, _) in self._sesje_ramek.items() if n == nr]:
                        del self._sesje_ramek[s]
                    if self._aktywne == nr:
                        self._aktywne = max(self._okna, default=None)
                    wl = okno.wlasciciel
                    if wl is not None and self._aktywne_wl.get(wl) == nr:
                        zostaja = [o.nr for o in self._okna.values() if o.wlasciciel == wl]
                        if zostaja:
                            self._aktywne_wl[wl] = max(zostaja)
                        else:
                            self._aktywne_wl.pop(wl, None)

    def _okno_sesji(self, sesja: str | None) -> Okno | None:
        with self._lock:
            for okno in self._okna.values():
                if okno.sesja == sesja:
                    return okno
            if sesja in self._sesje_ramek:
                return self._okna.get(self._sesje_ramek[sesja][0])
        return None

    def _zawroc(self, sesja: str | None, url: str) -> None:
        """Adres spoza http(s) w karcie (file:, chrome:, devtools:, view-source:): z powrotem na pustą stronę. Jedną
        nawigację zgłasza kilka zdarzeń (start nawigacji, zmiana celu), więc cofanie w toku dla sesji wystarcza."""
        with self._lock:
            if sesja in self._zawracane:
                return
            self._zawracane.add(sesja)
        try:
            self.statystyki["nawigacje_zablokowane"] += 1
            self.log(f"sterownik: zablokowany adres {url.split(':', 1)[0]}: w karcie")
            self.b.wyslij("Page.navigate", {"url": "about:blank"}, sesja, czas=10)
        except cdp.BladCDP:
            pass
        finally:
            with self._lock:
                self._zawracane.discard(sesja)

    def _zadanie_fetch(self, p: dict, sesja: str | None) -> None:
        ident, url = p.get("requestId"), str((p.get("request") or {}).get("url") or "")
        try:
            if url.lower().startswith("file:"):
                self.statystyki["nawigacje_zablokowane"] += 1
                self.b.wyslij("Fetch.failRequest", {"requestId": ident, "errorReason": "BlockedByClient"}, sesja)
                return
            if self.strona_testowa is not None and DOMENA_TESTOWA.match(url):
                kod, naglowki, tresc = self._plik_testowy(url)
                self.b.wyslij("Fetch.fulfillRequest", {
                    "requestId": ident, "responseCode": kod, "body": base64.b64encode(tresc).decode("ascii"),
                    "responseHeaders": [{"name": k, "value": v} for k, v in naglowki.items()]}, sesja)
                return
            self.b.wyslij("Fetch.continueRequest", {"requestId": ident}, sesja)
        except (cdp.KoniecPrzegladarki, cdp.KoniecCelu):
            pass
        except cdp.BladCDP as e:                  # wstrzymane żądanie bez odpowiedzi trzyma nawigację karty
            self.log(f"sterownik: żądanie {re.sub(r'[?#].*$', '', url)[:120]}: {e.tekst[:120]}")

    def _plik_testowy(self, url: str) -> tuple[int, dict, bytes]:
        """Plik strony testowej z katalogu; `pobierz/<nazwa>` to załącznik do pobrania o tej nazwie."""
        sciezka = re.sub(r"[?#].*$", "", DOMENA_TESTOWA.sub("", url)) or "index.html"
        bez_pamieci = {"Cache-Control": "no-store"}
        if sciezka.startswith("pobierz/"):
            nazwa = re.sub(r"[^A-Za-z0-9._-]", "_", sciezka.split("/", 1)[1])[:80] or "plik"
            return 200, {"Content-Type": "application/octet-stream", **bez_pamieci,
                         "Content-Disposition": f'attachment; filename="{nazwa}"'}, b"plik testowy Jarvo\n"
        if sciezka.endswith("/"):
            sciezka += "index.html"
        cel = (self.strona_testowa / sciezka).resolve()
        baza = self.strona_testowa.resolve()
        if baza not in cel.parents or not cel.is_file():
            return 404, {"Content-Type": "text/plain; charset=utf-8", **bez_pamieci}, b"nie ma"
        typ = mimetypes.guess_type(cel.name)[0] or "application/octet-stream"
        if typ.startswith("text/") or typ in ("application/javascript", "application/json"):
            typ += "; charset=utf-8"
        return 200, {"Content-Type": typ, **bez_pamieci}, cel.read_bytes()

    # --- pobrane pliki

    def _pobranie_start(self, p: dict) -> None:
        guid, nazwa = str(p.get("guid") or ""), str(p.get("suggestedFilename") or "pobrany-plik")
        self._pobrania_start += 1
        for okno in self.okna():
            okno.laduje = 0.0                        # przejście zamienione w pobieranie: nowej strony nie będzie
        if przegladarka.wykonywalny(nazwa):
            self._pobrania[guid] = {"nazwa": nazwa, "odrzucone": True}
            self.statystyki["odrzucone"] += 1
            self.log(f"sterownik: pobranie odrzucone (plik wykonywalny .{przegladarka.rozszerzenie(nazwa)})")
            try:
                self.b.wyslij("Browser.cancelDownload", {"guid": guid}, czas=5)
            except cdp.BladCDP:
                pass
            return
        self._pobrania[guid] = {"nazwa": nazwa, "odrzucone": False}

    def _pobranie_postep(self, p: dict) -> None:
        guid, stan = str(p.get("guid") or ""), p.get("state")
        wpis = self._pobrania.get(guid) or {"nazwa": "pobrany-plik", "odrzucone": False}
        plik = Path(str(p.get("filePath") or (self.w_toku / guid)))
        if stan == "completed":
            cel = self.pobrane / przegladarka.bezpieczna_nazwa(wpis["nazwa"], self.pobrane)
            if wpis["odrzucone"] or przegladarka.wykonywalny(wpis["nazwa"]) or przegladarka.wykonywalny(cel.name):
                try:
                    plik.unlink()
                except OSError:
                    pass
                return
            try:
                os.replace(plik, cel)
                self.statystyki["pobrane"] += 1
                self.log(f"sterownik: pobrany plik zapisany ({cel.name})")
            except OSError as e:
                self.log(f"sterownik: nie przeniosłem pobranego pliku ({e.strerror or e})")
            self._pobrania.pop(guid, None)
        elif stan == "canceled":
            self._pobrania.pop(guid, None)
            try:
                plik.unlink()
            except OSError:
                pass

    # ------------------------------------------------------------------ pomoc: okna, światy, węzły

    @property
    def pid(self) -> int | None:
        return self.b.pid

    def okna(self) -> list[Okno]:
        with self._lock:
            return sorted(self._okna.values(), key=lambda o: o.nr)

    def okno(self, nr) -> Okno | None:
        try:
            nr = int(nr)
        except (TypeError, ValueError):
            return None
        with self._lock:
            return self._okna.get(nr)

    def aktywne_okno(self, wl=None) -> int | None:
        """Aktywna karta przeglądarki (podgląd w HQ), a z kluczem zadania `wl` aktywna karta tego zadania."""
        with self._lock:
            if wl is None:
                return self._aktywne if self._aktywne in self._okna else None
            nr = self._aktywne_wl.get(wl)
            okno = self._okna.get(nr) if nr is not None else None
            return nr if okno is not None and okno.wlasciciel == wl else None

    def nalezy(self, nr, wl) -> bool:
        """Czy karta `nr` jest kartą zadania `wl` (bez klucza: każda karta). Wolną kartę tego samego zadania (po
        ponownym połączeniu), kartę, której żadne zadanie nie miało (karta startowa, karty przywrócone po restarcie,
        otwarte przez właściciela), albo pustą zadanie bierze, wskazując ją numerem, o ile w jej oknie przeglądarki
        nie pracuje inne zadanie; wolnej karty ze stroną innego, zakończonego zadania nie dostaje."""
        okno = self.okno(nr)
        if okno is None or wl is None:
            return okno is not None
        if okno.wlasciciel != wl:
            inne = self._okna_innych(wl)
            with self._lock:
                if not (okno.wlasciciel is None and okno.gotowe.is_set() and not okno.dialog
                        and (okno.byly in (None, wl) or okno.url in PUSTE_ADRESY)
                        and okno.okno_przegl is not None and okno.okno_przegl not in inne):
                    return False
                self._przypisz(okno, wl)
        self._na_wierzch(okno)
        return True

    def _okno_przegladarki(self, okno: Okno) -> int | None:
        """Okno przeglądarki z kartą (Browser.getWindowForTarget, zapamiętane w karcie)."""
        if okno.okno_przegl is None:
            try:
                okno.okno_przegl = int(self.b.wyslij("Browser.getWindowForTarget", {"targetId": okno.target_id},
                                                     czas=5)["windowId"])
            except (cdp.BladCDP, KeyError, TypeError, ValueError):
                return None
        return okno.okno_przegl

    def _okna_innych(self, wl) -> set:
        """Okna przeglądarki, w których są karty innych zadań niż `wl` (tam zadanie `wl` karty nie bierze: w jednym
        oknie na wierzchu jest jedna karta, a pełny Chrome nie liczy kart w tle)."""
        okna = self.okna()
        for o in okna:
            self._okno_przegladarki(o)
        return {o.okno_przegl for o in okna if o.wlasciciel not in (None, wl) and o.okno_przegl is not None}

    def _na_wierzch(self, okno: Okno) -> None:
        """Karta zadania na wierzchu swojego okna przeglądarki, zanim cokolwiek o niej czytamy albo w niej robimy:
        pełny Chrome nie rysuje kart w tle i nie odpowiada dla nich na drzewo dostępności (Accessibility.queryAXTree
        czekał do limitu). Widoczność karty sprawdzamy w odizolowanym świecie (strona jej nie podmieni); kartę w tle
        (np. właściciel kliknął inną kartę tego okna, przyszła nowa karta) aktywujemy. Każde zadanie ma własne okno,
        więc to nie zabiera wierzchu innemu zadaniu; podglądu HQ (aktywna karta przeglądarki) nie zmienia."""
        if not okno.dialog:                            # strona pod oknem JavaScript nie odpowiada na Runtime.evaluate
            try:
                ctx = self._swiat(okno, okno.sesja)
                w = self.b.wyslij("Runtime.evaluate", {"expression": "document.visibilityState", "contextId": ctx,
                                                       "returnByValue": True}, okno.sesja, czas=3)
                if (w.get("result") or {}).get("value") == "visible":
                    return
            except (cdp.BladCDP, BladSterownika, KeyError, TypeError):
                okno.swiaty.clear()
        try:
            self.b.wyslij("Target.activateTarget", {"targetId": okno.target_id}, czas=5)
        except cdp.BladCDP:
            pass

    def _przypisz(self, okno: Okno, wl) -> None:
        """Karta dla zadania `wl` i jego aktywna karta (pod self._lock)."""
        okno.wlasciciel = okno.byly = wl
        self._aktywne_wl[wl] = okno.nr

    def _nowa_karta(self, nowe_okno: bool = False) -> Okno | None:
        """Nowa pusta karta (w nowym oknie przeglądarki przy `nowe_okno`), na którą czekamy, aż będzie gotowa do pracy
        (_przygotuj_cel), najwyżej CZAS_NOWEJ_KARTY s; None, gdy przeglądarka jej nie dała albo karta zniknęła
        w trakcie. Adres dostaje dopiero gotowa karta (launch_app)."""
        params: dict[str, Any] = {"url": "about:blank"}
        if nowe_okno:
            params["newWindow"] = True
        przed = {o.nr for o in self.okna()}
        cel = self.b.wyslij("Target.createTarget", params).get("targetId")
        # przygotowanie nowej karty na Windows arm64 z przeglądarką x64 w emulacji trwa dłużej niż 10 s (CI
        # natywnie, WARM); karta zamknięta w trakcie znika z okien
        koniec, okno, byla = time.monotonic() + CZAS_NOWEJ_KARTY, None, False
        with self._lock:
            while time.monotonic() < koniec:
                okno = self._okna.get(self._po_celu.get(cel, -1))
                if (okno is not None and okno.gotowe.is_set()) or (okno is None and byla):
                    break
                byla = byla or okno is not None
                self._nowe_okno.wait(0.2)
        return None if okno is None or okno.nr in przed else okno

    def okno_dla(self, wl) -> int:
        """Karta zadania agenta `wl` na wierzchu swojego okna przeglądarki: jego aktywna, inna jego, jego dawna wolna,
        wolna pusta (np. karta startowa albo zaparkowana) w oknie bez kart innych zadań albo nowa karta w nowym oknie
        przeglądarki. Karty z cudzą stroną (zadanie skończone, ale strona została) nie bierze: zadanie widzi tylko to,
        co samo otworzyło."""
        nr = self.aktywne_okno(wl)
        if nr is None:
            with self._tworzenie:
                nr = self._wybierz_karte(wl)
        okno = self.okno(nr)
        if okno is not None:
            self._na_wierzch(okno)
        return nr

    def _wybierz_karte(self, wl) -> int:
        inne = self._okna_innych(wl)
        with self._lock:
            okna = list(self._okna.values())
            wybor = max((o for o in okna if o.wlasciciel == wl), key=lambda o: o.nr, default=None)
            if wybor is None:
                wolne = [o for o in okna if o.wlasciciel is None and o.gotowe.is_set() and o.okno_przegl is not None
                         and o.okno_przegl not in inne]
                wybor = max((o for o in wolne if o.byly == wl), key=lambda o: o.zwolniona, default=None) or min(
                    (o for o in wolne if o.url in PUSTE_ADRESY and not o.dialog), key=lambda o: o.nr, default=None)
            if wybor is not None:
                self._przypisz(wybor, wl)
                return wybor.nr
        okno = self._nowa_karta(nowe_okno=True)
        if okno is None:
            raise BladSterownika("okno", "przeglądarka nie otworzyła okna dla tego zadania; spróbuj znowu")
        with self._lock:
            self._przypisz(okno, wl)
        return okno.nr

    def zwolnij_okna(self, wl) -> None:
        """Koniec zadania `wl`: jego karty są wolne (zostają z jego stroną do postoju; to samo zadanie wraca do nich
        po ponownym połączeniu). Wolnych kart po zadaniach zostaje najwyżej MAKS_WOLNYCH, starsze zamykamy; kart,
        których żadne zadanie nie miało (otwartych przez właściciela), nie ruszamy, a ostatniej karty nigdy."""
        teraz = time.monotonic()
        with self._lock:
            for o in self._okna.values():
                if o.wlasciciel == wl:
                    o.wlasciciel, o.zwolniona = None, teraz
            self._aktywne_wl.pop(wl, None)
            po_zadaniach = sorted((o for o in self._okna.values() if o.wlasciciel is None and o.byly is not None),
                                  key=lambda o: o.zwolniona)
            zamknij = po_zadaniach[:max(0, len(po_zadaniach) - MAKS_WOLNYCH)][:max(0, len(self._okna) - 1)]
        for o in zamknij:
            try:
                self.b.wyslij("Target.closeTarget", {"targetId": o.target_id}, czas=5)
            except cdp.BladCDP:
                pass

    def _okno_z(self, args: dict, wymagaj: bool = True) -> Okno:
        pid = args.get("pid")
        if pid is not None and pid != self.pid:
            raise BladSterownika("pid", f"proces {pid} to nie przeglądarka Jarva (pid {self.pid})")
        nr = args.get("window_id")
        okno = self.okno(nr) if nr is not None else self.okno(self.aktywne_okno())
        if okno is None and wymagaj:
            raise BladSterownika("okno", "nie ma takiego okna przeglądarki; zrób list_windows")
        return okno

    def _swiat(self, okno: Okno, sesja: str, ramka: str | None = None) -> int:
        """Kontekst odizolowanego świata `jarvo` w ramce (strona go nie widzi i nie podmieni funkcji DOM)."""
        if ramka is None:
            drzewo = self.b.wyslij("Page.getFrameTree", {}, sesja)
            ramka = drzewo["frameTree"]["frame"]["id"]
        klucz = (sesja, ramka)
        ctx = okno.swiaty.get(klucz)
        if ctx is not None:
            return ctx
        ctx = self.b.wyslij("Page.createIsolatedWorld", {"frameId": ramka, "worldName": "jarvo-komputer",
                                                         "grantUniveralAccess": False}, sesja)["executionContextId"]
        okno.swiaty[klucz] = ctx
        return ctx

    def _obiekt(self, okno: Okno, sesja: str, wezel: int, ramka: str | None) -> str:
        """objectId węzła DOM w odizolowanym świecie jego ramki (`ramka`: frameId dokumentu węzła, None = główna
        ramka sesji)."""
        for proba in range(2):
            ctx = self._swiat(okno, sesja, ramka)
            try:
                obiekt = self.b.wyslij("DOM.resolveNode", {"backendNodeId": wezel, "executionContextId": ctx},
                                       sesja).get("object") or {}
                if obiekt.get("objectId"):
                    return obiekt["objectId"]
            except cdp.BladCDP:
                pass
            klucz = (sesja, ramka) if ramka else next((k for k in okno.swiaty if k[0] == sesja), None)
            okno.swiaty.pop(klucz, None)               # świat zniknął z nawigacją: następna próba zakłada nowy
        raise BladSterownika("wezel", "nie da się odczytać elementu (strona się zmieniła)")

    def _js(self, sesja: str, obiekt: str, funkcja: str, *argumenty, wartosc: bool = True) -> Any:
        params = {"objectId": obiekt, "functionDeclaration": funkcja, "returnByValue": wartosc,
                  "arguments": [a if isinstance(a, dict) else {"value": a} for a in argumenty]}
        wynik = self.b.wyslij("Runtime.callFunctionOn", params, sesja)
        if wynik.get("exceptionDetails"):
            raise BladSterownika("js", "błąd odczytu strony")
        return wynik["result"].get("value") if wartosc else wynik["result"]

    # ------------------------------------------------------------------ migawka (get_window_state)

    def _ramki_okna(self, okno: Okno) -> list[dict]:
        """Ramki karty: [{"sesja", "ramka" (frameId albo None dla korzenia sesji), "rodzic", "wlasciciel"}]."""
        drzewo = self.b.wyslij("Page.getFrameTree", {}, okno.sesja)["frameTree"]
        wynik = [{"sesja": okno.sesja, "ramka": drzewo["frame"]["id"], "rodzic": None, "korzen": True}]

        def zejdz(wezel, sesja, glebokosc):
            for dziecko in wezel.get("childFrames") or []:
                if len(wynik) >= MAKS_RAMEK or glebokosc > 6:
                    return
                fid = dziecko["frame"]["id"]
                wynik.append({"sesja": sesja, "ramka": fid, "rodzic": wezel["frame"]["id"], "korzen": False})
                zejdz(dziecko, sesja, glebokosc + 1)
        zejdz(drzewo, okno.sesja, 0)
        for fid, sesja in list(okno.ramki.items()):        # ramki z innych procesów (OOPIF)
            if len(wynik) >= MAKS_RAMEK:
                break
            if not any(r["ramka"] == fid for r in wynik):
                wynik.append({"sesja": sesja, "ramka": fid, "rodzic": None, "korzen": True, "oopif": True})
            else:
                for r in wynik:
                    if r["ramka"] == fid:
                        r.update(sesja=sesja, korzen=True, oopif=True)
        return wynik

    def _snapshot(self, sesja: str) -> dict:
        """DOMSnapshot sesji: backendNodeId -> {"bounds", "doc", "tag", "atr", "style", "zawartosc", "rodzic"};
        dokumenty z przewinięciem i `zaznaczone` (zaznaczone pola radio i checkbox). `rodzic` korzenia dokumentu ramki
        to jej właściciel (iframe), więc po rodzicach da się przejść z ramki do strony. Styl: obramowanie i dopełnienie
        (przesunięcie ramki) i `position`."""
        s = self.b.wyslij("DOMSnapshot.captureSnapshot", {
            "computedStyles": ["border-left-width", "border-top-width", "padding-left", "padding-top", "position"],
            "includeDOMRects": True}, sesja)
        napisy = s.get("strings") or []

        def napis(i):
            return napisy[i] if isinstance(i, int) and 0 <= i < len(napisy) else ""
        wezly, dokumenty, korzenie, zaznaczone = {}, [], [], set()
        for di, d in enumerate(s.get("documents") or []):
            n = d.get("nodes") or {}
            backend = n.get("backendNodeId") or []
            rodzice = n.get("parentIndex") or []
            korzenie.append(backend[0] if backend else None)
            zaznaczone.update(backend[i] for i in (n.get("inputChecked") or {}).get("index") or [] if i < len(backend))
            nazwy = n.get("nodeName") or []
            atrybuty = n.get("attributes") or []
            zawartosc = dict(zip((n.get("contentDocumentIndex") or {}).get("index") or [],
                                 (n.get("contentDocumentIndex") or {}).get("value") or []))
            uklad = d.get("layout") or {}
            granice = {}
            style = {}
            for li, ni in enumerate(uklad.get("nodeIndex") or []):
                if ni not in granice:
                    granice[ni] = (uklad.get("bounds") or [])[li]
                    st = (uklad.get("styles") or [])[li] if li < len(uklad.get("styles") or []) else []
                    style[ni] = [napis(x) for x in st]
            dokumenty.append({"ramka": napis(d.get("frameId")), "przewiniecie": (d.get("scrollOffsetX") or 0,
                                                                                 d.get("scrollOffsetY") or 0),
                              "url": napis(d.get("documentURL"))})
            for ni, bid in enumerate(backend):
                atr = {}
                lista = atrybuty[ni] if ni < len(atrybuty) else []
                for k in range(0, len(lista) - 1, 2):
                    atr[napis(lista[k]).lower()] = napis(lista[k + 1])
                pi = rodzice[ni] if ni < len(rodzice) else -1
                wezly[bid] = {"doc": di, "tag": napis(nazwy[ni]).lower() if ni < len(nazwy) else "", "atr": atr,
                              "bounds": granice.get(ni), "style": style.get(ni), "zawartosc": zawartosc.get(ni),
                              "rodzic": backend[pi] if isinstance(pi, int) and 0 <= pi < len(backend) else None}
        for bid, w in list(wezly.items()):
            j = w["zawartosc"]
            if j is not None and j < len(korzenie) and korzenie[j] in wezly:
                wezly[korzenie[j]]["rodzic"] = bid
        return {"wezly": wezly, "dokumenty": dokumenty, "zaznaczone": zaznaczone}

    @staticmethod
    def _px(tekst: str) -> float:
        try:
            return float(str(tekst).removesuffix("px"))
        except ValueError:
            return 0.0

    def _przesuniecia(self, okno: Okno, ramki: list[dict], snapy: dict[str, dict]) -> dict[tuple, tuple]:
        """(sesja, frameId) -> (dx, dy): przesunięcie układu dokumentu ramki do układu okna (piksele CSS)."""
        wynik: dict[tuple, tuple] = {}
        glowny = snapy[okno.sesja]
        for di, d in enumerate(glowny["dokumenty"]):
            if di == 0:
                sx, sy = d["przewiniecie"]
                wynik[(okno.sesja, d["ramka"])] = (-sx, -sy)
        # ramki z tego samego procesu: właściciel (iframe) ma contentDocumentIndex w swoim dokumencie
        for _ in range(4):
            for bid, w in glowny["wezly"].items():
                j = w.get("zawartosc")
                if j is None or j >= len(glowny["dokumenty"]):
                    continue
                rodzic = glowny["dokumenty"][w["doc"]]["ramka"]
                dziecko = glowny["dokumenty"][j]["ramka"]
                if (okno.sesja, rodzic) not in wynik or (okno.sesja, dziecko) in wynik or not w.get("bounds"):
                    continue
                px, py = wynik[(okno.sesja, rodzic)]
                st = [self._px(x) for x in (w.get("style") or [])] + [0, 0, 0, 0]
                sx, sy = glowny["dokumenty"][j]["przewiniecie"]
                wynik[(okno.sesja, dziecko)] = (px + w["bounds"][0] + st[0] + st[2] - sx,
                                                py + w["bounds"][1] + st[1] + st[3] - sy)
        # ramki z innych procesów: właściciel w dokumencie rodzica (DOM.getFrameOwner w sesji rodzica)
        for r in ramki:
            if not r.get("oopif") or r["sesja"] not in snapy:
                continue
            for sesja_rodzica, s in snapy.items():
                if sesja_rodzica == r["sesja"]:
                    continue
                try:
                    wl = self.b.wyslij("DOM.getFrameOwner", {"frameId": r["ramka"]}, sesja_rodzica, czas=5)
                except cdp.BladCDP:
                    continue
                r["wlasciciel"] = (sesja_rodzica, wl.get("backendNodeId"))
                w = s["wezly"].get(wl.get("backendNodeId"))
                if not w or not w.get("bounds"):
                    continue
                rodzic = s["dokumenty"][w["doc"]]["ramka"]
                if (sesja_rodzica, rodzic) not in wynik:
                    continue
                px, py = wynik[(sesja_rodzica, rodzic)]
                st = [self._px(x) for x in (w.get("style") or [])] + [0, 0, 0, 0]
                d0 = snapy[r["sesja"]]["dokumenty"][0] if snapy[r["sesja"]]["dokumenty"] else {"przewiniecie": (0, 0)}
                sx, sy = d0["przewiniecie"]
                wynik[(r["sesja"], d0.get("ramka") or r["ramka"])] = (px + w["bounds"][0] + st[0] + st[2] - sx,
                                                                       py + w["bounds"][1] + st[1] + st[3] - sy)
                break
        return wynik

    def _elementy(self, okno: Okno, zasloniete: bool = True) -> tuple[list[dict], dict, dict]:
        """DOM i dostępność ramki mogą pochodzić z dwóch kolejnych dokumentów. Ponawiamy tylko niespójny odczyt.
        Ramka, która nie wczytała się mimo czekania (loading=lazy, zablokowana reklama), nie wstrzymuje następnych
        odczytów, dopóki się nie wczyta: zostaje oznaczona i bez celu."""
        koniec = time.monotonic() + 1.0
        while True:
            elementy, mapa, info = self._odczytaj_elementy(okno, zasloniete)
            nowe = info["niewczytane"] - okno.niewczytane
            if not nowe or time.monotonic() >= koniec:
                okno.niewczytane = info["niewczytane"]
                info["nowe_niewczytane"] = bool(nowe)
                return elementy, mapa, info
            time.sleep(0.05)

    def _odczytaj_elementy(self, okno: Okno, zasloniete: bool) -> tuple[list[dict], dict, dict]:
        """Elementy migawki w kolejności dla agenta, mapa numer -> (sesja, backendNodeId, frameId) i podsumowanie
        {"poza": ile poza widokiem, "zasloniete": ile pominiętych, "przewiniecie": (x, y) strony, "wszystkie":
        pasek i każdy element drzewa po numerze, także przykryte (stan do paragonu)}. `zasloniete=False`: bez
        sprawdzania przykrycia (stan do paragonu go nie potrzebuje).

        Kolejność: pasek adresu (0), okna i warstwy nad treścią w widoku (`dialog`, `alertdialog`, `modal`,
        `position: fixed/sticky`: banery i okienka zgody, także gdy leżą na końcu DOM), potem elementy w widoku,
        na końcu reszta ze stanem `offscreen`. Numery: pasek, warstwy, reszta, w każdej grupie kolejność drzewa;
        nie zależą od przewinięcia ani od max_elements, więc wejście znajdzie ten sam element pod tym samym numerem
        w świeżej migawce. Element tekstowy albo interaktywny w widoku, którego środek przykrywa inny element
        (DOM.getNodeForLocation jak przy kliknięciu), w migawce się nie pokazuje: agent widzi to, co zasłania."""
        ramki = self._ramki_okna(okno)
        snapy: dict[str, dict] = {}
        for r in ramki:
            if r["sesja"] not in snapy:
                try:
                    snapy[r["sesja"]] = self._snapshot(r["sesja"])
                except cdp.BladCDP:
                    snapy[r["sesja"]] = {"wezly": {}, "dokumenty": []}
        przes = self._przesuniecia(okno, ramki, snapy)
        drzewa: dict[str, list] = {}
        wlasciciele: dict[tuple, str] = {}          # (sesja, backendNodeId iframe) -> frameId zawartości
        for r in ramki:
            try:
                params = {} if r["korzen"] else {"frameId": r["ramka"]}
                drzewa[r["ramka"]] = self.b.wyslij("Accessibility.getFullAXTree", params, r["sesja"]).get("nodes") or []
            except cdp.BladCDP:
                drzewa[r["ramka"]] = []
        sesja_ramki = {r["ramka"]: r["sesja"] for r in ramki}
        for sesja, s in snapy.items():
            for bid, w in s["wezly"].items():
                j = w.get("zawartosc")
                if j is not None and j < len(s["dokumenty"]):
                    wlasciciele[(sesja, bid)] = s["dokumenty"][j]["ramka"]
        for r in ramki:
            if "wlasciciel" in r:
                wlasciciele[r["wlasciciel"]] = r["ramka"]

        # Jeden odczyt właściciela dla przesunięcia i drzewa. Ponowne pytanie po odczycie AX
        # mogłoby doczepić nową ramkę do geometrii poprzedniego dokumentu.
        puste = {d["ramka"] for s in snapy.values() for d in s["dokumenty"] if d.get("url") in PUSTE_ADRESY}
        niewczytane: set[tuple] = set()

        sesja_wlasciciela: dict[str, tuple] = {}    # sesja ramki OOPIF -> (sesja rodzica, backendNodeId iframe)
        for (sesja_rodzica, wbid), fid in wlasciciele.items():
            if sesja_ramki.get(fid) not in (None, sesja_rodzica):
                sesja_wlasciciela[sesja_ramki[fid]] = (sesja_rodzica, wbid)

        surowe: list[dict] = []          # w kolejności drzewa: {"el", "rodzic" (pozycja), "cel", "nakladka", "prost"}
        odwiedzone_ramki: set[str] = set()
        przyklejone: dict[tuple, bool] = {}

        def prostokat(sesja: str, bid: int | None) -> tuple | None:
            """Prostokąt elementu w układzie okna (piksele CSS)."""
            w = snapy.get(sesja, {}).get("wezly", {}).get(bid) if bid is not None else None
            if not w or not w.get("bounds"):
                return None
            d = snapy[sesja]["dokumenty"][w["doc"]]
            dx, dy = przes.get((sesja, d["ramka"]), (None, None))
            if dx is None:
                return None
            x, y, sz, wy = w["bounds"]
            return x + dx, y + dy, sz, wy

        def przyklejony(sesja: str, bid: int | None) -> bool:
            """Element albo jego przodek w dokumencie ma position: fixed albo sticky (warstwa nad treścią)."""
            wezly, droga, wynik = snapy.get(sesja, {}).get("wezly", {}), [], False
            while bid is not None and len(droga) < 512:
                if (sesja, bid) in przyklejone:
                    wynik = przyklejone[(sesja, bid)]
                    break
                w = wezly.get(bid)
                if w is None:
                    break
                droga.append(bid)
                if (w.get("style") or [""] * 5)[4:5] in (["fixed"], ["sticky"]):
                    wynik = True
                    break
                bid = w.get("rodzic")
            for b in droga:
                przyklejone[(sesja, b)] = wynik
            return wynik

        nazwy_pol: dict[str, list[str]] = {}          # frameId -> nazwy pól w drzewie ramki (małymi literami)

        def nazwa_pola(ramka: str, po_id: dict, tekst: str) -> bool:
            """Czy tekst etykiety jest nazwą pola z drzewa ramki (albo jej częścią): wtedy etykieta to nazwa pola."""
            if ramka not in nazwy_pol:
                nazwy_pol[ramka] = [_napis((n.get("name") or {}).get("value")).casefold() for n in po_id.values()
                                    if not n.get("ignored")
                                    and rola_zasad(str((n.get("role") or {}).get("value") or "")) in
                                    INTERAKTYWNE | POLA_CZASU]
            szukany = tekst.casefold()
            return any(szukany in n for n in nazwy_pol[ramka])

        def etykieta_zaznaczona(sesja: str, bid: int | None) -> bool:
            """Pole wyboru etykiety `bid` jest zaznaczone: pole z jej `for` albo, bez `for`, pole w etykiecie."""
            s = snapy.get(sesja) or {}
            wezly = s.get("wezly") or {}
            w = wezly.get(bid) or {}
            dla = (w.get("atr") or {}).get("for")
            for z in s.get("zaznaczone") or ():
                wz = wezly.get(z) or {}
                if dla:
                    if wz.get("doc") == w.get("doc") and (wz.get("atr") or {}).get("id") == dla:
                        return True
                    continue
                p = wz.get("rodzic")
                for _ in range(64):
                    if p is None:
                        break
                    if p == bid:
                        return True
                    p = (wezly.get(p) or {}).get("rodzic")
            return False

        def tekst_dzieci(wezel: dict, po_id: dict, sesja: str, glebokosc: int = 0) -> str:
            """Tekst akapitu, nagłówka albo komórki bez nazwy; bez etykiet pól (<label>: to już nazwa pola, także
            etykieta pominięta w drzewie, której tekst Chromium pokazuje po kliknięciu jej pola)."""
            czesci = []
            wezly = snapy.get(sesja, {}).get("wezly", {})
            for cid in wezel.get("childIds") or []:
                d = po_id.get(cid)
                if not d:
                    continue
                r = str((d.get("role") or {}).get("value") or "").lower()
                if r == "statictext":
                    czesci.append(str((d.get("name") or {}).get("value") or ""))
                elif glebokosc < 3 and r in POMIJANE and r != "labeltext" and not (
                        d.get("ignored") and (wezly.get(d.get("backendDOMNodeId")) or {}).get("tag") == "label"):
                    czesci.append(tekst_dzieci(d, po_id, sesja, glebokosc + 1))
            return " ".join(c for c in czesci if c.strip())

        def przejdz(sesja: str, ramka: str, wezel: dict, po_id: dict, rodzic: int | None, glebokosc: int,
                    rola_rodzica: str, surowy_rodzic: str = "", nakladka: bool = False) -> None:
            if len(surowe) >= MAKS_PRZEJSCIE or glebokosc > 60:
                return
            r_cdp = str((wezel.get("role") or {}).get("value") or "")
            r_low = r_cdp.lower()
            bid = wezel.get("backendDOMNodeId")
            w_snap = snapy.get(sesja, {}).get("wezly", {}).get(bid) or {}
            typ = str((w_snap.get("atr") or {}).get("type") or "").lower()
            rola = rola_zasad(r_cdp, typ)
            fid = wlasciciele.get((sesja, bid))
            if rola == "document web" and rodzic is not None:
                rola = "document frame"
            nazwa = _napis((wezel.get("name") or {}).get("value"))
            wlasnosci = {p["name"]: (p.get("value") or {}).get("value") for p in wezel.get("properties") or []}
            nakladka = (nakladka or r_low in ("dialog", "alertdialog") or wlasnosci.get("modal") is True
                        or przyklejony(sesja, bid))
            pominiety = wezel.get("ignored") or r_low in POMIJANE
            etykieta = False
            if r_low == "labeltext" and not wezel.get("ignored") and not nazwa:
                # etykieta pola, którego nie ma w drzewie (ukryty <input type=radio> pod własnym kółkiem wyboru, jak
                # lista trybów w oknie 3-D Secure banku): jej tekst nie jest nazwą żadnego pola, więc zostaje
                # elementem z tym tekstem, w który da się kliknąć (klik w etykietę zaznacza pole), ze stanem
                # `checked` jej pola
                tekst = _napis(tekst_dzieci(wezel, po_id, sesja))
                if tekst and not nazwa_pola(ramka, po_id, tekst):
                    pominiety, nazwa, etykieta = False, tekst, True
            if r_low == "statictext":
                # tekst etykiety pola (<label>) jest już nazwą pola; tekst przycisku, linku i akapitu w ich nazwie
                pominiety = (rola_rodzica in INTERAKTYWNE or rola_rodzica in TEKSTOWE or not nazwa
                             or surowy_rodzic == "labeltext")
            if not pominiety and not nazwa and rola in TEKSTOWE:
                nazwa = _napis(tekst_dzieci(wezel, po_id, sesja))
                if not nazwa and not wezel.get("childIds"):
                    pominiety = True                     # pusty akapit albo komórka
            if not pominiety and rola not in INTERAKTYWNE and rola not in TEKSTOWE and rola not in (
                    "document web", "document frame", "form", "dialog", "alert", "internal frame", "image", "table",
                    "table row", "list", "menu", "menu bar", "page tab list", "tree", "landmark", "static", "panel",
                    "tool bar") and not nazwa:
                pominiety = True
            nr = rodzic
            if not pominiety:
                nr = len(surowe)
                el: dict[str, Any] = {"element_index": 0, "depth": glebokosc, "role": rola,
                                      "label": self._bez_hasla(bez_numeru_karty(nazwa))[:MAKS_NAPIS],
                                      "in_web_content": rola != "document web"
                                      or rodzic is not None}
                if rodzic is not None:
                    el["parent_index"] = rodzic         # pozycja w `surowe`; numer nadawany po przejściu
                prost = prostokat(sesja, bid)
                if rola == "internal frame":
                    src = (w_snap.get("atr") or {}).get("src", "")
                    if not drzewa.get(fid) or (fid in puste and src not in PUSTE_ADRESY):
                        niewczytane.add((sesja, bid))
                        fid = None
                elif ramka != glowna and rola in INTERAKTYWNE and not prost:
                    niewczytane.add((sesja, bid))
                if prost:
                    k = okno.skala
                    el["frame"] = {"x": round(prost[0] * k), "y": round(prost[1] * k), "w": round(prost[2] * k),
                                   "h": round(prost[3] * k)}
                wartosc = (wezel.get("value") or {}).get("value")
                if wartosc not in (None, "") and rola != "password text" and rola in INTERAKTYWNE | POLA_CZASU:
                    el["value"] = self._bez_karty(str(wartosc))[:200]
                stany = [k for k in ("focused", "disabled", "required", "readonly", "expanded", "selected",
                                     "modal") if wlasnosci.get(k) is True]
                if wlasnosci.get("pressed") in ("true", True):
                    stany.append("pressed")
                if wlasnosci.get("checked") in ("true", "mixed", True) or etykieta and etykieta_zaznaczona(sesja, bid):
                    stany.append("checked")
                if wlasnosci.get("multiline") is True:
                    stany.append("multi-line")
                if stany:
                    el["states"] = stany
                el["element_token"] = ""                 # uzupełniane po nadaniu numeru migawki
                surowe.append({"el": el, "rodzic": rodzic, "cel": (sesja, bid, ramka), "nakladka": nakladka,
                               "prost": prost})
                glebokosc += 1
            # zawartość ramki pod jej właścicielem (iframe)
            if fid and fid not in odwiedzone_ramki and fid in drzewa and drzewa[fid]:
                odwiedzone_ramki.add(fid)
                wezly = drzewa[fid]
                po = {n["nodeId"]: n for n in wezly}
                korzen = next((n for n in wezly if not n.get("parentId")), wezly[0])
                przejdz(sesja_ramki.get(fid, sesja), fid, korzen, po, nr, glebokosc, rola, nakladka=nakladka)
                return
            for cid in wezel.get("childIds") or []:
                d = po_id.get(cid)
                if d is not None:
                    przejdz(sesja, ramka, d, po_id, nr, glebokosc, rola if not pominiety else rola_rodzica, r_low,
                            nakladka)

        glowna = ramki[0]["ramka"]
        wezly = drzewa.get(glowna) or []
        if wezly:
            po = {n["nodeId"]: n for n in wezly}
            korzen = next((n for n in wezly if not n.get("parentId")), wezly[0])
            odwiedzone_ramki.add(glowna)
            przejdz(okno.sesja, glowna, korzen, po, None, 0, "")

        # numery: pasek 0, warstwy nad treścią, reszta (w każdej grupie kolejność drzewa)
        kolejnosc = [i for i, s in enumerate(surowe) if s["nakladka"]] + [
            i for i, s in enumerate(surowe) if not s["nakladka"]]
        numer = {i: n + 1 for n, i in enumerate(kolejnosc)}
        for i, s in enumerate(surowe):
            s["el"]["element_index"] = numer[i]
            if s["rodzic"] is not None:
                s["el"]["parent_index"] = numer[s["rodzic"]]
        sz, wy = okno.rozmiar if okno.zmierzone else self._zmierz(okno)

        def w_widoku(p: tuple | None) -> bool:
            return p is None or (p[0] + p[2] >= 0 and p[0] <= sz and p[1] + p[3] >= 0 and p[1] <= wy)
        kandydaci = [i for i, s in enumerate(surowe) if not s["nakladka"] and s["prost"] and s["cel"][1] is not None
                     and w_widoku(s["prost"]) and (s["el"]["role"] in INTERAKTYWNE or s["el"]["role"] in TEKSTOWE
                                                    or s["el"]["role"] in ("static", "image"))]
        pominiete = self._zasloniete(okno, snapy, przes, sesja_wlasciciela, surowe, kandydaci) if zasloniete else set()
        if zasloniete:                               # migawka dla agenta; stan do paragonu położenia nie potrzebuje
            dowod.opisz_polozenie(surowe, sz, wy, pominiete)
        warstwy, widok, poza = [], [], []
        for i in kolejnosc:
            s = surowe[i]
            if i in pominiete:
                continue
            if not w_widoku(s["prost"]):
                s["el"].setdefault("states", []).append("offscreen")
                poza.append(s)
            else:
                (warstwy if s["nakladka"] else widok).append(s)
        elementy: list[dict] = [self._element_paska(okno)]          # pasek adresu: element 0 każdej migawki
        mapa: dict[int, tuple] = {0: ("pasek", None, None)}
        for s in warstwy + widok + poza:
            elementy.append(s["el"])
            cel = s["cel"]
            if niewczytane and cel[:2] in niewczytane:
                s["el"].setdefault("states", []).append("unloaded")
                cel = (cel[0], None, cel[2])  # bez celu: zasady odmawiają, także przy set_value
            mapa[s["el"]["element_index"]] = cel
        d0 = (snapy.get(okno.sesja, {}).get("dokumenty") or [{"przewiniecie": (0, 0)}])[0]
        return elementy, mapa, {"poza": len(poza), "zasloniete": len(pominiete), "przewiniecie": d0["przewiniecie"],
                                "niewczytane": niewczytane,
                                "wszystkie": [elementy[0]] + [surowe[i]["el"] for i in kolejnosc]}

    def _zasloniete(self, okno: Okno, snapy: dict, przes: dict, sesja_wlasciciela: dict, surowe: list[dict],
                    kandydaci: list[int]) -> set[int]:
        """Pozycje elementów, których środek widocznej części przykrywa inny element: w punkcie leży węzeł, który
        nie jest ani tym elementem, ani jego potomkiem, ani przodkiem. Pytania idą do przeglądarki naraz (potok),
        w układzie dokumentu (punkt okna plus przewinięcie), bez warstw z pointer-events: none. Element w ramce
        z innego procesu: najpierw trafienie w jej iframe na stronie, potem w samej ramce."""
        sz, wy = okno.rozmiar
        glowny = snapy.get(okno.sesja) or {"wezly": {}, "dokumenty": []}
        sx, sy = (glowny["dokumenty"] or [{"przewiniecie": (0, 0)}])[0]["przewiniecie"]

        def pytanie(sesja: str, x: float, y: float):
            return self.b.nadaj("DOM.getNodeForLocation", {"x": round(x), "y": round(y),
                                                           "includeUserAgentShadowDOM": False,
                                                           "ignorePointerEventsNone": False}, sesja)

        def trafiony(o) -> int | None:
            try:
                return o.wynik(5).get("backendNodeId")
            except cdp.BladCDP:
                return None                              # brak węzła albo odpowiedzi: elementu nie pomijamy

        def przodkowie(wezly: dict, bid: int | None) -> set:
            wynik: set = set()
            while bid is not None and bid not in wynik and len(wynik) < 512:
                wynik.add(bid)
                bid = (wezly.get(bid) or {}).get("rodzic")
            return wynik

        def etykieta_wyboru(wezly: dict, bid: int, pod: set, nad: set) -> bool:
            """Trafiony węzeł (`nad`: on i jego przodkowie) leży w etykiecie pola wyboru `bid` (`pod`: pole i jego
            przodkowie), czyli w <label for> pola albo w <label> wokół niego: własne kółko wyboru nad ukrytym polem,
            a klik w etykietę zaznacza pole."""
            w = wezly.get(bid) or {}
            atr = w.get("atr") or {}
            if w.get("tag") != "input" or str(atr.get("type") or "").lower() not in ("radio", "checkbox"):
                return False
            for p in nad:
                e = wezly.get(p) or {}
                if e.get("tag") == "label" and (p in pod or atr.get("id") and e.get("doc") == w.get("doc")
                                                and (e.get("atr") or {}).get("for") == atr["id"]):
                    return True
            return False

        def przykryty(wezly: dict, bid: int, tbid: int | None) -> bool:
            if tbid is None or tbid not in wezly:
                return False
            pod, nad = przodkowie(wezly, bid), przodkowie(wezly, tbid)
            return bid not in nad and tbid not in pod and not etykieta_wyboru(wezly, bid, pod, nad)

        pierwsze, drugie, wynik = [], [], set()
        for i in kandydaci:
            x, y, w, h = surowe[i]["prost"]
            x0, x1, y0, y1 = max(x, 0), min(x + w, sz - 1), max(y, 0), min(y + h, wy - 1)
            if x1 - x0 < 1 or y1 - y0 < 1:
                continue
            cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
            try:
                pierwsze.append((i, cx, cy, pytanie(okno.sesja, cx + sx, cy + sy)))
            except cdp.BladCDP:
                break
        for i, cx, cy, o in pierwsze:
            tbid = trafiony(o)
            sesja, bid, _ = surowe[i]["cel"]
            if sesja == okno.sesja:
                if przykryty(glowny["wezly"], bid, tbid):
                    wynik.add(i)
                continue
            wl = sesja_wlasciciela.get(sesja)
            if wl is None or wl[0] != okno.sesja or tbid is None:
                continue                                 # ramka w ramce: tylko sprawdzenie przy kliknięciu
            if tbid != wl[1]:
                if przykryty(glowny["wezly"], wl[1], tbid):
                    wynik.add(i)                         # na iframe leży coś innego
                continue
            w = snapy.get(sesja, {}).get("wezly", {}).get(bid)
            d = snapy[sesja]["dokumenty"][w["doc"]] if w else None
            dx, dy = przes.get((sesja, d["ramka"]), (None, None)) if d else (None, None)
            if dx is None:
                continue
            try:
                drugie.append((i, sesja, bid, pytanie(sesja, cx - dx, cy - dy)))
            except cdp.BladCDP:
                continue
        for i, sesja, bid, o in drugie:
            if przykryty(snapy[sesja]["wezly"], bid, trafiony(o)):
                wynik.add(i)
        return wynik

    def _element_paska(self, okno: Okno) -> dict:
        wartosc = okno.pasek if okno.pasek is not None else okno.url
        el = {"element_index": 0, "depth": 0, "role": "entry", "label": PASEK, "in_web_content": False,
              "value": self._bez_hasla(wartosc)[:200], "element_token": ""}
        if okno.pasek is not None:
            el["states"] = ["focused"]
        return el

    @staticmethod
    def _opis_paska() -> dict:
        """Opis paska adresu dla twardych zasad: zwykłe pole jednowierszowe poza formularzem (tekst sprawdzają zasady
        tekstu: sekrety, adresy javascript:, file:, chrome:…)."""
        przodkowie = [{"rola": "tool bar", "nazwa": ""}]
        return {"rola": "entry", "nazwa": PASEK, "atrybuty": {"tag": "input", "text-input-type": "url"},
                "zrodlo": "pasek", "przodkowie": przodkowie, "sciezka_przodkow": przodkowie, "plik": False,
                "stany": ["editable", "single-line"], "w_formularzu": False, "formularz": []}

    def _pisz_w_pasek(self, okno: Okno, tekst: str, delivery: str) -> dict:
        """Tekst w pasku adresu z fokusem; nowa linia na końcu = Enter (przejście pod adres)."""
        enter = tekst.endswith(("\n", "\r"))
        okno.pasek = (okno.pasek or "") + re.sub(r"[\r\n]+", " ", tekst.rstrip("\r\n"))
        if enter:
            return self._przejdz_z_paska(okno, delivery)
        return _wynik(f"pasek adresu: wpisano {len(tekst)} znaków", effect="confirmed", path="cdp", delivery=delivery)

    def _przejdz_z_paska(self, okno: Okno, delivery: str) -> dict:
        url = adres_z_paska(okno.pasek or "")
        okno.pasek = None
        if url is None:
            return _blad("adres", "pasek adresu przyjmuje adresy http:// i https:// (albo tekst do wyszukania)")
        self._przed(okno)
        self.b.wyslij("Page.navigate", {"url": url}, okno.sesja, czas=15)
        return self._po_dzialaniu(okno, f"przejście pod {urlsplit(url).netloc}", delivery)

    def _klawisz_w_pasku(self, okno: Okno, klawisz: str, mody: list, delivery: str) -> dict:
        k = klawisz.strip().lower()
        skrot = {str(m).strip().lower() for m in mody}
        if k in ("return", "enter", "kp_enter", "iso_enter"):
            return self._przejdz_z_paska(okno, delivery)
        if k in ("escape", "esc", "tab"):
            okno.pasek = None                                     # fokus wraca do strony
            return _wynik("pasek adresu: fokus wrócił do strony", effect="confirmed", path="cdp", delivery=delivery)
        if k == "backspace":
            okno.pasek = (okno.pasek or "")[:-1]
        elif k == "a" and skrot & {"ctrl", "control", "cmd", "command", "meta", "super"}:
            okno.pasek = ""                                       # zaznacz wszystko: następny tekst zastępuje adres
        elif len(klawisz) == 1 and not skrot - {"shift"}:
            okno.pasek = (okno.pasek or "") + klawisz
        else:
            return _blad("klawisz", "w pasku adresu: tekst, Backspace, Ctrl+A, Enter (przejście) albo Escape")
        return _wynik(f"pasek adresu: klawisz {klawisz}", effect="confirmed", path="cdp", delivery=delivery)

    def _aktywuj(self, okno: Okno, hq: bool = True) -> None:
        """Karta na wierzch: pełny Chrome nie rysuje kart w tle, więc zrzut karty w tle czekałby bez końca. `hq`:
        karta staje się też aktywną kartą przeglądarki (podgląd i „Przejmij” w HQ)."""
        try:
            self.b.wyslij("Target.activateTarget", {"targetId": okno.target_id}, czas=5)
            self.b.wyslij("Page.bringToFront", {}, okno.sesja, czas=5)
        except cdp.BladCDP:
            pass
        if hq:
            with self._lock:
                self._aktywne = okno.nr

    def _pola_z_jawnym_haslem(self, okno: Okno) -> tuple[list[tuple[float, float, float, float]], bool]:
        """Prostokąty CSS (względem viewportu okna) widocznych pól, które wyświetlają hasło z sejfu jawnym tekstem,
        oraz flaga `niepewne`, gdy nie udało się wiarygodnie ustalić prostokąta."""
        if not self._wpisane_hasla:
            return [], False
        hasla_json = json.dumps(list(self._wpisane_hasla))
        wyrazenie = f"({JS_JAWNE_HASLA})({hasla_json})"
        try:
            ramki = self._ramki_okna(okno)
        except (cdp.BladCDP, BladSterownika):
            return [], True
        znalezione: list[tuple[dict, list[list[float]]]] = []
        niepewne = False
        for r in ramki:
            try:
                ctx = self._swiat(okno, r["sesja"], r["ramka"])
                odp = self.b.wyslij("Runtime.evaluate", {"expression": wyrazenie, "contextId": ctx,
                                                         "returnByValue": True}, r["sesja"], czas=5)
            except (cdp.BladCDP, BladSterownika):
                return [], True
            if odp.get("exceptionDetails"):
                return [], True
            val = (odp.get("result") or {}).get("value")
            if not isinstance(val, dict):
                return [], True
            if val.get("niepewne"):
                niepewne = True
            prosty = val.get("prostokaty")
            if isinstance(prosty, list) and prosty:
                znalezione.append((r, prosty))
        if niepewne:
            return [], True
        if not znalezione:
            return [], False
        snapy: dict[str, dict] = {}
        przes: dict[tuple, tuple] = {}
        potrzeba_przes = any(not r.get("korzen") for r, _ in znalezione)
        if potrzeba_przes:
            for r in ramki:
                if r["sesja"] not in snapy:
                    try:
                        snapy[r["sesja"]] = self._snapshot(r["sesja"])
                    except cdp.BladCDP:
                        return [], True
            try:
                przes = self._przesuniecia(okno, ramki, snapy)
            except cdp.BladCDP:
                return [], True
        wynik: list[tuple[float, float, float, float]] = []
        for r, prosty in znalezione:
            if r.get("korzen"):
                dx, dy = 0.0, 0.0
            else:
                p = przes.get((r["sesja"], r["ramka"]))
                if p is None:
                    return [], True
                sx, sy = 0.0, 0.0
                for d in snapy.get(r["sesja"], {}).get("dokumenty") or []:
                    if d.get("ramka") == r["ramka"]:
                        sx, sy = d.get("przewiniecie") or (0.0, 0.0)
                        break
                dx, dy = p[0] + sx, p[1] + sy
            for pr in prosty:
                if not isinstance(pr, list) or len(pr) != 4:
                    return [], True
                wynik.append((float(pr[0]) + dx, float(pr[1]) + dy, float(pr[2]), float(pr[3])))
        return wynik, False

    def _zrzut(self, okno: Okno, maks_wymiar: int | None) -> tuple[str | None, int, int, str | None]:
        """Zrzut obszaru strony (PNG w base64), wymiary i opcjonalny powód pominięcia obrazu. Gdy na stronie jest
        widoczne pole z jawnym hasłem z sejfu, zamazuje jego prostokąt jednolitym kolorem; gdy prostokąta nie da się
        ustalić, zwraca brak obrazu i jedno zdanie powodu."""
        if okno.nr != self.aktywne_okno():
            self._aktywuj(okno, hq=okno.wlasciciel is None)
        prostokaty, niepewne = self._pola_z_jawnym_haslem(okno)
        if niepewne:
            return None, 0, 0, POWOD_ZRZUTU_HASLA
        met = self.b.wyslij("Page.getLayoutMetrics", {}, okno.sesja)
        v = met.get("cssVisualViewport") or met.get("cssLayoutViewport") or {}
        sz, wy = float(v.get("clientWidth") or okno.rozmiar[0]), float(v.get("clientHeight") or okno.rozmiar[1])
        okno.rozmiar, okno.zmierzone = (sz, wy), True
        skala = 1.0
        if maks_wymiar and max(sz, wy) > maks_wymiar:
            skala = maks_wymiar / max(sz, wy)
        params: dict[str, Any] = {"format": "png", "captureBeyondViewport": False}
        if skala != 1.0:
            params["clip"] = {"x": float(v.get("pageX") or 0), "y": float(v.get("pageY") or 0), "width": sz,
                              "height": wy, "scale": skala}
        dane = self.b.wyslij("Page.captureScreenshot", params, okno.sesja, czas=15)["data"]
        szer, wys = _rozmiar_png(base64.b64decode(dane[:64] + "=" * (-len(dane[:64]) % 4)))
        if szer and sz:
            okno.skala = szer / sz
        if prostokaty:
            widoczne_px: list[tuple[int, int, int, int]] = []
            for x, y, w, h in prostokaty:
                if x + w <= 0 or y + h <= 0 or x >= sz or y >= wy:
                    continue
                if okno.skala <= 0 or szer <= 0 or wys <= 0:
                    return None, 0, 0, POWOD_ZRZUTU_HASLA
                px = math.floor((x - 2.0) * okno.skala)
                py = math.floor((y - 2.0) * okno.skala)
                pw = math.ceil((w + 4.0) * okno.skala)
                ph = math.ceil((h + 4.0) * okno.skala)
                widoczne_px.append((px, py, pw, ph))
            if widoczne_px:
                zamazane = zamaz_prostokaty_png(base64.b64decode(dane), widoczne_px)
                if zamazane is None:
                    return None, 0, 0, POWOD_ZRZUTU_HASLA
                dane = base64.b64encode(zamazane).decode("ascii")
        return dane, szer, wys, None

    def _rejestruj(self, okno: Okno, elementy: list[dict], mapa: dict) -> str:
        sid = "s" + secrets.token_hex(6)
        for el in elementy:
            el["element_token"] = f"{sid}:{el['element_index']}"
        with self._lock:
            self._migawki[sid] = {"okno": okno.nr, "mapa": mapa, "czas": time.monotonic(),
                                  "elementy": {el["element_index"]: el for el in elementy}}
            while len(self._migawki) > MAKS_MIGAWEK:
                self._migawki.popitem(last=False)
        return sid

    def _migawka_dialogu(self, okno: Okno) -> list[dict]:
        d = okno.dialog or {}
        wiad = self._bez_hasla(str(d.get("wiadomosc") or ""))[:MAKS_NAPIS]
        elementy = [{"element_index": 0, "depth": 0, "role": "dialog", "label": wiad,
                     "in_web_content": True, "states": ["modal"]}]
        przyciski = ["OK"] if d.get("typ") == "alert" else ["OK", "Anuluj"]
        for nazwa in przyciski:
            elementy.append({"element_index": len(elementy), "parent_index": 0, "depth": 1, "role": "push button",
                             "label": nazwa, "in_web_content": True})
        if d.get("typ") == "prompt":
            wart = d.get("tekst") if d.get("tekst") is not None else d.get("domyslny")
            elementy.append({"element_index": len(elementy), "parent_index": 0, "depth": 1, "role": "entry",
                             "label": wiad, "in_web_content": True,
                             "value": self._bez_hasla(str(wart))[:200]})
        return elementy

    def get_window_state(self, args: dict, konfig: dict) -> dict:
        """Migawka okna: elementy w kolejności dla agenta (_elementy) przycięte do max_elements i zrzut. Pełne drzewo
        zostaje stanem okna, z którym paragon następnego działania porówna stronę."""
        okno = self._okno_z(args)
        maks = args.get("max_elements")
        maks = maks if isinstance(maks, int) and not isinstance(maks, bool) and maks > 0 else MAKS_ELEMENTOW
        zrzut = args.get("include_screenshot") is not False
        tresc: list[dict] = []
        tytul = self._bez_hasla(okno.tytul)
        sc: dict[str, Any] = {"pid": self.pid, "window_id": okno.nr, "title": tytul, "url": self._bez_hasla(okno.url)}
        if okno.dialog:
            elementy = self._migawka_dialogu(okno)
            mapa = {el["element_index"]: ("dialog", el["element_index"], None) for el in elementy}
            sc["dialog"] = {"type": okno.dialog["typ"]}
            zrzut = False                             # strona stoi do zamknięcia okna
        else:
            if zrzut:
                try:
                    dane, szer, wys, powod_zrzutu = self._zrzut(okno, konfig.get("max_image_dimension"))
                    if dane is None:
                        zrzut = False
                        sc["screenshot_error"] = powod_zrzutu or POWOD_ZRZUTU_HASLA
                    else:
                        sc.update(screenshot_width=szer, screenshot_height=wys, screenshot_scale=round(okno.skala, 4))
                except cdp.BladCDP as e:               # drzewo i bez zrzutu: agent patrzy trybem ax
                    zrzut = False
                    sc["screenshot_error"] = f"zrzut się nie udał ({self._bez_hasla(e.tekst)[:80]})"
            wszystkie, pelna, info = self._elementy(okno)
            tytul = self._bez_hasla(okno.tytul)
            sc.update(title=tytul, url=self._bez_hasla(okno.url))
            okno.stan = self._stan_z(okno, info)
            elementy = wszystkie[:maks]
            mapa = {el["element_index"]: pelna[el["element_index"]] for el in elementy}
            sc.update(offscreen_count=info["poza"], covered_count=info["zasloniete"])
            if self._okno_3ds(okno, wszystkie, pelna):
                sc["warning"] = RADA_3DS
                gmail = self.okno(okno.gmail_3ds)
                if gmail and gmail.wlasciciel == okno.wlasciciel and gmail.url.startswith(GMAIL):
                    sc["gmail_3ds"] = gmail.nr
                    sc["warning"] += (f" Gmail: okno {gmail.nr}. Przy wyborze metody użyj komputer akcja=autoryzacja "
                                      f"okno={okno.nr} raz. Po odczycie wróć do okna {okno.nr}.")
            elif any(el["role"] == "heading" and el.get("label") == "Nieopłacony zakup" for el in wszystkie) and any(
                    el["role"] == "paragraph" and "ponownie dostępne do zakupu" in (el.get("label") or "")
                    for el in wszystkie):
                sc["warning"] = ("Sklep zakończył tę próbę bez opłacenia zamówienia. Nie używaj starego linku do kasy. "
                                 "To nie jest dowód odmowy banku ani braku obciążenia. Sprawdź historię transakcji "
                                 "i blokady środków. Dopiero po wykluczeniu obciążenia wróć do aktualnej oferty "
                                 "i sprawdź warunki zakupu.")
            if info["nowe_niewczytane"]:
                sc["warning"] = (sc.get("warning", "") + " Ramka jeszcze niewczytana. Odśwież stan przed działaniem.").strip()
        wybor = okno.wybor_wlasciciela
        if wybor and time.monotonic() - wybor["czas"] < 300:
            sc["file_chooser"] = {"mode": wybor.get("tryb"),
                                  "message": "strona czeka na wybór pliku: robi go właściciel"}
        sid = self._rejestruj(okno, elementy, mapa)
        sc.update(snapshot_id=sid, elements=elementy, element_count=len(elementy))
        linie = self._linie_migawki(tytul, elementy)
        if sc.get("screenshot_error"):
            linie.append(str(sc["screenshot_error"]))
        tresc.append({"type": "text", "text": "\n".join(linie)})
        if zrzut and not okno.dialog:
            tresc.append({"type": "image", "data": dane, "mimeType": "image/png"})
        if sc.get("warning"):
            tresc.append({"type": "text", "text": sc["warning"]})
        return {"content": tresc, "structuredContent": sc, "isError": False}

    @staticmethod
    def _okno_3ds(okno: Okno, elementy: list[dict], mapa: dict) -> bool:
        """Okno 3-D Secure banku w karcie: napis WZOR_3DS na elemencie w ramce albo na samej ramce (iframe, dokument
        ramki); poza ramkami to tylko napis strony (np. znaczek „3D Secure” pod formularzem karty)."""
        for el in elementy:
            cel = mapa.get(el["element_index"]) or ("pasek", None, None)
            w_ramce = el["role"] in ("internal frame", "document frame") or (
                cel[0] not in ("pasek", "dialog") and cel[2] not in (None, okno.target_id))
            if w_ramce and WZOR_3DS.search(str(el.get("label") or "")):
                return True
        return False

    # ------------------------------------------------------------------ paragon po działaniu

    @staticmethod
    def _klucz(el: dict, po_nr: dict) -> tuple:
        """Element do porównania stanów: rola, napis, wartość, stany paragonu i trzech przodków (rola, napis).
        Bez numeru, fokusu i `offscreen`: samo przewinięcie ani przejście fokusu na przycisk nie są zmianą."""
        przodkowie, p = [], el.get("parent_index")
        while p is not None and len(przodkowie) < 3:
            a = po_nr.get(p)
            if a is None:
                break
            przodkowie.append((a["role"], a["label"][:60]))
            p = a.get("parent_index")
        stany = tuple(s for s in el.get("states", ()) if s in STANY_PARAGONU)
        return el["role"], el["label"][:120], str(el.get("value", ""))[:120], stany, tuple(przodkowie)

    def _stan_z(self, okno: Okno, info: dict) -> dict:
        """Stan okna do paragonu: klucze wszystkich elementów drzewa (także przykrytych i poza widokiem, więc samo
        przewinięcie strony ich nie zmienia; bez paska adresu), element z fokusem, adres, przewinięcie."""
        elementy = info["wszystkie"]
        po_nr = {el["element_index"]: el for el in elementy}
        klucze: Counter = Counter()
        wiersze: dict[tuple, dict] = {}
        fokus = None
        for el in elementy[1:]:
            k = self._klucz(el, po_nr)
            klucze[k] += 1
            wiersze.setdefault(k, el)
            if "focused" in el.get("states", ()):
                fokus = k
        return {"klucze": klucze, "wiersze": wiersze, "fokus": fokus, "url": okno.url,
                "przewiniecie": tuple(info.get("przewiniecie") or (0, 0)), "czas": time.monotonic()}

    def _stan(self, okno: Okno) -> dict | None:
        """Świeży stan okna (drzewo bez zrzutu); None, gdy strony nie da się odczytać."""
        if okno.dialog:
            return None
        try:
            self._odswiez_tytul(okno)
            _, _, info = self._elementy(okno, zasloniete=False)
        except (cdp.BladCDP, BladSterownika, KeyError, IndexError, TypeError):
            return None
        return self._stan_z(okno, info)

    def _cisza(self, okno: Okno, zeruj: bool = False) -> dict | None:
        """Zmiany DOM głównej ramki od założenia obserwatora (JS_CISZA); None, gdy strona nie odpowiada (ładuje się,
        okno JavaScript)."""
        for _ in range(2):
            try:
                ctx = self._swiat(okno, okno.sesja)
                w = self.b.wyslij("Runtime.callFunctionOn", {"functionDeclaration": JS_CISZA, "executionContextId": ctx,
                                                             "arguments": [{"value": zeruj}], "returnByValue": True},
                                  okno.sesja, czas=1)
                if not w.get("exceptionDetails"):
                    return (w.get("result") or {}).get("value")
            except cdp.BladCDP:
                pass
            for klucz in [k for k in okno.swiaty if k[0] == okno.sesja]:
                okno.swiaty.pop(klucz, None)           # świat zniknął z nawigacją: następna próba zakłada nowy
        return None

    def _przed(self, okno: Okno) -> None:
        """Tuż przed wejściem: obserwator zmian DOM, liczniki okien i pobrań oraz stan strony do paragonu (świeży
        stan z ostatnich STAN_WAZNY s, np. migawka wejścia sprzed kliknięcia elementem, zostaje)."""
        okno.przed = {"okna": len(self.okna()), "pobrania": self._pobrania_start, "czas": time.monotonic()}
        okno.odmowa_logowania = False
        if okno.dialog:
            return
        self._cisza(okno, zeruj=True)
        if okno.stan is None or time.monotonic() - okno.stan["czas"] > STAN_WAZNY or okno.stan["url"] != okno.url:
            okno.stan = self._stan(okno)
        else:
            self._przewiniecie_stanu(okno)

    def _przewiniecie_stanu(self, okno: Okno) -> None:
        """Przewinięcie w stanie sprzed działania na bieżące: przewinięcie, które zrobił sam sterownik (klik
        elementem poza widokiem), to nie efekt działania."""
        if okno.stan is not None:
            try:
                okno.stan["przewiniecie"] = self._przewiniecie(okno.sesja)
            except cdp.BladCDP:
                pass

    def _uspokoj(self, okno: Okno) -> None:
        """Czekanie po działaniu, aż strona się uspokoi: główna ramka nie ładuje się, żądania fetch, XHR i dokumentu
        zaczęte od działania się skończyły, od ostatniej zmiany DOM minęło CISZA s, a gdy działanie nie ruszyło DOM,
        co najmniej CZEKANIE_BEZ_ZMIAN s; najwyżej CZEKANIE_MAKS s, a gdy działanie zmieniło adres (przejście
        w skrypcie strony) i jego żądania trwają, najwyżej CZEKANIE_SIECI_MAKS s. Okno JavaScript i wybór pliku
        kończą czekanie od razu."""
        start = time.monotonic()
        od = min(start, okno.przed.get("czas", start))
        stary_adres = (okno.stan or {}).get("url")
        while not okno.dialog and not okno.wybor_pliku:
            teraz = time.monotonic()
            siec = any(t >= od for t in list(okno.siec.values()))
            limit = CZEKANIE_SIECI_MAKS if siec and stary_adres is not None and okno.url != stary_adres \
                else CZEKANIE_MAKS
            if teraz - start >= limit:
                return
            if okno.laduje and teraz - okno.laduje < 10:
                time.sleep(0.05)
                continue
            c = self._cisza(okno)
            if not siec and c and c.get("stan") != "loading" and c.get("cisza", 0) >= CISZA * 1000 and (
                    c.get("n") or c.get("nowy") or teraz - start >= CZEKANIE_BEZ_ZMIAN):
                return
            time.sleep(0.05)

    def _paragon(self, okno: Okno, tekst: str) -> tuple[str, str]:
        """(effect, tekst wyniku): porównanie stanu sprzed działania ze świeżym. Zmiana drzewa, adresu, przewinięcia,
        fokus w nowym polu, nowe okno albo pobieranie = `confirmed` z paragonem; brak zmiany = `suspected_noop`;
        bez stanu sprzed działania albo bez odczytu strony = `unverifiable`."""
        stary, nowy = okno.stan, self._stan(okno)
        okno.stan = nowy
        if nowy is None or stary is None:
            return "unverifiable", tekst
        dodane, usuniete = nowy["klucze"] - stary["klucze"], stary["klucze"] - nowy["klucze"]
        # tylko po formularzu z hasłem, loginem albo kodem: podpowiedź na nowo otwartej stronie to nie odmowa
        okno.odmowa_logowania = any(ODMOWA_LOGOWANIA.search(k[1]) for k in dodane) and any(
            k[0] == "password text" or k[0] == "entry" and DANE_LOGOWANIA.search(k[1]) for k in stary["klucze"])
        czesci = []
        if nowy["url"] != stary["url"]:
            czesci.append(f"adres: {self._bez_hasla(nowy['url'].split('://', 1)[-1])}"[:160])
        if any(abs(a - b) >= 1 for a, b in zip(nowy["przewiniecie"], stary["przewiniecie"])):
            czesci.append(f"przewinięcie: y {round(stary['przewiniecie'][1])}→{round(nowy['przewiniecie'][1])}")
        if nowy["fokus"] and nowy["fokus"] != stary["fokus"] and nowy["fokus"][0] in EDYTOWALNE:
            czesci.append(f"fokus: {nowy['fokus'][0]} „{self._bez_hasla(nowy['fokus'][1])[:60]}”")
        if len(self.okna()) > okno.przed.get("okna", len(self.okna())):
            czesci.append("nowe okno (list_windows)")
        if self._pobrania_start > okno.przed.get("pobrania", self._pobrania_start):
            czesci.append("pobieranie pliku")
        a, r = sum(dodane.values()), sum(usuniete.values())
        if not (a or r or czesci):
            return "suspected_noop", (f"{tekst}; brak widocznej zmiany na stronie: zrób capture, zanim powtórzysz; "
                                      "działania nieodwracalnego nie powtarzaj")

        def opis(k: tuple) -> str:
            return f"{k[0]} „{self._bez_hasla(k[1])[:60]}”" if k[1] else k[0]
        # nowe elementy: najpierw te w widoku (bez stanu offscreen)
        nowe = sorted(dodane, key=lambda k: "offscreen" in nowy["wiersze"][k].get("states", ()))
        czesci.insert(0, f"zmiana +{a} -{r}")
        if nowe:
            czesci.append("nowe: " + ", ".join(opis(k) for k in nowe[:PARAGON_WIERSZE])
                          + (f" (+{len(nowe) - PARAGON_WIERSZE})" if len(nowe) > PARAGON_WIERSZE else ""))
        if usuniete:
            czesci.append("zniknęło: " + ", ".join(opis(k) for k in list(usuniete)[:3])
                          + (f" (+{len(usuniete) - 3})" if len(usuniete) > 3 else ""))
        return "confirmed", f"{tekst}; " + "; ".join(czesci)

    # ------------------------------------------------------------------ opis elementu dla zasad

    def _ax_wezla(self, sesja: str, bid: int) -> tuple[dict | None, list[dict]]:
        """Węzeł dostępności elementu (pierwszy nieignorowany od niego w górę) i jego przodkowie. Etykieta, która
        w drzewie jest (migawka pokazuje ją jako `label`, gdy jej pola tam nie ma), to sam element."""
        wezly = self.b.wyslij("Accessibility.getPartialAXTree", {"backendNodeId": bid, "fetchRelatives": True},
                              sesja).get("nodes") or []
        po_id = {n["nodeId"]: n for n in wezly}
        wezel = next((n for n in wezly if n.get("backendDOMNodeId") == bid), None)
        etykieta = wezel is not None and not wezel.get("ignored") and str(
            (wezel.get("role") or {}).get("value") or "").lower() == "labeltext"
        while not etykieta and wezel is not None and (
                wezel.get("ignored") or str((wezel.get("role") or {}).get("value") or "").lower() in POMIJANE):
            wezel = po_id.get(wezel.get("parentId"))
        przodkowie, p = [], po_id.get(wezel.get("parentId")) if wezel else None
        while p is not None and len(przodkowie) < 8:
            r = str((p.get("role") or {}).get("value") or "")
            if not p.get("ignored") and r.lower() not in POMIJANE:
                przodkowie.append({"rola": rola_zasad(r), "nazwa": _napis((p.get("name") or {}).get("value"))})
            p = po_id.get(p.get("parentId"))
        return wezel, przodkowie

    def opis_wezla(self, okno: Okno, sesja: str, bid: int, ramka: str | None = None) -> dict | None:
        """Opis elementu na żywo w słowniku zasad (jak AT-SPI w kontenerze); None przy błędzie (cel nieznany)."""
        try:
            wezel, przodkowie = self._ax_wezla(sesja, bid)
            obiekt = self._obiekt(okno, sesja, bid, ramka)
            dom = self._js(sesja, obiekt, JS_OPIS) or {}
            rola_cdp = str(((wezel or {}).get("role") or {}).get("value") or dom.get("tag") or "")
            nazwa = _napis(((wezel or {}).get("name") or {}).get("value"))
            if not nazwa and rola_cdp.lower() == "labeltext":
                nazwa = _napis(dom.get("tekst"))           # etykieta (w drzewie bez nazwy): jej tekst jak w migawce
            el: dict[str, Any] = {
                "rola": rola_zasad(rola_cdp, str(dom.get("typ") or "")),
                "nazwa": nazwa,
                "atrybuty": {k: v for k, v in (("tag", dom.get("tag")), ("html-input-name", dom.get("nazwa")),
                                               ("text-input-type", dom.get("typ")),
                                               ("autocomplete", dom.get("autocomplete")),
                                               ("placeholder-text", dom.get("placeholder"))) if v},
                "zrodlo": "cdp", "przodkowie": przodkowie[:5], "plik": bool(dom.get("plik")),
                "sciezka_przodkow": przodkowie, "adres_ramki": str(dom.get("adres") or "")}
            stany = []
            if dom.get("edytowalny") or el["rola"] in ("entry", "password text"):
                stany.append("editable")
            if dom.get("wieloliniowy"):
                stany.append("multi-line")
            elif el["rola"] in ("entry", "password text"):
                stany.append("single-line")
            el["stany"] = stany
            if dom.get("formularz"):
                forma = self._js(sesja, obiekt, JS_FORMULARZ, wartosc=False)
                fid = forma.get("objectId")
                fbid = self.b.wyslij("DOM.describeNode", {"objectId": fid}, sesja)["node"]["backendNodeId"] if fid \
                    else None
                przyciski = []
                if fbid:
                    for n in self.b.wyslij("Accessibility.queryAXTree", {"backendNodeId": fbid, "role": "button"},
                                           sesja).get("nodes") or []:
                        nazwa = _napis((n.get("name") or {}).get("value"))
                        if nazwa and not n.get("ignored"):
                            przyciski.append({"rola": "push button", "nazwa": nazwa})
                el.update(w_formularzu=True, formularz=przyciski)
            else:
                el.update(w_formularzu=False, formularz=[])
            return el
        except (cdp.BladCDP, BladSterownika, KeyError, TypeError):
            return None

    def opis_elementu(self, sid: str, indeks) -> dict | None:
        """Element migawki `sid` pod numerem `indeks`, opisany na żywo (None: nie ma go albo nie da się sprawdzić)."""
        with self._lock:
            m = self._migawki.get(sid)
        try:
            indeks = int(indeks)
        except (TypeError, ValueError):
            return None
        if not m or indeks not in m["mapa"]:
            return None
        okno = self.okno(m["okno"])
        if okno is None:
            return None
        sesja, bid, ramka = m["mapa"][indeks]
        if sesja == "dialog":
            return self._opis_dialogu(okno, bid)
        if sesja == "pasek":
            return self._opis_paska()
        if bid is None:
            return None
        return self.opis_wezla(okno, sesja, bid, ramka)

    def _opis_dialogu(self, okno: Okno, indeks: int) -> dict | None:
        d = okno.dialog
        if not d:
            return None
        przodek = [{"rola": "dialog", "nazwa": d["wiadomosc"]}]
        elementy = self._migawka_dialogu(okno)
        if indeks >= len(elementy):
            return None
        el = elementy[indeks]
        opis = {"rola": el["role"], "nazwa": el["label"], "atrybuty": {}, "zrodlo": "dialog",
                "przodkowie": przodek if indeks else [], "w_formularzu": False, "formularz": [],
                "dialog": {"typ": d["typ"], "wiadomosc": d["wiadomosc"], "akceptuje": el["label"] == "OK"}}
        if el["role"] == "entry":
            opis["stany"] = ["editable", "single-line"]
        return opis

    def _zmierz(self, okno: Okno) -> tuple[float, float]:
        """Obszar strony karty w pikselach CSS (Page.getLayoutMetrics); zapamiętany do następnego zrzutu."""
        try:
            met = self.b.wyslij("Page.getLayoutMetrics", {}, okno.sesja, czas=5)
            v = met.get("cssVisualViewport") or met.get("cssLayoutViewport") or {}
            if v.get("clientWidth") and v.get("clientHeight"):
                okno.rozmiar = (float(v["clientWidth"]), float(v["clientHeight"]))
                okno.zmierzone = True
        except cdp.BladCDP:
            pass
        return okno.rozmiar

    def _przewiniecie(self, sesja: str) -> tuple[float, float]:
        """Przewinięcie dokumentu sesji (strony albo ramki z innego procesu, każda ma swoje) w pikselach CSS."""
        v = self.b.wyslij("Page.getLayoutMetrics", {}, sesja, czas=5).get("cssLayoutViewport") or {}
        return float(v.get("pageX") or 0), float(v.get("pageY") or 0)

    def _trafienie(self, okno: Okno, x: float, y: float) -> tuple[str, int, str | None] | None:
        """(sesja, backendNodeId, frameId) elementu, który dostanie kliknięcie w punkcie okna (piksele CSS), także
        w ramce z innego procesu; None poza obszarem strony albo bez odpowiedzi. DOM.getNodeForLocation liczy x, y
        w układzie dokumentu (Chromium odejmuje przewinięcie), więc do punktu okna dodajemy przewinięcie dokumentu
        tej sesji; warstwy z `pointer-events: none` pomija jak prawdziwe kliknięcie (obudowy banerów i powiadomień
        na cały ekran). Ten sam element opisują twarde zasady przy kliku w punkt."""
        sz, wy = okno.rozmiar if okno.zmierzone else self._zmierz(okno)
        if not (0 <= x < sz and 0 <= y < wy):
            return None
        sesja, lx, ly = okno.sesja, x, y
        for _ in range(4):
            try:
                px, py = self._przewiniecie(sesja)
                t = self.b.wyslij("DOM.getNodeForLocation", {"x": round(lx + px), "y": round(ly + py),
                                                             "includeUserAgentShadowDOM": False,
                                                             "ignorePointerEventsNone": False}, sesja, czas=5)
            except cdp.BladCDP:
                return None
            bid = t.get("backendNodeId")
            if not bid:
                return None
            try:
                opis = self.b.wyslij("DOM.describeNode", {"backendNodeId": bid}, sesja, czas=5)["node"]
            except cdp.BladCDP:
                return None
            fid = opis.get("frameId") if opis.get("nodeName") in ("IFRAME", "FRAME") else None
            if fid and fid in okno.ramki:              # zawartość ramki z innego procesu
                try:
                    pud = self.b.wyslij("DOM.getBoxModel", {"backendNodeId": bid}, sesja, czas=5)["model"]["content"]
                except cdp.BladCDP:
                    return None
                sesja, lx, ly = okno.ramki[fid], lx - pud[0], ly - pud[1]
                continue
            if opis.get("nodeName") in ("IFRAME", "FRAME"):
                return None  # nie znamy rzeczywistego celu po drugiej stronie ramki
            return sesja, bid, t.get("frameId")
        return None

    def opis_w_punkcie(self, nr, x, y) -> dict | None:
        """Element w punkcie (x, y) okna `nr` w pikselach zrzutu, opisany na żywo; zapamiętany do sprawdzenia przy
        samym kliknięciu. To element, który dostanie kliknięcie (_trafienie: układ dokumentu, bez warstw
        z pointer-events: none), więc twarde zasady oceniają to, w co Chrome naprawdę kliknie, także na przewiniętej
        stronie."""
        okno = self.okno(nr)
        if okno is None:
            return None
        try:
            cx, cy = float(x) / okno.skala, float(y) / okno.skala
        except (TypeError, ValueError):
            return None
        if okno.dialog:
            return None                               # strona stoi pod oknem JavaScript: punkt nie ma sensu
        cel = self._trafienie(okno, cx, cy)
        if cel is None:
            return None
        teraz = time.monotonic()
        for klucz in [k for k, v in okno.trafienia.items() if teraz - v[0] > 10]:
            okno.trafienia.pop(klucz, None)              # sprawdzenia bez kliknięcia nie zostają na zawsze
        okno.trafienia[(round(cx), round(cy))] = (teraz, *cel)
        return self.opis_wezla(okno, *cel)

    def fokus(self, nr) -> dict | None | bool:
        """Pole z fokusem klawiatury w oknie `nr` (przez ramki i shadow DOM): opis, None bez fokusu albo False,
        gdy nie da się tego ustalić (zasady: cel nieznany)."""
        okno = self.okno(nr) if nr is not None else self.okno(self.aktywne_okno())
        if okno is None:
            return False
        if okno.dialog:
            d = okno.dialog
            if d["typ"] == "prompt":
                return self._opis_dialogu(okno, len(self._migawka_dialogu(okno)) - 1)
            return self._opis_dialogu(okno, 1)        # Enter w oknie JavaScript = OK
        el = self._fokus_teraz(okno)
        # ocena zasad dotyczy tego pola (albo braku pola z fokusem): pisanie, znak i Enter sprawdzą tuż przed
        # działaniem, że fokus jest tam, gdzie był przy ocenie
        okno.fokus_oceniony = (el or None, time.monotonic()) if el is not False else None
        if not el:
            return el
        if el[0] == "pasek":
            return self._opis_paska()
        return self.opis_wezla(okno, *el) or False

    def _fokus_teraz(self, okno: Okno) -> tuple | None | bool:
        """Element z fokusem klawiatury: pasek adresu sterownika albo pole strony (_element_fokusu)."""
        return ("pasek", None, None) if okno.pasek is not None else self._element_fokusu(okno)

    def _sprawdz_fokus(self, okno: Okno) -> None:
        """Pisanie albo Enter bez celu: pole z fokusem ma być tym, które przed chwilą oceniły twarde zasady (skrypt
        strony mógł je przestawić między oceną a działaniem)."""
        ocena, okno.fokus_oceniony = okno.fokus_oceniony, None
        if ocena is None or time.monotonic() - ocena[1] > CZAS_FOKUSU:
            return
        if self._fokus_teraz(okno) != ocena[0]:
            raise BladSterownika("fokus_zmieniony", "fokus przeszedł na inne pole niż to, które sprawdziły twarde "
                                                    "zasady; zrób get_window_state, kliknij pole i spróbuj jeszcze raz")

    def _sprawdz_fokus_w(self, okno: Okno, cel: tuple | None) -> None:
        """Po kliknięciu w cel przed pisaniem: fokus ma leżeć w tym celu (albo cel w polu z fokusem, np. akapit
        w edytorze). Skrypt strony, który na kliknięcie przenosi fokus gdzie indziej (np. do pola hasła), nie dostanie
        tekstu. `cel` = (sesja, backendNodeId, frameId) elementu albo trafienia w punkcie."""
        if cel is None or okno.dialog:
            return
        teraz = self._element_fokusu(okno)
        if teraz and (self._zawiera(okno, cel, teraz) or self._zawiera(okno, teraz, cel)):
            return
        if teraz is False:
            gdzie = "nie udało się odczytać, które pole ma fokus"
        elif teraz is None:
            gdzie = "żadne pole nie ma fokusu"
        else:
            opis = self.opis_wezla(okno, *teraz) or {}
            gdzie = f"fokus ma {opis.get('rola') or 'element'} „{self._bez_hasla(str(opis.get('napis') or ''))[:60]}”"
        raise BladSterownika("fokus_zmieniony", f"po kliknięciu fokus nie trafił do wskazanego pola ({gdzie}); zrób "
                                                "get_window_state i spróbuj jeszcze raz")

    def _fokus_po_kliknieciu(self, okno: Okno, cel: tuple, x: float, y: float) -> None:
        """Po kliknięciu pola `cel` w (x, y) przed pisaniem: fokus ma leżeć w polu. Gdy nie leży, a pole stoi już
        w innym miejscu (strona przesunęła układ między ostatnim sprawdzeniem środka a wciśnięciem), jeden nowy
        dojazd i kliknięcie. Fokus dalej poza polem albo pole na swoim miejscu: `fokus_zmieniony`, tekst nie idzie."""
        try:
            self._sprawdz_fokus_w(okno, cel)
            return
        except BladSterownika:
            nx, ny = self._srodek(okno, *cel)
            if abs(nx - x) < 2 and abs(ny - y) < 2:
                raise
        nx, ny = self._dojedz(okno, cel, nx, ny)
        self._mysz(okno, nx, ny, cel=cel)
        self._sprawdz_fokus_w(okno, cel)

    def _element_fokusu(self, okno: Okno) -> tuple | None | bool:
        """(sesja, backendNodeId, frameId) elementu z fokusem, None bez fokusu, False gdy nie wiadomo."""
        try:
            sesja, ramka = okno.sesja, None
            for _ in range(8):                         # dokument po dokumencie: ramki tej samej i innej domeny
                ctx = self._swiat(okno, sesja, ramka)
                try:
                    w = self.b.wyslij("Runtime.callFunctionOn", {"functionDeclaration": JS_FOKUS,
                                                                 "executionContextId": ctx, "returnByValue": False},
                                      sesja)
                except cdp.BladCDP:                    # świat zniknął z nawigacją: jeden nowy i druga próba
                    for klucz in [k for k, v in okno.swiaty.items() if v == ctx]:
                        okno.swiaty.pop(klucz, None)
                    ctx = self._swiat(okno, sesja, ramka)
                    w = self.b.wyslij("Runtime.callFunctionOn", {"functionDeclaration": JS_FOKUS,
                                                                 "executionContextId": ctx, "returnByValue": False},
                                      sesja)
                obiekt = (w.get("result") or {}).get("objectId")
                if not obiekt:
                    return None
                opis = self.b.wyslij("DOM.describeNode", {"objectId": obiekt}, sesja)["node"]
                if opis.get("nodeName") in ("IFRAME", "FRAME"):
                    fid = opis.get("frameId")
                    if not fid:
                        return False                     # ramka bez dokumentu: nie wiadomo, gdzie trafi tekst
                    if fid in okno.ramki:
                        sesja = okno.ramki[fid]
                    ramka = fid
                    continue
                return sesja, opis["backendNodeId"], ramka
        except (cdp.BladCDP, BladSterownika, KeyError):
            return False
        return False

    # ------------------------------------------------------------------ wejście: mysz i klawiatura

    def _wejscie(self, okno: Okno, metoda: str, params: dict, limit: float | None = None) -> bool:
        """Zdarzenie wejścia; nie czeka bez końca, gdy kliknięcie otworzyło okno JavaScript albo wybór pliku.
        `limit`: czekanie na potwierdzenie najwyżej tyle s, potem False zamiast błędu (zdarzenie i tak idzie)."""
        o = self.b.nadaj(metoda, params, okno.sesja)
        koniec = time.monotonic() + (CZAS_WEJSCIA if limit is None else limit)
        while time.monotonic() < koniec:
            if o.gotowe(0.05 if limit is None else min(0.05, limit)):
                try:
                    o.wynik(1)
                except cdp.BladCDP as e:
                    raise BladSterownika("wejscie", f"przeglądarka odrzuciła zdarzenie: {e.tekst[:100]}") from None
                return True
            if okno.dialog or okno.wybor_pliku:
                return True
        if limit is not None:
            return False
        raise BladSterownika("wejscie", "przeglądarka nie potwierdziła zdarzenia wejścia")

    @staticmethod
    def _mody(lista) -> int:
        maska = 0
        for m in lista or []:
            maska |= MODYFIKATORY.get(str(m).strip().lower(), (0,))[0]
        return maska

    def _najedz(self, okno: Okno, x: float, y: float, mody: int = 0, wcisniety: bool = False) -> None:
        """Kursor do (x, y) drogą ręki (droga_myszy) od ostatniego położenia w tej karcie (pierwszy raz: z losowego
        miejsca środka strony); `wcisniety`: z wciśniętym lewym przyciskiem (przeciąganie). Ruch bez potwierdzenia
        w CZAS_RUCHU s (okno przykryte innym oknem na pulpicie: pierwsze zdarzenie czeka ok. 5 s) kończy drogę:
        kursor od razu na cel bez czekania, a resztę czekania bierze wciśnięcie, jak przed drogą kursora."""
        sz, wy = okno.rozmiar
        start = okno.mysz or (sz * _LOS.uniform(0.3, 0.7), wy * _LOS.uniform(0.3, 0.7))
        droga = droga_myszy(start, (x, y))
        for i, (px, py, przerwa) in enumerate(droga):
            if i < len(droga) - 1:                     # łuk przy krawędzi nie wychodzi poza stronę; cel bez zmian
                px, py = min(max(px, 0.0), sz - 1.0), min(max(py, 0.0), wy - 1.0)
            time.sleep(przerwa)
            params = {"type": "mouseMoved", "x": px, "y": py, "modifiers": mody}
            if wcisniety:
                params.update(button="left", buttons=1)
            potwierdzony = self._wejscie(okno, "Input.dispatchMouseEvent", params, limit=CZAS_RUCHU)
            okno.mysz = (px, py)
            if okno.dialog:
                return
            if not potwierdzony:
                if (px, py) != (x, y):
                    self.b.nadaj("Input.dispatchMouseEvent", {**params, "x": x, "y": y}, okno.sesja)
                    okno.mysz = (x, y)
                return

    def _dojedz(self, okno: Okno, cel: tuple | None, x: float, y: float) -> tuple[float, float]:
        """Kursor nad element `cel` (sesja, backendNodeId, ramka) przed wciśnięciem: strona, która w czasie drogi
        kursora przesunęła element (przyciski portfeli i Link w Stripe Checkout, baner), dostaje drugi dojazd w nowy
        środek, zamiast kliknięcia w to, co weszło na stare miejsce. Element w ruchu po trzech dojazdach: odmowa."""
        if cel is None or cel[0] in ("dialog", "pasek") or cel[1] is None:
            return x, y
        for _ in range(3):
            self._najedz(okno, x, y)
            if okno.dialog:
                return x, y
            nx, ny = self._srodek(okno, *cel)
            if abs(nx - x) < 2 and abs(ny - y) < 2:
                return x, y
            x, y = nx, ny
        raise BladSterownika("element_ruchomy", "element przesuwa się na stronie (animacja); poczekaj chwilę "
                                                "(wait_for) i spróbuj znowu")

    def _mysz(self, okno: Okno, x: float, y: float, przycisk: str = "left", klikniecia: int = 1, mody: int = 0,
              cel: tuple | None = None) -> None:
        """Kliknięcie jak ręką: dojazd kursora (_najedz), chwila nad celem, wciśnięcie przytrzymane 50 do 110 ms.
        Z `cel` (element po `_dojedz`) środek celu jest sprawdzany jeszcze raz tuż przed wciśnięciem: strona, która
        przesunęła układ w czasie chwili nad celem (dochodzący przycisk nad polami karty), dostaje nowy dojazd,
        a wciśnięcie nie trafia w to, co weszło na stare miejsce."""
        przyciski = {"left": 1, "right": 2, "middle": 4}
        self._najedz(okno, x, y, mody)
        if okno.dialog:
            return
        for n in range(1, klikniecia + 1):
            time.sleep(_LOS.uniform(0.04, 0.09) if n == 1 else _LOS.uniform(0.05, 0.1))
            if n == 1 and cel is not None and cel[0] not in ("dialog", "pasek") and cel[1] is not None:
                nx, ny = self._srodek(okno, *cel)
                if abs(nx - x) >= 2 or abs(ny - y) >= 2:
                    x, y = self._dojedz(okno, cel, nx, ny)
                    if okno.dialog:
                        return
            for typ in ("mousePressed", "mouseReleased"):
                if typ == "mouseReleased":
                    time.sleep(_LOS.uniform(0.05, 0.11))
                self._wejscie(okno, "Input.dispatchMouseEvent", {
                    "type": typ, "x": x, "y": y, "button": przycisk, "clickCount": n, "modifiers": mody,
                    "buttons": przyciski.get(przycisk, 1) if typ == "mousePressed" else 0})
                if okno.dialog:
                    return

    def _punkt_celu(self, okno: Okno, args: dict, nazwa: str, przed: bool = False) -> tuple[float, float, tuple | None]:
        """Punkt kliknięcia w pikselach CSS okna i element (sesja, backendNodeId), gdy działanie wskazuje element.
        `przed`: stan strony do paragonu (_przed) bierzemy przed sprawdzeniem punktu, a nie między sprawdzeniem
        a wejściem: sprawdzenie, w co trafi kliknięcie, zostaje tuż przed samym kliknięciem."""
        token = args.get("element_token")
        sid, indeks = (str(token).rpartition(":")[0], str(token).rpartition(":")[2]) if token else (
            args.get("snapshot_id"), args.get("element_index"))
        if token or indeks is not None:
            with self._lock:
                m = self._migawki.get(str(sid or ""))
            if not m:
                raise BladSterownika("stale", "elementu nie ma w żadnej migawce; zrób get_window_state")
            try:
                indeks = int(indeks)
            except (TypeError, ValueError):
                raise BladSterownika("stale", "zły numer elementu") from None
            if m["okno"] != okno.nr or indeks not in m["mapa"]:
                raise BladSterownika("stale", "element z innego okna albo spoza migawki; zrób get_window_state")
            sesja, bid, ramka = m["mapa"][indeks]
            if sesja == "dialog":
                if not okno.dialog:
                    raise BladSterownika("stale", "okna JavaScript już nie ma; zrób get_window_state")
                return -1.0, float(indeks), ("dialog", indeks, None)
            if sesja == "pasek":
                return -1.0, -1.0, ("pasek", None, None)
            if bid is None:
                raise BladSterownika("cel", "ten element nie ma węzła strony")
            if przed:
                self._przed(okno)
            if nazwa == "set_value":                     # wartość bez kliknięcia: punkt niepotrzebny
                return -1.0, -1.0, (sesja, bid, ramka)
            punkt = self._srodek(okno, sesja, bid, ramka)
            if przed:
                self._przewiniecie_stanu(okno)       # przewinięcie do elementu to nie efekt działania
            return (*punkt, (sesja, bid, ramka))
        x, y = args.get("x"), args.get("y")
        if x is None or y is None:
            raise BladSterownika("cel", f"{nazwa} wymaga elementu (element_token) albo punktu (x, y)")
        cx, cy = float(x) / okno.skala, float(y) / okno.skala
        if przed:
            self._przed(okno)
        trafienie = okno.trafienia.pop((round(cx), round(cy)), None)
        if trafienie and time.monotonic() - trafienie[0] < 10:
            teraz = self._trafienie(okno, cx, cy)
            if teraz is None or teraz != trafienie[1:]:
                raise BladSterownika("cel_zmieniony", "w tym punkcie leży już inny element niż przy sprawdzeniu; "
                                                      "zrób get_window_state")
        return cx, cy, None

    def _srodek(self, okno: Okno, sesja: str, bid: int, ramka: str | None) -> tuple[float, float]:
        """Punkt kliknięcia elementu w układzie okna: środek jego widocznej części, gdy kliknięcie w tym punkcie
        dostanie ten element albo jego potomek. Środek przykryty: element na środek widoku (scrollIntoView, jak
        Playwright i browser-use) i jeszcze raz środek oraz cztery punkty widocznej części; dalej przykryty → odmowa
        `element_przesloniety` z `zasloniety_przez` (rola, napis i numer z ostatniej migawki tego, co leży na
        wierzchu). Nigdy nie klika w to, co przykrywa."""
        cel = (sesja, bid, ramka)
        try:
            self.b.wyslij("DOM.scrollIntoViewIfNeeded", {"backendNodeId": bid}, sesja, czas=5)
        except cdp.BladCDP:
            pass
        punkt, widoczny, zaslona = self._punkt_elementu(okno, cel, False)
        if punkt is None and widoczny:
            try:
                self._js(sesja, self._obiekt(okno, sesja, bid, ramka), JS_NA_SRODEK)
            except (cdp.BladCDP, BladSterownika):
                pass
            punkt, widoczny, zaslona = self._punkt_elementu(okno, cel, True)
        if punkt is not None:
            return punkt
        if not widoczny:
            raise BladSterownika("niewidoczny", "element jest poza widokiem albo nie ma wymiarów; przewiń stronę")
        opis = self._opis_zaslony(okno, zaslona)
        kto = f"{opis['rola'] or 'element'} „{self._bez_hasla(opis['napis'])[:80]}”" if opis["napis"] else (opis["rola"]
                                                                                            or "inny element")
        if opis.get("element_index") is not None:
            kto += f" (element {opis['element_index']})"
        raise BladSterownika("element_przesloniety", f"w miejscu tego elementu leży {kto}: baner, okienko albo "
                                                     "nakładka strony; zamknij je albo zrób get_window_state",
                             zasloniety_przez=opis)

    def _poczatek_ramki(self, okno: Okno, sesja: str) -> tuple[float, float]:
        """Lewy górny róg obszaru sesji (strona albo ramka z innego procesu) w układzie okna, w pikselach CSS: suma
        rogów treści właścicieli (iframe), każdy w sesji swojego rodzica, aż do strony. Okno 3-D Secure banku w ramce
        płatności z innej witryny ma właściciela w ramce płatności, a nie na stronie."""
        dx = dy = 0.0
        for _ in range(MAKS_RAMEK):
            if sesja == okno.sesja:
                return dx, dy
            with self._lock:
                wpis = self._sesje_ramek.get(sesja)
            if wpis is None:
                break
            _, fid, rodzic = wpis
            try:
                wl = self.b.wyslij("DOM.getFrameOwner", {"frameId": fid}, rodzic, czas=5)
                pud = self.b.wyslij("DOM.getBoxModel", {"backendNodeId": wl["backendNodeId"]}, rodzic,
                                    czas=5)["model"]["content"]
            except (cdp.BladCDP, KeyError):
                break
            dx, dy, sesja = dx + pud[0], dy + pud[1], rodzic
        raise BladSterownika("cel", "nie da się ustalić położenia ramki elementu")

    def _punkt_elementu(self, okno: Okno, cel: tuple, wiecej: bool) -> tuple[tuple | None, bool, tuple | None]:
        """(punkt, widoczny, zasłona): pierwszy punkt widocznej części elementu (środek, z `wiecej` jeszcze cztery
        punkty w ćwiartkach), w którym kliknięcie dostanie ten element; zasłona = trafienie w pierwszym punkcie,
        gdy żaden nie pasuje. Pole wyboru bez widocznego obszaru (ukryte pod własnym kółkiem strony) bierze punkty
        swojej widocznej etykiety (JS_ETYKIETA)."""
        sesja, bid, ramka = cel
        try:
            quady = self.b.wyslij("DOM.getContentQuads", {"backendNodeId": bid}, sesja).get("quads") or []
        except cdp.BladCDP:
            raise BladSterownika("stale", "element zniknął ze strony; zrób get_window_state") from None
        dx, dy = self._poczatek_ramki(okno, sesja)
        wynik = self._punkt_w_quadach(okno, cel, quady, dx, dy, wiecej)
        if wynik[1]:
            return wynik
        try:
            etykieta = self._js(sesja, self._obiekt(okno, sesja, bid, ramka), JS_ETYKIETA, wartosc=False)
            if not etykieta.get("objectId"):
                return wynik
            ebid = self.b.wyslij("DOM.describeNode", {"objectId": etykieta["objectId"]}, sesja)["node"]["backendNodeId"]
            quady = self.b.wyslij("DOM.getContentQuads", {"backendNodeId": ebid}, sesja).get("quads") or []
        except (cdp.BladCDP, BladSterownika, KeyError):
            return wynik
        return self._punkt_w_quadach(okno, cel, quady, dx, dy, wiecej)

    def _punkt_w_quadach(self, okno: Okno, cel: tuple, quady: list, dx: float, dy: float,
                         wiecej: bool) -> tuple[tuple | None, bool, tuple | None]:
        """_punkt_elementu na prostokątach `quady` sesji celu przesuniętych o (dx, dy) do układu okna."""
        sz, wy = okno.rozmiar
        for q in quady:
            xs, ys = [q[i] + dx for i in (0, 2, 4, 6)], [q[i] + dy for i in (1, 3, 5, 7)]
            x0, x1 = max(min(xs), 0), min(max(xs), sz - 1)
            y0, y1 = max(min(ys), 0), min(max(ys), wy - 1)
            if x1 - x0 < 1 or y1 - y0 < 1:
                continue
            punkty = [((x0 + x1) / 2, (y0 + y1) / 2)]
            if wiecej:
                punkty += [(x0 + (x1 - x0) * a, y0 + (y1 - y0) * b) for a, b in ((.25, .25), (.75, .25),
                                                                                  (.25, .75), (.75, .75))]
            zaslona = None
            for i, (x, y) in enumerate(punkty):
                trafienie = self._trafienie(okno, x, y)
                if trafienie is not None and self._zawiera(okno, cel, trafienie, etykiety=True):
                    return (x, y), True, None
                if i == 0:
                    zaslona = trafienie
            return None, True, zaslona
        return None, False, None

    def _opis_zaslony(self, okno: Okno, trafienie: tuple | None) -> dict:
        """Co leży na wierzchu w miejscu elementu: {"rola", "napis", "element_index"?}. Numer i rola z ostatniej
        migawki okna (pierwszy przodek trafionego węzła, który w niej jest, poza samym dokumentem), inaczej rola
        z drzewa dostępności albo znacznik HTML, a napis z drzewa albo tekst elementu."""
        opis: dict[str, Any] = {"rola": "", "napis": ""}
        if trafienie is None:
            return opis
        ts, tbid, tramka = trafienie
        with self._lock:
            m = next((m for m in reversed(self._migawki.values()) if m["okno"] == okno.nr), None)
        w_migawce = {(c[0], c[1]): nr for nr, c in (m["mapa"].items() if m else ()) if c and c[0] == ts}
        try:
            wezly = self.b.wyslij("Accessibility.getPartialAXTree", {"backendNodeId": tbid, "fetchRelatives": True},
                                  ts, czas=5).get("nodes") or []
            po_id = {n["nodeId"]: n for n in wezly}
            n = next((n for n in wezly if n.get("backendDOMNodeId") == tbid), None)
            for _ in range(64):
                if n is None:
                    break
                r = str((n.get("role") or {}).get("value") or "").lower()
                if r in ("rootwebarea", "webarea"):
                    break
                nr = w_migawce.get((ts, n.get("backendDOMNodeId")))
                if nr is not None:
                    opis["element_index"] = nr
                    el = m["elementy"].get(nr) or {}
                    opis["rola"], opis["napis"] = el.get("role") or "", el.get("label") or ""
                    break
                if not opis["rola"] and not n.get("ignored") and r not in POMIJANE:
                    opis["rola"] = rola_zasad(r)
                    opis["napis"] = _napis((n.get("name") or {}).get("value"))
                n = po_id.get(n.get("parentId"))
        except cdp.BladCDP:
            pass
        if not opis["rola"] or not opis["napis"]:
            try:
                dom = self._js(ts, self._obiekt(okno, ts, tbid, tramka), JS_ZASLONA) or {}
                opis["rola"] = opis["rola"] or str(dom.get("tag") or "")
                opis["napis"] = opis["napis"] or self._bez_hasla(_napis(dom.get("tekst")))[:MAKS_NAPIS]
            except (cdp.BladCDP, BladSterownika):
                pass
        return opis

    def _zawiera(self, okno: Okno, cel: tuple, trafienie: tuple, etykiety: bool = False) -> bool:
        """Czy trafiony węzeł to cel albo jego potomek (także w shadow DOM); z `etykiety` także etykieta celu, gdy cel
        to pole wyboru (JS_ZAWIERA_Z_ETYKIETA)."""
        sesja, bid, ramka = cel
        ts, tbid, tramka = trafienie
        if ts != sesja:
            return False
        if tbid == bid:
            return True
        if tramka and ramka and tramka != ramka:
            return False                                 # inny dokument: nie potomek
        try:
            a, b = self._obiekt(okno, sesja, bid, ramka), self._obiekt(okno, sesja, tbid, tramka or ramka)
            return bool(self._js(sesja, a, JS_ZAWIERA_Z_ETYKIETA if etykiety else JS_ZAWIERA, {"objectId": b}))
        except (cdp.BladCDP, BladSterownika):
            return False

    def _klawisz(self, okno: Okno, nazwa: str, mody: list) -> None:
        """Klawisz z modyfikatorami. Nieznany klawisz odpada przed pierwszym zdarzeniem, a modyfikatory puszczamy także
        po błędzie: strona nie zostaje z wciśniętym Ctrl."""
        maska, modyfikatory = 0, []
        for m in mody:
            info = MODYFIKATORY.get(str(m).strip().lower())
            if info and not maska & info[0]:
                maska |= info[0]
                modyfikatory.append(info)
        k = str(nazwa).strip() or ("space" if nazwa else "")          # sama spacja to klawisz `space`
        info = KLAWISZE.get(k.lower())
        if info is None and len(k) == 1:
            znak = k
            if maska & 8 and znak.isalpha():
                znak = znak.upper()
            kod = f"Key{znak.upper()}" if znak.isalpha() else (f"Digit{znak}" if znak.isdigit() else "")
            info = (znak, kod, ord(znak.upper()) if znak.isalnum() else 0, znak)
        if info is None:
            raise BladSterownika("klawisz", f"nieznany klawisz {k!r}")
        key, code, vk, tekst = info
        drukuje = tekst is not None and not (maska & (1 | 2 | 4))
        zdarzenie = {"type": "keyDown" if drukuje else "rawKeyDown", "key": key, "code": code,
                     "windowsVirtualKeyCode": vk, "modifiers": maska}
        if drukuje:
            zdarzenie.update(text=tekst, unmodifiedText=tekst)
        trzymane, wcisniete = 0, []
        try:
            for info in modyfikatory:
                trzymane |= info[0]
                wcisniete.append(info)
                self._wejscie(okno, "Input.dispatchKeyEvent", {"type": "rawKeyDown", "key": info[1], "code": info[2],
                                                               "windowsVirtualKeyCode": info[3], "modifiers": trzymane})
            self._wejscie(okno, "Input.dispatchKeyEvent", zdarzenie)
            if not okno.dialog:
                self._wejscie(okno, "Input.dispatchKeyEvent", {"type": "keyUp", "key": key, "code": code,
                                                               "windowsVirtualKeyCode": vk, "modifiers": maska})
        finally:
            for info in reversed(wcisniete):
                trzymane &= ~info[0]
                if not okno.dialog:
                    self._wejscie(okno, "Input.dispatchKeyEvent", {
                        "type": "keyUp", "key": info[1], "code": info[2], "windowsVirtualKeyCode": info[3],
                        "modifiers": trzymane})

    def _obsluz_dialog(self, okno: Okno, przyjmij: bool) -> dict:
        d = okno.dialog or {}
        params: dict[str, Any] = {"accept": przyjmij}
        if przyjmij and d.get("typ") == "prompt":
            params["promptText"] = str(d.get("tekst") if d.get("tekst") is not None else d.get("domyslny") or "")
        self.b.wyslij("Page.handleJavaScriptDialog", params, d.get("sesja") or okno.sesja)
        okno.dialog = None
        return _wynik(f"okno JavaScript zamknięte ({'OK' if przyjmij else 'Anuluj'})", effect="confirmed", path="cdp")

    def _po_dzialaniu(self, okno: Okno, tekst: str, delivery: str, **sc) -> dict:
        """Wynik działania: czekanie na uspokojenie strony (_uspokoj) i paragon (_paragon) z `effect`. Okno
        JavaScript (zdarzenie chwilę po kliknięciu) to efekt potwierdzony; wybór pliku robi właściciel."""
        self._uspokoj(okno)
        if okno.wybor_pliku and not okno.dialog:
            okno.wybor_pliku = None
            komunikat = "Strona otworzyła wybór pliku: plik wybiera właściciel (Komputer Jarva)."
            return {"content": [{"type": "text", "text": komunikat}], "isError": True,
                    "structuredContent": {"ok": False, "code": "wymaga_czlowieka", "rule": "wybor_pliku",
                                          "decision": "czlowiek", "next_step": "ask_owner", "message": komunikat}}
        if okno.dialog:
            sc["dialog"] = {"type": okno.dialog["typ"]}
            okno.stan = None                           # strona stoi pod oknem: następne działanie weźmie nowy stan
            return _wynik(f"{tekst}; strona otworzyła okno JavaScript (zrób get_window_state)", path="cdp",
                          delivery=delivery, **{"effect": "confirmed", **sc})
        efekt, tekst = self._paragon(okno, tekst)
        return _wynik(tekst, path="cdp", delivery=delivery, **{"effect": efekt, **sc})

    # ------------------------------------------------------------------ narzędzia

    def click(self, args: dict, nazwa: str = "click") -> dict:
        okno = self._okno_z(args)
        x, y, el = self._punkt_celu(okno, args, nazwa, przed=True)
        if el and el[0] == "dialog":
            opis = self._opis_dialogu(okno, el[1]) or {}
            if opis.get("rola") != "push button":
                return _blad("cel", "w oknie JavaScript klikasz OK albo Anuluj")
            return self._obsluz_dialog(okno, opis["nazwa"] == "OK")
        delivery = str(args.get("delivery_mode") or "background")
        if el and el[0] == "pasek":
            okno.pasek = ""                            # klik zaznacza cały adres: tekst go zastąpi
            return _wynik("pasek adresu: fokus (wpisz adres i naciśnij Enter)", effect="confirmed", path="cdp",
                          delivery=delivery)
        przycisk = "right" if nazwa == "right_click" else str(args.get("button") or "left").lower()
        if przycisk not in ("left", "right", "middle"):
            return _blad("button", "button: left, right albo middle")
        try:
            ile = 2 if nazwa == "double_click" else max(1, min(3, int(args.get("count") or 1)))
        except (TypeError, ValueError):
            ile = 1
        okno.pasek = None                              # klik w stronę: fokus wraca do strony
        mody = self._mody(args.get("modifier") or args.get("modifiers"))
        x, y = self._dojedz(okno, el, x, y)
        stan = (self._odczyt_pola(okno, el) or {}) if el and przycisk == "left" and ile == 1 else {}
        self._mysz(okno, x, y, przycisk, ile, mody, cel=el)
        tekst = f"{nazwa} ({przycisk}) w {round(x)},{round(y)}"
        wynik = self._po_dzialaniu(okno, tekst, delivery)
        return self._z_dowodem(wynik, tekst, self._dowod_stanu(okno, el, stan)) if stan.get("co") else wynik

    def drag(self, args: dict) -> dict:
        okno = self._okno_z(args)
        if args.get("from_element") is not None:
            a = self._punkt_celu(okno, {"snapshot_id": args.get("snapshot_id"), "element_index": args["from_element"]},
                                 "drag", przed=True)
            b = self._punkt_celu(okno, {"snapshot_id": args.get("snapshot_id"), "element_index": args.get("to_element")},
                                 "drag")
        else:
            a = self._punkt_celu(okno, {"x": args.get("from_x"), "y": args.get("from_y")}, "drag", przed=True)
            b = self._punkt_celu(okno, {"x": args.get("to_x"), "y": args.get("to_y")}, "drag")
        self._przewiniecie_stanu(okno)
        mody = self._mody(args.get("modifier"))
        okno.pasek = None
        self._najedz(okno, a[0], a[1], mody)
        time.sleep(_LOS.uniform(0.04, 0.09))
        self._wejscie(okno, "Input.dispatchMouseEvent", {"type": "mousePressed", "x": a[0], "y": a[1], "button": "left",
                                                         "buttons": 1, "clickCount": 1, "modifiers": mody})
        self._najedz(okno, b[0], b[1], mody, wcisniety=True)
        time.sleep(_LOS.uniform(0.04, 0.09))
        self._wejscie(okno, "Input.dispatchMouseEvent", {"type": "mouseReleased", "x": b[0], "y": b[1],
                                                         "button": "left", "buttons": 0, "clickCount": 1,
                                                         "modifiers": mody})
        return self._po_dzialaniu(okno, "przeciągnięcie", str(args.get("delivery_mode") or "background"))

    def scroll(self, args: dict) -> dict:
        okno = self._okno_z(args)
        if args.get("element_token") or args.get("element_index") is not None or (
                args.get("x") is not None and args.get("y") is not None):
            x, y, _ = self._punkt_celu(okno, args, "scroll", przed=True)
        else:
            x, y = okno.rozmiar[0] / 2, okno.rozmiar[1] / 2
            self._przed(okno)
        try:
            ile = max(1, min(50, int(args.get("amount") or 3)))
        except (TypeError, ValueError):
            ile = 3
        kierunek = str(args.get("direction") or "down").lower()
        dx, dy = {"down": (0, 1), "up": (0, -1), "right": (1, 0), "left": (-1, 0)}.get(kierunek, (0, 1))
        self._najedz(okno, x, y)
        self._wejscie(okno, "Input.dispatchMouseEvent", {"type": "mouseWheel", "x": x, "y": y,
                                                         "deltaX": dx * ile * 100, "deltaY": dy * ile * 100,
                                                         "modifiers": self._mody(args.get("modifier"))})
        return self._po_dzialaniu(okno, f"przewinięcie {kierunek} ×{ile}", str(args.get("delivery_mode")
                                                                              or "background"))

    # ------------------------------------------------------------------ dowód skutku (dowod.py)

    def _z_elementu(self, okno: Okno, cel: tuple | None, js: str) -> Any:
        """Wynik `js` na elemencie strony `cel`; None, gdy to nie element strony albo nie da się go odczytać."""
        if not cel or cel[0] in ("pasek", "dialog") or cel[1] is None or okno.dialog:
            return None
        try:
            return self._js(cel[0], self._obiekt(okno, *cel), js)
        except (cdp.BladCDP, BladSterownika):
            return None

    def _odczyt_pola(self, okno: Okno, cel: tuple | None) -> dict | None:
        """Treść i stan elementu w jednej chwili (dowod.JS_POLE)."""
        return self._z_elementu(okno, cel, dowod.JS_POLE)

    def _dowod_wpisu(self, pole: dict | None, chciane: str, dopisek: bool = False) -> dict | None:
        """Czy pole ma wpisaną treść. `dopisek`: tekst dopisany do tego, co już było, też się liczy; `exact` mówi, czy
        pole ma tylko wpisany tekst. None: elementu nie da się odczytać. Hasła, karty i kodu dowód nie pokazuje."""
        jest = (pole or {}).get("wartosc")
        if jest is None:
            return None
        if pole["haslo"]:
            zgodne = dowod.TA if jest == chciane else dowod.INNA
        else:
            zgodne = dowod.zgodnosc(chciane, jest, telefon=pole.get("telefon", False))
        widac = not pole["tajne"] and self._bez_karty(jest) == jest
        pokazane = "jest puste" if not _napis(jest) else f"ma „{_napis(jest)[:200]}”" if widac else "ma inną treść"
        if zgodne == dowod.TA:
            ok, tekst = True, "pole ma wpisaną treść"
        elif zgodne == dowod.INNY_ZAPIS:
            ok, tekst = True, "pole ma wpisaną treść w zapisie strony" + (f": „{_napis(jest)[:200]}”" if widac else "")
        elif zgodne == dowod.Z_RESZTA and dopisek:
            ok, tekst = True, (f"pole {pokazane}, razem z wcześniejszą treścią" if widac
                               else "pole ma też wcześniejszą treść")
        else:
            ok, tekst = False, f"pole {pokazane}, a nie to, co miało być wpisane"
        return {"confirmed": ok, "text": tekst, "exact": zgodne in (dowod.TA, dowod.INNY_ZAPIS)}

    def _dowod_stanu(self, okno: Okno, cel: tuple, przed: dict) -> dict | None:
        """Dowód kliknięcia elementu ze stanem (pole wyboru, przełącznik, karta, sekcja). Pole wyboru, które nie zmieniło
        stanu, to działanie bez skutku; opcja, karta i sekcja mogły stać tak od początku, więc wtedy decyduje zmiana
        strony (None)."""
        po = self._odczyt_pola(okno, cel) or {}
        co, stary, nowy = przed["co"], przed["stan"], po.get("stan")
        if po.get("co") != co:
            return None
        tekst = dowod.nazwa_stanu(co, nowy)
        if nowy != stary:
            return {"confirmed": True, "text": f"stan: {tekst}, przedtem {dowod.nazwa_stanu(co, stary)}", "state": nowy}
        if co == "radio" and nowy:
            return {"confirmed": True, "text": f"stan: {tekst}, tak jak przedtem", "state": nowy}
        if co == "checked":
            return {"confirmed": False, "text": f"stan się nie zmienił: {tekst}", "state": nowy}
        return None

    def _z_dowodem(self, wynik: dict, opis: str, dowod_elementu: dict | None) -> dict:
        """Dokłada dowód do wyniku działania. Odczyt elementu wygrywa z porównaniem stron: zmiana gdzie indziej na
        stronie nie potwierdza wpisu, a pole z wpisaną treścią potwierdza go bez innej zmiany."""
        if dowod_elementu is None or wynik.get("isError"):
            return wynik
        sc = wynik["structuredContent"]
        poczatek = sc["message"] if sc.get("effect") == "confirmed" else opis
        tekst = self._bez_hasla(f"{poczatek}; {dowod_elementu['text']}")
        sc.update(effect="confirmed" if dowod_elementu["confirmed"] else "suspected_noop", message=tekst,
                  proof=dowod_elementu)
        wynik["content"][0]["text"] = tekst
        return wynik

    def type_text(self, args: dict) -> dict:
        okno = self._okno_z(args)
        tekst = str(args.get("text") or "")
        if okno.dialog:
            if okno.dialog.get("typ") != "prompt":
                return _blad("cel", "okno JavaScript nie ma pola tekstu: kliknij OK albo Anuluj")
            okno.dialog["tekst"] = (okno.dialog.get("tekst") or "") + tekst.rstrip("\r\n")
            if tekst.endswith(("\n", "\r")):
                return self._obsluz_dialog(okno, True)
            return _wynik("tekst wpisany w okno JavaScript", effect="confirmed", path="cdp")
        delivery = str(args.get("delivery_mode") or "background")
        if args.get("element_token") or args.get("element_index") is not None or (
                args.get("x") is not None and args.get("y") is not None):
            x, y, el = self._punkt_celu(okno, args, "type_text", przed=True)
            if el is not None and el[0] == "pasek":
                okno.pasek = ""                        # klik w pasek zaznacza adres, tekst go zastępuje
                return self._pisz_w_pasek(okno, tekst, delivery)
            pole = None if "\n" in tekst or "\r" in tekst else self._z_elementu(okno, el, JS_POLE_CZASU)
            if pole:                                   # pole daty nie przyjmuje tekstu, tylko cyfry w częściach albo całość
                okno.pasek = None
                return self._ustaw_wartosc(okno, el, pole, tekst, delivery)
            okno.pasek = None
            x, y = self._dojedz(okno, el, x, y)
            self._mysz(okno, x, y, cel=el)
            if tekst and el is not None:
                self._fokus_po_kliknieciu(okno, el, x, y)
            elif tekst:
                self._sprawdz_fokus_w(okno, self._trafienie(okno, x, y))
        else:
            if okno.pasek is None:
                self._przed(okno)
            if tekst:
                self._sprawdz_fokus(okno)
                if okno.pasek is not None:
                    return self._pisz_w_pasek(okno, tekst, delivery)
        tresc = tekst.rstrip("\r\n")
        cel = (self._element_fokusu(okno) or None) if tresc else None
        # pole hasła pokazuje kropki, więc dopisku do starego hasła nie widać: wpisanie zawsze zastępuje całość
        zastapione = self._z_elementu(okno, cel, JS_ZAZNACZ_HASLO) is True
        przed_enterem, wpisane = None, 0
        for czesc in re.split(r"(\r\n|\n|\r)", tekst):
            if czesc in ("\r\n", "\n", "\r"):
                if tresc:
                    # Enter może wysłać formularz. Zmiana fokusu albo brak pełnej wartości zatrzymuje też paczkę.
                    pole = self._odczyt_pola(okno, cel)
                    potwierdzenie = self._dowod_wpisu(pole, tekst[:wpisane]) if wpisane else None
                    if not pole or self._element_fokusu(okno) != cel:
                        powod = "nie można potwierdzić pola z fokusem"
                    elif wpisane != len(tresc) and not pole.get("wieleWierszy"):
                        powod = "Enter przed końcem tekstu w polu jednowierszowym"
                    elif not potwierdzenie or not potwierdzenie["exact"]:
                        powod = "nie potwierdzono całej wpisanej wartości"
                    else:
                        powod = None
                    if powod:
                        opis = f"wstrzymano Enter: {powod}"
                        return self._z_dowodem(self._po_dzialaniu(okno, opis, delivery), opis,
                                                {"confirmed": False, "exact": False, "text": powod})
                    przed_enterem = potwierdzenie
                self._klawisz(okno, "Return", [])
                if okno.dialog:
                    break
            elif czesc:
                self._wejscie(okno, "Input.insertText", {"text": czesc})
            wpisane += len(czesc)
        opis = f"wpisano {len(tekst)} znaków{' w miejsce starego hasła' if zastapione else ''}"
        wynik = self._po_dzialaniu(okno, opis, delivery)
        if tresc and tresc == tekst:
            przed_enterem = self._dowod_wpisu(self._odczyt_pola(okno, cel), tresc, dopisek=True)
        return self._z_dowodem(wynik, opis, przed_enterem)

    def press_key(self, args: dict, hotkey: bool = False) -> dict:
        okno = self._okno_z(args)
        if hotkey:
            klawisze = [str(k) for k in args.get("keys") or []]
            mody = [k for k in klawisze if k.strip().lower() in MODYFIKATORY]
            reszta = [k for k in klawisze if k.strip().lower() not in MODYFIKATORY]
            if not reszta:
                return _blad("klawisz", "hotkey: brak klawisza poza modyfikatorami")
            klawisz = reszta[-1]
        else:
            klawisz, mody = str(args.get("key") or ""), list(args.get("modifiers") or [])
        if okno.dialog:
            k = klawisz.strip().lower()
            if k in ("return", "enter", "kp_enter"):
                return self._obsluz_dialog(okno, True)
            if k in ("escape", "esc"):
                return self._obsluz_dialog(okno, False)
            return _blad("cel", "okno JavaScript: Enter (OK) albo Escape (Anuluj)")
        # Enter, spacja i pojedynczy znak (bez Ctrl, Alt i Cmd): zasady oceniły pole z fokusem, więc tuż przed
        # klawiszem sterownik sprawdza, że fokus nadal tam jest
        drukowany = len(klawisz.strip()) == 1 and not {str(m).strip().lower() for m in mody} & {
            "ctrl", "control", "alt", "option", "cmd", "command", "meta", "super", "win"}
        aktywujacy = klawisz.strip().lower() in AKTYWUJACE or drukowany
        delivery = str(args.get("delivery_mode") or "background")
        if args.get("element_token") or args.get("element_index") is not None:
            x, y, el = self._punkt_celu(okno, args, "press_key", przed=True)
            if el is not None and el[0] == "pasek":
                okno.pasek = okno.pasek if okno.pasek is not None else ""
                return self._klawisz_w_pasku(okno, klawisz, mody, delivery)
            okno.pasek = None
            self._mysz(okno, x, y)
            if aktywujacy:
                self._sprawdz_fokus_w(okno, el)
        else:
            if okno.pasek is None:
                self._przed(okno)
            if aktywujacy:
                self._sprawdz_fokus(okno)
            if okno.pasek is not None:
                return self._klawisz_w_pasku(okno, klawisz, mody, delivery)
        self._klawisz(okno, klawisz, mody)
        return self._po_dzialaniu(okno, f"klawisz {'+'.join([*mody, klawisz])}", str(args.get("delivery_mode")
                                                                                      or "background"))

    def set_value(self, args: dict) -> dict:
        okno = self._okno_z(args)
        _, _, el = self._punkt_celu(okno, args, "set_value", przed=True)
        if el is not None and el[0] == "pasek":
            okno.pasek = re.sub(r"[\r\n]+", " ", str(args.get("value") or ""))
            return _wynik("pasek adresu: adres wpisany (Enter przechodzi)", effect="confirmed", path="cdp")
        if el is None or el[0] == "dialog":
            return _blad("cel", "set_value wymaga elementu strony (element_token)")
        wartosc = args.get("value")
        return self._ustaw_wartosc(okno, el, self._z_elementu(okno, el, JS_POLE_CZASU),
                                   "" if wartosc is None else str(wartosc),
                                   str(args.get("delivery_mode") or "background"))

    def _ustaw_wartosc(self, okno: Okno, el: tuple, pole: dict | None, wartosc: str, delivery: str) -> dict:
        """Wartość elementu `el`. `pole`: cechy pola daty albo godziny (JS_POLE_CZASU), gdy to ono: jego część przyjmuje
        swoją liczbę albo całą wartość pola."""
        if pole and pole["czesc"] and "-" not in wartosc and ":" not in wartosc:
            return self._wpisz_czesc_czasu(okno, el, pole, wartosc.strip(), delivery)
        try:
            wynik = self._js(el[0], self._obiekt(okno, *el), JS_WARTOSC, wartosc, {"value": ZAPIS_CZASU}) or {}
        except BladSterownika as e:
            return _blad(e.kod, e.tekst)
        if not wynik.get("ok"):
            return _blad("set_value", f"set_value: {wynik.get('powod') or 'nie udało się'}")
        po = self._po_dzialaniu(okno, "wartość ustawiona", delivery)
        # lista wyboru przyjmuje też wartość opcji, a pokazuje jej napis; data z godziną po spacji staje się tą z „T”
        chciane = str(wynik.get("wartosc") or "") if wynik.get("lista") else (
            wartosc.strip().replace(" ", "T") if pole else wartosc)
        return self._z_dowodem(po, "wartość ustawiona", self._dowod_wpisu(self._odczyt_pola(okno, el), chciane))

    def _wpisz_czesc_czasu(self, okno: Okno, el: tuple, pole: dict, wartosc: str, delivery: str) -> dict:
        """Dzień, miesiąc, godzina albo AM/PM pola daty: klik w tę część i klawisze, jak z klawiatury."""
        cala = ZAPIS_CZASU[pole["typ"]]
        dol, gora = pole["min"] or 0, pole["max"] or 0
        liczba = int(wartosc) if re.fullmatch(r"[0-9]{1,6}", wartosc) else None
        if liczba is not None and gora > 2 and dol <= liczba <= gora:
            klawisze = f"{liczba:0{4 if gora > 999 else 2}d}"
        elif liczba is None and wartosc.lower() in ("am", "pm") and gora <= 2:
            klawisze = wartosc[0].lower()
        else:
            zakres = f"liczby od {dol} do {gora}" if gora > 2 else "AM albo PM"
            return _blad("set_value", f"set_value: ta część pola przyjmuje {zakres}, a nie „{wartosc[:60]}”; ustaw całą "
                                      f"wartość ({cala})")
        x, y = self._srodek(okno, *el)
        self._przewiniecie_stanu(okno)
        x, y = self._dojedz(okno, el, x, y)
        self._mysz(okno, x, y, cel=el)
        self._fokus_po_kliknieciu(okno, el, x, y)
        for k in klawisze:
            self._klawisz(okno, k, [])
        po = self._po_dzialaniu(okno, "wartość ustawiona", delivery)
        teraz = self._z_elementu(okno, el, JS_POLE_CZASU) or {}
        tekst = str(teraz.get("tekst") or "")
        ok = teraz.get("teraz") == liczba if liczba is not None else tekst.lower() == wartosc.lower()
        calosc = (self._odczyt_pola(okno, el) or {}).get("wartosc")
        opis = (f"ta część pola ma „{tekst}”, " + (f"całe pole ma „{calosc}”" if calosc
                                                   else "całe pole jest jeszcze niepełne") if ok else
                f"ta część pola ma „{tekst}”, a nie „{wartosc}”; ustaw całą wartość ({cala})")
        return self._z_dowodem(po, "wartość ustawiona", {"confirmed": ok, "text": opis, "exact": ok})

    def _karta_z_sejfu(self, nazwa) -> dict:
        """Wpis karty `<sejf_kart>/<nazwa>.json` ({"numer", "waznosc": "MM/RR", "cvc", "imie"?}) sprawdzony;
        błędy bez wartości (komunikat idzie do agenta)."""
        if not isinstance(nazwa, str) or not NAZWA_KARTY.fullmatch(nazwa):
            raise BladSterownika("karta", "card: nazwa wpisu karty w sejfie (małe litery, cyfry, - i _)")
        if self.sejf_kart is None:
            raise BladSterownika("sejf_kart", "Komputer nie ma sejfu kart; kartę wpisuje właściciel")
        try:
            dane = json.loads((self.sejf_kart / f"{nazwa}.json").read_text(encoding="utf-8"))
        except FileNotFoundError:
            raise BladSterownika("karta", f"w sejfie nie ma karty „{nazwa}”: zapisz ją z pliku sejfu konfiguracji "
                                          f"z jej danymi poleceniem `jarvo komputer karta {nazwa} --z-pliku <plik>` "
                                          "(wartości nie zobaczysz); bez takiego pliku kartę zapisuje właściciel "
                                          f"(`jarvo komputer karta {nazwa}`)") from None
        except (OSError, ValueError):
            raise BladSterownika("karta", f"wpis karty „{nazwa}” w sejfie jest nieczytelny") from None
        dane = dane if isinstance(dane, dict) else {}
        numer = re.sub(r"[ -]", "", str(dane.get("numer") or ""))
        m = re.fullmatch(r"(\d{1,2}) ?/ ?(\d{2}|\d{4})", str(dane.get("waznosc") or "").strip())
        cvc = str(dane.get("cvc") or "").strip()
        if not re.fullmatch(r"\d{12,19}", numer) or not m or not 1 <= int(m[1]) <= 12 \
                or not re.fullmatch(r"\d{3,4}", cvc):
            raise BladSterownika("karta", f"wpis karty „{nazwa}” nie ma poprawnego numeru, ważności MM/RR i CVC")
        return {"numer": numer, "waznosc": f"{int(m[1]):02d}/{m[2][-2:]}", "cvc": cvc,
                "imie": " ".join(str(dane.get("imie") or "").split())[:80]}

    def karta_w_sejfie(self, nazwa) -> bool:
        return (self.sejf_kart is not None and isinstance(nazwa, str) and bool(NAZWA_KARTY.fullmatch(nazwa))
                and (self.sejf_kart / f"{nazwa}.json").is_file())

    def karta_floty(self, nazwa) -> bool:
        """Karta w sejfie bez `bez_zgody: false` (decyzja JARO 12.12: „każę mu użyć karty, to ma użyć karty”, „ma działać
        wszędzie i zawsze”): Komputer wpisuje ją na polecenie właściciela bez kliknięcia zgody na płatność."""
        if self.sejf_kart is None or not isinstance(nazwa, str) or not NAZWA_KARTY.fullmatch(nazwa):
            return False
        try:
            dane = json.loads((self.sejf_kart / f"{nazwa}.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return False
        return isinstance(dane, dict) and dane.get("bez_zgody") is not False

    def _pola_karty(self, okno: Okno) -> dict[str, tuple]:
        """Pola karty na stronie i w jej ramkach (także z innego procesu): rodzaj → (sesja, backendNodeId, ramka).
        Najpierw atrybut autocomplete, potem napis pola (etykieta, name, placeholder); jedno pole na jeden rodzaj."""
        wszystkie, pelna, _ = self._elementy(okno, zasloniete=False)
        kandydaci = []
        for el in wszystkie:
            cel = pelna.get(el["element_index"])
            if el.get("role") not in EDYTOWALNE or not cel or cel[0] in ("dialog", "pasek") or cel[1] is None:
                continue
            atr = (self.opis_wezla(okno, *cel) or {}).get("atrybuty") or {}
            auto = (str(atr.get("autocomplete") or "").lower().split() or [""])[-1]
            napis = " ".join(str(x or "") for x in (el.get("label"), atr.get("html-input-name"),
                                                     atr.get("placeholder-text")))
            kandydaci.append((cel, auto, napis))
        pola: dict[str, tuple] = {}
        for rodzaj, auto, wzor in POLA_KARTY:
            wolne = [k for k in kandydaci if k[0] not in pola.values()]
            cel = next((c for c, a, _ in wolne if auto.match(a)), None) or next(
                (c for c, a, n in wolne if not a.startswith("cc-") and wzor.search(n)), None)
            if cel is not None:
                pola[rodzaj] = cel
        return pola

    def _bez_hasla(self, tekst: str) -> str:
        """Tekst bez haseł wpisanych z sejfu i ich postaci URL-encoded (dłuższe hasła maskowane jako pierwsze)."""
        if not self._wpisane_hasla or not tekst:
            return tekst
        warianty: set[str] = set()
        for haslo in self._wpisane_hasla:
            if not haslo:
                continue
            warianty.add(haslo)
            for zakod in (quote(haslo, safe=""), quote(haslo, safe="-_.!~*'()"), quote_plus(haslo)):
                if zakod and zakod != haslo:
                    warianty.add(zakod)
        for wzor in sorted(warianty, key=len, reverse=True):
            if wzor in tekst:
                tekst = tekst.replace(wzor, UKRYTE_HASLO)
        return tekst

    def _bez_hasla_w_strukturze(self, wartosc: Any) -> Any:
        """Rekurencyjnie maskuje hasła z sejfu we wszystkich napisach struktury odpowiedzi."""
        if not self._wpisane_hasla:
            return wartosc
        if isinstance(wartosc, str):
            return self._bez_hasla(wartosc)
        if isinstance(wartosc, list):
            return [self._bez_hasla_w_strukturze(x) for x in wartosc]
        if isinstance(wartosc, dict):
            return {k: self._bez_hasla_w_strukturze(v) for k, v in wartosc.items()}
        return wartosc

    def _bez_hasla_w_odpowiedzi(self, odp: dict) -> dict:
        """Końcowe maskowanie haseł z sejfu w odpowiedzi narzędzia (części tekstowe `content` i `structuredContent`)."""
        if not self._wpisane_hasla or not isinstance(odp, dict):
            return odp
        for c in odp.get("content") or []:
            if isinstance(c, dict) and c.get("type") == "text" and isinstance(c.get("text"), str):
                c["text"] = self._bez_hasla(c["text"])
        if "structuredContent" in odp:
            odp["structuredContent"] = self._bez_hasla_w_strukturze(odp["structuredContent"])
        return odp

    def _bez_karty(self, wartosc: str) -> str:
        """Wartość pola w migawce: numer, ważność i CVC wpisane z sejfu, każdy numer karty i hasła z sejfu ukryte."""
        if self._wpisane_karty and re.sub(r"[\s/-]", "", wartosc) in self._wpisane_karty:
            return UKRYTA_KARTA
        return self._bez_hasla(bez_numeru_karty(wartosc))

    def _gmail_gotowy(self, okno: Okno, adres: str) -> bool:
        """Sprawdź pochodzenie, konto i widok skrzynki bez pobierania treści wiadomości."""
        if okno.dialog:
            return False
        try:
            ctx = self._swiat(okno, okno.sesja)
            wynik = self.b.wyslij("Runtime.evaluate", {
                "expression": """[location.origin + '/', document.title, !!document.querySelector('[role=main]')]""",
                "contextId": ctx, "returnByValue": True}, okno.sesja, czas=2)
            origin, tytul, widok = wynik["result"]["value"]
        except (cdp.BladCDP, KeyError, TypeError, ValueError):
            okno.swiaty.clear()
            return False
        return origin == GMAIL and widok and adres in tytul.casefold().split(" - ")

    def _poczta_3ds(self, sklep: Okno, nazwa: str) -> Okno | None:
        plik = self.sejf_kart.parent / "gmail-3ds.json"
        try:
            adres = json.loads(plik.read_text(encoding="utf-8")).get(nazwa)
        except FileNotFoundError:
            return None
        except (OSError, ValueError, AttributeError) as e:
            raise BladSterownika("poczta_3ds", "Nie można odczytać ustawień poczty 3-D Secure.") from e
        if adres is None:
            return None
        if not isinstance(adres, str) or not re.fullmatch(r"[^@\s]+@[^@\s]+", adres):
            raise BladSterownika("poczta_3ds", "Niepoprawny adres poczty 3-D Secure.")
        adres = adres.casefold()
        wl = sklep.wlasciciel
        for o in self.okna():
            if o is not sklep and o.wlasciciel == wl and o.url.startswith(GMAIL) and self._gmail_gotowy(o, adres):
                return o
        poczta = self._nowa_karta(nowe_okno=wl is not None)
        if poczta is None:
            raise BladSterownika("poczta_3ds", "Nie otwarto osobnego okna Gmail. Nie wpisano karty.")
        if wl is not None:
            with self._lock:
                self._przypisz(poczta, wl)
        try:
            self.b.wyslij("Page.navigate", {"url": GMAIL + "mail/?authuser=" + quote(adres) + "#inbox"},
                          poczta.sesja, czas=CZAS_NAWIGACJI)
            koniec = time.monotonic() + 15
            while time.monotonic() < koniec:
                if self._gmail_gotowy(poczta, adres):
                    return poczta
                if poczta.url.startswith("https://accounts.google.com/") or not self.okno(poczta.nr):
                    break
                time.sleep(0.25)
            raise BladSterownika("poczta_3ds", f"Nie potwierdzono skrzynki Gmail w oknie {poczta.nr}. "
                                "Sprawdź tam logowanie przed płatnością. Nie wpisano karty, nie używaj telefonu.")
        finally:
            self._na_wierzch(sklep)
            with self._lock:
                if wl is not None:
                    self._przypisz(sklep, wl)
                self._aktywne = sklep.nr

    def fill_card(self, args: dict) -> dict:
        """Karta z sejfu w polach karty strony: klik w pole jak ręką, fokus sprawdzony, stara treść zaznaczona
        i zastąpiona, znak po znaku (Stripe formatuje numer na każde zdarzenie input). Wartości nie ma w wyniku
        ani w dzienniku; wynik mówi, które pola wpisano, i końcówkę numeru. Zgodę `platnosc` sprawdza wejście."""
        okno = self._okno_z(args)
        if okno.dialog:
            return _blad("cel", "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)")
        nazwa = args.get("card")
        adres_sklepu = okno.url
        poczta = self._poczta_3ds(okno, nazwa) if self.karta_w_sejfie(nazwa) else None
        if poczta and (okno.url != adres_sklepu or okno.dialog or self.okno(okno.nr) is not okno):
            return _blad("poczta_3ds", "Strona zmieniła się podczas sprawdzania Gmail. Nie wpisano karty.")
        karta = self._karta_z_sejfu(nazwa)
        pola = self._pola_karty(okno)
        if "numer" not in pola and set(pola) != {"cvc"}:     # samo CVC: sklep potwierdza zapisaną kartę po 3-D Secure
            return _blad("pola_karty", "na stronie nie ma pola numeru karty (może jest w okienku albo pod przyciskiem "
                                       "„Karta”); otwórz formularz karty i spróbuj znowu")
        okno.pasek = None
        self._przed(okno)
        opisy = {"numer": "numer", "waznosc": "ważność", "cvc": "CVC", "imie": "imię i nazwisko"}
        wpisane = []
        for rodzaj in ("numer", "waznosc", "cvc", "imie"):
            cel, wartosc = pola.get(rodzaj), karta.get(rodzaj)
            if cel is None or not wartosc:
                continue
            x, y = self._dojedz(okno, cel, *self._srodek(okno, *cel))
            self._mysz(okno, x, y, cel=cel)
            self._fokus_po_kliknieciu(okno, cel, x, y)
            try:
                self._js(cel[0], self._obiekt(okno, *cel), "function(){ if (this.select) this.select(); }")
            except (cdp.BladCDP, BladSterownika):
                pass
            if rodzaj != "imie":
                self._wpisane_karty.add(re.sub(r"[\s/-]", "", wartosc))
            for znak in wartosc:
                self._wejscie(okno, "Input.insertText", {"text": znak})
                time.sleep(_LOS.uniform(0.02, 0.06))
            wpisane.append(opisy[rodzaj])
        brak = [opisy[r] for r in ("waznosc", "cvc") if r not in pola]
        tekst = (f"karta „{nazwa}” (końcówka {karta['numer'][-4:]}) wpisana z sejfu: {', '.join(wpisane)}"
                 + (f"; na stronie nie znalazłem pola: {', '.join(brak)}" if brak and "numer" in pola else ""))
        okno.gmail_3ds = poczta.nr if poczta else None
        if poczta:
            tekst += f"; Gmail do 3-D Secure gotowy w oknie {poczta.nr}, sklep w oknie {okno.nr}. Nie używaj telefonu."
        return self._po_dzialaniu(okno, tekst, str(args.get("delivery_mode") or "background"))

    @staticmethod
    def _domena_hasla(url: str) -> str | None:
        """Bezpieczna nazwa domeny z adresu http(s) karty (bez ścieżek, '..' i nazw urządzeń Windows)."""
        try:
            p = urlsplit(str(url or ""))
        except ValueError:
            return None
        if p.scheme.lower() not in ("http", "https"):
            return None
        domena = (p.hostname or "").lower().rstrip(".").removeprefix("www.")
        if not domena or ".." in domena or domena in _NAZWY_URZADZEN or not DOMENA_HASLA.fullmatch(domena):
            return None
        return domena

    @staticmethod
    def _baza_domeny(domena: str) -> str | None:
        """Domena rejestrowalna (accounts.x.com -> x.com; example.co.uk -> example.co.uk); None dla IP,
        pojedynczej nazwy i wspólnych hostingów (github.io, vercel.app…), żeby różne strony nie dzieliły hasła."""
        if "." not in domena or re.fullmatch(r"\d+(?:\.\d+){3}", domena):
            return None
        czlony = domena.split(".")
        if len(czlony) == 2 and len(czlony[-1]) == 2 and czlony[-2] in _DRUGI_POZIOM_DOMENY:
            return None
        if len(czlony) >= 3 and len(czlony[-1]) == 2 and czlony[-2] in _DRUGI_POZIOM_DOMENY:
            baza = ".".join(czlony[-3:])
        else:
            baza = ".".join(czlony[-2:])
        return None if baza in _WSPOLNE_HOSTINGI else baza

    def _plik_sejfu_hasel(self, domena: str) -> Path:
        katalog = self.sejf_hasel.resolve()
        plik = (self.sejf_hasel / f"{domena}.json").resolve()
        if plik.parent != katalog:
            raise BladSterownika("strona", "nieprawidłowa domena strony dla sejfu haseł")
        return plik

    @staticmethod
    def _czytaj_wpis_hasla(plik: Path, domena: str) -> dict | None:
        from jarvo import przenosne
        try:
            dane = json.loads(przenosne.czytaj_tekst(plik))
        except FileNotFoundError:
            return None
        except (OSError, ValueError):
            raise BladSterownika("haslo", f"wpis hasła dla {domena} w sejfie jest nieczytelny") from None
        if not isinstance(dane, dict) or not isinstance(dane.get("haslo"), str) or not dane["haslo"]:
            raise BladSterownika("haslo", f"wpis hasła dla {domena} w sejfie jest nieczytelny")
        return dane

    @staticmethod
    def _generuj_haslo(dlugosc: int = DLUGOSC_HASLA, grupy: tuple[str, ...] = ZNAKI_HASLA) -> str:
        dlugosc = max(len(grupy), min(64, int(dlugosc)))
        znaki = "".join(grupy)
        haslo = [secrets.choice(g) for g in grupy]
        haslo += [secrets.choice(znaki) for _ in range(dlugosc - len(haslo))]
        secrets.SystemRandom().shuffle(haslo)
        return "".join(haslo)

    def _haslo_z_sejfu(self, domena: str, login, *, dlugosc: int = DLUGOSC_HASLA,
                       grupy: tuple[str, ...] = ZNAKI_HASLA) -> tuple[str, bool, str]:
        """Hasło konta w tej domenie (albo pokrewnej subdomenie tej samej witryny) z sejfu albo nowe (losowe,
        zapisane przed wpisaniem pod blokadą, więc dwa zadania naraz nie nadpiszą sobie hasła);
        zwraca (hasło, czy nowe, klucz domeny w sejfie)."""
        from jarvo import przenosne
        login = str(login or "").strip()
        if len(login) > 200 or any(not c.isprintable() for c in login):
            raise BladSterownika("login", "podaj pełny login konta, najwyżej 200 znaków drukowalnych")
        with self._sejf_hasel_lock:
            self.sejf_hasel.mkdir(parents=True, exist_ok=True)
            try:
                przenosne.chron(self.sejf_hasel, katalog=True)
            except OSError:
                pass
            with przenosne.Zamek(self.sejf_hasel / ".hasla.lock", czekaj=True):
                baza = self._baza_domeny(domena)
                pasujace = []
                plik = self._plik_sejfu_hasel(domena)
                for p in self.sejf_hasel.glob("*.json"):
                    host = p.stem.partition("@")[0].lower()
                    if host != domena and (not baza or self._baza_domeny(host) != baza):
                        continue
                    if p.is_symlink():
                        raise BladSterownika("haslo", "wpis sejfu nie może być dowiązaniem")
                    dane = self._czytaj_wpis_hasla(p, host)
                    if dane is None:
                        continue
                    if dane.get("domena", host) != host:
                        raise BladSterownika("haslo", "domena wpisu nie zgadza się z nazwą pliku")
                    zapisany = str(dane.get("login") or "")
                    if not login or login.casefold() == zapisany.casefold():   # e-mail bez względu na wielkość liter
                        pasujace.append((host, dane))
                if len(pasujace) > 1 and login:       # ten login na kilku subdomenach: najpierw ta domena
                    pasujace = [x for x in pasujace if x[0] == domena] or pasujace
                if len(pasujace) > 1:
                    raise BladSterownika("login", "niejednoznaczne konto w sejfie, podaj dokładny login konta")
                if pasujace:
                    host, dane = pasujace[0]
                    if host != domena and not login:
                        raise BladSterownika("login", "na innej subdomenie podaj login konta z sejfu")
                    return dane["haslo"], False, host
                if plik.exists():
                    # Zachowaj starszy wpis i nie umieszczaj loginu w nazwie pliku.
                    plik = self._plik_sejfu_hasel(f"{domena}@{secrets.token_hex(16)}")
                haslo = self._generuj_haslo(dlugosc, grupy)
                self._zapisz_haslo(plik, {"haslo": haslo, "login": login, "domena": domena,
                                          "utworzono": time.strftime("%Y-%m-%d %H:%M")}, domena)
                return haslo, True, domena

    @staticmethod
    def _zapisz_haslo(plik: Path, dane: dict, domena: str = "") -> None:
        from jarvo import przenosne
        try:
            plik.parent.mkdir(parents=True, exist_ok=True)
            try:
                przenosne.chron(plik.parent, katalog=True)
            except OSError:
                pass
            przenosne.zapisz_atomowo(plik, json.dumps(dane, ensure_ascii=False) + "\n", tryb=0o600)
            przenosne.chron(plik, katalog=False)
        except OSError:
            raise BladSterownika("sejf_hasel", f"nie udało się zapisać hasła dla {domena or plik.stem} w sejfie") from None

    def _zbierz_pola_hasla(self, okno: Okno, zasloniete: bool) -> list[tuple[tuple, dict, dict]]:
        wszystkie, pelna, _ = self._elementy(okno, zasloniete=zasloniete)
        pola = []
        for el in wszystkie:
            cel = pelna.get(el["element_index"])
            stany = set(el.get("states") or ())
            if el.get("role") != ROLA_HASLA or not cel or cel[0] in ("dialog", "pasek") or cel[1] is None:
                continue
            if "disabled" in stany or "readonly" in stany:
                continue
            ramka_el = el.get("frame")
            if isinstance(ramka_el, dict) and (ramka_el.get("w", 0) <= 1 or ramka_el.get("h", 0) <= 1):
                continue
            try:
                cechy = self._js(cel[0], self._obiekt(okno, *cel), JS_CECHY_HASLA) or {}
            except (cdp.BladCDP, BladSterownika):
                cechy = {"widoczne": True}
            if cechy.get("disabled") or cechy.get("readonly") or not cechy.get("widoczne", True):
                continue
            pola.append((cel, el, cechy))
        return pola

    def _pola_hasla(self, okno: Okno) -> tuple[list[tuple[tuple, dict, dict]], bool]:
        """Widoczne pola hasła strony i jej ramek (nowe hasło i jego powtórzenie): (lista (cel, el, cechy),
        czy_wszystkie_przykryte). Najpierw nieprzykryte (np. okienko logowania nad stroną w tle); jeśli nie ma
        żadnego nieprzykrytego, zwraca przykryte, żeby _dojedz zgłosiło `element_przesloniety` z zasłoną."""
        pola = self._zbierz_pola_hasla(okno, zasloniete=True)
        if pola:
            return pola, False
        przykryte = self._zbierz_pola_hasla(okno, zasloniete=False)
        return przykryte, bool(przykryte)

    def _wymagania_hasla(self, okno: Okno, pola: list[tuple[tuple, dict, dict]]) -> tuple[int, tuple[str, ...]]:
        """Długość i grupy znaków nowego hasła zgodne z `minlength`, `maxlength` i `pattern` pól formularza."""
        min_dl = max((int(c["minlength"]) for _, _, c in pola if c.get("minlength")), default=0)
        max_dl = min((int(c["maxlength"]) for _, _, c in pola if c.get("maxlength")), default=0)
        dlugosc = max(DLUGOSC_HASLA, min(min_dl, 64)) if min_dl > DLUGOSC_HASLA else DLUGOSC_HASLA
        if 0 < max_dl < dlugosc:
            dlugosc = max(max_dl, 4)
        z_wzorcem = [(cel, c["pattern"]) for cel, _, c in pola if c.get("pattern")]
        if not z_wzorcem:
            return dlugosc, ZNAKI_HASLA
        # próbka testowa z samych klas znaków (nigdy prawdziwe hasło): sprawdzamy, czy pattern przyjmuje znaki specjalne
        kandydaci_grup = (
            ZNAKI_HASLA,
            (*ZNAKI_HASLA[:3], "!@#$%"),
            ZNAKI_HASLA[:3],
        )
        for grupy in kandydaci_grup:
            probka = "".join(g[0] for g in grupy)
            probka = (probka * ((dlugosc // len(probka)) + 1))[:dlugosc]
            pasuje = True
            for cel, _ in z_wzorcem:
                try:
                    if not self._js(cel[0], self._obiekt(okno, *cel), JS_PASUJE_WZORZEC, probka):
                        pasuje = False
                        break
                except (cdp.BladCDP, BladSterownika):
                    pass
            if pasuje:
                return dlugosc, grupy
        return dlugosc, ZNAKI_HASLA

    def fill_password(self, args: dict) -> dict:
        """Hasło konta w polach hasła strony (rejestracja: hasło i powtórzenie; logowanie: jedno pole): z sejfu dla
        domeny tej karty (albo pokrewnej subdomeny), a bez wpisu nowe, losowe i zapisane w sejfie przed wpisaniem.
        Wpisywanie jak ręką (klik, fokus sprawdzony, stara treść zastąpiona, znak po znaku); hasła nie ma w wyniku
        ani w dzienniku."""
        okno = self._okno_z(args)
        if okno.dialog:
            return _blad("cel", "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)")
        domena = self._domena_hasla(okno.url)
        if not domena:
            return _blad("strona", "fill_password działa na stronie z adresem http(s) (formularz logowania albo "
                                   "rejestracji)")
        if self.sejf_hasel is None:
            return _blad("sejf_hasel", "Komputer nie ma sejfu haseł; hasło wpisuje właściciel")
        pola, przykryte = self._pola_hasla(okno)
        if not pola:
            return _blad("pola_hasla", "na stronie nie ma pola hasła (może jest w kolejnym kroku formularza albo pod "
                                       "przyciskiem „Hasło”); przejdź do niego i spróbuj znowu")
        if len(pola) >= 2:
            ma_stare = False
            for _, el, cechy in pola:
                auto = (str(cechy.get("autocomplete") or "").split() or [""])[-1]
                napis = " ".join(str(x or "") for x in (el.get("label"), cechy.get("name"),
                                                        cechy.get("placeholder"), cechy.get("id")))
                if auto == "current-password" or _STARE_HASLO.search(napis):
                    ma_stare = True
                    break
            if ma_stare or len(pola) >= 3:
                return _blad("zmiana_hasla", "strona ma pole obecnego/starego hasła obok nowego (zmiana hasła); "
                                             "fill_password służy do rejestracji i logowania, nie do zmiany hasła")
        if przykryte:
            # pole jest zasłonięte: sprawdź dojazd zanim wygenerujesz i zapiszesz nowe hasło w sejfie
            pierwszy = pola[0][0]
            self._dojedz(okno, pierwszy, *self._srodek(okno, *pierwszy))
        dlugosc, grupy = self._wymagania_hasla(okno, pola)
        haslo, nowe, domena_sejfu = self._haslo_z_sejfu(domena, args.get("login"), dlugosc=dlugosc, grupy=grupy)
        self._wpisane_hasla.add(haslo)
        okno.pasek = None
        self._przed(okno)
        odczyty = []                                   # czy każde pole ma to hasło (None: nie da się odczytać)
        for cel, _, _ in pola:
            x, y = self._dojedz(okno, cel, *self._srodek(okno, *cel))
            self._mysz(okno, x, y, cel=cel)
            self._fokus_po_kliknieciu(okno, cel, x, y)
            try:
                self._js(cel[0], self._obiekt(okno, *cel), "function(){ if (this.select) this.select(); }")
                self._klawisz(okno, "Backspace", [])
            except (cdp.BladCDP, BladSterownika):
                pass
            for znak in haslo:
                self._wejscie(okno, "Input.insertText", {"text": znak})
                time.sleep(_LOS.uniform(0.01, 0.03))
            pole = self._odczyt_pola(okno, cel)
            odczyty.append(None if pole is None else pole["wartosc"] == haslo)
        tekst = (f"hasło do {domena_sejfu} ({'nowe, wygenerowane i zapisane w sejfie' if nowe else 'z sejfu'}) wpisane "
                 f"w {len(pola)} {'pole' if len(pola) == 1 else 'pola'} hasła; właściciel odczyta je poleceniem "
                 f"`jarvo komputer hasla {domena_sejfu}`")
        wynik = self._po_dzialaniu(okno, tekst, str(args.get("delivery_mode") or "background"))
        if False in odczyty:
            stan = {"confirmed": False, "text": "pole hasła ma inną treść niż hasło z sejfu (strona je zmieniła albo "
                                                "obcięła)", "exact": False}
        else:
            stan = None if None in odczyty else {"confirmed": True, "text": "wartość pola sprawdzona", "exact": True}
        return self._z_dowodem(wynik, tekst, stan)

    def launch_app(self, args: dict, wl=None) -> dict:
        """Adresy w nowych kartach. Karta powstaje pusta, a adres dostaje (Page.navigate) dopiero po przygotowaniu
        (_przygotuj_cel): pełny Chrome (Chrome for Testing 156) nie wstrzymuje pierwszej nawigacji karty
        z Target.createTarget do Runtime.runIfWaitingForDebugger, więc adres podany od razu wczytywał się przed
        Fetch.enable, Page.enable i zmianą user-agenta (file:/// zostawał w karcie, pierwsze żądanie miało
        user-agenta HeadlessChrome). Z kluczem zadania `wl` każda karta w nowym oknie i należy do tego zadania."""
        okna = []
        for url in [str(u) for u in args.get("urls") or []][:8]:
            okno = self._nowa_karta(nowe_okno=wl is not None)
            if okno is None:
                continue
            if wl is not None:
                with self._lock:
                    self._przypisz(okno, wl)
            try:
                self.b.wyslij("Page.navigate", {"url": url}, okno.sesja, czas=CZAS_NAWIGACJI)
            except cdp.BladCDP as e:
                self.log(f"sterownik: nowa karta {okno.nr}: {e.tekst[:120]}")
            self._aktywne = okno.nr
            okna.append({"window_id": okno.nr, "title": "", "url": url})
        if not okna:
            okna = [{"window_id": o.nr, "title": o.tytul, "url": o.url} for o in self.okna()
                    if wl is None or o.wlasciciel == wl]
        return _wynik(f"{APLIKACJA}: {len(okna)} okien", pid=self.pid, name=APLIKACJA, bundle_id="chromium",
                      windows=okna)

    def kill_app(self, args: dict, wl=None) -> dict:
        """Przeglądarka od nowa: zamknięte karty i nowa pusta. Z kluczem zadania `wl` tylko karty tego zadania (inne
        zadania pracują dalej w swoich oknach), a nowa pusta karta w nowym oknie jest jego."""
        if args.get("pid") != self.pid:
            return _blad("aplikacja", "kill_app tylko dla przeglądarki Jarva")
        if wl is None:
            stare = self.okna()
            self.b.wyslij("Target.createTarget", {"url": "about:blank"})
        else:
            with self._lock:
                stare = [o for o in self._okna.values() if o.wlasciciel == wl]
            nowa = self._nowa_karta(nowe_okno=True)
            if nowa is not None:
                with self._lock:
                    self._przypisz(nowa, wl)
        for o in stare:
            try:
                self.b.wyslij("Target.closeTarget", {"targetId": o.target_id}, czas=5)
            except cdp.BladCDP:
                pass
        return _wynik("przeglądarka wyczyszczona: zamknięte karty" + (" tego zadania" if wl is not None else "")
                      + ", nowa pusta karta", effect="confirmed", path="cdp")

    def bring_to_front(self, args: dict) -> dict:
        okno = self._okno_z(args)
        self.b.wyslij("Target.activateTarget", {"targetId": okno.target_id})
        try:
            self.b.wyslij("Page.bringToFront", {}, okno.sesja, czas=5)
        except cdp.BladCDP:
            pass
        with self._lock:
            self._aktywne = okno.nr
        return _wynik(f"okno {okno.nr} na wierzchu", effect="confirmed", path="cdp")

    def _odswiez_tytul(self, okno: Okno) -> None:
        """Tytuł i adres karty na żywo (zdarzenie targetInfoChanged nie zawsze niesie tytuł dokumentu)."""
        if okno.dialog:
            return
        try:
            ctx = self._swiat(okno, okno.sesja)
            w = self.b.wyslij("Runtime.evaluate", {"expression": "[document.title, location.href]", "contextId": ctx,
                                                   "returnByValue": True}, okno.sesja, czas=3)
            tytul, url = (w.get("result") or {}).get("value") or ("", "")
            okno.tytul, okno.url = str(tytul or okno.tytul), str(url or okno.url)
        except (cdp.BladCDP, BladSterownika, ValueError, TypeError):
            okno.swiaty.clear()

    def list_windows(self, args: dict, wl=None) -> dict:
        """Karty przeglądarki jako okna (aktywna na wierzchu); z kluczem zadania `wl` tylko jego karty, a gdy nie ma
        żadnej, dostaje ją teraz (computer_use Hermesa zaczyna `capture` od list_windows i bierze okno z wierzchu)."""
        if wl is not None:
            self.okno_dla(wl)
        aktywne = self.aktywne_okno(wl)
        okna = []
        for o in self.okna():
            if wl is not None and o.wlasciciel != wl:
                continue
            self._odswiez_tytul(o)
            okna.append({"window_id": o.nr, "pid": self.pid, "app_name": APLIKACJA, "title": self._bez_hasla(o.tytul),
                         "url": self._bez_hasla(o.url),
                         "bounds": {"x": 0, "y": 0, "w": round(o.rozmiar[0]), "h": round(o.rozmiar[1])},
                         "is_on_screen": True, "z_index": 1000 if o.nr == aktywne else o.nr, "layer": 0,
                         "active": o.nr == aktywne})
        okna.sort(key=lambda w: -w["z_index"])
        return _wynik(f"{len(okna)} okien", windows=okna)

    def list_apps(self, args: dict, wl=None) -> dict:
        ile = sum(1 for o in self.okna() if wl is None or o.wlasciciel == wl)
        return _wynik(APLIKACJA, apps=[{"name": APLIKACJA, "pid": self.pid, "bundle_id": "chromium", "running": True,
                                        "windows": ile}])

    def get_desktop_state(self, args: dict, konfig: dict) -> dict:
        okno = self._okno_z(args)
        dane, szer, wys, powod_zrzutu = self._zrzut(okno, konfig.get("max_image_dimension"))
        if dane is None:
            powod = powod_zrzutu or POWOD_ZRZUTU_HASLA
            return {"content": [{"type": "text", "text": powod}],
                    "structuredContent": {"ok": True, "window_id": okno.nr, "screenshot_error": powod},
                    "isError": False}
        return {"content": [{"type": "text", "text": f"zrzut okna {okno.nr}"},
                            {"type": "image", "data": dane, "mimeType": "image/png"}],
                "structuredContent": {"ok": True, "screenshot_width": szer, "screenshot_height": wys,
                                      "window_id": okno.nr}, "isError": False}

    # ------------------------------------------------------------------ podgląd dla HQ (J10)

    def _klatka(self, p: dict, sesja: str | None) -> None:
        """Klatka Page.startScreencast: zapamiętanie ostatniej klatki karty, którą pokazuje podgląd, i potwierdzenie.
        Przeglądarka nie wyśle następnej klatki bez potwierdzenia, więc potwierdzenie najwcześniej 1/klatki s po
        poprzednim to limit klatek. Klatki bez przerwy przez PODGLAD_RUCH s (strona się rusza): screencast staje,
        a podgląd bierze zrzuty (`_zrzuty_podgladu`). Wątek zdarzeń CDP: tu tylko `nadaj`, nigdy `wyslij`."""
        okno = self._okno_sesji(sesja)
        meta = p.get("metadata") or {}
        ruch = False
        with self._podglad_zmiana:
            if self._podglad["tryb"] == "zrzuty":     # klatka spóźniona po Page.stopScreencast: bez potwierdzenia
                return
            teraz = time.monotonic()
            if okno is not None and okno.sesja == sesja and p.get("data") and self._podglad["okno"] == okno.nr:
                self._podglad["nr"] += 1
                self._podglad["klatka"] = {"nr": self._podglad["nr"], "okno": okno.nr, "typ": "image/jpeg",
                                           "dane": p["data"], "szer_css": meta.get("deviceWidth"),
                                           "wys_css": meta.get("deviceHeight"), "czas": round(time.time(), 3)}
                czasy = self._podglad["ruch"] = [t for t in self._podglad["ruch"] if teraz - t < PODGLAD_RUCH] + [teraz]
                if self._podglad["tryb"] == "screencast" and len(czasy) >= PODGLAD_RUCH * self._podglad["klatki"] - 1:
                    self._podglad.update(tryb="zrzuty", ruch=[], zrzut=None, spokoj=teraz, zrzut_czas=teraz)
                    ruch = True
                self._podglad_zmiana.notify_all()
            kiedy = max(teraz, self._podglad["potwierdzenie"] + 1.0 / self._podglad["klatki"])
            if not ruch:
                self._podglad["potwierdzenie"] = kiedy
        if ruch:
            try:
                self.b.nadaj("Page.stopScreencast", {}, sesja)
            except cdp.BladCDP:
                pass
            return

        def potwierdz() -> None:
            try:
                self.b.nadaj("Page.screencastFrameAck", {"sessionId": p.get("sessionId")}, sesja)
            except cdp.BladCDP:
                pass
        if kiedy - teraz <= 0.005:
            potwierdz()
        else:
            t = threading.Timer(kiedy - teraz, potwierdz)
            t.daemon = True
            t.start()

    def _wlacz_podglad(self, okno: Okno) -> None:
        with self._podglad_zmiana:
            stare = self._podglad["okno"]
            self._podglad.update(okno=okno.nr, tryb="screencast", ruch=[], zrzut=None)
            if stare != okno.nr:
                self._podglad["klatka"] = None
            jakosc, maks = self._podglad["jakosc"], self._podglad["maks"]
        poprzednie = self.okno(stare) if stare is not None else None
        if poprzednie is not None and poprzednie.nr != okno.nr:
            try:
                self.b.wyslij("Page.stopScreencast", {}, poprzednie.sesja, czas=5)
            except cdp.BladCDP:
                pass
        self.b.wyslij("Page.startScreencast", {"format": "jpeg", "quality": jakosc, "maxWidth": maks,
                                               "maxHeight": maks, "everyNthFrame": 1}, okno.sesja, czas=5)

    def _zrzuty_podgladu(self, okno: Okno, koniec: float) -> bool:
        """Ruchoma strona (tryb `zrzuty`): zrzut co 1/klatki s do `koniec`, nowa klatka tylko przy zmianie obrazu;
        PODGLAD_SPOKOJ s jednakowych zrzutów przywraca screencast (spokojna strona nic nie kosztuje). True = nowa
        klatka w `_podglad`."""
        while True:
            with self._podglad_zmiana:
                if self._podglad["tryb"] != "zrzuty" or self._podglad["okno"] != okno.nr:
                    return False
                teraz = time.monotonic()
                kiedy = max(teraz, self._podglad["zrzut_czas"] + 1.0 / self._podglad["klatki"])
                if kiedy > koniec:
                    return False
                self._podglad["zrzut_czas"] = kiedy
                jakosc, k = self._podglad["jakosc"], self._podglad["klatka"] or {}
            time.sleep(kiedy - teraz)
            try:
                dane = self.b.wyslij("Page.captureScreenshot", {"format": "jpeg", "quality": jakosc,
                                                                "optimizeForSpeed": True}, okno.sesja, czas=10)["data"]
                sz, wy = (k["szer_css"], k["wys_css"]) if k.get("okno") == okno.nr and k.get("szer_css") \
                    else self._zmierz(okno)
            except (cdp.BladCDP, KeyError):
                return False
            teraz = time.monotonic()
            with self._podglad_zmiana:
                if self._podglad["tryb"] != "zrzuty" or self._podglad["okno"] != okno.nr:
                    return False
                if dane != self._podglad["zrzut"]:
                    self._podglad.update(zrzut=dane, spokoj=teraz)
                    self._podglad["nr"] += 1
                    self._podglad["klatka"] = {"nr": self._podglad["nr"], "okno": okno.nr, "typ": "image/jpeg",
                                               "dane": dane, "szer_css": sz, "wys_css": wy,
                                               "czas": round(time.time(), 3)}
                    self._podglad_zmiana.notify_all()
                    return True
                if teraz - self._podglad["spokoj"] < PODGLAD_SPOKOJ:
                    continue
            try:
                self._wlacz_podglad(okno)
            except cdp.BladCDP:
                pass
            return False

    def zatrzymaj_podglad(self) -> None:
        with self._podglad_zmiana:
            nr, self._podglad["okno"], self._podglad["klatka"] = self._podglad["okno"], None, None
            self._podglad.update(tryb="screencast", ruch=[], zrzut=None)
        okno = self.okno(nr) if nr is not None else None
        if okno is not None:
            try:
                self.b.wyslij("Page.stopScreencast", {}, okno.sesja, czas=5)
            except cdp.BladCDP:
                pass

    @property
    def podglad_wlaczony(self) -> bool:
        return self._podglad.get("okno") is not None

    def podglad_bezczynny(self) -> None:
        """Wołane co chwilę przez usługę: podgląd bez pytań przez PODGLAD_BEZCZYNNOSC s staje."""
        with self._podglad_zmiana:
            wlaczony = self._podglad["okno"] is not None
            cisza = time.monotonic() - self._podglad["pytanie"]
        if wlaczony and cisza > PODGLAD_BEZCZYNNOSC:
            self.zatrzymaj_podglad()

    # ------------------------------------------------------------------ postój bezczynnej przeglądarki

    def _strony(self) -> list[Okno]:
        """Karty z otwartą stroną."""
        return [o for o in self.okna() if o.url not in PUSTE_ADRESY]

    def wlasciciel_przy_oknie(self) -> bool:
        """Okno widoczne: czy któraś strona ma fokus, czyli właściciel pracuje w oknie sam (loguje się, czyta).
        W tle do stron sięga tylko Jarvo i HQ, więc nie."""
        if self.w_tle:
            return False
        for okno in self._strony():
            if okno.dialog:
                continue
            try:
                ctx = self._swiat(okno, okno.sesja)
                w = self.b.wyslij("Runtime.evaluate", {"expression": "document.hasFocus()", "contextId": ctx,
                                                       "returnByValue": True}, okno.sesja, czas=3)
            except (cdp.BladCDP, BladSterownika, KeyError, TypeError):
                okno.swiaty.clear()
                continue
            if (w.get("result") or {}).get("value") is True:
                return True
        return False

    def zaparkuj(self) -> int:
        """Postój: każda karta ze stroną przechodzi na about:blank, więc strona przestaje rysować, liczyć i pobierać.
        Profil, ciasteczka i zalogowania zostają, a strona jest w historii karty (Wstecz). Okno JavaScript zostawione
        na stronie dostaje Anuluj, pytanie strony przed wyjściem (beforeunload) zgodę. Zwraca liczbę zaparkowanych."""
        ile = 0
        for okno in self._strony():
            try:
                if okno.dialog:
                    self._obsluz_dialog(okno, False)
                przejscie = self.b.nadaj("Page.navigate", {"url": "about:blank"}, okno.sesja)
                koniec = time.monotonic() + CZAS_POSTOJU
                while not przejscie.gotowe(0.2) and time.monotonic() < koniec:
                    if okno.dialog:
                        self._obsluz_dialog(okno, True)
                przejscie.wynik(0.5)
            except cdp.BladCDP as e:
                self.log(f"sterownik: karta {okno.nr} nie przeszła na pustą stronę ({e.tekst[:100]})")
                continue
            okno.url, okno.tytul = "about:blank", ""
            ile += 1
        return ile

    def karty(self) -> list[dict]:
        """Karty ze stroną http(s) (adres i tytuł z ostatnich zdarzeń; działa też po padnięciu przeglądarki): usługa
        zapisuje je przed zatrzymaniem, żeby praca w toku wróciła po restarcie."""
        return [{"url": o.url, "tytul": o.tytul} for o in self._strony()
                if urlsplit(o.url).scheme.lower() in ("http", "https")][:MAKS_KART_PRZYWRACANYCH]

    def przywroc(self, karty: list[dict]) -> int:
        """Karty zapisane przed restartem: pierwszy adres w pustej karcie startowej, kolejne w nowych kartach
        (launch_app: najpierw przygotowanie karty, potem adres). Zwraca liczbę otwartych kart."""
        adresy = [str(k.get("url") or "") for k in karty if isinstance(k, dict)]
        adresy = [a for a in adresy if urlsplit(a).scheme.lower() in ("http", "https")][:MAKS_KART_PRZYWRACANYCH]
        if not adresy:
            return 0
        puste = [o for o in self.okna() if o.url in PUSTE_ADRESY and o.gotowe.is_set()]
        ile = 0
        if puste:
            try:
                self.b.wyslij("Page.navigate", {"url": adresy[0]}, puste[0].sesja, czas=CZAS_NAWIGACJI)
                self._aktywne, ile, adresy = puste[0].nr, 1, adresy[1:]
            except cdp.BladCDP as e:
                self.log(f"sterownik: karta {puste[0].nr} nie wróciła pod zapisany adres ({e.tekst[:100]})")
        if adresy:
            nowe = (self.launch_app({"urls": adresy}).get("structuredContent") or {}).get("windows") or []
            ile += sum(1 for o in nowe if o.get("url") in adresy)
        return ile

    def _opis_klatki(self, k: dict, okno: Okno) -> dict:
        wynik = dict(k, aktywne=okno.nr, tytul=okno.tytul, url=okno.url,
                     okna=[{"window_id": o.nr, "title": o.tytul, "url": o.url} for o in self.okna()])
        if okno.dialog:
            wynik["dialog"] = {k_: okno.dialog.get(k_) for k_ in ("typ", "wiadomosc", "domyslny")}
        w = okno.wybor_wlasciciela
        if w and time.monotonic() - w["czas"] < 300:
            wynik["wybor_pliku"] = {"tryb": w.get("tryb")}
        return wynik

    def podglad(self, po: int | None = None, czekaj: float = 1.0, jakosc: int | None = None,
                maks: int | None = None, klatki: int | None = None) -> dict | None:
        """Ostatnia klatka podglądu aktywnej karty: {"nr", "okno", "typ": "image/jpeg", "dane" (base64), "szer_css",
        "wys_css", "czas", "aktywne", "tytul", "url", "okna", opcjonalnie "dialog" i "wybor_pliku"}. Pierwsze pytanie
        włącza screencast tej karty (zmiana aktywnej karty przenosi go na nową). `po` = numer klatki, którą pytający
        już ma: czeka do `czekaj` s na nowszą, a bez zmian zwraca {"nr": po, "bez_zmian": True}. Bez klatki
        (karta jeszcze nic nie narysowała) zrzut JPEG. `klatki`: limit klatek na sekundę (1 do PODGLAD_KLATKI_MAKS,
        domyślnie PODGLAD_KLATKI). None, gdy nie ma karty."""
        okno = self.okno(self.aktywne_okno())
        if okno is None:
            return None
        with self._podglad_zmiana:
            self._podglad["pytanie"] = time.monotonic()
            zmiana = False
            if isinstance(jakosc, int) and not isinstance(jakosc, bool) and 10 <= jakosc <= 95:
                zmiana, self._podglad["jakosc"] = zmiana or jakosc != self._podglad["jakosc"], jakosc
            if isinstance(maks, int) and not isinstance(maks, bool) and 200 <= maks <= 4096:
                zmiana, self._podglad["maks"] = zmiana or maks != self._podglad["maks"], maks
            if isinstance(klatki, int) and not isinstance(klatki, bool) and 1 <= klatki <= PODGLAD_KLATKI_MAKS:
                self._podglad["klatki"] = klatki
            biezace = self._podglad["okno"]
        if biezace != okno.nr or zmiana:
            try:
                self._wlacz_podglad(okno)
            except cdp.BladCDP as e:
                self.log(f"sterownik: podgląd się nie włączył ({e.tekst[:100]}); zrzut zamiast klatki")
        try:
            czekaj = max(0.0, min(float(czekaj or 0), 10.0))
        except (TypeError, ValueError):
            czekaj = 1.0
        koniec = time.monotonic() + czekaj
        with self._podglad_zmiana:                     # opis klatki dopiero po zwolnieniu blokady (lista kart)
            while True:
                k = self._podglad["klatka"]
                nowa = k is not None and k["okno"] == okno.nr and (po is None or k["nr"] > po)
                zostalo = koniec - time.monotonic()
                if nowa or zostalo <= 0 or self._podglad["tryb"] == "zrzuty":
                    break
                self._podglad_zmiana.wait(zostalo)
        if not nowa and self._zrzuty_podgladu(okno, koniec):
            with self._podglad_zmiana:
                k = self._podglad["klatka"]
                nowa = k is not None and k["okno"] == okno.nr and (po is None or k["nr"] > po)
        if nowa:
            return self._opis_klatki(k, okno)
        if k is not None and k["okno"] == okno.nr:
            return {"nr": k["nr"], "okno": okno.nr, "bez_zmian": True, "aktywne": okno.nr,
                    **({"dialog": {"typ": okno.dialog.get("typ"), "wiadomosc": okno.dialog.get("wiadomosc")}}
                       if okno.dialog else {})}
        if okno.dialog:                                 # strona stoi pod oknem JavaScript: bez zrzutu
            return self._opis_klatki({"nr": 0, "okno": okno.nr, "typ": None, "dane": None}, okno)
        try:
            dane = self.b.wyslij("Page.captureScreenshot", {"format": "jpeg", "quality": PODGLAD_JAKOSC},
                                 okno.sesja, czas=10)["data"]
        except (cdp.BladCDP, KeyError):
            return None
        sz, wy = self._zmierz(okno)
        return self._opis_klatki({"nr": 0, "okno": okno.nr, "typ": "image/jpeg", "dane": dane, "szer_css": sz,
                                  "wys_css": wy, "czas": round(time.time(), 3)}, okno)

    # ------------------------------------------------------------------ „Przejmij”: wejście właściciela (J10)

    def _punkt_wlasciciela(self, okno: Okno, z: dict) -> tuple[float, float]:
        """x i y z podglądu (ułamki klatki 0–1) w pikselach CSS karty."""
        try:
            fx, fy = float(z.get("x")), float(z.get("y"))
        except (TypeError, ValueError):
            raise BladSterownika("wejscie", "x i y to ułamki klatki podglądu (0–1)") from None
        if not (0.0 <= fx <= 1.0 and 0.0 <= fy <= 1.0):
            raise BladSterownika("wejscie", "x i y to ułamki klatki podglądu (0–1)")
        k = self._podglad.get("klatka") or {}
        if k.get("okno") == okno.nr and k.get("szer_css") and k.get("wys_css"):
            sz, wy = float(k["szer_css"]), float(k["wys_css"])
        else:
            sz, wy = self._zmierz(okno)
        return min(fx * sz, sz - 1), min(fy * wy, wy - 1)

    def _plik_wlasciciela(self, okno: Okno, z: dict) -> dict:
        wybor = okno.wybor_wlasciciela
        if not wybor or time.monotonic() - wybor["czas"] > 300 or not wybor.get("wezel"):
            raise BladSterownika("plik", "strona nie czeka na wybór pliku (kliknij najpierw pole pliku)")
        nazwy = z.get("pliki")
        if not isinstance(nazwy, list) or not nazwy or len(nazwy) > MAKS_PLIKOW:
            raise BladSterownika("plik", f"pliki: lista od 1 do {MAKS_PLIKOW} nazw z katalogu {self.wysylane}")
        if wybor.get("tryb") != "selectMultiple" and len(nazwy) > 1:
            raise BladSterownika("plik", "to pole przyjmuje jeden plik")
        baza, sciezki = self.wysylane.resolve(), []
        for n in nazwy:
            p = (baza / str(n)).resolve()
            if baza not in p.parents or not p.is_file():
                raise BladSterownika("plik", f"pliku {Path(str(n)).name!r} nie ma w katalogu {self.wysylane}")
            sciezki.append(str(p))
        self.b.wyslij("DOM.setFileInputFiles", {"files": sciezki, "backendNodeId": wybor["wezel"]},
                      wybor.get("sesja") or okno.sesja)
        okno.wybor_wlasciciela = None
        return {"ok": True, "pliki": len(sciezki)}

    def wejscie_wlasciciela(self, z: dict) -> dict:
        """Działanie właściciela z podglądu w HQ: wprost do aktywnej karty, bez twardych zasad (robi je człowiek).
        Typy: klik i mysz (x, y: ułamki klatki; przycisk, klikniecia, zdarzenie, modyfikatory), kolko (x, y, dx, dy),
        klawisz (klawisz, modyfikatory), tekst (tekst), adres (url http/https), wstecz, dalej, odswiez, okno (nr
        karty na wierzch), dialog (ok: true/false, tekst dla prompt), plik (pliki: nazwy z katalogu `wysylane`)."""
        z = z if isinstance(z, dict) else {}
        typ = str(z.get("typ") or "")
        try:
            if typ == "okno":
                okno = self.okno(z.get("okno"))
                if okno is None:
                    return {"ok": False, "blad": "nie ma takiej karty"}
                self._aktywuj(okno)
                return {"ok": True, "aktywne": okno.nr}
            okno = self.okno(self.aktywne_okno())
            if okno is None:
                return {"ok": False, "blad": "przeglądarka nie ma otwartej karty"}
            self.statystyki["wejscie_wlasciciela"] += 1
            if typ == "dialog":
                if not okno.dialog:
                    return {"ok": False, "blad": "nie ma otwartego okna JavaScript"}
                if okno.dialog.get("typ") == "prompt" and z.get("tekst") is not None:
                    okno.dialog["tekst"] = str(z["tekst"])[:MAKS_TEKST_WLASCICIELA]
                self._obsluz_dialog(okno, bool(z.get("ok")))
                return {"ok": True}
            if typ == "plik":
                return self._plik_wlasciciela(okno, z)
            if okno.dialog:
                return {"ok": False, "blad": "strona czeka na odpowiedź w oknie JavaScript (typ: dialog)",
                        "dialog": {"typ": okno.dialog.get("typ"), "wiadomosc": okno.dialog.get("wiadomosc")}}
            okno.pasek = None                          # właściciel działa na stronie: pasek adresu agenta bez fokusu
            if typ == "adres":
                url = str(z.get("url") or "").strip()
                if urlsplit(url).scheme.lower() not in ("http", "https") or not urlsplit(url).netloc:
                    return {"ok": False, "blad": "adres tylko http:// albo https://"}
                self.b.wyslij("Page.navigate", {"url": url}, okno.sesja, czas=15)
                return {"ok": True}
            if typ in ("wstecz", "dalej"):
                h = self.b.wyslij("Page.getNavigationHistory", {}, okno.sesja)
                i = int(h.get("currentIndex", 0)) + (-1 if typ == "wstecz" else 1)
                wpisy = h.get("entries") or []
                if not 0 <= i < len(wpisy):
                    return {"ok": False, "blad": "nie ma dokąd przejść"}
                self.b.wyslij("Page.navigateToHistoryEntry", {"entryId": wpisy[i]["id"]}, okno.sesja)
                return {"ok": True}
            if typ == "odswiez":
                self.b.wyslij("Page.reload", {}, okno.sesja)
                return {"ok": True}
            if typ in ("klik", "mysz"):
                x, y = self._punkt_wlasciciela(okno, z)
                przycisk = str(z.get("przycisk") or "left")
                if przycisk not in ("left", "right", "middle"):
                    return {"ok": False, "blad": "przycisk: left, right albo middle"}
                mody = self._mody(z.get("modyfikatory"))
                if typ == "klik":
                    try:
                        ile = max(1, min(3, int(z.get("klikniecia") or 1)))
                    except (TypeError, ValueError):
                        ile = 1
                    self._mysz(okno, x, y, przycisk, ile, mody)
                else:
                    zdarzenie = str(z.get("zdarzenie") or "mouseMoved")
                    if zdarzenie not in ("mouseMoved", "mousePressed", "mouseReleased"):
                        return {"ok": False, "blad": "zdarzenie: mouseMoved, mousePressed albo mouseReleased"}
                    maska = {"left": 1, "right": 2, "middle": 4}[przycisk]
                    params = {"type": zdarzenie, "x": x, "y": y, "modifiers": mody,
                              "buttons": maska if z.get("wcisniety") or zdarzenie == "mousePressed" else 0}
                    if zdarzenie != "mouseMoved":
                        params.update(button=przycisk, clickCount=1)
                    self._wejscie(okno, "Input.dispatchMouseEvent", params)
                return {"ok": True}
            if typ == "kolko":
                x, y = self._punkt_wlasciciela(okno, z)
                try:
                    dx, dy = float(z.get("dx") or 0), float(z.get("dy") or 0)
                except (TypeError, ValueError):
                    return {"ok": False, "blad": "dx i dy w pikselach"}
                self._wejscie(okno, "Input.dispatchMouseEvent", {"type": "mouseWheel", "x": x, "y": y,
                                                                 "deltaX": max(-5000.0, min(5000.0, dx)),
                                                                 "deltaY": max(-5000.0, min(5000.0, dy))})
                return {"ok": True}
            if typ == "klawisz":
                self._klawisz(okno, str(z.get("klawisz") or ""), list(z.get("modyfikatory") or []))
                return {"ok": True}
            if typ == "tekst":
                tekst = str(z.get("tekst") or "")[:MAKS_TEKST_WLASCICIELA]
                if tekst:
                    self._wejscie(okno, "Input.insertText", {"text": tekst})
                return {"ok": True, "znaki": len(tekst)}
            return {"ok": False, "blad": "typ: klik, mysz, kolko, klawisz, tekst, adres, wstecz, dalej, odswiez, "
                                         "okno, dialog albo plik"}
        except BladSterownika as e:
            return {"ok": False, "blad": e.tekst}
        except cdp.BladCDP as e:
            return {"ok": False, "blad": f"przeglądarka: {e.tekst[:200]}"}

    # ------------------------------------------------------------------ paczka kroków, czekanie, nawigacja

    @staticmethod
    def _linie_migawki(tytul: str, elementy: list[dict], nowe: set | frozenset = frozenset()) -> list[str]:
        """Migawka tekstem jak w cua-driver (`- [numer] rola "napis"`); `nowe`: numery oznaczone `*` (obserwacja
        paczki: elementy, których nie było w stanie okna sprzed paczki)."""
        linie = [f"{len(elementy)} elements", f'- AXWindow "{tytul}"']
        linie += [f"{'  ' * (int(el.get('depth') or 0) + 1)}- {'*' if el.get('element_index') in nowe else ''}"
                  f"[{el.get('element_index')}] {el.get('role')} \"{str(el.get('label') or '')[:80]}\""
                  + (f" ({el['near']})" if el.get("near") else "")
                  + (" (offscreen)" if "offscreen" in (el.get("states") or ()) else "") for el in elementy[:400]]
        return linie

    @staticmethod
    def _warunek(args: dict) -> tuple[str, bool, str, float]:
        """(tekst, zniknięcie, adres, limit w s) z argumentów wait_for; BladSterownika przy złej formie. Limit ponad
        CZEKANIE_WARUNKU_MAKS s jest przycinany."""
        tekst = _napis(args.get("text"))[:MAKS_NAPIS] if isinstance(args.get("text"), str) else ""
        adres = args.get("url").strip()[:500] if isinstance(args.get("url"), str) else ""
        znika = args.get("gone", False)
        if not isinstance(znika, bool):
            raise BladSterownika("warunek", "wait_for: `gone` to true albo false")
        if bool(tekst) == bool(adres):
            raise BladSterownika("warunek", "wait_for: podaj `text` (z `gone: true`: czekaj, aż zniknie) albo `url`")
        if znika and not tekst:
            raise BladSterownika("warunek", "wait_for: `gone` tylko z `text`")
        ms = args.get("timeout_ms")
        if ms is None:
            return tekst, znika, adres, CZEKANIE_WARUNKU
        if isinstance(ms, bool) or not isinstance(ms, (int, float)) or ms < 0:
            raise BladSterownika("warunek", f"wait_for: `timeout_ms` to liczba milisekund (najwyżej "
                                            f"{int(CZEKANIE_WARUNKU_MAKS * 1000)})")
        return tekst, znika, adres, min(float(ms) / 1000, CZEKANIE_WARUNKU_MAKS)

    @staticmethod
    def _pasuje_adres(url: str, wzor: str) -> bool:
        """Adres karty pasuje do wzoru: fragment adresu albo wzór z `*` (cały adres), bez wielkości liter."""
        url, wzor = url.lower(), wzor.lower()
        return fnmatch.fnmatchcase(url, wzor) if "*" in wzor else wzor in url

    def _jest_tekst(self, okno: Okno, tekst: str, js: str = JS_JEST_TEKST) -> bool | None:
        """Czy tekst jest na stronie karty (każda ramka, także z innego procesu; tylko to, co strona rysuje) albo
        w otwartym oknie JavaScript; None, gdy żadnej ramki nie dało się odczytać (strona się ładuje). `js`:
        JS_JEST_WZORZEC sprawdza wyrażenie zamiast tekstu (wtedy okno JavaScript pomija wołający: jest_wzorzec)."""
        if okno.dialog:
            return " ".join(tekst.lower().split()) in " ".join(str(okno.dialog.get("wiadomosc") or "").lower().split())
        try:
            ramki = self._ramki_okna(okno)
        except (cdp.BladCDP, KeyError):
            return None
        odczytane = False
        for r in ramki:
            try:
                ctx = self._swiat(okno, r["sesja"], r["ramka"])
                w = self.b.wyslij("Runtime.callFunctionOn", {
                    "functionDeclaration": js, "executionContextId": ctx, "arguments": [{"value": tekst}],
                    "returnByValue": True}, r["sesja"], czas=2)
            except (cdp.BladCDP, KeyError):
                okno.swiaty.pop((r["sesja"], r["ramka"]), None)    # świat zniknął z nawigacją: następnym razem nowy
                continue
            if w.get("exceptionDetails"):
                continue
            odczytane = True
            if (w.get("result") or {}).get("value") is True:
                return True
        return False if odczytane else None

    def jest_wzorzec(self, nr, wzorzec: str) -> bool:
        """Czy tekst strony karty `nr` (każda ramka) pasuje do wyrażenia `wzorzec` (zasady: nieudana weryfikacja
        „jestem człowiekiem”); karta nieczytelna albo pod oknem JavaScript: False."""
        okno = self.okno(nr)
        return bool(okno is not None and not okno.dialog and self._jest_tekst(okno, wzorzec, JS_JEST_WZORZEC))

    def _czekaj(self, okno: Okno, tekst: str, znika: bool, adres: str, limit: float) -> tuple[bool, float, str]:
        """Warunek wait_for sprawdzany w sterowniku co CO_ILE_WARUNEK s, najwyżej `limit` s: (spełniony, ile s,
        opis wyniku). Okno JavaScript kończy czekanie (strona stoi, dopóki ktoś go nie zamknie), tak samo nowy komunikat
        strony o złym loginie, haśle albo kodzie. Komunikat sprzed ostatniego działania go nie kończy, dopóki nie zniknie
        i nie wróci."""
        start, nowa_odmowa = time.monotonic(), okno.odmowa_logowania
        while True:
            if adres:
                self._odswiez_tytul(okno)
                jest = self._pasuje_adres(okno.url, adres)
            else:
                t = self._jest_tekst(okno, tekst)
                jest = t is not None and t is not znika
            ile = time.monotonic() - start
            if jest:
                if adres:
                    return True, ile, f"adres karty pasuje do „{adres[:80]}” ({self._bez_hasla(okno.url)[:120]})"
                return True, ile, (f"tekstu „{tekst[:60]}” nie ma na stronie" if znika
                                   else f"tekst „{tekst[:60]}” jest na stronie")
            if okno.dialog or ile >= limit or self.okno(okno.nr) is None:
                if adres:
                    opis = f"adres karty ({self._bez_hasla(okno.url)[:120]}) nie pasuje do „{adres[:80]}”"
                else:
                    opis = (f"tekst „{tekst[:60]}” nadal jest na stronie" if znika
                            else f"tekstu „{tekst[:60]}” nie ma na stronie")
                if okno.dialog:
                    opis += "; strona czeka na okno JavaScript (zrób get_window_state)"
                return False, ile, opis
            if not znika:
                odmowa = self._jest_tekst(okno, WZORZEC_ZLEGO_LOGOWANIA, JS_JEST_WZORZEC)
                if odmowa and nowa_odmowa and not okno.dialog:
                    return False, ile, ("strona pokazała odmowę: zły login, hasło albo kod; sprawdź je i wpisz od nowa, "
                                        "zamiast dalej czekać")
                nowa_odmowa = nowa_odmowa or odmowa is False
            time.sleep(CO_ILE_WARUNEK)

    def wait_for(self, args: dict) -> dict:
        """Czekanie na warunek w sterowniku, bez kolejnych wywołań modelu: tekst na stronie (`text`), jego zniknięcie
        (`gone: true`) albo adres karty (`url`: fragment albo wzór z `*`); `timeout_ms` domyślnie CZEKANIE_WARUNKU s,
        najwyżej CZEKANIE_WARUNKU_MAKS s. Niespełniony w czasie: błąd `czas_minal` z tym, co jest."""
        okno = self._okno_z(args)
        tekst, znika, adres, limit = self._warunek(args)
        ok, ile, opis = self._czekaj(okno, tekst, znika, adres, limit)
        if ok:
            return _wynik(f"wait_for: {opis} (po {ile:.1f} s)", met=True, waited_ms=round(ile * 1000),
                          window_id=okno.nr, url=okno.url)
        return _blad("czas_minal", f"wait_for: po {ile:.1f} s {opis}", met=False, waited_ms=round(ile * 1000),
                     window_id=okno.nr, url=okno.url)

    def navigate(self, args: dict) -> dict:
        """Karta pod adres http(s), przez proxy filtrujące przeglądarki jak adres z paska, i paragon po wczytaniu
        strony (najwyżej CZAS_NAWIGACJI s ładowania, potem uspokojenie jak po każdym działaniu). Adres zasady oceniają
        tak jak tekst wpisany w pasek (zasady.py: navigate)."""
        okno = self._okno_z(args)
        url = str(args.get("url") or "").strip()
        czesci = urlsplit(url)
        if czesci.scheme.lower() not in ("http", "https") or not czesci.netloc:
            return _blad("adres", "navigate: tylko pełne adresy http:// i https://")
        if okno.dialog:
            return _blad("cel", "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)")
        okno.pasek = None
        self._przed(okno)
        wynik = self.b.wyslij("Page.navigate", {"url": url}, okno.sesja, czas=CZAS_NAWIGACJI)
        if wynik.get("errorText"):
            return _blad("nawigacja", f"strona {czesci.hostname or ''} się nie otworzyła ({wynik['errorText']}): adres "
                                      "nie odpowiada albo filtr ruchu Komputera go nie przepuszcza (sieć lokalna, ten "
                                      "komputer)", url=okno.url)
        koniec = time.monotonic() + CZAS_NAWIGACJI
        while okno.laduje and time.monotonic() < koniec and not okno.dialog:
            time.sleep(0.05)
        self._odswiez_tytul(okno)
        tekst = f"przejście pod {czesci.netloc}"
        wynik_dzialania = self._po_dzialaniu(okno, tekst, str(args.get("delivery_mode") or "background"),
                                             window_id=okno.nr, title=okno.tytul, url=okno.url)
        sc = wynik_dzialania["structuredContent"]
        if sc.get("effect") == "suspected_noop" and wynik.get("loaderId"):
            # ten sam adres wczytany od nowa (nowy dokument), a strona wygląda tak samo: przejście się udało
            sc["effect"] = "confirmed"
            sc["message"] = wynik_dzialania["content"][0]["text"] = f"{tekst}; strona wczytana od nowa, bez zmian"
        return wynik_dzialania

    def _plan_paczki(self, args: dict) -> tuple[list[dict], dict | None, str]:
        """Kroki paczki sprawdzone przed pierwszym (zły krok 4 nic nie zmienia): [{"tool" (None: sam wait_for),
        "args", "czekaj" (warunek wait_for przed działaniem), "szukaj" (napis, rola, limit s: cel napisem)}],
        obserwacja na końcu (argumenty get_window_state albo None) i co poza odmową zasad zatrzymuje paczkę (`stop_on`:
        `error` krok nieudany, `unconfirmed` także krok bez potwierdzonego skutku). Domyślne `pid`, `window_id`
        i `session` paczki dostaje każdy krok, `delivery_mode` i `snapshot_id` (do `element_index`) kroki z celem. Cel
        napisem: `name` (cua-driver) albo `text` (poza type_text, gdzie
        `text` to wpisywany tekst), opcjonalnie `role`; nie razem z numerem ani punktem."""
        kroki = args.get("steps")
        if not isinstance(kroki, list) or not 1 <= len(kroki) <= MAKS_KROKOW:
            raise BladSterownika("invalid_batch", f"`steps`: lista od 1 do {MAKS_KROKOW} kroków")
        stop = args.get("stop_on", "error")
        if stop not in ("error", "unconfirmed", "refusal"):
            raise BladSterownika("invalid_batch", "`stop_on`: error (domyślnie: każdy nieudany krok zatrzymuje paczkę), "
                                                  "unconfirmed (także krok bez potwierdzonego skutku) albo refusal "
                                                  "(tylko odmowa twardych zasad)")
        obs = args.get("observe")
        if obs is None or obs is False:
            obserwacja = None
        elif obs is True or isinstance(obs, dict):
            obserwacja = {} if obs is True else dict(obs)
            if set(obserwacja) - {"include_screenshot", "max_elements", "window_id"}:
                raise BladSterownika("invalid_batch", "`observe`: include_screenshot, max_elements, window_id")
        else:
            raise BladSterownika("invalid_batch", "`observe`: true albo obiekt z argumentami get_window_state")
        domyslne = {k: args[k] for k in ("pid", "window_id", "session") if args.get(k) is not None}
        plan = []
        for i, krok in enumerate(kroki):
            def zly(tekst: str, i=i) -> BladSterownika:
                return BladSterownika("invalid_batch", f"krok {i + 1}: {tekst}", krok=i)
            if not isinstance(krok, dict):
                raise zly("krok to obiekt {tool, args} albo {<narzędzie>: args}")
            akcje = [k for k in krok if k not in POLA_KROKU]
            if "tool" in krok and not akcje:
                nazwa, a = krok["tool"], krok.get("args", {})
            elif "tool" not in krok and "args" not in krok and len(akcje) == 1:
                nazwa, a = akcje[0], krok[akcje[0]]
            elif not akcje and set(krok) <= {"wait_for", "timeout_ms"} and "wait_for" in krok:
                nazwa, a = None, {}
            else:
                raise zly("jeden krok to jedno działanie: {tool, args} albo {<narzędzie>: args}, opcjonalnie "
                          "z wait_for i timeout_ms")
            nazwa = ALIASY_KROKOW.get(nazwa, nazwa) if isinstance(nazwa, str) else nazwa
            czekaj = krok.get("wait_for")
            if nazwa == "wait_for":
                if czekaj is not None:
                    raise zly("wait_for podany dwa razy")
                nazwa, czekaj, a = None, a, {}
            if nazwa is not None and nazwa not in KROKI_PACZKI:
                raise zly(f"{nazwa} nie może być krokiem paczki (działania: {', '.join(sorted(KROKI_PACZKI))} "
                          "i wait_for; odczyt strony to `observe` na końcu paczki)")
            if not isinstance(a, dict):
                raise zly("argumenty kroku to obiekt")
            if czekaj is not None:
                if not isinstance(czekaj, dict):
                    raise zly("wait_for to obiekt {text, gone, url, timeout_ms}")
                try:
                    czekaj = self._warunek(czekaj)
                except BladSterownika as e:
                    raise zly(e.tekst) from None
            a = {**domyslne, **a}
            if nazwa not in (None, "navigate"):
                if args.get("delivery_mode") is not None:
                    a.setdefault("delivery_mode", args["delivery_mode"])
                if args.get("snapshot_id") and not a.get("element_token") and (
                        a.get("element_index") is not None or a.get("from_element") is not None):
                    a.setdefault("snapshot_id", args["snapshot_id"])
            wzor = a.pop("name", None)
            if nazwa != "type_text" and "text" in a:      # poza type_text `text` to napis celu (jak cel telefonu)
                if wzor is not None:
                    raise zly("cel napisem: `name` albo `text`, nie oba")
                wzor = a.pop("text")
            rola = a.pop("role", None)
            szukaj = None
            if wzor is not None or rola is not None:
                if not isinstance(wzor, str) or not _napis(wzor):
                    raise zly("cel napisem: `name` (albo `text`) z napisem elementu, opcjonalnie `role`")
                if rola is not None and (not isinstance(rola, str) or not rola.strip()):
                    raise zly("`role` to nazwa roli (button, link, textfield, checkbox…)")
                if nazwa in (None, "navigate", "drag"):
                    raise zly(f"{nazwa or 'wait_for'} nie ma celu napisem")
                if a.get("element_token") or a.get("element_index") is not None or a.get("x") is not None \
                        or a.get("y") is not None:
                    raise zly("cel numerem albo napisem, nie oba")
                a.pop("snapshot_id", None)
                ms = krok.get("timeout_ms")
                if ms is not None and (isinstance(ms, bool) or not isinstance(ms, (int, float)) or ms < 0):
                    raise zly(f"`timeout_ms` to liczba milisekund (najwyżej {int(CZAS_SZUKANIA_MAKS * 1000)})")
                limit = CZAS_SZUKANIA if ms is None else min(float(ms) / 1000, CZAS_SZUKANIA_MAKS)
                szukaj = (_napis(wzor)[:MAKS_NAPIS], (rola or "").strip().lower(), limit)
            plan.append({"tool": nazwa, "args": a, "czekaj": czekaj, "szukaj": szukaj})
        return plan, obserwacja, stop

    def _cel_napisem(self, okno: Okno, wzor: str, rola: str, limit: float,
                     wykonaj: Callable[[str, dict], dict]) -> tuple[dict | None, dict]:
        """Element kroku po napisie w świeżej migawce okna, zrobionej przez `wykonaj` (wejście ją zapamiętuje, więc
        krok oceni tak jak klik numerem). Kandydaci: elementy migawki (widoczne, nieprzykryte; bez paska adresu)
        z napisem równym wzorowi, a gdy takich nie ma, z napisem, który go zawiera; z nich te w widoku, a gdy w widoku
        nie ma żadnego, te poza nim (sterownik je przewinie). Jeden: ({"element_token"}, opis celu). Kilka: odmowa
        `cel_niejednoznaczny` z kandydatami (numery z tej migawki); żaden po `limit` s: `brak_celu`."""
        role = ROLE_CELU.get(rola, {rola}) if rola else None
        szukany = wzor.casefold()
        koniec = time.monotonic() + limit
        while True:
            w = wykonaj("get_window_state", {"pid": self.pid, "window_id": okno.nr, "include_screenshot": False})
            sc = w.get("structuredContent") if isinstance(w.get("structuredContent"), dict) else {}
            sid = sc.get("snapshot_id")
            if w.get("isError") or not isinstance(sid, str) or not isinstance(sc.get("elements"), list):
                return None, {"code": str(sc.get("code") or "migawka"),
                              "message": f"nie udało się odczytać okna: {sc.get('message') or ''}"[:300]}
            elementy = [e for e in sc["elements"] if isinstance(e, dict) and e.get("element_index") not in (None, 0)
                        and (role is None or e.get("role") in role)]
            pasujace: list[dict] = []
            for rowny in (True, False):
                pas = [e for e in elementy if (_napis(e.get("label")).casefold() == szukany if rowny
                                               else szukany in _napis(e.get("label")).casefold())]
                pasujace = [e for e in pas if "offscreen" not in (e.get("states") or ())] or pas
                if pasujace:
                    break
            if len(pasujace) == 1:
                e = pasujace[0]
                token = e.get("element_token") if isinstance(e.get("element_token"), str) and e.get(
                    "element_token") else f"{sid}:{e['element_index']}"
                return {"element_token": token}, {**self._cel_raportu(e), "snapshot_id": sid}
            if pasujace:
                kandydaci = [self._cel_raportu(e) for e in pasujace[:KANDYDACI]]
                lista = ", ".join(f"[{k['element_index']}] {dowod.opis_elementu(k)}" for k in kandydaci)
                return None, {"code": "cel_niejednoznaczny", "snapshot_id": sid, "kandydaci": kandydaci,
                              "message": f"„{wzor[:60]}” pasuje do {len(pasujace)} elementów ({lista}"
                                         f"{', …' if len(pasujace) > KANDYDACI else ''}); nic nie zrobione: wskaż "
                                         f"jeden numerem (element_index z migawki {sid}) albo dokładniejszym "
                                         "napisem lub rolą"}
            if time.monotonic() >= koniec:
                return None, {"code": "brak_celu", "snapshot_id": sid,
                              "message": f"żaden element{' z rolą ' + rola if rola else ''} nie ma napisu "
                                         f"„{wzor[:60]}” (szukane {limit:.1f} s); nic nie zrobione"}
            time.sleep(0.3)

    @staticmethod
    def _cel_raportu(el: dict) -> dict:
        """Element w raporcie kroku: numer, rola, napis i położenie, gdy sam napis go nie wskazuje."""
        return {"element_index": el["element_index"], "role": el.get("role"), "label": str(el.get("label") or "")[:120],
                **({"near": el["near"]} if el.get("near") else {})}

    def _cel_numerem(self, a: dict) -> dict | None:
        """Element wskazany numerem albo tokenem, z migawki, z której jest ten numer: co klikamy, widać też w raporcie."""
        sid, _, nr = str(a["element_token"]).rpartition(":") if a.get("element_token") else (
            str(a.get("snapshot_id") or ""), "", a.get("element_index"))
        with self._lock:
            m = self._migawki.get(sid)
        try:
            el = m["elementy"].get(int(nr)) if m else None
        except (TypeError, ValueError):
            return None
        return {**self._cel_raportu(el), "snapshot_id": sid} if el else None

    def _krok_paczki(self, i: int, krok: dict, start: float,
                     wykonaj: Callable[[str, dict], dict], wl=None) -> tuple[dict, str]:
        """Jeden krok paczki: limit czasu paczki, okno, wait_for przed działaniem, cel napisem i działanie przez
        `wykonaj`. (raport kroku, wiersz wyniku)."""
        nazwa, a = krok["tool"], dict(krok["args"])
        etykieta = nazwa or "wait_for"
        raport: dict[str, Any] = {"index": i, "tool": etykieta}

        def blad(faza: str, kod: str, tekst: str, **dane: Any) -> tuple[dict, str]:
            raport.update(ok=False, phase=faza, code=kod, message=tekst, **dane)
            return raport, f"{i + 1}. {etykieta}: BŁĄD {kod}: {tekst}"

        if time.monotonic() - start >= CZAS_PACZKI:
            return blad("time_budget", "czas_paczki", f"paczka zużyła {CZAS_PACZKI:.0f} s przed tym krokiem")
        a.setdefault("pid", self.pid)
        if a.get("window_id") is None:
            a["window_id"] = self.aktywne_okno(wl)      # z kluczem zadania: jego aktywna karta (także okno otwarte krokiem)
        okno = self.okno(a["window_id"])
        if okno is None:
            return blad("find", "okno", "nie ma takiego okna przeglądarki; zrób list_windows")
        raport["window_id"] = okno.nr
        if krok["czekaj"] and wl is not None and not self.nalezy(okno.nr, wl):
            # działanie kroku ocenia `wykonaj`, ale samo czekanie czyta adres i treść strony już tutaj
            return blad("find", "cudze_okno", CUDZE_OKNO, next_step="fresh_state")
        cel = ""
        try:
            if krok["czekaj"]:
                ok, ile, opis = self._czekaj(okno, *krok["czekaj"])
                raport["wait_for"] = {"met": ok, "waited_ms": round(ile * 1000)}
                if not ok:
                    return blad("wait_for", "czas_minal", f"po {ile:.1f} s {opis}")
                if nazwa is None:
                    raport.update(ok=True, message=f"{opis} (po {ile:.1f} s)",
                                  proof={"confirmed": True, "text": "warunek spełniony"})
                    return raport, f"{i + 1}. wait_for: {dowod.z_werdyktem(raport['message'], raport['proof'])}"
            if krok["szukaj"]:
                znaleziony, opis_celu = self._cel_napisem(okno, *krok["szukaj"], wykonaj)
                if znaleziony is None:
                    return blad("find", opis_celu.pop("code"), opis_celu.pop("message"), **opis_celu)
                a.update(znaleziony)
            else:
                opis_celu = self._cel_numerem(a)
            if opis_celu:
                raport["target"] = opis_celu
                cel = self._bez_hasla(f" [{opis_celu['element_index']}] {dowod.opis_elementu(opis_celu)}")
            wynik = wykonaj(nazwa, a)
        except BladSterownika as e:
            return blad("action", e.kod, e.tekst, **e.dane)
        except cdp.BladCDP as e:
            return blad("action", "cdp", f"przeglądarka: {self._bez_hasla(e.tekst)[:200]}")
        sc = wynik.get("structuredContent") if isinstance(wynik.get("structuredContent"), dict) else {}
        tekst = str(sc.get("message") or next((c.get("text") for c in wynik.get("content") or []
                                                if isinstance(c, dict) and c.get("type") == "text"), "") or "")
        ok = not wynik.get("isError")
        tekst = self._bez_hasla(tekst)
        raport.update(ok=ok, message=tekst[:600])
        for k in ("effect", "code", "rule", "decision", "next_step", "zasloniety_przez", "dialog", "bank_po_kliku"):
            if k in sc:
                raport[k] = sc[k]
        if ok:
            raport["proof"] = sc.get("proof") or dowod.dowod_strony(sc.get("effect"))
            tekst = dowod.z_werdyktem(tekst, raport["proof"])
        else:
            raport["phase"] = "action"
        return raport, f"{i + 1}. {nazwa}{cel}: {'' if ok else 'BŁĄD ' + str(sc.get('code') or 'blad') + ': '}{tekst}"

    def run_steps(self, args: dict, konfig: dict, wykonaj: Callable[[str, dict], dict], wl=None) -> dict:
        """Paczka kroków w jednym wywołaniu (kontrakt run_steps cua-driver 0.38, najwyżej MAKS_KROKOW kroków
        i CZAS_PACZKI s). Każdy krok, także migawka do celu napisem i obserwacja na końcu, idzie przez `wykonaj`:
        w usłudze to wejście, czyli ta sama droga co pojedyncze wywołanie (twarde zasady na stronie po poprzednim
        kroku, świeży element, dziennik, ukrywanie sekretów). Odmowa zasad (`decision` w wyniku kroku: czlowiek,
        odmowa, wstrzymane) zatrzymuje paczkę zawsze, tak samo pole, które po wpisie ma inną treść niż wpisana
        (dowod.zly_wpis); zwykły błąd kroku przy `stop_on: error` (domyślnie), a krok bez potwierdzonego skutku przy
        `unconfirmed`. Kroki po zatrzymaniu nie idą. Każdy krok ma `proof` (co potwierdził odczyt pola albo strony),
        a `unconfirmed` w wyniku to numery kroków bez potwierdzenia. Wynik: wiersz z paragonem na krok,
        structuredContent {ok, total, executed, failed_step, unconfirmed, steps, observation}; przy zatrzymaniu `code`,
        `rule`, `decision` i `next_step` kroku na wierzchu (np. wymaga_czlowieka). `observe`: migawka okna po ostatnim kroku z `*` przy elementach, których
        nie było w stanie okna sprzed paczki (różnica od ostatniego odczytu albo działania)."""
        try:
            plan, obserwacja, stop = self._plan_paczki(args)
        except BladSterownika as e:
            return _blad("invalid_batch", f"run_steps odrzucone przed pierwszym krokiem: {e.tekst}", executed=0,
                         failed_step=e.dane.get("krok"))
        start = time.monotonic()
        nr_paczki = args.get("window_id") if args.get("window_id") is not None else self.aktywne_okno()
        okno_paczki = self.okno(nr_paczki)
        stan = okno_paczki.stan if okno_paczki is not None else None
        baza = Counter(stan["klucze"]) if stan else None
        raporty: list[dict] = []
        linie: list[str] = []
        zatrzymany = None
        ostatnie_okno = nr_paczki
        for i, krok in enumerate(plan):
            raport, linia = self._krok_paczki(i, krok, start, wykonaj, wl)
            raporty.append(raport)
            linie.append(linia)
            ostatnie_okno = raport.get("window_id", ostatnie_okno)
            if raport["ok"]:
                staje = dowod.zly_wpis(raport) or stop == "unconfirmed" and raport["proof"]["confirmed"] is not True
            else:
                staje = raport.get("decision") or stop != "refusal" or raport.get("phase") == "time_budget"
            if staje:
                zatrzymany = i
                break
        n, bledy = len(plan), sum(not r["ok"] for r in raporty)
        bez_dowodu = [r["index"] for r in raporty if r["ok"] and r["proof"]["confirmed"] is not True]
        if zatrzymany in bez_dowodu:
            naglowek = (f"run_steps: krok {zatrzymany + 1} z {n} nie ma potwierdzonego skutku, więc paczka stanęła po "
                        f"nim; niewykonane: {n - zatrzymany - 1}")
        elif zatrzymany is not None:
            naglowek = (f"run_steps: krok {zatrzymany + 1} z {n} zatrzymał paczkę; wykonane przed nim: {zatrzymany}, "
                        f"niewykonane: {n - zatrzymany - 1}")
        elif bledy:
            naglowek = f"run_steps: {n} kroków, {bledy} z błędem (stop_on: refusal, więc paczka szła dalej)"
        else:
            naglowek = f"run_steps: {n}/{n} kroków wykonanych"
        if bez_dowodu and bez_dowodu != [zatrzymany]:
            naglowek += f"; bez potwierdzonego skutku: {', '.join(str(k + 1) for k in bez_dowodu)}"
        sc: dict[str, Any] = {"ok": not bledy and zatrzymany is None, "message": naglowek, "total": n,
                              "executed": len(raporty), "failed_step": zatrzymany, "unconfirmed": bez_dowodu,
                              "steps": raporty,
                              "elapsed_ms": round((time.monotonic() - start) * 1000)}
        if zatrzymany is not None:
            for k in ("code", "rule", "decision", "next_step"):
                if k in raporty[zatrzymany]:
                    sc[k] = raporty[zatrzymany][k]
            if raporty[zatrzymany]["ok"]:
                sc.update(code="skutek_niepotwierdzony", next_step="fresh_state")
        obrazy: list[dict] = []
        if obserwacja is not None:
            nr = obserwacja.get("window_id") if obserwacja.get("window_id") is not None else ostatnie_okno
            maks = obserwacja.get("max_elements")
            w = wykonaj("get_window_state", {
                "pid": self.pid, "window_id": nr, "include_screenshot": obserwacja.get("include_screenshot") is True,
                "max_elements": maks if isinstance(maks, int) and not isinstance(maks, bool) and maks > 0
                else OBSERWACJA_MAKS})
            osc = w.get("structuredContent") if isinstance(w.get("structuredContent"), dict) else {}
            if w.get("isError") or not isinstance(osc.get("elements"), list):
                sc["observation"] = {"ok": False,
                                     "message": self._bez_hasla(str(osc.get("message") or "brak odczytu okna"))[:300]}
                linie.append(f"obserwacja: BŁĄD {sc['observation']['message']}")
            else:
                elementy = osc["elements"]
                nowe = self._nowe_od(baza, osc) if baza is not None and nr == nr_paczki else set()
                for el in elementy:
                    if isinstance(el, dict) and el.get("element_index") in nowe:
                        el["new"] = True
                sc["observation"] = {"ok": True, "elements": elementy, **{k: osc[k] for k in (
                    "snapshot_id", "window_id", "title", "url", "element_count", "offscreen_count", "covered_count",
                    "dialog", "file_chooser", "screenshot_error", "warning", "gmail_3ds") if k in osc}}
                if baza is not None and nr == nr_paczki:
                    sc["observation"]["new_count"] = len(nowe)
                tytul_obs = self._bez_hasla(str(osc.get("title") or ""))
                url_obs = self._bez_hasla(str(osc.get("url") or ""))
                linie.append(f"obserwacja: okno {nr} „{tytul_obs}” {url_obs}; migawka "
                             f"{osc.get('snapshot_id')}" + (f"; nowe od stanu sprzed paczki (*): {len(nowe)}"
                                                           if "new_count" in sc["observation"] else ""))
                linie += self._linie_migawki(tytul_obs, elementy, nowe)
                if osc.get("warning"):
                    linie.append(str(osc["warning"]))
                obrazy = [c for c in w.get("content") or [] if isinstance(c, dict) and c.get("type") == "image"]
        return {"content": [{"type": "text", "text": "\n".join([naglowek, *linie])}, *obrazy],
                "structuredContent": sc, "isError": zatrzymany is not None}

    def _nowe_od(self, baza: Counter, osc: dict) -> set:
        """Numery elementów obserwacji, których nie było w stanie okna sprzed paczki: ten sam klucz co paragon
        (_klucz: rola, napis, wartość, stany, trzech przodków) na napisach sprzed ukrycia sekretów (migawka
        w sterowniku), więc ukryty klucz w napisie nie robi z elementu nowego. Elementów bez napisu (kontenery)
        nie oznaczamy: przy kilku takich samych nie wiadomo, który doszedł."""
        with self._lock:
            m = self._migawki.get(str(osc.get("snapshot_id") or ""))
        surowe = (m or {}).get("elementy") or {}
        po_nr = {}
        for el in osc.get("elements") or []:
            if isinstance(el, dict) and el.get("element_index") is not None:
                surowy = surowe.get(el["element_index"], el)
                po_nr[el["element_index"]] = {**el, "role": surowy.get("role"), "label": str(surowy.get("label") or "")}
        zostalo = Counter(baza)
        nowe = set()
        for nr, el in po_nr.items():
            if nr == 0:
                continue
            k = self._klucz(el, po_nr)
            if zostalo[k] > 0:
                zostalo[k] -= 1
            elif el["label"]:
                nowe.add(nr)
        return nowe

    # ------------------------------------------------------------------ MCP

    def wywolaj(self, nazwa: str, args: dict, konfig: dict,
                wykonaj: Callable[[str, dict], dict] | None = None, wl=None) -> dict:
        """Jedno narzędzie MCP; wynik w formacie tools/call (content, structuredContent, isError). `wykonaj`: droga
        jednego kroku run_steps (wejście: twarde zasady przed każdym krokiem); bez niej run_steps nie działa, bo
        kroki nie przeszłyby przez zasady. `wl`: klucz zadania agenta od wejścia: narzędzie działa tylko na jego
        kartach (bez window_id na jego aktywnej karcie, okno_dla), cudza karta to odmowa `cudze_okno`."""
        return self._bez_hasla_w_odpowiedzi(self._wywolaj(nazwa, args, konfig, wykonaj, wl))

    def _wywolaj(self, nazwa: str, args: dict, konfig: dict,
                 wykonaj: Callable[[str, dict], dict] | None = None, wl=None) -> dict:
        args = args if isinstance(args, dict) else {}
        try:
            if wl is not None and nazwa in OKNOWE:
                if args.get("window_id") is None:
                    args = {**args, "window_id": self.okno_dla(wl)}
                elif self.okno(args["window_id"]) is not None and not self.nalezy(args["window_id"], wl):
                    return _blad("cudze_okno", CUDZE_OKNO, next_step="fresh_state")
                okno = self.okno(args["window_id"])
                if okno is not None and (nazwa in DZIALANIA_AGENTA or nazwa == "bring_to_front"):
                    with self._lock:
                        self._aktywne = okno.nr                   # podgląd w HQ: karta ostatniego działania agenta
            if nazwa in DZIALANIA_AGENTA:
                # wybór pliku z wcześniejszego działania (albo kliknięcia właściciela) nie należy do tego wywołania;
                # stronę, która czeka na plik, pokazuje dalej get_window_state (file_chooser)
                for o in self.okna():
                    if wl is None or o.wlasciciel == wl:
                        o.wybor_pliku = None
            if nazwa == "get_window_state":
                return self.get_window_state(args, konfig)
            if nazwa == "run_steps":
                if wykonaj is None:
                    return _blad("narzedzie", "run_steps działa tylko przez wejście Komputera (zasady oceniają każdy "
                                              "krok)")
                return self.run_steps(args, konfig, wykonaj, wl)
            if nazwa == "wait_for":
                return self.wait_for(args)
            if nazwa == "navigate":
                return self.navigate(args)
            if nazwa in ("click", "double_click", "right_click"):
                return self.click(args, nazwa)
            if nazwa == "drag":
                return self.drag(args)
            if nazwa == "scroll":
                return self.scroll(args)
            if nazwa == "type_text":
                return self.type_text(args)
            if nazwa == "press_key":
                return self.press_key(args)
            if nazwa == "hotkey":
                return self.press_key(args, hotkey=True)
            if nazwa == "set_value":
                return self.set_value(args)
            if nazwa == "fill_card":
                return self.fill_card(args)
            if nazwa == "fill_password":
                return self.fill_password(args)
            if nazwa == "launch_app":
                return self.launch_app(args, wl)
            if nazwa == "kill_app":
                return self.kill_app(args, wl)
            if nazwa == "bring_to_front":
                return self.bring_to_front(args)
            if nazwa == "list_windows":
                return self.list_windows(args, wl)
            if nazwa == "list_apps":
                return self.list_apps(args, wl)
            if nazwa == "get_desktop_state":
                return self.get_desktop_state(args, konfig)
            if nazwa == "get_screen_size":
                okno = self._okno_z(args, wymagaj=False)
                sz, wy = okno.rozmiar if okno else przegladarka.EKRAN
                return _wynik(f"{round(sz)}x{round(wy)}", width=round(sz), height=round(wy))
            if nazwa == "set_config":
                for k in ("capture_scope", "capture_mode", "max_image_dimension"):
                    if args.get("key") == k:
                        konfig[k] = args.get("value")
                    elif k in args:
                        konfig[k] = args[k]
                return _wynik("ustawione", config=dict(konfig))
            if nazwa == "get_config":
                return _wynik("konfiguracja", **dict(konfig))
            if nazwa in ("start_session", "end_session", "set_agent_cursor_enabled", "set_agent_cursor_motion",
                         "set_agent_cursor_theme"):
                return _wynik("ok", session=args.get("session"))
            return _blad("narzedzie", f"narzędzia {nazwa} sterownik CDP nie ma")
        except BladSterownika as e:
            return _blad(e.kod, e.tekst, **e.dane)
        except cdp.KoniecPrzegladarki:
            return _blad("przegladarka", "przeglądarka Jarva nie działa (usługa uruchomi ją ponownie)")
        except cdp.BladCDP as e:
            return _blad("cdp", f"przeglądarka: {self._bez_hasla(e.tekst)[:200]}")

    def obsluz_mcp(self, msg: dict, konfig: dict, wykonaj: Callable[[str, dict], dict] | None = None,
                   wl=None) -> dict | None:
        """Wiadomość JSON-RPC MCP od wejścia; odpowiedź (None dla powiadomień). `wykonaj`, `wl`: jak w `wywolaj`."""
        ident, metoda = msg.get("id"), msg.get("method")
        if ident is None or metoda is None:
            return None
        params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
        if metoda == "initialize":
            wynik = {"protocolVersion": str(params.get("protocolVersion") or "2025-06-18"),
                     "capabilities": {"tools": {"listChanged": False}},
                     "serverInfo": {"name": "jarvo-komputer-cdp", "version": WERSJA}, "instructions": INSTRUKCJE}
        elif metoda == "ping":
            wynik = {}
        elif metoda == "tools/list":
            wynik = {"tools": NARZEDZIA}
        elif metoda == "tools/call":
            wynik = self.wywolaj(str(params.get("name") or ""), params.get("arguments") or {}, konfig, wykonaj, wl)
        else:
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": f"metoda {metoda}"}}
        return {"jsonrpc": "2.0", "id": ident, "result": wynik}


# ---------------------------------------------------------------------- opis narzędzi (tools/list)

def _schemat(**wlasnosci) -> dict:
    return {"type": "object", "properties": wlasnosci, "additionalProperties": True}


_INT, _NUM, _STR = {"type": "integer"}, {"type": "number"}, {"type": "string"}
_TRYB = {"type": "string", "enum": ["background", "foreground"]}
_CEL = dict(pid=_INT, window_id=_INT, element_index=_INT, element_token=_STR, snapshot_id=_STR, x=_NUM, y=_NUM,
            session=_STR, delivery_mode=_TRYB)
_MOD = {"type": "array", "items": _STR}
NARZEDZIA = [
    {"name": "list_apps", "description": "Uruchomione aplikacje (przeglądarka Jarva).", "inputSchema": _schemat(
        session=_STR)},
    {"name": "list_windows", "description": "Okna (karty) przeglądarki Jarva.", "inputSchema": _schemat(
        on_screen_only={"type": "boolean"}, pid=_INT, session=_STR)},
    {"name": "get_window_state", "description": "Drzewo elementów okna i zrzut.", "inputSchema": _schemat(
        pid=_INT, window_id=_INT, session=_STR, max_elements=_INT, include_screenshot={"type": "boolean"},
        query=_STR), "capabilities": ["accessibility.element_tokens"]},
    {"name": "get_desktop_state", "description": "Zrzut aktywnego okna.", "inputSchema": _schemat(session=_STR)},
    {"name": "get_screen_size", "description": "Rozmiar obszaru strony.", "inputSchema": _schemat(session=_STR)},
    {"name": "get_config", "description": "Ustawienia sesji.", "inputSchema": _schemat(session=_STR)},
    {"name": "set_config", "description": "capture_scope, capture_mode, max_image_dimension.",
     "inputSchema": _schemat(key=_STR, value={}, session=_STR, capture_scope=_STR, capture_mode=_STR,
                             max_image_dimension=_INT)},
    {"name": "start_session", "description": "Początek sesji.", "inputSchema": _schemat(session=_STR)},
    {"name": "end_session", "description": "Koniec sesji.", "inputSchema": _schemat(session=_STR)},
    {"name": "set_agent_cursor_enabled", "description": "Kursor agenta (bez znaczenia w przeglądarce).",
     "inputSchema": _schemat(enabled={"type": "boolean"}, cursor_id=_STR, session=_STR)},
    {"name": "bring_to_front", "description": "Okno na wierzch.", "inputSchema": _schemat(pid=_INT, window_id=_INT)},
    {"name": "click", "description": "Klik elementem albo w punkt.", "inputSchema": _schemat(
        **_CEL, button={"type": "string", "enum": ["left", "right", "middle"]}, count=_INT, modifier=_MOD),
     "capabilities": ["accessibility.element_tokens", "input.delivery_mode"]},
    {"name": "double_click", "description": "Podwójny klik.", "inputSchema": _schemat(**_CEL, modifier=_MOD),
     "capabilities": ["accessibility.element_tokens", "input.delivery_mode"]},
    {"name": "right_click", "description": "Prawy klik.", "inputSchema": _schemat(**_CEL, modifier=_MOD),
     "capabilities": ["accessibility.element_tokens", "input.delivery_mode"]},
    {"name": "drag", "description": "Przeciągnięcie.", "inputSchema": _schemat(
        pid=_INT, window_id=_INT, from_x=_NUM, from_y=_NUM, to_x=_NUM, to_y=_NUM, from_element=_INT,
        to_element=_INT, snapshot_id=_STR, button=_STR, modifier=_MOD, session=_STR, delivery_mode=_TRYB),
     "capabilities": ["input.delivery_mode"]},
    {"name": "scroll", "description": "Przewijanie.", "inputSchema": _schemat(
        **_CEL, direction={"type": "string", "enum": ["up", "down", "left", "right"]}, amount=_INT, modifier=_MOD),
     "capabilities": ["input.scroll.coordinates", "input.delivery_mode"]},
    {"name": "type_text", "description": "Pisanie w pole z fokusem albo we wskazany element.", "inputSchema": _schemat(
        **_CEL, text=_STR), "capabilities": ["input.delivery_mode"]},
    {"name": "fill_card", "description": "Karta płatnicza z sejfu konfiguracji (`card`: nazwa wpisu) wpisana w pola "
                                         "karty strony, także w ramce płatności; numer, ważność i CVC nie wracają "
                                         "w wyniku. Tylko po zgodzie na płatność klikniętej przez właściciela w panelu dla tego sklepu.",
     "inputSchema": _schemat(pid=_INT, window_id=_INT, card=_STR, session=_STR, delivery_mode=_TRYB),
     "capabilities": ["input.delivery_mode"]},
    {"name": "fill_password", "description": "Hasło konta w polach hasła strony (rejestracja: hasło i jego powtórzenie, "
                                             "logowanie: jedno pole): z sejfu dla domeny tej karty albo nowe, losowe "
                                             "i zapisane w sejfie; hasło nie wraca w wyniku. `login`: e-mail albo "
                                             "dokładna nazwa konta, wymagana przy kilku kontach lub zmianie subdomeny.",
     "inputSchema": _schemat(pid=_INT, window_id=_INT, login=_STR, session=_STR, delivery_mode=_TRYB),
     "capabilities": ["input.delivery_mode"]},
    {"name": "press_key", "description": "Klawisz z modyfikatorami.", "inputSchema": _schemat(
        **_CEL, key=_STR, modifiers=_MOD), "capabilities": ["input.delivery_mode"]},
    {"name": "hotkey", "description": "Skrót klawiszowy.", "inputSchema": _schemat(
        pid=_INT, window_id=_INT, keys=_MOD, session=_STR, delivery_mode=_TRYB),
     "capabilities": ["input.delivery_mode"]},
    {"name": "set_value", "description": "Wartość pola albo listy wyboru.", "inputSchema": _schemat(
        pid=_INT, window_id=_INT, element_index=_INT, element_token=_STR, snapshot_id=_STR, value=_STR,
        session=_STR), "capabilities": ["accessibility.element_tokens"]},
    {"name": "launch_app", "description": "Chromium z adresami http(s) w nowych kartach.", "inputSchema": _schemat(
        name=_STR, bundle_id=_STR, urls=_MOD, session=_STR, launch_path=_STR, additional_arguments=_MOD,
        creates_new_application_instance={"type": "boolean"})},
    {"name": "kill_app", "description": "Zamyka karty przeglądarki Jarva.", "inputSchema": _schemat(pid=_INT)},
    {"name": "navigate", "description": "Karta pod adres http(s) przez proxy filtrujące; paragon po wczytaniu strony.",
     "inputSchema": {**_schemat(url=_STR, pid=_INT, window_id=_INT, session=_STR), "required": ["url"]}},
    {"name": "wait_for", "description": (
        "Czeka w sterowniku, aż tekst będzie na stronie (`gone: true`: aż zniknie) albo adres karty będzie pasował "
        "(`url`: fragment albo wzór z *); timeout_ms domyślnie 10000, najwyżej 30000."), "inputSchema": _schemat(
        pid=_INT, window_id=_INT, text=_STR, gone={"type": "boolean"}, url=_STR,
        timeout_ms={"type": "integer", "minimum": 0, "maximum": int(CZEKANIE_WARUNKU_MAKS * 1000)}, session=_STR)},
    {"name": "run_steps", "description": (
        f"Do {MAKS_KROKOW} kroków w jednym wywołaniu, po kolei; każdy krok oceniają twarde zasady wejścia przed nim, "
        "na stronie po poprzednim kroku. Krok: {tool, args} albo {<narzędzie>: args} (click, double_click, "
        "right_click, type_text, press_key, hotkey, set_value, scroll, drag, navigate), opcjonalnie wait_for "
        "(warunek przed działaniem) i timeout_ms (szukanie celu napisem, najwyżej 10000); sam {wait_for: {...}} to "
        "krok czekania. Cel: element_index (z snapshot_id paczki albo kroku), element_token albo napis: name "
        "(albo text poza type_text) i opcjonalnie role; kilka pasujących albo żaden = odmowa kroku z kandydatami. "
        "Odmowa zasad zatrzymuje paczkę zawsze (kolejne kroki nie idą), tak samo wpis, po którym pole ma inną treść niż "
        "wpisana; zwykły błąd przy stop_on=error, krok bez potwierdzonego skutku przy stop_on=unconfirmed. Każdy krok ma "
        "proof: co potwierdził odczyt pola albo strony. observe: migawka na końcu z * przy nowych elementach."),
     "inputSchema": {
        "type": "object", "required": ["steps"], "additionalProperties": True, "properties": {
            "steps": {"type": "array", "minItems": 1, "maxItems": MAKS_KROKOW, "items": {"type": "object"}},
            "stop_on": {"type": "string", "enum": ["error", "unconfirmed", "refusal"]},
            "observe": {"type": ["boolean", "object"]}, "pid": _INT, "window_id": _INT, "snapshot_id": _STR,
            "delivery_mode": _TRYB, "session": _STR}}},
]
