"""Landing (site/) i instalatory jednym poleceniem (install.sh, install.ps1)."""

import hashlib
import json
import re
import struct
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
SITE = REPO / "site"


SYSTEMY = {"macos": "macOS", "linux": "Linux", "windows": "Windows"}
CURL, IRM = "curl -fsSL https://jarvo.pl/install.sh | bash", "irm https://jarvo.pl/install.ps1 | iex"
POLECENIA = {"macos": [CURL], "linux": [CURL], "windows": [IRM]}


def czytaj(nazwa: str) -> str:
    return (SITE / nazwa).read_text(encoding="utf-8")


def instalacja_z_okna() -> dict:
    """System → (polecenia, kroki) z okna „Start building” (stała OS w app.js)."""
    js = czytaj("app.js")
    base = re.search(r'const BASE = "([^"]+)"', js).group(1)
    blok = js.split("const OS = {")[1].split("function detect()")[0]
    out = {}
    for s in SYSTEMY:
        tabs, kroki = re.search(rf"\b{s}: \{{.*?tabs: \{{(.*?)\}}, steps: \[(.*?)\n    \]", blok, re.S).groups()
        out[s] = ([t.replace("${BASE}", base) for t in re.findall(r"`([^`]+)`", tabs)], re.findall(r"`([^`]+)`", kroki))
    return out


def test_every_local_asset_exists():
    html, css, js = czytaj("index.html"), czytaj("style.css"), czytaj("app.js")
    refs = re.findall(r'(?:src|href)="([^"#:]+)"', html) + re.findall(r"url\(([^)\"']+)\)", css) + re.findall(r'"(assets/[^"]+)"', js)
    assert len(refs) > 20
    for ref in refs:
        assert (SITE / ref.split("?")[0]).is_file(), ref


def test_style_and_script_have_version_of_their_content():
    """22.12: po zmianie landingu stary style.css z pamięci przeglądarki psuł nową stronę; adres zmienia się z treścią."""
    html = czytaj("index.html")
    for plik in ("style.css", "app.js"):
        suma = hashlib.sha256((SITE / plik).read_bytes()).hexdigest()[:8]
        assert f'"{plik}?v={suma}"' in html, f"{plik}: w index.html wpisz ?v={suma}"


def test_no_external_resources():
    """Strona nie ładuje nic spoza swojej domeny i mieści się w CSP: bez skryptów i stylów wpisanych w HTML."""
    html, css, js = czytaj("index.html"), czytaj("style.css"), czytaj("app.js")
    zasoby = re.findall(r'<(?:script|img|source|iframe|video|audio)\b[^>]*?\bsrc="([^"]+)"', html)
    zasoby += [re.search(r'href="([^"]+)"', t).group(1) for t in re.findall(r"<link [^>]*>", html) if "canonical" not in t]
    zasoby += re.findall(r"url\(([^)]+)\)", css) + re.findall(r'(?:fetch|import)\("([^"]+)"', js)
    assert zasoby and not [z for z in zasoby if re.match(r"['\"]?(?:[a-z]+:)?//", z)]
    assert "@import" not in css
    assert not re.search(r"\sstyle=|\son[a-z]+=|<style", html)
    assert all("src=" in t or "application/ld+json" in t for t in re.findall(r"<script[^>]*>", html))


def test_install_commands_for_three_systems():
    okno = instalacja_z_okna()
    for s, (polecenia, kroki) in okno.items():
        assert polecenia == POLECENIA[s], s
        assert len(kroki) == 4, s
        # instalacja natywna: bez kroków z Dockerem i integracją WSL
        assert "Docker Desktop" not in " ".join(kroki) and "WSL integration" not in " ".join(kroki), s
    html = czytaj("index.html")
    assert re.findall(r'role="radio"[^>]*data-os="(\w+)"', html) == list(SYSTEMY)
    assert (REPO / "jarvo/bootstrap/install.sh").is_file() and (REPO / "jarvo/bootstrap/install.ps1").is_file()


def test_install_without_js_matches_dialog():
    """Bez JS polecenia i kroki stoją wprost na stronie i są te same co w oknie."""
    html = czytaj("index.html")
    sekcja = re.search(r'<noscript>\s*<section[^>]*id="bez-js".*?</noscript>', html, re.S).group(0)
    bloki = {re.search(r"<h3>(.*?)</h3>", b).group(1): b for b in re.findall(r"<div>.*?</div>", sekcja, re.S)}
    for s, (polecenia, kroki) in instalacja_z_okna().items():
        b = bloki[SYSTEMY[s]]
        assert re.findall(r"<p><code>(.*?)</code></p>", b) == polecenia, s
        assert re.findall(r"<li>(.*?)</li>", b) == kroki, s
    assert re.search(r'<noscript><a [^>]*href="#bez-js"', html)


def test_domain_installers_redirect_to_public_repo():
    """jarvo.pl/install.sh i .ps1: przekierowanie na najnowsze instalatory z main, te same polecenia w docs."""
    js = (SITE / "app.js").read_text(encoding="utf-8")
    assert 'const BASE = "https://jarvo.pl"' in js
    ht = (SITE / ".htaccess").read_text(encoding="utf-8")
    assert re.search(r"RewriteRule \^install\\\.\(sh\|ps1\)\$ "
                     r"https://raw\.githubusercontent\.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install\.\$1 "
                     r"\[R=302,L\]", ht)
    # przekierowanie jest w bloku mod_rewrite (RewriteEngine On), a instalatorów nie wgrywamy na FTP
    blok = ht.split("<IfModule mod_rewrite.c>")[1].split("</IfModule>")[0]
    assert "RewriteEngine On" in blok and "install" in blok
    assert '"$ROOT/$f"' not in (REPO / "scripts" / "deploy-site.sh").read_text(encoding="utf-8")
    # README podaje pełny adres (działa też przed wgraniem strony), INSTALER.md docelowy krótki
    raw = "https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install"
    readme = (REPO / "README.md").read_text(encoding="utf-8")
    assert f"curl -fsSL {raw}.sh | bash" in readme and f"irm {raw}.ps1 | iex" in readme
    assert "jarvo.pl/install.sh" in readme
    t = (REPO / "docs/INSTALER.md").read_text(encoding="utf-8")
    assert "curl -fsSL https://jarvo.pl/install.sh | bash" in t and "irm https://jarvo.pl/install.ps1 | iex" in t
    assert f"{raw}.sh" in t


@pytest.mark.posix_only
@pytest.mark.wymaga_bash
def test_shell_syntax():
    subprocess.run(["bash", "-n", str(REPO / "install.sh")], check=True)


def test_seo_and_security_files_are_deployed():
    deploy = (REPO / "scripts" / "deploy-site.sh").read_text(encoding="utf-8")
    for f in [".htaccess", "robots.txt", "sitemap.xml", "llms.txt", "site.webmanifest", "favicon.ico",
              "index.html", "style.css", "app.js"]:
        assert (SITE / f).exists() and f in deploy, f
    ht = czytaj(".htaccess")
    for h in ["Strict-Transport-Security", "Content-Security-Policy", "frame-ancestors 'none'", "X-Content-Type-Options"]:
        assert h in ht, h
    html = czytaj("index.html")
    assert 'rel="canonical" href="https://jarvo.pl/"' in html
    dane = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', html, re.S).group(1))
    assert {"Organization", "WebSite", "SoftwareApplication"} <= {d["@type"] for d in dane["@graph"]}
    opis = re.search(r'<meta name="description" content="([^"]+)"', html).group(1)
    assert 50 <= len(opis) <= 160
    assert len(re.findall(r"<h1\b", html)) == 1 and 'alt="FROM IDEA TO REALITY."' in html
    assert all(all(f" {a}=" in t for a in ("width", "height", "alt")) for t in re.findall(r"<img [^>]*>", html))


def test_share_image_matches_meta():
    html = czytaj("index.html")
    meta = dict(re.findall(r'<meta (?:property|name)="([^"]+)" content="([^"]*)"', html))
    assert meta["og:image"] == meta["twitter:image"] == "https://jarvo.pl/assets/og.png"
    png = (SITE / "assets" / "og.png").read_bytes()
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert struct.unpack(">II", png[16:24]) == (int(meta["og:image:width"]), int(meta["og:image:height"])) == (1200, 630)
