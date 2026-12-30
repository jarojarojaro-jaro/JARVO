"""Jarvo HQ: edytor filmów (logika bez serwera, testowalna).

Projekt montażu to mały JSON (zapisywany obok filmu jako `<nazwa>.edycja.json`):

    {"version": 1, "canvas": {"w": 1080, "h": 1920, "fps": 30},
     "clips": [{"src": "/opt/data/jarvo/.../film.mp4", "in": 0.0, "out": 4.2, "speed": 1.0,
                "volume": 1.0, "muted": false, "fit": "contain",     # pasy; "blur" = rozmyte tło; "cover" + fx, fy, zoom
                "fadeIn": 0.0, "fadeOut": 0.0,                      # narastanie i wyciszanie dźwięku (s, opcjonalne)
                "voice": "sredni",                                  # czysty głos: lekki | sredni | mocny (opcjonalny)
                "color": {"look": "cieply", "contrast": 10},          # grade koloru (opcjonalny, KOLOR_* i kolor_norm)
                "transition": {"type": "fade", "dur": 0.5}}],      # przejście do następnego klipu (opcjonalne)
     "texts": [{"start": 0.5, "end": 3.0, ...}],          # wygląd rysuje przeglądarka (PNG na klatkę)
     "audio": [{"src": ".../muzyka.mp3", "start": 0.0, "in": 0.0, "out": 30.0, "volume": 0.4, "fadeOut": 2.0}]}   # + "voice"

Klipy leżą jeden za drugim (ścieżka główna jak w CapCut), napisy i muzyka mają własny czas.
Przejście leży na środku cięcia i nie skraca filmu: klip A gra dalej za cięciem, klip B zaczyna przed nim
(materiał spoza przycięcia; gdy go brak, stoi skrajna klatka), więc napisy i muzyka zostają na miejscu.
Eksport: jeden przebieg ffmpeg (klipy → concat albo xfade/acrossfade → nakładki PNG → miks audio), plik obok oryginału;
H.264 kartą graficzną przez VA-API, gdy działa, inaczej x264 (koder_wideo, wspólny ze skryptami Wideografa).
Napisy rasteryzuje przeglądarka tą samą funkcją, którą rysuje podgląd, więc eksport wygląda jak podgląd.
"""

from __future__ import annotations

import contextlib
import copy
import functools
import hashlib
import itertools
import json
import math
import os
import re
import shutil
import subprocess
import tempfile
import time
import uuid
from pathlib import Path
from typing import Any, NamedTuple

VIDEO_EXT = {".mp4", ".webm", ".mov", ".mkv", ".m4v"}
IMAGE_EXT = {".png", ".jpg", ".jpeg", ".webp"}
AUDIO_EXT = {".mp3", ".wav", ".m4a", ".aac", ".ogg", ".flac", ".opus"}
MEDIA_EXT = VIDEO_EXT | IMAGE_EXT | AUDIO_EXT

MAX_CLIPS = 200
MAX_TEXTS = 60
MAX_TYPO = 400           # bloków typografii (blok = 1–6 słów naraz, jak w montażu słowo po słowie)
MAX_TYPO_WORDS = 14
TYPO_MOTYWY = ("czysty", "kino", "ulica", "energia", "elegancki", "podcast", "vlog", "komiks", "magazyn", "tech",
               "nowoczesny", "retro", "neon", "show")   # te same klucze co TYPO_MOTYWY w 48-typografia.js
TYPO_UKLADY = ("kolumna", "schodki", "srodek", "skos", "3d", "za", "rozrzut")
TYPO_WEJSCIA = ("ciecie", "pop", "kontur", "maska", "pisanie", "zjazd", "skok")
TYPO_WYJSCIA = ("ciecie", "zanik", "smuga")
TYPO_STYLE = ("wypelnij", "kontur", "3d", "blask", "tlo", "obrys", "show")
TYPO_KROJE = ("bricolage", "bricolageL", "montserrat", "montserratI", "montserratL", "unbounded", "unboundedL",
              "poppins", "poppinsL", "inter", "interL", "archivo", "rubik", "spartan", "kanit", "kanitI", "outfit",
              "syne", "raleway", "anton", "bebas", "barlow", "barlowI", "barlowL", "oswald", "teko", "fjalla",
              "staatliches", "shoulders", "saira", "titan", "baloo", "balooL", "nunito", "paytone", "dynapuff",
              "coiny", "grandstander", "playfair", "playfairI", "instrument", "instrumentI", "abril", "dmserif",
              "dmserifI", "lora", "bodoni", "cormorant", "cormorantI", "fraunces", "alfaslab", "yeseva", "caveat",
              "pacifico", "dancing", "lobster", "kaushan", "greatvibes", "amatic", "brush", "patrick", "graffiti",
              "shrikhand", "bangers", "neon", "grunge", "righteous", "bungee", "monoton", "pixel", "glitch",
              "bubbles", "russo", "blackops", "sigmar", "rammetto", "space", "spaceL", "mono", "audiowide", "chakra",
              "spaceMono", "majorMono")   # te same klucze co TYPO_KROJE w 48-typografia.js
# Wirtualna kamera z głębią (typo.kamera, blok.z, blok.kamera, słowo.z): te same listy i liczby co TYPO_KAMERA
# w 48-typografia.js (test pilnuje zgodności). Osoba (film) stoi na głębokości z = 1, napis przed nią ma z < 1,
# za nią z > 1. Kamera ma przejazd w głąb `z` (0 = spoczynek) i przesunięcie `x`, `y` (część kadru); punkt
# w spoczynku (x, y) na głębokości z widać w (0,5 + ((x − 0,5)·z − kx) / (z − kz), …) w skali z / (z − kz),
# więc bliższy napis rośnie i przesuwa się mocniej niż film (paralaksa), a w spoczynku wszystko stoi jak w planie.
TYPO_KAMERY = ("brak", "spokojna", "dynamiczna")      # styl kamery planu: ruchy dobrane z bloków (kamera_ruchy)
TYPO_RUCHY = ("najazd", "odjazd", "przesuniecie", "brak")
TYPO_KIERUNKI = ("lewo", "prawo", "gora", "dol")
TYPO_KRZYWE = ("plynnie", "uderzenie")
TYPO_OSTROSC = ("napis", "osoba")
KAMERA_Z = {"przod": 0.8, "tyl": 1.3}   # głębia bloku bez pola `z` (warstwa przed osobą / za osobą)
KAMERA_ZMAX = 0.25        # najgłębszy najazd: film ×1,33 (dalej obraz z telefonu robi się miękki)
KAMERA_SILA = {"spokojna": 0.35, "dynamiczna": 0.6}   # siła ruchów dobranych ze stylu
KAMERA_UDERZENIE = 0.4    # s: ruch „uderzenie” (szybki start, miękkie lądowanie) od słowa
KAMERA_MIN_BLOK = 0.6     # s: krótszy blok nie dostaje ruchu ze stylu (oko nie zdąży go zobaczyć)
KAMERA_TRZYMAJ = 2.5      # s: spokojna kamera trzyma najazd co najmniej tyle, zanim odjedzie
KAMERA_SKALA = 1.15       # najazd powiększa napis swojego bloku najwyżej tyle (szeroki blok nie wypada z kadru)
TYPO_LEAD = 0.03          # słowo wchodzi tuż przed dźwiękiem (TYPO_LEAD w 48-typografia.js)
# Efekty bloku (`blok.efekt`): pierścień wokół głowy i przejście przez osobę. Te same listy i liczby co TYPO_EFEKT
# w 48-typografia.js (test pilnuje zgodności). Blok z efektem rysuje się w obu warstwach: część za osobą idzie
# pod jej sylwetkę (maska.py), część przed osobą nad nią.
TYPO_EFEKTY = ("pierscien", "przejscie")
EFEKT_KIERUNKI = ("lewo", "prawo")
EFEKT_KOLEJNOSC = ("za-przod", "przod-za")
EFEKT_PREDKOSC = (5, 40, 180)    # °/s pierścienia: najmniej, domyślnie, najwięcej
EFEKT_NACHYLENIE = (40, 14)      # ° pierścienia: ±najwięcej, domyślnie (przód niżej, jak koło widziane z góry)
EFEKT_SLEDZ = 40                 # najwięcej punktów śledzenia głowy (t, dx, dy) w bloku
# Przejścia między klipami: klucz = nazwa przejścia xfade w FFmpeg, "blur" = przenikanie z rozmyciem Gaussa (nasze).
# Te same klucze co ED_PRZEJSCIA w hq/web/src/49-przejscia.js (podgląd rysuje je tymi samymi wzorami).
PRZEJSCIA = ("fade", "fadeblack", "fadewhite", "blur", "zoomin", "pixelize", "slideleft", "slideright", "slideup",
             "slidedown", "coverleft", "coverright", "wipeleft", "wiperight", "smoothleft", "circleopen")
PRZEJSCIE_D = 0.5        # domyślna długość przejścia (s)
ROZMYCIE_PRZEJSCIA = 40  # rozmycie przy cięciu: σ = krótszy bok kadru / 40 (27 px przy 1080)
# Korekcja koloru klipu („grade”: edytor HQ, projekt.py kolor, kolor.py Wideografa) to jeden słownik. Jego część
# punktowa (wejście log, ekspozycja i balans w świetle liniowym, style i cztery suwaki, koła ASC CDL, krzywe, odcienie,
# gęstość, vibrance, look z siłą, ochrona skóry) jest wypiekana przez kolor_lut do jednej tablicy 3D (.cube, 33 punkty):
# eksport nakłada ją filtrem lut3d (tetrahedralnie, 16 bit na kanał), podgląd jako teksturę (kolor_lut_png).
# Wykończenie (poświata, deband, winieta, ostrość, ziarno) to osobne filtry po tablicy (kolor_filter).
# Style i suwaki to przepis z 49-kolor.js (krzywa na kanał z pięciu punktów 0, ¼, ½, ¾, 1 i macierz nasycenia), więc
# stare projekty wyglądają jak dotąd. Style za browser-use/video-use (grade.py: neutral_punch, warm_cinematic)
# i filtrami CapCut; krzywa S (`krzywa`) i uniesiona czerń (`lift`) siedzą w stylu.
KOLOR_STYLE = {
    "naturalny": {"contrast": 8, "saturation": 6, "krzywa": 0.5},
    "cieply": {"contrast": 10, "saturation": -6, "temperature": 30, "krzywa": 0.6},
    "chlodny": {"contrast": 6, "saturation": -4, "temperature": -28},
    "kinowy": {"contrast": 14, "saturation": -16, "temperature": 10, "krzywa": 1.0},
    "zywy": {"contrast": 10, "saturation": 30},
    "czb": {"contrast": 18, "saturation": -100, "krzywa": 0.6},
    "wyblakly": {"contrast": -18, "saturation": -24, "lift": 0.07},
}                        # te same klucze i liczby co ED_KOLOR_STYLE w 49-kolor.js
KOLOR_SUWAKI = ("brightness", "contrast", "saturation", "temperature")
KOLOR_X = (0.0, 0.25, 0.5, 0.75, 1.0)
KOLOR_S = (0.0, -0.04, 0.0, 0.04, 0.0)      # krzywa S: cienie w dół, światła w górę
KOLOR_WEJSCIA = ("rec709", "hlg", "pq", "log")   # brak klucza = rozpoznanie z probe (HDR → sdr_filter); log = Apple Log
KOLOR_LICZBY = {                     # klucz: (najmniej, najwięcej, neutralnie)
    "ekspozycja": (-3.0, 3.0, 0.0),  # EV w świetle liniowym
    "odcien": (-100.0, 100.0, 0.0),  # + magenta, − zieleń
    "pivot": (0.2, 0.8, 0.5),        # punkt obrotu kontrastu suwaka; 0,5 ≈ szarość 18% po gammie 2,4 (0,49)
    "gestosc": (-100.0, 100.0, 0.0),  # zysk nasycenia w HSV przy stałej jasności V: +10 = 1,10 (kolor gęstszy, nie jaśniejszy)
    "vibrance": (-100.0, 100.0, 0.0),  # nasycenie barw słabo nasyconych, skóra dostaje połowę
    "skora": (0.0, 1.0, 0.6),        # ochrona odcienia skóry przed kołami, krzywymi, odcieniami i lookiem (część, nie całość)
}
KOLOR_TROJKI = {"balans": (0.5, 2.0, 1.0),   # zysk R, G, B w świetle liniowym (balans bieli: wzmocnienie, nie przesunięcie)
                "cienie": (-0.2, 0.2, 0.0),  # ASC CDL offset
                "srodek": (0.5, 2.0, 1.0),   # ASC CDL power
                "swiatla": (0.5, 2.0, 1.0)}  # ASC CDL slope
KOLOR_KRZYWE = ("master", "r", "g", "b")    # punkty [x, y] 0…1, krzywa monotoniczna przez punkty
KOLOR_KRZYWA_MAX = 16
KOLOR_ODCIENIE = {"czerwien": 0, "pomarancz": 30, "zolc": 60, "zielen": 120, "turkus": 180, "niebieski": 225,
                  "fiolet": 270, "magenta": 315}            # środek pasma odcienia HSV (°), wartość −100…100 = nasycenie
KOLOR_ODCIEN_SZER = 45.0                    # połowa szerokości pasma (°), spadek kosinusem: bez wąskiego kluczowania
KOLOR_WYKONCZENIE = {"poswiata": (0.0, 1.0), "deband": (0.0, 1.0), "winieta": (0.0, 1.0), "ostrosc": (-1.0, 1.0),
                     "ziarno": (0.0, 1.0)}
KOLOR_LOOK_SILA = 0.35                      # siła looku, gdy grade jej nie podaje (zawodowo 0,15…0,5, nigdy 1)
KOLOR_LUT_N = 33                            # punktów tablicy na oś (33³ = 35 937)
SKORA_ODCIEN = (18.0, 35.0)                 # pasmo skóry w HSV: środek i połowa szerokości (°), od różowej do oliwkowej
SKORA_CHROMA = 0.12                         # ochrona skóry: chroma (Cb, Cr) po krokach twórczych najwyżej +12% wejścia
SKORA_JASNOSC = 0.02                        # ochrona skóry: jasność po krokach twórczych najwyżej 0,02 niżej
KOLOR_WERSJA = 3                            # zmiana przepisu = nowe pliki .cube w pamięci podręcznej
MAX_AUDIO = 64           # muzyka, lektor, efekty i kawałki dźwięku przypiętego do obrazu (na osi w pasach jeden pod drugim)
ZANIK_MAX = 10.0         # najdłuższe narastanie albo wyciszanie (s), najwyżej połowa elementu (ZANIK_MAX w 43-dzwiek.js)
MAX_WORDS = 40           # słów w jednym napisie karaoke (linia napisu ma ich 2–8)
MAX_DURATION = 3 * 3600.0
MIN_CLIP = 0.04          # jedna klatka przy 25 fps
CICHE_CIECIE = 0.025     # mikro-wyciszenie (s) dźwięku na twardym cięciu: cięcie w środku fali daje słyszalny klik
FPS_ALLOWED = (24, 25, 30, 50, 60)
# limiter miksu w eksporcie: szczyt −2 dBFS bez podnoszenia całości (level=false), liczony na 4× próbkowaniu (szczyty
# między próbkami), więc po AAC szczyt prawdziwy zostaje pod −1 dBTP, jak chcą platformy i qa_wideo.py (ten sam limit co
# montaz.py glosnosc); bez nadpróbkowania transjenty (foley, szarpane struny) wychodziły po AAC na −0,9 dBTP
LIMIT_EKSPORTU = 0.79
LIMITER_EKSPORTU = f"aresample=192000,alimiter=limit={LIMIT_EKSPORTU}:level=false,aresample=48000"
# Ściszanie muzyki pod mową (ducking; wzór: Scarlet /music-under-speech i plan wideo „muzyka 12 do 15 dB pod mową”).
# Muzyka idzie dwiema drogami: kopia ściszona na stałe o `db` i kopia przez dwa kompresory sterowane mową (sidechain),
# które pod głosem ściszają ją o ponad 30 dB. Suma to muzyka bez zmian w pauzach i równe −db pod głosem, bez względu
# na to, jak głośno ktoś mówi. Klucz to mowa 0,3 s wcześniej (muzyka schodzi przed pierwszym słowem), poniżej −44 dBFS
# nic nie ścisza (szum tła), narastanie kompresora 0,4 s, powrót 1,5 s: przerwa między zdaniami jej nie podnosi,
# w dłuższej pauzie muzyka wraca płynnie przez ok. sekundę (pomiar w tests/test_edytor_dzwiek.py). Podgląd w edytorze
# liczy ten sam kompresor z poziomu klucza co KLUCZ_KROK s (klucz_cmd, SCISZANIE w hq/web/src/43-dzwiek.js).
SCISZANIE_DB = 14.0                  # domyślnie (dB pod mową)
SCISZANIE_ZAKRES = (6.0, 24.0)
SCISZANIE_WYPRZEDZENIE = 0.3         # s: klucz wcześniej niż mowa
SCISZANIE_KLUCZ = "highpass=f=120,lowpass=f=5000"
SCISZANIE_KOMPRESOR = "sidechaincompress=threshold=0.006:ratio=20:attack=400:release=1500:knee=2"
ROLE_AUDIO = ("muzyka", "mowa", "efekt")   # muzyka jest ściszana, mowa steruje ściszaniem, efekt gra bez zmian
MUZYKA_MIN = 10.0                    # s: dłuższy element bez roli i bez podpowiedzi w nazwie to muzyka
KLUCZ_KROK = 0.05                    # s: odcinek poziomu klucza dla podglądu ściszania
KLUCZ_CISZA = -100                   # dB poziomu klucza w ciszy (astats daje -inf)
ROLA_VAD_S = 60.0                    # s: tyle elementu od jego początku bada Silero VAD (jarvo-stt --mowa)
ROLA_VAD_MOWA = 0.5                  # część badanego kawałka z mową, od której długi plik bez podpowiedzi to mowa


class ProjectError(ValueError):
    """Projekt, którego nie da się bezpiecznie złożyć (komunikat trafia do użytkownika)."""


def media_kind(p: Path | str) -> str | None:
    ext = Path(p).suffix.lower()
    if ext in VIDEO_EXT:
        return "video"
    if ext in IMAGE_EXT:
        return "image"
    if ext in AUDIO_EXT:
        return "audio"
    return None


def project_path(video: Path) -> Path:
    return video.with_name(f"{video.stem}.edycja.json")


# ------------------------------------------------------------------ recenzja zmian agenta
# Każda zmiana Wideografa (projekt.py, typografia.py) to osobna pozycja w `<film>.zmiany.json`: operacja, powód, zakres
# osi oraz fragment projektu przed i po (tylko elementy, które się zmieniły). Edytor HQ pokazuje Przed/Po, a Odrzuć
# cofa tylko tę zmianę; odrzucenia i poprawki właściciela trafiają do `recenzja-reguly.md` w katalogu filmu i jako
# orzeczenie Wideografa do skarbca (wszystkie filmy), ta sama reguła drugi raz jako licznik „(×N)”.
# Wzór: pasek recenzji Scarlet (MIT): Keep / Revise / Reject. Bliźniak zmianaStan w hq/web/src/46-recenzja.js.
RECENZJA_LISTY = ("clips", "texts", "audio")        # listy elementów z id: fragment ma tylko zmienione elementy
RECENZJA_SLOWNIKI = ("typo",)                       # porównywane kluczami: „typo.bloki” po id, „typo.motyw” wartością
RECENZJA_POMIN = frozenset({"rev", "zmienil", "notes", "version"})   # uwagi z osi zamyka agent, to nie zmiana montażu
RECENZJA_DECYZJE = {"zostaw": "zostawiona", "popraw": "poprawka", "odrzuc": "odrzucona"}
RECENZJA_REGULY = "recenzja-reguly.md"
RECENZJA_ZRODLO = "edytor HQ"                       # źródło orzeczeń z recenzji (projekt.py pokaz je po nim znajduje)
POWTORZENIA = re.compile(r"^(.*?)(?: \(×(\d+)\))?$")
MAX_ZMIAN = 200
# pola zmiany na liście w edytorze HQ (kropki na osi, kolejka, karta); fragmenty przed i po jednej zmiany front pobiera
# osobno (GET /edit/zmiana), bo przebudowa napisów długiego filmu to megabajty w każdej zmianie
RECENZJA_LISTA = ("id", "op", "powod", "kto", "kiedy", "status", "od", "do", "notatka")


def zmiany_path(video: Path) -> Path:
    return video.with_name(f"{video.stem}.zmiany.json")


def zapisz_atomowo(cel: Path, tekst: str) -> None:
    """Zapis przez plik tymczasowy obok celu z nazwą unikalną dla procesu i wywołania: edytor HQ i Wideograf piszący
    naraz nie dzielą jednego pliku .part (przeplecione bajty, zniknięty plik przy replace), a czytający widzi stary
    albo nowy plik w całości."""
    tmp = cel.with_name(f".{cel.name}.{os.getpid()}.{uuid.uuid4().hex[:8]}.part")
    try:
        tmp.write_text(tekst, encoding="utf-8", newline="\n")
        tmp.replace(cel)
    finally:
        tmp.unlink(missing_ok=True)


@contextlib.contextmanager
def zamek_zmian(video: Path):
    """Wyłączna blokada recenzji filmu między procesami (edytor HQ i Wideograf, jak przenosne.zamek, którego skrypty
    Wideografa nie mają): odczyt, zmiana i zapis `.zmiany.json`, a przy Odrzuć także projektu, idą w całości, więc
    żadna strona nie gubi zapisu drugiej."""
    with open(video.with_name(f".{video.stem}.zmiany.lock"), "a+b") as f:
        if os.name != "nt":
            import fcntl
            fcntl.flock(f, fcntl.LOCK_EX)            # zamknięcie pliku zdejmuje blokadę
            yield
            return
        import msvcrt
        while True:                                  # msvcrt nie czeka bez limitu: ponawiamy co 50 ms
            f.seek(0)
            try:
                msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
                break
            except OSError:
                time.sleep(0.05)
        try:
            yield
        finally:
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1)


def _lista_id(v: Any) -> bool:
    ids = [x.get("id") for x in v if isinstance(x, dict)] if isinstance(v, list) else None
    return ids is not None and len(ids) == len(v) and all(isinstance(i, str) and i for i in ids) and len(set(ids)) == len(ids)


def _fragment(k: str, d0: dict, d1: dict, s: str, lista: bool, przed: dict, po: dict) -> None:
    """Fragment klucza `s` słowników d0 → d1 pod nazwą `k`: lista z id po elementach (gdy `lista`), reszta wartością."""
    a, b = d0.get(s), d1.get(s)
    if a == b and (s in d0) == (s in d1):
        return
    if lista and _lista_id(a or []) and _lista_id(b or []):
        ma, mb = {x["id"]: x for x in a or []}, {x["id"]: x for x in b or []}
        ids = [i for i in dict.fromkeys([*ma, *mb]) if ma.get(i) != mb.get(i)]
        przed[k] = {"el": {i: ma.get(i) for i in ids}, "ids": list(ma)}
        po[k] = {"el": {i: mb.get(i) for i in ids}, "ids": list(mb)}
        if [i for i in ma if i in mb] != [i for i in mb if i in ma]:     # zmiana przestawiła elementy
            przed[k]["przestaw"] = po[k]["przestaw"] = True
        elif not ids:
            del przed[k], po[k]
    else:
        przed[k] = {"v": a} if s in d0 else {"brak": True}
        po[k] = {"v": b} if s in d1 else {"brak": True}


def zmiana_fragmenty(p0: dict, p1: dict) -> tuple[dict, dict]:
    """(przed, po): klucz projektu → {"el": {id: element|None}, "ids": kolejność} dla list z id, {"v": wartość} albo
    {"brak": True} dla reszty; słowniki z RECENZJA_SLOWNIKI kluczami „typo.<klucz>” (bloki po id). Puste słowniki =
    projekt bez zmian montażu."""
    przed: dict = {}
    po: dict = {}
    for k in sorted((set(p0) | set(p1)) - RECENZJA_POMIN):
        a, b = p0.get(k), p1.get(k)
        if k in RECENZJA_SLOWNIKI and isinstance(a, dict) and isinstance(b, dict):
            for s in sorted(set(a) | set(b)):
                _fragment(f"{k}.{s}", a, b, s, True, przed, po)
        else:
            _fragment(k, p0, p1, k, k in RECENZJA_LISTY, przed, po)
    return przed, po


_BRAK = object()      # klucza nie ma (w _scal i _zastosuj_klucz)


def _scal(cur: Any, cel: Any, wzor: Any) -> Any:
    """Bieżąca wartość `cur` po zmianie wzor → cel, bez ruszania późniejszych poprawek: słownik pole po polu (pole,
    które zmiana zmieniła, a od tamtej pory nikt go nie zmienił, bierze `cel`; reszta zostaje z `cur`), inna wartość
    w całości, gdy bieżąca jest jeszcze równa `wzor`. _BRAK = klucza nie ma. Bliźniak zmScal w 46-recenzja.js."""
    if isinstance(cur, dict) and isinstance(cel, dict) and isinstance(wzor, dict):
        out = dict(cur)
        for p in {*cel, *wzor}:
            a, b = cel.get(p, _BRAK), wzor.get(p, _BRAK)
            if a == b or cur.get(p, _BRAK) != b:
                continue
            if a is _BRAK:
                out.pop(p, None)
            else:
                out[p] = copy.deepcopy(a)
        return out
    return cel if cur == wzor else cur


def _zastosuj_klucz(d: dict, k: str, f: dict, w: dict | None = None) -> None:
    if "el" not in f:
        cel = _BRAK if f.get("brak") else f.get("v")
        if w is not None and "el" not in w:          # wzór (drugi stan zmiany): późniejsza zmiana klucza zostaje
            cel = _scal(d.get(k, _BRAK), cel, _BRAK if w.get("brak") else w.get("v"))
        if cel is _BRAK:
            d.pop(k, None)
        else:
            d[k] = copy.deepcopy(cel)
        return
    el, ids = f["el"], f.get("ids") or []
    wel = w.get("el") if w is not None and isinstance(w.get("el"), dict) else {}
    pos = {i: n for n, i in enumerate(ids)}

    def nowy(x: dict) -> dict:
        i = x["id"]
        return _scal(x, el[i], wel[i]) if wel.get(i) is not None else copy.deepcopy(el[i])
    cur = [nowy(x) if isinstance(x, dict) and el.get(x.get("id")) is not None else x
           for x in d.get(k) or [] if not (isinstance(x, dict) and x.get("id") in el and el[x["id"]] is None)]
    jest = {x.get("id") for x in cur if isinstance(x, dict)}
    braki = [(n, i) for n, i in enumerate(ids) if el.get(i) is not None and i not in jest]
    if braki:     # brakujący wraca za ostatni element, który we fragmencie stał przed nim (istniejący albo już wstawiony)
        ost = [-1] * len(ids)                         # ost[n] = ostatni indeks w cur elementu z pozycją n we fragmencie
        for m, x in enumerate(cur):
            n = pos.get(x.get("id") if isinstance(x, dict) else None)
            if n is not None:
                ost[n] = m
        przerwy: dict[int, list] = {}                 # przerwa g = miejsce przed cur[g]; liniowo, bez wstawiania w środek
        g, za, v = 0, -1, 0
        for n, i in braki:
            while v < n:
                za, v = max(za, ost[v]), v + 1
            g = max(g, za + 1)
            przerwy.setdefault(g, []).append(copy.deepcopy(el[i]))
        cur = [y for m, x in enumerate(cur) for y in (*przerwy.get(m, ()), x)] + przerwy.get(len(cur), [])
    if f.get("przestaw"):     # zmiana przestawiła elementy: znane fragmentowi wracają do jego kolejności, obce zostają
        miejsca = [m for m, x in enumerate(cur) if isinstance(x, dict) and x.get("id") in pos]
        znane = sorted((cur[m] for m in miejsca), key=lambda x: pos[x["id"]])
        for m, x in zip(miejsca, znane):
            cur[m] = x
    d[k] = cur


def zmiana_zastosuj(proj: dict, frag: dict, wzor: dict | None = None) -> dict:
    """Projekt z nałożonym fragmentem (przed albo po jednej zmiany): zmieniony element podmieniony w miejscu, usunięty
    znika, brakujący wraca za swoim poprzednikiem; elementy spoza fragmentu zostają na miejscu. Z `wzor` (drugi
    fragment tej zmiany: po przy cofaniu) element i wartość zmieniają tylko pola, które zmieniła ta zmiana i których
    nikt od tamtej pory nie zmienił (_scal), więc późniejsze poprawki tego samego klipu, napisu czy bloku zostają."""
    out = dict(proj)
    for k, f in frag.items():
        w = (wzor or {}).get(k)
        if "." in k:                                  # „typo.bloki”: klucz w słowniku typografii
            top, sub = k.split(".", 1)
            out[top] = dict(out[top]) if isinstance(out.get(top), dict) else {}
            _zastosuj_klucz(out[top], sub, f, w)
        else:
            _zastosuj_klucz(out, k, f, w)
    return out


def _zakres_el(k: str, x: dict, lay: dict) -> tuple[float, float] | None:
    if k == "clips":
        return lay.get(x.get("id"))
    try:
        s = float(x.get("start") or 0)
        e = float(x["end"]) if "end" in x else s + max(0.0, float(x.get("out") or 0) - float(x.get("in") or 0))
    except (TypeError, ValueError, KeyError):
        return None
    return (s, max(s, e))


def zmiana_zakres(p0: dict, p1: dict, przed: dict, po: dict) -> tuple[float, float]:
    """Zakres osi (s), którego dotyczy zmiana: zmienione elementy przed i po; zmiana całości (typografia, kadr) = cały film."""
    def lay(p):
        return {c.get("id"): (s, e) for c, s, e in layout_clips([c for c in p.get("clips") or [] if isinstance(c, dict)])}
    l0, l1 = lay(p0), lay(p1)
    span: list[float] = []
    for k in przed:
        if "el" not in przed[k]:
            dl = max([e for _s, e in l1.values()] or [0.0])
            return (0.0, round(dl, 3))
        for frag, ly in ((przed[k], l0), (po[k], l1)):
            for x in frag["el"].values():
                z = isinstance(x, dict) and _zakres_el(k, x, ly)
                if z:
                    span += z
    return (round(min(span), 3), round(max(span), 3)) if span else (0.0, 0.0)


def zmiany_wczytaj(video: Path) -> list[dict]:
    try:
        d = json.loads(zmiany_path(video).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    return [z for z in (d.get("zmiany") if isinstance(d, dict) else None) or [] if isinstance(z, dict) and z.get("id")]


def zmiana_na_liste(z: dict) -> dict:
    """Zmiana bez fragmentów przed i po (RECENZJA_LISTA): lista zmian w /edit/info i w odpowiedzi na decyzję."""
    return {k: z[k] for k in RECENZJA_LISTA if k in z}


def zmiana_stany(video: Path, zid: str) -> dict | None:
    """Fragmenty przed i po jednej zmiany {id, przed, po} (podgląd Przed/Po w edytorze HQ); None, gdy jej nie ma."""
    z = next((x for x in zmiany_wczytaj(video) if x.get("id") == zid), None)
    return None if z is None else {"id": zid, "przed": z.get("przed") or {}, "po": z.get("po") or {}}


def _zmiany_zapisz(video: Path, zmiany: list[dict]) -> None:
    zapisz_atomowo(zmiany_path(video), json.dumps({"wersja": 1, "zmiany": zmiany[-MAX_ZMIAN:]}, ensure_ascii=False, indent=1))


def zmiana_dodaj(video: Path, p0: dict, p1: dict, op: str, powod: str, kto: str = "jarvo-wideo",
                 polecenie: str = "") -> dict | None:
    """Zapisuje zmianę p0 → p1 do recenzji (status „czeka”); None, gdy montaż się nie zmienił."""
    przed, po = zmiana_fragmenty(p0, p1)
    if not przed:
        return None
    od, do = zmiana_zakres(p0, p1, przed, po)
    z = {"id": f"z{uuid.uuid4().hex[:10]}", "op": op, "powod": " ".join(str(powod or "").split())[:400] or op,
         "od": od, "do": do, "przed": przed, "po": po, "status": "czeka", "kto": kto, "kiedy": time.time()}
    if polecenie:
        z["polecenie"] = polecenie[:400]
    with zamek_zmian(video):
        _zmiany_zapisz(video, [*zmiany_wczytaj(video), z])
    return z


def recenzja_regula(z: dict, decyzja: str, notatka: str) -> str:
    """Treść reguły dla Wideografa z decyzji właściciela (odrzucenie albo poprawka), bez daty: ta sama w pliku filmu
    i w orzeczeniu skarbca (jedno zdanie do 400 znaków)."""
    def utnij(t: str, n: int) -> str:
        return t if len(t) <= n else t[:n - 1] + "…"
    powod, nota = utnij(str(z.get("powod") or ""), 160), utnij(notatka, 200)
    if decyzja == "odrzuc":
        return f"Odrzucone w edytorze HQ: {z.get('op')} „{powod}”" + (f": {nota}" if nota else "")
    return f"Do poprawy w edytorze HQ: {z.get('op')} „{powod}”: {nota}"


def _rdzen_reguly(t: str) -> str:
    return " ".join(re.findall(r"\w+", t.casefold()))


def regula_filmu(video: Path, tresc: str) -> int:
    """Reguła w `recenzja-reguly.md` obok filmu; ta sama treść drugi raz = licznik „(×N)” w jej wierszu. Zwraca N."""
    reg = video.with_name(RECENZJA_REGULY)
    linie = reg.read_text(encoding="utf-8").splitlines() if reg.is_file() else [
        "# Reguły z recenzji właściciela", "", "Odrzucone i poprawione zmiany Wideografa w edytorze HQ. Nie powtarzaj ich.", ""]
    ile = 1
    for i, linia in enumerate(linie):
        m = re.match(r"^- \[(\d{4}-\d{2}-\d{2})\] (.+)$", linia)
        czesci = m and POWTORZENIA.match(m.group(2))
        if czesci and _rdzen_reguly(czesci.group(1)) == _rdzen_reguly(tresc):
            ile = int(czesci.group(2) or 1) + 1
            linie[i] = f"- [{m.group(1)}] {czesci.group(1)} (×{ile})"
            break
    else:
        linie.append(f"- [{time.strftime('%Y-%m-%d')}] {tresc}")
    zapisz_atomowo(reg, "\n".join(linie) + "\n")
    return ile


def recenzja_decyzja(video: Path, zid: str, decyzja: str, notatka: str = "", regula=None) -> dict:
    """Decyzja właściciela o zmianie: zostaw, popraw (notatka obowiązkowa) albo odrzuć (cofa tylko tę zmianę
    w projekcie). Odrzucenie i poprawka dopisują regułę do recenzja-reguly.md i przez `regula(tresc, zrodlo) ->
    (linia, N) | None` do miejsca czytanego we wszystkich filmach (HQ: orzeczenie Wideografa w skarbcu); jego błąd nie
    cofa decyzji. Zwraca {zmiana, zmiany, regula?: {tresc, film: N, skarbiec?: N, blad?}}."""
    if decyzja not in RECENZJA_DECYZJE:
        raise ProjectError(f"Nieznana decyzja: {decyzja}")
    notatka = " ".join(str(notatka or "").split())[:600]
    if decyzja == "popraw" and len(notatka) < 3:
        raise ProjectError("Popraw: napisz, co agent ma zmienić.")
    with zamek_zmian(video):                          # Wideograf dopisuje zmiany w tym samym czasie
        zmiany = zmiany_wczytaj(video)
        z = next((x for x in zmiany if x.get("id") == zid), None)
        if z is None:
            raise ProjectError(f"Nie ma zmiany {zid}")
        if z.get("status") == "odrzucona":
            raise ProjectError("Ta zmiana jest już odrzucona.")
        if decyzja == "odrzuc":
            pp = project_path(video)
            proj = zmiana_zastosuj(json.loads(pp.read_text(encoding="utf-8")), z.get("przed") or {}, z.get("po") or {})
            proj["rev"] = int(proj.get("rev") or 0) + 1
            proj["zmienil"] = {"kto": "hq-recenzja", "kiedy": time.time()}
            zapisz_atomowo(pp, json.dumps(proj, ensure_ascii=False, indent=1))
        z.update(status=RECENZJA_DECYZJE[decyzja], decyzja_kiedy=time.time())
        if notatka:
            z["notatka"] = notatka
        _zmiany_zapisz(video, zmiany)
        wynik: dict = {"zmiana": z, "zmiany": zmiany}
        if decyzja != "zostaw":
            tresc = recenzja_regula(z, decyzja, notatka)
            wynik["regula"] = {"tresc": tresc, "film": regula_filmu(video, tresc)}
    if decyzja != "zostaw":
        try:
            r = regula(tresc, f"{RECENZJA_ZRODLO}, film {video.name}") if regula else None
        except (OSError, ValueError) as e:            # skarbiec zajęty albo odmówił: reguła zostaje przy filmie
            wynik["regula"]["blad"] = str(e)
        else:
            if r:
                wynik["regula"]["skarbiec"] = r[1]
    return wynik


# pliki robocze kontroli i stopklatek (arkusze, klatki, zrzuty telefonu, wzory stylów): nie są materiałem filmu, więc
# lista „Z katalogu filmu” ich nie pokazuje (kontrola-wideo i tak trzyma je w podkatalogu roboczym)
ROBOCZE = re.compile(r"^(qa|arkusz|klatk[ai]|kandydaci|porownanie|galeria|wzor)\b|[-_](qa|arkusz|telefon|pasek)\b", re.I)


def plik_roboczy(p: Path | str) -> bool:
    return bool(ROBOCZE.search(Path(p).stem))


def zakres_strony(proj: dict, c: dict) -> tuple[float, float] | None:
    """Odcinek osi strony animacji [od, do] (s), z którego powstał obraz klipu filmu z kodu: chwila strony, od której
    liczy się plik źródła (`zKodu.ujecia`: obraz z `projekt.py z-kodu --strona` od 0, plik z `popraw-ujecie` od początku
    swojego renderu) plus zakres klipu w pliku. None = projekt nie zna strony albo klip ma inne źródło."""
    zk = proj.get("zKodu") or {}
    uj = zk.get("ujecia") or {}
    if not (zk.get("strona") or {}).get("plik") or c.get("kind") != "video" or str(c.get("src")) not in uj:
        return None
    try:
        od = float(uj[str(c["src"])]) + float(c["in"])
        return round(od, 3), round(od + float(c["out"]) - float(c["in"]), 3)
    except (KeyError, TypeError, ValueError):
        return None


def _num(v: Any, lo: float, hi: float, default: float) -> float:
    try:
        x = float(v)
    except (TypeError, ValueError):
        return default
    if not math.isfinite(x):
        return default
    return min(hi, max(lo, x))


def _even(n: float) -> int:
    n = int(round(n))
    return max(2, n - (n % 2))       # libx264 + yuv420p wymaga parzystych wymiarów


MAX_KROTSZY = 1080   # krótszy bok kadru: platformy pokazują najwyżej 1080p, a 4K z warstwami typografii i maską zużywa dużo pamięci


def kadr_eksportu(w: int, h: int) -> tuple[int, int]:
    """Kadr o proporcjach źródła z krótszym bokiem najwyżej 1080 px (np. 2160×3840 z iPhone'a → 1080×1920).
    Ta sama reguła co edKadr w hq/web/src/45-edytor.js; napisy i typografia skalują się z krótszym bokiem."""
    k = min(1.0, MAX_KROTSZY / max(1, min(w, h)))
    return _even(math.floor(w * k + 0.5)), _even(math.floor(h * k + 0.5))


def zanik(x: dict, d: float) -> tuple[float, float]:
    """Narastanie i wyciszanie elementu o długości d (s na osi): 0–10 s, najwyżej połowa elementu."""
    lim = max(0.0, min(ZANIK_MAX, d / 2))
    return min(_num(x.get("fadeIn"), 0, ZANIK_MAX, 0), lim), min(_num(x.get("fadeOut"), 0, ZANIK_MAX, 0), lim)


def ciche_ciecie(d: float) -> float:
    """Mikro-wyciszenie elementu długości d: 25 ms, a w bardzo krótkim elemencie najwyżej jego ćwierć."""
    return min(CICHE_CIECIE, max(0.0, d) / 4)


def ciagly(a: dict | None, b: dict | None) -> bool:
    """Klip b gra dalej dźwięk klipu a bez przerwy (klip tylko podzielony, np. pod przybliżenie): to samo źródło,
    ten sam czas źródła, tempo i głośność. Na takim podziale fala nie skacze, więc nie dostaje mikro-wyciszenia."""
    return bool(a and b and a.get("kind") == b.get("kind") == "video" and str(a.get("src")) == str(b.get("src"))
                and abs(float(b.get("in", 0)) - float(a.get("out", 0))) < 1e-3 and a.get("speed") == b.get("speed")
                and not a.get("muted") and not b.get("muted") and a.get("volume") == b.get("volume")
                and a.get("voice") == b.get("voice"))


def ciagle_audio(a: dict, b: dict) -> bool:
    """Audio b to dalszy ciąg audio a na osi (podzielony podkład albo lektor): bez dziury z mikro-wyciszenia."""
    return (str(a.get("src")) == str(b.get("src")) and abs(float(b.get("in", 0)) - float(a.get("out", 0))) < 1e-3
            and abs(float(b.get("start", 0)) - float(a.get("start", 0)) - (float(a.get("out", 0)) - float(a.get("in", 0)))) < 1e-3
            and a.get("volume") == b.get("volume") and a.get("voice") == b.get("voice"))


def afade(fi: float, fo: float, st: float, d: float) -> str:
    """Zanik liniowy (curve=tri, jak zanikGain w podglądzie) dźwięku, który zaczyna się w st i trwa d; "" bez zaniku.
    afade daje ciszę przed narastaniem i po wyciszeniu (także w zapasie przejścia), tak samo jak podgląd."""
    out = []
    if fi > 0:
        out.append(f"afade=t=in:st={_f(st)}:d={_f(fi)}:curve=tri")
    if fo > 0:
        out.append(f"afade=t=out:st={_f(st + d - fo)}:d={_f(fo)}:curve=tri")
    return ",".join(out)


def sciszanie_norm(raw: Any) -> dict | None:
    """Ustawienie projektu `sciszanie` ({"wlacz": bool, "db": 6–24}): brak = włączone z 14 dB, None = wyłączone."""
    raw = raw if isinstance(raw, dict) else {}
    if raw.get("wlacz") is False:
        return None
    return {"db": round(_num(raw.get("db"), *SCISZANIE_ZAKRES, SCISZANIE_DB), 1)}


_ROLA_EFEKT = re.compile(r"efekt|sfx|whoosh", re.I)
_ROLA_MOWA = re.compile(r"(^|[^a-ząćęłńóśźż])(lektor|nagranie|glos|głos|voice|mowa)|-dzwiek$", re.I)
_ROLA_MUZYKA = re.compile(r"muzyk|music|podklad|podkład|soundtrack", re.I)


def _rola_z_nazwy(m: dict, path: Path) -> str | None:
    """Rola z etykiety i nazwy pliku (lektor/, nagranie, głos, dźwięk wyodrębniony z filmu = mowa; muzyka, podkład =
    muzyka; efekt = efekt) albo None, gdy nazwa nic nie mówi."""
    nazwa = f"{m.get('label') or ''} {path.stem}".strip()
    if _ROLA_EFEKT.search(nazwa):
        return "efekt"
    if path.parent.name == LEKTOR_DIR or _ROLA_MOWA.search(nazwa):
        return "mowa"
    if _ROLA_MUZYKA.search(nazwa):
        return "muzyka"
    return None


def rola_audio(m: dict, path: Path, d: float) -> str:
    """Rola elementu audio w miksie (ROLE_AUDIO), jak rolaAudio w hq/web/src/43-dzwiek.js. Pole `rola` wygrywa (także
    rola wykryta przez VAD przy dodaniu); bez niego decyduje czysty głos, nazwa (_rola_z_nazwy), dźwięk filmu (mowa)
    i długość: od 10 s muzyka, krótszy efekt."""
    if m.get("rola") in ROLE_AUDIO:
        return m["rola"]
    if m.get("voice"):
        return "mowa"
    r = _rola_z_nazwy(m, path)
    if r:
        return r
    if media_kind(path) == "video":
        return "mowa"
    return "muzyka" if d >= MUZYKA_MIN else "efekt"


def rola_niepewna(m: dict, path: Path, d: float) -> bool:
    """Rola wyszłaby tylko z długości (długi plik audio bez podpowiedzi w nazwie, np. „wywiad.m4a”): o mowie albo
    muzyce rozstrzyga Silero VAD (vad_cmd), a wynik trafia do pola `rola` (rolaNiepewna w 43-dzwiek.js)."""
    return (m.get("rola") not in ROLE_AUDIO and not m.get("voice") and _rola_z_nazwy(m, path) is None
            and media_kind(path) != "video" and d >= MUZYKA_MIN)


def vad_cmd(src: Path, od: float, stt: str) -> list[str]:
    """jarvo-stt w trybie samego VAD (Silero, bez rozpoznawania słów): ROLA_VAD_S s od chwili `od` źródła → JSON
    w ostatniej linii stdout (nic nie zapisuje poza modelem przy pierwszym użyciu)."""
    return [stt, str(src), "--mowa", "-", "--od", f"{od:g}", "--do", f"{od + ROLA_VAD_S:g}"]


def rola_z_vad(wynik: dict) -> str:
    """Wynik `jarvo-stt --mowa` → rola: mowa przy co najmniej ROLA_VAD_MOWA kawałka z mową, inaczej muzyka."""
    return "mowa" if float(wynik.get("czesc") or 0) >= ROLA_VAD_MOWA else "muzyka"


def klucz_cmd(src: Path, ffmpeg: str = "ffmpeg") -> list[str]:
    """Poziom RMS (dB) dźwięku `src` w paśmie klucza ściszania (SCISZANIE_KLUCZ), odcinki KLUCZ_KROK s od początku
    pliku: z niego podgląd w edytorze liczy ściszanie muzyki tak jak eksport (sciszanieKrzywa). Kanały jak w kluczu
    eksportu: najpierw stereo (mono ciszej o 3 dB na kanał, jak aformat w build_command), potem ich średnia."""
    n = round(16000 * KLUCZ_KROK)
    return [ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-i", str(src), "-vn", "-map", "0:a:0",
            "-af", f"aformat=channel_layouts=stereo,aresample=16000,{SCISZANIE_KLUCZ},pan=mono|c0=0.5*c0+0.5*c1,"
                   f"asetnsamples=n={n}:p=0,"
                   "astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,"
                   "ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-",
            "-f", "null", "-"]


def klucz_z_wyjscia(tekst: str) -> list[int]:
    """Wyjście klucz_cmd → poziom każdego odcinka w całych dB (cisza = KLUCZ_CISZA)."""
    return [KLUCZ_CISZA if "inf" in v or "nan" in v else max(KLUCZ_CISZA, round(float(v)))
            for v in re.findall(r"RMS_level=(\S+)", tekst)]


def sciszanie_graf(p: dict, mowa_klipow: bool) -> tuple[dict[int, str], list[str]] | None:
    """Plan ściszania muzyki pod mową dla miksu eksportu: (rola elementu audio po numerze, etykiety mowy do klucza)
    albo None, gdy wyłączone, bez muzyki albo bez mowy (dźwięk klipów `mowa_klipow` albo element z rolą mowa)."""
    if not p.get("sciszanie"):
        return None
    role = {k: m.get("rola", "efekt") for k, m in enumerate(p["audio"])}
    mowa = (["ac"] if mowa_klipow else []) + [f"m{k}" for k, r in role.items() if r == "mowa"]
    if "muzyka" not in role.values() or not mowa:
        return None
    return role, mowa


def normalize(project: dict, resolve) -> dict:
    """Sprawdza i porządkuje projekt. `resolve(src) -> Path | None` pilnuje katalogów floty."""
    if not isinstance(project, dict):
        raise ProjectError("Projekt musi być obiektem JSON.")
    cv = project.get("canvas") or {}
    fps = int(_num(cv.get("fps"), 1, 60, 30))
    cw, ch = kadr_eksportu(_even(_num(cv.get("w"), 16, 3840, 1920)), _even(_num(cv.get("h"), 16, 3840, 1080)))
    canvas = {"w": cw, "h": ch, "fps": min(FPS_ALLOWED, key=lambda f: abs(f - fps))}

    clips = []
    for c in (project.get("clips") or [])[:MAX_CLIPS + 1]:
        if len(clips) >= MAX_CLIPS:
            raise ProjectError(f"Najwyżej {MAX_CLIPS} klipów.")
        path = resolve(str((c or {}).get("src") or ""))
        kind = media_kind(path) if path else None
        if kind not in ("video", "image"):
            raise ProjectError(f"Klip spoza katalogów floty albo nie wideo/obraz: {(c or {}).get('src')}")
        a = _num(c.get("in"), 0, MAX_DURATION, 0)
        b = _num(c.get("out"), 0, MAX_DURATION, a + 3)
        if b - a < MIN_CLIP:
            raise ProjectError(f"Klip krótszy niż klatka: {path.name}")
        clips.append({"src": path, "kind": kind, "in": a, "out": b,
                      "speed": 1.0 if kind == "image" else _num(c.get("speed"), 0.25, 4, 1),
                      "volume": _num(c.get("volume"), 0, 2, 1), "muted": bool(c.get("muted")),
                      "fit": c.get("fit") if c.get("fit") in ("cover", "blur") else "contain",
                      # kadr przy „Wypełnij”: punkt skupienia (0–1, 0,5 = środek) i przybliżenie (punch-in)
                      "fx": _num(c.get("fx"), 0, 1, 0.5), "fy": _num(c.get("fy"), 0, 1, 0.5),
                      "zoom": _num(c.get("zoom"), 1, 3, 1)})
        fi, fo = zanik(c, (b - a) / clips[-1]["speed"])
        if fi or fo:
            clips[-1].update(fade_in=fi, fade_out=fo)
        tr = c.get("transition")
        if isinstance(tr, dict) and tr.get("type") in PRZEJSCIA:
            clips[-1]["transition"] = {"type": tr["type"], "dur": _num(tr.get("dur"), 0.1, 3, PRZEJSCIE_D)}
        kol = kolor_norm(c.get("color"))
        if kol:
            clips[-1]["color"] = kol
        if kind == "video" and glos_norm(c.get("voice")):
            clips[-1]["voice"] = c["voice"]
    if not clips:
        raise ProjectError("Oś czasu jest pusta: dodaj co najmniej jeden klip.")
    total = sum((c["out"] - c["in"]) / c["speed"] for c in clips)
    if total > MAX_DURATION:
        raise ProjectError("Film dłuższy niż 3 godziny.")

    texts = []   # "i" = numer napisu w projekcie: po nim dobieramy jego obraz PNG
    for i, t in enumerate((project.get("texts") or [])[:MAX_TEXTS]):
        s = _num((t or {}).get("start"), 0, total, 0)
        e = _num(t.get("end"), 0, total, s)
        if e - s >= MIN_CLIP:
            x = {"start": s, "end": e, "i": i}
            kara = karaoke_windows(t, s, e)
            if kara:
                x["kara"] = kara
            texts.append(x)

    audio = []
    for m in (project.get("audio") or [])[:MAX_AUDIO]:
        path = resolve(str((m or {}).get("src") or ""))
        if not path or media_kind(path) not in ("audio", "video"):
            raise ProjectError(f"Ścieżka dźwięku spoza katalogów floty: {(m or {}).get('src')}")
        a = _num(m.get("in"), 0, MAX_DURATION, 0)
        b = _num(m.get("out"), 0, MAX_DURATION, a)
        start = _num(m.get("start"), 0, total, 0)
        b = min(b, a + (total - start))          # muzyka nie wychodzi poza film
        if b - a >= MIN_CLIP:
            audio.append({"src": path, "in": a, "out": b, "start": start, "volume": _num(m.get("volume"), 0, 2, 1),
                          "rola": rola_audio(m, path, b - a)})
            if glos_norm(m.get("voice")):
                audio[-1]["voice"] = m["voice"]
            fi, fo = zanik(m, b - a)             # wyciszenie liczone od końca w filmie (muzyka dłuższa niż film)
            if fi or fo:
                audio[-1].update(fade_in=fi, fade_out=fo)
    return {"canvas": canvas, "clips": clips, "texts": texts, "audio": audio, "duration": total,
            "przejscia": przejscia_osi(clips, canvas["fps"]), "typo": normalize_typo(project.get("typo"), total),
            "sciszanie": sciszanie_norm(project.get("sciszanie"))}


_HEX = re.compile(r"^#[0-9A-Fa-f]{6}$")


def normalize_typo(raw: Any, total: float) -> dict:
    """Plan typografii (`projekt.typo`) w bezpiecznej postaci: bloki w czasie filmu, liczby w zakresach, klucze
    z list (rysuje je 48-typografia.js; nieznane wartości wracają do domyślnych motywu)."""
    raw = raw if isinstance(raw, dict) else {}
    out = {"motyw": raw.get("motyw") if raw.get("motyw") in TYPO_MOTYWY else "czysty", "bloki": []}
    if isinstance(raw.get("akcent"), str) and _HEX.match(raw["akcent"]):
        out["akcent"] = raw["akcent"]
    paleta = [x.upper() for x in raw.get("paleta") or [] if isinstance(x, str) and _HEX.match(x)][:4] \
        if isinstance(raw.get("paleta"), list) else []
    if paleta:                                     # kolory z kadru (typografia.py): pierwszy = akcent bez marki
        out["paleta"] = paleta
    if raw.get("odstep") == "tusz":                # linie bez stykania (nowe plany); bez pola: układ jak dawniej
        out["odstep"] = "tusz"
    if isinstance(raw.get("kamera"), dict):        # wirtualna kamera z głębią; bez pola: kadr stoi jak dawniej
        k = raw["kamera"]
        out["kamera"] = {"styl": k.get("styl") if k.get("styl") in TYPO_KAMERY else "brak",
                         "przyslona": round(_num(k.get("przyslona"), 0, 1, 0.5), 3),
                         "ostrosc": k.get("ostrosc") if k.get("ostrosc") in TYPO_OSTROSC else "napis"}
    bloki = raw.get("bloki") if isinstance(raw.get("bloki"), list) else []
    for b in bloki[:MAX_TYPO]:
        if not isinstance(b, dict) or not isinstance(b.get("slowa"), list):
            continue
        s = _num(b.get("start"), 0, total, 0)
        e = _num(b.get("end"), 0, total, s)
        if e - s < MIN_CLIP:
            continue
        slowa = []
        for w in b["slowa"][:MAX_TYPO_WORDS]:
            if not isinstance(w, dict) or not str(w.get("tekst") or "").strip():
                continue
            t = _num(w.get("t"), 0, e - s, 0)
            x = {"t": round(t, 3), "k": round(_num(w.get("k"), t, e - s, t), 3), "tekst": str(w["tekst"]).strip()[:40],
                 "waga": int(_num(w.get("waga"), 0, 3, 1)), "linia": int(_num(w.get("linia"), 0, MAX_TYPO_WORDS, len(slowa)))}
            if w.get("glebia") in (-1, 1):
                x["glebia"] = w["glebia"]
            if isinstance(w.get("kolor"), str) and _HEX.match(w["kolor"]):
                x["kolor"] = w["kolor"]
            if w.get("kroj") in TYPO_KROJE:
                x["kroj"] = w["kroj"]
            if w.get("styl") in TYPO_STYLE:
                x["styl"] = w["styl"]
            if w.get("plyta") is True:             # słaby kontrast z tłem: płytka, chyba że motyw daje obrys
                x["plyta"] = True
            if w.get("wejscie") in TYPO_WEJSCIA:
                x["wejscie"] = w["wejscie"]
            if isinstance(w.get("wielkie"), bool):
                x["wielkie"] = w["wielkie"]
            if w.get("skala") is not None:
                x["skala"] = round(_num(w.get("skala"), 0.3, 3, 1), 3)
            if w.get("z") is not None:             # własna głębia słowa (np. pierścień wokół osoby)
                x["z"] = round(_num(w.get("z"), 0.3, 3, 1), 3)
            slowa.append(x)
        if not slowa:
            continue
        nb = {"id": str(b.get("id") or f"b{len(out['bloki'])}")[:32], "start": round(s, 3), "end": round(e, 3),
              "uklad": b.get("uklad") if b.get("uklad") in TYPO_UKLADY else "kolumna",
              "x": round(_num(b.get("x"), 0, 1, 0.5), 4), "y": round(_num(b.get("y"), 0, 1, 0.3), 4),
              "w": round(_num(b.get("w"), 0.15, 1, 0.62), 4), "rot": round(_num(b.get("rot"), -45, 45, 0), 2),
              "tilt": round(_num(b.get("tilt"), -45, 45, 0), 2), "rozmiar": round(_num(b.get("rozmiar"), 0.3, 3, 1), 3),
              "warstwa": "tyl" if b.get("warstwa") == "tyl" else "przod", "slowa": slowa}
        for k, ok in (("wejscie", TYPO_WEJSCIA), ("wyjscie", TYPO_WYJSCIA)):
            if b.get(k) in ok:
                nb[k] = b[k]
        if b.get("z") is not None:
            nb["z"] = round(_num(b.get("z"), 0.3, 3, 1), 3)
        ruch = kamera_ruch_norm(b.get("kamera"), len(slowa))
        if ruch:
            nb["kamera"] = ruch
        efekt = efekt_norm(b.get("efekt"))
        if efekt:
            nb["efekt"] = efekt
        out["bloki"].append(nb)
    out["bloki"].sort(key=lambda b: b["start"])
    return out


# ---------------------------------------------------------------- efekty bloku i warstwy

def _liczba(v: Any) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def _bez_bool(v: Any) -> Any:
    """Prawda/fałsz to nie liczba (typoLiczba w JS też je odrzuca)."""
    return None if isinstance(v, bool) else v


def efekt_norm(raw: Any) -> dict | None:
    """Efekt bloku (`blok.efekt`) w bezpiecznej postaci (jak typoEfekt w 48-typografia.js); zły albo brak = None.
    Pierścień: `kierunek` (lewo = przód jedzie w lewo), `predkosc` °/s, `nachylenie` °, `powtorz` (false = napis raz);
    przejście: `kierunek` ruchu, `kolejnosc` za-przod / przod-za. `sledz`: [[t, dx, dy]] przesunięcie środka za głową
    (punkty po końcu bloku zostają: po cięciu i złączeniu bloku ślad wraca cały)."""
    if not isinstance(raw, dict) or raw.get("rodzaj") not in TYPO_EFEKTY:
        return None
    pier = raw["rodzaj"] == "pierscien"
    e: dict = {"rodzaj": raw["rodzaj"],
               "kierunek": raw.get("kierunek") if raw.get("kierunek") in EFEKT_KIERUNKI else "lewo" if pier else "prawo"}
    if pier:
        lo, dom, hi = EFEKT_PREDKOSC
        e["predkosc"] = round(_num(_bez_bool(raw.get("predkosc")), lo, hi, dom), 2)
        n, dom = EFEKT_NACHYLENIE
        e["nachylenie"] = round(_num(_bez_bool(raw.get("nachylenie")), -n, n, dom), 2)
        if raw.get("powtorz") is False:
            e["powtorz"] = False
    else:
        e["kolejnosc"] = raw.get("kolejnosc") if raw.get("kolejnosc") in EFEKT_KOLEJNOSC else "za-przod"
    sledz = [[round(_num(q[0], 0, MAX_DURATION, 0), 3), round(_num(q[1], -1, 1, 0), 4), round(_num(q[2], -1, 1, 0), 4)]
             for q in raw.get("sledz") or [] if isinstance(q, (list, tuple)) and len(q) == 3 and all(map(_liczba, q))]
    if sledz:
        e["sledz"] = sorted(sledz, key=lambda q: q[0])[:EFEKT_SLEDZ]
    return e


def typo_warstwy(b: dict) -> tuple[str, ...]:
    """Warstwy, w których blok coś rysuje (typoWarstwyBloku w 48-typografia.js): blok z efektem obie, słowo z własną
    głębią z w warstwie po swojej stronie osoby (z > 1 = za nią), reszta w warstwie bloku."""
    if isinstance(b.get("efekt"), dict) and b["efekt"].get("rodzaj") in TYPO_EFEKTY:
        return ("tyl", "przod")
    blok = "tyl" if b.get("warstwa") == "tyl" else "przod"
    ws = {("tyl" if min(3.0, max(0.3, float(w["z"]))) > 1 else "przod") if _liczba(w.get("z")) else blok
          for w in b.get("slowa") or []}
    return tuple(k for k in ("tyl", "przod") if k in ws)


# ---------------------------------------------------------------- wirtualna kamera z głębią

def kamera_ruch_norm(raw: Any, n_slow: int) -> dict | None:
    """Ruch kamery przypięty do bloku (`blok.kamera`) w bezpiecznej postaci; zły albo brak = None (styl decyduje)."""
    if not isinstance(raw, dict) or raw.get("ruch") not in TYPO_RUCHY:
        return None
    r = {"ruch": raw["ruch"]}
    if r["ruch"] == "brak":
        return r
    r["sila"] = round(_num(raw.get("sila"), 0.05, 1, 0.5), 3)
    r["krzywa"] = raw.get("krzywa") if raw.get("krzywa") in TYPO_KRZYWE else "plynnie"
    if r["ruch"] == "przesuniecie":
        r["kierunek"] = raw.get("kierunek") if raw.get("kierunek") in TYPO_KIERUNKI else "prawo"
    if isinstance(raw.get("slowo"), int) and not isinstance(raw.get("slowo"), bool) and 0 <= raw["slowo"] < n_slow:
        r["slowo"] = raw["slowo"]
    return r


def kamera_z(b: dict) -> float:
    """Głębia bloku: pole `z` albo domyślna dla warstwy (przed osobą 0,8, za osobą 1,3)."""
    z = b.get("z")
    return float(z) if isinstance(z, (int, float)) and not isinstance(z, bool) else KAMERA_Z["tyl" if b.get("warstwa") == "tyl" else "przod"]


def kamera_auto(b: dict, styl: str, stan: dict) -> dict | None:
    """Ruch ze stylu kamery dla bloku bez własnego. Blok za osobą = najazd (osoba rośnie, napis za nią mniej).
    Kamera w głębi: dynamiczna odjeżdża przy następnym bloku, spokojna trzyma najazd KAMERA_TRZYMAJ s i odjeżdża
    płynnie z następnym blokiem. W spoczynku uderzenie (waga 3) = najazd (dynamiczna: szybki, od słowa), a co trzeci
    spokojny blok (dynamiczna: każdy) = przesunięcie w stronę bloku, który przez to idzie do środka kadru.
    `stan` = {wcisnieta, od (początek najazdu), spokoj (licznik spokojnych bloków)}, zmienia go kamera_ruchy."""
    if b["end"] - b["start"] < KAMERA_MIN_BLOK:
        return None
    sila = KAMERA_SILA[styl]
    hit = next((j for j, w in enumerate(b["slowa"]) if w.get("waga") == 3), None)
    if b.get("warstwa") == "tyl":
        return {"ruch": "najazd", "sila": sila, "krzywa": "plynnie"}
    if stan["wcisnieta"]:
        if styl == "dynamiczna" or b["start"] - stan["od"] >= KAMERA_TRZYMAJ:
            return {"ruch": "odjazd", "sila": sila, "krzywa": "plynnie"}
        return None
    if hit is not None:
        return ({"ruch": "najazd", "sila": sila, "krzywa": "uderzenie", "slowo": hit} if styl == "dynamiczna"
                else {"ruch": "najazd", "sila": sila, "krzywa": "plynnie"})
    stan["spokoj"] += 1
    if styl == "dynamiczna" or stan["spokoj"] % 3 == 0:
        return {"ruch": "przesuniecie", "sila": sila, "krzywa": "plynnie",
                "kierunek": "prawo" if float(b.get("x", 0.5)) >= 0.5 else "lewo"}
    return None


def kamera_ruchy(typo: dict) -> list[tuple[dict, dict]]:
    """[(blok, ruch)] po czasie: własny ruch bloku (`blok.kamera`, także „brak”) albo ruch ze stylu planu."""
    styl = (typo.get("kamera") or {}).get("styl")
    out, stan = [], {"wcisnieta": False, "od": 0.0, "spokoj": 0}
    for b in sorted(typo.get("bloki") or [], key=lambda x: x["start"]):
        r = b.get("kamera")
        if r is None and styl in KAMERA_SILA:
            r = kamera_auto(b, styl, stan)
        if not r or r.get("ruch") == "brak":
            continue
        out.append((b, r))
        if r["ruch"] == "najazd" and not stan["wcisnieta"]:
            stan["od"] = b["start"]
        stan["wcisnieta"] = r["ruch"] == "najazd" or (stan["wcisnieta"] and r["ruch"] == "przesuniecie")
    return out


def kamera_krzywa(krzywa: str, p: float) -> float:
    """Postęp ruchu 0–1: płynnie = smoothstep (rusza i staje miękko), uderzenie = szybki start, miękkie lądowanie."""
    p = min(1.0, max(0.0, p))
    return 1 - (1 - p) ** 3 if krzywa == "uderzenie" else p * p * (3 - 2 * p)


def kamera_stan(odc: list[dict], t: float) -> tuple[float, float, float]:
    """(kz, kx, ky) kamery w chwili t: ostatni rozpoczęty odcinek, ucięty początkiem następnego (`c`)."""
    stan = (0.0, 0.0, 0.0)
    for o in odc:
        if t < o["a"]:
            break
        p = 1.0 if o["b"] <= o["a"] else (min(t, o["c"]) - o["a"]) / (o["b"] - o["a"])
        e = kamera_krzywa(o["krzywa"], p)
        stan = tuple(s0 + (s1 - s0) * e for s0, s1 in zip(o["s0"], o["s1"]))
    return stan


def kamera_odcinki(typo: dict) -> list[dict]:
    """Ruchy kamery → odcinki {a, b, c, s0, s1, krzywa} po czasie (stan = (kz, kx, ky)). Odcinek trwa blok (płynnie)
    albo KAMERA_UDERZENIE od słowa; następny zaczyna się od stanu, w którym kamera akurat jest (c = koniec ucięty
    jego początkiem). Najazd: o 0,04 + 0,12·siła w głąb i trochę w stronę bloku, ale napis bloku rośnie najwyżej
    KAMERA_SKALA razy (najazd po przesunięciu nie wypycha go z kadru); odjazd: do spoczynku (ze spoczynku:
    skok w głąb na początku bloku, potem odjazd); przesunięcie: kamera w bok o 0,015 + 0,05·siła z najazdem, który
    film zawsze wypełnia kadr (|kx|, |ky| ≤ kz / 2). Najdalej KAMERA_ZMAX w głąb."""
    odc: list[dict] = []
    for b, r in kamera_ruchy(typo):
        a = b["start"]
        if r.get("slowo") is not None and r["slowo"] < len(b["slowa"]):
            a += max(0.0, float(b["slowa"][r["slowo"]].get("t") or 0) - TYPO_LEAD)
        if odc:
            a = max(a, odc[-1]["a"])
        koniec = min(a + KAMERA_UDERZENIE, b["end"]) if r["krzywa"] == "uderzenie" else b["end"]
        koniec = max(koniec, a + 0.1)
        if odc:
            odc[-1]["c"] = min(odc[-1]["b"], a)
        z0, x0, y0 = kamera_stan(odc, a)
        sila = float(r.get("sila", 0.5))
        dz, dp = 0.04 + 0.12 * sila, 0.015 + 0.05 * sila
        if r["ruch"] == "najazd":
            z1 = min(KAMERA_ZMAX, z0 + dz, max(z0, kamera_z(b) * (1 - 1 / KAMERA_SKALA)))
            x1 = x0 + (float(b.get("x", 0.5)) - 0.5) * dz * 0.5
            y1 = y0 + (float(b.get("y", 0.5)) - 0.5) * dz * 0.5
        elif r["ruch"] == "odjazd":
            if z0 < dz / 2:                        # ze spoczynku: skok w głąb na początku bloku, potem odjazd
                z0 = min(KAMERA_ZMAX, z0 + dz)
            z1, x1, y1 = 0.0, 0.0, 0.0
        else:
            k = r.get("kierunek", "prawo")
            x1 = (dp if k == "prawo" else -dp) if k in ("lewo", "prawo") else x0
            y1 = (dp if k == "dol" else -dp) if k in ("gora", "dol") else y0
            z1 = min(KAMERA_ZMAX, max(z0, 2 * abs(x1) + 0.01, 2 * abs(y1) + 0.01))
        x1 = max(-z1 / 2, min(z1 / 2, x1))
        y1 = max(-z1 / 2, min(z1 / 2, y1))
        x0, y0 = max(-z0 / 2, min(z0 / 2, x0)), max(-z0 / 2, min(z0 / 2, y0))
        odc.append({"a": round(a, 4), "b": round(koniec, 4), "c": round(koniec, 4), "krzywa": r["krzywa"],
                    "s0": tuple(round(v, 5) for v in (z0, x0, y0)), "s1": tuple(round(v, 5) for v in (z1, x1, y1))})
    return odc


def _kamera_suma(odc: list[dict], wsp: tuple[float, float, float], F: float) -> str:
    """Wyrażenie ffmpeg (numer klatki `in`) dla kombinacji wsp·(kz, kx, ky) stanu kamery: płaska suma skoków
    i przyrostów odcinków (bez zagnieżdżeń, więc długi film nie przepełnia parsera), czas klatki = (in + 0,5) / F
    jak w typoOdcinki."""
    lin = lambda s: sum(w * v for w, v in zip(wsp, s))  # noqa: E731
    czesci, przed = [], 0.0
    for o in odc:
        A = o["a"] * F - 0.5
        skok = lin(o["s0"]) - przed
        if abs(skok) > 1e-6:
            czesci.append(f"{skok:.6f}*gte(in,{A:.3f})")
        d = lin(o["s1"]) - lin(o["s0"])
        if o["b"] > o["a"] and abs(d) > 1e-6:
            p = f"clip((min(in,{o['c'] * F - 0.5:.3f})-{A:.3f})/{(o['b'] - o['a']) * F:.3f},0,1)"
            e = (f"(st(0,1-{p});1-ld(0)*ld(0)*ld(0))" if o["krzywa"] == "uderzenie"
                 else f"(st(0,{p});ld(0)*ld(0)*(3-2*ld(0)))")
            czesci.append(f"{d:.6f}*{e}")
        p = 1.0 if o["b"] <= o["a"] else (o["c"] - o["a"]) / (o["b"] - o["a"])
        przed = lin(o["s0"]) + d * kamera_krzywa(o["krzywa"], p)
    return "+".join(czesci) or "0"


def kamera_filter(typo: dict, F: float) -> str:
    """Kamera na obrazie filmu (eksport): `perspective` liczony co klatkę wycina z kadru prostokąt widziany przez
    kamerę (film na z = 1 rośnie 1 / (1 − kz) razy, przesuwa się o kx, ky), z podpikselową dokładnością (bez drgań
    zoompan). Działa tylko tam, gdzie kamera nie stoi w spoczynku (enable); bez ruchów pusty napis."""
    odc = kamera_odcinki(typo)
    if not odc:
        return ""
    okna, od = [], None
    for i, o in enumerate(odc):
        od = o["a"] if od is None else od
        nast = odc[i + 1]["a"] if i + 1 < len(odc) else None
        if max(map(abs, kamera_stan(odc, o["c"]))) < 1e-5 and (nast is None or nast > o["c"]):
            okna.append((od, o["c"]))
            od = None
    if od is not None:
        okna.append((od, MAX_DURATION))
    pol = lambda wz, wx, wy: _kamera_suma(odc, (wz, wx, wy), F)  # noqa: E731
    xl, xp, yg, yd = pol(0.5, 1, 0), pol(-0.5, 1, 0), pol(0.5, 0, 1), pol(-0.5, 0, 1)
    enable = "+".join(f"between(t,{_f(max(0.0, a - 1 / F))},{_f(b + 1 / F)})" for a, b in okna)
    return (f"perspective=x0='W*({xl})':y0='H*({yg})':x1='W*(1+{xp})':y1='H*({yg})':x2='W*({xl})':y2='H*(1+{yd})'"
            f":x3='W*(1+{xp})':y3='H*(1+{yd})':interpolation=linear:eval=frame:enable='{enable}'")


def plik_listy(p: Path | str) -> str:
    """Wpis `file …` listy demuxera concat: ścieżka w apostrofach (w środku „\\” z Windows i spacje są dosłowne),
    apostrof z nazwy jako `'\\''`: zamknięcie, apostrof ze znakiem ucieczki, otwarcie (docs/NATYWNIE.md M10), więc
    „Ania's film” z katalogu projektu nie urywa ścieżki."""
    return "file '" + str(p).replace("'", "'\\''") + "'"


def typo_concat(segments: list[tuple[float, Path | None]], blank: Path, dest: Path) -> Path | None:
    """Warstwa typografii jako lista demuxera concat: (czas trwania, PNG albo None = przezroczysta klatka).
    Klatki rysuje przeglądarka tylko tam, gdzie obraz się zmienia (typoOdcinki), reszta to długie odcinki."""
    if not any(png for _d, png in segments):
        return None
    lines = ["ffconcat version 1.0"]
    for dur, png in segments:
        if dur >= 0.0005:
            lines.extend([plik_listy(png or blank), f"duration {dur:.4f}"])
    lines.append(plik_listy(blank))
    dest.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")   # lista ffconcat: „\n” też na Windows
    return dest


def layout_clips(clips: list[dict]) -> list[tuple[dict, float, float]]:
    """(klip, początek, koniec) na osi: klipy jeden po drugim, długość (out − in) / tempo."""
    out, t = [], 0.0
    for c in clips:
        d = (float(c.get("out", 0)) - float(c.get("in", 0))) / float(c.get("speed") or 1)
        out.append((c, t, t + d))
        t += d
    return out


def przejscia_osi(clips: list[dict], fps: int) -> list[dict | None]:
    """Przejście po każdym klipie (None = zwykłe cięcie) jako {"type", "d"}: parzysta liczba klatek (połowa przed
    cięciem, połowa za nim), najwyżej tyle, ile trwa krótszy z sąsiednich klipów. Przejście nie zmienia osi: film
    trwa tyle samo. Ta sama reguła co przejsciaOsi w hq/web/src/49-przejscia.js (podgląd)."""
    def dl(x: dict) -> float:
        return (float(x.get("out", 0)) - float(x.get("in", 0))) / float(x.get("speed") or 1)
    out: list[dict | None] = []
    for i, c in enumerate(clips):
        tr, n = c.get("transition"), (clips[i + 1] if i + 1 < len(clips) else None)
        if n is None or not isinstance(tr, dict) or tr.get("type") not in PRZEJSCIA:
            out.append(None)
            continue
        cap = 2 * math.floor(min(dl(c), dl(n)) * fps / 2 + 1e-6)
        k = min(2 * math.floor(_num(tr.get("dur"), 0.1, 3, PRZEJSCIE_D) * fps / 2 + 0.5), cap)
        out.append({"type": tr["type"], "d": k / fps} if k >= 2 else None)
    return out


def przypiete(m: dict, l0: list, l1: list, ids0: set, uzyte: set) -> list[dict]:
    """Dźwięk przypięty do obrazu (`linked`, np. głos i efekty filmu z kodu) po zmianie klipów: każdy kawałek materiału,
    który został na osi, gra dalej pod tym samym obrazem (wycięte ujęcie zabiera swój dźwięk, przestawione go przenosi,
    zduplikowane powtarza). Kawałki stykające się na osi i w pliku łączą się z powrotem w jeden element; pierwszy
    zostaje z id elementu, kolejne dostają wolne id `<id>-k`. Tempo klipu nie zmienia tempa dźwięku. Ta sama reguła
    co przypiete w hq/web/src/45-edytor.js."""
    s0, i0 = float(m.get("start", 0)), float(m.get("in", 0))
    e0 = s0 + float(m.get("out", 0)) - i0
    kaw = []
    for c0, a0, b0 in l0:
        x, y = max(a0, s0), min(b0, e0)                      # część elementu pod starym klipem
        if y - x < 1e-6:
            continue
        sp0, in0 = float(c0.get("speed") or 1), float(c0.get("in", 0))
        u0, u1 = in0 + (x - a0) * sp0, in0 + (y - a0) * sp0  # ten kawałek w czasie źródła
        for c1, a1, _b1 in l1:
            if c1.get("src") != c0.get("src") or not (c1.get("id") == c0.get("id") or c1.get("id") not in ids0):
                continue
            v0, v1 = max(u0, float(c1.get("in", 0))), min(u1, float(c1.get("out", 0)))
            if v1 - v0 < 1e-6:
                continue
            kaw.append([a1 + (v0 - float(c1.get("in", 0))) / float(c1.get("speed") or 1),
                        i0 + a0 + (v0 - in0) / sp0 - s0, i0 + a0 + (v1 - in0) / sp0 - s0])
    kaw.sort(key=lambda k: (k[0], k[1]))
    zlaczone: list[list[float]] = []
    for k in kaw:
        p = zlaczone[-1] if zlaczone else None
        if p and abs(k[0] - p[0] - (p[2] - p[1])) < 1e-3 and abs(k[1] - p[2]) < 1e-3:
            p[2] = k[2]
        else:
            zlaczone.append(k)
    out = []
    for j, (st, a, b) in enumerate(zlaczone):
        id_ = m.get("id")
        if j:
            n = 1
            while f"{m.get('id')}-{n}" in uzyte:
                n += 1
            id_ = f"{m.get('id')}-{n}"
            uzyte.add(id_)
        out.append({**m, "id": id_, "start": round(st, 3), "in": round(a, 3), "out": round(b, 3)})
    return out


def remap_times(p0: dict, p1: dict) -> dict:
    """Oś magnetyczna, ta sama reguła co remapTimes w hq/web/src/45-edytor.js: po zmianie klipów (usunięcie, wstawienie,
    przycięcie, tempo, przestawienie) napisy, uwagi i bloki typografii (z każdym słowem) idą za materiałem, z którego
    pochodzą (czas źródła klipu), a muzyka i lektor przesuwają się o wycięty albo wstawiony czas. Przy samym
    przestawieniu napis i blok jadą w całości z klipem. Dźwięk przypięty do obrazu (`linked`) idzie kawałkami
    za materiałem (`przypiete`). Słowa karaoke zostają przy swoim dźwięku."""
    l0, l1 = layout_clips(p0.get("clips") or []), layout_clips(p1.get("clips") or [])
    tot0, tot1 = (l0[-1][2] if l0 else 0.0), (l1[-1][2] if l1 else 0.0)
    ids0 = {c.get("id") for c in p0.get("clips") or []}

    def klucz(c: dict) -> str:
        return f"{c.get('id')}|{float(c.get('in', 0))}|{float(c.get('out', 0))}|{float(c.get('speed') or 1)}"
    reorder = (len(p0.get("clips") or []) == len(p1.get("clips") or [])
               and sorted(map(klucz, p0.get("clips") or [])) == sorted(map(klucz, p1.get("clips") or [])))

    def mapuj(t: float) -> float:
        if t < 0:                                            # słowo karaoke sprzed początku osi: ten sam odstęp
            return mapuj(0.0) + t
        if t >= tot0 - 1e-9:
            return t + tot1 - tot0
        i = next((k for k, s in enumerate(l0) if t < s[2]), 0)
        c0, a0, _ = l0[i]
        u = float(c0.get("in", 0)) + (t - a0) * float(c0.get("speed") or 1)

        def nowy(s) -> bool:
            return s[0].get("src") == c0.get("src") and s[0].get("id") not in ids0

        def trafia(s) -> bool:
            c = s[0]
            return c.get("src") == c0.get("src") and float(c.get("in", 0)) - 1e-6 <= u <= float(c.get("out", 0)) + 1e-6
        # pocięty klip: stare id ma tylko pierwszy kawałek, następne stoją zaraz za nim
        k = next((n for n, s in enumerate(l1) if s[0].get("id") == c0.get("id")), None)
        kawalki = [] if k is None else [l1[k], *itertools.takewhile(nowy, l1[k + 1:])]
        s1 = next((s for s in kawalki if trafia(s)), None) or next((s for s in l1 if nowy(s) and trafia(s)), None)
        if s1:
            return s1[1] + (u - float(s1[0].get("in", 0))) / float(s1[0].get("speed") or 1)
        if kawalki:                                          # wycięty fragment klipu: na koniec kawałka tuż przed nim
            return next((s[2] for s in reversed(kawalki) if float(s[0].get("in", 0)) <= u), kawalki[0][1])
        for s in l0[i + 1:]:                                 # klip usunięty: tam, gdzie był
            nast = next((x for x in l1 if x[0].get("id") == s[0].get("id")), None)
            if nast:
                return nast[1]
        return tot1

    texts = []
    for x in p1.get("texts") or []:
        a, b = float(x.get("start", 0)), float(x.get("end", 0))
        if reorder:
            d = mapuj((a + b) / 2) - (a + b) / 2
            a, b, slowa = a + d, b + d, {}
        else:
            s = mapuj(a)
            slowa = {"words": [[round(mapuj(a + float(w[0])) - s, 3), round(mapuj(a + float(w[1])) - s, 3), *w[2:]]
                               for w in x["words"]]} if x.get("words") else {}
            a, b = s, mapuj(b)
        if b - a >= 0.05:
            texts.append({**x, "start": round(a, 3), "end": round(b, 3), **slowa})
    audio, uzyte = [], {m.get("id") for m in p1.get("audio") or []}
    for m in p1.get("audio") or []:
        if m.get("linked"):
            audio += przypiete(m, l0, l1, ids0, uzyte)
        else:
            audio.append(m if reorder else {**m, "start": round(mapuj(float(m.get("start", 0))), 3)})
    notes = [{**n, "t": round(mapuj(float(n.get("t", 0))), 3)} for n in p1.get("notes") or []]
    out = {**p1, "texts": texts, "audio": audio, "notes": notes}
    typo = p1.get("typo")
    if isinstance(typo, dict) and isinstance(typo.get("bloki"), list):   # typografia: blok i każde słowo za materiałem
        bloki = []
        for b in typo["bloki"]:
            if not isinstance(b, dict):
                continue
            a, e = float(b.get("start", 0)), float(b.get("end", 0))
            d = mapuj((a + e) / 2) - (a + e) / 2 if reorder else 0.0
            f = (lambda x, d=d: x + d) if reorder else mapuj
            s1, e1 = f(a), f(e)
            if e1 - s1 < 0.05:
                continue
            slowa = [{**w, "t": round(max(0.0, f(a + float(w.get("t") or 0)) - s1), 3),
                      "k": round(max(0.0, f(a + float(w.get("k") or 0)) - s1), 3)}
                     for w in b.get("slowa") or [] if isinstance(w, dict)]
            bloki.append({**b, "start": round(s1, 3), "end": round(e1, 3), "slowa": slowa})
        out["typo"] = {**typo, "bloki": bloki}
    return out


def karaoke_words(t: dict) -> list[str] | None:
    """Słowa napisu karaoke albo None (ta sama reguła co karaokeWords w 44-napisy.js): jest kolor `hl`, lista `words`
    i tyle samo słów w tekście (poprawiona literówka zostaje karaoke, inna liczba słów już nie)."""
    words, toks = t.get("words"), str(t.get("text") or "").split()
    if not t.get("hl") or not isinstance(words, list) or not words or len(words) != len(toks) or len(words) > MAX_WORDS:
        return None
    return toks


def karaoke_windows(t: dict, s: float, e: float) -> list[tuple[float, float, int]] | None:
    """Okna czasu osi, w których aktywne jest słowo j (czasy słów liczone od początku napisu).
    Przed pierwszym słowem aktywne jest pierwsze, ostatnie trwa do końca napisu: okna pokrywają cały napis."""
    if karaoke_words(t) is None:
        return None
    starts, top = [], 0.0
    for w in t["words"]:
        rel = _num(w[0] if isinstance(w, (list, tuple)) and w else 0, 0, MAX_DURATION, 0)
        top = max(top, rel)                                    # czasy rosną (jak w karaokeIndex)
        starts.append(min(e, s + top))
    out = []
    for j in range(len(starts)):
        a = s if j == 0 else starts[j]
        b = e if j == len(starts) - 1 else starts[j + 1]
        if b - a >= 0.001:
            out.append((a, b, j))
    return out or None


def blank_png(path: Path, w: int, h: int) -> Path:
    """Przezroczysty PNG w×h (tło warstwy karaoke między napisami), bez zależności."""
    import struct
    import zlib

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    raw = (b"\x00" + b"\x00" * (4 * w)) * h
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
                     + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
    return path


def karaoke_concat(p: dict, pngs: dict[int, list[Path]], blank: Path, dest: Path) -> Path | None:
    """Wszystkie napisy karaoke jako JEDNA warstwa: lista demuxera concat (PNG aktywnego słowa + czas, przerwy
    = przezroczysty PNG). ffmpeg dekoduje naraz jeden obraz, więc pamięć nie rośnie z liczbą słów."""
    events = sorted((a, b, pngs[x["i"]][j]) for x in p["texts"] if x.get("kara") for a, b, j in x["kara"])
    if not events:
        return None
    lines, t = ["ffconcat version 1.0"], 0.0

    def add(path: Path, dur: float) -> None:
        if dur >= 0.001:
            lines.extend([plik_listy(path), f"duration {dur:.3f}"])
    for a, b, png in events:
        if b <= t:
            continue                       # nakładające się napisy karaoke: wygrywa wcześniejszy
        a = max(a, t)
        add(blank, a - t)
        add(png, b - a)
        t = b
    add(blank, max(0.0, p["duration"] - t))
    lines.append(plik_listy(blank))        # demuxer concat potrzebuje ostatniego pliku jeszcze raz
    dest.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")   # lista ffconcat: „\n” też na Windows
    return dest


def _atempo(speed: float) -> str:
    # atempo przyjmuje 0.5–2.0 w jednym filtrze, więc szersze tempo składamy z kilku
    parts, s = [], speed
    while s > 2.0:
        parts.append("atempo=2.0"); s /= 2.0
    while s < 0.5:
        parts.append("atempo=0.5"); s /= 0.5
    if abs(s - 1.0) > 1e-6:
        parts.append(f"atempo={s:.6f}")
    return ",".join(parts)


def _f(x: float) -> str:
    return f"{x:.4f}".rstrip("0").rstrip(".") or "0"


def cover_filter(W: int, H: int, c: dict) -> str:
    """„Wypełnij” z kadrem: obraz skalowany tak, by pokrył kadr powiększony o `zoom`, i wycięty z punktem skupienia
    (fx, fy). To ten sam kadr co w podglądzie (CSS object-position fx fy + scale(zoom) wokół tego punktu)."""
    z, fx, fy = c.get("zoom", 1), c.get("fx", 0.5), c.get("fy", 0.5)
    sw, sh = (_even(W * z), _even(H * z)) if z != 1 else (W, H)
    return (f"scale={sw}:{sh}:force_original_aspect_ratio=increase,"
            f"crop={W}:{H}:(iw-{W})*{_f(fx)}:(ih-{H})*{_f(fy)}")


def _r4(v: float) -> float:
    return math.floor(v * 10000 + 0.5) / 10000        # jak r4 w 49-kolor.js (Math.round), nie zaokrąglanie bankiera


def kolor_norm(raw: Any) -> dict | None:
    """Grade klipu: styl z KOLOR_STYLE i suwaki całkowite −100…100 (jak dotąd) oraz pola grade'u w zakresach
    KOLOR_*; wartości neutralne odpadają, None = bez korekty."""
    if not isinstance(raw, dict):
        return None
    out: dict = {"look": raw["look"]} if isinstance(raw.get("look"), str) and raw["look"] in KOLOR_STYLE else {}
    for k in KOLOR_SUWAKI:
        v = int(math.floor(_num(raw.get(k), -100, 100, 0) + 0.5))
        if v:
            out[k] = v
    if raw.get("wejscie") in KOLOR_WEJSCIA:
        out["wejscie"] = raw["wejscie"]
    for k, (lo, hi, n) in KOLOR_LICZBY.items():
        v = round(_num(raw.get(k), lo, hi, n), 4)
        if v != n:
            out[k] = v
    for k, (lo, hi, n) in KOLOR_TROJKI.items():
        t = raw.get(k)
        if isinstance(t, (list, tuple)) and len(t) == 3:
            v = [round(_num(x, lo, hi, n), 4) for x in t]
            if any(x != n for x in v):
                out[k] = v
    kr = raw.get("krzywe") if isinstance(raw.get("krzywe"), dict) else {}
    krzywe = {k: p for k in KOLOR_KRZYWE if (p := _krzywa_norm(kr.get(k)))}
    if krzywe:
        out["krzywe"] = krzywe
    od = raw.get("odcienie") if isinstance(raw.get("odcienie"), dict) else {}
    odc = {k: v for k in KOLOR_ODCIENIE if (v := int(math.floor(_num(od.get(k), -100, 100, 0) + 0.5)))}
    if odc:
        out["odcienie"] = odc
    lk = raw.get("look")
    if isinstance(lk, dict) and isinstance(lk.get("nazwa"), str) and lk["nazwa"].strip():
        s = round(_num(lk.get("sila"), 0, 1, KOLOR_LOOK_SILA), 3)
        if s > 0:
            out["look"] = {"nazwa": lk["nazwa"].strip(), "sila": s}
    wk = raw.get("wykonczenie") if isinstance(raw.get("wykonczenie"), dict) else {}
    wyk = {k: v for k, (lo, hi) in KOLOR_WYKONCZENIE.items() if (v := round(_num(wk.get(k), lo, hi, 0), 3))}
    if wyk:
        out["wykonczenie"] = wyk
    return out or None


def _krzywa_norm(raw: Any) -> list[list[float]] | None:
    """Punkty krzywej [[x, y], …] (2…16, 0…1, rosnące x); prosta y = x albo zły zapis = None."""
    if not isinstance(raw, (list, tuple)):
        return None
    pts: dict[float, float] = {}
    for p in raw[:KOLOR_KRZYWA_MAX]:
        if isinstance(p, (list, tuple)) and len(p) == 2:
            pts[round(_num(p[0], 0, 1, -1), 4)] = round(_num(p[1], 0, 1, 0), 4)
    pts.pop(-1, None)
    out = [[x, pts[x]] for x in sorted(pts)]
    if len(out) < 2 or all(abs(x - y) < 1e-4 for x, y in out) and out[0][0] == 0 and out[-1][0] == 1:
        return None
    return out


def kolor_domyslne(look: str) -> dict:
    """Suwaki, które ustawia wybór stylu (potem człowiek albo agent może je przesunąć)."""
    return {k: v for k, v in KOLOR_STYLE.get(look, {}).items() if k in KOLOR_SUWAKI}


def kolor_tabele(raw: Any) -> tuple[dict, float] | None:
    """Przepis stylu i suwaków: krzywa każdego kanału w pięciu punktach (0…1) i nasycenie (1 = bez zmiany); None,
    gdy grade nie ma stylu ani suwaków. Kolejność: krzywa S i lift stylu → kontrast wokół `pivot` (domyślnie ½) →
    jasność → temperatura (zysk R/G/B) → obcięcie do 0…1."""
    k = kolor_norm(raw)
    if not k or not (isinstance(k.get("look"), str) or any(s in k for s in KOLOR_SUWAKI)):
        return None
    st = KOLOR_STYLE.get(k["look"] if isinstance(k.get("look"), str) else "", {})
    a, lift = st.get("krzywa", 0.0), st.get("lift", 0.0)
    kon = 1 + k.get("contrast", 0) / 100 * 0.35
    piv = k.get("pivot", 0.5)
    jas = k.get("brightness", 0) / 100 * 0.2
    t = k.get("temperature", 0) / 100
    zysk = {"r": 1 + 0.10 * t, "g": 1 + 0.02 * t, "b": 1 - 0.12 * t}
    sn = k.get("saturation", 0) / 100
    tab = {}
    for ch in ("r", "g", "b"):
        ys = []
        for x, sx in zip(KOLOR_X, KOLOR_S):
            y = lift + (1 - lift) * (x + a * sx)
            y = (y - piv) * kon + piv + jas
            ys.append(_r4(min(1.0, max(0.0, y * zysk[ch]))))
        tab[ch] = ys
    return tab, _r4(1 + sn if sn < 0 else 1 + 0.8 * sn)


def kolor_macierz(s: float) -> list[list[float]]:
    """Macierz nasycenia z Filter Effects (CSS saturate, feColorMatrix type=saturate): luminancja 0,213/0,715/0,072."""
    return [[0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
            [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
            [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s]]


def _krzywa_tab(pts: list[list[float]], n: int = 1024) -> list[float]:
    """Krzywa monotoniczna (Fritsch–Carlson, bez przestrzałów) przez punkty jako n + 1 wartości na 0…1; poza
    skrajnymi punktami stała."""
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    m = len(xs)
    d = [(ys[i + 1] - ys[i]) / max(xs[i + 1] - xs[i], 1e-6) for i in range(m - 1)]
    t = [d[0]] + [0.0 if d[i - 1] * d[i] <= 0 else (d[i - 1] + d[i]) / 2 for i in range(1, m - 1)] + [d[-1]]
    for i in range(m - 1):
        if d[i] == 0:
            t[i] = t[i + 1] = 0.0
            continue
        a, b = t[i] / d[i], t[i + 1] / d[i]
        if a * a + b * b > 9:
            s = 3 / math.sqrt(a * a + b * b)
            t[i], t[i + 1] = s * a * d[i], s * b * d[i]
    out, j = [], 0
    for q in range(n + 1):
        x = q / n
        if x <= xs[0] or x >= xs[-1]:
            out.append(ys[0] if x <= xs[0] else ys[-1])
            continue
        while x > xs[j + 1]:
            j += 1
        h = xs[j + 1] - xs[j]
        u = (x - xs[j]) / h
        y = ((1 + 2 * u) * (1 - u) ** 2 * ys[j] + u * (1 - u) ** 2 * h * t[j] + u * u * (3 - 2 * u) * ys[j + 1]
             + u * u * (u - 1) * h * t[j + 1])
        out.append(min(1.0, max(0.0, y)))
    return out


def _z_tabeli(tab: list[float], v: float) -> float:
    n = len(tab) - 1
    x = min(1.0, max(0.0, v)) * n
    i = int(x)
    return tab[n] if i >= n else tab[i] + (tab[i + 1] - tab[i]) * (x - i)


def _odcinki(ys: list[float], v: float) -> float:
    """Krzywa z pięciu punktów stylu (odcinki co ¼, jak feFuncX type=table)."""
    x = min(1.0, max(0.0, v)) * 4
    i = min(3, int(x))
    return ys[i] + (ys[i + 1] - ys[i]) * (x - i)


def _hsv(r: float, g: float, b: float) -> tuple[float, float, float]:
    mx, mn = max(r, g, b), min(r, g, b)
    c = mx - mn
    if c <= 1e-9 or mx <= 0:
        return 0.0, 0.0, mx
    h = ((g - b) / c) % 6 if mx == r else (b - r) / c + 2 if mx == g else (r - g) / c + 4
    return h * 60, c / mx, mx


def skora_waga(r: float, g: float, b: float) -> float:
    """0…1: na ile barwa (RGB 0…1) leży w paśmie skóry (odcień HSV 18 ± 35°, nasycenie 0,08…0,85, nie w czerni);
    miękkie brzegi, bez twardej maski."""
    h, s, v = _hsv(r, g, b)
    d = abs((h - SKORA_ODCIEN[0] + 180) % 360 - 180)
    if d >= SKORA_ODCIEN[1] or not 0.08 < s < 0.85 or v <= 0.1:
        return 0.0
    return (0.5 * (1 + math.cos(math.pi * d / SKORA_ODCIEN[1])) * min(1.0, (s - 0.08) / 0.1)
            * min(1.0, (0.85 - s) / 0.15) * min(1.0, (v - 0.1) / 0.1))


def _apple_log(r: float, g: float, b: float) -> tuple[float, float, float]:
    """Apple Log (iPhone 15 Pro i nowsze, gama BT.2020) → Rec.709 po gammie 2,4: krzywa z białej księgi Apple,
    macierz BT.2020 → BT.709 i miękkie światła (Reinhard z bielą 16, szarość 18% → 0,46)."""
    def lin(p: float) -> float:
        if p >= 0.20856:
            return 2 ** ((p - 0.69336945) / 0.08550479) - 0.00964052
        return math.sqrt(max(p, 0.0) / 47.28711236) - 0.05641088
    a, c, e = lin(r), lin(g), lin(b)
    out = (1.6605 * a - 0.5876 * c - 0.0728 * e, -0.1246 * a + 1.1329 * c - 0.0083 * e,
           -0.0182 * a - 0.1006 * c + 1.1187 * e)
    return tuple(max(0.0, x * (1 + x / 256) / (1 + x)) ** (1 / 2.4) if x > 0 else 0.0 for x in out)


def kolor_looki_katalogi() -> list[Path]:
    """Gdzie szukamy looków po nazwie: JARVO_LOOKI (katalogi rozdzielone os.pathsep), obok edytora (dystrybucja
    Wideografa) i biblioteka w repo (profiles/jarvo-wideo/scripts/looki)."""
    here = Path(__file__).resolve().parent
    out = [Path(p) for p in os.environ.get("JARVO_LOOKI", "").split(os.pathsep) if p]
    out.append(here / "looki")
    if len(here.parents) > 1:
        out.append(here.parents[1] / "profiles" / "jarvo-wideo" / "scripts" / "looki")
    return [p for p in out if p.is_dir()]


def kolor_look_plik(nazwa: str) -> Path | None:
    """Look po nazwie z biblioteki (`<nazwa>.json` przepis albo `<nazwa>.cube` tablica) albo pełna ścieżka do .json/.cube."""
    p = Path(nazwa)
    if p.suffix.lower() in (".json", ".cube") and p.is_absolute():
        return p if p.is_file() else None
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", nazwa):
        return None
    for d in kolor_looki_katalogi():
        for ext in (".json", ".cube"):
            if (d / f"{nazwa}{ext}").is_file():
                return d / f"{nazwa}{ext}"
    return None


def kolor_look_domyslne(nazwa: str) -> dict:
    """Siła i wykończenie, na które look jest zaprojektowany (pola `sila` i `wykonczenie` przepisu .json obok `grade`);
    przepis bez tych pól i tablica .cube: siła KOLOR_LOOK_SILA, bez wykończenia."""
    p = kolor_look_plik(nazwa)
    rec: dict = {}
    if p is not None and p.suffix.lower() == ".json":
        try:
            rec = json.loads(p.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            rec = {}
    wyk = (kolor_norm({"wykonczenie": rec.get("wykonczenie")}) or {}).get("wykonczenie") or {}
    return {"sila": round(_num(rec.get("sila"), 0, 1, KOLOR_LOOK_SILA), 3), "wykonczenie": wyk}


def kolor_z_lookiem(grade: dict | None, nazwa: str, sila: float | None = None) -> dict:
    """Grade z lookiem: siła podana albo z przepisu; wykończenie z przepisu wchodzi, gdy grade nie ma własnego."""
    dom = kolor_look_domyslne(nazwa)
    g = {**(grade or {}), "look": {"nazwa": nazwa, "sila": dom["sila"] if sila is None else sila}}
    if dom["wykonczenie"] and not g.get("wykonczenie"):
        g["wykonczenie"] = dom["wykonczenie"]
    return kolor_norm(g) or {}


def kolor_cube_tekst(lut: list[tuple[float, float, float]], n: int, tytul: str = "Jarvo") -> str:
    """Tablica 3D w formacie .cube (Resolve/Adobe): czerwień zmienia się najszybciej."""
    return (f'TITLE "{tytul}"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n'
            + "".join(f"{r:.6f} {g:.6f} {b:.6f}\n" for r, g, b in lut))


def kolor_cube_wczytaj(path: Path) -> tuple[int, list[tuple[float, float, float]]]:
    n, lut = 0, []
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        s = line.strip()
        if s.startswith("LUT_3D_SIZE"):
            n = int(s.split()[1])
        elif s and (s[0].isdigit() or s[0] in "-."):
            r, g, b = (float(x) for x in s.split()[:3])
            lut.append((r, g, b))
    if n < 2 or len(lut) != n ** 3:
        raise ValueError(f"{path}: zły plik .cube ({len(lut)} wierszy, rozmiar {n})")
    return n, lut


def kolor_cube_probka(n: int, lut: list[tuple[float, float, float]]):
    """Funkcja (r, g, b) → (r, g, b) z tablicy 3D, interpolacja tetrahedralna (jak lut3d interp=tetrahedral)."""
    nn, m = n * n, n - 1

    def f(r: float, g: float, b: float) -> tuple[float, float, float]:
        x, y, z = (min(1.0, max(0.0, v)) * m for v in (r, g, b))
        i, j, k = min(int(x), m - 1), min(int(y), m - 1), min(int(z), m - 1)
        fx, fy, fz = x - i, y - j, z - k
        o = i + n * j + nn * k
        c0, c7 = lut[o], lut[o + 1 + n + nn]
        if fx >= fy:
            if fy >= fz:
                a, b_, wa, wb, w0, w7 = lut[o + 1], lut[o + 1 + n], fx - fy, fy - fz, 1 - fx, fz
            elif fx >= fz:
                a, b_, wa, wb, w0, w7 = lut[o + 1], lut[o + 1 + nn], fx - fz, fz - fy, 1 - fx, fy
            else:
                a, b_, wa, wb, w0, w7 = lut[o + nn], lut[o + 1 + nn], fz - fx, fx - fy, 1 - fz, fy
        elif fz >= fy:
            a, b_, wa, wb, w0, w7 = lut[o + nn], lut[o + n + nn], fz - fy, fy - fx, 1 - fz, fx
        elif fz >= fx:
            a, b_, wa, wb, w0, w7 = lut[o + n], lut[o + n + nn], fy - fz, fz - fx, 1 - fy, fx
        else:
            a, b_, wa, wb, w0, w7 = lut[o + n], lut[o + 1 + n], fy - fx, fx - fz, 1 - fy, fz
        return tuple(w0 * c0[q] + wa * a[q] + wb * b_[q] + w7 * c7[q] for q in range(3))
    return f


def _look_fn(nazwa: str):
    """Funkcja punktowa looku (przepis .json: grade bez looku; .cube: tablica) albo None, gdy looku nie ma."""
    p = kolor_look_plik(nazwa)
    if p is None:
        return None
    st = p.stat()
    return _look_fn_plik(str(p), st.st_mtime_ns, st.st_size)


@functools.lru_cache(maxsize=32)
def _look_fn_plik(path: str, _mtime: int, _size: int):
    p = Path(path)
    if p.suffix.lower() == ".cube":
        return kolor_cube_probka(*kolor_cube_wczytaj(p))
    rec = json.loads(p.read_text(encoding="utf-8"))
    k = kolor_norm({x: v for x, v in (rec.get("grade") or {}).items() if x not in ("look", "wykonczenie")})
    return _kolor_punkt(k) or (lambda r, g, b: (r, g, b))


def _kolor_punkt(k: dict | None):
    """Część punktowa grade'u jako funkcja (r, g, b) → (r, g, b) na wartościach 0…1 po gammie Rec.709; None, gdy
    grade niczego nie zmienia. Kolejność jak u kolorystów: wejście → ekspozycja i balans (światło liniowe, miękkie
    światła) → styl i suwaki → koła CDL → krzywe → odcienie, gęstość, vibrance → look z siłą → ochrona skóry."""
    if not k:
        return None
    log = k.get("wejscie") == "log"
    t = k.get("odcien", 0) / 100
    bal = k.get("balans", (1.0, 1.0, 1.0))
    ev = 2 ** k.get("ekspozycja", 0)
    # gamma 2,4: zysk w świetle liniowym = zysk^(1/2,4) po gammie; ponad bielą miękkie światła od kolana 0,8
    zysk = [(ev * bal[0] * (1 + 0.075 * t)) ** (1 / 2.4), (ev * bal[1] * (1 - 0.15 * t)) ** (1 / 2.4),
            (ev * bal[2] * (1 + 0.075 * t)) ** (1 / 2.4)]
    lin = any(abs(z - 1) > 1e-9 for z in zysk)
    KOL = 0.8
    ramie = [(z - KOL) / (1 - KOL) for z in zysk]
    stare = kolor_tabele(k)
    mac = kolor_macierz(stare[1]) if stare and abs(stare[1] - 1) > 1e-6 else None
    sl, of, pw = k.get("swiatla", (1, 1, 1)), k.get("cienie", (0, 0, 0)), k.get("srodek", (1, 1, 1))
    cdl = any(x in k for x in ("swiatla", "cienie", "srodek"))
    kr = {c: _krzywa_tab(p) for c, p in (k.get("krzywe") or {}).items()}
    master, krr, krg, krb = kr.get("master"), kr.get("r"), kr.get("g"), kr.get("b")
    odc = [(KOLOR_ODCIENIE[x], v / 100) for x, v in (k.get("odcienie") or {}).items()]
    gest = 1 + k.get("gestosc", 0) / 100
    vib = k.get("vibrance", 0) / 100
    lk = k.get("look") if isinstance(k.get("look"), dict) else None
    look = _look_fn(lk["nazwa"]) if lk else None
    sila = lk["sila"] if lk else 0.0
    skora = k.get("skora", KOLOR_LICZBY["skora"][2])
    tworcze = cdl or kr or odc or gest != 1 or vib or look
    if not (log or lin or stare or tworcze):
        return None

    def f(r: float, g: float, b: float) -> tuple[float, float, float]:
        if log:
            r, g, b = _apple_log(r, g, b)
        if lin:
            c = [r * zysk[0], g * zysk[1], b * zysk[2]]
            for q in range(3):
                if zysk[q] > 1 and c[q] > KOL:
                    u = (c[q] - KOL) / (zysk[q] - KOL)
                    c[q] = KOL + (1 - KOL) * u * ramie[q] / (1 + (ramie[q] - 1) * u)
            r, g, b = (min(1.0, max(0.0, x)) for x in c)
        if stare:
            tab = stare[0]
            r, g, b = _odcinki(tab["r"], r), _odcinki(tab["g"], g), _odcinki(tab["b"], b)
            if mac:
                r, g, b = (min(1.0, max(0.0, w[0] * r + w[1] * g + w[2] * b)) for w in mac)
        if not tworcze:
            return r, g, b
        if cdl:                # koła CDL to korekcja (auto: kontrast, środek): skóra po nich jest punktem odniesienia
            r, g, b = (max(0.0, v * sl[q] + of[q]) ** pw[q] for q, v in enumerate((r, g, b)))
        r0, g0, b0 = r, g, b
        if master:
            r, g, b = _z_tabeli(master, r), _z_tabeli(master, g), _z_tabeli(master, b)
        if krr:
            r = _z_tabeli(krr, r)
        if krg:
            g = _z_tabeli(krg, g)
        if krb:
            b = _z_tabeli(krb, b)
        if odc:
            h, s, _ = _hsv(r, g, b)
            m = 1.0
            for srodek, v in odc:
                d = abs((h - srodek + 180) % 360 - 180)
                if d < KOLOR_ODCIEN_SZER:
                    m += v * 0.5 * (1 + math.cos(math.pi * d / KOLOR_ODCIEN_SZER))
            y = 0.2126 * r + 0.7152 * g + 0.0722 * b
            m = max(0.0, m)
            r, g, b = y + (r - y) * m, y + (g - y) * m, y + (b - y) * m
        if gest != 1:
            v = max(r, g, b)
            r, g, b = (max(0.0, v - (v - x) * gest) for x in (r, g, b))
        if vib:
            _, s, _ = _hsv(r, g, b)
            m = 1 + vib * (1 - min(1.0, s)) ** 2 * (1 - 0.5 * skora_waga(r, g, b))
            y = 0.2126 * r + 0.7152 * g + 0.0722 * b
            r, g, b = y + (r - y) * m, y + (g - y) * m, y + (b - y) * m
        if look:
            lr, lg, lb = look(min(1.0, max(0.0, r)), min(1.0, max(0.0, g)), min(1.0, max(0.0, b)))
            r, g, b = r + sila * (lr - r), g + sila * (lg - g), b + sila * (lb - b)
        if skora:
            sw = skora_waga(r0, g0, b0)
            if sw > 0:
                # skóra po krokach twórczych: odcień wraca w stronę wejścia (o `skora`), chroma rośnie najwyżej
                # o SKORA_CHROMA, jasność spada najwyżej o SKORA_JASNOSC; limity w pełni od skora 0,6, miękko po wadze
                w = skora * sw
                v = min(1.0, skora / 0.6) * min(1.0, 3 * sw)
                y = 0.2126 * r + 0.7152 * g + 0.0722 * b
                cb, cr = b - y, r - y
                y0 = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0
                cb0, cr0 = b0 - y0, r0 - y0
                d = math.atan2(cr, cb) - math.atan2(cr0, cb0)
                d = (d + math.pi) % (2 * math.pi) - math.pi
                cs, sn = math.cos(-d * w), math.sin(-d * w)
                cb, cr = cb * cs - cr * sn, cb * sn + cr * cs
                c, cmax = math.hypot(cb, cr), math.hypot(cb0, cr0) * (1 + SKORA_CHROMA)
                if c > cmax:
                    k = 1 - v * (1 - cmax / c)
                    cb, cr = cb * k, cr * k
                if y < y0 - SKORA_JASNOSC:
                    y += v * (y0 - SKORA_JASNOSC - y)
                r, b = y + cr, y + cb
                g = (y - 0.2126 * r - 0.0722 * b) / 0.7152
        return min(1.0, max(0.0, r)), min(1.0, max(0.0, g)), min(1.0, max(0.0, b))
    return f


def kolor_lut(raw: Any, n: int = KOLOR_LUT_N) -> list[tuple[float, float, float]] | None:
    """Część punktowa grade'u wypieczona do tablicy 3D n³ (kolejność .cube: czerwień najszybciej); None = grade
    niczego nie zmienia w kolorze punktu. Jedna funkcja dla eksportu edytora, podglądu i kolor.py."""
    f = _kolor_punkt(kolor_norm(raw))
    if f is None:
        return None
    s = [i / (n - 1) for i in range(n)]
    return [f(r, g, b) for b in s for g in s for r in s]


def kolor_klucz(raw: Any) -> str | None:
    """Odcisk części punktowej grade'u (z plikiem looku) albo None: nazwa tablicy w pamięci podręcznej."""
    k = kolor_norm(raw)
    if not k:
        return None
    k = {x: v for x, v in k.items() if x != "wykonczenie"}
    lk = k.get("look") if isinstance(k.get("look"), dict) else None
    p = kolor_look_plik(lk["nazwa"]) if lk else None
    znacznik = [str(p), p.stat().st_mtime_ns, p.stat().st_size] if p else None
    silnik = Path(__file__).stat().st_mtime_ns          # zmiana przepisu w kodzie = nowa tablica, bez ręcznej wersji
    return hashlib.sha256(json.dumps([KOLOR_WERSJA, silnik, k, znacznik], sort_keys=True).encode()).hexdigest()[:20]


def kolor_lut_plik(raw: Any, katalog: Path | None = None) -> Path | None:
    """Tablica .cube grade'u w pamięci podręcznej (JARVO_KOLOR_CACHE albo <tmp>/jarvo-kolor), wypiekana raz na grade.
    None = grade nic nie zmienia; nieudany zapis to ProjectError, bo film bez kolorów z edytora nie może wyjść po cichu."""
    klucz = kolor_klucz(raw)
    if klucz is None:
        return None
    d = Path(katalog or os.environ.get("JARVO_KOLOR_CACHE") or Path(tempfile.gettempdir()) / "jarvo-kolor")
    p = d / f"{klucz}.cube"
    if p.is_file():
        return p
    lut = kolor_lut(raw)
    if lut is None:
        return None
    tmp = p.with_name(f"{p.stem}.{uuid.uuid4().hex[:8]}.tmp")      # ten sam grade naraz w dwóch wątkach
    try:
        d.mkdir(parents=True, exist_ok=True)
        try:
            tmp.write_text(kolor_cube_tekst(lut, KOLOR_LUT_N, klucz), encoding="utf-8")
            tmp.replace(p)
        finally:
            tmp.unlink(missing_ok=True)
    except OSError as exc:
        raise ProjectError(f"Nie udało się zapisać kolorów filmu: {exc} / Could not save the film colours: {exc}") from exc
    return p


def kolor_lut_png(raw: Any, n: int = KOLOR_LUT_N) -> bytes:
    """Tablica grade'u jako PNG do podglądu w przeglądarce (tekstura WebGL): pasek n² × n, piksel (r + b·n, g) =
    wynik dla wejścia (r, g, b)/(n − 1), RGB 8 bit. Grade bez zmian = tablica tożsamości."""
    import struct
    import zlib
    lut = kolor_lut(raw, n)
    s = [i / (n - 1) for i in range(n)]
    lut = lut or [(r, g, b) for b in s for g in s for r in s]
    rows = []
    for g in range(n):
        row = bytearray(b"\x00")
        for b in range(n):
            for r in range(n):
                row += bytes(int(v * 255 + 0.5) for v in lut[r + n * g + n * n * b])
        rows.append(bytes(row))

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n * n, n, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))


def _sciezka_filtra(p: Path) -> str:
    """Ścieżka jako wartość opcji filtra (jak wideo_lib.sciezka_filtra): „/”, apostrofy, „C\\:” na Windows."""
    s = Path(p).as_posix() if os.name == "nt" else str(p)
    if "'" in s:
        raise ValueError(f"apostrof w ścieżce: {s}")
    return "'" + s.replace(":", "\\:") + "'"


WINIETA_ROG = 0.555        # spadek jasności w dolnym rogu = 0,555 × siła (siła 0,45 → 25%)
WINIETA_Y0 = 0.42          # środek winiety wyżej niż połowa kadru: niebo u góry ciemnieje najmniej
WINIETA_MASKA = 128        # maska liczona na 128×128 i rozciągana dwuliniowo do kadru (gładka przy każdym rozmiarze)
POSWIATA_SKALA = 4         # poświata liczona na kopii 4× mniejszej (rozmycie o dużym promieniu, wynik ±2/255)


def kolor_wykonczenie(wyk: dict | None, etykieta: str = "k", bok: int = 1080) -> str:
    """Wykończenie po tablicy (filtry przestrzenne, liczone w RGB 16 bit; `bok` = krótszy bok kadru):
    ostrość (cas albo zmiękczenie), winieta (maska eliptyczna w proporcjach kadru, środek wyżej, więc niebo ciemnieje
    najmniej; róg przy sile 0,45 traci 25%), poświata najjaśniejszych partii (duży promień, Screen, biała, liczona na
    kopii 4× mniejszej), deband mieszany z oryginałem, ziarno na jasności po lekkim rozmyciu. `etykieta` rozróżnia
    etykiety rozgałęzień, gdy w grafie jest kilka klipów."""
    w = wyk or {}
    e = etykieta
    out = []
    if w.get("ostrosc", 0) > 0:
        out.append(f"cas=strength={_f(0.6 * w['ostrosc'])}")
    elif w.get("ostrosc", 0) < 0:
        out.append(f"gblur=sigma={_f(-w['ostrosc'] * bok / 540)}")
    if w.get("winieta"):
        # filtr vignette liczy odległość względem środka kadru, więc przy przesuniętym środku dolne rogi wypadają poza
        # jego zakres i robią się czarne kliny; maska liczona wprost nie ma tego problemu
        k = WINIETA_ROG * w["winieta"]
        d = f"hypot(2*(X+0.5)/W-1,((Y+0.5)/H-{WINIETA_Y0})/{1 - WINIETA_Y0})/sqrt(2)"
        m = f"65535*(1-{_f(k)}*pow(min(1,{d}),2.5))"
        n = WINIETA_MASKA
        # maska liczona raz, z pierwszej klatki (128×128 i rozciągnięta do kadru); blend powtarza ją na każdej klatce
        out.append(f"split[{e}w0][{e}w1];[{e}w1]trim=end_frame=1,split[{e}w7][{e}w8];[{e}w7]scale={n}:{n}:flags=neighbor,"
                   f"format=gbrp16le,geq=r='{m}':g='{m}':b='{m}'[{e}w2];[{e}w2][{e}w8]scale2ref=flags=bilinear[{e}w3][{e}w4];"
                   f"[{e}w4]nullsink;[{e}w3]format=gbrp16le[{e}w5];[{e}w0]format=gbrp16le[{e}w6];"
                   f"[{e}w6][{e}w5]blend=all_mode=multiply")
    if w.get("poswiata"):
        # blend w 16 bitach przelewa się przy all_opacity < 1 (A + (B − A)·op na liczbach całkowitych), więc siłę
        # wnosi przyciemniona poświata: screen(a, op·g) = a + op·g·(1 − a), to samo co screen z kryciem op
        s, op = POSWIATA_SKALA, w["poswiata"]
        out.append(f"split[{e}p0][{e}p1];[{e}p1]colorlevels=rimin=0.75:gimin=0.75:bimin=0.75,scale=iw/{s}:ih/{s}:flags=area,"
                   f"format=gbrp16le,gblur=sigma={_f(bok / 16 / s)},colorchannelmixer=rr={_f(op)}:gg={_f(op)}:bb={_f(op)}"
                   f"[{e}p2];[{e}p2][{e}p0]scale2ref=flags=bilinear[{e}p3][{e}p4];"
                   f"[{e}p3]format=gbrp16le[{e}p5];[{e}p4]format=gbrp16le[{e}p6];[{e}p6][{e}p5]blend=all_mode=screen")
    if w.get("deband"):
        op = w["deband"]
        out.append(f"split[{e}d0][{e}d1];[{e}d1]deband=1thr=0.015:2thr=0.015:3thr=0.015:range=16:blur=1,format=gbrp16le[{e}d2];"
                   f"[{e}d0]format=gbrp16le[{e}d3];[{e}d3][{e}d2]mix=inputs=2:weights='{_f(1 - op)} {_f(op)}'")
    if w.get("ziarno"):
        out.append(f"gblur=sigma=0.4,format=yuv444p16le,noise=c0s={max(1, round(w['ziarno'] * 14))}:c0f=t")
    return ",".join(out)


def kolor_filter(raw: Any, etykieta: str = "k", bok: int = 1080) -> str:
    """Filtry FFmpeg grade'u klipu: RGB 16 bit, tablica 3D (lut3d, tetrahedralnie) i wykończenie; "" = bez korekty.
    Ten sam łańcuch dla eksportu edytora, projekt.py i kolor.py (jeden tor koloru)."""
    k = kolor_norm(raw)
    if not k:
        return ""
    lut = kolor_lut_plik(k)
    wyk = kolor_wykonczenie(k.get("wykonczenie"), etykieta, bok)
    if not lut and not wyk:
        return ""
    return ",".join(x for x in ("format=gbrp16le", lut and f"lut3d=file={_sciezka_filtra(lut)}:interp=tetrahedral",
                                 wyk) if x)


def kolor_wejscie(raw: Any, sdr: str) -> str:
    """Łańcuch wejścia klipu: probe (`sdr`, HDR → zwykły obraz) poprawiony polem `wejscie` grade'u: rec709 i log
    bez przeliczenia, hlg i pq z przeliczeniem także bez znaczników w pliku."""
    w = (kolor_norm(raw) or {}).get("wejscie")
    if w in ("rec709", "log"):
        return ""
    if w in ("hlg", "pq") and not sdr:
        return sdr_filter({"rodzaj": w, "tonemap": True, "trc": "arib-std-b67" if w == "hlg" else "smpte2084",
                           "prim": "bt2020", "mat": "bt2020nc", "range": "tv", "uwaga": None})
    return sdr


def kolor_lancuch(raw: Any, sdr: str, bok: int = 1080, etykieta: str = "k") -> str:
    """Wejście klipu (HDR → zwykły obraz, kolor_wejscie) i grade (kolor_filter) jako jeden łańcuch, dla eksportu,
    kolor.py i scopes; z gradem przeliczenie HDR kończy się na 16 bitach, nie na 8."""
    hd = kolor_wejscie(raw, sdr)
    kol = kolor_filter(raw, etykieta, bok)
    if kol and hd:
        hd = sdr_16bit(hd)
    return ",".join(x for x in (hd, kol) if x)


def kolor_scopes_vf(raw: Any, sdr: str = "") -> str:
    """Graf filtrów jednej klatki → PNG 1280×720: klatka 640×360 po grade, waveform jasności, parade RGB
    i wektoroskop (oś Cb w prawo, Cr w górę; linia skóry 123°) w siatce 2×2."""
    g = kolor_lancuch(raw, sdr, 360)
    return (f"scale=-2:360:flags=area{',' + g if g else ''},format=gbrp,split=4[o][a][b][c];"
            "[o]scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2[o2];"
            "[a]format=yuv444p,waveform=components=1:graticule=green:flags=numbers+dots:intensity=0.2,scale=640:360[w];"
            "[b]waveform=display=parade:components=7:graticule=green:flags=numbers:intensity=0.2:bgopacity=0,"
            "scale=640:360[p];"
            "[c]format=yuv444p,vectorscope=mode=color3:graticule=color:flags=name,scale=360:360,"
            "pad=640:360:140:0[v];[o2][w][p][v]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0")


def kolor_pomiar_cmd(src: Path, a: float, b: float, ffmpeg: str = "ffmpeg", sdr: str = "") -> list[str]:
    """Pomiar klatek klipu pod „Auto” (signalstats na ~12 klatkach, zdjęcie: jedna klatka); wynik w stderr,
    czyta go kolor_z_pomiaru. `sdr` (probe) = film HDR: mierzymy obraz po przeliczeniu, jak w eksporcie."""
    if media_kind(Path(src)) == "image":
        return [ffmpeg, "-nostdin", "-hide_banner", "-nostats", "-loglevel", "info", "-i", str(src),
                "-vf", "scale=320:-2,signalstats,metadata=print", "-frames:v", "1", "-f", "null", "-"]
    d = max(0.1, b - a)
    return [ffmpeg, "-nostdin", "-hide_banner", "-nostats", "-loglevel", "info", "-ss", _f(a), "-t", _f(d), "-i", str(src),
            "-vf", f"fps={min(4.0, max(0.5, 12 / d)):.3f},scale=320:-2,{sdr + ',' if sdr else ''}signalstats,metadata=print",
            "-an", "-f", "null", "-"]


def kolor_z_pomiaru(log: str) -> dict | None:
    """„Auto” za video-use (auto_grade): tylko korekta niedoświetlenia, płaskiego obrazu i wyblakłych barw, bez
    przesunięcia barwy i najwyżej ±30 na suwaku („czysto, nie stylizowane”). Średnie Y i nasycenia z signalstats."""
    v: dict[str, list[float]] = {k: [] for k in ("YAVG", "YLOW", "YHIGH", "SATAVG")}
    for m in re.finditer(r"lavfi\.signalstats\.(YAVG|YLOW|YHIGH|SATAVG)=([\d.]+)", log):
        v[m.group(1)].append(float(m.group(2)))
    if not all(v.values()):
        return None
    sr = {k: sum(x) / len(x) for k, x in v.items()}
    y, zakres, sat = (sr["YAVG"] - 16) / 219, (sr["YHIGH"] - sr["YLOW"]) / 219, sr["SATAVG"]
    jas = min(30, round((0.45 - y) / 0.2 * 100)) if y < 0.40 else max(-15, round((0.58 - y) / 0.2 * 100)) if y > 0.62 else 0
    kon = min(30, round((0.62 / max(zakres, 0.2) - 1) / 0.35 * 100)) if zakres < 0.55 else 0
    nas = 15 if sat < 14 else -10 if sat > 55 else 0
    kol = {"brightness": jas, "contrast": kon, "saturation": nas}
    return {"color": kolor_norm(kol), "pomiar": {"jasnosc": round(y, 3), "rozpietosc": round(zakres, 3), "nasycenie": round(sat, 1)}}


# Czysty głos klipu albo audio („voice”: lekki | sredni | mocny). Za kajisho5/ffmpeg-skill (MIT, audio.py VOICE_LEVELS:
# highpass 80 Hz, de-esser, afftdn, kompresor, w mocnym drugi stopień i limiter), poprawione naszym pomiarem na polskiej
# mowie z szumem wentylatora (tło −47 dB, mowa −19 dB): ich stałe afftdn=nf=-25 ze śledzeniem tła (tn=1) ściszało tło
# o ~3 dB, a kompresory z podbiciem podnosiły je z powrotem (mocny: pauzy GŁOŚNIEJSZE niż w nagraniu). U nas próg
# odszumiania z tła nagrania (nf = tło + 6 dB, mocny + 12 dB: mowa bez szkody, falkowe afwtdn ją psuło) i ekspander
# (agate z ograniczonym zasięgiem, próg tło + 6 dB) przed kompresorem: pauzy ciszej o ~10 dB (średni, mowa +2 dB)
# i ~15 dB (mocny, ta sama głośność, mowa równiejsza), lekki bez zmian tła. afftdn opóźnia dźwięk o 25 ms: eksport
# daje głosowi osobne wejście z zapasem przed klipem (GLOS_ZAPAS) i ścina opóźnienie, więc usta zgadzają się
# z obrazem, a podział klipu (zbliżenie) nie ma dziury.
GLOS = ("lekki", "sredni", "mocny")
GLOS_ZAPAS = 1.0          # s materiału przed klipem: odszumianie i kompresor wchodzą w klip rozpędzone
GLOS_OPOZNIENIE = 0.025   # opóźnienie afftdn (okno 25 ms, niezależnie od próbkowania)
GLOS_TLO = -50.0          # tło (dB RMS), gdy pomiaru brak: telefon w cichym pokoju
SZUM_OKNO = 0.05          # okno pomiaru tła (s); tło = najcichsze 10% okien z dźwiękiem
SZUM_MAX = 600.0          # najwyżej tyle sekund źródła mierzymy (tło to cecha nagrania, nie klipu)


def glos_norm(raw: Any) -> str | None:
    return raw if raw in GLOS else None


def glos_filter(poziom: str | None, tlo: float | None = None) -> str:
    """Łańcuch czystego głosu dla poziomu; `tlo` = zmierzone tło źródła w dB (szum_z_logu), None = GLOS_TLO."""
    if poziom not in GLOS:
        return ""
    if poziom == "lekki":                       # dobry pokój: dudnienie i wyrównanie, szum i syczenie bez zmian
        return "highpass=f=80,acompressor=threshold=-18dB:ratio=2:attack=5:release=80:makeup=1.4"
    t = GLOS_TLO if tlo is None else tlo
    nf = lambda o: max(-80, min(-20, round(t + o)))       # noqa: E731  (zakres afftdn)
    prog = f"{10 ** ((t + 6) / 20):.5f}"                  # ekspander: wszystko ciszej niż tło + 6 dB to pauza
    c1 = "acompressor=threshold=-18dB:ratio=3:attack=5:release=80:makeup=2"
    if poziom == "sredni":
        return (f"highpass=f=80,deesser=i=0.4,afftdn=nr=20:nf={nf(6)},"
                f"agate=threshold={prog}:ratio=2:range=0.35:attack=5:release=250,{c1}")
    return (f"highpass=f=80,deesser=i=0.4,afftdn=nr=25:nf={nf(12)},"      # telefon, laptop: szczyty do −1 dBFS
            f"agate=threshold={prog}:ratio=3:range=0.18:attack=5:release=250,{c1},deesser=i=0.6,"
            "acompressor=threshold=-24dB:ratio=4:attack=5:release=120:makeup=3,alimiter=limit=0.891251:level=disabled")


def glos_opoznienie(poziom: str | None) -> float:
    return GLOS_OPOZNIENIE if poziom in ("sredni", "mocny") else 0.0


def glos_auto(tlo: float | None) -> str:
    """Poziom z samego tła nagrania: cicho → lekki, zwykły pokój → średni, głośne tło → mocny."""
    return "sredni" if tlo is None else "lekki" if tlo <= -60 else "mocny" if tlo > -42 else "sredni"


def szum_cmd(src: Path, ffmpeg: str = "ffmpeg", a: float = 0.0, d: float = SZUM_MAX) -> list[str]:
    """Pomiar tła nagrania: RMS w oknach 50 ms po tym samym highpass co łańcuch głosu (wynik w stderr)."""
    n = round(48000 * SZUM_OKNO)
    return [ffmpeg, "-nostdin", "-hide_banner", "-nostats", "-loglevel", "info", "-ss", _f(max(0.0, a)),
            "-t", _f(min(SZUM_MAX, max(0.5, d))), "-i", str(src), "-vn", "-map", "0:a:0",
            "-af", f"aresample=48000,highpass=f=80,asetnsamples=n={n}:p=0,astats=metadata=1:reset=1:measure_perchannel=none"
            ":measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level", "-f", "null", "-"]


def szum_z_logu(log: str) -> float | None:
    """Tło (dB RMS) z wyniku szum_cmd: 10. percentyl okien z dźwiękiem (cyfrowa cisza odpada); None = za mało okien."""
    v = sorted(float(x) for x in re.findall(r"lavfi\.astats\.Overall\.RMS_level=(-?\d+(?:\.\d+)?)", log) if float(x) > -90)
    return round(v[len(v) // 10], 1) if len(v) >= 10 else None


def szum_zakresy(p: dict) -> dict[str, tuple[float, float]]:
    """Źródła z głosem średnim albo mocnym (znormalizowany projekt) → (od, długość) pomiaru tła: obszar ich klipów
    i audio z zapasem 30 s, najwyżej SZUM_MAX. Jeden pomiar na plik, wynik do build_command(szum=...)."""
    zak: dict[str, list[float]] = {}
    for x in [*p["clips"], *p["audio"]]:
        if glos_opoznienie(x.get("voice")):
            z = zak.setdefault(str(x["src"]), [x["in"], x["out"]])
            z[0], z[1] = min(z[0], x["in"]), max(z[1], x["out"])
    return {s: (max(0.0, a - 30), min(SZUM_MAX, b - max(0.0, a - 30) + 30)) for s, (a, b) in zak.items()}


def glos_wejscie(od: float, dl: float, poziom: str | None, tlo: float | None) -> tuple[list[str], str]:
    """Osobne wejście dźwięku z zapasem przed `od` i łańcuch: głos, ścięcie zapasu i opóźnienia afftdn.
    Zwraca (argumenty wejścia, filtr po asetpts) dla odcinka źródła od `od` długości `dl`."""
    z = min(GLOS_ZAPAS, max(0.0, od))
    lat = glos_opoznienie(poziom)
    return (["-ss", _f(od - z), "-t", _f(dl + z + lat + 0.05)],
            f"{glos_filter(poziom, tlo)},atrim=start={_f(z + lat)},asetpts=PTS-STARTPTS")


def glos_probka_cmd(src: Path, a: float, d: float, poziom: str | None, tlo: float | None, out: Path,
                    ffmpeg: str = "ffmpeg") -> list[str]:
    """Kawałek dźwięku klipu po czyszczeniu głosu (odsłuch w edytorze przed eksportem). MP3, bo gra w każdej
    przeglądarce (Chromium bez kodeków własnościowych nie odtwarza AAC)."""
    wej, ch = glos_wejscie(a, d, poziom, tlo)
    return [ffmpeg, "-nostdin", "-hide_banner", "-y", "-loglevel", "error", *wej, "-i", str(src), "-vn", "-map", "0:a:0",
            "-af", f"asetpts=PTS-STARTPTS,{ch},atrim=duration={_f(d)}", "-c:a", "libmp3lame", "-b:a", "160k", str(out)]


def blur_filter(W: int, H: int, i: int) -> str:
    """„Rozmyte tło”: całe ujęcie na środku, pod nim to samo ujęcie pokrywające kadr, rozmyte i lekko przyciemnione
    (jak `film.py --tryb rozmyte`; podgląd: blurBg w przeglądarce). Etykiety z numerem klipu: jeden graf na eksport.
    Promień rośnie z kadrem (24 px przy 1080), bo boxblur odrzuca promień większy niż ćwierć krótszego boku."""
    r = max(2, round(min(W, H) * 0.022))
    return (f"split[bg{i}][fg{i}];[bg{i}]scale={W}:{H}:force_original_aspect_ratio=increase,crop={W}:{H},"
            f"boxblur={r}:2,eq=brightness=-0.08[bb{i}];[fg{i}]scale={W}:{H}:force_original_aspect_ratio=decrease[ff{i}];"
            f"[bb{i}][ff{i}]overlay=(W-w)/2:(H-h)/2")


def rozmycie_przejscia(i: int, L: float, F: int, smax: float, glowa: float, ogon: float) -> str:
    """Przejście „rozmycie” na odcinku klipu i (długość L): σ rośnie liniowo do pełnego `smax` na końcu (ogon = długość
    przejścia za klipem) i maleje od pełnego na początku (głowa = przejście przed klipem); przenikanie robi xfade.
    Krok co klatkę przez sendcmd, a poza oknami gblur jest wyłączony (enable). Podgląd: CSS blur w przejscieStyl."""
    cmds, okna = [], []
    if glowa:
        n = max(1, round(glowa * F))
        cmds += [(k / F, smax * (1 - k / n)) for k in range(n + 1)]
        okna.append(f"between(t,0,{_f(glowa)})")
    if ogon:
        n, t0 = max(1, round(ogon * F)), L - ogon
        cmds += [(t0 + k / F, smax * k / n) for k in range(n + 1)]
        okna.append(f"between(t,{_f(t0)},{_f(L + 1)})")
    lista = ";".join(f"{t:.4f} gblur@pb{i} sigma {s:.2f}" for t, s in cmds)
    return f",sendcmd=c='{lista}',gblur@pb{i}=sigma=0:enable='{'+'.join(okna)}'"


def maska_dir(video: Path) -> Path:
    """Sylwetki osoby do typografii „za osobą” (Wideograf: maska.py klatki): `<film>.maska/` obok filmu."""
    return video.with_name(f"{video.stem}.maska")


def _k3(x: Any, d: float) -> str:
    try:
        return f"{float(x if x is not None else d):.3f}"
    except (TypeError, ValueError):
        return f"{d:.3f}"


def maska_klucz(p: dict) -> str:
    """Klucz osi dla sylwetek: klipy (plik, przycięcie, tempo, kadr) i kadr. Inna oś = inne klatki, sylwetki nie
    pasują. Ten sam napis liczy edytor HQ (maskaKlucz w 48-typografia.js), więc podgląd wie, czy maska jest aktualna."""
    parts = []
    for c in p.get("clips") or []:
        fit = c.get("fit") if c.get("fit") in ("cover", "blur") else "contain"
        kadr = f",{_k3(c.get('fx'), 0.5)},{_k3(c.get('fy'), 0.5)},{_k3(c.get('zoom'), 1)}" if fit == "cover" else ""
        parts.append(f"{c.get('src')}|{_k3(c.get('in'), 0)}|{_k3(c.get('out'), 0)}|{_k3(c.get('speed'), 1)}|{fit}{kadr}")
    cv = p.get("canvas") or {}
    return ";".join(parts) + f"#{int(cv.get('w') or 0)}x{int(cv.get('h') or 0)}@{_k3(cv.get('fps'), 30)}"


def maska_indeks(video: Path, raw: dict) -> dict | None:
    """indeks.json sylwetek, gdy pasuje do osi projektu `raw` (klucz i fps), inaczej None."""
    try:
        idx = json.loads((maska_dir(video) / "indeks.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    cv = raw.get("canvas") or {}
    if not isinstance(idx, dict) or idx.get("klucz") != maska_klucz(raw) or _k3(idx.get("fps"), 0) != _k3(cv.get("fps"), 30):
        return None
    return idx


def maska_concat(video: Path, raw: dict, p: dict, tmpdir: Path) -> Path | None:
    """Warstwa sylwetek pod eksport (lista concat jak typo_concat): klatki bloków z częścią „za osobą” (warstwa „tyl”,
    efekt, słowo z głębią za osobą), które mają sylwetkę; reszta przezroczysta. Brak takich bloków albo nieaktualna
    maska = None (napis zostaje w całości widoczny)."""
    tyl = [b for b in (p.get("typo") or {}).get("bloki", []) if "tyl" in typo_warstwy(b)]
    idx = maska_indeks(video, raw) if tyl else None
    if not idx:
        return None
    F, d = float(p["canvas"]["fps"]), maska_dir(video)
    jest = {int(k) for k in idx.get("klatki") or [] if isinstance(k, int)}
    n = max(1, round(p["duration"] * F))
    w = [False] * n
    for b in tyl:
        for k in range(max(0, int(b["start"] * F)), min(n, int(round(b["end"] * F)) + 1)):
            w[k] = k in jest and (d / f"k{k:06d}.png").is_file()
    if not any(w):
        return None
    segs: list[tuple[float, Path | None]] = []
    for k, on in enumerate(w):
        png = d / f"k{k:06d}.png" if on else None
        if segs and png is None and segs[-1][1] is None:
            segs[-1] = (segs[-1][0] + 1 / F, None)
        else:
            segs.append((1 / F, png))
    blank = blank_png(tmpdir / "maska-pusta.png", int(idx.get("w") or 32), int(idx.get("h") or 32))
    return typo_concat(segs, blank, tmpdir / "maska.ffconcat")


def xfade_graph(tr: list[dict | None], dlug: list[float], F: int) -> list[str]:
    """Łączenie odcinków [v{i}][a{i}] o długościach `dlug`: klipy bez przejścia między sobą sklejone (concat), grupy
    nałożone przejściem (xfade obrazu, acrossfade dźwięku) o długość przejścia; wynik [vc][ac]."""
    grupy: list[list[int]] = [[0]]
    for i in range(1, len(dlug)):
        if tr[i - 1]:
            grupy.append([i])
        else:
            grupy[-1].append(i)
    graph: list[str] = []
    cur: tuple[str, str] | None = None
    cur_len = 0.0
    for g, idx in enumerate(grupy):
        if len(idx) == 1:
            lv, la = f"v{idx[0]}", f"a{idx[0]}"
        else:
            graph.append(f"{''.join(f'[v{i}][a{i}]' for i in idx)}concat=n={len(idx)}:v=1:a=1[gq{g}][ga{g}]")
            graph.append(f"[gq{g}]fps={F}[gv{g}]")
            lv, la = f"gv{g}", f"ga{g}"
        glen = sum(dlug[i] for i in idx)
        if cur is None:
            cur, cur_len = (lv, la), glen
            continue
        t = tr[idx[0] - 1]
        ov, oa = ("vc", "ac") if g == len(grupy) - 1 else (f"xv{g}", f"xa{g}")
        graph.append(f"[{cur[0]}][{lv}]xfade=transition={'fade' if t['type'] == 'blur' else t['type']}:"
                     f"duration={_f(t['d'])}:offset={_f(cur_len - t['d'])}[{ov}]")
        graph.append(f"[{cur[1]}][{la}]acrossfade=d={_f(t['d'])}:c1=tri:c2=tri[{oa}]")
        cur, cur_len = (ov, oa), cur_len + glen - t["d"]
    return graph


# ------------------------------------------------------------------ koder H.264
# Wspólny z Wideografem (wideo_lib bierze ten moduł jako `ed`): eksport edytora, projekt.py i skrypty filmów.

# RAM 8 GB: x264 domyślnie bierze wątki i bufory lookahead ze wszystkich rdzeni (~0,65 GB samego kodera
# przy 1080×1920, a z filtrami ~0,9 GB). 2 wątki + lookahead 10 ≈ 0,3 GB kodera; jakość przy CRF 19–20 bez różnicy.
# Więcej rdzeni i RAM-u: JARVO_WIDEO_WATKI=4.
THREADS = os.environ.get("JARVO_WIDEO_WATKI", "2")
ENC_LIMITS = ["-threads", THREADS, "-filter_threads", "2", "-x264-params", "rc-lookahead=10"]
# Karta graficzna (VA-API, h264_vaapi; zmierzone na Intelu Gen9) koduje H.264 bez rdzeni procesora potrzebnych
# agentom. auto: karta, gdy próbne kodowanie na niej przechodzi (raz na proces); bez niej (komputer bez karty Intela,
# Windows, macOS, komputer bez GPU) x264 z dotychczasowymi ustawieniami. JARVO_WIDEO_KODER=cpu albo vaapi wymusza.
KODER_ENV = "JARVO_WIDEO_KODER"
KODERY = ("auto", "vaapi", "cpu")
KARTA_DOMYSLNA = "/dev/dri/renderD128"
VAAPI_KONIEC = "format=nv12,hwupload"    # klatki 4:2:0 (NV12 = yuv420p w innym układzie) do pamięci karty
# qp karty = crf x264 + przesunięcie presetu x264, z pomiaru na dwóch prawdziwych filmach (tabela w README Wideografa):
# medium: najwyższy qp z VMAF nie niższym niż x264 (±0,1) na obu; veryfast (sceny przed montażem, eksport edytora)
# qp o 1 niżej od takiego progu; szkic (ultrafast) qp = crf, bo jakość szkicu może być niższa.
VAAPI_QP_PLUS = {"medium": 2, "veryfast": 4, "ultrafast": 0}
# Przepływność dla platform (film znanego wymiaru, koder_wideo(…, wymiar=)): stały qp karty dawał 1,3…3,6 Mb/s dla
# 1080×1920 (gadająca głowa, morze), a platformy przyjmują 8…12 Mb/s i i tak kodują od nowa, więc karta dostaje cel
# 10 Mb/s dla 1080p (VBR, szczyt 12), mniejsze kadry mniej (pole^0,75: 720p 5,4), x264 zostaje przy crf ze szczytem.
PRZEPLYWNOSC_1080 = (10.0, 12.0)          # Mb/s: cel i szczyt dla 1920×1080 (i 1080×1920)


def przeplywnosc(w: int, h: int) -> tuple[float, float]:
    """(cel, szczyt) w Mb/s dla kadru w×h: 1080p 10 i 12, skala pole^0,75, najmniej 2, najwięcej 40."""
    k = (max(1, w * h) / (1920 * 1080)) ** 0.75
    return tuple(round(min(40.0, max(2.0, v * k)), 1) for v in PRZEPLYWNOSC_1080)


class Koder(NamedTuple):
    """Koder H.264 jednego polecenia ffmpeg: `wejscie` przed pierwszym -i (urządzenie karty), `obraz(łańcuch)` zamyka
    łańcuch filtrów obrazu (karta: klatki do jej pamięci), `wyjscie` po filtrach (kodek, jakość, piksele).
    NamedTuple, nie dataclass: HQ i testy ładują edytor z pliku, nie zawsze jako moduł w sys.modules."""
    rodzaj: str                                       # "vaapi" | "cpu"
    wejscie: list[str]
    wyjscie: list[str]
    koniec: str = ""

    def obraz(self, lancuch: str = "") -> str:
        return ",".join(x for x in (lancuch, self.koniec) if x)


def vaapi_qp(crf: int, preset: str) -> int:
    """Stały qp karty o jakości x264 `-preset preset -crf crf` (VAAPI_QP_PLUS)."""
    return crf + VAAPI_QP_PLUS[preset]


def _vaapi_wyjscie(crf: int, preset: str, limity: bool, wymiar: tuple[int, int] | None = None) -> list[str]:
    if wymiar and preset != "ultrafast":
        cel, szczyt = przeplywnosc(*wymiar)
        rc = ["-rc_mode", "VBR", "-b:v", f"{cel:g}M", "-maxrate", f"{szczyt:g}M", "-bufsize", f"{2 * szczyt:g}M"]
    else:
        rc = ["-rc_mode", "CQP", "-qp", str(vaapi_qp(crf, preset))]
    return ["-c:v", "h264_vaapi", *rc, *(["-filter_threads", "2"] if limity else [])]


def karty_vaapi() -> list[str]:
    d = Path("/dev/dri")
    return sorted(str(p) for p in d.glob("renderD*")) if d.is_dir() else []


@functools.lru_cache(maxsize=1)
def karta_vaapi() -> str | None:
    """Pierwsza karta, na której h264_vaapi naprawdę koduje (kilka klatek 64×64 z ustawieniami koder_wideo), albo None.
    Raz na proces. Sam plik urządzenia nie wystarcza: brak sterownika, karta bez kodera H.264, ffmpeg bez VA-API."""
    ffmpeg = shutil.which("ffmpeg")
    for karta in karty_vaapi() if ffmpeg else []:
        try:
            r = subprocess.run([ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-vaapi_device", karta,
                                "-f", "lavfi", "-i", "color=c=black:s=64x64:r=30:d=0.1", "-vf", VAAPI_KONIEC,
                                *_vaapi_wyjscie(18, "medium", True, (1080, 1920)), "-f", "null", "-"],
                               capture_output=True, timeout=30)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0:
            return karta
    return None


def koder_wideo(crf: int, preset: str = "medium", limity: bool = True, wymiar: tuple[int, int] | None = None) -> Koder:
    """H.264 o jakości x264 `-preset preset -crf crf`: h264_vaapi na karcie graficznej albo libx264 z tymi
    ustawieniami (dotychczasowe kodowanie). `limity`: wątki x264 i lookahead z ENC_LIMITS. Wybór: JARVO_WIDEO_KODER.
    `wymiar` (w, h) = film dla platform: karta koduje z przepływnością przeplywnosc(w, h) (VBR), x264 dostaje jej
    szczyt jako limit (crf bez zmian); szkic (ultrafast) i wymiar None zostają przy stałym qp."""
    tryb = (os.environ.get(KODER_ENV) or "auto").strip().lower()
    if tryb not in KODERY:
        raise SystemExit(f"{KODER_ENV}={tryb!r}: dozwolone {' | '.join(KODERY)}")
    karta = (karta_vaapi() if tryb == "auto" else
             (karty_vaapi() or [KARTA_DOMYSLNA])[0] if tryb == "vaapi" else None)
    if karta:
        return Koder("vaapi", ["-vaapi_device", karta], _vaapi_wyjscie(crf, preset, limity, wymiar), VAAPI_KONIEC)
    szczyt = przeplywnosc(*wymiar)[1] if wymiar and preset != "ultrafast" else 0
    return Koder("cpu", [], ["-c:v", "libx264", "-preset", preset, "-crf", str(crf), "-pix_fmt", "yuv420p",
                             *(["-maxrate", f"{szczyt:g}M", "-bufsize", f"{2 * szczyt:g}M"] if szczyt else []),
                             *(ENC_LIMITS if limity else [])])


def build_command(p: dict, has_audio: dict, text_pngs: list[Path], out: Path,
                  ffmpeg: str = "ffmpeg", karaoke: Path | None = None, typo: dict | None = None,
                  maska: Path | None = None, sdr: dict | None = None, szum: dict | None = None) -> list[str]:
    """Argumenty ffmpeg dla znormalizowanego projektu. `has_audio[src] -> bool` z ffprobe.
    `sdr[src]` = łańcuch HDR → zwykły obraz z probe() (film HDR z telefonu); stoi za kadrem, przed korekcją koloru.
    `szum[src]` = tło nagrania w dB (szum_z_logu) pod czysty głos („voice”); brak = GLOS_TLO.
    `typo` = {"tyl": lista concat, "przod": lista concat}: warstwy typografii (z typo_concat) pod tekstami.
    `maska` = lista concat sylwetek (maska_concat): osoba z filmu wraca nad warstwę „tyl”, więc napis jest za nią.
    Wirtualna kamera typografii (`p["typo"]["kamera"]`, kamera_filter) przesuwa film i sylwetkę tym samym ruchem."""
    W, H, F = p["canvas"]["w"], p["canvas"]["h"], p["canvas"]["fps"]
    kod = koder_wideo(20, "veryfast", limity=False, wymiar=(W, H))
    args = [ffmpeg, "-nostdin", "-hide_banner", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats",
            *kod.wejscie]
    graph: list[str] = []
    n = 0
    seg_labels = []
    # przejście na środku cięcia: odcinek klipu jest dłuższy o połowę przejścia przed nim (pre) i za nim (post),
    # a xfade nakłada sąsiednie odcinki o całe przejście, więc film trwa tyle samo co bez przejść
    tr = p.get("przejscia") or [None] * len(p["clips"])
    jest_tr = any(tr)
    smax = max(2, round(min(W, H) / ROZMYCIE_PRZEJSCIA))
    dlug: list[float] = []
    mowa_klipow = False                # dźwięk klipów gra (mowa: klucz ściszania muzyki)
    for i, c in enumerate(p["clips"]):
        sp = c["speed"]
        pre = tr[i - 1]["d"] / 2 if i and tr[i - 1] else 0.0
        post = tr[i]["d"] / 2 if tr[i] else 0.0
        L = (c["out"] - c["in"]) / sp + pre + post
        dlug.append(L)
        brak = 0.0                     # materiału przed klipem za mało na połowę przejścia: pierwsza klatka stoi
        if c["kind"] == "image":
            args += ["-loop", "1", "-framerate", str(F), "-t", _f(L), "-i", str(c["src"])]
        else:
            od = c["in"] - pre * sp
            brak, od = max(0.0, -od / sp), max(0.0, od)
            args += ["-ss", _f(od), "-t", _f(c["out"] + post * sp - od), "-i", str(c["src"])]
        vi = n; n += 1
        fit = (cover_filter(W, H, c) if c["fit"] == "cover" else blur_filter(W, H, i) if c["fit"] == "blur"
               else f"scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2:color=black")
        glowa = tr[i - 1]["d"] if i and tr[i - 1] and tr[i - 1]["type"] == "blur" else 0.0
        ogon = tr[i]["d"] if tr[i] and tr[i]["type"] == "blur" else 0.0
        # grade po kadrze (obejmuje też rozmyte tło, jak w podglądzie); HDR przeliczony do 16 bit, nie do 8
        kol = kolor_lancuch(c.get("color"), (sdr or {}).get(str(c["src"])) or "" if c["kind"] == "video" else "",
                            min(W, H), f"k{i}")
        graph.append(f"[{vi}:v]setpts=(PTS-STARTPTS)/{_f(sp)},fps={F},{fit}"
                     f"{',' + kol if kol else ''},setsar=1,format=yuv420p,"
                     + (f"tpad=start_mode=clone:start_duration={_f(brak)}," if brak > 1e-4 else "")
                     + f"tpad=stop_mode=clone:stop_duration={_f(post + 1)},trim=duration={_f(L)},setpts=PTS-STARTPTS"
                     + (rozmycie_przejscia(i, L, F, smax, glowa, ogon) if glowa or ogon else "")
                     + (f",fps={F}" if jest_tr else "") + f"[v{i}]")    # xfade chce stałej liczby klatek
        if c["kind"] == "video" and not c["muted"] and has_audio.get(str(c["src"])) and c["volume"] > 0:
            ai, glos, mowa_klipow = vi, "", True
            if c.get("voice"):              # czysty głos: osobne wejście dźwięku z zapasem (glos_wejscie)
                wej, glos = glos_wejscie(max(0.0, c["in"] - pre * sp), c["out"] + post * sp - max(0.0, c["in"] - pre * sp),
                                         c["voice"], (szum or {}).get(str(c["src"])))
                args += [*wej, "-i", str(c["src"])]
                ai = n; n += 1
            chain = ",".join(x for x in ("asetpts=PTS-STARTPTS", glos, _atempo(sp),
                                         f"volume={_f(c['volume'])}" if c["volume"] != 1 else "") if x)
            graph.append(f"[{ai}:a]{chain},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,"
                         + (f"adelay={round(brak * 1000)}:all=1," if brak > 1e-4 else "")
                         + f"apad,atrim=duration={_f(L)},asetpts=PTS-STARTPTS"
                         # cięcie bez przejścia i bez zaniku dostaje mikro-wyciszenie (przejście ma acrossfade);
                         # podział ciągłego materiału nie jest cięciem dźwięku, więc zostaje bez wyciszenia
                         + (f",{zan}" if (zan := afade(c.get("fade_in", 0) or (0 if pre or (i and ciagly(p["clips"][i - 1], c))
                                                                                else ciche_ciecie(L - pre - post)),
                                                       c.get("fade_out", 0) or (0 if post or ciagly(c, (p["clips"][i + 1:] or [None])[0])
                                                                                 else ciche_ciecie(L - pre - post)),
                                                       pre, L - pre - post)) else "")
                         + f"[a{i}]")
        else:
            graph.append(f"anullsrc=r=48000:cl=stereo,atrim=duration={_f(L)},aformat=sample_fmts=fltp[a{i}]")
        seg_labels.append(f"[v{i}][a{i}]")
    if not jest_tr:
        graph.append(f"{''.join(seg_labels)}concat=n={len(p['clips'])}:v=1:a=1[vc][ac]")
    else:
        graph += xfade_graph(tr, dlug, F)

    vlast, osoba = "vc", None
    kam = kamera_filter(p.get("typo") or {}, F)     # wirtualna kamera typografii: film (i osoba) na głębokości z = 1
    if kam:
        graph.append(f"[vc]{kam}[vkam]")
        vlast = "vkam"
    if maska and (typo or {}).get("tyl"):
        graph.append(f"[{vlast}]split[vcm][vco]")  # kopia klatki: z niej wycinamy osobę według sylwetki
        vlast, osoba = "vcm", "vco"
    # Warstwy z listy concat (typografia, maska, karaoke): długi odcinek to jedna klatka, którą `fps` powtarza od razu
    # (np. 3 s × 60 kl.). Konwersja formatu stoi więc PRZED `fps`, a nakładka ma ten sam format (yuv420): powtórzenie
    # to odwołanie do tej samej klatki. Konwersja za `fps` robiła z każdego powtórzenia pełną klatkę w pamięci
    # (4K z iPhone'a: ponad 4,5 GB i zabity ffmpeg; na długim filmie pamięć rosła z czasem pustego odcinka).
    for warstwa in ("tyl", "przod"):       # typografia: najpierw warstwa „za osobą”, potem przednia
        lista = (typo or {}).get(warstwa)
        if not lista:
            continue
        args += ["-reinit_filter", "0", "-f", "concat", "-safe", "0", "-i", str(lista)]
        yi = n; n += 1
        graph.append(f"[{yi}:v]format=yuva420p,fps={F}[ty{warstwa}]")
        graph.append(f"[{vlast}][ty{warstwa}]overlay=0:0:format=yuv420:eof_action=pass[vy{warstwa}]")
        vlast = f"vy{warstwa}"
        if warstwa == "tyl" and osoba:
            args += ["-reinit_filter", "0", "-f", "concat", "-safe", "0", "-i", str(maska)]
            mi = n; n += 1
            # sylwetka idzie za kamerą tak samo jak film, więc osoba z kopii klatki trafia w swoje miejsce
            graph.append(f"[{mi}:v]scale={W}:{H}:flags=bicubic,format=rgba,alphaextract,fps={F}{',' + kam if kam else ''}[mka]")
            graph.append(f"[{osoba}]format=rgba[osb];[osb][mka]alphamerge[osa]")
            graph.append(f"[{vlast}][osa]overlay=0:0:format=yuv420:eof_action=pass[vos]")
            vlast = "vos"
    for k, (t, png) in enumerate(zip(p["texts"], text_pngs)):
        if t.get("kara") and karaoke:
            continue                        # ten napis jest w warstwie karaoke niżej
        args += ["-i", str(png)]
        ti = n; n += 1
        graph.append(f"[{vlast}][{ti}:v]overlay=0:0:format=auto:enable='between(t,{_f(t['start'])},{_f(t['end'])})'[vt{k}]")
        vlast = f"vt{k}"

    if karaoke:
        # -reinit_filter 0: obrazy mogą mieć różny format pikseli (RGB/RGBA); bez tego ffmpeg przebudowuje graf
        # w trakcie i nakładka gubi warstwę (sprawdzone testem na kolorach)
        args += ["-reinit_filter", "0", "-f", "concat", "-safe", "0", "-i", str(karaoke)]
        ki = n; n += 1
        graph.append(f"[{ki}:v]format=yuva420p,fps={F}[kl]")
        graph.append(f"[{vlast}][kl]overlay=0:0:format=yuv420:eof_action=pass[vk]")
        vlast = "vk"

    alast = "ac"
    if p["audio"]:
        mix = ["[ac]"]
        for k, m in enumerate(p["audio"]):
            glos = ""
            if m.get("voice"):
                wej, glos = glos_wejscie(m["in"], m["out"] - m["in"], m["voice"], (szum or {}).get(str(m["src"])))
                glos += f",atrim=duration={_f(m['out'] - m['in'])}"
                args += [*wej, "-i", str(m["src"])]
            else:
                args += ["-ss", _f(m["in"]), "-t", _f(m["out"] - m["in"]), "-i", str(m["src"])]
            mi = n; n += 1
            ms = int(round(m["start"] * 1000))
            # audio przycięte od środka: mikro-wyciszenie na początku (od początku pliku zostaje atak efektu) i na końcu
            mik = ciche_ciecie(m["out"] - m["in"])
            dalej = any(ciagle_audio(m, x) for x in p["audio"])        # podzielone audio gra dalej bez dziury
            dalszy = any(ciagle_audio(x, m) for x in p["audio"])
            zan = afade(m.get("fade_in", 0) or (mik if m["in"] > 0.001 and not dalszy else 0),
                        m.get("fade_out", 0) or (0 if dalej else mik), 0, m["out"] - m["in"])
            graph.append(f"[{mi}:a]asetpts=PTS-STARTPTS,{glos + ',' if glos else ''}volume={_f(m['volume'])},aresample=48000,"
                         f"aformat=sample_fmts=fltp:channel_layouts=stereo,{zan + ',' if zan else ''}adelay={ms}|{ms}[m{k}]")
            mix.append(f"[m{k}]")
        plan = sciszanie_graf(p, mowa_klipow)
        if plan:
            mix = sciszanie_miks(graph, plan, p["sciszanie"]["db"])
        graph.append(f"{''.join(mix)}amix=inputs={len(mix)}:duration=first:normalize=0,"
                     f"{LIMITER_EKSPORTU}[amx]")
        alast = "amx"

    if kod.koniec:                       # karta: klatki do jej pamięci na samym końcu łańcucha obrazu
        graph.append(f"[{vlast}]{kod.obraz()}[vkod]")
        vlast = "vkod"
    args += ["-filter_complex", ";".join(graph), "-map", f"[{vlast}]", "-map", f"[{alast}]",
             "-t", _f(p["duration"]), "-r", str(F), *kod.wyjscie,
             "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", str(out)]
    return args


def sciszanie_miks(graph: list[str], plan: tuple[dict[int, str], list[str]], db: float) -> list[str]:
    """Muzyka ściszana pod mową (SCISZANIE_*): dopisuje do `graph` klucz z mowy i dwie drogi muzyki, zwraca etykiety
    wejść końcowego amix (pierwsza [ac]: amix kończy się z filmem)."""
    role, mowa = plan
    g = 10 ** (-db / 20)
    wejscia, klucz = [], []
    for lab in ["ac", *(f"m{k}" for k in role)]:
        r = "mowa" if lab == "ac" else role[int(lab[1:])]
        if lab in mowa:                              # mowa gra w miksie i steruje kluczem
            graph.append(f"[{lab}]asplit[{lab}g][{lab}k]")
            wejscia.append(f"[{lab}g]")
            klucz.append(f"[{lab}k]")
        elif r != "muzyka":
            wejscia.append(f"[{lab}]")
    muz = [f"[m{k}]" for k, r in role.items() if r == "muzyka"]
    graph.append(f"{''.join(klucz)}amix=inputs={len(klucz)}:duration=longest:normalize=0,{SCISZANIE_KLUCZ},"
                 f"atrim=start={_f(SCISZANIE_WYPRZEDZENIE)},asetpts=PTS-STARTPTS,apad,asplit[sk1][sk2]")
    graph.append(f"{''.join(muz)}amix=inputs={len(muz)}:duration=longest:normalize=0,asplit[smd][sms]")
    graph.append(f"[sms][sk1]{SCISZANIE_KOMPRESOR}[sc1];[sc1][sk2]{SCISZANIE_KOMPRESOR}[sc2]")
    graph.append(f"[smd]volume={_f(g)}[smg];[sc2]volume={_f(1 - g)}[smc]")
    return [*wejscia, "[smg]", "[smc]"]


def obrot(v: dict) -> int:
    """Obrót wyświetlania strumienia wideo w stopniach (0, 90, 180, 270). Telefon zapisuje film pionowy jako poziome
    klatki z macierzą obrotu: ffmpeg 5+ podaje ją w side_data_list („rotation”), starszy w tagu `rotate`."""
    for sd in v.get("side_data_list") or []:
        if sd.get("rotation") is not None:
            try:
                return int(round(float(sd["rotation"]))) % 360
            except (TypeError, ValueError):
                break
    try:
        return int(round(float((v.get("tags") or {}).get("rotate", 0)))) % 360
    except (TypeError, ValueError):
        return 0


# HDR z telefonu → zwykły obraz (SDR, BT.709). Za kajisho5/ffmpeg-skill (MIT, color.py i probe.py): rozpoznanie
# po znacznikach strumienia i Dolby Vision, łańcuch zscale + tonemap. iPhone nagrywa domyślnie HDR (Dolby Vision
# z warstwą HLG): bez przeliczenia sama zamiana na yuv420p daje szary, sprany obraz (pomiar na syntetycznym HLG
# z obrazu testowego: nasycenie 44 zamiast 117, PQ: 25). Krzywa mobius z przejściem 0,5 i bez odbarwiania wraca
# do 110 przy jasności 123/126; hable przyciemnia (100/126), domyślne desat=2 zabiera kolor (61).
HDR_TRC = {"smpte2084": "HDR10 (PQ)", "arib-std-b67": "HLG"}
TONEMAP = "mobius:param=0.5:desat=0"
_ZSCALE_TRC = {"bt709", "bt2020-10", "bt2020-12", "smpte170m", "bt470bg", "bt470m", "smpte240m", "iec61966-2-1"}
_ZSCALE_MAT = {"bt709", "bt2020nc", "bt2020c", "smpte170m", "bt470bg", "smpte240m", "fcc", "ycgco"}
PROBE_KOLOR = "color_transfer,color_primaries,color_space,color_range"
PROBE_SIDE = "rotation,side_data_type,dv_profile,dv_bl_signal_compatibility_id"


def hdr(v: dict) -> dict | None:
    """Strumień wideo z ffprobe (znaczniki koloru i side_data_list) → opis HDR albo None (zwykły obraz).
    `tonemap`: sygnał HDR (PQ, HLG, Dolby Vision) do zmapowania; BT.2020 bez HDR potrzebuje tylko zmiany gamy."""
    trc, prim = v.get("color_transfer") or "", v.get("color_primaries") or ""
    dovi = next((sd for sd in v.get("side_data_list") or []
                 if "dv_profile" in sd or "DOVI" in str(sd.get("side_data_type") or "")), None)
    mat = v.get("color_space") if v.get("color_space") in _ZSCALE_MAT else "bt2020nc"
    rng = "pc" if v.get("color_range") in ("pc", "jpeg", "full") else "tv"
    if trc in HDR_TRC or dovi:
        uwaga = None
        if dovi:
            prof = dovi.get("dv_profile")
            rodzaj = f"Dolby Vision{f' (profil {prof})' if prof is not None else ''}"
            if trc not in HDR_TRC:          # warstwa bazowa bez znaczników: profil 8.1 to HDR10 (PQ)
                trc = "smpte2084"
            if str(prof) == "5":
                uwaga = "profil 5 nie ma warstwy zgodnej z HDR10/HLG: kolory po przeliczeniu mogą być przesunięte"
        else:
            rodzaj = HDR_TRC[trc]
        return {"rodzaj": rodzaj, "tonemap": True, "trc": trc, "prim": "bt2020", "mat": mat, "range": rng, "uwaga": uwaga}
    if prim == "bt2020":
        return {"rodzaj": "BT.2020 (SDR)", "tonemap": False, "trc": trc if trc in _ZSCALE_TRC else "bt709",
                "prim": "bt2020", "mat": mat, "range": rng, "uwaga": None}
    return None


SDR_KONIEC = "format=yuv420p"


def sdr_filter(h: dict | None) -> str:
    """Łańcuch filtrów HDR → SDR BT.709 yuv420p ("" dla zwykłego obrazu). Liczy w float RGB, więc stawiamy go PO
    skalowaniu do kadru (4K: 8× wolniej przed skalowaniem, po nim ok. 2× czasu samego kadrowania); korekcja koloru
    i napisy idą za nim, bo zakładają zwykły obraz."""
    if not h:
        return ""
    wej = (f"zscale=tin={h['trc']}:pin={h['prim']}:min={h['mat']}:rin={h['range']}:t=linear:npl=100,"
           "format=gbrpf32le,zscale=p=bt709")
    mapa = f",tonemap=tonemap={TONEMAP}" if h["tonemap"] else ""
    return f"{wej}{mapa},zscale=t=bt709:m=bt709:r=tv,{SDR_KONIEC}"


def sdr_16bit(sdr: str) -> str:
    """Ten sam łańcuch HDR → SDR, ale kończący się na 16 bitach (yuv444p16le): grade za nim nie dostaje obrazu
    ściętego do 8 bitów."""
    return sdr[: -len(SDR_KONIEC)] + "format=yuv444p16le" if sdr.endswith(SDR_KONIEC) else sdr


def probe(path: Path, ffprobe: str = "ffprobe") -> dict:
    """Czas, wymiary (tak jak film się wyświetla, po obrocie) i obecność dźwięku (ffprobe). Obraz: wymiary, bez czasu.
    `hdr`: rodzaj HDR (np. „HLG”) albo None, `sdr`: łańcuch przeliczenia na zwykły obraz (sdr_filter) albo ""."""
    try:
        r = subprocess.run([ffprobe, "-v", "error", "-show_entries",
                            f"format=duration:stream=codec_type,codec_name,width,height,r_frame_rate,{PROBE_KOLOR}"
                            f":stream_side_data={PROBE_SIDE}:stream_tags=rotate",
                            "-of", "json", str(path)], capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=20)
        data = json.loads(r.stdout or "{}")
    except (OSError, subprocess.TimeoutExpired, json.JSONDecodeError):
        return {"ok": False}
    streams = data.get("streams") or []
    v = next((s for s in streams if s.get("codec_type") == "video"), {})
    w, h = v.get("width"), v.get("height")
    if obrot(v) in (90, 270):           # ffmpeg obraca klatki przy dekodowaniu, więc kadr liczymy po obrocie
        w, h = h, w
    fps = None
    if v.get("r_frame_rate") and "/" in v["r_frame_rate"]:
        a, b = v["r_frame_rate"].split("/")
        fps = round(float(a) / float(b), 3) if float(b) else None
    dur = (data.get("format") or {}).get("duration")
    a = next((s for s in streams if s.get("codec_type") == "audio"), {})
    hd = hdr(v) if v and media_kind(path) == "video" else None
    return {"ok": True, "duration": float(dur) if dur not in (None, "N/A") else None, "w": w, "h": h, "fps": fps,
            "audio": bool(a), "acodec": a.get("codec_name"),
            "video": bool(v) and media_kind(path) != "audio", "vcodec": v.get("codec_name"),
            "hdr": hd and hd["rodzaj"], "sdr": sdr_filter(hd)}


def export_name(video: Path) -> Path:
    """Wolna nazwa obok oryginału: film-edycja.mp4, film-edycja-2.mp4… (nigdy nie nadpisujemy)."""
    stem = re.sub(r"-edycja(-\d+)?$", "", video.stem)
    for k in range(1, 1000):
        cand = video.with_name(f"{stem}-edycja{'' if k == 1 else f'-{k}'}.mp4")
        if not cand.exists():
            return cand
    raise ProjectError("Za dużo wersji tego filmu w katalogu.")


def parse_progress(chunk: str) -> float | None:
    """Sekundy wyjścia z bloku `-progress` ffmpeg (out_time_us albo out_time_ms, oba w µs)."""
    val = None
    for line in chunk.splitlines():
        k, _, v = line.partition("=")
        if k in ("out_time_us", "out_time_ms") and v.strip().lstrip("-").isdigit():
            val = max(0.0, int(v) / 1e6)
    return val


_SRT_TIME = re.compile(r"(\d+):(\d{2}):(\d{2})[,.](\d{1,3})")


def _srt_sec(m: re.Match) -> float:
    h, mi, se, ms = m.groups()
    return int(h) * 3600 + int(mi) * 60 + int(se) + int(ms.ljust(3, "0")) / 1000


def parse_srt(text: str, limit: int = 5000) -> list[dict]:
    """Napisy SRT → [{start, end, text}] (bloki bez czasu pomijamy, tagi <i> itp. usuwamy)."""
    out = []
    for block in re.split(r"\n\s*\n", text.replace("\r", "").replace("\ufeff", "").strip()):
        lines = [x for x in block.split("\n") if x.strip()]
        for i, line in enumerate(lines):
            if "-->" in line:
                a, _, b = line.partition("-->")
                ma, mb = _SRT_TIME.search(a), _SRT_TIME.search(b)
                body = re.sub(r"<[^>]+>", "", "\n".join(lines[i + 1:])).strip()
                if ma and mb and body and _srt_sec(mb) > _srt_sec(ma):
                    out.append({"start": _srt_sec(ma), "end": _srt_sec(mb), "text": body})
                break
        if len(out) >= limit:
            break
    return out


def _srt_ts(t: float) -> str:
    ms = int(round(t * 1000))
    return f"{ms // 3600000:02d}:{ms // 60000 % 60:02d}:{ms // 1000 % 60:02d},{ms % 1000:03d}"


def to_srt(lines: list[dict]) -> str:
    return "".join(f"{i}\n{_srt_ts(x['start'])} --> {_srt_ts(x['end'])}\n{x['text']}\n\n" for i, x in enumerate(lines, 1))


def auto_srt_path(src: Path) -> Path:
    """Napisy z mowy zapisujemy obok źródła: następnym razem wczytują się od razu (i widzi je agent)."""
    return src.with_name(f"{src.stem}.auto.srt")


def stt_bin() -> str | None:
    env = os.environ.get("JARVO_STT_BIN")
    if env:
        return env if Path(env).exists() else None
    return shutil.which("jarvo-stt")


def kroje_css(root: Path | None, rodziny: set[str] | None = None) -> str:
    """kroje.css z plikami wstawionymi jako data: URL (przeglądarka bez okna nie sięga do plików ani do sieci).
    `root` = katalog kroje/ (hq/web/fonts/kroje w repo, scripts/kroje w profilu Wideografa); brak = pusty CSS.
    `rodziny` = tylko te kroje (render wstawia te, których projekt używa: wszystkie to kilka MB i sekunda startu)."""
    import base64
    if not root or not (Path(root) / "kroje.css").is_file():
        return ""
    root = Path(root)
    css = (root / "kroje.css").read_text(encoding="utf-8")
    if rodziny is not None:
        css = "\n".join(r for r in css.splitlines() if not r.startswith("@font-face")
                        or (m := re.search(r'font-family: "([^"]+)"', r)) and m.group(1) in rodziny) + "\n"

    def inline(m: re.Match) -> str:
        f = root / m.group(1)
        if f.suffix != ".woff2" or f.parent != root or not f.is_file():
            return m.group(0)
        return f"url(data:font/woff2;base64,{base64.b64encode(f.read_bytes()).decode()})"
    return re.sub(r"url\(([\w.-]+)\)", inline, css)


def tools() -> dict:
    """ffmpeg, ffprobe i jarvo-stt z PATH procesu (narzędzia z manifestu i bin-floty z jarvo/srodowisko.py)."""
    return {"ffmpeg": shutil.which("ffmpeg"), "ffprobe": shutil.which("ffprobe"), "stt": stt_bin()}


# ----------------------------------------------------------------------------- programy z dziećmi (Windows)
# Dashboard uruchamia programy, które mają własne dzieci: lektor (`python film.py lektor` → jarvo-tts.exe →
# Python), jarvo-stt.exe (trampolina uv → Python → ffmpeg). Na Windows TerminateProcess kończy tylko sam program,
# a launcher venvu Pythona wypuszcza wnuki ze swojego zadania (sprawdzone 2026-10-25 na Windows 11: po zabiciu
# `python.exe` venvu jarvo-tts.exe i jego Python żyły dalej; zabita trampolina uv kończy swoje dzieci sama).
# `przypnij_drzewo(proc)` zaraz po starcie daje programowi własny Job Object z JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
# którego uchwyt trzyma dashboard: dzieci programu dziedziczą zadanie, `zabij_drzewo(proc)` kończy całe drzewo
# (anulowanie eksportu, limit czasu), a uchwyt zamyka się z obiektem procesu albo z samym dashboardem (padnięty
# dashboard = koniec jego programów, bez sierot piszących pliki). Na Linuksie i macOS bez zmian: proc.kill().
# Używają ich lektor aplikacji (glos.py) i trasy edytora w plugin_api.py: `_proc` (lektor, analiza mowy, nagranie,
# kopia podglądowa, odsłuch: przy_starcie=przypnij_drzewo, po limicie czasu i przerwaniu zabij_drzewo) oraz eksport
# (`_run_export`: przypnij_drzewo przy starcie ffmpeg, anulowanie `edit_cancel` przez zabij_drzewo). Plik częściowy
# eksportu, który przeżył padnięty panel, sprząta następny eksport (sprzataj_porzucone_eksporty).
_JOB_KILL_ON_JOB_CLOSE = 0x2000
_JOB_EXTENDED_LIMIT_INFORMATION = 9


def _k32():
    """kernel32 z typami funkcji Job Object (ctypes, bez pywin32)."""
    import ctypes
    from ctypes import wintypes
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.CreateJobObjectW.restype = wintypes.HANDLE
    k.CreateJobObjectW.argtypes = (ctypes.c_void_p, wintypes.LPCWSTR)
    k.SetInformationJobObject.restype = wintypes.BOOL
    k.SetInformationJobObject.argtypes = (wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD)
    k.AssignProcessToJobObject.restype = wintypes.BOOL
    k.AssignProcessToJobObject.argtypes = (wintypes.HANDLE, wintypes.HANDLE)
    k.TerminateJobObject.restype = wintypes.BOOL
    k.TerminateJobObject.argtypes = (wintypes.HANDLE, wintypes.UINT)
    k.CloseHandle.restype = wintypes.BOOL
    k.CloseHandle.argtypes = (wintypes.HANDLE,)
    return k


def _limity_zadania():
    """JOBOBJECT_EXTENDED_LIMIT_INFORMATION z samym KILL_ON_JOB_CLOSE (bez limitów pamięci i czasu)."""
    import ctypes
    from ctypes import wintypes

    class Podstawowe(ctypes.Structure):
        _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
                    ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                    ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
                    ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD), ("SchedulingClass", wintypes.DWORD)]

    class Io(ctypes.Structure):
        _fields_ = [(n, ctypes.c_uint64) for n in ("ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
                                                    "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]

    class Rozszerzone(ctypes.Structure):
        _fields_ = [("BasicLimitInformation", Podstawowe), ("IoInfo", Io), ("ProcessMemoryLimit", ctypes.c_size_t),
                    ("JobMemoryLimit", ctypes.c_size_t), ("PeakProcessMemoryUsed", ctypes.c_size_t),
                    ("PeakJobMemoryUsed", ctypes.c_size_t)]

    info = Rozszerzone()
    info.BasicLimitInformation.LimitFlags = _JOB_KILL_ON_JOB_CLOSE
    return info


def _zamknij_zadanie(uchwyt: int) -> None:
    try:
        _k32().CloseHandle(uchwyt)
    except OSError:
        pass


def przypnij_drzewo(proc: subprocess.Popen) -> bool:
    """Windows: program `proc` (zaraz po starcie) w nowym Job Object z KILL_ON_JOB_CLOSE; jego dzieci dziedziczą
    zadanie. Uchwyt zostaje przy `proc` (`_jarvo_zadanie`) i zamyka się razem z obiektem procesu (weakref.finalize),
    a zamknięcie kończy procesy drzewa, które jeszcze żyją. False poza Windows albo gdy system odmówi (program
    działa wtedy jak dotąd, bez zadania)."""
    if os.name != "nt" or getattr(proc, "_jarvo_zadanie", None):
        return False
    import ctypes
    import weakref
    try:
        k = _k32()
        uchwyt = k.CreateJobObjectW(None, None)
        if not uchwyt:
            return False
        info = _limity_zadania()
        if not (k.SetInformationJobObject(uchwyt, _JOB_EXTENDED_LIMIT_INFORMATION, ctypes.byref(info),
                                          ctypes.sizeof(info))
                and k.AssignProcessToJobObject(uchwyt, int(proc._handle))):
            k.CloseHandle(uchwyt)
            return False
    except (OSError, AttributeError, ValueError):
        return False
    proc._jarvo_zadanie = uchwyt
    weakref.finalize(proc, _zamknij_zadanie, uchwyt)
    return True


def zabij_drzewo(proc: subprocess.Popen) -> None:
    """Koniec programu i jego dzieci bez czekania: Windows z zadaniem z `przypnij_drzewo` = TerminateJobObject, potem
    zawsze kill() samego programu (SIGKILL na POSIX, TerminateProcess na Windows); zakończony pomija."""
    uchwyt = getattr(proc, "_jarvo_zadanie", None)
    if uchwyt and os.name == "nt":
        try:
            _k32().TerminateJobObject(uchwyt, 1)
        except OSError:
            pass
    if proc.poll() is None:
        try:
            proc.kill()
        except OSError:              # skończył się między poll() a kill()
            pass


ZNACZNIK_EKSPORTU = "eksport.json"   # w katalogu roboczym eksportu: proces panelu i plik częściowy obok filmu


def zapisz_eksport(katalog: Path, czesc: Path, pid: int | None = None) -> None:
    """Znacznik trwającego eksportu w jego katalogu roboczym (`<dane>/jarvo/state/edytor/<id>`): PID procesu panelu
    i plik częściowy `.<film>.part.mp4` obok filmu właściciela."""
    (Path(katalog) / ZNACZNIK_EKSPORTU).write_text(
        json.dumps({"pid": os.getpid() if pid is None else pid, "czesc": str(czesc)}, ensure_ascii=False),
        encoding="utf-8")


def sprzataj_porzucone_eksporty(baza: Path, pid: int | None = None) -> list[Path]:
    """Eksporty innego (wcześniejszego) procesu panelu: padł albo zrestartował się w trakcie, więc jego `finally` nie
    usunęło pliku częściowego ani katalogu roboczego. Znika plik częściowy (tylko `.<nazwa>.part.mp4`, nic innego obok
    filmu) i katalog roboczy; eksporty tego procesu (`pid`, domyślnie bieżący) zostają. Zwraca usunięte ścieżki."""
    pid = os.getpid() if pid is None else pid
    usuniete: list[Path] = []
    for znacznik in sorted(Path(baza).glob(f"*/{ZNACZNIK_EKSPORTU}")):
        try:
            dane = json.loads(znacznik.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(dane, dict) or dane.get("pid") == pid:
            continue
        czesc = Path(str(dane.get("czesc") or ""))
        if czesc.name.startswith(".") and czesc.name.endswith(".part.mp4") and czesc.is_file():
            try:
                czesc.unlink()
                usuniete.append(czesc)
            except OSError:              # Windows: plik jeszcze otwarty (ffmpeg kończy się z zadaniem) → następnym razem
                continue
        shutil.rmtree(znacznik.parent, ignore_errors=True)
        usuniete.append(znacznik.parent)
    return usuniete


# ----------------------------------------------------------------------------- audio: biblioteka, wyodrębnienie, lektor
# Biblioteka dźwięków CC0 (scripts/dzwieki.py): hq/web/dzwieki w repo, dzwieki/ obok wtyczki, scripts/dzwieki
# u Wideografa. Dodanie kopiuje plik obok filmu, więc projekt nie zależy od biblioteki (jak przy wgranym pliku).
DZWIEKI_DIR = "dzwieki"      # podkatalog katalogu filmu: efekty z biblioteki i dźwięk wyodrębniony z filmów
LEKTOR_DIR = "lektor"        # podkatalog katalogu filmu: lektor (Matcha, Paradee, Edge TTS) i nagrania z mikrofonu
# pierwszy = domyślny (lokalny polski Matcha, jak wideo_lib.DEFAULT_VOICE); Edge TTS do wyboru
GLOSY = ("pl-PL-Matcha-Meski", "pl-PL-Matcha-Damski", "pl-PL-MarekNeural", "pl-PL-ZofiaNeural",
         "en-US-AndrewMultilingualNeural", "en-US-AvaMultilingualNeural", "de-DE-SeraphinaMultilingualNeural",
         "en-US-Paradee")
# bez sieci (jarvo-tts w obrazie): polski Matcha (głos syntetyczny) i angielski Paradee; czasy słów z Parakeeta
GLOSY_LOKALNE = ("pl-PL-Matcha-Meski", "pl-PL-Matcha-Damski", "en-US-Paradee")
LEKTOR_MAX = 3000            # znaków tekstu lektora z edytora


def dzwieki_katalog(root: Path | None) -> dict:
    """katalog.json biblioteki (kategorie, role efektów w kolejności wyboru i dźwięki); brak = pusta biblioteka."""
    try:
        kat = json.loads((Path(root) / "katalog.json").read_text(encoding="utf-8")) if root else {}
    except (OSError, ValueError):
        kat = {}
    return {"kategorie": kat.get("kategorie") or [], "role": kat.get("role") or {}, "dzwieki": kat.get("dzwieki") or []}


def dzwiek_plik(root: Path | None, id_: str) -> tuple[dict, Path] | None:
    """Wpis i plik dźwięku z biblioteki po id (plik tylko z katalog.json, wewnątrz biblioteki)."""
    w = next((d for d in dzwieki_katalog(root)["dzwieki"] if d.get("id") == id_), None)
    if not w or not root:
        return None
    base = Path(root).resolve()
    p = (base / str(w.get("plik") or "")).resolve()
    if base not in p.parents or not p.is_file():
        return None
    return w, p


def dzwiek_do_filmu(root: Path | None, id_: str, film: Path) -> Path:
    """Kopia dźwięku z biblioteki w <katalog filmu>/dzwieki/<id>.mp3 (ta sama przy kolejnym dodaniu)."""
    hit = dzwiek_plik(root, id_)
    if not hit:
        raise ProjectError(f"Nie ma dźwięku „{id_}” w bibliotece.")
    _w, src = hit
    dest = film.parent / DZWIEKI_DIR / src.name
    if not dest.is_file() or dest.stat().st_size != src.stat().st_size:
        dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = dest.with_name(f".{dest.name}.part")
        shutil.copyfile(src, tmp)
        tmp.replace(dest)
    return dest


def _nazwa_pliku(stem: str, limit: int = 40) -> str:
    s = re.sub(r"[^\w-]+", "-", stem, flags=re.UNICODE).strip("-_")[:limit]
    return s or "plik"


def wyodrebnij_cel(film: Path, src: Path) -> Path:
    """<katalog filmu>/dzwieki/<nazwa źródła>-dzwiek.m4a: dźwięk innego filmu jako osobny plik audio."""
    return film.parent / DZWIEKI_DIR / f"{_nazwa_pliku(src.stem)}-dzwiek.m4a"


def wyodrebnij_cmd(src: Path, dest: Path, acodec: str | None, ffmpeg: str = "ffmpeg") -> list[str]:
    """Sam dźwięk z filmu: AAC kopiowany bez straty, inny kodek kodowany do AAC 192 kb/s."""
    enc = ["-c:a", "copy"] if acodec == "aac" else ["-c:a", "aac", "-b:a", "192k"]
    return [ffmpeg, "-nostdin", "-hide_banner", "-y", "-i", str(src), "-map", "0:a:0", "-vn", "-sn", "-dn",
            *enc, "-movflags", "+faststart", str(dest)]


def lektor_cel(film: Path, tekst: str, glos: str, tempo: str) -> Path:
    """<katalog filmu>/lektor/lektor-<początek tekstu>-<skrót>.mp3 (ten sam tekst i głos = ten sam plik)."""
    h = hashlib.sha256(f"{glos}|{tempo}|{tekst}".encode()).hexdigest()[:8]
    return film.parent / LEKTOR_DIR / f"lektor-{_nazwa_pliku(tekst.lower(), 24)}-{h}.mp3"


def tempo_tts(v: Any) -> str:
    """Tempo lektora jako procent Edge TTS (+10%, -5%), od −50% do +50%."""
    try:
        n = int(round(float(str(v).strip().rstrip("%") or 0)))
    except ValueError:
        n = 0
    n = max(-50, min(50, n))
    return f"{n:+d}%"


def nagranie_cel(film: Path, now: float) -> Path:
    return film.parent / LEKTOR_DIR / f"nagranie-{time.strftime('%Y%m%d-%H%M%S', time.localtime(now))}.m4a"


def nagranie_cmd(src: Path, dest: Path, ffmpeg: str = "ffmpeg") -> list[str]:
    """Nagranie z przeglądarki (webm/opus albo mp4) → AAC mono 48 kHz, które gra w każdej przeglądarce i w eksporcie."""
    return [ffmpeg, "-nostdin", "-hide_banner", "-y", "-i", str(src), "-vn", "-ac", "1", "-ar", "48000",
            "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", str(dest)]


# ----------------------------------------------------------------------------- mowa: pauzy, wtrącenia, napisy
SILENCE_DB = -35       # próg ciszy (dB); pauza krótsza niż SILENCE_MIN nie jest zaznaczana
SILENCE_MIN = 0.35
_FILLER = re.compile(r"^(y+|e+|ee+m*|m+|h?m+|ym+|em+|uh+m*|um+|eh+m*|ah+|yhm+|mhm+)$")


def is_filler(word: str) -> bool:
    """Wtrącenia typu „yyy”, „eee”, „mmm”, „hmm” (bez interpunkcji i wielkości liter)."""
    w = re.sub(r"[^\w]", "", word.lower())
    return bool(w) and bool(_FILLER.match(w))


def parse_silences(log: str, duration: float | None = None) -> list[list[float]]:
    """Wynik filtra silencedetect → [[start, end], …]; cisza do końca pliku kończy się na `duration`."""
    out, start = [], None
    for line in log.splitlines():
        m = re.search(r"silence_start: (-?[\d.]+)", line)
        if m:
            start = max(0.0, float(m.group(1)))
            continue
        m = re.search(r"silence_end: ([\d.]+)", line)
        if m and start is not None:
            out.append([round(start, 3), round(float(m.group(1)), 3)])
            start = None
    if start is not None and duration:
        out.append([round(start, 3), round(duration, 3)])
    return [x for x in out if x[1] - x[0] > 0.05]


# ----------------------------------------------------------------------------- napisy: zasady Netflix
# Jedna funkcja napisów dla edytora HQ i Wideografa (SRT, mowa.json, projekt). Limity z wytycznych Netflix (Timed
# Text Style Guide); kolejność podziału za VideoLingo (Apache-2.0): koniec zdania, potem przecinek i spójnik,
# nigdy po przyimku ani spójniku, a czas napisu z czasu słów. Kod własny.
NAPIS_ZNAKI = 42        # znaków w linii
NAPIS_ZNAKI_PION = 22   # w kadrze 9:16 (napis 58 px na szerokości 0,74 kadru, jak ED_PION w edytorze)
NAPIS_LINIE = 2
NAPIS_CPS = 17.0        # tempo czytania (znaki ze spacjami na sekundę, dorośli)
NAPIS_MIN = 0.83        # s
NAPIS_MAX = 7.0         # s
NAPIS_PRZERWA = 2       # klatki między napisami w dwóch liniach; jedna linia (karaoke, rolki) idzie bez przerwy
NAPIS_DOMKNIJ = 12      # krótszą przerwę (do następnego napisu albo cięcia) domykamy do NAPIS_PRZERWA klatek
NAPIS_PAUZA = 0.8       # dłuższa pauza w mowie zawsze kończy napis
NAPIS_WEJSCIE = 0.25    # wejście napisu najwyżej tyle s przed albo po początku jego słów (synchron z mową)
NAPIS_WYJSCIE = 0.5     # wyjście najwyżej tyle s po końcu mowy (w ciszę, żeby zdążyć przeczytać)
# po tych słowach nie łamiemy linii ani napisu (przyimki, spójniki, przedimki: należą do tego, co po nich)
NIE_NA_KONCU = frozenset(
    "a i o u w z we ze do na od po za ku przy przez pod nad bez dla przed między oraz lub albo ani czy ale lecz "
    "że żeby aby bo by gdy kiedy jeśli jeżeli niż jak nie który która które którzy którego której którym "
    "an the of to in on at for with from by into onto about as and or nor but if than that who which whose when "
    "where while because until since "
    "my your his her its our their".split())
# przed tymi słowami podział jest naturalny (nowe zdanie składowe)
NOWA_FRAZA = frozenset("a i ale bo że żeby aby gdy kiedy jeśli który która które którzy oraz lub albo czyli "
                       "and but or because so when while if which who that where although".split())
_PRZECINEK = re.compile(r"[,;:–—][\"'”»)\]]*$")


def _rdzen(slowo: str) -> str:
    return re.sub(r"[^\w]", "", slowo.lower())


def _koszt_podzialu(slowo: str, nastepne: str | None) -> float:
    """Koszt łamania po `slowo` (linii albo napisu): 0 po końcu zdania, mało po przecinku, dużo po przyimku."""
    if _KONIEC_ZDANIA.search(slowo):
        return 0.0
    if _PRZECINEK.search(slowo):
        return 0.4
    if _rdzen(slowo) in NIE_NA_KONCU:
        return 6.0
    return 0.8 if nastepne is not None and _rdzen(nastepne) in NOWA_FRAZA else 1.5


def _podzial_linii(P: list[int], kp: list[float], i: int, j: int, max_znaki: int, max_linii: int) -> tuple[int, float] | None:
    """Słowa i..j-1 napisu (P: sumy długości słów, kp[k]: koszt łamania przed słowem k) → (pierwsze słowo drugiej
    linii, 0 = jedna linia; koszt) albo None, gdy się nie mieszczą. Mieści się w jednej linii = jedna linia; dwie
    linie łamią się po znaczeniu, możliwie równo (dolna nie krótsza od górnej)."""
    if P[j] - P[i] + j - i - 1 <= max_znaki:
        return 0, 0.0
    if max_linii < 2:
        return None
    best = None
    for k in range(i + 1, j):
        g, d = P[k] - P[i] + k - i - 1, P[j] - P[k] + j - k - 1
        if g > max_znaki or d > max_znaki:
            continue
        koszt = kp[k] + 0.6 * abs(g - d) / max_znaki + 0.15 * (g > d)
        if best is None or koszt < best[1]:
            best = (k, koszt)
    return best


def lines_from_words(words: list, max_chars: int = NAPIS_ZNAKI, max_lines: int = NAPIS_LINIE, fps: float = 24.0,
                     ciecia: list[float] | tuple = (), max_gap: float = NAPIS_PAUZA, max_dur: float = NAPIS_MAX,
                     cps: float = NAPIS_CPS, min_dur: float = NAPIS_MIN) -> list[dict]:
    """Słowa [[start, end, tekst(, podział)]] → napisy {start, end, text (linie przez "\\n"), words, mowa} wg zasad
    Netflix: podział po znaczeniu (programowanie dynamiczne po kosztach `_koszt_podzialu`), najwyżej `max_lines`
    linii po `max_chars` znaków, napis kończy się zawsze przy pauzie > `max_gap` (po przyimku i spójniku
    > 2,5 × `max_gap`), cięciu ujęcia (`ciecia`, s osi) i słowie z podziałem. Czas na siatce klatek: synchron z mową
    ważniejszy niż tempo, więc wejście najwyżej NAPIS_WEJSCIE od pierwszego słowa, wyjście najwyżej NAPIS_WYJSCIE
    po ostatnim; w tych oknach co najmniej `min_dur` i tyle, by tempo nie przekroczyło `cps` (wydłużenie w ciszę,
    wcześniejsze wejście, przesunięcie granicy stykających się napisów), najwyżej `max_dur`, przerwa
    ≥ NAPIS_PRZERWA klatek, krótsza niż NAPIS_DOMKNIJ domknięta, bez przechodzenia przez cięcie. Napisy w jednej
    linii (`max_lines=1`: karaoke, rolki) idą jeden za drugim bez przerwy: zmiana podświetlenia i tak pokazuje nowy
    napis, a 2 puste klatki co kilka słów migają na wypalonym filmie (13.12: próba natywnie trafiła w taką
    przerwę i nie zobaczyła napisów). `words` = czasy
    słów od początku napisu (karaoke), `mowa` = [początek, koniec] jego słów. Wtrąceń nie pokazujemy."""
    ws = [(float(w[0]), float(w[1]), str(w[2]), bool(len(w) > 3 and w[3])) for w in words if not is_filler(str(w[2]))]
    n = len(ws)
    if not n:
        return []
    cuts = sorted(float(c) for c in ciecia)
    # wymuszony koniec napisu przed słowem k: pauza (po przyimku i spójniku dopiero 2,5 razy dłuższa, bo to
    # zawahanie w środku frazy), cięcie między środkami słów, podział z tekstu
    wymuszony = [False] * (n + 1)
    wymuszony[n] = True
    ci = 0
    for k in range(1, n):
        a, b = ws[k - 1], ws[k]
        while ci < len(cuts) and cuts[ci] <= (a[0] + a[1]) / 2:
            ci += 1
        pauza = max_gap * (2.5 if _rdzen(a[2]) in NIE_NA_KONCU and not _PRZECINEK.search(a[2]) else 1.0)
        wymuszony[k] = b[0] - a[1] > pauza or a[3] or (ci < len(cuts) and cuts[ci] <= (b[0] + b[1]) / 2)
    P = [0]
    for w in ws:
        P.append(P[-1] + len(w[2]))
    kp = [0.0] + [_koszt_podzialu(ws[k - 1][2], ws[k][2]) for k in range(1, n)] + [0.0]
    zdanie = [bool(_KONIEC_ZDANIA.search(w[2])) for w in ws]
    limit_znakow = max_chars * max_lines + max_lines - 1
    best: list[tuple[float, int, int] | None] = [None] * (n + 1)
    best[0] = (0.0, -1, 0)
    for i in range(n):
        if best[i] is None:
            continue
        zdania = 0                              # końce zdań w środku napisu: jedno zdanie na napis
        for j in range(i + 1, n + 1):
            znaki = P[j] - P[i] + j - i - 1
            if j - i > 1:
                if znaki > limit_znakow or ws[j - 1][1] - ws[i][0] > max_dur:
                    break
                zdania += zdanie[j - 2]
            podz = _podzial_linii(P, kp, i, j, max_chars, max_lines)
            if podz is None:
                if j - i > 1:
                    break
                podz = (0, 10.0)                # jedno słowo dłuższe niż linia: zostaje samo
            koniec = ws[j][0] if j < n else ws[j - 1][1] + 1.0
            czas = min(koniec, ws[i][0] + max_dur) - ws[i][0]
            koszt = best[i][0] + 1.0 + podz[1] + 2.0 * max(0.0, znaki / max(czas, 1e-3) - cps) / cps + 1.2 * zdania
            if j < n and not wymuszony[j]:
                koszt += kp[j]
            if j - i == 1 and not (wymuszony[i] or i == 0) and not wymuszony[j]:
                koszt += 1.5                    # samotne słowo w środku wypowiedzi
            if best[j] is None or koszt < best[j][0]:
                best[j] = (koszt, i, podz[0])
            if wymuszony[j]:
                break
    grupy, j = [], n
    while j > 0:
        _, i, k = best[j]
        toks = [w[2] for w in ws[i:j]]
        grupy.append((i, j, [" ".join(toks)] if not k else [" ".join(toks[:k - i]), " ".join(toks[k - i:])]))
        j = i
    grupy.reverse()
    # czas na siatce klatek
    f, g, dom = float(fps), (NAPIS_PRZERWA if max_lines > 1 else 0), NAPIS_DOMKNIJ
    cf = [round(c * f) for c in cuts]
    max_f = round(max_dur * f)
    # okna w klatkach: wejście ±NAPIS_WEJSCIE od pierwszego słowa, wyjście najwyżej NAPIS_WYJSCIE po ostatnim
    wej = [(math.ceil((ws[i][0] - NAPIS_WEJSCIE) * f - 1e-6), math.floor((ws[i][0] + NAPIS_WEJSCIE) * f + 1e-6))
           for i, _j, _l in grupy]
    wyj = [math.floor((ws[j - 1][1] + NAPIS_WYJSCIE) * f + 1e-6) for _i, j, _l in grupy]
    s_f = []
    for k, (i, _j, _l) in enumerate(grupy):
        s = round(ws[i][0] * f)
        srodek = (ws[i][0] + ws[i][1]) / 2 * f                           # wejście tuż przed cięciem: od cięcia
        c = next((c for c in cf if s < c <= s + g and c <= srodek and c <= wej[k][1]), None)
        if c is None:                                                    # pierwszy tuż po cięciu: razem z ujęciem
            c = next((c for c in reversed(cf) if wej[k][0] <= c <= s and (not s_f or s_f[-1] < c)), None)
        s_f.append(s if c is None else c)
    ramy, prev_e = [], None
    for k, (i, j, linie) in enumerate(grupy):
        # nie wcześniej niż NAPIS_PRZERWA klatek po poprzednim, także gdy ten nie zmieścił się przed tym wejściem
        s = s_f[k] if prev_e is None else max(s_f[k], prev_e + g)
        cut_po = next((c for c in cf if c > s), None)
        cut_przed = next((c for c in reversed(cf) if c <= s), None)
        granice = [x - g for x in (s_f[k + 1] if k + 1 < len(grupy) else None, cut_po) if x is not None]
        granica = min(granice) if granice else None          # koniec najpóźniej 2 klatki przed napisem albo cięciem
        limit = min(x for x in (s + max_f, wyj[k], granica) if x is not None)
        trzeba = math.ceil(max(min_dur, len(" ".join(linie)) / cps) * f - 1e-6)
        e = min(max(s + 1, math.ceil(ws[j - 1][1] * f - 1e-6), s + trzeba), limit)   # do końca mowy
        if granica is not None and limit == granica and granica - e < dom:
            e = granica                                     # krótka przerwa domknięta
        if e - s < trzeba:                     # dalej za krótko: wcześniejsze wejście, w ciszę przed słowami
            dol = max(x for x in (prev_e + g if prev_e is not None else None, cut_przed, wej[k][0], 0) if x is not None)
            s = max(min(s, e - trzeba), dol)
        e = max(e, s + 1)
        prev_e = e
        ramy.append([s, e, max(min_dur, len(" ".join(linie)) / cps) * f])
    # mowa bez pauz: granica stykających się napisów (bez cięcia między nimi) przesuwa się w oknach wejścia
    # i wyjścia tak, by obu starczyło czasu na przeczytanie; gdy nie starczy obu, po równo
    zmiana = True
    for _ in range(50):
        if not zmiana:
            break
        zmiana = False
        for k in range(len(ramy) - 1):
            (s1, e1, t1), (s2, e2, t2) = ramy[k], ramy[k + 1]
            ok1, ok2 = e1 - s1 >= t1 - 1e-9, e2 - s2 >= t2 - 1e-9
            if s2 - e1 != g or (ok1 and ok2) or any(e1 < c <= s2 for c in cf):
                continue
            lo, hi = max(s1 + 1, wej[k + 1][0] - g), min(e2 - g - 1, wej[k + 1][1] - g, wyj[k])
            if lo > hi:
                continue
            if ok2:                            # drugi ma zapas: oddaje go do swojego minimum
                nowe = max(lo, min(hi, s1 + math.ceil(t1 - 1e-9), e2 - g - math.ceil(t2 - 1e-9)))
            elif ok1:                          # pierwszy ma zapas
                nowe = min(hi, max(lo, e2 - g - math.ceil(t2 - 1e-9), s1 + math.ceil(t1 - 1e-9)))
            else:
                cel = s1 + (e2 - g - s1) * t1 / (t1 + t2)
                nowe = min((min(max(x, lo), hi) for x in (math.floor(cel), math.ceil(cel))),
                           key=lambda x: max(t1 / (x - s1), t2 / (e2 - x - g)))
            if max(t1 / (nowe - s1), t2 / (e2 - nowe - g)) < max(t1 / (e1 - s1), t2 / (e2 - s2)) - 1e-9:
                ramy[k][1], ramy[k + 1][0], zmiana = nowe, nowe + g, True
    out = []
    for (i, j, linie), (s, e, _t) in zip(grupy, ramy):
        a, b = s / f, e / f
        out.append({"start": round(a, 3), "end": round(b, 3), "text": "\n".join(linie),
                    "words": [[round(max(0.0, w[0] - a), 3), round(max(0.0, w[1] - a), 3), w[2]] for w in ws[i:j]],
                    "mowa": [round(ws[i][0], 3), round(ws[j - 1][1], 3)]})
    return out


def sprawdz_napisy(napisy: list[dict], fps: float = 24.0, ciecia: list[float] | tuple = (), slowa: list | None = None,
                   max_chars: int = NAPIS_ZNAKI, max_lines: int = NAPIS_LINIE, cps: float = NAPIS_CPS,
                   min_dur: float = NAPIS_MIN, max_dur: float = NAPIS_MAX) -> dict:
    """Kontrola napisów {start, end, text} wg zasad Netflix: błędy `znaki`, `linie`, `cps`, `krotki`, `dlugi`,
    `przerwa` (< NAPIS_PRZERWA klatek), `ciecie` (napis przechodzi przez cięcie), `sierota` (linia albo napis
    kończy się przyimkiem lub spójnikiem). Za szybki napis jest błędem `cps` tylko wtedy, gdy sam mówca mieści się
    w tempie; gdy jego słowa (`mowa` z lines_from_words albo `slowa` [[start, end, tekst]] ze środkiem w czasie
    napisu) lecą szybciej niż `cps`, napis trafia do ostrzeżeń `szybka_mowa` z tempem napisu i mowy.
    Tolerancja: zaokrąglenie czasu do milisekund."""
    tol = 0.1 / fps
    lista, licz, szybka = [], {}, []
    for k, x in enumerate(napisy):
        a, b = float(x["start"]), float(x["end"])
        linie = [ln.strip() for ln in str(x["text"]).split("\n") if ln.strip()]
        dur = b - a
        znaki = len(" ".join(linie))
        powody = []
        if any(len(ln) > max_chars for ln in linie):
            powody.append("znaki")
        if len(linie) > max_lines:
            powody.append("linie")
        if dur > 0 and znaki / dur > cps + 0.05:
            mowa = x.get("mowa")
            if mowa is None and slowa:
                ws = [w for w in slowa if a <= (float(w[0]) + float(w[1])) / 2 <= b]
                mowa = [min(float(w[0]) for w in ws), max(float(w[1]) for w in ws)] if ws else None
            tempo_mowy = znaki / (mowa[1] - mowa[0]) if mowa and mowa[1] > mowa[0] else 0.0
            if tempo_mowy > cps + 0.05:
                szybka.append({"nr": k + 1, "start": round(a, 3), "end": round(b, 3), "text": str(x["text"]),
                               "cps": round(znaki / dur, 1), "mowa_cps": round(tempo_mowy, 1)})
            else:
                powody.append("cps")
        if dur < min_dur - 0.5 / fps:
            powody.append("krotki")
        if dur > max_dur + tol:
            powody.append("dlugi")
        if k + 1 < len(napisy) and float(napisy[k + 1]["start"]) - b < NAPIS_PRZERWA / fps - tol:
            powody.append("przerwa")
        if any(a + 0.5 / fps < float(c) < b - 0.5 / fps for c in ciecia):
            powody.append("ciecie")
        konce = [ln.split()[-1] for ln in linie[:-1]] + ([linie[-1].split()[-1]] if linie and k + 1 < len(napisy) else [])
        if any(_rdzen(t) in NIE_NA_KONCU and not _PRZECINEK.search(t) and not _KONIEC_ZDANIA.search(t) for t in konce):
            powody.append("sierota")
        for p in powody:
            licz[p] = licz.get(p, 0) + 1
        if powody:
            lista.append({"nr": k + 1, "start": round(a, 3), "end": round(b, 3), "text": str(x["text"]), "powody": powody})
    n = len(napisy)
    return {"napisy": n, "z_bledami": len(lista), "odsetek": round(100 * len(lista) / n, 1) if n else 0.0,
            "powody": licz, "lista": lista,
            "szybka_mowa": {"napisy": len(szybka), "odsetek": round(100 * len(szybka) / n, 1) if n else 0.0,
                            "lista": szybka},
            "limity": {"znaki": max_chars, "linie": max_lines, "cps": cps, "min_s": min_dur, "max_s": max_dur,
                       "przerwa_klatek": NAPIS_PRZERWA, "fps": fps}}


def napisy_przelozone(napisy: list[dict], teksty: list[str], **zasady) -> list[dict]:
    """Tłumaczenie napisów: tekst i-tego napisu → i-ty przekład w czasie oryginału, ułożony od nowa przez
    lines_from_words (`zasady` = jej parametry): słowa przekładu dostają czas napisu po długości, granica oryginału
    zostaje granicą, za długi przekład dzieli się na kilka napisów."""
    if len(napisy) != len(teksty):
        raise ValueError(f"przekładów {len(teksty)}, napisów {len(napisy)}: ma być tyle samo")
    slowa = []
    for x, t in zip(napisy, teksty):
        toks = str(t).split()
        a, b = float(x["start"]), float(x["end"])
        razem = sum(len(s) + 1 for s in toks)
        for k, s in enumerate(toks):
            od = a + (b - a) * sum(len(z) + 1 for z in toks[:k]) / razem
            slowa.append([od, od + (b - a) * (len(s) + 1) / razem, s, k == len(toks) - 1])
    return lines_from_words(slowa, **zasady)


def bledy_glosariusza(zrodlo: list[str], cel: list[str], glosariusz: dict[str, str]) -> list[dict]:
    """Pamięć terminów: napis, którego oryginał zawiera termin z glosariusza, a przekład nie ma ustalonego
    odpowiednika. Odmiana: liczy się początek każdego słowa odpowiednika (bez 2 ostatnich liter, co najmniej 4)."""
    out = []
    for nr, (z, c) in enumerate(zip(zrodlo, cel), 1):
        for termin, odp in glosariusz.items():
            if not re.search(rf"(?<!\w){re.escape(termin)}", z, re.I):
                continue
            rdzenie = [s[:max(4, len(s) - 2)] for s in str(odp).split()]
            if not all(re.search(rf"(?<!\w){re.escape(r)}", c, re.I) for r in rdzenie):
                out.append({"nr": nr, "termin": termin, "ma_byc": odp, "tekst": c})
    return out


def speech_path(src: Path) -> Path:
    return src.with_name(f"{src.stem}.mowa.json")


def cisze_cmd(src: Path, ffmpeg: str = "ffmpeg") -> list[str]:
    """silencedetect dla analizy mowy: cisze od CISZA_SLOWA, do których dociągamy granice słów (pauzy na osi to
    te z nich, które trwają co najmniej SILENCE_MIN)."""
    return [ffmpeg, "-nostdin", "-hide_banner", "-threads", "2", "-i", str(src), "-vn",
            "-af", f"silencedetect=noise={SILENCE_DB}dB:d={CISZA_SLOWA}", "-f", "null", "-"]


def speech_data(words: list, silences: list, duration: float | None, cisze: list | None = None,
                fps: float = 24.0, ciecia: list[float] | tuple = ()) -> dict:
    """<źródło>.mowa.json: słowa, pauzy, wtrącenia, napisy oraz plan cięcia po słowach (`plan`: decyzje jak w
    edl.json, cisza od PLAN_CISZA s z polem `przerwa`, duble, wtrącenia) i krawędzie każdego słowa (`krawedzie`:
    [przed, po, ciasno], ciasno: 1 = przed, 2 = po). Z `cisze` (wszystkie cisze od CISZA_SLOWA) granice słów są
    najpierw dociągnięte do ciszy w dźwięku (v 2), a pauzy to cisze od SILENCE_MIN. Napisy (`lines`) wg
    lines_from_words z `fps` i cięciami ujęć `ciecia` (film po cięciu)."""
    if cisze is not None:
        words = dociagnij(words, cisze)
        silences = [s for s in cisze if s[1] - s[0] >= SILENCE_MIN]
    dur = float(duration or (words[-1][1] if words else 0.0))
    kraw = []
    for k in range(len(words)):
        (p, cp), (q, cq) = krawedz_przed(words, k, dur), krawedz_po(words, k, dur)
        kraw.append([p, q, int(cp) | 2 * int(cq)])
    return {"v": 2 if cisze is not None else 1, "duration": duration, "words": words, "silences": silences,
            "fillers": [i for i, w in enumerate(words) if is_filler(str(w[2]))],
            "lines": lines_from_words(words, fps=fps, ciecia=ciecia),
            "plan": plan_decyzji(words, dur, PLAN_CISZA, True, True), "krawedzie": kraw}


# ----------------------------------------------------------------------------- mowa: cięcie po słowach
# Wspólne z ciecie.py Wideografa (edl.json) i z zakładką „Mowa” edytora (plan i krawędzie z <źródło>.mowa.json):
# krawędź cięcia zawsze między słowami, z zapasem od zostającego słowa.
CISZA = 0.5             # cisza dłuższa niż tyle sekund jest wycinana (próg domyślny)
PLAN_CISZA = 0.3        # plan w mowa.json ma cisze od tylu sekund (edytor filtruje je suwakiem)
CISZA_SLOWA = 0.08      # najkrótsza cisza, do której dociągamy granice słów
DOCIAGNIJ = 0.15        # granica słowa przesuwa się do ciszy oddalonej najwyżej o tyle
ZAPAS_MIN, ZAPAS_MAX = 0.03, 0.2   # zapas od zostającego słowa do krawędzi cięcia
FRAZA = 0.25            # przerwa, która kończy frazę (dubel to powtórzony początek frazy)
DUBEL_SLOWA = 20        # wcześniejsze podejście ma najwyżej tyle słów
DUBEL_ODSTEP = 6.0      # i kończy się najwyżej tyle sekund przed następnym
MIN_KAWALEK = 0.1       # kawałek bez słowa krótszy niż tyle wypada razem z sąsiednimi wycięciami
W_SLOWIE = 0.01         # krawędź dalej niż tyle od brzegów słowa w jego środku = cięcie w słowie
_KONIEC_ZDANIA = re.compile(r"[.!?…]$")


def _slowo_norm(t: str) -> str:
    return re.sub(r"[^\w]", "", str(t).lower())


_LICZEBNIKI = frozenset(
    "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen "
    "eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety hundred thousand jeden jedna dwa dwie trzy "
    "cztery pięć sześć siedem osiem dziewięć dziesięć jedenaście dwanaście dwadzieścia trzydzieści sto tysiąc".split())


def _znak_nazwy(t: str) -> bool:
    """Pojedyncza wielka litera, liczba albo liczebnik: kawałek literowanej nazwy, modelu albo skrótu."""
    s = re.sub(r"[^\w]", "", str(t))
    return bool(s) and (any(c.isdigit() for c in s) or (len(s) == 1 and s.isalpha() and s.isupper())
                        or s.lower() in _LICZEBNIKI)


def wtracenie_w_nazwie(words: list, i: int, j: int) -> str | None:
    """Powód, by nie wycinać automatem wtrącenia i..j: najwyżej dwie litery w ciągu bez pauzy (przerwy krótsze niż
    FRAZA) z co najmniej dwoma pojedynczymi literami albo liczebnikami obok, jak „E” w „Z V E ten” (ZV-E10)."""
    if any(len(_slowo_norm(words[k][2])) > 2 for k in range(i, j + 1)):
        return None
    n, k = 0, i - 1
    while k >= 0 and _znak_nazwy(words[k][2]) and float(words[k + 1][0]) - float(words[k][1]) < FRAZA:
        n, k = n + 1, k - 1
    k = j + 1
    while k < len(words) and _znak_nazwy(words[k][2]) and float(words[k][0]) - float(words[k - 1][1]) < FRAZA:
        n, k = n + 1, k + 1
    if n < 2:
        return None
    return ("nie wycięte automatem, bo stoi bez pauzy wśród pojedynczych liter i liczebników (literowana nazwa, model "
            "albo skrót), a wycinasz je ręcznie tylko wtedy, gdy w nagraniu to naprawdę wtrącenie")


def dociagnij(words: list, cisze: list) -> list[list]:
    """Granice słów z ASR (Parakeet: krok ok. 80 ms, słowa w zdaniu stykają się) → granice mowy w dźwięku:
    koniec słowa na początku ciszy, początek na jej końcu, gdy cisza zaczyna się albo kończy najwyżej DOCIAGNIJ
    od granicy i nie zjada słowa. Cisza w środku słowa i słowo całe w ciszy zostają bez zmian."""
    import bisect
    cisze = sorted([float(a), float(b)] for a, b in cisze)
    konce = [b for _a, b in cisze]
    out: list[list] = []
    for i, w in enumerate(words):
        s, e, t = float(w[0]), float(w[1]), w[2]
        prev_e = out[-1][1] if out else 0.0
        next_s = float(words[i + 1][0]) if i + 1 < len(words) else float("inf")
        k = bisect.bisect_right(konce, s - DOCIAGNIJ)          # cisze są posortowane i rozłączne
        while k < len(cisze) and cisze[k][0] < e + DOCIAGNIJ:
            a, b = cisze[k]
            k += 1
            if a <= s + 0.02 and b >= e - 0.02:
                continue                                   # słowo całe w ciszy: zostaje
            if s < a < e + DOCIAGNIJ and b >= e - 0.02 and a < next_s and a - s >= 0.04:
                e = a                                      # cisza zaczyna się przy końcu słowa
            if s - DOCIAGNIJ < b < e and a <= s + 0.02 and b > prev_e and e - b >= 0.04:
                s = b                                      # cisza kończy się przy początku słowa
        out.append([round(s, 3), round(e, 3), t])
    return out


def przerwa(words: list, k: int, dur: float) -> float:
    """Przerwa po słowie k (k = -1: przed pierwszym słowem)."""
    a = float(words[k][1]) if k >= 0 else 0.0
    b = float(words[k + 1][0]) if k + 1 < len(words) else dur
    return max(0.0, b - a)


def krawedz_po(words: list, k: int, dur: float) -> tuple[float, bool]:
    """Krawędź cięcia za zostającym słowem k: zapas min(200 ms, połowa przerwy), co najmniej 30 ms; (czas, ciasno)."""
    g = przerwa(words, k, dur)
    if g < 2 * ZAPAS_MIN:
        return round(float(words[k][1]) + g / 2, 3), True
    return round(float(words[k][1]) + min(ZAPAS_MAX, g / 2), 3), False


def krawedz_przed(words: list, k: int, dur: float) -> tuple[float, bool]:
    """Krawędź cięcia przed zostającym słowem k (zapas jak w krawedz_po)."""
    g = przerwa(words, k - 1, dur)
    if g < 2 * ZAPAS_MIN:
        return round(float(words[k][0]) - g / 2, 3), True
    return round(float(words[k][0]) - min(ZAPAS_MAX, g / 2), 3), False


def zakres_slow(words: list, i: int, j: int, dur: float) -> tuple[float, float, bool]:
    """Wycięcie słów i..j (włącznie): od krawędzi za słowem i−1 do krawędzi przed słowem j+1."""
    od, c1 = krawedz_po(words, i - 1, dur) if i > 0 else (0.0, False)
    do, c2 = krawedz_przed(words, j + 1, dur) if j + 1 < len(words) else (round(dur, 3), False)
    return od, do, c1 or c2


def zakres_ciszy(words: list, k: int, dur: float) -> tuple[float, float]:
    """Wycięcie przerwy po słowie k: zostaje zapas min(200 ms, ćwierć przerwy), co najmniej 30 ms, z każdej strony."""
    g = przerwa(words, k, dur)
    zap = min(ZAPAS_MAX, max(ZAPAS_MIN, g / 4))
    od = float(words[k][1]) + zap if k >= 0 else 0.0
    do = float(words[k + 1][0]) - zap if k + 1 < len(words) else dur
    return round(od, 3), round(do, 3)


def frazy(words: list) -> list[list[int]]:
    """Indeksy słów fraz: nowa fraza po przerwie ≥ FRAZA albo po końcu zdania."""
    out: list[list[int]] = []
    for i, w in enumerate(words):
        if out and (float(w[0]) - float(words[out[-1][-1]][1]) < FRAZA
                    and not _KONIEC_ZDANIA.search(str(words[out[-1][-1]][2]))):
            out[-1].append(i)
        else:
            out.append([i])
    return out


def zgodny_poczatek(a: list[str], b: list[str]) -> int:
    """Ile słów podejścia `a` powtarza początek `b`, gdy w powtórce jedno słowo może dojść albo wypaść („jak działa
    zegarek… jak naprawdę działa zegarek”, „w tym filmie… w filmie”): największa liczba zgodnych słów przy co
    najwyżej jednej różnicy w obrębie dopasowanego początku (za Scarlet, findRestarts, MIT). Pierwsze słowo musi się
    zgadzać: inaczej to nowe zdanie."""
    if not a or not b or a[0] != b[0]:
        return 0
    m = 0
    while m < min(len(a), len(b)) and a[m] == b[m]:
        m += 1
    best = m
    for da, db in ((0, 1), (1, 0)):                 # jedno słowo dodane w powtórce albo wypadło z niej
        i, j = m + da, m + db
        n = 0
        while i + n < len(a) and j + n < len(b) and a[i + n] == b[j + n]:
            n += 1
        if n:
            best = max(best, m + n)
    return best


def duble(words: list) -> list[tuple[int, int, int, str]]:
    """Wcześniejsze podejścia: (pierwsze, ostatnie słowo do wycięcia, pierwsze słowo podejścia, które zostaje, tekst).
    Fraza jest dublem, gdy następna fraza (wtrącenia pomijane) zaczyna się tak samo (zgodny_poczatek: jedno słowo
    może dojść albo wypaść): ≥ 2 wspólne słowa obejmujące połowę frazy albo ≥ 3, albo jedno słowo z ≥ 4 literami,
    gdy fraza ma tylko je. W środku frazy dubel to powtórzone od razu 2…8 słów, także z jednym słowem dodanym albo
    pominiętym w powtórce."""
    def tresc(f: list[int]) -> list[int]:
        return [i for i in f if not is_filler(str(words[i][2]))]
    fr = [f for f in frazy(words) if tresc(f)]
    out = []
    for k, f in enumerate(fr):
        idx = tresc(f)
        tok = [_slowo_norm(words[i][2]) for i in idx]
        if k + 1 < len(fr) and len(tok) <= DUBEL_SLOWA and \
                float(words[fr[k + 1][0]][0]) - float(words[f[-1]][1]) <= DUBEL_ODSTEP:
            nast = [_slowo_norm(words[i][2]) for i in tresc(fr[k + 1])]
            m = zgodny_poczatek(tok, nast)
            if (m >= 2 and (2 * m >= len(tok) or m >= 3)) or (m == len(tok) == 1 and len(tok[0]) >= 4):
                out.append((f[0], f[-1], fr[k + 1][0], " ".join(str(words[i][2]) for i in f)))
                continue
        p = 0                                       # powtórzenie od razu w środku frazy: „pokażę wam, pokażę wam jak”
        while p < len(idx):
            for n in range(min(8, (len(idx) - p) // 2), 1, -1):
                # dokładne powtórzenie albo z jednym słowem więcej/mniej w powtórce (długość n+1 albo n-1)
                for dn in (0, 1, -1):
                    q = p + n
                    if q + n + dn > len(idx) or n + dn < 2:
                        continue
                    if (dn == 0 and tok[p:q] == tok[q:q + n]) or \
                            (dn and zgodny_poczatek(tok[p:q], tok[q:q + n + dn]) >= n - (dn < 0) and n >= 3):
                        out.append((idx[p], idx[q - 1], idx[q], " ".join(str(words[i][2]) for i in idx[p:q])))
                        p = q
                        break
                else:
                    continue
                break
            else:
                p += 1
    return out


KROTKI_KAWALEK = 1.0    # zostający kawałek krótszy niż tyle między dwoma cięciami brzmi jak jąkanie
CISZA_ZOSTAJE = 1.5     # przerwa dłuższa niż tyle, która po cięciu dalej gra, idzie do audytu


def audyt_zlaczy(words: list, segs: list, dur: float) -> list[dict]:
    """Co słychać na każdym złączu po cięciu i co zostało w zmontowanym filmie (za Scarlet: dialogue_check_repeats,
    piecesLeft, keptSilences; MIT): słowo albo fraza zagrane dwa razy przez złącze, krótki kawałek między cięciami,
    który brzmi jak jąkanie, i długa cisza, która została. Czasy źródła; agent decyduje, audyt tylko mierzy."""
    def zostaje(w) -> bool:
        sr = (float(w[0]) + float(w[1])) / 2
        return any(a <= sr < b for a, b in segs)
    kept = [(i, w) for i, w in enumerate(words) if zostaje(w)]
    out: list[dict] = []
    granice = {round(float(b), 3) for a, b in segs[:-1]}
    for n in range(len(kept) - 1):
        (i, w), (j, v) = kept[n], kept[n + 1]
        if j == i + 1 and not any(float(w[1]) <= g <= float(v[0]) for g in granice):
            gap = float(v[0]) - float(w[1])
            if gap > CISZA_ZOSTAJE:
                out.append({"rodzaj": "cisza", "slowo": i, "t": round(float(w[1]), 3), "sek": round(gap, 2),
                            "opis": f"zostaje cisza {gap:.1f} s po „{w[2]}”"})
            continue
        # złącze: między w i v coś wycięto; ile słów przed złączem powtarza się zaraz za nim
        przed = [_slowo_norm(x[2]) for _k, x in kept[max(0, n - 3):n + 1]]
        po = [_slowo_norm(x[2]) for _k, x in kept[n + 1:n + 5]]
        for dl in range(min(3, len(przed)), 0, -1):
            if przed[-dl:] == po[:dl] and any(len(t) > 1 for t in przed[-dl:]):
                tekst = " ".join(str(x[2]) for _k, x in kept[n + 1 - dl:n + 1])
                out.append({"rodzaj": "powtorzenie", "slowo": j, "t": round(float(v[0]), 3), "slow": dl,
                            "opis": f"„{tekst}” gra dwa razy przez złącze: wytnij pierwsze albo drugie"})
                break
    for a, b in segs:
        wewn = [(i, w) for i, w in kept if a <= (float(w[0]) + float(w[1])) / 2 < b]
        if 0 < a and b < dur and b - a < KROTKI_KAWALEK and 0 < len(wewn) <= 2:
            out.append({"rodzaj": "krotki_kawalek", "slowo": wewn[0][0], "t": round(float(a), 3),
                        "sek": round(b - a, 2), "opis": f"kawałek {b - a:.2f} s („"
                        + " ".join(str(w[2]) for _i, w in wewn) + "”) między dwoma cięciami brzmi jak jąkanie"})
    return sorted(out, key=lambda d: d["t"])


def decyzja(words: list, dur: float, rodzaj: str, i: int, j: int, powod: str) -> dict:
    """Decyzja edl.json: wycięcie słów i..j z krawędziami z zakres_slow."""
    od, do, ciasno = zakres_slow(words, i, j, dur)
    d = {"rodzaj": rodzaj, "slowa": [i, j], "od": od, "do": do, "sek": round(do - od, 3),
         "tekst": " ".join(str(w[2]) for w in words[i:j + 1]), "powod": powod, "aktywna": True}
    if ciasno:
        d["uwaga"] = "ciasno: słowa stykają się, krawędź na środku przerwy krótszej niż 60 ms"
    return d


def plan_decyzji(words: list, dur: float, cisza: float = CISZA, dubel: bool = True,
                 wypelniacze: bool = False) -> list[dict]:
    """Plan cięcia: cisza dłuższa niż `cisza` (pole `przerwa` = cała przerwa), duble, wtrącenia; id od 1 w kolejności."""
    out = []
    for k in range(-1, len(words)):
        g = przerwa(words, k, dur)
        if g > cisza and words:
            od, do = zakres_ciszy(words, k, dur)
            if do - od > 0.05:
                gdzie = ("przed pierwszym słowem" if k < 0 else "po ostatnim słowie" if k + 1 >= len(words)
                         else f"między „{words[k][2]}” a „{words[k + 1][2]}”")
                out.append({"rodzaj": "cisza", "po_slowie": k, "od": od, "do": do, "sek": round(do - od, 3),
                            "przerwa": round(g, 3), "tekst": f"cisza {g:.2f} s {gdzie}",
                            "powod": f"cisza {g:.2f} s, zostaje oddech {g - (do - od):.2f} s", "aktywna": True})
    if dubel:
        for i, j, z, _txt in duble(words):
            out.append(decyzja(words, dur, "dubel", i, j,
                               f"dubel: to samo zaczyna się od słowa {z} („{words[z][2]}”), zostaje ostatnie podejście"))
    if wypelniacze:
        i = 0
        while i < len(words):
            if is_filler(str(words[i][2])):
                j = i
                while j + 1 < len(words) and is_filler(str(words[j + 1][2])):
                    j += 1
                d = decyzja(words, dur, "wypelniacz", i, j, "wtrącenie bez treści")
                wstrzymana = wtracenie_w_nazwie(words, i, j)
                if wstrzymana:          # zostaje w planie wyłączona, z powodem widocznym w ciecie.py tekst
                    d.update(aktywna=False, wstrzymana=wstrzymana)
                out.append(d)
                i = j + 1
            else:
                i += 1
    out.sort(key=lambda d: (d["od"], d["do"]))
    for n, d in enumerate(out, 1):
        d["id"] = n
    return out


def segmenty_ciec(dur: float, words: list, decyzje: list) -> list[list[float]]:
    """Kawałki źródła, które zostają: [0, dur] bez aktywnych decyzji; kawałek bez słowa krótszy niż MIN_KAWALEK
    wypada."""
    wyc = sorted([float(d["od"]), float(d["do"])] for d in decyzje if d.get("aktywna", True))
    scal: list[list[float]] = []
    for a, b in wyc:
        if scal and a <= scal[-1][1]:
            scal[-1][1] = max(scal[-1][1], b)
        else:
            scal.append([a, b])
    out, t = [], 0.0
    for a, b in scal + [[dur, dur]]:
        if a > t:
            out.append([round(t, 3), round(a, 3)])
        t = max(t, b)
    return [s for s in out if s[1] - s[0] >= MIN_KAWALEK
            or any(s[0] <= (float(w[0]) + float(w[1])) / 2 < s[1] for w in words)]


def w_slowie(words: list, segs: list, dur: float) -> list[dict]:
    """Krawędzie kawałków, które leżą w słowie (czas źródła)."""
    out = []
    for a, b in segs:
        for e, strona in ((a, "początek kawałka"), (b, "koniec kawałka")):
            if 0.0 < e < dur:
                for s, k, t in words:
                    if float(s) + W_SLOWIE < e < float(k) - W_SLOWIE:
                        out.append({"krawedz": e, "strona": strona, "slowo": t, "zrodlo": [s, k]})
    return out


def mowa_v2(data: dict, cisze: list) -> dict:
    """Analiza mowy v1 (granice słów prosto z ASR) → v2: te same słowa dociągnięte do ciszy, plan i krawędzie."""
    return speech_data(data.get("words") or [], data.get("silences") or [], data.get("duration"), cisze)


def proxy_key(src: Path, sdr: str = "") -> str:
    st = src.stat()
    return hashlib.sha1(f"{src}|{st.st_size}|{int(st.st_mtime)}{'|sdr' if sdr else ''}".encode()).hexdigest()[:20]


def proxy_command(src: Path, out: Path, ffmpeg: str = "ffmpeg", sdr: str = "") -> list[str]:
    """Kopia do podglądu, którą odtworzy każda przeglądarka: WebM VP9 do 540 p, klatka kluczowa co 0,5 s
    (szybkie przewijanie), szybkie kodowanie. Eksport i tak bierze oryginał. `sdr` (probe): film HDR dostaje
    podgląd po przeliczeniu kolorów, więc w edytorze widać to samo co w eksporcie."""
    return [ffmpeg, "-nostdin", "-hide_banner", "-y", "-loglevel", "error", "-i", str(src),
            "-vf", f"scale=-2:'min(540,ih)':flags=bilinear,{sdr + ',' if sdr else ''}format=yuv420p",
            "-c:v", "libvpx-vp9", "-deadline", "realtime",
            "-cpu-used", "8", "-row-mt", "1", "-b:v", "1200k", "-g", "15", "-c:a", "libopus", "-b:a", "96k", "-ac", "2",
            "-f", "webm", str(out)]


# ------------------------------------------------------------------ podgląd pracy Wideografa na żywo
# Tryb na żywo edytora (hq/web/src/45-nazywo.js, docs/HQ.md „Edytor filmów”) pyta co kilka sekund o katalog zadania
# kanbana. Odpowiedź składa się z samych scandir/stat (bez ffmpeg, ffprobe i podprocesów): katalog filmu w out/
# (najświeższy podkatalog z plikami wideo), etapy toru nagrań (skill `nagranie`) z plikami i czasem, filmy po kolei,
# najnowszy skończony film i plan cięcia z edl.json (czytany tylko po zmianie pliku).
NAZYWO_ID = re.compile(r"^t_[0-9a-f]{4,32}$")
NAZYWO_SPOCZYNEK = 4.0       # plik wideo bez zmian od tylu sekund jest skończony (ffmpeg już do niego nie pisze)
NAZYWO_GLEBIA = 3            # out/wideo/<film>/ to głębokość 2; głębiej tor niczego nie kładzie
_NAZYWO_WIDEO = frozenset(ext[1:] for ext in VIDEO_EXT)
NAZYWO_POMIN = re.compile(r"^(qa|dzwieki|lektor|node_modules)$|\.maska$|-sciezki$", re.I)
# etapy w kolejności toru; plik należy do pierwszego pasującego etapu, szukając od końca toru (pion-dzwiek.mp4 to
# głośność, nie kadr; stabilne.mowa.json to transkrypcja pod cięcie, nie stabilizacja)
NAZYWO_ETAPY = ("stabilizacja", "ciecie", "kolor", "kadr", "glosnosc", "napisy", "kontrola")
NAZYWO_WZORY = (
    ("kontrola", re.compile(r"^qa\b|kontrol|sprawdz", re.I)),
    ("napisy", re.compile(r"napis|(?<!\.auto)\.srt$", re.I)),
    ("glosnosc", re.compile(r"glos|dzwiek|lufs|loud", re.I)),
    ("kadr", re.compile(r"pion|kadr|przytnij|rozmyte|poziom|kwadrat|9x16|16x9|4x5|1x1", re.I)),
    ("kolor", re.compile(r"kolor|grade|look", re.I)),
    ("ciecie", re.compile(r"ciec|^edl\b|\.mowa\.json$|\.slowa\.json$|\.auto\.srt$", re.I)),
    ("stabilizacja", re.compile(r"stabil|drzen|ruch", re.I)),
)


def nazywo_etap(nazwa: str) -> str | None:
    """Etap toru, do którego należy plik albo katalog roboczy o tej nazwie; None = nieznany."""
    for etap, wzor in NAZYWO_WZORY:
        if wzor.search(nazwa):
            return etap
    return None


def nazywo_katalog(ws: Path | str, korzenie: list[Path]) -> Path | None:
    """Katalog zadania po rozwinięciu ścieżki, tylko wewnątrz dozwolonych korzeni panelu (hq_core.Roots.allowed)."""
    try:
        p = Path(ws).resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    if not p.is_dir():
        return None
    for r in korzenie:
        try:
            p.relative_to(r)
        except ValueError:
            continue
        return p
    return None


def _nazywo_wpisy(d: Path) -> list[os.DirEntry]:
    try:
        with os.scandir(d) as it:
            return [e for e in it if not e.name.startswith(".") and not e.is_symlink()]
    except OSError:
        return []


def _nazywo_film(out: Path) -> tuple[Path | None, list[tuple[str, bool, int, int]]]:
    """Katalog filmu w out/: ten, którego plik wideo zmienił się ostatnio (gotowy `<film>-<format>.mp4` piętro wyżej
    liczy się do katalogu <film>/), i jego wpisy [(nazwa, katalog?, mtime_ns, rozmiar)] (pliki z piętra wyżej też)."""
    najlepszy, nazwa, czas = None, "", -1
    wpisy_wg: dict[Path, list[tuple[str, bool, int, int]]] = {}
    kolejka = [(out, 0)]
    while kolejka:
        d, gl = kolejka.pop()
        wpisy = []
        for e in _nazywo_wpisy(d):
            try:
                st = e.stat(follow_symlinks=False)
                katalog = e.is_dir(follow_symlinks=False)
            except OSError:
                continue
            wpisy.append((e.name, katalog, st.st_mtime_ns, st.st_size))
            if katalog:
                if gl < NAZYWO_GLEBIA and not NAZYWO_POMIN.search(e.name) and not e.name.endswith("-ciecia"):
                    kolejka.append((Path(e.path), gl + 1))
            elif st.st_mtime_ns > czas and e.name.rsplit(".", 1)[-1].lower() in _NAZYWO_WIDEO:
                najlepszy, nazwa, czas = d, e.name, st.st_mtime_ns
        wpisy_wg[d] = wpisy
    if najlepszy is None:
        return None, []
    # Tylko dla najnowszego filmu sprawdzamy, czy należy do podkatalogu piętro niżej.
    podkatalogi = {n for n, k, _, _ in wpisy_wg[najlepszy] if k and wpisy_wg.get(najlepszy / n)}
    katalog_filmu = next((najlepszy / s for s in podkatalogi if nazwa.startswith((s + "-", s + "."))), najlepszy)
    wpisy = wpisy_wg[katalog_filmu]
    if katalog_filmu != out:
        prefiksy = (katalog_filmu.name + "-", katalog_filmu.name + ".")
        wpisy.extend(w for w in wpisy_wg[katalog_filmu.parent]
                     if not w[1] and w[0].startswith(prefiksy) and media_kind(w[0]) == "video")
    return katalog_filmu, wpisy


def _nazywo_plan(edl: dict) -> dict:
    w = edl.get("wynik") or {}
    return {k: w.get(k) for k in ("ciec", "wyciete_s", "przed_s", "po_s")}


class NaZywo:
    """Stan katalogu zadania dla trybu na żywo; skan i plan cięcia pamiętane po mtime (bez zmiany plików kolejne
    pytanie to scandir i porównanie krotek, edl.json czytany tylko po zmianie)."""

    def __init__(self) -> None:
        self._skan: dict[str, tuple[tuple, dict]] = {}
        self._edl: dict[str, tuple[tuple, dict | None]] = {}

    def _wczytaj_edl(self, p: Path, klucz: tuple) -> dict | None:
        hit = self._edl.get(str(p))
        if hit and hit[0] == klucz:
            return hit[1]
        try:
            d = json.loads(p.read_text(encoding="utf-8"))
            plan = _nazywo_plan(d) if isinstance(d, dict) else None
        except (OSError, ValueError):
            plan = None
        if len(self._edl) > 64:
            self._edl.clear()
        self._edl[str(p)] = (klucz, plan)
        return plan

    def stan(self, ws: Path, teraz: float) -> dict:
        out = ws / "out"
        katalog, wpisy = _nazywo_film(out if out.is_dir() else ws)
        if katalog is None:
            return {"katalog": None, "etapy": [], "wideo": [], "film": None, "plan": None, "edl": None, "mowa": None,
                    "projekt": None}
        podpis = tuple(sorted(wpisy))
        hit = self._skan.get(str(katalog))
        if hit and hit[0] == podpis:
            baza = hit[1]
        else:
            baza = self._zbuduj(katalog, wpisy)
            if len(self._skan) > 64:
                self._skan.clear()
            self._skan[str(katalog)] = (podpis, baza)
        # skończony = bez zmian od NAZYWO_SPOCZYNEK s; liczone przy każdym pytaniu (zależy od zegara, nie od plików)
        wideo = [{**v, "gotowy": teraz - v["mtime"] >= NAZYWO_SPOCZYNEK} for v in baza["wideo"]]
        film = next((v for v in reversed(wideo) if v["gotowy"]), None)
        return {**baza, "wideo": wideo, "film": film}

    def _zbuduj(self, katalog: Path, wpisy: list[tuple[str, bool, int, int]]) -> dict:
        etapy = {e: {"id": e, "pliki": [], "czas": 0.0} for e in NAZYWO_ETAPY}
        inne, wideo, edl, mowa = [], [], None, None
        for n, k, m, s in sorted(wpisy, key=lambda x: x[2]):
            sek = m / 1e9
            sciezka = (katalog / n) if not k else None
            if sciezka is not None and not (katalog / n).is_file():      # plik z piętra wyżej (gotowy film)
                sciezka = katalog.parent / n
            # nazwa katalogu filmu („rolka-vlog-9x16”) nie wybiera etapu: gotowy `<film>.mp4` to osobny film, nie kadr
            etap = nazywo_etap(n[len(katalog.name):] if n.startswith(katalog.name) else n)
            jest_wideo = not k and media_kind(n) == "video"
            if etap is None and not jest_wideo:
                continue
            if etap is None:
                etap = f"plik:{n}"
                inne.append({"id": etap, "nazwa": n, "pliki": [n], "czas": sek})
            else:
                etapy[etap]["pliki"].append(n)
                etapy[etap]["czas"] = max(etapy[etap]["czas"], sek)
            if jest_wideo:
                wideo.append({"path": sciezka.as_posix(), "nazwa": n, "etap": etap, "mtime": sek, "rozmiar": s})
            elif n == "edl.json":
                edl = {"path": sciezka.as_posix(), "mtime": sek, "klucz": (m, s)}
            elif n.endswith(".mowa.json") and (mowa is None or sek >= mowa["mtime"]):
                mowa = {"path": sciezka.as_posix(), "mtime": sek}
        plan = self._wczytaj_edl(Path(edl["path"]), edl.pop("klucz")) if edl else None
        # film z projektem edytora (`ciecie.py projekt` na końcu toru: ciecie.edycja.json obok ciecie.mp4): „Edytuj” po
        # końcu zadania otwiera go z cięciami, kolorem i napisami agenta; bez projektu najnowszy film
        nazwy = {n for n, *_ in wpisy}
        projekt = next((v for v in reversed(wideo) if f"{Path(v['nazwa']).stem}.edycja.json" in nazwy), None)
        return {"katalog": katalog.as_posix(), "etapy": [*etapy.values(), *inne], "wideo": wideo,
                "plan": plan, "edl": edl, "mowa": mowa, "projekt": projekt and {"path": projekt["path"], "nazwa": projekt["nazwa"]}}
