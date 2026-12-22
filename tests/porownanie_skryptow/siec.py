"""Przypadki porównania skryptów sieci: seo_check, indexnow, fakty (bez zewnętrznych usług).

Każdy przypadek to (nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
"""

from __future__ import annotations

import json
import struct


def _png(w: int = 1200, h: int = 630) -> bytes:
    return b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x00\rIHDR" + struct.pack(">II", w, h) + b"\x08\x02\x00\x00\x00"


GOOD_HTML = """<!doctype html>
<html lang="pl"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Serum Nova: lekkie serum z witaminą C</title>
<meta name="description" content="Serum Nova z 15% witaminą C rozjaśnia skórę w 4 tygodnie. Sprawdź skład, opinie i ceny w sklepie Nova Kosmetyki.">
<link rel="canonical" href="https://nova.example/serum">
<link rel="icon" href="/favicon.svg"><link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="manifest" href="/site.webmanifest"><meta name="theme-color" content="#112233">
<meta property="og:title" content="Serum Nova"><meta property="og:description" content="Serum z witaminą C">
<meta property="og:image" content="https://nova.example/og.png"><meta property="og:url" content="https://nova.example/serum">
<meta property="og:type" content="product"><meta name="twitter:card" content="summary_large_image">
<script type="application/ld+json">{"@context":"https://schema.org","@graph":[{"@type":"Product","name":"Nova"},{"@type":"Organization"}]}</script>
</head><body><header><nav><a href="/">Start</a> <a href="/serum">Serum</a> <a href="/kontakt">Kontakt</a></nav></header>
<main><h1>Serum Nova</h1><h2>Skład</h2><img src="a.webp" alt="Butelka serum Nova" width="800" height="600">
<img src="/ozdobnik.svg" alt="" width="40" height="40"></main><footer>© Nova Kosmetyki</footer></body></html>
"""

GOOD_DESC = (
    "Serum Nova z 15% witaminą C rozjaśnia skórę w 4 tygodnie. "
    "Sprawdź skład, opinie i ceny w sklepie Nova Kosmetyki."
)

BROKEN_HTML = (
    '<html><head><meta name="robots" content="noindex,follow">'
    '<script type="application/ld+json">{zly json</script></head>'
    '<body><h2>a</h2><h4>b</h4><img src="x.jpg"></body></html>'
)

LINKS_HTML = (
    "<html lang=pl><head><title>Kawiarnia Ziarno w Krakowie</title></head><body><h1>A</h1><h2>B</h2><h2>C</h2>"
    "<a href='/Oferta_Kawy.php'>x</a><a href='/sklep?id=123'>y</a></body></html>"
)


def _strona(tytul: str, sciezka: str, opis: str = "") -> str:
    opis = opis or f"{tytul}: opis strony dla wyszukiwarki, unikalny dla tej podstrony i dość długi, żeby przejść."
    return (
        GOOD_HTML.replace("Serum Nova: lekkie serum z witaminą C", tytul)
        .replace("https://nova.example/serum", "https://nova.example" + sciezka)
        .replace(GOOD_DESC, opis)
    )


def _strona_404() -> str:
    return (
        GOOD_HTML.replace('<link rel="canonical" href="https://nova.example/serum">', "")
        .replace("<title>", '<meta name="robots" content="noindex"><title>')
        .replace("Serum Nova: lekkie serum z witaminą C", "Nie ma takiej strony: Nova Kosmetyki")
    )


ROBOTS = b"User-agent: *\nAllow: /\nSitemap: https://nova.example/sitemap-index.xml\n"
SITEMAP = (
    b"<urlset><url><loc>https://nova.example/</loc></url>"
    b"<url><loc>https://nova.example/serum/</loc></url></urlset>"
)


def _dist_dobry(og: bytes | None = None) -> dict[str, bytes]:
    strony = {
        "index.html": _strona("Nova Kosmetyki: serum i kremy z witaminą C", "/"),
        "serum/index.html": _strona("Serum Nova: lekkie serum z witaminą C", "/serum/"),
        "404.html": _strona_404(),
    }
    pliki = {f"dist/{rel}": html.encode("utf-8") for rel, html in strony.items()}
    pliki["dist/robots.txt"] = ROBOTS
    pliki["dist/llms.txt"] = b"# Nova\n"
    pliki["dist/og.png"] = og if og is not None else _png()
    pliki["dist/sitemap-0.xml"] = SITEMAP
    return pliki


def _dist_zly() -> dict[str, bytes]:
    strony = {
        "index.html": _strona("Nova Kosmetyki: serum i kremy z witaminą C", "/"),
        "serum/index.html": _strona("Serum Nova: lekkie serum z witaminą C", "/serum/"),
        "kontakt.html": _strona("Serum Nova: lekkie serum z witaminą C", "/kontakt"),
    }
    pliki = {f"dist/{rel}": html.encode("utf-8") for rel, html in strony.items()}
    pliki["dist/robots.txt"] = ROBOTS
    pliki["dist/llms.txt"] = b"# Nova\n"
    pliki["dist/sitemap-0.xml"] = SITEMAP
    return pliki


KLUCZ = "0123456789abcdef" + "0123456789abcdef"
PUBLIC_KEY = {f"public/{KLUCZ}.txt": (KLUCZ + "\n").encode("utf-8")}

GUS = "W 2025 roku piekarnie sprzedały 3 500 000 bochenków. Średnio klient czekał 7 minut."
BLOG = "Podobno 40% klientów wychodzi z kolejki."


def _szablon(temat: str = "", dlugosc: int = 90) -> dict:
    return {
        "wersja": 1,
        "temat": temat or "<temat filmu>",
        "dlugosc_s": dlugosc,
        "stan_na": "<RRRR-MM-DD>",
        "przeslanie": "<jedno zdanie: co widz wie po filmie, czego nie wiedział>",
        "zaskoczenie": "<najmniej oczywista rzecz w temacie, z przypisem [n]>",
        "sytuacja": "<konkretna sytuacja widza, którą da się narysować: kto, gdzie, co mu się dzieje>",
        "geneza": "<skąd się wzięło: kto, kiedy, jaki problem rozwiązywało [n]>",
        "mechanizm": [{"krok": "<co się dzieje>", "po_co": "<dlaczego tak>", "przyklad": "<liczba albo przykład [n]>"}],
        "granice": ["<z czym się myli, gdzie nie działa, częsty błąd>"],
        "spory": ["<kto twierdzi co i na jakiej podstawie [n]; zmiany z ostatnich 2 lat>"],
        "przypadki": [{"opis": "<prawdziwy przypadek, udany albo porażka>", "udany": True, "zrodla": [1]}],
        "liczby": [{
            "id": "L1",
            "wartosc": "<np. 3,5 mln>",
            "jednostka": "<np. bochenków rocznie>",
            "twierdzenie": "<pełne zdanie z faktem>",
            "zrodla": [1],
            "tier": "A",
            "skala": "<przeliczenie, które czuć: np. jeden co 9 sekund>",
            "data": "<rok albo stan na>",
        }],
        "analogie": [{
            "analogia": "<np. kolejka w piekarni>",
            "pasuje": "<co oddaje dobrze>",
            "psuje_sie": "<gdzie zaczyna kłamać: tam jej nie ciągniemy>",
        }],
        "slowniczek": [{
            "termin": "<np. Next.js>",
            "prosto": "<po ludzku, jednym zdaniem>",
            "wymowa": "<jak czytać po polsku, np. nekst dżej es; puste, gdy oczywiste>",
        }],
        "przykladowe": ["<wartość pokazowa na makiecie, np. cena 49 zł w przykładowym sklepie: oznaczona jako przykład>"],
        "niepewne": ["<twierdzenie, którego nie potwierdziło źródło A–C: nie trafia do lektora ani na ekran>"],
    }


def _brief(**zmiany) -> dict:
    b = {
        "temat": "Kolejka w piekarni",
        "dlugosc_s": 90,
        "przeslanie": "Kolejka rośnie przez zmienność, nie przez piekarza.",
        "sytuacja": "Wchodzisz do piekarni o siódmej, przed tobą dziesięć osób.",
        "liczby": [
            {
                "id": "L1",
                "wartosc": "3,5 mln",
                "jednostka": "bochenków",
                "twierdzenie": "W 2025 sprzedano 3,5 mln bochenków.",
                "zrodla": [1],
                "tier": "A",
                "skala": "jeden co 9 sekund",
                "data": "2025",
            },
            {
                "id": "L2",
                "wartosc": "7",
                "jednostka": "minut",
                "twierdzenie": "Klient czeka średnio 7 minut.",
                "zrodla": [1, 2],
                "tier": "A",
                "skala": "tyle, co zaparzenie kawy",
                "data": "2025",
            },
            {
                "id": "L3",
                "wartosc": "12",
                "jednostka": "osób",
                "twierdzenie": "W szczycie stoi 12 osób.",
                "zrodla": [1],
                "tier": "A",
                "skala": "-",
                "data": "2025",
            },
        ],
        "analogie": [
            {"analogia": "lejek", "pasuje": "przepustowość", "psuje_sie": "ludzie nie są płynem"},
            {"analogia": "autostrada", "pasuje": "korek z falą", "psuje_sie": "w piekarni nikt nie zmienia pasa"},
            {"analogia": "kasa w sklepie", "pasuje": "jedno okienko", "psuje_sie": "–"},
        ],
        "slowniczek": [
            {
                "termin": "Little's law",
                "prosto": "ile osób stoi = jak szybko przychodzą × jak długo czekają",
                "wymowa": "prawo Littla",
            }
        ],
        "niepewne": ["40% klientów wychodzi z kolejki [3]"],
    }
    b.update(zmiany)
    return b


def _json_bytes(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False, indent=1) + "\n").encode("utf-8")


def _rejestr_good() -> dict[str, bytes]:
    rejestr = {
        "version": 1,
        "sources": [
            {"id": 1, "tier": "A", "tekst": "gus.txt"},
            {"id": 2, "tier": "B"},
        ],
    }
    return {
        "out/fakty.json": _json_bytes(_brief(liczby=_brief()["liczby"][:2])),
        "out/zrodla.json": _json_bytes(rejestr),
        "out/gus.txt": GUS.encode("utf-8"),
    }


def _rejestr_bad() -> dict[str, bytes]:
    rejestr = {
        "version": 1,
        "sources": [
            {"id": 1, "tier": "A", "tekst": "gus.txt"},
            {"id": 2, "tier": "B"},
            {"id": 3, "tier": "D", "quotes": [{"text": BLOG}]},
        ],
    }
    zle = _brief(
        liczby=[
            {"id": "L1", "wartosc": "40%", "twierdzenie": "40% wychodzi", "zrodla": [3]},
            {"id": "L1", "wartosc": "7", "twierdzenie": "czeka 7 minut", "zrodla": [2]},
            {"id": "L3", "wartosc": "3,5 mln", "twierdzenie": "sprzedaż", "zrodla": [1], "tier": "A+"},
            {"id": "L4", "wartosc": "siedem", "twierdzenie": "czeka", "zrodla": [9]},
            {"id": "L5", "wartosc": "7", "twierdzenie": "czeka", "zrodla": "1"},
            {"id": "L6", "wartosc": "7", "twierdzenie": "czeka", "zrodla": [2, 1], "tier": "A"},
        ],
        analogie=[{"analogia": "lejek", "pasuje": "x"}],
        slowniczek=[],
        niepewne=[],
    )
    return {
        "out/fakty.json": _json_bytes(zle),
        "out/zrodla.json": _json_bytes(rejestr),
        "out/gus.txt": GUS.encode("utf-8"),
    }


def _szablon_120() -> bytes:
    return _json_bytes(_szablon("Kolejki", 120))


def przypadki():
    # ---------------------------------------------------------------- seo_check
    yield (
        "seo_check: clean_page_json",
        ["index.html", "--json"],
        {"index.html": GOOD_HTML.encode("utf-8")},
        b"",
    )
    yield (
        "seo_check: broken_page",
        ["broken.html"],
        {"broken.html": BROKEN_HTML.encode("utf-8")},
        b"",
    )
    yield (
        "seo_check: title_warning_json",
        ["index.html", "--json"],
        {"index.html": GOOD_HTML.replace("Serum Nova: lekkie serum z witaminą C", "Nova").encode("utf-8")},
        b"",
    )
    html = (
        GOOD_HTML.replace('href="https://nova.example/serum"', 'href="/serum"')
        .replace('alt="Butelka serum Nova"', 'alt="TODO"')
        .replace('alt=""', 'alt="ozdobnik.svg"')
        .replace("<header><nav>", "<div><div>")
        .replace("</nav></header>", "</div></div>")
    )
    yield (
        "seo_check: canonical_alt_landmarks_json",
        ["index.html", "--json"],
        {"index.html": html.encode("utf-8")},
        b"",
    )
    html = GOOD_HTML.replace("<main>", '<div role="main">').replace("</main>", "</div>")
    yield (
        "seo_check: aria_main_json",
        ["index.html", "--json"],
        {"index.html": html.encode("utf-8")},
        b"",
    )
    yield (
        "seo_check: links_slugs_robots_json",
        ["index.html", "--json"],
        {"index.html": LINKS_HTML.encode("utf-8")},
        b"",
    )
    yield (
        "seo_check: dir_good",
        ["--dir", "dist", "--base-url", "https://nova.example"],
        _dist_dobry(),
        b"",
    )
    yield (
        "seo_check: dir_good_json",
        ["--dir", "dist", "--base-url", "https://nova.example", "--json"],
        _dist_dobry(),
        b"",
    )
    yield (
        "seo_check: dir_og_wrong_size",
        ["--dir", "dist", "--base-url", "https://nova.example"],
        _dist_dobry(og=_png(800, 800)),
        b"",
    )
    yield (
        "seo_check: dir_bad",
        ["--dir", "dist"],
        _dist_zly(),
        b"",
    )
    yield (
        "seo_check: dir_missing",
        ["--dir", "nie-ma"],
        {},
        b"",
    )
    yield (
        "seo_check: no_args",
        [],
        {},
        b"",
    )
    yield (
        "seo_check: help",
        ["--help"],
        {},
        b"",
    )

    # ---------------------------------------------------------------- indexnow
    yield (
        "indexnow: klucz_existing_json",
        ["klucz", "public", "--json"],
        dict(PUBLIC_KEY),
        b"",
    )
    yield (
        "indexnow: klucz_existing_text",
        ["klucz", "public"],
        dict(PUBLIC_KEY),
        b"",
    )
    yield (
        "indexnow: zglos_localhost",
        ["zglos", "https://localhost:4321", "--klucz", KLUCZ],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_http",
        ["zglos", "http://nova.pl", "--klucz", KLUCZ],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_ip",
        ["zglos", "https://127.0.0.1", "--klucz", KLUCZ],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_missing_key",
        ["zglos", "https://nova.pl", "--katalog", "pusty"],
        {"pusty/robots.txt": b"User-agent: *\n"},
        b"",
    )
    yield (
        "indexnow: zglos_invalid_key",
        ["zglos", "https://nova.pl", "--klucz", "krotki"],
        {},
        b"",
    )
    yield (
        "indexnow: help",
        ["--help"],
        {},
        b"",
    )
    yield (
        "indexnow: klucz_help",
        ["klucz", "--help"],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_help",
        ["zglos", "--help"],
        {},
        b"",
    )
    yield (
        "indexnow: no_args",
        [],
        {},
        b"",
    )
    yield (
        "indexnow: bad_cmd",
        ["zle"],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_missing_strona",
        ["zglos"],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_url_missing_value",
        ["zglos", "x", "--url"],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_json_explicit",
        ["zglos", "x", "--json=1"],
        {},
        b"",
    )
    yield (
        "indexnow: zglos_unknown",
        ["zglos", "x", "--zle"],
        {},
        b"",
    )

    # ------------------------------------------------------------------- fakty
    yield (
        "fakty: szablon_create",
        ["szablon", "-o", "out/fakty.json", "--temat", "Kolejki", "--dlugosc", "120"],
        {},
        b"",
    )
    yield (
        "fakty: szablon_exists",
        ["szablon", "-o", "out/fakty.json"],
        {"out/fakty.json": b"{}\n"},
        b"",
    )
    yield (
        "fakty: szablon_nadpisz",
        ["szablon", "-o", "out/fakty.json", "--nadpisz", "--temat", "Kolejki", "--dlugosc", "120"],
        {"out/fakty.json": b"stara tresc\n"},
        b"",
    )
    yield (
        "fakty: sprawdz_template_json",
        ["sprawdz", "out/fakty.json", "--json"],
        {"out/fakty.json": _szablon_120()},
        b"",
    )
    yield (
        "fakty: sprawdz_good_with_rejestr",
        ["sprawdz", "out/fakty.json"],
        _rejestr_good(),
        b"",
    )
    yield (
        "fakty: sprawdz_bad_with_rejestr_json",
        ["sprawdz", "out/fakty.json", "--json"],
        _rejestr_bad(),
        b"",
    )
    yield (
        "fakty: sprawdz_no_rejestr_json",
        ["sprawdz", "inny/fakty.json", "--json"],
        {"inny/fakty.json": _json_bytes(_brief())},
        b"",
    )
    yield (
        "fakty: sprawdz_missing_file",
        ["sprawdz", "brak.json"],
        {},
        b"",
    )
    yield (
        "fakty: sprawdz_bad_json",
        ["sprawdz", "zly.json"],
        {"zly.json": b"{"},
        b"",
    )
    yield (
        "fakty: sprawdz_warnings_200_json",
        ["sprawdz", "out/fakty.json", "--rejestr", "out/zrodla.json", "--dlugosc", "200", "--json"],
        {
            "out/fakty.json": _json_bytes(
                _brief(
                    liczby=[{"id": "L1", "wartosc": "3,5 mln", "twierdzenie": "x", "zrodla": [1]}],
                    analogie=[],
                    slowniczek=[],
                    niepewne=[],
                    dlugosc_s=200,
                )
            ),
            "out/zrodla.json": _json_bytes({"version": 1, "sources": [{"id": 1, "tier": "A", "tekst": "gus.txt"}]}),
            "out/gus.txt": GUS.encode("utf-8"),
        },
        b"",
    )
    yield (
        "fakty: help",
        ["--help"],
        {},
        b"",
    )
    yield (
        "fakty: no_args",
        [],
        {},
        b"",
    )
    yield (
        "fakty: bad_dlugosc",
        ["szablon", "--dlugosc", "abc"],
        {},
        b"",
    )
