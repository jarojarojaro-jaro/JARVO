"""Przypadki porównania skryptów stron: strona.py, zrodlo.py, wgraj.py (bez zewnętrznych usług).

Każdy przypadek to (nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Ścieżki są względne, pliki są zapisywane przed biegiem, a usługi sieciowe nie są używane.
"""

from __future__ import annotations

import base64
import hashlib
import json
import shlex
import shutil
import struct
import zlib


# ---------------------------------------------------------------- strona.py

HTML_FIRMA = """<html><head><title>Firma – strony</title><meta name="description" content="Opis">
        <script src="https://www.googletagmanager.com/gtm.js?id=GTM-1"></script></head><body>
        <a href="/kontakt">Kontakt</a> <a href="/kariera">Praca u nas</a> <a href="/panel/x">Panel</a>
        <a href="https://obca.pl/kontakt">Obca</a> <a href="https://www.linkedin.com/company/firma">in</a>
        <footer>NIP: 525-000-02-51 · rok 2026</footer></body></html>"""

HTML_KONTAKT = """<html><body><p>Anna Nowak, dyrektor sprzedaży: anna.nowak@firma.pl</p>
        <a href="mailto:biuro@firma.pl">napisz</a> <a href="tel:+48221234567">zadzwoń</a>
        <form><input name="email"><textarea name="wiadomosc"></textarea></form></body></html>"""

HTML_KARIERA = "<html><body><h2>Specjalista ds. marketingu</h2></body></html>"

HTML_NEXT = """<html><head><title>Next</title>
        <script type="application/ld+json">{"@context": "https://schema.org", "@graph": [
          {"@type": "WebSite", "name": "Strona", "url": "https://next.pl"},
          {"@type": ["Organization", "LocalBusiness"], "name": "Next", "legalName": "NEXT SP. Z O.O.", "telephone": "+48 22 123 45 67",
           "taxID": "PL9510001003", "sameAs": ["https://www.linkedin.com/company/next-pl", "https://www.facebook.com/nextpl"],
           "address": {"@type": "PostalAddress", "streetAddress": "ul. Prosta 1", "postalCode": "00-001", "addressLocality": "Warszawa"},
           "contactPoint": {"@type": "ContactPoint", "contactType": "sprzedaż", "email": "sprzedaz@next.pl"}}]}</script>
        <script id="__NEXT_DATA__" type="application/json">{"props": {"pageProps": {"stopka": {"email": "biuro@next.pl",
          "phoneNumber": "601 222 333", "licznik": "221234567", "logo": "logo@2x.png"}}}, "buildId": "x"}</script>
        <script>self.__next_f.push([1,"2:[\\"$\\",\\"a\\",null,{\\"href\\":\\"mailto:rsc@next.pl\\"}]"])</script>
        </head><body><a href="/kontakt">Kontakt</a><div id="__next"></div></body></html>"""

HTML_NEXT_KONTAKT = """<html><body><p>Napisz: biuro@next.pl</p>
        <script type="application/json" id="__NUXT_DATA__">[{"data": 1}, {"kontakt": 2}, {"telefon": 3, "mail": 4}, "512 345 678", "nuxt@next.pl"]</script>
        <script>window.__NUXT__=(function(a){return {config:{phone:"+48 600 700 800",nip:"951-000-10-03"}}}(1))</script>
        </body></html>"""

HTML_STOPKA = (
    "<html><body><div>Oferta</div><footer><p>REGON: 300826280 KRS: 0000745671</p>"
    "<a href='mailto:hello@x.pl'>hello@x.pl</a><p>reach us at<a href='/k'>hello@x.pl</a></p>"
    "<p>tel. 534 205 209</p></footer></body></html>"
)


def _strona_cases():
    yield ("strona: help", ["--help"], {}, b"")
    yield ("strona: kontakt_help", ["kontakt", "--help"], {}, b"")
    yield ("strona: zmiana_help", ["zmiana", "--help"], {}, b"")
    yield ("strona: no_args", [], {}, b"")
    yield ("strona: bad_cmd", ["zle"], {}, b"")
    yield ("strona: kontakt_missing_url", ["kontakt"], {}, b"")
    yield ("strona: zmiana_missing_baza", ["zmiana", "https://firma.pl"], {}, b"")
    yield ("strona: kontakt_bad_max", ["kontakt", "https://firma.pl", "--max-stron", "x"], {}, b"")
    yield ("strona: kontakt_json_explicit", ["kontakt", "https://firma.pl", "--json=1"], {}, b"")
    yield ("strona: kontakt_unknown", ["kontakt", "https://firma.pl", "--zle"], {}, b"")
    yield (
        "strona: kontakt_z_html_firma",
        ["kontakt", "https://firma.pl", "--z-html", "firma.html"],
        {"firma.html": HTML_FIRMA.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_firma_json",
        ["kontakt", "https://firma.pl", "--z-html", "firma.html", "--json"],
        {"firma.html": HTML_FIRMA.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_kontakt",
        ["kontakt", "https://firma.pl/kontakt", "--z-html", "kontakt.html"],
        {"kontakt.html": HTML_KONTAKT.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_kontakt_json",
        ["kontakt", "https://firma.pl/kontakt", "--z-html", "kontakt.html", "--json"],
        {"kontakt.html": HTML_KONTAKT.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_kariera_json",
        ["kontakt", "https://firma.pl/kariera", "--z-html", "kariera.html", "--json"],
        {"kariera.html": HTML_KARIERA.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_next_json",
        ["kontakt", "https://next.pl", "--z-html", "next.html", "--json"],
        {"next.html": HTML_NEXT.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_next_kontakt_json",
        ["kontakt", "https://next.pl/kontakt", "--z-html", "next-kontakt.html", "--json"],
        {"next-kontakt.html": HTML_NEXT_KONTAKT.encode("utf-8")},
        b"",
    )
    yield (
        "strona: kontakt_z_html_stopka_json",
        ["kontakt", "https://x.pl", "--z-html", "stopka.html", "--json"],
        {"stopka.html": HTML_STOPKA.encode("utf-8")},
        b"",
    )
    yield (
        "strona: zmiana_pierwszy",
        ["zmiana", "https://firma.pl", "--z-html", "firma.html", "--baza", "out/strony.json"],
        {"firma.html": HTML_FIRMA.encode("utf-8")},
        b"",
    )
    yield (
        "strona: zmiana_zmiana",
        ["zmiana", "https://firma.pl", "--z-html", "firma.html", "--baza", "out/strony.json"],
        {
            "firma.html": HTML_FIRMA.encode("utf-8"),
            "out/strony.json": b'{\n "firma.pl": "stary"\n}',
        },
        b"",
    )


# ---------------------------------------------------------------- zrodlo.py

def _wpis(url, odp, metoda="GET", typ="application/json", rtyp="fetch", cialo=None, naglowki=None, status=200, b64=False):
    tekst = odp if isinstance(odp, str) else json.dumps(odp)
    content = {"mimeType": typ, "size": len(tekst), "text": base64.b64encode(tekst.encode()).decode() if b64 else tekst}
    if b64:
        content["encoding"] = "base64"
    req = {"method": metoda, "url": url, "headers": []}
    if cialo is not None:
        req["postData"] = {"mimeType": "application/json", "text": json.dumps(cialo)}
    return {
        "_resourceType": rtyp,
        "request": req,
        "response": {
            "status": status,
            "headers": [{"name": k, "value": v} for k, v in (naglowki or {}).items()],
            "content": content,
        },
    }


def _har_bytes(strona_nr: int) -> bytes:
    firmy = [{"id": 100 + strona_nr * 10 + i, "nazwa": f"Firma {strona_nr}-{i}", "nip": "9510001003"} for i in range(3)]
    entries = [
        _wpis(
            "https://katalog.pl/szukaj?q=dachy",
            '<html><script id="__NEXT_DATA__" type="application/json">{"props": {"a": 1}}</script></html>',
            typ="text/html",
            rtyp="document",
        ),
        _wpis("https://katalog.pl/_next/static/app.js", "x()", typ="application/javascript", rtyp="script"),
        _wpis("https://www.google-analytics.com/g/collect?v=2", {}, rtyp="fetch"),
        _wpis("https://px.example.com/api/v1/intent_pixel/track_request?app=1", {"ok": 1}, metoda="POST"),
        _wpis("https://ct.example.com/v3/?event=init", "GIF89a", typ="image/gif"),
        _wpis(
            f"https://api.katalog.pl/v1/szukaj?q=dachy&strona={strona_nr}&typ=dachowka",
            {"wyniki": firmy, "razem": 40, "kursor": "c-77a9f1e2", "meta": {"typ": "dachowka"}},
            naglowki={"ETag": f'"v{strona_nr}"', "Cache-Control": "max-age=60"},
            b64=True,
        ),
        _wpis(
            "https://api.katalog.pl/v1/firma/110",
            {"id": 110},
            metoda="POST",
            cialo={"kursor": "c-77a9f1e2", "typ": "dachowka"},
        ),
    ]
    return json.dumps({"log": {"version": "1.2", "entries": entries}}).encode("utf-8")


def _har_odmowa_bytes() -> bytes:
    entries = [_wpis("https://api.x.pl/v1/lista", {"blad": 1}, status=429)]
    return json.dumps({"log": {"entries": entries}}).encode("utf-8")


def _har_kolejnosc(nazwa: str, kolejnosc: list[str]) -> bytes:
    wpisy = {
        "licznik": _wpis("https://api.k.pl/v1/szukaj?per_page=1&facet=region", {"razem": 40}),
        "lista": _wpis(
            f"https://api.k.pl/v1/szukaj?per_page=20&page={1 if nazwa == 'a' else 2}",
            {"wyniki": [1, 2]},
        ),
    }
    return json.dumps({"log": {"entries": [wpisy[k] for k in kolejnosc]}}).encode("utf-8")


DOCS_SCHEMAT = [
    {
        "firmy": [
            {"id": 1, "nazwa": "A", "email": "biuro@a.pl", "tel": "601 222 333"},
            {"id": "2", "nazwa": "B", "www": None},
        ]
    },
    {
        "firmy": [
            {"id": 3, "nazwa": "C", "www": "https://c.pl", "dodano": "2026-09-29T10:00:08+00:00"},
        ],
        "nastepna": None,
    },
]


def _zrodlo_cases():
    yield ("zrodlo: help", ["--help"], {}, b"")
    yield ("zrodlo: no_args", [], {}, b"")
    yield ("zrodlo: bad_cmd", ["zle"], {}, b"")
    yield ("zrodlo: nagraj_help", ["nagraj", "--help"], {}, b"")
    yield ("zrodlo: har_help", ["har", "--help"], {}, b"")
    yield ("zrodlo: roznice_help", ["roznice", "--help"], {}, b"")
    yield ("zrodlo: schemat_help", ["schemat", "--help"], {}, b"")
    yield ("zrodlo: nagraj_missing", ["nagraj"], {}, b"")
    yield ("zrodlo: har_missing", ["har"], {}, b"")
    yield ("zrodlo: roznice_missing", ["roznice", "a.har"], {}, b"")
    yield ("zrodlo: schemat_missing", ["schemat"], {}, b"")
    yield ("zrodlo: har_json_explicit", ["har", "a.har", "--json=1"], {}, b"")
    yield ("zrodlo: har_unknown", ["har", "a.har", "--zle"], {}, b"")
    yield (
        "zrodlo: har_summary_json",
        ["har", "a.har", "--json"],
        {"a.har": _har_bytes(1)},
        b"",
    )
    yield (
        "zrodlo: har_summary_text",
        ["har", "a.har"],
        {"a.har": _har_bytes(1)},
        b"",
    )
    yield (
        "zrodlo: roznice_json",
        ["roznice", "a.har", "b.har", "--json"],
        {"a.har": _har_bytes(1), "b.har": _har_bytes(2)},
        b"",
    )
    yield (
        "zrodlo: roznice_text",
        ["roznice", "a.har", "b.har"],
        {"a.har": _har_bytes(1), "b.har": _har_bytes(2)},
        b"",
    )
    yield (
        "zrodlo: roznice_kolejnosc_json",
        ["roznice", "a.har", "b.har", "--json"],
        {
            "a.har": _har_kolejnosc("a", ["licznik", "lista"]),
            "b.har": _har_kolejnosc("b", ["lista", "licznik"]),
        },
        b"",
    )
    yield (
        "zrodlo: schemat_dir_json",
        ["schemat", "odp", "--json"],
        {f"odp/{i}.json": json.dumps(d).encode("utf-8") for i, d in enumerate(DOCS_SCHEMAT)},
        b"",
    )
    yield (
        "zrodlo: schemat_dir_text",
        ["schemat", "odp"],
        {f"odp/{i}.json": json.dumps(d).encode("utf-8") for i, d in enumerate(DOCS_SCHEMAT)},
        b"",
    )
    yield (
        "zrodlo: schemat_har_lista_json",
        ["schemat", "a.har", "b.har", "--json"],
        {"a.har": _har_bytes(1), "b.har": _har_bytes(2)},
        b"",
    )
    yield (
        "zrodlo: schemat_har_zadanie_json",
        ["schemat", "a.har", "b.har", "--zadanie", "/v1/szukaj", "--json"],
        {"a.har": _har_bytes(1), "b.har": _har_bytes(2)},
        b"",
    )
    yield (
        "zrodlo: schemat_har_zadanie_text",
        ["schemat", "a.har", "b.har", "--zadanie", "/v1/szukaj"],
        {"a.har": _har_bytes(1), "b.har": _har_bytes(2)},
        b"",
    )
    yield (
        "zrodlo: schemat_har_brak_zadania",
        ["schemat", "a.har", "--zadanie", "nie-ma"],
        {"a.har": _har_bytes(1)},
        b"",
    )
    yield (
        "zrodlo: har_odmowa_text",
        ["har", "odm.har"],
        {"odm.har": _har_odmowa_bytes()},
        b"",
    )
    yield (
        "zrodlo: har_odmowa_json",
        ["har", "odm.har", "--json"],
        {"odm.har": _har_odmowa_bytes()},
        b"",
    )


# ---------------------------------------------------------------- wgraj.py

def _git_obj(typ: str, dane: bytes) -> tuple[str, bytes]:
    pelne = typ.encode("ascii") + b" " + str(len(dane)).encode("ascii") + b"\0" + dane
    sha = hashlib.sha1(pelne).hexdigest()
    return sha, zlib.compress(pelne)


def _git_tree(pliki: dict[str, bytes]) -> tuple[str, dict[str, bytes]]:
    obiekty: dict[str, bytes] = {}

    def zbuduj(wezel: dict) -> str:
        wpisy = []
        for nazwa, wartosc in wezel.items():
            if isinstance(wartosc, dict):
                sha = zbuduj(wartosc)
                wpisy.append((b"40000", nazwa, sha, True))
            else:
                sha, skompresowane = _git_obj("blob", wartosc)
                obiekty[sha] = skompresowane
                wpisy.append((b"100644", nazwa, sha, False))
        wpisy.sort(key=lambda e: e[1].encode("utf-8") + (b"/" if e[3] else b""))
        dane = b"".join(
            tryb + b" " + nazwa.encode("utf-8") + b"\0" + bytes.fromhex(sha)
            for tryb, nazwa, sha, _ in wpisy
        )
        sha, skompresowane = _git_obj("tree", dane)
        obiekty[sha] = skompresowane
        return sha

    korzen: dict = {}
    for sciezka, dane in pliki.items():
        czesci = sciezka.split("/")
        wezel = korzen
        for czesc in czesci[:-1]:
            wezel = wezel.setdefault(czesc, {})
        wezel[czesci[-1]] = dane
    return zbuduj(korzen), obiekty


def _git_commit(tree_sha: str, wiadomosc: str) -> tuple[str, bytes]:
    dane = (
        f"tree {tree_sha}\n"
        "author t <t@example.com> 1700000000 +0000\n"
        "committer t <t@example.com> 1700000000 +0000\n"
        f"\n{wiadomosc}\n"
    ).encode("utf-8")
    return _git_obj("commit", dane)


def _git_wrapper() -> bytes:
    """Prawdziwy git w izolowanym PATH próby; bez zapisu indeksu i bez konfiguracji użytkownika."""
    git = shutil.which("git") or "/usr/bin/git"
    return (
        "#!/bin/sh\n"
        "GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_OPTIONAL_LOCKS=0 "
        f"exec {shlex.quote(git)} \"$@\"\n"
    ).encode("utf-8")


def _git_repo(pliki_wersji: dict[str, bytes], prefiks: str = "repo") -> tuple[dict[str, bytes], str]:
    """Repo z HEAD (main) na pustym drzewie i refem `wersja` na podanym drzewie; bez indeksu i plików roboczych."""
    obiekty: dict[str, bytes] = {}
    puste_sha, puste_obj = _git_obj("tree", b"")
    obiekty[puste_sha] = puste_obj
    main_sha, main_obj = _git_commit(puste_sha, "pusty")
    obiekty[main_sha] = main_obj
    tree_sha, drzewo_obj = _git_tree(pliki_wersji)
    obiekty.update(drzewo_obj)
    wersja_sha, wersja_obj = _git_commit(tree_sha, "stan")
    obiekty[wersja_sha] = wersja_obj
    pliki: dict[str, bytes] = {}
    for sha, dane in obiekty.items():
        pliki[f"{prefiks}/.git/objects/{sha[:2]}/{sha[2:]}"] = dane
    pliki[f"{prefiks}/.git/HEAD"] = b"ref: refs/heads/main\n"
    pliki[f"{prefiks}/.git/refs/heads/main"] = (main_sha + "\n").encode("ascii")
    pliki[f"{prefiks}/.git/refs/heads/wersja"] = (wersja_sha + "\n").encode("ascii")
    pliki[f"{prefiks}/.git/refs/tags/v1"] = (wersja_sha + "\n").encode("ascii")
    pliki[f"{prefiks}/.git/config"] = (
        b"[core]\n"
        b"\trepositoryformatversion = 0\n"
        b"\tfilemode = true\n"
        b"\tbare = false\n"
        b"\tlogallrefupdates = true\n"
    )
    pliki["bin/git"] = _git_wrapper()
    return pliki, tree_sha


def _wgraj_konf(**zmiany):
    konf = {
        "domena": "przyklad.pl",
        "katalog_na_serwerze": "domains/przyklad.pl/public_html",
        "zrodlo": "test",
        "kopie_na_serwerze": 2,
        "chronione": ["api/config.php", "cgi-bin/", ".well-known/", "*.sqlite", ".env*"],
        "z_buildu": [],
        "zakazane_sciezki": [],
        "zakazane_wzorce": [],
        "wymagane_teksty": {},
    }
    konf.update(zmiany)
    return konf


def _wgraj_pliki(**nadpisz) -> dict[str, bytes]:
    pliki = {
        ".strona.json": json.dumps(_wgraj_konf()).encode("utf-8"),
        ".gitignore": b"api/config.php\n*.sqlite\n.env*\n",
        ".github/README.md": b"# repo\n",
        "index.html": b"<h1>stara</h1>\n",
        "js/app.js": b"var a=1;\n",
        "robots.txt": b"User-agent: *\n",
        "cgi-bin/.htaccess": b"Deny from all # z repo\n",
    }
    pliki.update(nadpisz)
    return pliki


def _repo_strona(pliki: dict[str, bytes] | None = None, **zmiany) -> tuple[dict[str, bytes], str]:
    baza = _wgraj_pliki()
    baza[".strona.json"] = json.dumps(_wgraj_konf(**zmiany)).encode("utf-8")
    if pliki:
        baza.update(pliki)
    return _git_repo(baza)


def _wgraj_cases():
    yield ("wgraj: help", ["--help"], {}, b"")
    yield ("wgraj: sprawdz_help", ["sprawdz", "--help"], {}, b"")
    yield ("wgraj: plan_help", ["plan", "--help"], {}, b"")
    yield ("wgraj: wgraj_help", ["wgraj", "--help"], {}, b"")
    yield ("wgraj: cofnij_help", ["cofnij", "--help"], {}, b"")
    yield ("wgraj: kopie_help", ["kopie", "--help"], {}, b"")
    yield ("wgraj: z_buildu_help", ["z-buildu", "--help"], {}, b"")
    yield ("wgraj: podglad_help", ["podglad", "--help"], {}, b"")
    yield ("wgraj: no_args", [], {}, b"")
    yield ("wgraj: bad_cmd", ["zle"], {}, b"")
    yield ("wgraj: wgraj_missing_repo", ["wgraj", "--odcisk", "abc"], {}, b"")
    yield ("wgraj: wgraj_missing_odcisk", ["wgraj", "repo"], {}, b"")
    yield ("wgraj: bad_czekaj", ["wgraj", "repo", "--odcisk", "abc", "--czekaj", "zly"], {}, b"")
    yield ("wgraj: cofnij_missing", ["cofnij", "repo"], {}, b"")
    yield ("wgraj: cofnij_missing_odcisk", ["cofnij", "repo", "--do", "tag"], {}, b"")
    yield ("wgraj: z_buildu_missing_build", ["z-buildu", "repo"], {}, b"")
    yield ("wgraj: json_explicit", ["--json=1", "sprawdz", "repo"], {}, b"")
    yield ("wgraj: bad_host_missing", ["--host"], {}, b"")
    yield (
        "wgraj: z_buildu_puste",
        ["--json", "z-buildu", "repo", "--build", "build"],
        {"repo/.strona.json": json.dumps(_wgraj_konf()).encode("utf-8"), "bin/git": _git_wrapper()},
        b"",
    )

    repo, _ = _repo_strona()
    yield (
        "wgraj: sprawdz_ok_json",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo,
        b"",
    )
    yield (
        "wgraj: sprawdz_ok_text",
        ["sprawdz", "repo", "--wersja", "wersja"],
        repo,
        b"",
    )
    yield (
        "wgraj: sprawdz_head_pusty",
        ["--json", "sprawdz", "repo"],
        repo,
        b"",
    )
    yield (
        "wgraj: plan_head_pusty",
        ["--json", "plan", "repo"],
        repo,
        b"",
    )
    yield (
        "wgraj: kopie_head_pusty",
        ["--json", "kopie", "repo"],
        repo,
        b"",
    )
    yield (
        "wgraj: podglad_head_pusty",
        ["--json", "podglad", "repo"],
        repo,
        b"",
    )
    yield (
        "wgraj: wgraj_zly_odcisk",
        ["--json", "wgraj", "repo", "--wersja", "wersja", "--odcisk", "0" * 40],
        repo,
        b"",
    )
    yield (
        "wgraj: cofnij_zly_odcisk",
        ["--json", "cofnij", "repo", "--do", "v1", "--odcisk", "0" * 40],
        repo,
        b"",
    )
    yield (
        "wgraj: cofnij_brak_tagu",
        ["--json", "cofnij", "repo", "--do", "v9", "--odcisk", "0" * 40],
        repo,
        b"",
    )

    repo_zly, _ = _git_repo({".strona.json": b"{"})
    yield (
        "wgraj: sprawdz_zly_json_konf",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_zly,
        b"",
    )

    repo_sciezka, _ = _repo_strona({"kernel/x.js": b"1"}, zakazane_sciezki=["kernel/"])
    yield (
        "wgraj: sprawdz_zakazana_sciezka",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_sciezka,
        b"",
    )

    repo_wzorzec, _ = _repo_strona(
        {"x.html": b"~/KERNEL/deploy"},
        zakazane_wzorce=[r"(?<!github\.com/jarojarojaro-jaro/)KERNEL/"],
    )
    yield (
        "wgraj: sprawdz_zakazany_wzorzec",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_wzorzec,
        b"",
    )

    repo_tekst, _ = _repo_strona(wymagane_teksty={"index.html": "Polityka"})
    yield (
        "wgraj: sprawdz_brak_wymaganego_tekstu",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_tekst,
        b"",
    )

    repo_sekret, _ = _repo_strona({"api/config.php": b"<?php $haslo='x';"})
    yield (
        "wgraj: sprawdz_sledzony_sekret",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_sekret,
        b"",
    )

    repo_link, _ = _repo_strona(
        {"o.html": b'<a href="https://github.com/jarojarojaro-jaro/KERNEL/releases">KERNEL</a>'},
        zakazane_wzorce=[r"(?<!github\.com/jarojarojaro-jaro/)KERNEL/"],
        wymagane_teksty={"index.html": "stara"},
    )
    yield (
        "wgraj: sprawdz_lookbehind_przepuszcza_link",
        ["--json", "sprawdz", "repo", "--wersja", "wersja"],
        repo_link,
        b"",
    )

    repo_build, _ = _git_repo({})
    repo_build.update(
        {
            "repo/.strona.json": json.dumps(_wgraj_konf(z_buildu=["_app", "index.html", "pl"])).encode("utf-8"),
            "repo/_app/stary.js": b"1",
            "repo/pl/stara.html": b"pl",
            "build/_app/nowy.js": b"2",
            "build/index.html": b"<h1>z builda</h1>",
            "build/robots.txt": b"build",
            "build/inne.html": b"x",
        }
    )
    yield (
        "wgraj: z_buildu_podmiana_json",
        ["--json", "z-buildu", "repo", "--build", "build"],
        repo_build,
        b"",
    )
    yield (
        "wgraj: z_buildu_podmiana_text",
        ["z-buildu", "repo", "--build", "build"],
        repo_build,
        b"",
    )


def przypadki():
    yield from _strona_cases()
    yield from _zrodlo_cases()
    yield from _wgraj_cases()
