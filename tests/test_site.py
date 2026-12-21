"""Landing (site/) i instalatory jednym poleceniem (install.sh, install.ps1)."""

import re
import shutil
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
SITE = REPO / "site"


def test_every_local_asset_exists():
    html = (SITE / "index.html").read_text(encoding="utf-8")
    css = (SITE / "style.css").read_text(encoding="utf-8")
    refs = re.findall(r'(?:src|href)="([^"#:]+)"', html) + re.findall(r"url\(([^)\"']+)\)", css)
    assert refs
    for ref in refs:
        assert (SITE / ref).is_file(), ref


def test_sprites_match_art_json():
    import json
    art = json.loads((SITE / "assets" / "art.json").read_text(encoding="utf-8"))
    css = (SITE / "style.css").read_text(encoding="utf-8")
    for name, s in art["sprites"].items():
        assert (SITE / "assets" / f"{name}.png").is_file()
        # pozycje w CSS muszą zgadzać się z wygenerowanymi warstwami, inaczej robot „rozjedzie się”
        assert f'[data-spr="{name}"] {{ left: {s["x"]}px; top: {s["y"]}px; width: {s["w"]}px; height: {s["h"]}px; }}' in css, name


def test_install_commands_point_at_repo_installers():
    js = (SITE / "app.js").read_text(encoding="utf-8")
    base = re.search(r'const BASE = "([^"]+)"', js).group(1)
    assert base.startswith("https://")
    assert "${BASE}/install.sh | bash" in js and "${BASE}/install.ps1 | iex" in js
    assert (REPO / "jarvo/bootstrap/install.sh").is_file() and (REPO / "jarvo/bootstrap/install.ps1").is_file()
    # instalacja natywna: bez kroków z Dockerem i WSL na stronie
    kroki = js.split("const OS = {")[1].split("function detect()")[0]
    assert "Docker Desktop" not in kroki and "WSL integration" not in kroki and "WSL:" not in kroki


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
    site = Path(__file__).resolve().parents[1] / "site"
    deploy = (site.parent / "scripts" / "deploy-site.sh").read_text(encoding="utf-8")
    for f in [".htaccess", "robots.txt", "sitemap.xml", "llms.txt", "site.webmanifest", "favicon.ico"]:
        assert (site / f).exists() and f in deploy, f
    ht = (site / ".htaccess").read_text(encoding="utf-8")
    for h in ["Strict-Transport-Security", "Content-Security-Policy", "frame-ancestors 'none'", "X-Content-Type-Options"]:
        assert h in ht, h
    html = (site / "index.html").read_text(encoding="utf-8")
    assert 'rel="canonical"' in html and "application/ld+json" in html
    assert all(" width=" in tag for tag in __import__("re").findall(r"<img [^>]*>", html))
