#!/usr/bin/env python3
"""Cienki styk bibliotek Camoufox (Playwright) i trafilatura dla `jarvo skrypt ostrozna`.

Pierwszy wiersz wejścia to ustawienia przeglądarki, każdy następny to jedno polecenie JSON; na każdy wiersz jest jeden
wiersz odpowiedzi. Limity, robots.txt i ocena blokady są w programie. Koniec wejścia zamyka przeglądarkę.
"""

from __future__ import annotations

import contextlib
import json
import os
import sys


def _opcje(u: dict) -> dict:
    from camoufox import DefaultAddons  # type: ignore[import-not-found]
    return {
        "env": u["env"],
        "executable_path": u["program"],
        "ff_version": u["wersja"],             # zgodna z binarką, więc odcisk pasuje do prawdziwej wersji
        "headless": True,                      # bez Xvfb i bez okna
        "os": u["system"],                     # odcisk zgodny z fontami systemu
        "locale": "pl-PL",
        "geoip": False,
        "humanize": False,                     # nie rusza myszą i niczego nie klika
        "block_webrtc": True,
        "block_images": not u["zrzut"],
        "exclude_addons": [DefaultAddons.UBO],  # bez pobierania dodatków z sieci przy starcie
        # bez pobierania wtyczek GMP (OpenH264, Widevine) przy każdym starcie czystego profilu
        "firefox_user_prefs": {"media.gmp-manager.updateEnabled": False},
        "i_know_what_im_doing": True,
    }


class Strona:
    def __init__(self, page) -> None:
        self.page = page
        self.kod: int | None = None     # kod ostatniej odpowiedzi dokumentu głównego (strażnik przeładowuje stronę)
        page.on("response", self._odpowiedz)

    def _odpowiedz(self, resp) -> None:
        with contextlib.suppress(Exception):
            if resp.request.is_navigation_request() and resp.frame == self.page.main_frame:
                self.kod = resp.status

    def idz(self, p: dict) -> dict:
        r = self.page.goto(p["url"], wait_until="domcontentloaded", timeout=p["limit_ms"])
        self.kod = r.status if r else None
        return {"kod": self.kod, "tresc": (r.text() if r else "") if p["tresc"] else ""}

    def spokoj(self, p: dict) -> dict:
        with contextlib.suppress(Exception):
            self.page.wait_for_load_state("networkidle", timeout=p["limit_ms"])
        return {}

    def czekaj(self, p: dict) -> dict:
        self.page.wait_for_timeout(p["ms"])
        return {}

    def stan(self, _p: dict) -> dict:
        tytul, html = self.page.title() or "", self.page.content() or ""
        try:
            tekst = self.page.inner_text("body", timeout=5000) or ""
        except Exception:  # noqa: BLE001  (strona bez <body> albo w trakcie przeładowania)
            tekst = ""
        try:
            logowanie = self.page.locator("input[type=password]:visible").count() > 0
        except Exception:  # noqa: BLE001
            logowanie = False
        return {"kod": self.kod, "url": self.page.url, "tytul": tytul, "html": html, "tekst": tekst,
                "logowanie": logowanie}

    def zrzut(self, p: dict) -> dict:
        self.page.screenshot(path=p["plik"], full_page=True)
        return {}

    def markdown(self, p: dict) -> dict:
        import trafilatura  # type: ignore[import-not-found]
        md = trafilatura.extract(p["html"], url=self.page.url, output_format="markdown", include_links=True,
                                 include_tables=True, include_comments=False, with_metadata=False)
        return {"markdown": md or ""}


def main() -> int:
    odpowiedzi = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)               # napisy bibliotek nie mieszają się z odpowiedziami

    def odpowiedz(wynik: dict) -> None:
        odpowiedzi.write(json.dumps(wynik) + "\n")
        odpowiedzi.flush()

    wejscie = sys.stdin.buffer
    try:
        from camoufox.sync_api import Camoufox  # type: ignore[import-not-found]
        with Camoufox(**_opcje(json.loads(wejscie.readline()))) as przegladarka:
            strona = Strona(przegladarka.new_page())
            odpowiedz({})
            while wiersz := wejscie.readline():
                p = json.loads(wiersz)
                try:
                    wynik = getattr(strona, p["polecenie"])(p)
                except Exception as e:  # noqa: BLE001  (program pokazuje pierwszy wiersz opisu)
                    wynik = {"blad": str(e) or type(e).__name__}
                odpowiedz(wynik)
    except Exception as e:  # noqa: BLE001
        odpowiedz({"blad": str(e) or type(e).__name__})
    return 0


if __name__ == "__main__":
    sys.exit(main())
